//! Pro Tracker 1.
use super::{COMMANDS, Chip, NOISE, Opened, Order, PRO_TRACKER, Rows, SHAPE, Tempo, loudness};
use crate::memory::Memory;

/// Где в файле что лежит.
const SAMPLES: i32 = 3;
const ORNAMENTS: i32 = 35;
const PATTERNS: i32 = 67;
const NAME: i32 = 69;
const ORDER: i32 = 99;

#[derive(Clone, Copy, Default)]
struct Voice {
    line: i32,
    ornament: i32,
    sample: i32,
    /// Длина образца, место в нём и место, с которого он повторяется.
    size: u8,
    at: u8,
    again: u8,
    skip: u8,
    wait: i8,
    volume: i32,
    note: u8,
    envelope: bool,
    on: bool,
}
#[derive(Clone)]
struct Pt1 {
    patterns: i32,
    order: Order,
    tempo: Tempo,
    voices: [Voice; 3],
}

pub fn open(m: &mut Memory) -> Option<Opened> {
    let count = fits(m)?;
    let voice = Voice { ornament: m.word(ORNAMENTS), volume: 15, ..Voice::default() };
    let mut song = Pt1 { patterns: m.word(PATTERNS), order: Order::new(count, m.byte(2)), tempo: Tempo::new(m.byte(0)), voices: [voice; 3] };
    song.lines(m);
    let mut opened = Opened::new(song);
    opened.title = m.text(NAME, 30);
    Some(opened)
}
/// Похож ли файл на песню. Ответ — сколько мест в порядке: в заголовке это число бывает неверным.
fn fits(m: &Memory) -> Option<i32> {
    let size = m.size();
    if size < 0x66 {
        return None;
    }
    let patterns = m.word(PATTERNS);
    let table = |from: i32| (0..16).map(move |i| m.word(from + 2 * i));
    let last_sample = table(SAMPLES).max()?;
    let first_ornament = table(ORNAMENTS).filter(|&at| at != 0).min()?;
    let last_ornament = table(ORNAMENTS).max()?;
    if patterns >= size || first_ornament < 0x67 || last_sample < 0x67 || last_sample >= size || last_ornament + 64 > size + 1 {
        return None;
    }
    if last_sample + m.byte(last_sample) * 3 + 2 != first_ornament {
        return None;
    }
    // Порядок кончается байтом 255, и сразу за ним идут узоры.
    let end = (ORDER..=patterns).find(|&at| m.byte(at) == 255)?;
    (end + 1 == patterns && end > ORDER && !m.bad()).then_some(end - ORDER)
}

impl Pt1 {
    fn lines(&mut self, m: &Memory) {
        let pattern = self.patterns + m.byte(ORDER + self.order.place) * 6;
        for (i, voice) in self.voices.iter_mut().enumerate() {
            voice.line = m.word(pattern + 2 * i as i32);
        }
    }
}
impl Voice {
    fn sound(&mut self, m: &Memory, chip: &mut Chip, number: usize) -> i32 {
        if !self.on {
            chip.volume(number, 0);
            return 0;
        }
        let note = self.note.wrapping_add(m.byte(self.ornament + i32::from(self.at)) as u8).min(95);
        let at = self.sample + i32::from(self.at) * 3;
        let (level, flags) = (m.byte(at), m.byte(at + 1));
        let detune = (level << 4 & 0xF00) + m.byte(at + 2);
        chip.tone(number, i32::from(PRO_TRACKER[note as usize]) + i32::from(note == 46) + if flags & 32 != 0 { detune } else { -detune } & 0xFFF);
        chip.volume(number, loudness(self.volume, level & 15, 128) | if self.envelope { 16 } else { 0 });
        if flags & 128 == 0 {
            chip.set(NOISE, flags);
        }
        self.at = self.at.wrapping_add(1);
        if self.at == self.size {
            self.at = self.again;
        }
        flags >> 4 & 8 | flags >> 6 & 1
    }
}
impl Rows for Pt1 {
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
        m.byte(self.voices[0].line) == 255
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
                0..=0x5F => {
                    (v.note, v.on, v.at) = (code as u8, true, 0);
                    break;
                }
                0x60..=0x6F => {
                    let sample = m.word(SAMPLES + 2 * (code - 0x60));
                    (v.size, v.again) = (m.byte(sample) as u8, m.byte(sample + 1) as u8);
                    v.sample = sample + 2;
                }
                0x70..=0x7F => v.ornament = m.word(ORNAMENTS + 2 * (code - 0x70)),
                0x80 => {
                    v.on = false;
                    break;
                }
                0x81 => v.envelope = false,
                0x82..=0x8F => {
                    v.envelope = true;
                    chip.set(SHAPE, code - 0x81);
                    chip.envelope(m.word(v.line));
                    v.line += 2;
                }
                0x90 => break,
                0x91..=0xA0 => self.tempo.delay = (code - 0x91) as u8,
                0xA1..=0xB0 => v.volume = code - 0xA1,
                _ => v.skip = (code - 0xB1) as u8,
            }
        }
        v.wait = v.skip as i8;
    }
    fn sound(&mut self, m: &Memory, chip: &mut Chip, voice: usize) -> i32 {
        self.voices[voice].sound(m, chip, voice)
    }
}
