//! Распаковка того, что сервер прислал сжатым (`Content-Encoding: gzip` и `deflate`).
//!
//! Сжатие называется Deflate и держится на двух мыслях. Первая: повторы. Вместо куска, который уже встречался, пишут «вернись на 40
//! байтов и возьми оттуда 7». Вторая: частым знакам — короткие коды, редким — длинные; такие коды придумал Хаффман. Текст страницы от этого
//! становится в 4–6 раз меньше и приходит во столько же раз быстрее.
//!
//! Повторы берём прямо из готового текста: он всё равно лежит в памяти целиком.
use os::alloc::{vec, vec::Vec};

/// Биты по порядку, с младшего.
struct Bits<'a> {
    data: &'a [u8],
    at: usize,
    word: u32,
    have: u32,
}
impl Bits<'_> {
    /// Долить биты в запас: после этого их не меньше 25, а у конца данных — нули.
    #[inline]
    fn fill(&mut self) {
        while self.have <= 24 {
            self.word |= u32::from(self.data.get(self.at).copied().unwrap_or(0)) << self.have;
            self.at += 1;
            self.have += 8;
        }
    }
    #[inline]
    fn take(&mut self, count: u32) -> u32 {
        self.fill();
        let value = self.word & ((1 << count) - 1);
        self.word >>= count;
        self.have -= count;
        value
    }
    /// Данные кончились раньше, чем должны были.
    fn is_over(&self) -> bool {
        self.at > self.data.len() + 4
    }
}

/// Коды не длиннее стольких битов находятся по таблице сразу.
const FAST: u32 = 9;
/// Коды Хаффмана: по следующим битам — знак и длина его кода.
struct Codes {
    /// Знак << 4 | длина; 0 — код длиннее `FAST`.
    fast: Vec<u16>,
    /// Сколько кодов каждой длины и знаки по возрастанию кодов — для длинных.
    count: [u16; 16],
    signs: Vec<u16>,
}
impl Codes {
    fn new(sizes: &[u8]) -> Codes {
        let mut count = [0u16; 16];
        sizes.iter().for_each(|size| count[usize::from(*size)] += 1);
        count[0] = 0;
        let mut first = [0u16; 16];
        for size in 1..16 {
            first[size] = first[size - 1] + count[size - 1];
        }
        let mut signs = vec![0; sizes.len()];
        let mut place = first;
        for (sign, size) in sizes.iter().enumerate().filter(|(_, size)| **size != 0) {
            signs[usize::from(place[usize::from(*size)])] = sign as u16;
            place[usize::from(*size)] += 1;
        }
        // Код пишут старшим битом вперёд, а биты в файле идут с младшего: для таблицы его переворачиваем.
        let mut fast = vec![0u16; 1 << FAST];
        let mut code = 0u32;
        for size in 1..=FAST {
            code <<= 1;
            for number in 0..u32::from(count[size as usize]) {
                let sign = signs[usize::from(first[size as usize]) + number as usize];
                let turned = (code + number).reverse_bits() >> (32 - size);
                let mut at = turned;
                while at < 1 << FAST {
                    fast[at as usize] = sign << 4 | size as u16;
                    at += 1 << size;
                }
            }
            code += u32::from(count[size as usize]);
        }
        Codes { fast, count, signs }
    }
    #[inline]
    fn read(&self, bits: &mut Bits) -> Option<u32> {
        bits.fill();
        let found = self.fast[(bits.word & ((1 << FAST) - 1)) as usize];
        if found != 0 {
            let size = u32::from(found & 15);
            bits.word >>= size;
            bits.have -= size;
            return Some(u32::from(found >> 4));
        }
        // Длинный код: добавляем по биту, пока он не попадёт в свою длину.
        let (mut code, mut first, mut index) = (0u32, 0u32, 0u32);
        for size in 1..16 {
            code |= bits.word & 1;
            bits.word >>= 1;
            bits.have -= 1;
            let count = u32::from(self.count[size]);
            if code < first + count {
                return self.signs.get((index + code - first) as usize).map(|sign| u32::from(*sign));
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        None
    }
}

const LONG: [(u16, u8); 29] = [
    (3, 0), (4, 0), (5, 0), (6, 0), (7, 0), (8, 0), (9, 0), (10, 0), (11, 1), (13, 1), (15, 1), (17, 1), (19, 2), (23, 2), (27, 2), (31, 2), (35, 3), (43, 3), (51, 3), (59, 3), (67, 4), (83, 4),
    (99, 4), (115, 4), (131, 5), (163, 5), (195, 5), (227, 5), (258, 0),
];
const BACK: [(u16, u8); 30] = [
    (1, 0), (2, 0), (3, 0), (4, 0), (5, 1), (7, 1), (9, 2), (13, 2), (17, 3), (25, 3), (33, 4), (49, 4), (65, 5), (97, 5), (129, 6), (193, 6), (257, 7), (385, 7), (513, 8), (769, 8), (1025, 9),
    (1537, 9), (2049, 10), (3073, 10), (4097, 11), (6145, 11), (8193, 12), (12289, 12), (16385, 13), (24577, 13),
];
/// В каком порядке записаны длины кодов для самих длин.
const ORDER: [u8; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];

/// Распаковать данные Deflate. `most` — больше этого не распаковываем: маленький файл может притворяться и нарочно раздуться до гигабайтов.
pub fn deflate(data: &[u8], most: usize) -> Option<Vec<u8>> {
    let mut bits = Bits { data, at: 0, word: 0, have: 0 };
    let mut out: Vec<u8> = Vec::new();
    out.try_reserve(data.len().saturating_mul(4).min(most)).ok()?;
    loop {
        let last = bits.take(1) == 1;
        match bits.take(2) {
            0 => {
                // Без сжатия: с целого байта длина, она же наоборот, и сами байты.
                let whole = bits.have / 8;
                let at = bits.at - whole as usize;
                (bits.word, bits.have) = (0, 0);
                let head = data.get(at..at + 4)?;
                let size = usize::from(u16::from_le_bytes([head[0], head[1]]));
                if size != usize::from(!u16::from_le_bytes([head[2], head[3]])) || out.len() + size > most {
                    return None;
                }
                out.extend_from_slice(data.get(at + 4..at + 4 + size)?);
                bits.at = at + 4 + size;
            }
            kind @ (1 | 2) => {
                let (signs, backs) = if kind == 1 { plain_codes() } else { own_codes(&mut bits)? };
                pieces(&mut bits, &signs, &backs, &mut out, most)?;
            }
            _ => return None,
        }
        if last {
            out.shrink_to_fit();
            return Some(out);
        }
        if bits.is_over() {
            return None;
        }
    }
}
/// Коды, о которых договорились заранее.
fn plain_codes() -> (Codes, Codes) {
    let mut sizes = [8u8; 288];
    sizes[144..256].fill(9);
    sizes[256..280].fill(7);
    (Codes::new(&sizes), Codes::new(&[5; 30]))
}
/// Коды, записанные в начале куска. Их длины сами сжаты такими же кодами.
fn own_codes(bits: &mut Bits) -> Option<(Codes, Codes)> {
    let (signs, backs, count) = (bits.take(5) as usize + 257, bits.take(5) as usize + 1, bits.take(4) as usize + 4);
    let mut sizes = [0u8; 19];
    for place in &ORDER[..count] {
        sizes[usize::from(*place)] = bits.take(3) as u8;
    }
    let codes = Codes::new(&sizes);
    let mut sizes = [0u8; 320];
    let mut at = 0;
    while at < signs + backs {
        let (size, times) = match codes.read(bits)? {
            16 => (*sizes.get(at.checked_sub(1)?)?, 3 + bits.take(2)),
            17 => (0, 3 + bits.take(3)),
            18 => (0, 11 + bits.take(7)),
            size => (size as u8, 1),
        };
        sizes.get_mut(at..at + times as usize)?.fill(size);
        at += times as usize;
    }
    (at == signs + backs).then(|| (Codes::new(&sizes[..signs]), Codes::new(&sizes[signs..at])))
}
fn pieces(bits: &mut Bits, signs: &Codes, backs: &Codes, out: &mut Vec<u8>, most: usize) -> Option<()> {
    loop {
        let sign = signs.read(bits)?;
        if sign < 256 {
            out.push(sign as u8);
        } else if sign == 256 {
            return Some(());
        } else {
            let (size, more) = *LONG.get(sign as usize - 257)?;
            let size = usize::from(size) + bits.take(more.into()) as usize;
            let (back, more) = *BACK.get(backs.read(bits)? as usize)?;
            let back = usize::from(back) + bits.take(more.into()) as usize;
            let from = out.len().checked_sub(back)?;
            // Кусок может заходить сам в себя: «вернись на 1 и возьми 100» — это сто одинаковых знаков.
            if back >= size {
                out.extend_from_within(from..from + size);
            } else {
                (from..from + size).for_each(|at| out.push(out[at]));
            }
        }
        if out.len() > most || bits.is_over() {
            return None;
        }
    }
}
/// Распаковать ответ сервера: `gzip` — со своим заголовком, `deflate` — в обёртке zlib или без неё.
pub fn unpack(data: &[u8], most: usize) -> Option<Vec<u8>> {
    if data.starts_with(&[0x1F, 0x8B, 8]) {
        let marks = *data.get(3)?;
        let mut at = 10;
        if marks & 4 != 0 {
            at += 2 + usize::from(u16::from_le_bytes([*data.get(at)?, *data.get(at + 1)?]));
        }
        // Имя файла и пояснение кончаются нулём.
        for mark in [8, 16] {
            if marks & mark != 0 {
                at += data.get(at..)?.iter().position(|byte| *byte == 0)? + 1;
            }
        }
        if marks & 2 != 0 {
            at += 2;
        }
        return deflate(data.get(at..)?, most);
    }
    let wrapped = data.len() > 2 && data[0] & 15 == 8 && u16::from_be_bytes([data[0], data[1]]) % 31 == 0;
    deflate(if wrapped { &data[2..] } else { data }, most)
}
