//! Имена файлов в архивах: в какой они кодировке и что из них можно взять.
//!
//! Старые архивы кодировку имени не называют, и узнать её можно только по самим байтам. Русское имя, прочитанное не той кодировкой,
//! видно сразу: вместо частых букв — редкие, рамки и значки, а прописные стоят посреди слова.
use crate::letters::{OFTEN, sign};
use os::{
    abi::{TEXT_CP866, TEXT_CP1251, TEXT_KOI8R},
    alloc::{string::String, vec::Vec},
};

/// Насколько имя похоже на русское, если читать его этой кодировкой.
fn score(encoding: u32, name: &[u8]) -> i32 {
    let (mut sum, mut small) = (0, false);
    for &byte in name {
        let letter = sign(encoding, byte);
        if byte >= 0x80 {
            sum += match letter {
                'а'..='я' => OFTEN[letter as usize - 'а' as usize] / 4 + 3,
                'А'..='Я' => OFTEN[letter as usize - 'А' as usize] / 4 + 2,
                'ё' | 'Ё' | '№' | '«' | '»' | '–' | '—' => 2,
                _ => -24,
            };
            if small && ('А'..='Я').contains(&letter) {
                sum -= 24;
            }
        }
        small = ('а'..='я').contains(&letter);
    }
    sum
}

/// Знак, которого в имени файла почти наверняка нет: управляющий, без названия или из самых редких иероглифов.
fn strange(letter: char) -> bool {
    matches!(letter, '\0'..='\u{1F}' | '\u{7F}'..='\u{9F}' | '\u{E000}'..='\u{F8FF}' | '\u{20000}'..)
}

/// Имя файла из байтов архива. `utf8` — так сказал архиватор; `latin` — архив с Amiga: там имена в Latin-1.
pub fn name(bytes: &[u8], utf8: bool, latin: bool) -> String {
    let text = match core::str::from_utf8(bytes) {
        // Правильный UTF-8 из букв старой кодировки складывается редко, и тогда выходят знаки, каких в именах не бывает: «Ёлка» в
        // кодировке DOS — это ещё и один очень редкий иероглиф.
        Ok(text) if utf8 || bytes.is_ascii() || !text.chars().any(strange) => String::from(text),
        _ if latin => bytes.iter().map(|&byte| char::from(byte)).collect(),
        // При равном счёте — та, что стоит раньше: по правилам ZIP имена в кодировке DOS.
        _ => {
            let encoding = [TEXT_KOI8R, TEXT_CP1251, TEXT_CP866].into_iter().max_by_key(|encoding| score(*encoding, bytes)).unwrap_or(TEXT_CP866);
            bytes.iter().map(|&byte| sign(encoding, byte)).collect()
        }
    };
    // macOS пишет «й» как «и» и отдельный значок над ней, «ё» — так же.
    let mut whole = String::new();
    for letter in text.chars() {
        let joined = match (whole.chars().last(), letter) {
            (Some('и'), '\u{306}') => 'й',
            (Some('И'), '\u{306}') => 'Й',
            (Some('е'), '\u{308}') => 'ё',
            (Some('Е'), '\u{308}') => 'Ё',
            _ => {
                whole.push(letter);
                continue;
            }
        };
        whole.pop();
        whole.push(joined);
    }
    whole
}

/// Путь внутри архива: папки через черту, без черты в начале. Из чужого архива приходят и «..», и диск «C:», и пути от корня: такое
/// имя вывело бы файл из папки, куда распаковывают, поэтому эти части просто выбрасываем. Знаки, которых не бывает в именах на дисках,
/// заменяем подчёркиванием. `None` — от имени ничего не осталось.
pub fn path(name: &str) -> Option<String> {
    let parts: Vec<String> = name
        .split(['/', '\\'])
        .enumerate()
        .filter(|(at, part)| !(*at == 0 && part.len() == 2 && part.ends_with(':')))
        .map(|(_, part)| part.trim_end_matches([' ', '.']).trim_start())
        .filter(|part| !part.is_empty())
        .map(|part| part.chars().map(|letter| if letter < ' ' || "\"*:<>?|\u{7F}".contains(letter) { '_' } else { letter }).collect())
        .collect();
    if parts.is_empty() { None } else { Some(parts.join("/")) }
}
