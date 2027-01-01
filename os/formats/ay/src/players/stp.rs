//! Sound Tracker Pro.
use super::{COMMANDS, Chip, ENVELOPE, NOISE, Opened, Order, Rows, SHAPE, SOUND_TRACKER, Tempo};
use crate::memory::Memory;

/// Так программа KSA подписывает песню: дальше стоит название.
const SIGN: &[u8] = b"KSA SOFTWARE COMPILATION OF ";

#[derive(Clone, Copy, Default)]
struct Voice {
    line: i32,
    ornament: i32,
    ornament_size: u8,
    ornament_at: u8,
    ornament_again: u8,
    sample: i32,
    size: u8,
    at: u8,
    again: u8,
    /// На сколько тише образца.
    quieter: i32,
    skip: u8,
    wait: i8,
    note: u8,
    slide: i16,
    slide_step: i32,
    envelope: bool,
    on: bool,
}
#[derive(Clone)]
struct Stp {
    positions: i32,
    patterns: i32,
    ornaments: i32,
    samples: i32,
    /// На сколько полутонов поднять весь узор.
    higher: u8,
    order: Order,
    tempo: Tempo,
    voices: [Voice; 3],
}

pub fn open(m: &mut Memory) -> Option<Opened> {
    if !fits(m) {
        return None;
    }
    let (positions, patterns, ornaments, samples) = (m.word(1), m.word(3), m.word(5), m.word(7));
    let mut voice = Voice::default();
    voice.take_sample(m, samples);
    voice.take_ornament(m, ornaments);
    let order = Order::new(m.byte(positions), m.byte(positions + 1));
    let mut song = Stp { positions, patterns, ornaments, samples, higher: 0, order, tempo: Tempo::new(m.byte(0)), voices: [voice; 3] };
    song.lines(m);
    let mut opened = Opened::new(song);
    if m.says(10, SIGN) {
        opened.title = m.text(38, 25);
    }
    Some(opened)
}
/// Похож ли файл на песню. Программа, собравшая её для игры, записывала в таблицы адреса в памяти Spectrum: их пересчитываем на
/// начало файла.
fn fits(m: &mut Memory) -> bool {
    let size = m.size();
    if size < 10 {
        return false;
    }
    let (positions, patterns, ornaments, samples) = (m.word(1), m.word(3), m.word(5), m.word(7));
    let end = samples + 30;
    if patterns >= ornaments || (ornaments - patterns) % 6 != 0 || samples - ornaments != 0x20 || end > size + 1 {
        return false;
    }
    if m.byte(positions) * 2 + 2 + positions != patterns {
        return false;
    }
    if m.byte(9) == 0 {
        let base = m.word(patterns) - if m.says(10, SIGN) { 10 + 53 } else { 10 };
        if base < 0 {
            return false;
        }
        for i in 0..(end - patterns) / 2 {
            m.set_word(patterns + i * 2, m.word(patterns + i * 2) - base);
        }
    }
    // Первый орнамент кончает собой узоры: перед ним стоит ноль.
    m.word(m.word(ornaments) - 1) == 0 && !m.bad()
}

impl Voice {
    fn take_sample(&mut self, m: &Memory, table: i32) {
        let at = m.word(table);
        (self.again, self.size, self.sample) = (m.byte(at) as u8, m.byte(at + 1) as u8, at + 2);
    }
    fn take_ornament(&mut self, m: &Memory, table: i32) {
        let at = m.word(table);
        (self.ornament_again, self.ornament_size, self.ornament) = (m.byte(at) as u8, m.byte(at + 1) as u8, at + 2);
    }
}
impl Stp {
    fn lines(&mut self, m: &Memory) {
        let place = self.positions + 2 + self.order.place * 2;
        let pattern = self.patterns + m.byte(place);
        self.higher = m.byte(place + 1) as u8;
        for (i, voice) in self.voices.iter_mut().enumerate() {
            voice.line = m.word(pattern + 2 * i as i32);
        }
    }
}
impl Rows for Stp {
    fn tempo(&mut self) -> &mut Tempo {
        &mut self.tempo
    }
    fn order(&self) -> &Order {
        &self.order
    }
    fn due(&mut self, voice: usize) -> bool {
        let voice = &mut self.voices[voice];
        voice.wait = voice.wait.wrapping_sub(1);
        voice.wait < 0
    }
    fn over(&self, m: &Memory) -> bool {
        m.byte(self.voices[0].line) == 0
    }
    fn next(&mut self, m: &Memory) -> bool {
        let again = self.order.next();
        self.lines(m);
        again
    }
    fn commands(&mut self, m: &Memory, chip: &mut Chip, voice: usize) {
        let v = &mut self.voices[voice];
        for step in 0.. {
            if step == COMMANDS {
                return m.fail();
            }
            let code = m.byte(v.line);
            v.line += 1;
            match code {
                0 => {}
                1..=0x60 => {
                    v.note = (code - 1) as u8;
                    (v.at, v.ornament_at, v.slide, v.on) = (0, 0, 0, true);
                    break;
                }
                0x61..=0x6F => v.take_sample(m, self.samples + (code - 0x61) * 2),
                0x70..=0x7F => {
                    v.take_ornament(m, self.ornaments + (code - 0x70) * 2);
                    (v.envelope, v.slide_step) = (false, 0);
                }
                0x80..=0xBF => v.skip = (code - 0x80) as u8,
                0xC0..=0xCF => {
                    if code != 0xC0 {
                        chip.set(SHAPE, code - 0xC0);
                        chip.set(ENVELOPE, m.byte(v.line));
                        v.line += 1;
                    }
                    (v.envelope, v.slide_step) = (true, 0);
                    (v.ornament_again, v.ornament_size) = (0, 1);
                }
                0xD0..=0xDF => {
                    v.on = false;
                    break;
                }
                0xE0..=0xEF => break,
                0xF0 => {
                    v.slide_step = m.signed(v.line);
                    v.line += 1;
                }
                _ => v.quieter = code - 0xF1,
            }
        }
        v.wait = v.skip as i8;
    }
    fn sound(&mut self, m: &Memory, chip: &mut Chip, voice: usize) -> i32 {
        let v = &mut self.voices[voice];
        if !v.on {
            chip.volume(voice, 0);
            return 9;
        }
        v.slide = v.slide.wrapping_add(v.slide_step as i16);
        let shift = if v.envelope { 0 } else { m.byte(v.ornament + i32::from(v.ornament_at)) as u8 };
        let note = v.note.wrapping_add(self.higher).wrapping_add(shift).min(95);
        let at = v.sample + i32::from(v.at) * 4;
        let (level, flags) = (m.byte(at), m.byte(at + 1));
        chip.tone(voice, i32::from(SOUND_TRACKER[note as usize]) + i32::from(v.slide) + m.word(at + 2));
        chip.volume(voice, ((level & 15) - v.quieter).max(0) | if flags & 1 != 0 && v.envelope { 16 } else { 0 });
        if level & 0x80 == 0 {
            chip.set(NOISE, flags >> 1);
        }
        v.ornament_at = v.ornament_at.wrapping_add(1);
        if v.ornament_at >= v.ornament_size {
            v.ornament_at = v.ornament_again;
        }
        v.at = v.at.wrapping_add(1);
        if v.at >= v.size {
            v.at = v.again;
            v.on = v.again < 128; // повторять нечего — голос смолкает
        }
        level >> 4 & 9
    }
}
