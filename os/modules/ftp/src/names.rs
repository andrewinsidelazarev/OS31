//! Имена файлов у клиента: UTF-8 или Windows-1251.
//!
//! Внутри ОС имена — в UTF-8. Так же говорит и нынешний FTP (RFC 2640): клиент просит `OPTS UTF8 ON`. Но Проводник Windows
//! ничего не просит и шлёт имена в кодировке Windows, у русской — 1251. Поэтому кодировку узнаём по самому клиенту: просьба
//! или первое же имя, которое читается как UTF-8.
use os::alloc::{string::String, vec::Vec};

/// Буквы с кодами 0x80–0xBF. Дальше, 0xC0–0xFF, — «А»…«я» подряд. Ноль — такого кода нет.
const TABLE: [u16; 64] = [
    0x0402, 0x0403, 0x201A, 0x0453, 0x201E, 0x2026, 0x2020, 0x2021,
    0x20AC, 0x2030, 0x0409, 0x2039, 0x040A, 0x040C, 0x040B, 0x040F,
    0x0452, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014,
    0x0000, 0x2122, 0x0459, 0x203A, 0x045A, 0x045C, 0x045B, 0x045F,
    0x00A0, 0x040E, 0x045E, 0x0408, 0x00A4, 0x0490, 0x00A6, 0x00A7,
    0x0401, 0x00A9, 0x0404, 0x00AB, 0x00AC, 0x00AD, 0x00AE, 0x0407,
    0x00B0, 0x00B1, 0x0406, 0x0456, 0x0491, 0x00B5, 0x00B6, 0x00B7,
    0x0451, 0x2116, 0x0454, 0x00BB, 0x0458, 0x0405, 0x0455, 0x0457,
];

fn letter(code: u8) -> char {
    let number = match code {
        0..0x80 => u16::from(code),
        0x80..0xC0 => TABLE[usize::from(code - 0x80)],
        _ => 0x410 + u16::from(code - 0xC0),
    };
    char::from_u32(number.into()).filter(|&c| number != 0 || c == '\0' && code == 0).unwrap_or('?')
}
fn code(letter: char) -> Option<u8> {
    match u32::from(letter) {
        number @ 0..0x80 => Some(number as u8),
        number @ 0x410..0x450 => Some((number - 0x410) as u8 + 0xC0),
        number => TABLE.iter().position(|&known| known != 0 && u32::from(known) == number).map(|at| at as u8 + 0x80),
    }
}

/// Кодировка одного клиента.
#[derive(Default)]
pub struct Names {
    pub utf8: bool,
}
impl Names {
    /// Имя от клиента.
    pub fn read(&mut self, bytes: &[u8]) -> String {
        match core::str::from_utf8(bytes) {
            Ok(text) => {
                self.utf8 |= !text.is_ascii(); // случайные буквы 1251 правильным UTF-8 не выходят
                text.into()
            }
            Err(_) => bytes.iter().map(|&byte| letter(byte)).collect(),
        }
    }
    /// Имя клиенту. Чего в 1251 нет, уходит в UTF-8: вернуть его клиент сможет, хоть и покажет криво.
    pub fn write(&self, name: &str) -> Vec<u8> {
        if self.utf8 {
            return name.as_bytes().into();
        }
        name.chars().map(code).collect::<Option<_>>().unwrap_or_else(|| name.as_bytes().into())
    }
}
