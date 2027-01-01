//! Pro Sound Creator.
//!
//! Порядка с номерами здесь нет: подряд лежат записи по восемь байтов — длина узора и ленты трёх голосов. За последней стоит адрес, с
//! которого песня повторяется.
use super::{COMMANDS, Chip, MIXER, NOISE, Opened, Player, SHAPE, SOUND_MASTER, Tempo};
use crate::memory::Memory;
use os::alloc::boxed::Box;

const TITLE: i32 = 25;
const AUTHOR: i32 = 49;
const PATTERNS: i32 = 71;
const DELAY: i32 = 73;
const ORNAMENTS: i32 = 74;
const SAMPLES: i32 = 76;

#[derive(Clone, Copy, Default)]
struct Voice {
    line: i32,
    ornament: i32,
    ornament_at: u8,
    ornament_again: u8,
    sample: i32,
    at: u8,
    again: u8,
    wait: i8,
    note: u8,
    noise: u8,
    /// Громкость ноты; сколько тиков между её переменами, сколько осталось и в какую сторону.
    volume: i32,
    first_volume: i32,
    fade: u8,
    fade_left: u8,
    fade_step: i32,
    period: i32,
    detune: i32,
    slide: i16,
    slide_step: i16,
    slides: bool,
    /// Ход идёт к ноте и на ней кончится.
    to_note: bool,
    envelope: bool,
    on: bool,
    ornament_on: bool,
    /// Нота отпущена: образец и орнамент больше не повторяются.
    released: bool,
    ornament_released: bool,
}
#[derive(Clone)]
struct Psc {
    ornaments: i32,
    place: i32,
    rows: u8,
    tempo: Tempo,
    noise: u8,
    voices: [Voice; 3],
}

pub fn open(m: &mut Memory) -> Option<Opened> {
    if !fits(m) {
        return None;
    }
    let ornaments = m.word(ORNAMENTS);
    let voice = Voice { sample: m.word(SAMPLES) + SAMPLES, ornament: m.word(ornaments) + ornaments, wait: 1, ..Voice::default() };
    let mut opened = Opened::new(Psc { ornaments, place: m.word(PATTERNS), rows: 1, tempo: Tempo::new(m.byte(DELAY)), noise: 0, voices: [voice; 3] });
    opened.title = m.text(TITLE, 20);
    opened.author = m.text(AUTHOR, 20);
    Some(opened)
}
fn fits(m: &Memory) -> bool {
    let size = m.size();
    if size < SAMPLES + 2 {
        return false;
    }
    let ornaments = m.word(ORNAMENTS);
    if ornaments >= size || !(SAMPLES + 2..=SAMPLES + 64).contains(&ornaments) || ornaments % 2 != 0 {
        return false;
    }
    let first = m.word(SAMPLES) + SAMPLES + 4;
    let ornament = m.word(ornaments) + ornaments;
    let last = m.word(ornaments - 2) + SAMPLES;
    if first + 1 > size || ornament >= size || last >= size || ornament - last < 8 || (ornament - last) % 6 != 2 {
        return false;
    }
    // Первый образец кончается ровно там, где начинается второй, а если он один — где начинаются орнаменты.
    let mut end = first;
    while end < size && m.byte(end) & 32 != 0 {
        end += 6;
    }
    if end >= size || if ornaments > SAMPLES + 2 { end + 3 != m.word(SAMPLES + 2) + SAMPLES } else { end + 4 != ornament } {
        return false;
    }
    let mut at = m.word(PATTERNS) + 1;
    if at + 10 >= size || m.byte(at) == 255 {
        return false;
    }
    while at + 2 <= size && m.byte(at) != 255 {
        at += 8;
    }
    at + 2 <= size && !m.bad()
}

impl Psc {
    fn commands(&mut self, m: &Memory, chip: &mut Chip, number: usize) {
        let v = &mut self.voices[number];
        let (mut note, mut volume, mut slide, mut to_note, mut fade, mut stop, mut no_ornament) = (false, false, false, false, None, false, false);
        for step in 0.. {
            if step == COMMANDS {
                return m.fail();
            }
            let code = m.byte(v.line);
            let value = m.byte(v.line + 1);
            v.line += 1;
            match code {
                0xC0.. => {
                    v.wait = (code - 0xBF) as i8;
                    break;
                }
                0xA0..=0xBF => v.ornament = m.word(self.ornaments + (code - 0xA0) * 2) + self.ornaments,
                0x80..=0x9F => v.sample = m.word(SAMPLES + (code - 0x80) * 2) + SAMPLES,
                0x7E | 0x7F => {}
                0x6B | 0x6C => {
                    v.line += 1;
                    v.slide_step = if code == 0x6B { value as i16 } else { -i16::from(value as i8) };
                    slide = true;
                }
                0x6D => {
                    v.line += 1;
                    v.slide_step = value as i16;
                    to_note = true;
                }
                0x6E => {
                    v.line += 1;
                    self.tempo.delay = value as u8;
                }
                0x6F => {
                    v.line += 1;
                    no_ornament = true;
                }
                0x70 => {
                    v.line += 1;
                    fade = Some(value);
                }
                0x71 => {
                    v.line += 1;
                    v.ornament_released = true;
                }
                0x7A => {
                    // Огибающей и шумом всей песни правит только средний голос.
                    v.line += 1;
                    if number == 1 {
                        chip.set(SHAPE, value);
                        chip.envelope(m.word(v.line));
                        v.line += 2;
                    }
                }
                0x7B => {
                    v.line += 1;
                    if number == 1 {
                        self.noise = value as u8;
                    }
                }
                0x7C => {
                    (note, volume, slide, to_note, fade, no_ornament) = (false, false, false, false, None, false);
                    stop = true;
                }
                0x7D => v.released = true,
                0x58..=0x66 => (v.first_volume, v.envelope, volume) = (code - 0x57, false, true),
                0x57 => (v.first_volume, v.envelope, volume) = (15, true, true),
                0..=0x56 => {
                    v.note = code as u8;
                    (note, volume) = (true, true);
                }
                _ => v.line += 1,
            }
        }
        if note {
            (v.on, v.ornament_on, v.released, v.ornament_released, v.slides) = (true, true, false, false, false);
            (v.detune, v.slide, v.noise, v.fade_left, v.at, v.ornament_at) = (0, 0, 0, 0, 0, 0);
        }
        if volume {
            v.volume = v.first_volume;
        }
        if slide {
            (v.to_note, v.slides) = (false, true);
        }
        if to_note {
            v.slide = (v.period - i32::from(SOUND_MASTER[usize::from(v.note).min(85)])) as i16;
            if v.slide >= 0 {
                v.slide_step = -v.slide_step;
            }
            (v.to_note, v.slides) = (true, true);
        }
        if let Some(value) = fade {
            let down = value & 0x40 != 0;
            v.fade = if down { ((value | 128) as i8).unsigned_abs() } else { value as u8 };
            v.fade_step = if down { -1 } else { 1 };
            v.fade_left = v.fade;
        }
        if stop {
            (v.on, v.ornament_on, v.released, v.ornament_released, v.slides) = (false, false, false, false, false);
        }
        if no_ornament {
            v.ornament_on = false;
        }
    }
}
/// Кусок образца или орнамента сыгран: идти дальше, вернуться к началу круга или кончить. Снятый бит 128 — здесь начало круга,
/// снятый 64 — конец круга, снятый 32 — конец совсем.
fn step(flags: i32, at: &mut u8, again: &mut u8, released: &mut bool, on: &mut bool) {
    if flags & 128 == 0 {
        *again = *at;
    }
    if flags & 64 == 0 && !*released {
        *at = *again;
        return;
    }
    if flags & 64 == 0 {
        *released = false;
    }
    if flags & 32 == 0 {
        *on = false;
    }
    *at = at.wrapping_add(1);
}
impl Voice {
    /// Один тик голоса. Ответ — что у него выключить: бит 0 — тон, бит 3 — шум.
    fn sound(&mut self, m: &Memory, chip: &mut Chip, number: usize) -> i32 {
        if !self.on {
            chip.volume(number, 0);
            return 0;
        }
        if self.ornament_on {
            let at = self.ornament + i32::from(self.ornament_at) * 2;
            let flags = m.byte(at);
            self.noise = self.noise.wrapping_add(flags as u8);
            let mut note = self.note.wrapping_add(m.byte(at + 1) as u8);
            if note >= 128 {
                note = note.wrapping_add(0x56);
            }
            if note > 0x55 {
                note -= 0x56;
            }
            self.note = note.min(0x55);
            step(flags, &mut self.ornament_at, &mut self.ornament_again, &mut self.ornament_released, &mut self.ornament_on);
        }
        let at = self.sample + i32::from(self.at) * 6;
        self.detune = self.detune + m.word(at) & 0xFFFF;
        self.period = i32::from(SOUND_MASTER[usize::from(self.note).min(85)]) + self.detune;
        if self.slides {
            self.slide = self.slide.wrapping_add(self.slide_step);
            let (now, step) = (self.slide, self.slide_step);
            if self.to_note && (now < 0 && step <= 0 || now >= 0 && step >= 0) {
                self.slides = false;
            }
            self.period += i32::from(now);
        }
        self.period &= 0xFFF;
        chip.tone(number, self.period);
        let flags = m.byte(at + 4);
        let mut louder = (flags >> 1 & 1) - (flags >> 2 & 1);
        if self.fade_left > 0 {
            self.fade_left -= 1;
            if self.fade_left == 0 {
                louder += self.fade_step;
                self.fade_left = self.fade;
            }
        }
        self.volume = (self.volume + louder).clamp(0, 15);
        let by_envelope = self.envelope && flags & 16 == 0;
        chip.volume(number, (self.volume + 1) * (m.byte(at + 3) & 15) >> 4 | if by_envelope { 16 } else { 0 });
        if by_envelope && flags & 8 != 0 {
            chip.envelope(chip.envelope_period() + m.signed(at + 2));
        } else {
            self.noise = self.noise.wrapping_add(m.byte(at + 2) as u8);
            if flags & 8 == 0 {
                chip.set(NOISE, self.noise.into());
            }
        }
        step(flags, &mut self.at, &mut self.again, &mut self.released, &mut self.on);
        flags & 9
    }
}
impl Player for Psc {
    fn tick(&mut self, m: &Memory, chips: &mut [Chip]) -> bool {
        let chip = &mut chips[0];
        let mut again = false;
        if self.tempo.row() {
            self.rows = self.rows.wrapping_sub(1);
            if self.rows == 0 {
                if m.byte(self.place + 1) == 255 {
                    (self.place, again) = (m.word(self.place + 2), true);
                }
                self.rows = m.byte(self.place + 1) as u8;
                for (i, voice) in self.voices.iter_mut().enumerate() {
                    (voice.line, voice.wait) = (m.word(self.place + 2 + 2 * i as i32), 1);
                }
                self.place += 8;
            }
            for i in 0..3 {
                self.voices[i].wait = self.voices[i].wait.wrapping_sub(1);
                if self.voices[i].wait == 0 {
                    self.commands(m, chip, i);
                }
            }
            self.voices.iter_mut().for_each(|voice| voice.noise = voice.noise.wrapping_add(self.noise));
            self.tempo.start();
        }
        let off = (0..3).fold(0, |off, i| off | m.forgive(|| self.voices[i].sound(m, chip, i)) << i);
        chip.set(MIXER, off);
        again
    }
    fn place(&self) -> i32 {
        self.place
    }
    fn copy(&self) -> Box<dyn Player> {
        Box::new(self.clone())
    }
}
