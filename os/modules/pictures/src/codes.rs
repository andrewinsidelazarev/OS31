//! Разряды младшим вперёд и коды Хаффмана: так пишут PNG, GIF и WebP без потерь.
use crate::{room, source::Source};
use os::{Error, Result, alloc::vec::Vec};

/// Откуда берутся байты: в PNG и GIF они разложены по кускам.
pub trait Feed {
    fn byte(&mut self) -> Option<u8>;
}
impl Feed for &[u8] {
    fn byte(&mut self) -> Option<u8> {
        self.split_off_first().copied()
    }
}
impl Feed for &mut Source<'_> {
    fn byte(&mut self) -> Option<u8> {
        self.get()
    }
}

pub struct Bits<F> {
    pub feed: F,
    hold: u32,
    held: u32,
    /// Столько байтов добавлено нулями: настоящие кончились.
    past: u32,
}
impl<F: Feed> Bits<F> {
    pub fn new(feed: F) -> Bits<F> {
        Bits { feed, hold: 0, held: 0, past: 0 }
    }
    fn fill(&mut self) {
        while self.held <= 24 {
            let byte = self.feed.byte().unwrap_or_else(|| {
                self.past = self.past.saturating_add(1);
                0
            });
            self.hold |= u32::from(byte) << self.held;
            self.held += 8;
        }
    }
    fn drop(&mut self, count: u32) {
        self.hold >>= count;
        self.held -= count;
    }
    /// Число из `count` разрядов, не больше 24.
    pub fn take(&mut self, count: u32) -> u32 {
        if self.held < count {
            self.fill();
        }
        let value = self.hold & ((1 << count) - 1);
        self.drop(count);
        value
    }
    /// Дойти до целого байта.
    pub fn align(&mut self) {
        self.drop(self.held & 7);
    }
    /// Уже взяты разряды, которых в файле не было.
    pub fn over(&self) -> bool {
        self.past * 8 > self.held
    }
}

/// Код Хаффмана: у частого знака он короче. Короткие, до девяти разрядов, находятся сразу по таблице, остальные — по разряду.
#[derive(Default)]
pub struct Code {
    /// Сначала таблица: длина << 12 | знак, 0 — код длиннее. За ней — все знаки по порядку кодов.
    table: Vec<u16>,
    quick: usize,
    count: [u16; 16],
    only: Option<u16>,
}
impl Code {
    /// Из длин кодов всех знаков. `alone` — единственный знак не занимает ни одного разряда: так в WebP.
    pub fn new(lengths: &[u8], alone: bool) -> Result<Code> {
        let mut code = Code::default();
        for &n in lengths {
            code.count[usize::from(n)] += 1;
        }
        code.count[0] = 0;
        let used: usize = code.count.iter().map(|&n| usize::from(n)).sum();
        if alone && used <= 1 {
            code.only = Some(lengths.iter().position(|&n| n != 0).ok_or(Error::BAD_VALUE)? as u16);
            return Ok(code);
        }
        let longest = (1..16).rev().find(|&n| code.count[n] != 0).unwrap_or(1);
        let fast = longest.min(9);
        code.quick = 1 << fast;
        code.table = room(code.quick + used)?;
        let (mut start, mut next, mut left) = ([0usize; 17], [0u32; 17], 1i32);
        for n in 1..16 {
            left = left * 2 - i32::from(code.count[n]);
            if left < 0 {
                return Err(Error::BAD_VALUE); // кодов больше, чем бывает
            }
            start[n + 1] = start[n] + usize::from(code.count[n]);
            next[n + 1] = (next[n] + u32::from(code.count[n])) << 1;
        }
        let (quick, signs) = code.table.split_at_mut(code.quick);
        for (sign, &n) in lengths.iter().enumerate().filter(|(_, n)| **n != 0) {
            let n = usize::from(n);
            signs[start[n]] = sign as u16;
            start[n] += 1;
            let back = (next[n].reverse_bits() >> (32 - n)) as usize; // в потоке код идёт старшим разрядом вперёд
            next[n] += 1;
            if n <= fast {
                quick[back..].iter_mut().step_by(1 << n).for_each(|place| *place = (n << 12 | sign) as u16);
            }
        }
        Ok(code)
    }
    /// Следующий знак. `None` — такого кода нет.
    #[inline]
    pub fn sign<F: Feed>(&self, bits: &mut Bits<F>) -> Option<usize> {
        if let Some(only) = self.only {
            return Some(usize::from(only));
        }
        if bits.held < 15 {
            bits.fill();
        }
        let quick = self.table[bits.hold as usize & (self.quick - 1)];
        if quick != 0 {
            bits.drop(u32::from(quick >> 12));
            return Some(usize::from(quick & 0xFFF));
        }
        let (mut value, mut first, mut index) = (0, 0, self.quick);
        for n in 1..16 {
            value |= (bits.hold >> (n - 1) & 1) as usize;
            let count = usize::from(self.count[n as usize]);
            if value < first + count {
                bits.drop(n);
                return self.table.get(index + value - first).map(|&sign| usize::from(sign));
            }
            index += count;
            first = (first + count) << 1;
            value <<= 1;
        }
        None
    }
}
