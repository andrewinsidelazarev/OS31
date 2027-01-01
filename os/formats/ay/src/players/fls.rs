//! Flash Tracker — близкий родственник Sound Tracker: ленты команд и образцы у них почти одинаковые.
//!
//! Файл — кусок памяти, вырезанный из ZX Spectrum вместе с адресами: таблицы указывают туда, где песня лежала тогда, а сам этот
//! адрес нигде не записан. Поэтому его подбираем: пробуем адреса подряд и берём первый, при котором все таблицы сходятся.
use super::{COMMANDS, Chip, ENVELOPE, NOISE, Opened, Order, Rows, SHAPE, SOUND_TRACKER, Tempo};
use crate::memory::Memory;

/// Записи об образцах — по четыре байта, об узорах — по шесть. Образец — 32 шага по три байта.
const SAMPLE: i32 = 4;
const PATTERN: i32 = 6;
const STEPS: i32 = 32;

#[derive(Clone, Copy, Default)]
struct Voice {
    line: i32,
    /// Запись об образце.
    sample: i32,
    /// Орнамент — на сколько полутонов отойти от ноты на каждом шаге образца. `None` — нет его.
    ornament: Option<i32>,
    note: u8,
    at: i32,
    /// Сколько тиков осталось до конца образца; меньше нуля — голос молчит.
    left: i32,
    skip: u8,
    wait: i8,
    envelope: bool,
}
#[derive(Clone)]
struct Fls {
    /// С этого адреса песня лежала в памяти.
    base: i32,
    positions: i32,
    ornaments: i32,
    samples: i32,
    order: Order,
    tempo: Tempo,
    voices: [Voice; 3],
}

pub fn open(m: &mut Memory) -> Option<Opened> {
    let base = base(m)?;
    let [positions, ornaments, samples] = [0, 2, 4].map(|at| m.word(at) - base);
    // Впереди порядка — темп; за последним местом — ноль.
    let count = (1..=256).find(|&i| m.byte(positions + i) == 0)? - 1;
    if count == 0 || m.bad() {
        return None;
    }
    let voice = Voice { sample: samples, left: -1, ..Voice::default() };
    let mut song = Fls { base, positions, ornaments, samples, order: Order::new(count, 0), tempo: Tempo::new(m.byte(positions)), voices: [voice; 3] };
    song.lines(m);
    (!m.bad()).then(|| Opened::new(song))
}
/// С какого адреса лежала песня.
fn base(m: &Memory) -> Option<i32> {
    let [positions, ornaments, samples] = [0, 2, 4].map(|at| m.word(at));
    if ornaments < 16 || positions < samples || (positions - samples) % SAMPLE != 0 {
        return None;
    }
    (0..=ornaments - 16).rev().find(|&base| {
        let answer = fits(m, base, samples - base);
        !m.broken() && answer
    })
}
fn fits(m: &Memory, base: i32, samples: i32) -> bool {
    let size = m.size();
    if samples < 8 || samples + SAMPLE > size {
        return false;
    }
    // Последний орнамент кончается там, где начинается первый образец: орнамент — тоже 32 шага.
    let (first, ornament) = (m.word(samples + 2) - base, m.word(samples - 2) - base);
    if !(8..size).contains(&first) || ornament < 6 || first - ornament != STEPS {
        return false;
    }
    // Лента первого голоса кончается байтом 255, и сразу за ним начинается лента второго.
    let (one, two) = (m.word(PATTERN) - base, m.word(PATTERN + 2) - base);
    if !(21..size).contains(&one) || !(22..size).contains(&two) || m.byte(one - 1) != 0 {
        return false;
    }
    let mut at = one;
    while at < two && m.byte(at) != 255 {
        at += if (0x82..=0x8E).contains(&m.byte(at)) { 2 } else { 1 };
    }
    at == two - 1
}

impl Fls {
    fn lines(&mut self, m: &Memory) {
        let pattern = m.byte(self.positions + 1 + self.order.place) * PATTERN;
        for (i, voice) in self.voices.iter_mut().enumerate() {
            voice.line = m.word(pattern + 2 * i as i32) - self.base;
        }
    }
}
impl Rows for Fls {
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
                    (v.note, v.left, v.at) = (code as u8, STEPS, 0);
                    break;
                }
                0x60..=0x6F => v.sample = self.samples + (code - 0x60) * SAMPLE,
                0x70 => (v.ornament, v.envelope) = (None, false),
                0x71..=0x7F => (v.ornament, v.envelope) = (Some(m.word(self.ornaments + (code - 0x71) * 2) - self.base), false),
                0x80 => {
                    v.left = -1;
                    break;
                }
                0x81 => break,
                0x82..=0x8E => {
                    chip.set(SHAPE, code - 0x80);
                    chip.set(ENVELOPE, m.byte(v.line));
                    v.line += 1;
                    (v.ornament, v.envelope) = (None, true);
                }
                _ => v.skip = code.wrapping_sub(0xA1) as u8,
            }
        }
        v.wait = v.skip as i8;
    }
    fn sound(&mut self, m: &Memory, chip: &mut Chip, voice: usize) -> i32 {
        let v = &mut self.voices[voice];
        if v.left >= 0 {
            v.left -= 1;
            if v.left == 0 {
                // Образец сыгран. Есть у него место повтора — идём оттуда, нет — голос замолкает.
                let again = m.byte(v.sample);
                (v.at, v.left) = if again != 0 { (again - 1 & 31, m.byte(v.sample + 1)) } else { (v.at, -1) };
            }
        }
        if v.left < 0 {
            chip.volume(voice, 0);
            return 0;
        }
        let at = m.word(v.sample + 2) - self.base + v.at * 3;
        let (level, flags) = (m.byte(at), m.byte(at + 1));
        if flags & 0x80 == 0 {
            chip.set(NOISE, flags);
        }
        let shift = v.ornament.map_or(0, |ornament| m.byte(ornament + v.at));
        let note = v.note.wrapping_add(shift as u8).min(95);
        let detune = m.byte(at + 2) + ((level & 0xF0) << 4);
        chip.tone(voice, i32::from(SOUND_TRACKER[note as usize]) + if flags & 0x20 != 0 { detune } else { -detune });
        chip.volume(voice, level & 15 | if v.envelope { 16 } else { 0 });
        v.at = v.at + 1 & 31;
        flags >> 4 & 8 | flags >> 6 & 1
    }
}
