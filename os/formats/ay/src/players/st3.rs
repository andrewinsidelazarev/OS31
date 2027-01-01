//! Sound Tracker 3 — песни, которые собрала его программа.
//!
//! Подписи у файла нет, поэтому пробуем этот разборщик последним и строго проверяем всё, на что указывает заголовок.
use super::{COMMANDS, Chip, MIXER, NOISE, Opened, Order, Player, SHAPE, SOUND_TRACKER, Tempo};
use crate::memory::Memory;
use os::alloc::boxed::Box;

const POSITIONS: i32 = 1;
const SAMPLES: i32 = 3;
const ORNAMENTS: i32 = 5;
const PATTERNS: i32 = 7;
const SIGN: &[u8] = b"KSA SOFTWARE COMPILATION OF";

#[derive(Clone, Copy, Default)]
struct Voice {
    line: i32,
    skip: i32,
    wait: i32,
    note: i32,
    sample: i32,
    ornament: i32,
    at: i32,
    /// Сколько тиков осталось до конца образца; меньше нуля — голос молчит.
    left: i32,
    envelope: bool,
}
#[derive(Clone)]
struct St3 {
    order: Order,
    tempo: Tempo,
    row: i32,
    higher: i32,
    voices: [Voice; 3],
}

pub fn open(m: &mut Memory) -> Option<Opened> {
    if m.size() < 9 || !(1..=32).contains(&m.byte(0)) {
        return None;
    }
    let count = m.byte(m.word(POSITIONS));
    let voice = Voice { ornament: object(m, ORNAMENTS, 0), left: -1, ..Voice::default() };
    let mut song = St3 { order: Order::new(count, 0), tempo: Tempo::new(m.byte(0)), row: 0, higher: 0, voices: [voice; 3] };
    song.lines(m);
    if count == 0 || m.bad() {
        return None;
    }
    let mut opened = Opened::new(song);
    if m.says(9, SIGN) {
        opened.title = m.text(36, 27);
    }
    Some(opened)
}
/// Адрес образца или орнамента: таблица начинается с их количества.
fn object(m: &Memory, table: i32, number: i32) -> i32 {
    let table = m.word(table);
    if number >= m.byte(table) {
        m.fail();
    }
    m.word(table + 1 + 2 * number)
}

impl St3 {
    fn lines(&mut self, m: &Memory) {
        let place = m.word(POSITIONS) + 1 + 2 * self.order.place;
        self.higher = m.signed(place);
        let pattern = m.byte(place + 1);
        if pattern % 6 != 0 {
            return m.fail();
        }
        for (i, voice) in self.voices.iter_mut().enumerate() {
            voice.line = m.word(m.word(PATTERNS) + pattern + 2 * i as i32);
            (voice.skip, voice.wait) = (0, 0);
        }
        self.row = 0;
    }
}
impl Voice {
    fn commands(&mut self, m: &Memory, chip: &mut Chip) {
        for step in 0.. {
            if step == COMMANDS {
                return m.fail();
            }
            let code = m.byte(self.line);
            self.line += 1;
            match code {
                0..=0x5F => {
                    (self.note, self.at, self.left) = (code, 0, 32);
                    break;
                }
                0x60..=0x6F => self.sample = object(m, SAMPLES, code - 0x60),
                0x70..=0x7F => (self.ornament, self.envelope) = (object(m, ORNAMENTS, code - 0x70), false),
                0x80 => {
                    self.left = -1;
                    break;
                }
                0x81 => break,
                0x82 => (self.ornament, self.envelope) = (object(m, ORNAMENTS, 0), false),
                0x83..=0x8E => {
                    self.ornament = object(m, ORNAMENTS, 0);
                    chip.set(SHAPE, code - 0x80);
                    chip.envelope(m.byte(self.line));
                    self.line += 1;
                    self.envelope = true;
                }
                _ => self.skip = code - 0xA1 & 255,
            }
        }
        self.wait = self.skip;
    }
    /// Один тик голоса. Ответ — что у него выключить: бит 0 — тон, бит 3 — шум.
    fn sound(&mut self, m: &Memory, chip: &mut Chip, number: usize, higher: i32) -> i32 {
        if self.left >= 0 {
            self.left -= 1;
            self.at = self.at + 1 & 31;
            if self.left == 0 {
                let again = if self.sample != 0 { m.byte(self.sample) } else { 0 };
                if again != 0 {
                    self.at = again & 31;
                    self.left = (again + m.byte(self.sample + 1)).min(32) - again + 1;
                } else {
                    self.left = -1;
                }
            }
        }
        if self.left < 0 || self.sample == 0 {
            chip.volume(number, 0);
            return 0;
        }
        let step = self.at - 1 & 31;
        let at = self.sample + 2 + 4 * step;
        let flags = m.byte(at + 2);
        let note = self.note + m.signed(self.ornament + step) + higher;
        chip.tone(number, i32::from(SOUND_TRACKER[note.clamp(0, 95) as usize]) + m.signed_word(at));
        chip.volume(number, flags & 15 | if self.envelope { 16 } else { 0 });
        if flags & 128 == 0 {
            chip.set(NOISE, m.byte(at + 3));
        }
        flags >> 4 & 9
    }
}
impl Player for St3 {
    fn tick(&mut self, m: &Memory, chips: &mut [Chip]) -> bool {
        let chip = &mut chips[0];
        let mut again = false;
        if self.tempo.row() {
            if self.row >= 64 || self.voices[0].wait == 0 && m.byte(self.voices[0].line) == 255 {
                again = self.order.next();
                self.lines(m);
            }
            for voice in &mut self.voices {
                if voice.wait > 0 {
                    voice.wait -= 1;
                } else {
                    voice.commands(m, chip);
                }
            }
            self.row += 1;
            self.tempo.start();
        }
        let higher = self.higher;
        let off = (0..3).fold(0, |off, i| off | m.forgive(|| self.voices[i].sound(m, chip, i, higher)) << i);
        chip.set(MIXER, off);
        again
    }
    fn place(&self) -> i32 {
        self.order.place
    }
    fn copy(&self) -> Box<dyn Player> {
        Box::new(self.clone())
    }
}
