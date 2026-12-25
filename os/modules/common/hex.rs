//! Отпечаток программы — SHA-256 её файла — буквами и обратно. Общее для служб `programs` и `shell`.
use os::alloc::{format, string::String};

pub type Mark = [u8; 32];

pub fn letters(mark: &Mark) -> String {
    mark.iter().map(|byte| format!("{byte:02x}")).collect()
}
pub fn from_letters(text: &str) -> Option<Mark> {
    let mut mark = [0; 32];
    if text.len() != 64 || !text.is_ascii() {
        return None;
    }
    for (index, byte) in mark.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[index * 2..index * 2 + 2], 16).ok()?;
    }
    Some(mark)
}
