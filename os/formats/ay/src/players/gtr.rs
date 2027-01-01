//! Global Tracker.
use super::{COMMANDS, Chip, MIXER, NOISE, Opened, Order, PRO_TRACKER, Player, SHAPE, Tempo};
use crate::memory::Memory;
use os::alloc::boxed::Box;

const VERSION: i32 = 4;
const BASE: i32 = 5;
const TITLE: i32 = 7;
const SAMPLES: i32 = 39;
const ORNAMENTS: i32 = 69;
const PATTERNS: i32 = 101;
const COUNT: i32 = 293;
const AGAIN: i32 = 294;
const ORDER: i32 = 295;
/// Больше строк в узоре не бывает.
const ROWS: i32 = 64;

#[derive(Clone, Copy, Default)]
struct Voice {
    line: i32,
    skip: i32,
    wait: i32,
    note: i32,
    sample: i32,
    at: i32,
    ornament: i32,
    ornament_at: i32,
    quieter: i32,
    on: bool,
    envelope: bool,
}
#[derive(Clone)]
struct Gtr {
    order: Order,
    tempo: Tempo,
    row: i32,
    rows: i32,
    voices: [Voice; 3],
}

pub fn open(m: &mut Memory) -> Option<Opened> {
    if m.size() <= ORDER || !m.says(1, b"GTR") || m.byte(COUNT) == 0 || m.byte(AGAIN) >= m.byte(COUNT) || m.byte(0) == 0 {
        return None;
    }
    let mut song = Gtr { order: Order::new(m.byte(COUNT), m.byte(AGAIN)), tempo: Tempo::new(m.byte(0)), row: 0, rows: 0, voices: [Voice::default(); 3] };
    song.lines(m);
    let mut opened = Opened::new(song);
    opened.title = m.text(TITLE, 32);
    Some(opened)
}
/// Адрес из таблицы: в файле записаны адреса памяти Spectrum. Ноль — такого образца или орнамента нет.
fn address(m: &Memory, at: i32) -> i32 {
    match m.word(at) {
        0 => 0,
        address if address < m.word(BASE) => {
            m.fail();
            0
        }
        address => address - m.word(BASE),
    }
}

impl Gtr {
    fn lines(&mut self, m: &Memory) {
        let pattern = m.byte(ORDER + self.order.place);
        if pattern % 6 != 0 || pattern >= 192 {
            return m.fail();
        }
        for (i, voice) in self.voices.iter_mut().enumerate() {
            voice.line = address(m, PATTERNS + pattern + 2 * i as i32);
            (voice.skip, voice.wait) = (0, 0);
        }
        self.row = 0;
        self.rows = self.length(m);
    }
    /// Сколько строк в узоре: он кончается байтом 255 в ленте первого голоса. Идём по лентам, ничего не играя.
    fn length(&self, m: &Memory) -> i32 {
        let old = m.byte(VERSION) == 0x10;
        let mut voices = self.voices;
        let mut row = 0;
        while row < ROWS {
            let skip = voices.iter().map(|voice| voice.wait).min().unwrap_or(0);
            voices.iter_mut().for_each(|voice| voice.wait -= skip);
            row += skip;
            if voices[0].wait == 0 && m.byte(voices[0].line) == 255 {
                return row.max(4);
            }
            for v in &mut voices {
                if v.wait > 0 {
                    v.wait -= 1;
                    continue;
                }
                v.skip = 0;
                for step in 0.. {
                    if step == COMMANDS {
                        m.fail();
                        return ROWS;
                    }
                    let code = m.byte(v.line);
                    v.line += 1;
                    match code {
                        0..=0x5F | 0xD0..=0xDF => break,
                        0x80..=0xBF => v.skip = code - 0x80,
                        0xC0..=0xCF => v.line += 1,
                        0xE0 if !old => break,
                        _ => {}
                    }
                }
                v.wait = v.skip;
            }
            row += 1;
        }
        row
    }
    fn commands(&mut self, m: &Memory, chip: &mut Chip, voice: usize) {
        let old = m.byte(VERSION) == 0x10;
        let v = &mut self.voices[voice];
        v.skip = 0;
        for step in 0.. {
            if step == COMMANDS {
                return m.fail();
            }
            let code = m.byte(v.line);
            v.line += 1;
            match code {
                0..=0x5F => {
                    (v.note, v.on, v.at, v.ornament_at) = (code, true, 0, 0);
                    break;
                }
                0x60..=0x6F => v.sample = code - 0x60,
                0x70..=0x7F => {
                    (v.ornament, v.ornament_at) = (code - 0x70, 0);
                    v.envelope &= old;
                }
                0x80..=0xBF => v.skip = code - 0x80,
                0xC0..=0xCF => {
                    chip.set(SHAPE, code - 0xC0);
                    chip.envelope(m.byte(v.line));
                    v.line += 1;
                    v.envelope = true;
                }
                0xD0..=0xDF => break,
                0xE0 => {
                    v.on = false;
                    if !old {
                        break;
                    }
                }
                0xE1..=0xEF => v.quieter = 0xEF - code,
                _ => {}
            }
        }
        v.wait = v.skip;
    }
}
impl Voice {
    /// Один тик голоса. Ответ — что у него выключить, и шум.
    fn sound(&mut self, m: &Memory, chip: &mut Chip, number: usize) -> (i32, i32) {
        if !self.on {
            chip.volume(number, 0);
            return (9, 0);
        }
        if self.sample >= 15 {
            m.fail();
            return (9, 0);
        }
        let sample = address(m, SAMPLES + 2 * self.sample);
        let ornament = address(m, ORNAMENTS + 2 * self.ornament);
        let shift = if ornament != 0 { m.signed(ornament + 2 + (self.ornament_at & 255)) } else { 0 };
        let mut period = PRO_TRACKER[(self.note + shift).clamp(0, 95) as usize].into();
        let (mut flags, mut level, mut size) = (0x60, 0, 1);
        if sample != 0 {
            // Длина записана в байтах, а шаг образца — четыре байта. Ноль значит 256.
            size = m.byte(sample + 1);
            if size % 4 != 0 {
                m.fail();
            }
            size = if size == 0 { 64 } else { size / 4 };
            let at = sample + 2 + 4 * (self.at % 64);
            (level, flags) = (m.byte(at), m.byte(at + 1));
            period += m.word(at + 2);
        }
        chip.tone(number, period);
        chip.volume(number, (level - self.quieter).max(0) & 15 | if self.envelope && flags & 128 != 0 { 16 } else { 0 });
        self.at += 1;
        if self.at >= size {
            self.at = if sample != 0 { m.byte(sample) / 4 } else { 0 };
        }
        self.ornament_at += 1;
        if self.ornament_at >= if ornament != 0 { m.byte(ornament + 1) } else { 0 } {
            self.ornament_at = if ornament != 0 { m.byte(ornament) } else { 0 };
        }
        (flags >> 5 & 1 | flags >> 3 & 8, flags & 31)
    }
}
impl Player for Gtr {
    fn tick(&mut self, m: &Memory, chips: &mut [Chip]) -> bool {
        let chip = &mut chips[0];
        let mut again = false;
        if self.tempo.row() {
            if self.row >= self.rows {
                again = self.order.next();
                self.lines(m);
            }
            for i in 0..3 {
                if self.voices[i].wait > 0 {
                    self.voices[i].wait -= 1;
                } else {
                    self.commands(m, chip, i);
                }
            }
            self.row += 1;
            self.tempo.start();
        }
        let (mut off, mut noise) = (0, 0);
        for (i, voice) in self.voices.iter_mut().enumerate() {
            let (quiet, hiss) = m.forgive(|| voice.sound(m, chip, i));
            off |= quiet << i;
            noise |= hiss;
        }
        chip.set(MIXER, off);
        chip.set(NOISE, noise);
        again
    }
    fn place(&self) -> i32 {
        self.order.place
    }
    fn copy(&self) -> Box<dyn Player> {
        Box::new(self.clone())
    }
}
