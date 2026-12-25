//! Экран и клавиатура консоли: строки туда, строки обратно. Консоль одна, а линий к ней несколько — кабель USB, домашняя сеть, окно на
//! экране: ответ виден на всех, и набирать команду можно с любой.
use crate::help;
use core::{fmt, ops::Deref, sync::atomic::AtomicBool, sync::atomic::Ordering::Relaxed, time::Duration};
use os::{
    Bell, Call, FOREVER, Mutex, Result, Service,
    abi::*,
    alloc::{collections::VecDeque, format, string::String, sync::Arc, vec::Vec},
    thread::Thread,
};

/// Самая длинная строка, байтов.
pub const LONGEST: usize = 255;
/// Сколько команд помним.
const HISTORY: usize = 16;

// ---- Линии ----

struct Wire {
    line: Service,
    /// Без неё консоли нет.
    needed: bool,
    /// По ту сторону кто-то есть: молчащей линии мы ничего не говорим.
    live: AtomicBool,
}
/// Сюда каждая линия складывает пришедшее, а разбирает его главный поток.
struct Keys {
    queue: Mutex<VecDeque<u8>>,
    came: Bell,
    taken: Bell,
}
static KEYS: Keys = Keys { queue: Mutex::new(VecDeque::new()), came: Bell::new(), taken: Bell::new() };
/// Больше байтов в очередь не кладём: линия подождёт.
const QUEUE: usize = 256;

fn listen(wire: &Wire) {
    let mut part = [0; 64];
    loop {
        let Ok(answer) = wire.line.call(Call::new(SERIAL_READ).receive(&mut part)) else {
            os::sleep(Duration::from_secs(1)); // линию занял кто-то другой, или её служба запускается заново
            continue;
        };
        wire.live.store(true, Relaxed);
        loop {
            let heard = KEYS.taken.count();
            {
                let mut queue = KEYS.queue.lock();
                if queue.len() < QUEUE {
                    queue.extend(&part[..answer.size]);
                    break;
                }
            }
            KEYS.taken.wait(heard, FOREVER);
        }
        KEYS.came.ring();
    }
}

// ---- Консоль ----

/// Напечатать, как `print!`.
#[macro_export]
macro_rules! say {
    ($console:expr, $($text:tt)*) => { $console.say(format_args!($($text)*)) };
}

/// Что набирают.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Команду: Tab дописывает слово, F1 — справка.
    Command,
    /// Ответ на вопрос.
    Answer,
    /// Кусок текста, который вставили: запоминать его незачем.
    Paste,
    /// Пароль: вместо букв видны звёздочки.
    Secret,
}
/// Пароль. Ненужный — стирается из памяти.
pub struct Secret(String);
impl Deref for Secret {
    type Target = str;
    fn deref(&self) -> &str {
        &self.0
    }
}
impl Drop for Secret {
    fn drop(&mut self) {
        os::wipe(&mut core::mem::take(&mut self.0).into_bytes());
    }
}

pub struct Console {
    wires: Vec<Arc<Wire>>,
    _listening: Vec<Thread<()>>,
    /// Последние команды, новые первыми.
    history: VecDeque<String>,
    /// Последним был Enter 0D: 0A сразу за ним — тот же Enter. Так шлёт Windows.
    after_return: bool,
    /// Устройства Bluetooth из последнего списка: `bluetooth pair 2`.
    pub found: Vec<bluetooth_address>,
}

impl Console {
    pub fn open() -> Result<Console> {
        let (mut wires, mut listening) = (Vec::new(), Vec::new());
        for (name, needed) in [("serial.usb", true), ("serial.net", false), ("serial.screen", false)] {
            let line = match Service::open(name) {
                Err(_) if !needed => continue,
                line => line?,
            };
            let wire = Arc::new(Wire { line, needed, live: AtomicBool::new(needed) });
            let its = wire.clone();
            listening.push(os::thread::spawn(8 * 1024, 4, move || listen(&its))?);
            wires.push(wire);
        }
        Ok(Console { wires, _listening: listening, history: VecDeque::new(), after_return: false, found: Vec::new() })
    }

    pub fn say(&mut self, text: fmt::Arguments) {
        match text.as_str() {
            Some(text) => self.print(text),
            None => self.print(&format!("{text}")),
        }
    }
    pub fn print(&mut self, text: &str) {
        for part in text.as_bytes().chunks(SERIAL_BLOCK as usize) {
            for wire in self.wires.iter().filter(|wire| wire.live.load(Relaxed)) {
                // Служба линии запускается заново — ответ пропадёт, но консоль не застрянет.
                let patience = if wire.needed { FOREVER } else { Duration::from_secs(1) };
                let _ = wire.line.call(Call::new(SERIAL_WRITE).send(part).timeout(patience));
            }
        }
    }

    fn key(&mut self) -> u8 {
        loop {
            let heard = KEYS.came.count();
            let byte = KEYS.queue.lock().pop_front(); // отдельной строкой: внутри if let замок остался бы взят
            if let Some(byte) = byte {
                KEYS.taken.ring();
                return byte;
            }
            KEYS.came.wait(heard, FOREVER);
        }
    }

    /// Команда. `None` — человек передумал: Ctrl-C.
    pub fn command(&mut self, prompt: &str) -> Option<String> {
        self.line(prompt, Kind::Command)
    }
    /// Ответ на вопрос.
    pub fn ask(&mut self, question: &str) -> Option<String> {
        self.line(question, Kind::Answer)
    }
    /// Строка вставленного текста.
    pub fn paste(&mut self) -> Option<String> {
        self.line("", Kind::Paste)
    }
    pub fn password(&mut self, question: &str) -> Option<Secret> {
        self.line(question, Kind::Secret).map(Secret)
    }
    /// Человек ответил «да».
    pub fn agree(&mut self, question: &str) -> bool {
        self.ask(question).is_some_and(|answer| ["yes", "y"].iter().any(|yes| answer.eq_ignore_ascii_case(yes)))
    }

    fn line(&mut self, prompt: &str, kind: Kind) -> Option<String> {
        self.print(prompt);
        // Место — сразу на самую длинную: пароль не останется в памяти по частям.
        let mut line = Line { text: String::with_capacity(LONGEST), secret: kind == Kind::Secret };
        let mut place = None; // которая строка истории показана
        loop {
            let byte = self.key();
            if core::mem::take(&mut self.after_return) && byte == b'\n' {
                continue;
            }
            match byte {
                b'\r' | b'\n' => {
                    self.after_return = byte == b'\r';
                    self.print("\n");
                    break;
                }
                3 => {
                    drop(Secret(line.text));
                    self.print("^C\n");
                    return None;
                }
                8 | 127 => line.erase(self),
                b'\t' if kind == Kind::Command => {
                    let add = help::complete(self, &line.text).unwrap_or_else(|| {
                        self.print(prompt);
                        self.print(&line.text);
                        String::new()
                    });
                    add.chars().for_each(|letter| line.add(self, letter));
                }
                27 => match self.escape() {
                    Some(Escape::Help) if kind == Kind::Command => {
                        self.print("\n");
                        help::about_typed(self, &line.text);
                        self.print(prompt);
                        self.print(&line.text);
                    }
                    Some(Escape::Older) if kind != Kind::Secret => {
                        let older = place.map_or(0, |at| at + 1);
                        if let Some(text) = self.history.get(older).cloned() {
                            place = Some(older);
                            line.replace(self, &text);
                        }
                    }
                    Some(Escape::Newer) if kind != Kind::Secret && place.is_some() => {
                        place = place.and_then(|at: usize| at.checked_sub(1));
                        let text = place.and_then(|at| self.history.get(at).cloned()).unwrap_or_default();
                        line.replace(self, &text);
                    }
                    _ => {}
                },
                b' '.. => {
                    if let Some(letter) = self.letter(byte) {
                        line.add(self, letter);
                    }
                }
                _ => {}
            }
        }
        if matches!(kind, Kind::Command | Kind::Answer) && !line.text.is_empty() && self.history.front() != Some(&line.text) {
            self.history.truncate(HISTORY - 1);
            self.history.push_front(line.text.clone());
        }
        Some(line.text)
    }
    /// Буква в UTF-8: первый байт говорит, сколько за ним продолжений. Продолжение потерялось в пути — буквы нет, а пришедшее вместо него —
    /// уже следующая клавиша.
    fn letter(&mut self, first: u8) -> Option<char> {
        let size = match first {
            0..0x80 => 1,
            0xC0..0xE0 => 2,
            0xE0..0xF0 => 3,
            0xF0.. => 4,
            _ => return None,
        };
        let mut bytes = [first, 0, 0, 0];
        for byte in &mut bytes[1..size] {
            *byte = self.key();
            if *byte & 0xC0 != 0x80 {
                KEYS.queue.lock().push_front(*byte);
                return None;
            }
        }
        core::str::from_utf8(&bytes[..size]).ok()?.chars().next()
    }
    /// Клавиша без буквы: ESC [ … буква. F1 у одних терминалов — ESC O P, у других — ESC [ 1 1 ~.
    fn escape(&mut self) -> Option<Escape> {
        match self.key() {
            b'O' => (self.key() == b'P').then_some(Escape::Help),
            b'[' => {
                let mut number = 0_u32;
                loop {
                    match self.key() {
                        digit @ b'0'..=b'9' => number = number.wrapping_mul(10).wrapping_add(u32::from(digit - b'0')),
                        b':' | b';' => {}
                        b'A' => return Some(Escape::Older),
                        b'B' => return Some(Escape::Newer),
                        b'~' if number == 11 => return Some(Escape::Help),
                        _ => return None,
                    }
                }
            }
            _ => None,
        }
    }
}
enum Escape {
    Help,
    Older,
    Newer,
}

/// Строка на экране: сколько букв, столько и мест.
struct Line {
    text: String,
    secret: bool,
}
impl Line {
    fn add(&mut self, console: &mut Console, letter: char) {
        if self.text.len() + letter.len_utf8() <= LONGEST {
            self.text.push(letter);
            let mut bytes = [0; 4];
            console.print(if self.secret { "*" } else { letter.encode_utf8(&mut bytes) });
        }
    }
    fn erase(&mut self, console: &mut Console) {
        if self.text.pop().is_some() {
            console.print("\x08 \x08");
        }
    }
    fn replace(&mut self, console: &mut Console, with: &str) {
        while !self.text.is_empty() {
            self.erase(console);
        }
        with.chars().for_each(|letter| self.add(console, letter));
    }
}
