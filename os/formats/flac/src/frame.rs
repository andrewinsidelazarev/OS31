//! Кадр FLAC: несколько тысяч отсчётов каждого канала, сжатых без потерь.
//!
//! КАК ЭТО СЖАТО. Следующий отсчёт почти всегда можно угадать по нескольким прошлым: звук плавный. Кодер записал, как угадывать (веса
//! прошлых отсчётов), первые отсчёты как есть, а дальше — только ошибки угадывания. Они маленькие и лежат коротко, кодом Райса: старшая
//! часть числа — нулями до единицы, младшая — обычными битами. Мы угадываем точно так же и прибавляем ошибку — и отсчёт тот же самый.
use os::{alloc::vec::Vec, codec::Source};

/// Что сказано обо всей песне.
pub struct Stream {
    pub rate: u32,
    pub channels: usize,
    pub bits: u32,
    /// Отсчётов в кадре, если они у всех одинаковы: тогда в кадрах стоит номер кадра, а не отсчёта.
    pub block: u32,
}

/// Начало кадра.
pub struct Header {
    /// Который отсчёт песни — первый в этом кадре.
    pub at: u64,
    pub size: u32,
    pub bits: u32,
    channels: usize,
    /// Как сжаты два канала: 0 — сами по себе, 1 — левый и разность, 2 — разность и правый, 3 — середина и разность.
    joint: u8,
    /// Сколько байтов занимает само начало.
    long: usize,
}

/// Контрольная сумма: остаток от деления байтов на многочлен. Сдвигаем на байт за раз.
const fn table16() -> [u16; 256] {
    let mut table = [0; 256];
    let mut at = 0;
    while at < 256 {
        let mut value = (at as u16) << 8;
        let mut bit = 0;
        while bit < 8 {
            value = value << 1 ^ if value & 0x8000 != 0 { 0x8005 } else { 0 };
            bit += 1;
        }
        table[at] = value;
        at += 1;
    }
    table
}
static SUM16: [u16; 256] = table16();
fn sum8(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0, |sum, byte| (0..8).fold(sum ^ byte, |sum, _| sum << 1 ^ if sum & 0x80 != 0 { 7 } else { 0 }))
}

impl Header {
    /// Начало кадра занимает от 6 до 16 байтов. `None` — здесь не кадр этой песни.
    fn read(bytes: &[u8], stream: &Stream) -> Option<Header> {
        if bytes.len() < 6 || bytes[0] != 0xFF || bytes[1] & 0xFE != 0xF8 || bytes[3] & 1 != 0 {
            return None;
        }
        // Номер записан, как буква в UTF-8: число единиц впереди — сколько байтов он занял.
        let long = bytes[4].leading_ones() as usize;
        if long == 1 || long == 8 {
            return None;
        }
        let mut number = u64::from(bytes[4]) & (0x7F >> long);
        for byte in bytes.get(5..4 + long.max(1))? {
            number = number << 6 | u64::from(byte & 63);
        }
        let mut at = 4 + long.max(1);
        let mut next = |count: usize| {
            at += count;
            bytes.get(at - count..at).map(|bytes| bytes.iter().fold(0, |sum, byte| sum << 8 | u32::from(*byte)))
        };
        let size = match bytes[2] >> 4 {
            0 => return None,
            1 => 192,
            code @ 2..=5 => 576 << (code - 2),
            6 => next(1)? + 1,
            7 => next(2)? + 1,
            code => 256 << (code - 8),
        };
        let rate = match bytes[2] & 15 {
            0 => stream.rate,
            code @ 1..=11 => [88200, 176_400, 192_000, 8000, 16000, 22050, 24000, 32000, 44100, 48000, 96000][usize::from(code) - 1],
            12 => next(1)? * 1000,
            13 => next(2)?,
            14 => next(2)? * 10,
            _ => return None,
        };
        let bits = match bytes[3] >> 1 & 7 {
            0 => stream.bits,
            3 => return None,
            code => [8, 12, 0, 16, 20, 24, 32][usize::from(code) - 1],
        };
        let (channels, joint) = match bytes[3] >> 4 {
            code @ 0..=7 => (usize::from(code) + 1, 0),
            code @ 8..=10 => (2, code - 7),
            _ => return None,
        };
        if rate != stream.rate || channels != stream.channels || bits != stream.bits || bytes.get(at) != Some(&sum8(&bytes[..at])) {
            return None;
        }
        // Последний кадр короче остальных, поэтому номер кадра умножаем на обычный размер, а не на его собственный.
        let at_sample = if bytes[1] & 1 != 0 { number } else { number * u64::from(if stream.block >= 16 { stream.block } else { size }) };
        Some(Header { at: at_sample, size, bits, channels, joint, long: at + 1 })
    }
}

/// Найти ближайший кадр. `source` остаётся на его начале.
pub fn find(source: &mut Source, stream: &Stream, end: u64) -> Option<Header> {
    let mut head = [0; 16];
    loop {
        while source.get()? != 0xFF {}
        let here = source.at() - 1;
        if here >= end {
            return None;
        }
        head[0] = 0xFF;
        let got = 1 + source.read(&mut head[1..]);
        if let Some(header) = Header::read(&head[..got], stream) {
            source.seek(here);
            return Some(header);
        }
        source.seek(here + 1);
    }
}

/// Биты по порядку, старший — первым. Берёт из файла ровно столько байтов, сколько нужно: следующий кадр начнётся сразу за этим.
struct Bits<'a, 'h> {
    source: &'a mut Source<'h>,
    /// Взятые, но ещё не отданные биты — младшие `left`.
    kept: u64,
    left: u32,
    sum: u16,
    /// Файл кончился раньше кадра.
    over: bool,
}
impl Bits<'_, '_> {
    #[inline(always)]
    fn byte(&mut self) {
        let byte = self.source.get().unwrap_or_else(|| {
            self.over = true;
            0
        });
        self.sum = self.sum << 8 ^ SUM16[usize::from((self.sum >> 8) as u8 ^ byte)];
        self.kept = self.kept << 8 | u64::from(byte);
        self.left += 8;
    }
    #[inline(always)]
    fn take(&mut self, count: u32) -> u32 {
        while self.left < count {
            self.byte();
        }
        self.left -= count;
        (self.kept >> self.left & ((1 << count) - 1)) as u32
    }
    /// Число со знаком. Разность двух каналов занимает на бит больше самих отсчётов, до 33.
    fn signed(&mut self, count: u32) -> i64 {
        let high = if count > 32 { self.take(count - 32) } else { 0 };
        let value = u64::from(high) << 32 | u64::from(self.take(count.min(32)));
        (value << (64 - count)).cast_signed() >> (64 - count)
    }
    /// Сколько нулей до единицы.
    #[inline(always)]
    fn zeros(&mut self) -> u32 {
        let mut count = 0;
        loop {
            let rest = self.kept & ((1 << self.left) - 1);
            if rest != 0 {
                let zeros = rest.leading_zeros() - (64 - self.left);
                self.left -= zeros + 1;
                return count + zeros;
            }
            count += self.left;
            self.left = 0;
            if self.over {
                return count;
            }
            self.byte();
        }
    }
}

/// Отсчёт: обычно 32 бита, а у разности каналов 32-битной записи — 33, и ей нужны все 64.
trait Number: Copy + Default {
    fn cut(value: i64) -> Self;
    fn wide(self) -> i64;
}
impl Number for i32 {
    #[inline(always)]
    fn cut(value: i64) -> i32 {
        value as i32
    }
    #[inline(always)]
    fn wide(self) -> i64 {
        self.into()
    }
}
impl Number for i64 {
    fn cut(value: i64) -> i64 {
        value
    }
    fn wide(self) -> i64 {
        self
    }
}

/// Отсчёты разобранного кадра: каждый канал — подряд.
#[derive(Default)]
pub struct Blocks {
    channels: [Vec<i32>; 8],
    wide: Vec<i64>,
}
impl Blocks {
    pub fn channel(&self, number: usize) -> &[i32] {
        &self.channels[number]
    }
    pub fn silence(&mut self, header: &Header) {
        for channel in &mut self.channels[..header.channels] {
            channel.clear();
            channel.resize(header.size as usize, 0);
        }
    }
    /// Разобрать кадр, на начале которого стоит `source`. `false` — кадр испорчен.
    pub fn read(&mut self, source: &mut Source, header: &Header) -> bool {
        self.silence(header);
        let mut bits = Bits { source, kept: 0, left: 0, sum: 0, over: false };
        for _ in 0..header.long {
            bits.take(8);
        }
        for number in 0..header.channels {
            // Разность каналов — вторая, а во втором способе — первая.
            let side = matches!((header.joint, number), (1 | 3, 1) | (2, 0));
            let size = header.bits + u32::from(side);
            let good = if size > 32 {
                self.wide.clear();
                self.wide.resize(header.size as usize, 0);
                subframe(&mut bits, &mut self.wide, size)
            } else {
                subframe(&mut bits, &mut self.channels[number], size)
            };
            if good.is_none() || bits.over {
                return false;
            }
        }
        bits.left = 0; // до целого байта
        bits.take(16);
        if bits.sum != 0 || bits.over {
            return false; // сумма вместе со своей записью даёт ноль
        }
        let wide = header.bits == 32;
        let [first, second, ..] = &mut self.channels;
        match header.joint {
            1 if wide => second.iter_mut().zip(first).zip(&self.wide).for_each(|((right, left), side)| *right = left.wrapping_sub(*side as i32)),
            1 => second.iter_mut().zip(first).for_each(|(right, left)| *right = left.wrapping_sub(*right)),
            2 if wide => first.iter_mut().zip(second).zip(&self.wide).for_each(|((left, right), side)| *left = right.wrapping_add(*side as i32)),
            2 => first.iter_mut().zip(second).for_each(|(left, right)| *left = left.wrapping_add(*right)),
            3 => {
                for (at, (left, right)) in first.iter_mut().zip(second).enumerate() {
                    let (middle, side) = (i64::from(*left), if wide { self.wide[at] } else { i64::from(*right) });
                    *right = (middle - (side >> 1)) as i32; // потерянная половина вернётся вместе с разностью
                    *left = (middle - (side >> 1) + side) as i32;
                }
            }
            _ => {}
        }
        true
    }
}

/// Один канал кадра. `None` — такого способа записи нет.
fn subframe<T: Number>(bits: &mut Bits, out: &mut [T], mut size: u32) -> Option<()> {
    let kind = bits.take(7); // первый бит — ноль
    // Младшие биты, которые во всём кадре нулевые, не записаны.
    let empty = if bits.take(1) != 0 { bits.zeros() + 1 } else { 0 };
    size = size.checked_sub(empty).filter(|size| *size > 0)?;
    match kind {
        0 => out.fill(T::cut(bits.signed(size))),
        1 => out.fill_with(|| T::cut(bits.signed(size))),
        8..=12 => {
            // Готовые способы: прямая, парабола и так далее через прошлые отсчёты.
            const WEIGHTS: [&[i32]; 5] = [&[], &[1], &[-1, 2], &[1, -3, 3], &[-1, 4, -6, 4]];
            predict(bits, out, size, WEIGHTS[kind as usize - 8], false)?;
        }
        32..=63 => predict(bits, out, size, &[0; 32][..kind as usize - 31], true)?,
        _ => return None,
    }
    if empty > 0 {
        out.iter_mut().for_each(|value| *value = T::cut(value.wide() << empty));
    }
    Some(())
}

/// Первые отсчёты как есть, остальные — угаданное плюс ошибка. `own` — веса записаны в кадре, а `weights` говорит только, сколько их.
fn predict<T: Number>(bits: &mut Bits, out: &mut [T], size: u32, weights: &[i32], own: bool) -> Option<()> {
    let order = weights.len();
    if order > out.len() {
        return None;
    }
    out[..order].fill_with(|| T::cut(bits.signed(size)));
    let mut list = [0; 32];
    list[..order].copy_from_slice(weights);
    let (mut shift, mut exact) = (0, 3);
    if own {
        exact = bits.take(4) + 1;
        shift = bits.signed(5);
        if exact == 16 || shift < 0 {
            return None;
        }
        // Первым записан вес ближайшего отсчёта, а нам удобно по порядку: от дальнего к ближнему.
        list[..order].iter_mut().rev().for_each(|weight| *weight = bits.signed(exact) as i32);
    }
    let weights = &list[..order];
    residual(bits, out, order)?;
    // Обычному звуку в 16 битов хватает 32-битного счёта: он втрое быстрее.
    if size + exact + order.max(1).ilog2() <= 32 {
        for at in order..out.len() {
            let guess: i32 =
                out[at - order..at].iter().zip(weights).fold(0, |sum, (value, weight)| sum.wrapping_add((value.wide() as i32).wrapping_mul(*weight)));
            out[at] = T::cut(out[at].wide() + i64::from(guess >> shift));
        }
    } else {
        for at in order..out.len() {
            let guess: i64 =
                out[at - order..at].iter().zip(weights).fold(0, |sum, (value, weight)| sum.wrapping_add(value.wide().wrapping_mul(i64::from(*weight))));
            out[at] = T::cut(out[at].wide().wrapping_add(guess >> shift));
        }
    }
    Some(())
}

/// Ошибки угадывания: кадр поделён на равные части, у каждой — своя длина младшей половины чисел.
fn residual<T: Number>(bits: &mut Bits, out: &mut [T], order: usize) -> Option<()> {
    let long = match bits.take(2) {
        0 => 4,
        1 => 5,
        _ => return None,
    };
    let parts = 1 << bits.take(4);
    let one = out.len() / parts;
    if one * parts != out.len() || one < order {
        return None;
    }
    let mut from = order;
    for part in 1..=parts {
        let low = bits.take(long);
        let part = &mut out[from..part * one];
        from += part.len();
        if low == (1 << long) - 1 {
            // Код только мешал: числа записаны просто.
            let size = bits.take(5);
            part.fill_with(|| T::cut(if size == 0 { 0 } else { bits.signed(size) }));
            continue;
        }
        for value in part {
            let folded = u64::from(bits.zeros()) << low | u64::from(bits.take(low));
            // Знак — в младшем бите: 0, −1, 1, −2, 2…
            *value = T::cut((folded >> 1).cast_signed() ^ -(folded & 1).cast_signed());
        }
        if bits.over {
            return None;
        }
    }
    Some(())
}
