//! Песня: файл, в котором записано, что и когда писать в регистры микросхем. Нот в нём нет: это снято с играющей программы.
use crate::{chips::Part, dro, imf, moon, tags, vgm};
use core::ops::Range;
use os::alloc::{string::String, vec::Vec};

/// Что в песне дальше.
pub enum Step {
    /// Микросхема песни, её половина (третья — волны OPL4), регистр и число.
    Write(u8, u8, u8, u8),
    /// Подождать столько единиц времени.
    Wait(u32),
    /// Положить в память микросхемы звуки: в ПЗУ ли, с какого места, какой кусок файла.
    Load(u8, bool, usize, Range<usize>),
    End,
}
/// Место в песне.
#[derive(Clone, Copy, Default)]
pub struct Place {
    pub at: usize,
    /// Какую половину микросхемы выбрали: только в старых DRO.
    pub half: u8,
}
pub enum Format {
    Vgm(vgm::Chips),
    Dro(dro::Codes),
    Imf,
    /// Лента с песней MoonBlaster. Второй круг записан на ней отдельно: здесь — где он начинается.
    Moon(Option<usize>),
}
pub struct Score {
    pub data: Vec<u8>,
    pub format: Format,
    /// Где в файле команды.
    pub commands: Range<usize>,
    /// С какого места песня повторяется.
    pub again: Option<usize>,
    pub parts: Vec<Part>,
    /// Единиц времени в секунде и в обычном шаге песни.
    pub units: u32,
    pub step: u32,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub year: String,
}
impl Score {
    pub fn start(&self) -> Place {
        Place { at: self.commands.start, half: 0 }
    }
    /// Команды кончились: откуда играть дальше. `None` — песня не повторяется.
    pub fn turn(&self) -> Option<Place> {
        let at = self.again?;
        Some(Place { at: if let Format::Moon(Some(tail)) = self.format { tail } else { at }, half: 0 })
    }
    pub fn next(&self, place: &mut Place) -> Step {
        let rest = &self.data[place.at.min(self.commands.end)..self.commands.end];
        match &self.format {
            Format::Vgm(chips) => chips.next(rest, place),
            Format::Dro(codes) => codes.next(rest, place, place.at == self.commands.start),
            Format::Imf => imf::next(rest, place),
            Format::Moon(_) => moon::next(rest, place, self.commands.start),
        }
    }
}

pub fn half(data: &[u8], at: usize) -> usize {
    data.get(at..at + 2).map_or(0, |bytes| usize::from(u16::from_le_bytes([bytes[0], bytes[1]])))
}
pub fn word(data: &[u8], at: usize) -> usize {
    half(data, at) | half(data, at + 2) << 16
}
/// Строка до нуля: сама она и то, что за ней.
pub fn text(data: &[u8]) -> (String, &[u8]) {
    let size = data.iter().position(|&byte| byte == 0).unwrap_or(data.len());
    (tags::unknown(&data[..size]), data.get(size + 1..).unwrap_or(&[]))
}
