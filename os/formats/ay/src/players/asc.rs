//! ASC Sound Master.
//!
//! Файл: темп, место повтора, адреса трёх таблиц (узоры, образцы, орнаменты), порядок. Все адреса внутри таблиц считаются от начала
//! своей таблицы. У первых версий редактора места повтора не было: файл тот же, только без второго байта.
use super::{COMMANDS, Chip, ENVELOPE, NOISE, Opened, Order, Rows, SHAPE, SOUND_MASTER, Tempo};
use crate::memory::Memory;

#[derive(Clone, Copy, Default)]
struct Voice {
    /// Где читать следующую команду узора.
    line: i32,
    /// Начало образца, где он сейчас и куда вернётся.
    sample: [i32; 3],
    ornament: [i32; 3],
    note: u8,
    /// Сдвиги ноты орнаментом и периода образцом копятся от тика к тику.
    shift: u8,
    detune: i32,
    /// Через сколько строк следующая команда и сколько осталось.
    skip: u8,
    wait: i8,
    noise_start: i32,
    noise: i32,
    volume: i32,
    /// Насколько громче или тише записанного в образце.
    louder: i32,
    /// Плавная громкость: раз во сколько тиков и в какую сторону.
    fade: u8,
    fade_left: u8,
    /// Плавный ход тона.
    slide: i16,
    slide_step: i16,
    slide_ticks: u8,
    envelope: bool,
    on: bool,
    finished: bool,
    /// Нота отпущена: образец больше не возвращается к началу круга, а доигрывает до конца.
    released: bool,
}
#[derive(Clone)]
struct Asc {
    patterns: i32,
    samples: i32,
    ornaments: i32,
    order: Order,
    tempo: Tempo,
    voices: [Voice; 3],
}

pub fn open(m: &mut Memory) -> Option<Opened> {
    if !fits(m, 1) {
        return open_old(m);
    }
    let asc = Asc {
        patterns: m.word(2),
        samples: m.word(4),
        ornaments: m.word(6),
        order: Order::new(m.byte(8), m.byte(1)),
        tempo: Tempo::new(m.byte(0)),
        voices: [Voice::default(); 3],
    };
    let mut opened = Opened::new(asc.started(m));
    if asc_text(m) {
        opened.title = m.text(m.word(2) - 44, 20);
        opened.author = m.text(m.word(2) - 20, 20);
    }
    Some(opened)
}
/// Между порядком и узорами редактор оставляет 63 байта: «ASM COMPILATION OF», название, «BY», автор.
fn asc_text(m: &Memory) -> bool {
    m.word(2) - m.byte(8) == 72
}
/// Песня первых версий: вставляем недостающий байт, и она становится обычной.
pub fn open_old(m: &mut Memory) -> Option<Opened> {
    if !fits(m, 0) {
        return None;
    }
    m.insert(1, 0);
    for at in [2, 4, 6] {
        m.set_word(at, m.word(at) + 1);
    }
    open(m)
}
/// Похож ли файл на песню. `extra` — есть ли в заголовке место повтора.
fn fits(m: &Memory, extra: i32) -> bool {
    let size = m.size();
    if size < 9 {
        return false;
    }
    let [patterns, samples, ornaments] = [1, 3, 5].map(|at| m.word(at + extra));
    let count = m.byte(7 + extra);
    let gap = patterns - count;
    if (if extra == 0 { gap != 8 } else { !(9..=72).contains(&gap) }) || patterns > size || samples > size || ornaments > size {
        return false;
    }
    if m.word(samples) != 0x40 || m.word(ornaments) != 0x40 {
        return false;
    }
    let last = (0..count).map(|i| m.byte(8 + extra + i)).max().unwrap_or(0);
    if m.word(patterns) != (last + 1) * 6 {
        return false;
    }
    let mut end = m.word(ornaments + 0x40 - 2) + ornaments;
    while end < size && end < 65535 && m.byte(end) & 0x40 == 0 {
        end += 2;
    }
    end < size && end <= 65534 && !m.bad()
}

impl Asc {
    fn started(mut self, m: &Memory) -> Asc {
        self.lines(m);
        self
    }
    /// Взять ленты голосов из узора на текущем месте.
    fn lines(&mut self, m: &Memory) {
        let pattern = self.patterns + 6 * m.byte(self.order.place + 9);
        for (i, voice) in self.voices.iter_mut().enumerate() {
            voice.line = m.word(pattern + 2 * i as i32) + self.patterns & 0xFFFF;
        }
    }
}
impl Voice {
    fn sound(&mut self, m: &Memory, chip: &mut Chip, number: usize) -> i32 {
        if self.finished || !self.on {
            chip.volume(number, 0);
            return 0;
        }
        if self.fade_left != 0 {
            if self.fade_left >= 16 {
                self.fade_left -= 8;
                self.louder -= i32::from(self.louder > 15) - i32::from(self.louder < -15);
            } else {
                if self.fade_left & 1 != 0 {
                    self.louder -= i32::from(self.louder > -15);
                } else {
                    self.louder += i32::from(self.louder < 15);
                }
                self.fade_left = self.fade;
            }
        }
        let at = self.sample[1];
        let (flags, tone, level) = (m.byte(at), m.signed(at + 1), m.byte(at + 2));
        if flags & 128 != 0 {
            self.sample[2] = at;
        }
        if flags & 96 == 32 {
            self.finished = true;
        }
        self.detune = self.detune + tone & 0xFFFF;
        let by_envelope = level & 6 == 2;
        match level & 6 {
            4 => self.louder -= i32::from(self.louder > -15),
            6 => self.louder += i32::from(self.louder < 15),
            _ => {}
        }
        let mut volume = (self.louder + (level >> 4)).clamp(0, 15) * (self.volume + 1) >> 4;
        let quiet_noise = level & 8 != 0;
        let small = (flags << 27) >> 27; // пять битов со знаком
        if by_envelope && quiet_noise {
            chip.set(ENVELOPE, i32::from(chip.regs[ENVELOPE]) + small);
        } else {
            self.noise += small;
        }
        self.sample[1] += 3;
        if flags & 64 != 0 {
            if !self.released {
                self.sample[1] = self.sample[2];
            } else if flags & 32 != 0 {
                self.finished = true;
            }
        }
        let at = self.ornament[1];
        let flags = m.byte(at);
        if flags & 128 != 0 {
            self.ornament[2] = at;
        }
        self.shift = self.shift.wrapping_add(m.byte(at + 1) as u8);
        self.noise = self.noise + flags & 31;
        self.ornament[1] = if flags & 64 != 0 { self.ornament[2] } else { at + 2 };
        if !quiet_noise {
            chip.set(NOISE, i32::from(self.slide >> 8) + self.noise);
        }
        let note = (self.note.wrapping_add(self.shift) as i8).clamp(0, 0x55);
        chip.tone(number, i32::from(SOUND_MASTER[note as usize]) + self.detune + i32::from(self.slide) / 16 & 0xFFF);
        if self.slide_ticks != 0 {
            if self.slide_ticks as i8 > 0 {
                self.slide_ticks -= 1;
            }
            self.slide = self.slide.wrapping_add(self.slide_step);
        }
        if self.envelope && by_envelope {
            volume |= 16;
        }
        chip.volume(number, volume);
        level & 9
    }
}
impl Rows for Asc {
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
        self.voices.iter_mut().for_each(|voice| voice.noise_start = 0);
        again
    }
    fn commands(&mut self, m: &Memory, chip: &mut Chip, voice: usize) {
        let v = &mut self.voices[voice];
        let (mut keep_sample, mut keep_ornament) = (false, false);
        v.slide_ticks = 0;
        v.fade_left = 0;
        for step in 0.. {
            if step == COMMANDS {
                return m.fail();
            }
            let code = m.byte(v.line);
            let value = m.byte(v.line + 1);
            match code {
                0..=0x55 => {
                    v.note = code as u8;
                    v.line += 1;
                    v.noise = v.noise_start;
                    if v.slide_ticks as i8 <= 0 {
                        v.slide = 0;
                    }
                    if !keep_sample {
                        v.louder = 0;
                        v.detune = 0;
                        v.sample[1] = v.sample[0];
                        (v.on, v.finished, v.released) = (true, false, false);
                    }
                    if !keep_ornament {
                        v.ornament[1] = v.ornament[0];
                        v.shift = 0;
                    }
                    if v.envelope {
                        chip.set(ENVELOPE, value);
                        v.line += 1;
                    }
                    break;
                }
                0x56..=0x5D => {
                    v.line += 1;
                    break;
                }
                0x5E => {
                    v.released = true;
                    v.line += 1;
                    break;
                }
                0x5F => {
                    v.on = false;
                    v.line += 1;
                    break;
                }
                0x60..=0x9F => v.skip = (code - 0x60) as u8,
                0xA0..=0xBF => v.sample[0] = m.word((code - 0xA0) * 2 + self.samples) + self.samples & 0xFFFF,
                0xC0..=0xDF => v.ornament[0] = m.word((code - 0xC0) * 2 + self.ornaments) + self.ornaments & 0xFFFF,
                0xE0 => (v.volume, v.envelope) = (15, true),
                0xE1..=0xEF => (v.volume, v.envelope) = (code - 0xE0, false),
                0xF0 => {
                    v.line += 1;
                    v.noise_start = value;
                }
                0xF1 => keep_sample = true,
                0xF2 => keep_ornament = true,
                0xF3 => (keep_sample, keep_ornament) = (true, true),
                0xF4 => {
                    v.line += 1;
                    self.tempo.delay = value as u8;
                }
                0xF5 | 0xF6 => {
                    v.line += 1;
                    let step = i16::from(value as i8) * 16;
                    v.slide_step = if code == 0xF5 { -step } else { step };
                    v.slide_ticks = 255;
                }
                0xF7 | 0xF9 => {
                    // Прийти к ноте, которая стоит следом, за столько тиков.
                    v.line += 1;
                    keep_sample |= code == 0xF7;
                    let sliding = i32::from(v.slide) / 16;
                    let next = m.byte(v.line + 1);
                    let way = if next < 0x56 {
                        let from = i32::from(SOUND_MASTER[v.note as usize]) - i32::from(SOUND_MASTER[next as usize]);
                        from + if code == 0xF7 { sliding } else { 0 }
                    } else {
                        sliding
                    };
                    let (way, ticks) = (i32::from((way << 4) as i16), i32::from(value as i8));
                    if ticks != 0 {
                        v.slide_step = (-way / ticks) as i16;
                        v.slide = (way - way % ticks) as i16;
                    }
                    v.slide_ticks = value as u8;
                }
                0xF8 | 0xFA | 0xFC | 0xFE => chip.set(SHAPE, code - 0xF0),
                0xFB => {
                    v.line += 1;
                    v.fade = if value & 32 == 0 { (value << 3) as u8 } else { ((value << 3 ^ 0xF8) + 9) as u8 };
                    v.fade_left = v.fade;
                }
                _ => {}
            }
            v.line += 1;
        }
        v.wait = v.skip as i8;
    }
    fn sound(&mut self, m: &Memory, chip: &mut Chip, voice: usize) -> i32 {
        self.voices[voice].sound(m, chip, voice)
    }
}
