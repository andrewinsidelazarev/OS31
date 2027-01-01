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
    /// Подтверждение именем тома. Без истории, с ограничением времени.
    Confirm,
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
        self.key_before(u64::MAX)
    }

    fn key_before(&mut self, deadline: u64) -> u8 {
        loop {
            let timeout = if deadline == u64::MAX {
                FOREVER
            } else {
                let Some(left) = deadline.checked_sub(os::clock_us()) else { return 3 }; // как Ctrl+C
                Duration::from_micros(left)
            };
            let heard = KEYS.came.count();
            let byte = KEYS.queue.lock().pop_front(); // отдельной строкой: внутри if let замок остался бы взят
            if let Some(byte) = byte {
                KEYS.taken.ring();
                return byte;
            }
            KEYS.came.wait(heard, timeout);
        }
    }

    /// Esc прерывает долгую команду. Для старых клиентов остаётся сигнал ETX по последовательной линии.
    pub fn interrupted(&mut self) -> bool {
        self.cancel_key(true)
    }

    pub fn cancel_wait(&mut self) -> bool {
        self.cancel_key(false)
    }

    // Стрелки и F1 тоже начинаются с ESC. Дать линии время прислать вторую часть.
    fn lone_escape(at: usize) -> bool {
        let heard = KEYS.came.count();
        if KEYS.queue.lock().len() == at {
            KEYS.came.wait(heard, Duration::from_millis(100));
        }
        !matches!(KEYS.queue.lock().get(at), Some(b'[' | b'O'))
    }

    fn cancel_key(&mut self, allow_break: bool) -> bool {
        let mut queue = KEYS.queue.lock();
        if !allow_break && queue.contains(&3) {
            queue.retain(|&key| key != 3);
            KEYS.taken.ring();
        }
        let Some(at) = (0..queue.len()).find(|&at| {
            queue[at] == 3 || (queue[at] == 27 && !matches!(queue.get(at + 1), Some(b'[' | b'O')))
        }) else { return false };
        if queue[at] == 27 && at + 1 == queue.len() {
            drop(queue);
            if !Self::lone_escape(at + 1) {
                return false;
            }
            queue = KEYS.queue.lock();
        }
        queue.drain(..=at);
        drop(queue);
        KEYS.taken.ring();
        self.after_return = false;
        true
    }

    /// Команда. `None` — человек передумал.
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

    /// На стирание нужно ответить после предупреждения. Вставленный вместе с командой ответ не подходит.
    pub fn confirm_volume(&mut self, path: &str) -> bool {
        self.confirm(&format!("Type {path} within 120 s to erase it, or press Enter to cancel.\n> ")).as_deref() == Some(path)
    }

    /// Явный выбор после предупреждения. Старая вставка и история здесь опасны.
    pub fn confirm(&mut self, question: &str) -> Option<String> {
        {
            let mut queue = KEYS.queue.lock();
            if !queue.is_empty() && !(self.after_return && queue.len() == 1 && queue.front() == Some(&b'\n')) {
                queue.clear();
                drop(queue);
                KEYS.taken.ring();
                return None;
            }
        }
        self.line(question, Kind::Confirm)
    }

    fn line(&mut self, prompt: &str, kind: Kind) -> Option<String> {
        let deadline = if kind == Kind::Confirm { os::clock_us() + 120_000_000 } else { u64::MAX };
        self.print(prompt);
        // Место — сразу на самую длинную: пароль не останется в памяти по частям.
        let mut line = Line { text: String::with_capacity(LONGEST), secret: kind == Kind::Secret, at: 0 };
        let mut place = None; // которая строка истории показана
        let mut invalid = false;
        loop {
            let byte = self.key_before(deadline);
            if core::mem::take(&mut self.after_return) && byte == b'\n' {
                continue;
            }
            match byte {
                b'\r' | b'\n' => {
                    self.after_return = byte == b'\r';
                    self.print("\n");
                    if invalid {
                        return None;
                    }
                    break;
                }
                21 if line.text.is_empty() => {} // терминал сменил режим, нечего стирать
                21 | 27 if byte == 21 || Self::lone_escape(0) => {
                    drop(Secret(line.text));
                    self.print("\n");
                    return None;
                }
                3 => {
                    drop(Secret(line.text));
                    self.print("^C\n");
                    return None;
                }
                // Только печатные ASCII, Backspace и Enter. Ни история, ни достраивание пути здесь не работают.
                // Неверную строку дочитываем до Enter, иначе её хвост мог бы стать командой.
                _ if invalid => {}
                8 | 127 => line.erase(self),
                _ if kind == Kind::Confirm && !(b' '..=b'~').contains(&byte) => invalid = true,
                // Ctrl+A и Ctrl+E — в начало и в конец строки, как привыкли в терминалах; то же делают Home и End.
                1 => line.home(self),
                5 => line.end(self),
                b'\t' if kind == Kind::Command => {
                    line.end(self); // дополняется вся строка: курсор — в её конец
                    let add = help::complete(self, &line.text).unwrap_or_else(|| {
                        self.print(prompt);
                        self.print(&line.text);
                        String::new()
                    });
                    add.chars().for_each(|letter| line.add(self, letter));
                }
                27 => match self.escape() {
                    Some(Escape::Left) => line.left(self),
                    Some(Escape::Right) => line.right(self),
                    Some(Escape::Home) => line.home(self),
                    Some(Escape::End) => line.end(self),
                    Some(Escape::Delete) => line.delete(self),
                    Some(Escape::Help) if kind == Kind::Command => {
                        line.end(self); // строку сейчас напечатают заново целиком: курсор окажется в её конце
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
    /// Клавиша без буквы: ESC [ … буква. F1 у одних терминалов — ESC O P, у других — ESC [ 1 1 ~. Стрелки — ESC [ A, B, C, D
    /// (вверх, вниз, вправо, влево), Home и End — ESC [ H и ESC [ F, Delete — ESC [ 3 ~.
    fn escape(&mut self) -> Option<Escape> {
        match self.key() {
            b'O' => match self.key() {
                b'P' => Some(Escape::Help),
                b'C' => Some(Escape::Right),
                b'D' => Some(Escape::Left),
                b'H' => Some(Escape::Home),
                b'F' => Some(Escape::End),
                _ => None,
            },
            b'[' => {
                let mut number = 0_u32;
                loop {
                    match self.key() {
                        digit @ b'0'..=b'9' => number = number.wrapping_mul(10).wrapping_add(u32::from(digit - b'0')),
                        b':' | b';' => {}
                        b'A' => return Some(Escape::Older),
                        b'B' => return Some(Escape::Newer),
                        b'C' => return Some(Escape::Right),
                        b'D' => return Some(Escape::Left),
                        b'H' => return Some(Escape::Home),
                        b'F' => return Some(Escape::End),
                        b'~' if number == 11 => return Some(Escape::Help),
                        // У разных терминалов Home, End и Delete — разные числа перед тильдой.
                        b'~' if number == 1 || number == 7 => return Some(Escape::Home),
                        b'~' if number == 4 || number == 8 => return Some(Escape::End),
                        b'~' if number == 3 => return Some(Escape::Delete),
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
    Left,
    Right,
    Home,
    End,
    Delete,
}

/// Строка на экране: сколько букв, столько и мест. `at` — перед которой буквой стоит курсор (счёт в буквах, не в байтах:
/// русская буква занимает два байта, а на экране — одно место).
///
/// КАК ДВИГАЕТСЯ КУРСОР. Терминалы бывают разные (окно ОС, программа на компьютере по сети или по USB), поэтому редактор
/// пользуется только тем, что понимает любой из них: знак «шаг назад» (8) сдвигает курсор влево, а чтобы сдвинуть его вправо,
/// достаточно напечатать букву, которая там уже стоит. Вставили или стёрли букву в середине — печатаем заново всё, что правее,
/// и шагами назад возвращаем курсор на место.
struct Line {
    text: String,
    secret: bool,
    at: usize,
}
impl Line {
    fn count(&self) -> usize {
        self.text.chars().count()
    }
    /// С какого байта начинается буква номер `at`.
    fn byte(&self, at: usize) -> usize {
        self.text.char_indices().nth(at).map_or(self.text.len(), |(byte, _)| byte)
    }
    /// Напечатать строку от буквы `from` до конца и вернуть курсор туда, где он стоит. `blank` — после стёртой буквы: строка
    /// стала короче, и её прежнюю последнюю букву на экране надо закрыть пробелом.
    fn show(&self, console: &mut Console, from: usize, blank: bool) {
        let mut out: String = self.text.chars().skip(from).map(|letter| if self.secret { '*' } else { letter }).collect();
        if blank {
            out.push(' ');
        }
        let back = from + out.chars().count() - self.at;
        (0..back).for_each(|_| out.push('\x08'));
        console.print(&out);
    }
    /// Буква встаёт перед курсором.
    fn add(&mut self, console: &mut Console, letter: char) {
        if self.text.len() + letter.len_utf8() <= LONGEST {
            let byte = self.byte(self.at);
            self.text.insert(byte, letter);
            self.at += 1;
            self.show(console, self.at - 1, false);
        }
    }
    /// Backspace: стереть букву слева от курсора.
    fn erase(&mut self, console: &mut Console) {
        if self.at > 0 {
            self.at -= 1;
            let byte = self.byte(self.at);
            self.text.remove(byte);
            console.print("\x08");
            self.show(console, self.at, true);
        }
    }
    /// Delete: стереть букву под курсором.
    fn delete(&mut self, console: &mut Console) {
        if self.at < self.count() {
            let byte = self.byte(self.at);
            self.text.remove(byte);
            self.show(console, self.at, true);
        }
    }
    fn left(&mut self, console: &mut Console) {
        if self.at > 0 {
            self.at -= 1;
            console.print("\x08");
        }
    }
    fn right(&mut self, console: &mut Console) {
        if let Some(letter) = self.text.chars().nth(self.at) {
            let mut bytes = [0; 4];
            console.print(if self.secret { "*" } else { letter.encode_utf8(&mut bytes) });
            self.at += 1;
        }
    }
    fn home(&mut self, console: &mut Console) {
        while self.at > 0 {
            self.left(console);
        }
    }
    fn end(&mut self, console: &mut Console) {
        while self.at < self.count() {
            self.right(console);
        }
    }
    fn replace(&mut self, console: &mut Console, with: &str) {
        self.end(console);
        while !self.text.is_empty() {
            self.erase(console);
        }
        with.chars().for_each(|letter| self.add(console, letter));
    }
}
