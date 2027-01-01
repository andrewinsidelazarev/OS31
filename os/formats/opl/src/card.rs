//! Настоящая карта Evo вместо микросхем из чисел. Карта — всегда OPL3 или MoonSound (OPL4), а песни бывают и для старых микросхем: их записи
//! переводим.
use crate::{chips::Kind, regs::Regs, sketch::Sketch};
use os::{abi::*, alloc::vec::Vec, codec::Out};

pub struct Card {
    kind: Kind,
    /// Микросхем в песне две: первая — левая и живёт в первой половине карты, вторая — правая и во второй.
    pair: bool,
    /// Что стоит в регистрах карты: повторять ей то же самое незачем. `None` — неизвестно что.
    told: [Option<u8>; 512],
    /// Клавиши, отпущенные в этот миг: регистр и биты.
    released: Vec<(usize, u8)>,
    /// На сколько ступеней по 0,75 дБ песня приглушена.
    fade: u8,
}
impl Card {
    pub fn new(kind: Kind, pair: bool) -> Card {
        Card { kind, pair, told: [None; 512], released: Vec::new(), fade: 0 }
    }
    /// О регистрах карты больше ничего не известно.
    pub fn forget(&mut self) {
        self.told = [None; 512];
        self.released.clear();
        self.fade = 0;
    }
    /// Что должно стоять в регистре карты, если в регистре песни — это число. `None` — такое карте не нужно.
    fn translate(&self, regs: &Regs, chip: usize, index: usize) -> Option<(usize, u8)> {
        let mut value = regs.bytes[index];
        let (half, register) = (index >> 8, index & 0xFF);
        if half == 0 && matches!(register, 2..=4) {
            return None; // таймеры
        }
        if matches!(register, 0x40..=0x55) && register & 7 < 6 {
            // Приглушаем только слышные операторы: остальные делают не громкость, а окраску.
            let place = register & 31;
            let (voice, operator) = (half * 9 + place / 8 * 3 + place % 8 % 3, place % 8 / 3);
            let heard = if regs.taken(voice) { regs.heard(voice - 3) >> 2 } else { regs.heard(voice) };
            if heard >> operator & 1 != 0 {
                value = value & 0xC0 | (value & 63).saturating_add(self.fade).min(63);
            }
        }
        if matches!(self.kind, Kind::Opl3 | Kind::Opl4) {
            return Some((index, value));
        }
        match register {
            0x08 | 0xBD if chip != 0 => return None, // у карты они одни на обе половины
            0x08 => value &= 0x40,
            0x00..=0x1F => return None, // проверка, таймеры, а у Y8950 — записанный звук
            // Старые микросхемы о сторонах не знают, а карта без них молчит.
            0xC0..=0xC8 => value = value & 15 | if self.pair { 0x10 << chip } else { 0x30 },
            0xE0..=0xF5 => value = if self.kind == Kind::Opl2 && regs.bytes[1] & 0x20 != 0 { value & 3 } else { 0 },
            _ => {}
        }
        Some((chip << 8 | index, value))
    }
    fn send(out: &mut Out, index: usize, value: u8) {
        out.chip(if index < 256 { SOUND_OPL0 } else { SOUND_OPL1 }, index as u8, value);
    }
    fn put(&mut self, out: &mut Out, index: usize, value: u8) {
        let told = self.told[index].replace(value);
        if told == Some(value) {
            return;
        }
        let keys = match index & 0xFF {
            0xBD => 31,
            0xB0..=0xB8 => 0x20,
            _ => 0,
        };
        if let Some(told) = told.filter(|_| keys != 0) {
            // Ноту отпустили и тут же взяли снова. Микросхема смотрит на клавиши раз в 20 мкс и может отпускания не заметить: подержим его.
            if self.released.iter().any(|&(place, gone)| place == index && value & gone != 0) {
                (0..3).for_each(|_| Card::send(out, index, told));
                self.released.retain(|&(place, _)| place != index);
            }
            if told & !value & keys != 0 {
                self.released.push((index, told & !value & keys));
            }
        }
        Card::send(out, index, value);
    }
    /// В регистр песни записали: рассказать карте.
    pub fn set(&mut self, out: &mut Out, sketches: &[Sketch], chip: usize, half: u8, register: u8, value: u8) {
        if half == 2 {
            out.chip(SOUND_WAVE, register, value);
            return;
        }
        let regs = &sketches[chip].regs;
        let index = regs.index(half, register);
        let old = !matches!(self.kind, Kind::Opl3 | Kind::Opl4);
        if register == 1 && old {
            // Разрешили или запретили выбирать волны.
            self.group(out, regs, chip, 0xE0..0xF6);
        } else if let Some((index, value)) = self.translate(regs, chip, index) {
            self.put(out, index, value);
        }
    }
    fn group(&mut self, out: &mut Out, regs: &Regs, chip: usize, registers: core::ops::Range<usize>) {
        for index in registers {
            if let Some((index, value)) = self.translate(regs, chip, index) {
                self.put(out, index, value);
            }
        }
    }
    /// Рассказать карте всё: песня началась или мы пришли в её середину.
    pub fn all(&mut self, out: &mut Out, sketches: &[Sketch]) {
        self.forget();
        let new = matches!(self.kind, Kind::Opl3 | Kind::Opl4);
        if !new {
            self.put(out, 0x105, 1); // стороны есть только у новых возможностей OPL3
            self.put(out, 0x104, 0);
        }
        for (chip, sketch) in sketches.iter().enumerate() {
            let halves: &[usize] = if new { &[0x100, 0] } else { &[0] };
            // Клавиши — последними: ноты зазвучат, когда всё остальное уже на месте.
            let groups = [1..9, 0x20..0xA0, 0xC0..0xF6, 0xA0..0xB0, 0xB0..0xBE];
            for (group, half) in groups.into_iter().flat_map(|group| halves.iter().map(move |half| (group.clone(), half))) {
                if group.start == 0xB0 {
                    self.keys(out, sketch, chip, half);
                } else {
                    self.group(out, &sketch.regs, chip, group.start + half..group.end + half);
                }
            }
            let Some(waves) = &sketch.waves else { continue };
            let mut put = |register: usize| {
                if let Some(value) = waves[register] {
                    out.chip(SOUND_WAVE, register as u8, value);
                }
            };
            [2, 0xF8, 0xF9].into_iter().for_each(&mut put);
            // Номер звука — первым: по нему карта сама заполняет остальные регистры голоса.
            for voice in 0..24 {
                [0x20, 0x08, 0x38, 0x50, 0x80, 0x98, 0xB0, 0xC8, 0xE0, 0x68].into_iter().for_each(|group| put(group + voice));
            }
        }
    }
    /// Нажать клавиши — но не те, чьи ноты уже отзвучали: они бы зазвучали заново.
    fn keys(&mut self, out: &mut Out, sketch: &Sketch, chip: usize, half: &usize) {
        for index in half + 0xB0..half + 0xBE {
            let Some((place, mut value)) = self.translate(&sketch.regs, chip, index) else { continue };
            if index & 15 < 9 && sketch.level(half / 256 * 9 + index % 16) == 0 {
                value &= !0x20;
            }
            self.put(out, place, value);
        }
    }
    /// Приглушить песню.
    pub fn fade(&mut self, out: &mut Out, sketches: &[Sketch], fade: u8) {
        if core::mem::replace(&mut self.fade, fade) != fade {
            for (chip, sketch) in sketches.iter().enumerate() {
                self.group(out, &sketch.regs, chip, 0x40..0x56);
                if matches!(self.kind, Kind::Opl3 | Kind::Opl4) {
                    self.group(out, &sketch.regs, chip, 0x140..0x156);
                }
            }
        }
    }
    pub fn wait(&mut self, out: &mut Out, units: u32) {
        self.released.clear();
        out.wait(units);
    }
}
