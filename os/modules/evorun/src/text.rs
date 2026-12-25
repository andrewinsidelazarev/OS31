//! Буквы Evo: кодовая страница 866. Нужны имена и описания, поэтому хватает ASCII и русских букв.

pub fn from_866(byte: u8) -> char {
    let shift = |first: u8, letter: u32| char::from_u32(letter + u32::from(byte - first)).unwrap_or('?');
    match byte {
        0x20..=0x7E => char::from(byte),
        0x80..=0xAF => shift(0x80, 0x410), // А…Я, а…п
        0xE0..=0xEF => shift(0xE0, 0x440), // р…я
        0xF0 => 'Ё',
        0xF1 => 'ё',
        _ => ' ',
    }
}
pub fn to_866(letter: char) -> u8 {
    match letter {
        ' '..='~' => letter as u8,
        'А'..='п' => (letter as u32 - 0x410 + 0x80) as u8,
        'р'..='я' => (letter as u32 - 0x440 + 0xE0) as u8,
        'Ё' => 0xF0,
        'ё' => 0xF1,
        _ => b'_',
    }
}
