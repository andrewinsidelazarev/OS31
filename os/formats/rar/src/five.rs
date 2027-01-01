//! Сжатие RAR 5 и RAR 7. Данные идут блоками, в начале блока — его длина и, если нужно, новые таблицы. Каждый знак — это или байт, или
//! «повтори столько-то байтов, которые были столько-то байтов назад», или описание фильтра.
//!
//! UnRAR source code may be used in any software to handle RAR archives without limitations free of charge, but cannot be used to develop RAR
//! (WinRAR) compatible archiver and to re-create RAR compression algorithm, which is proprietary. Distribution of modified UnRAR source code in
//! separate form or as a part of other software is permitted, provided that full text of this paragraph, starting from "UnRAR source code" words,
//! is included in license, or in documentation if license is not available, and in source code comments of resulting package.
use crate::{
    bits::{Code, Input, long_lengths, short_lengths},
    filters::Kind,
    window::{Out, Window},
};
use os::{Error, Result, alloc::vec::Vec, codec::room};

/// Сколько знаков в наборах: байты и повторы, младшие разряды расстояния, длины при старом расстоянии. Расстояний 64, а в RAR 7 — 80.
const SIGNS: usize = 306;
const LOW: usize = 16;
const AGAIN: usize = 44;
/// Больше в один фильтр не попадает.
const FILTERED: u32 = 0x40_0000;

pub struct Five {
    /// Знаки, расстояния, младшие разряды расстояний, длины при старом расстоянии и длины самих таблиц.
    codes: Vec<Code>,
    far: bool,
    ready: bool,
    last: bool,
    /// Где кончается блок: в разрядах, как у `Input::used`.
    end: u32,
    old: [usize; 4],
    length: usize,
}
impl Five {
    pub fn new() -> Result<Five> {
        Ok(Five { codes: room(5)?, far: false, ready: false, last: false, end: 0, old: [usize::MAX; 4], length: 0 })
    }
    /// Начинается файл. `far` — расстояния в нём как в RAR 7.
    pub fn open(&mut self, input: &mut Input, far: bool) -> Result {
        self.far = far;
        self.block(input)?;
        if self.ready { Ok(()) } else { Err(Error::BAD_VALUE) }
    }
    fn block(&mut self, input: &mut Input) -> Result {
        input.align();
        let flags = input.byte();
        let sum = input.byte();
        let bytes = u32::from(flags >> 3 & 3) + 1;
        if bytes == 4 {
            return Err(Error::BAD_VALUE);
        }
        let mut size = 0;
        for at in 0..bytes {
            size |= u32::from(input.byte()) << (at * 8);
        }
        if 0x5A ^ flags ^ size as u8 ^ (size >> 8) as u8 ^ (size >> 16) as u8 != sum {
            return Err(Error::BAD_VALUE);
        }
        // Последний байт блока занят не весь.
        self.end = input.used().wrapping_add(size.wrapping_sub(1).wrapping_mul(8)).wrapping_add(u32::from(flags & 7) + 1);
        self.last = flags & 0x40 != 0;
        if flags & 0x80 != 0 {
            self.tables(input)?;
        }
        input.check()
    }
    fn tables(&mut self, input: &mut Input) -> Result {
        let lengths = short_lengths(input);
        self.codes[4].set(&lengths);
        let far = if self.far { 80 } else { 64 };
        let mut table = [0; SIGNS + 80 + LOW + AGAIN];
        let table = &mut table[..SIGNS + far + LOW + AGAIN];
        long_lengths(input, &self.codes[4], table, None)?;
        let (signs, rest) = table.split_at(SIGNS);
        let (distances, rest) = rest.split_at(far);
        let (low, again) = rest.split_at(LOW);
        for (code, lengths) in self.codes.iter_mut().zip([signs, distances, low, again]) {
            code.set(lengths);
        }
        self.ready = true;
        Ok(())
    }
    /// Длина повтора: первые восемь знаков — сама длина, дальше — с добавочными разрядами.
    fn length(input: &mut Input, slot: u32) -> usize {
        if slot < 8 {
            return slot as usize + 2;
        }
        let bits = slot / 4 - 1;
        ((4 | slot & 3) << bits) as usize + 2 + input.take(bits) as usize
    }
    fn distance(&self, input: &mut Input) -> usize {
        let slot = self.codes[1].sign(input);
        if slot < 4 {
            return slot as usize + 1;
        }
        let bits = slot / 2 - 1;
        let mut distance = u64::from(2 | slot & 1) << bits;
        if bits < 4 {
            distance += u64::from(input.take(bits));
        } else {
            let mut high = 0u64;
            let mut left = bits - 4;
            while left != 0 {
                let part = left.min(16);
                high = high << part | u64::from(input.take(part));
                left -= part;
            }
            distance += (high << 4) + u64::from(self.codes[2].sign(input));
        }
        usize::try_from(distance + 1).unwrap_or(usize::MAX)
    }
    fn number(input: &mut Input) -> u32 {
        let bytes = input.take(2) + 1;
        (0..bytes).fold(0u32, |number, at| number.wrapping_add(u32::from(input.byte()) << (at * 8)))
    }
    fn filter(input: &mut Input, window: &mut Window) -> Result {
        let (start, count) = (Self::number(input), Self::number(input));
        let count = if count > FILTERED { 0 } else { count };
        let kind = match input.take(3) {
            0 => Kind::Delta(input.take(5) + 1),
            1 => Kind::X86(false, true),
            2 => Kind::X86(true, true),
            3 => Kind::Arm,
            _ => Kind::Unknown,
        };
        window.filter(kind, start, count)
    }
    /// Распаковывать, пока файл не кончится (`true`) или пока берут (`false`).
    pub fn run(&mut self, input: &mut Input, window: &mut Window, out: Out) -> Result<bool> {
        loop {
            while self.end.wrapping_sub(input.used()) as i32 <= 0 {
                if self.last {
                    return window.flush(out).map(|_| true);
                }
                self.block(input)?;
            }
            if window.full() && !window.flush(out)? {
                return Ok(false);
            }
            let sign = self.codes[0].sign(input);
            match sign {
                0..256 => {
                    window.put(sign as u8);
                    continue;
                }
                256 => {
                    Self::filter(input, window)?;
                    continue;
                }
                257 => {
                    if self.length == 0 {
                        continue;
                    }
                }
                258..262 => {
                    self.old[..=sign as usize - 258].rotate_right(1);
                    let slot = self.codes[3].sign(input);
                    self.length = Self::length(input, slot);
                }
                _ => {
                    let length = Self::length(input, sign - 262);
                    let distance = self.distance(input);
                    self.length = length + usize::from(distance > 0x100) + usize::from(distance > 0x2000) + usize::from(distance > 0x4_0000);
                    self.old.rotate_right(1);
                    self.old[0] = distance;
                }
            }
            window.copy(self.length, self.old[0]);
        }
    }
}
