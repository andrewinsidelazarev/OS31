//! Pro Tracker 2.
use super::{COMMANDS, Chip, NOISE, Opened, Order, PRO_TRACKER, Rows, SHAPE, Tempo, loudness};
use crate::memory::Memory;

/// Где в файле что лежит.
const SAMPLES: i32 = 3;
const ORNAMENTS: i32 = 67;
const PATTERNS: i32 = 99;
const NAME: i32 = 101;
const ORDER: i32 = 131;

/// Плавный ход тона: его нет, он бесконечный или идёт к ноте.
#[derive(Clone, Copy, Default, PartialEq)]
enum Slide {
    #[default]
    None,
    Free,
    ToNote,
}
#[derive(Clone, Copy, Default)]
struct Voice {
    line: i32,
    /// Орнамент: адрес, длина, место в нём и место повтора.
    ornament: i32,
    ornament_size: u8,
    ornament_at: u8,
    ornament_again: u8,
    sample: i32,
    size: u8,
    at: u8,
    again: u8,
    skip: u8,
    wait: i8,
    volume: i32,
    note: u8,
    target: u8,
    kind: Slide,
    step: i32,
    slide: i16,
    /// Сколько осталось пройти до ноты.
    way: i16,
    noise: i32,
    envelope: bool,
    on: bool,
}
#[derive(Clone)]
struct Pt2 {
    patterns: i32,
    order: Order,
    tempo: Tempo,
    voices: [Voice; 3],
}

pub fn open(m: &mut Memory) -> Option<Opened> {
    let count = fits(m)?;
    let mut voice = Voice { volume: 15, ..Voice::default() };
    voice.take_ornament(m, 0);
    let mut song = Pt2 { patterns: m.word(PATTERNS), order: Order::new(count, m.byte(2)), tempo: Tempo::new(m.byte(0)), voices: [voice; 3] };
    song.lines(m);
    let mut opened = Opened::new(song);
    opened.title = m.text(NAME, 30);
    Some(opened)
}
/// Похож ли файл на песню. Ответ — сколько мест в порядке.
fn fits(m: &Memory) -> Option<i32> {
    let size = m.size();
    if size < 132 {
        return None;
    }
    let patterns = m.word(PATTERNS);
    if patterns > size || m.byte(patterns - 1) != 255 || m.word(SAMPLES) != 0 {
        return None;
    }
    // Первый орнамент пустой: длина один, повтор с нуля, сдвиг ноль.
    let ornament = m.word(ORNAMENTS);
    if m.word(ornament) != 1 || m.byte(ornament + 2) != 0 {
        return None;
    }
    let first = m.word(patterns);
    if first > size || first <= patterns || (first - patterns) % 6 != 2 {
        return None;
    }
    let count = (0..256).take_while(|i| ORDER + i < size && m.byte(ORDER + i) < 128).count() as i32;
    let last = (0..count).map(|i| m.byte(ORDER + i)).max()?;
    if (first - patterns) / 6 != last + 1 {
        return None;
    }
    let ornament = (0..16).rev().map(|i| m.word(ORNAMENTS + 2 * i)).find(|&at| at != 0)?;
    (ornament + m.byte(ornament) + 2 <= size + 1 && !m.bad()).then_some(count)
}

impl Voice {
    fn take_ornament(&mut self, m: &Memory, number: i32) {
        let at = m.word(ORNAMENTS + 2 * number);
        (self.ornament_size, self.ornament_again) = (m.byte(at) as u8, m.byte(at + 1) as u8);
        self.ornament = at + 2;
        self.ornament_at = 0;
    }
    fn start(&mut self, on: bool) {
        (self.at, self.ornament_at, self.slide, self.on) = (0, 0, 0, on);
    }
    fn sound(&mut self, m: &Memory, chip: &mut Chip, number: usize) -> i32 {
        if !self.on {
            chip.volume(number, 0);
            return 0;
        }
        let at = self.sample + i32::from(self.at) * 3;
        let (flags, level) = (m.byte(at), m.byte(at + 1));
        let detune = m.byte(at + 2) + (level << 8 & 0xF00);
        let note = self.note.wrapping_add(m.byte(self.ornament + i32::from(self.ornament_at)) as u8).min(95);
        chip.tone(number, if flags & 4 != 0 { detune } else { -detune } + i32::from(self.slide) + i32::from(PRO_TRACKER[note as usize]) & 0xFFF);
        if self.kind == Slide::ToNote {
            self.way = self.way.wrapping_sub(self.step.abs() as i16);
            if self.way < 0 {
                (self.note, self.kind, self.slide) = (self.target, Slide::None, 0);
            }
        }
        if self.kind != Slide::None {
            self.slide = self.slide.wrapping_add(self.step as i16);
        }
        chip.volume(number, loudness(self.volume, level >> 4, 0) | if self.envelope { 16 } else { 0 });
        if flags & 1 == 0 {
            chip.set(NOISE, (flags >> 3) + self.noise);
        }
        self.at = self.at.wrapping_add(1);
        if self.at == self.size {
            self.at = self.again;
        }
        self.ornament_at = self.ornament_at.wrapping_add(1);
        if self.ornament_at == self.ornament_size {
            self.ornament_at = self.ornament_again;
        }
        flags << 3 & 8 | flags >> 1 & 1
    }
}
impl Pt2 {
    fn lines(&mut self, m: &Memory) {
        let pattern = self.patterns + m.byte(ORDER + self.order.place) * 6;
        for (i, voice) in self.voices.iter_mut().enumerate() {
            voice.line = m.word(pattern + 2 * i as i32);
        }
    }
}
impl Rows for Pt2 {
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
        let mut slides = false;
        for step in 0.. {
            if step == COMMANDS {
                return m.fail();
            }
            let code = m.byte(v.line);
            v.line += 1;
            match code {
                0xE1.. => {
                    let sample = m.word(SAMPLES + 2 * (code - 0xE0));
                    (v.size, v.again) = (m.byte(sample) as u8, m.byte(sample + 1) as u8);
                    v.sample = sample + 2;
                }
                0xE0 => {
                    v.start(false);
                    v.kind = Slide::None;
                    break;
                }
                0x80..=0xDF => {
                    v.start(true);
                    let note = (code - 0x80) as u8;
                    if slides {
                        v.target = note;
                        if v.kind == Slide::Free {
                            v.note = note;
                        }
                    } else {
                        (v.note, v.kind) = (note, Slide::None);
                    }
                    break;
                }
                0x7F => v.envelope = false,
                0x71..=0x7E => {
                    v.envelope = true;
                    chip.set(SHAPE, code - 0x70);
                    chip.envelope(m.word(v.line));
                    v.line += 2;
                }
                0x70 => break,
                0x60..=0x6F => v.take_ornament(m, code - 0x60),
                0x20..=0x5F => v.skip = (code - 0x20) as u8,
                0x10..=0x1F => v.volume = code - 0x10,
                0x0F => {
                    self.tempo.delay = m.byte(v.line) as u8;
                    v.line += 1;
                }
                0x0E => {
                    v.step = m.signed(v.line);
                    v.line += 1;
                    (v.kind, slides) = (Slide::Free, true);
                }
                0x0D => {
                    // За шагом лежит готовая длина пути. Она бывает неверной у первой ноты узора, поэтому считаем сами.
                    v.step = m.signed(v.line).abs();
                    v.line += 3;
                    (v.kind, slides) = (Slide::ToNote, true);
                }
                0x0C => v.kind = Slide::None,
                _ => {
                    v.noise = m.byte(v.line);
                    v.line += 1;
                }
            }
        }
        if slides && v.kind == Slide::ToNote {
            let period = |note: u8| i32::from(PRO_TRACKER[usize::from(note).min(95)]);
            v.way = (period(v.target) - period(v.note)).abs() as i16;
            if v.target > v.note {
                v.step = -v.step;
            }
        }
        v.wait = v.skip as i8;
    }
    fn sound(&mut self, m: &Memory, chip: &mut Chip, voice: usize) -> i32 {
        self.voices[voice].sound(m, chip, voice)
    }
}
