//! TurboFM Compiler: музыка для TurboSound FM — двух YM2203, шести голосов FM.
//!
//! У каждого голоса своя лента, и идут они независимо: какая кончилась, та возвращается к своему месту повтора. На ленте записи в
//! регистры голоса, паузы и ссылки «повтори то, что уже было» — так песня занимает в несколько раз меньше места.
use super::{Chips, HOUR, Length, Put, Score, Step, Track};
use crate::memory::Memory;
use os::alloc::{boxed::Box, rc::Rc};

const VOICES: usize = 6;
/// Включение и выключение ноты: номер голоса в младших битах, четыре оператора — в старших.
const KEY: u8 = 0x28;

#[derive(Clone, Copy, Default)]
struct Voice {
    line: i32,
    /// Сколько тиков подряд ничего не делать.
    skip: u8,
    /// Повтор куска: сколько тиков осталось играть по ссылке и куда потом вернуться.
    borrowed: u8,
    back: i32,
    frequency: i32,
    /// Сколько тиков голос прожил.
    tick: u32,
}
#[derive(Clone)]
struct Tfc {
    memory: Rc<Memory>,
    voices: [Voice; VOICES],
    /// Голоса на месте своего повтора и длина ленты каждого.
    again: [Voice; VOICES],
    lengths: [u32; VOICES],
}

fn big(m: &Memory, at: i32) -> i32 {
    m.byte(at) << 8 | m.byte(at + 1)
}
impl Voice {
    fn pitch(&mut self, number: usize, frequency: i32, put: Put) {
        self.frequency = frequency;
        put(number / 3, 0xA4 + (number % 3) as u8, (frequency >> 8) as u8);
        put(number / 3, 0xA0 + (number % 3) as u8, frequency as u8);
    }
    /// Записи одного тика. Ответ — место за ними.
    fn records(&mut self, m: &Memory, number: usize, at: i32, put: Put) -> i32 {
        let (chip, voice) = (number / 3, (number % 3) as u8);
        let what = m.byte(at);
        let mut at = at + 1;
        if what & 0xC0 != 0 {
            put(chip, KEY, voice);
        }
        if what & 1 != 0 {
            self.pitch(number, big(m, at), put);
            at += 2;
        }
        for _ in 0..what >> 1 & 31 {
            put(chip, m.byte(at) as u8, m.byte(at + 1) as u8);
            at += 2;
        }
        if what & 0x80 != 0 {
            put(chip, KEY, 0xF0 | voice);
        }
        at
    }
    /// Один тик голоса. Ответ `false` — лента кончилась. `again` — куда запомнить место повтора.
    fn next(&mut self, m: &Memory, number: usize, again: &mut Voice, put: Put) -> bool {
        self.tick += 1;
        if self.skip > 0 {
            self.skip -= 1;
            return true;
        }
        if self.borrowed > 0 {
            self.borrowed -= 1;
            if self.borrowed == 0 {
                (self.line, self.back) = (self.back, 0);
            }
        }
        let mut line = self.line;
        let mut code = m.byte(line);
        while code == 0x7E {
            line += 1;
            *again = Voice { line, tick: self.tick - 1, ..*self };
            code = m.byte(line);
        }
        line += 1;
        if code == 0x7F {
            self.tick -= 1;
            return false;
        }
        if code == 0xD0 {
            self.borrowed = m.byte(line) as u8;
            if self.borrowed == 0 || self.back != 0 {
                m.fail(); // ссылка внутри ссылки
            }
            self.back = line + 3;
            line += 3 + i32::from(big(m, line + 1) as i16);
            code = m.byte(line);
            line += 1;
        }
        match code {
            0xBF => {
                let to = line + 2 + i32::from(big(m, line) as i16);
                self.records(m, number, to, put);
                line += 2;
            }
            0xFF => {
                let to = line + 1 - 256 + m.byte(line);
                self.records(m, number, to, put);
                line += 1;
            }
            0xE0.. => self.skip = (255 - code) as u8,
            0xC0.. => {
                // Высота меняется чуть-чуть: от −16 до +15 в младшем байте.
                let frequency = self.frequency & 0xFF00 | (self.frequency + code + 0x30) & 0xFF;
                self.pitch(number, frequency, put);
            }
            _ => line = self.records(m, number, line - 1, put),
        }
        self.line = line;
        true
    }
}
pub fn open(bytes: &[u8]) -> Option<Track> {
    let m = Memory::new(bytes.to_vec());
    let rate = m.byte(9) as u32;
    if m.size() < 43 || m.size() > 65535 || ![50, 60].contains(&rate) {
        return None;
    }
    // Название, автор и пояснение: каждое кончается нулём.
    let mut at = 34;
    let mut text = |limit: usize| {
        let text = m.text(at, limit);
        let size = (0..limit as i32).find(|&i| m.byte(at + i) == 0)?;
        at += size + 1;
        Some(text)
    };
    let (title, author, _) = (text(64)?, text(64)?, text(384)?);
    let mut voices = [Voice::default(); VOICES];
    for (i, voice) in voices.iter_mut().enumerate() {
        voice.line = m.word(10 + 2 * i as i32);
        if voice.line < at || voice.line >= m.size() {
            return None;
        }
    }
    // Лента голоса до конца: сколько она длится и где её место повтора.
    let (mut again, mut lengths) = (voices, [0; VOICES]);
    for (number, voice) in voices.iter().enumerate() {
        let mut run = *voice;
        while run.next(&m, number, &mut again[number], &mut |_, _, _| {}) {
            if m.broken() || run.tick > HOUR * rate {
                return None;
            }
        }
        lengths[number] = run.tick;
        if m.broken() || run.tick > 0 && again[number].tick >= run.tick {
            return None;
        }
    }
    let longest = (0..VOICES).max_by_key(|&number| lengths[number])?;
    let length = Length { ticks: lengths[longest], again: again[longest].tick, ends: false };
    Track::new(Tfc { memory: Rc::new(m), voices, again, lengths }, Chips::Fm(2), rate, length, title, author)
}
impl Score for Tfc {
    fn tick(&mut self, put: Put) -> Step {
        for (number, voice) in self.voices.iter_mut().enumerate() {
            if self.lengths[number] == 0 {
                continue;
            }
            if voice.tick >= self.lengths[number] {
                *voice = self.again[number];
            }
            voice.next(&self.memory, number, &mut Voice::default(), put);
        }
        if self.memory.broken() { Step::Broken } else { Step::Go }
    }
    fn copy(&self) -> Box<dyn Score> {
        Box::new(self.clone())
    }
}
