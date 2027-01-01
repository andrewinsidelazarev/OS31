//! Русские буквы в старых кодировках: одна и та же буква в CP1251, CP866 и KOI8-R — разные байты. Нужны простому тексту и названиям
//! песен: в них кодировку тоже никто не подписывает.
use os::abi::*;

/// Метка в начале файла: «это UTF-8». Сама она не текст.
pub const MARK: &[u8] = b"\xEF\xBB\xBF";
/// Знак «здесь было что-то непонятное».
pub const UNKNOWN: char = '\u{FFFD}';

/// Байты 0xB0–0xDF в CP866: рамки и заливки.
const FRAMES_866: [u16; 48] = [
    0x2591, 0x2592, 0x2593, 0x2502, 0x2524, 0x2561, 0x2562, 0x2556, 0x2555, 0x2563, 0x2551, 0x2557, 0x255D, 0x255C, 0x255B, 0x2510, //
    0x2514, 0x2534, 0x252C, 0x251C, 0x2500, 0x253C, 0x255E, 0x255F, 0x255A, 0x2554, 0x2569, 0x2566, 0x2560, 0x2550, 0x256C, 0x2567, //
    0x2568, 0x2564, 0x2565, 0x2559, 0x2558, 0x2552, 0x2553, 0x256B, 0x256A, 0x2518, 0x250C, 0x2588, 0x2584, 0x258C, 0x2590, 0x2580,
];
/// Байты 0xF0–0xFF в CP866.
const TAIL_866: [u16; 16] = [0x401, 0x451, 0x404, 0x454, 0x407, 0x457, 0x40E, 0x45E, 0xB0, 0x2219, 0xB7, 0x221A, 0x2116, 0xA4, 0x25A0, 0xA0];
/// Байты 0x80–0xBF в CP1251. 0xFFFD — такого знака в кодировке нет.
const HEAD_1251: [u16; 64] = [
    0x402, 0x403, 0x201A, 0x453, 0x201E, 0x2026, 0x2020, 0x2021, 0x20AC, 0x2030, 0x409, 0x2039, 0x40A, 0x40C, 0x40B, 0x40F, //
    0x452, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0xFFFD, 0x2122, 0x459, 0x203A, 0x45A, 0x45C, 0x45B, 0x45F, //
    0xA0, 0x40E, 0x45E, 0x408, 0xA4, 0x490, 0xA6, 0xA7, 0x401, 0xA9, 0x404, 0xAB, 0xAC, 0xAD, 0xAE, 0x407, //
    0xB0, 0xB1, 0x406, 0x456, 0x491, 0xB5, 0xB6, 0xB7, 0x451, 0x2116, 0x454, 0xBB, 0x458, 0x405, 0x455, 0x457,
];
/// Байты 0x80–0xBF в KOI8-R.
const HEAD_KOI8: [u16; 64] = [
    0x2500, 0x2502, 0x250C, 0x2510, 0x2514, 0x2518, 0x251C, 0x2524, 0x252C, 0x2534, 0x253C, 0x2580, 0x2584, 0x2588, 0x258C, 0x2590, //
    0x2591, 0x2592, 0x2593, 0x2320, 0x25A0, 0x2219, 0x221A, 0x2248, 0x2264, 0x2265, 0xA0, 0x2321, 0xB0, 0xB2, 0xB7, 0xF7, //
    0x2550, 0x2551, 0x2552, 0x451, 0x2553, 0x2554, 0x2555, 0x2556, 0x2557, 0x2558, 0x2559, 0x255A, 0x255B, 0x255C, 0x255D, 0x255E, //
    0x255F, 0x2560, 0x2561, 0x401, 0x2562, 0x2563, 0x2564, 0x2565, 0x2566, 0x2567, 0x2568, 0x2569, 0x256A, 0x256B, 0x256C, 0xA9,
];
/// Буквы KOI8-R идут не по алфавиту, а по созвучию с латинскими: 0xC0 — «ю», 0xC1 — «а», 0xC2 — «б»… Здесь — номера букв в алфавите.
const LETTERS_KOI8: [u8; 32] = [30, 0, 1, 22, 4, 5, 20, 3, 21, 8, 9, 10, 11, 12, 13, 14, 15, 31, 16, 17, 18, 19, 6, 2, 28, 27, 7, 24, 29, 25, 23, 26];
/// Как часто буква встречается в русском тексте, на тысячу букв: а, б, в… я (без ё).
pub const OFTEN: [i32; 32] = [80, 16, 45, 17, 30, 85, 9, 16, 74, 12, 35, 44, 32, 67, 109, 28, 47, 55, 63, 26, 3, 10, 5, 14, 7, 4, 1, 19, 17, 3, 6, 20];

/// Знак по его байту в однобайтной кодировке.
pub fn sign(encoding: u32, byte: u8) -> char {
    let at = usize::from(byte);
    let code = match (encoding, byte) {
        (_, 0x00..=0x7F) => u32::from(byte),
        (TEXT_CP866, 0x80..=0xAF) => 0x410 + (at as u32 - 0x80), // А–п
        (TEXT_CP866, 0xB0..=0xDF) => u32::from(FRAMES_866[at - 0xB0]),
        (TEXT_CP866, 0xE0..=0xEF) => 0x440 + (at as u32 - 0xE0), // р–я
        (TEXT_CP866, _) => u32::from(TAIL_866[at - 0xF0]),
        (TEXT_KOI8R, 0x80..=0xBF) => u32::from(HEAD_KOI8[at - 0x80]),
        (TEXT_KOI8R, 0xC0..=0xDF) => 0x430 + u32::from(LETTERS_KOI8[at - 0xC0]), // строчные
        (TEXT_KOI8R, _) => 0x410 + u32::from(LETTERS_KOI8[at - 0xE0]),           // прописные
        (_, 0x80..=0xBF) => u32::from(HEAD_1251[at - 0x80]),
        _ => 0x410 + (at as u32 - 0xC0), // CP1251: А–я подряд
    };
    char::from_u32(code).unwrap_or(UNKNOWN)
}

/// Насколько начало файла похоже на русский текст, если читать его этой кодировкой.
pub fn score(encoding: u32, sample: &[u8]) -> i32 {
    sample.iter().filter(|byte| **byte >= 0x80).fold(0, |sum, &byte| {
        sum + match sign(encoding, byte) {
            // Строчных в тексте больше всего, поэтому им — небольшая прибавка. Небольшая: иначе заголовок из одних прописных в
            // CP1251 приняли бы за KOI8-R, где на тех же местах стоят строчные.
            letter @ 'а'..='я' => OFTEN[letter as usize - 'а' as usize] + 8,
            letter @ 'А'..='Я' => OFTEN[letter as usize - 'А' as usize],
            'ё' | 'Ё' => OFTEN[5],
            _ => -60,
        }
    })
}

/// В какой кодировке файл, по его началу.
pub fn guess(sample: &[u8]) -> u32 {
    if sample.starts_with(MARK) {
        return TEXT_UTF8;
    }
    // Проходим начало как UTF-8 и считаем: сколько букв из нескольких байтов сложилось и сколько раз не сложилось.
    let (mut rest, mut whole, mut broken) = (sample, 0, 0);
    loop {
        match core::str::from_utf8(rest) {
            Ok(text) => {
                whole += text.chars().filter(|sign| !sign.is_ascii()).count();
                break;
            }
            Err(wrong) => {
                let good = core::str::from_utf8(&rest[..wrong.valid_up_to()]).unwrap_or("");
                whole += good.chars().filter(|sign| !sign.is_ascii()).count();
                // Буква, разрезанная концом пробы, — не ошибка.
                let Some(size) = wrong.error_len() else { break };
                broken += 1;
                rest = &rest[wrong.valid_up_to() + size..];
            }
        }
    }
    // Одни латинские буквы — это и UTF-8 тоже. Редкий сбой в длинном тексте — всё равно UTF-8.
    if broken == 0 || broken * 20 <= whole {
        return TEXT_UTF8;
    }
    // При равном счёте — та, что встречается чаще: сначала Windows, потом DOS.
    [TEXT_CP1251, TEXT_CP866, TEXT_KOI8R].into_iter().rev().max_by_key(|encoding| score(*encoding, sample)).unwrap_or(TEXT_CP1251)
}
