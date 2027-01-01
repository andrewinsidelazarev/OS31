//! Файл песни в памяти.
//!
//! Спектрумовская песня — кусок памяти на 64 килобайта: внутри неё одни таблицы указывают на другие двухбайтовыми адресами. Файл может
//! быть испорчен, и тогда адрес покажет мимо. Проигрыватели об этом не думают: чтение мимо файла вернёт ноль и поднимет флажок, а тот,
//! кто их зовёт, после каждого тика на флажок смотрит.
use crate::tags;
use core::cell::Cell;
use os::alloc::{string::String, vec::Vec};

pub struct Memory {
    bytes: Vec<u8>,
    broken: Cell<bool>,
}
impl Memory {
    pub fn new(bytes: Vec<u8>) -> Memory {
        Memory { bytes, broken: Cell::new(false) }
    }
    pub fn size(&self) -> i32 {
        self.bytes.len() as i32
    }
    pub fn byte(&self, at: i32) -> i32 {
        match self.bytes.get(at as usize) {
            Some(&byte) if at < 65536 => byte.into(),
            _ => {
                self.fail();
                0
            }
        }
    }
    /// Байт со знаком: от −128 до 127.
    pub fn signed(&self, at: i32) -> i32 {
        i32::from(self.byte(at) as i8)
    }
    /// Два байта, младший первым: так пишет числа Z80.
    pub fn word(&self, at: i32) -> i32 {
        self.byte(at) | self.byte(at + 1) << 8
    }
    /// То же со знаком.
    pub fn signed_word(&self, at: i32) -> i32 {
        i32::from(self.word(at) as i16)
    }
    pub fn set_word(&mut self, at: i32, value: i32) {
        match self.bytes.get_mut(at as usize..at as usize + 2) {
            Some(to) => to.copy_from_slice(&(value as u16).to_le_bytes()),
            None => self.fail(),
        }
    }
    pub fn insert(&mut self, at: usize, byte: u8) {
        self.bytes.insert(at, byte);
    }
    /// В песне чепуха.
    pub fn fail(&self) {
        self.broken.set(true);
    }
    /// Была ли чепуха с прошлого раза.
    pub fn broken(&self) -> bool {
        self.broken.replace(false)
    }
    /// Встретилась ли чепуха; флажок остаётся поднятым.
    pub fn bad(&self) -> bool {
        self.broken.get()
    }
    /// Прочитать таблицы звука. В песнях, которые звучат на настоящей машине, образцы и орнаменты сплошь и рядом чуть выходят за
    /// свой край: это не беда, там будет ноль. Беда — когда мимо файла пошла лента команд.
    pub fn forgive<T>(&self, read: impl FnOnce() -> T) -> T {
        let before = self.broken.get();
        let answer = read();
        self.broken.set(before);
        answer
    }
    /// Стоит ли здесь этот текст.
    pub fn says(&self, at: i32, text: &[u8]) -> bool {
        self.bytes.get(at as usize..).is_some_and(|bytes| bytes.starts_with(text))
    }
    /// Название или автор: `size` байтов в неизвестной кодировке.
    pub fn text(&self, at: i32, size: usize) -> String {
        let bytes = self.bytes.get(at as usize..).unwrap_or(&[]);
        tags::unknown(&bytes[..size.min(bytes.len())])
    }
}
