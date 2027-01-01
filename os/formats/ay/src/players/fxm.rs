//! FXM — язык, на котором писал музыку для своих игр чех Франтишек Фука (Fuxoft).
//!
//! Песни здесь нет ни узоров, ни порядка. У каждого голоса своя программа: ноты с длинами, а между ними — переходы, повторы,
//! подпрограммы и сдвиги на другую высоту. Тембр ноты — маленькая программа для громкости, мелодический узор на ней — ещё одна,
//! для высоты. Голоса друг о друге не знают; общий у них только шум.
use super::{COMMANDS, Chip, MIXER, NOISE, Opened, Player};
use crate::{memory::Memory, tracks::Length};
use os::alloc::{boxed::Box, collections::BTreeMap, vec::Vec};

/// Периоды нот, начиная с самой низкой.
const NOTES: [u16; 84] = [
    0xFBF, 0xEDC, 0xE07, 0xD3D, 0xC7F, 0xBCC, 0xB22, 0xA82, 0x9EB, 0x95D, 0x8D6, 0x857, 0x7DF, 0x76E, 0x703, 0x69F, 0x640, 0x5E6, 0x591, 0x541, 0x4F6, 0x4AE,
    0x46B, 0x42C, 0x3F0, 0x3B7, 0x382, 0x34F, 0x320, 0x2F3, 0x2C8, 0x2A1, 0x27B, 0x257, 0x236, 0x216, 0x1F8, 0x1DC, 0x1C1, 0x1A8, 0x190, 0x179, 0x164, 0x150,
    0x13D, 0x12C, 0x11B, 0x10B, 0xFC, 0xEE, 0xE0, 0xD4, 0xC8, 0xBD, 0xB2, 0xA8, 0x9F, 0x96, 0x8D, 0x85, 0x7E, 0x77, 0x70, 0x6A, 0x64, 0x5E, 0x59, 0x54, 0x4F,
    0x4B, 0x47, 0x43, 0x3F, 0x3B, 0x38, 0x35, 0x32, 0x2F, 0x2D, 0x2A, 0x28, 0x25, 0x23, 0x21,
];
/// Глубже программы друг в друга не вкладывают.
const DEEPEST: usize = 64;
/// Так на стопке помечен счётчик повторов: адреса такими большими не бывают.
const COUNT: u16 = 0x8000;
/// «Повторить 99 раз» пишут, когда хотят «без конца».
const FOREVER: u16 = COUNT + 48;

#[derive(Clone, Default)]
struct Voice {
    line: i32,
    /// Куда вернуться и сколько раз ещё повторить.
    stack: Vec<u16>,
    /// Тиков до следующей ноты.
    wait: u16,
    /// На сколько полутонов сдвинуты все ноты.
    shift: u8,
    note: u8,
    period: u16,
    /// Что выключить: бит 0 — гудок, бит 3 — шум.
    off: u8,
    /// Программы тембра и узора: откуда начинать и где мы сейчас.
    volumes: i32,
    volumes_at: i32,
    ornament: i32,
    ornament_at: i32,
    volume: u8,
    volume_wait: u8,
    /// Тембр на новой ноте не начинать заново; `begun` — он уже начат.
    flowing: bool,
    begun: bool,
    /// Узор считает в нотах, а не в периодах.
    by_notes: bool,
}
#[derive(Clone)]
struct Fxm {
    base: i32,
    /// Какие биты шума складываются: у AY их пять.
    noise_bits: u8,
    noise: u8,
    voices: [Voice; 3],
}
/// Файл `.fxm`: подпись, адрес, с которого песня лежала в памяти, и она сама.
pub fn open(m: &mut Memory) -> Option<Opened> {
    m.says(0, b"FXSM").then(|| open_at(m, 6, m.word(4), 31))?
}
/// Песня лежит с байта `at`, а в памяти лежала с `address`.
pub fn open_at(m: &Memory, at: i32, address: i32, noise_bits: u8) -> Option<Opened> {
    let mut song = Fxm { base: address - at, noise_bits, noise: 0, voices: Default::default() };
    for (i, voice) in song.voices.iter_mut().enumerate() {
        *voice = Voice { line: m.word(at + 2 * i as i32) - song.base, wait: 1, off: 8, ..Voice::default() };
    }
    (!m.bad()).then(|| Opened::new(song))
}
fn period(note: u8) -> u16 {
    NOTES.get(usize::from(note).wrapping_sub(1)).copied().unwrap_or(0)
}

impl Voice {
    fn pop(&mut self, m: &Memory) -> u16 {
        self.stack.pop().unwrap_or_else(|| {
            m.fail();
            0
        })
    }
    fn push(&mut self, m: &Memory, value: i32) {
        if self.stack.len() == DEEPEST {
            m.fail();
        } else {
            self.stack.push(value as u16);
        }
    }
    /// Прочитать программу до ноты или паузы. Ответ — нота, а если это пауза, то ноль.
    fn read(&mut self, m: &Memory, base: i32, noise: &mut u8, noise_bits: u8) -> u8 {
        for _ in 0..COMMANDS {
            let code = m.byte(self.line);
            let (byte, word) = (|| m.byte(self.line + 1), || m.word(self.line + 1));
            let mut size = 1;
            match code {
                0..=0x54 => {
                    self.wait = byte() as u16;
                    if self.wait == 0 {
                        self.wait = 256;
                    }
                    self.line += 2;
                    return if code == 0 { 0 } else { (code as u8).wrapping_add(self.shift) };
                }
                0x80 => {
                    self.line = word() - base;
                    continue;
                }
                0x81 => {
                    let to = word() - base;
                    self.push(m, self.line + 3);
                    self.line = to;
                    continue;
                }
                0x82 => {
                    let count = byte();
                    self.push(m, count | i32::from(COUNT));
                    self.push(m, self.line + 2);
                    size = 2;
                }
                0x83 => {
                    let (begin, left) = (self.pop(m), (self.pop(m) as u8).wrapping_sub(1));
                    if left != 0 {
                        self.push(m, i32::from(left) | i32::from(COUNT));
                        self.push(m, begin.into());
                        self.line = begin.into();
                        continue;
                    }
                }
                0x84 => (*noise, size) = (byte() as u8, 2),
                0x85 => (self.off, size) = (byte() as u8 & 9, 2),
                0x86 => (self.ornament, size) = (word() - base, 3),
                0x87 => (self.volumes, size) = (word() - base, 3),
                0x88 => (self.shift, size) = (byte() as u8, 2),
                0x89 => {
                    self.line = self.pop(m).into();
                    continue;
                }
                0x8A => (self.flowing, self.begun) = (true, false),
                0x8B => (self.flowing, self.begun) = (false, false),
                0x8C => size = 3, // программа на Z80: её не выполняем
                0x8D => (*noise, size) = (noise.wrapping_add(byte() as u8) & noise_bits, 2),
                0x8E => (self.shift, size) = (self.shift.wrapping_add(byte() as u8), 2),
                0x8F => self.push(m, self.shift.into()),
                0x90 => self.shift = self.pop(m) as u8,
                _ => {}
            }
            self.line += size;
        }
        m.fail();
        0
    }
    /// Следующая громкость из программы тембра.
    fn next_volume(&mut self, m: &Memory, base: i32) {
        for _ in 0..COMMANDS {
            let code = m.byte(self.volumes_at);
            match code {
                0x80 => self.volumes_at = m.word(self.volumes_at + 1) - base,
                0..=0x1D => {
                    (self.volume, self.volume_wait) = (code as u8, m.byte(self.volumes_at + 1) as u8);
                    self.volumes_at += 2;
                    return;
                }
                _ => {
                    (self.volume, self.volume_wait) = ((code as u8).wrapping_sub(0x32), 1);
                    self.volumes_at += 1;
                    return;
                }
            }
        }
        m.fail();
    }
    /// Следующий шаг узора: сдвинуть высоту.
    fn next_shift(&mut self, m: &Memory, base: i32) {
        for _ in 0..COMMANDS {
            let code = m.byte(self.ornament_at);
            self.ornament_at += 1;
            match code {
                0x80 => self.ornament_at = m.word(self.ornament_at) - base,
                0x82 => self.by_notes = true,
                0x83 => self.by_notes = false,
                0x84 => self.off ^= 9,
                _ if self.by_notes => {
                    self.note = self.note.wrapping_add(code as u8);
                    self.period = period(self.note);
                    return;
                }
                _ => {
                    self.period = self.period.wrapping_add_signed((code as i8).into());
                    return;
                }
            }
        }
        m.fail();
    }
    /// Один тик: записать тон и громкость.
    fn tick(&mut self, m: &Memory, base: i32, noise: &mut u8, noise_bits: u8, chip: &mut Chip, voice: usize) {
        self.wait -= 1;
        let new = self.wait == 0;
        let mut begun = false;
        if new {
            self.note = self.read(m, base, noise, noise_bits);
            self.period = period(self.note);
            self.by_notes &= self.note == 0;
            self.ornament_at = self.ornament;
            if !self.begun {
                (self.begun, begun) = (self.flowing, true);
                self.volumes_at = self.volumes;
            }
        }
        // Звук ноты не беда, если его программа уведёт мимо файла: лишь бы сами ноты шли.
        m.forgive(|| {
            self.volume_wait = self.volume_wait.wrapping_sub(1);
            if begun || self.volume_wait == 0 {
                self.next_volume(m, base);
            }
            if !new && self.period != 0 {
                self.next_shift(m, base);
            }
        });
        chip.volume(voice, if self.period == 0 { 0 } else { i32::from(self.volume & 15) });
        chip.tone(voice, self.period.into());
    }
}
impl Fxm {
    /// Где программы голосов и что у них в запасе — от этого зависит всё, что будет дальше. Чтобы не хранить тысячи таких списков,
    /// из каждого делаем одно число: у разных списков оно разное.
    fn state(&self) -> u64 {
        let mut sum = 0xCBF2_9CE4_8422_2325_u64;
        let mut add = |value: u16| sum = (sum ^ u64::from(value)).wrapping_mul(0x0100_0000_01B3).rotate_left(23);
        for voice in &self.voices {
            [voice.line as u16, voice.wait, voice.shift.into(), voice.stack.len() as u16].into_iter().for_each(&mut add);
            voice.stack.iter().for_each(|&value| add(if value >= COUNT { value.min(FOREVER) } else { value }));
        }
        sum
    }
}
impl Player for Fxm {
    fn tick(&mut self, m: &Memory, chips: &mut [Chip]) -> bool {
        let chip = &mut chips[0];
        for (number, voice) in self.voices.iter_mut().enumerate() {
            voice.tick(m, self.base, &mut self.noise, self.noise_bits, chip, number);
        }
        chip.set(NOISE, self.noise.into());
        chip.set(MIXER, self.voices.iter().enumerate().fold(0, |off, (number, voice)| off | i32::from(voice.off & 9) << number));
        false
    }
    fn place(&self) -> i32 {
        0
    }
    /// Конца у такой песни нет: каждый голос сам прыгает назад. Песня повторяется, когда все три голоса разом окажутся там, где уже
    /// были. Если после этого ни один не играет, она просто кончилась.
    fn own_length(&self, m: &Memory, limit: u32) -> Option<Option<Length>> {
        Some(self.measure(m, limit))
    }
    fn copy(&self) -> Box<dyn Player> {
        Box::new(self.clone())
    }
}
impl Fxm {
    fn measure(&self, m: &Memory, limit: u32) -> Option<Length> {
        /// Повтор короче секунды — это голоса замолчали и ждут.
        const SHORT: u32 = 50;
        let (mut run, mut seen, mut chips) = (self.clone(), BTreeMap::new(), [Chip::new()]);
        // Когда каждый голос впервые прыгнул назад: если общего повтора нет, по этому судим о длине.
        let (mut turned, mut last, mut sounded) = ([None; 3], 0, 0);
        for tick in 0..=limit {
            let lines: [i32; 3] = core::array::from_fn(|i| run.voices[i].line);
            let read = run.voices.iter().any(|voice| voice.wait == 1);
            run.tick(m, &mut chips);
            if m.broken() {
                return (tick > 5 * SHORT).then_some(Length { ticks: tick, again: 0, ends: true });
            }
            if (8..11).any(|register| chips[0].regs[register] != 0) {
                sounded = tick + 1;
            }
            if !read {
                continue;
            }
            for (i, voice) in run.voices.iter().enumerate() {
                let outer = voice.stack.is_empty() || voice.stack.len() == 2 && voice.stack[0] >= FOREVER;
                if voice.line < lines[i] && outer {
                    turned[i] = turned[i].or(Some(tick));
                    last = last.max(turned[i].unwrap_or(0));
                }
            }
            if let Some(begin) = seen.insert(run.state(), tick) {
                let silent = sounded <= begin;
                return Some(if silent || tick - begin < SHORT {
                    Length { ticks: sounded.max(1), again: 0, ends: true }
                } else {
                    Length { ticks: tick, again: begin, ends: false }
                });
            }
        }
        turned.iter().all(Option::is_some).then_some(Length { ticks: last, again: 0, ends: true })
    }
}
