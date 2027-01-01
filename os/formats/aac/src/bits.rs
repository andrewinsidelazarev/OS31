//! Биты кадра и слова кодов Хаффмана.
use crate::tables::Code;
use os::{Result, alloc::vec::Vec, codec::room};

/// Разложить байты по 32-битным словам, старший байт — первым. В конце — два пустых слова: [`Bits::peek`] всегда берёт два соседних.
pub fn pack(bytes: &[u8], words: &mut Vec<u32>) {
    let (fours, rest) = bytes.as_chunks::<4>();
    let mut last = [0; 4];
    last[..rest.len()].copy_from_slice(rest);
    words.clear();
    words.extend(fours.iter().chain([&last]).map(|four| u32::from_be_bytes(*four)).chain([0, 0]));
}

/// Биты по порядку, старший — первым. За концом данных — нули и отметка.
pub struct Bits<'a> {
    words: &'a [u32],
    /// Сколько всего битов.
    size: usize,
    /// Который бит следующий.
    pub at: usize,
}
impl<'a> Bits<'a> {
    /// `words` — байты, разложенные [`pack`], `size` — сколько было байтов.
    pub fn new(words: &'a [u32], size: usize) -> Bits<'a> {
        Bits { words, size: size * 8, at: 0 }
    }
    /// Следующие 32 бита, не забирая их.
    #[inline(always)]
    pub fn peek(&self) -> u32 {
        let (word, bit) = (self.at >> 5, self.at & 31);
        match self.words.get(word..word + 2) {
            Some(&[now, next]) => now << bit | next >> 1 >> (31 - bit), // сдвиг на все 32 бита процессор не умеет, поэтому он в два приёма
            _ => 0,
        }
    }
    #[inline(always)]
    pub fn take(&mut self, count: u32) -> u32 {
        if count == 0 {
            return 0;
        }
        let value = self.peek() >> (32 - count);
        self.at += count as usize;
        value
    }
    #[inline(always)]
    pub fn flag(&mut self) -> bool {
        self.take(1) != 0
    }
    /// Кадр кончился раньше, чем мы дочитали.
    pub fn over(&self) -> bool {
        self.at > self.size
    }
    /// Дальше — с целого байта.
    pub fn align(&mut self) {
        self.at = self.at.next_multiple_of(8);
    }
}

/// Слов такой длины хватает одного взгляда в таблицу.
const QUICK: u32 = 9;

/// Один код, готовый к чтению.
pub struct Book {
    /// Ответ сразу по девяти битам: длина слова в старших разрядах и что оно значит — в младших девяти. Ноль — слово длиннее.
    quick: Vec<u16>,
    /// Длинные слова по порядку: конец слова (первое число, которое уже не оно), длина, что значит.
    slow: Vec<(u32, u8, u16)>,
}
impl Book {
    pub fn new(code: &Code) -> Result<Book> {
        let mut book = Book { quick: room(1 << QUICK)?, slow: Vec::new() };
        let lengths = code.runs.iter().flat_map(|(count, length)| core::iter::repeat_n(u32::from(*length), usize::from(*count)));
        // Слово, прижатое к старшему биту. Каждое следующее больше прежнего ровно на вес его последнего бита.
        let mut word = 0u32;
        for (length, sign) in lengths.zip(code.signs) {
            let next = word.wrapping_add(1 << (32 - length));
            if length <= QUICK {
                let from = (word >> (32 - QUICK)) as usize;
                book.quick[from..from + (1 << (QUICK - length))].fill((length as u16) << 9 | sign);
            } else {
                book.slow.push((next.wrapping_sub(1), length as u8, *sign));
            }
            word = next;
        }
        Ok(book)
    }
    /// Слово, с которого начинаются эти 32 бита: длина и что значит.
    #[inline(always)]
    pub fn find(&self, next: u32) -> (u32, usize) {
        match self.quick[(next >> (32 - QUICK)) as usize] {
            0 => self.long(next),
            quick => (u32::from(quick >> 9), usize::from(quick & 511)),
        }
    }
    #[cold]
    fn long(&self, next: u32) -> (u32, usize) {
        let at = self.slow.partition_point(|(last, ..)| *last < next).min(self.slow.len() - 1);
        let (_, length, sign) = self.slow[at];
        (u32::from(length), usize::from(sign))
    }
    #[inline(always)]
    pub fn take(&self, bits: &mut Bits) -> usize {
        let (length, sign) = self.find(bits.peek());
        bits.at += length as usize;
        sign
    }
}
