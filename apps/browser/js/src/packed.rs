//! Тексты скриптов в сжатом виде.
//!
//! Функция переводится в команды, когда её впервые позвали, поэтому текст скрипта нужен всё время, пока открыта страница. Но читают из
//! него редко и понемногу. Значит, его выгодно сжать — кусками по 4 КБ, чтобы ради одной функции не разворачивать всё.
//!
//! Способ — как в ZIP: повторы заменяются ссылками «столько-то байтов отсюда назад», а получившиеся знаки записываются кодами разной
//! длины: частые — короткими. Обычно таблицу кодов кладут рядом с каждым куском, но на 4 КБ это дорого. Здесь таблица одна на всё:
//! её посчитали по сжатым программам для браузеров. Чужому тексту она подойдёт хуже, но останется верной.
use alloc::{borrow::Cow, vec::Vec};

pub const BLOCK: usize = 4096;
/// Знаки: 0…255 — сами байты, дальше — повторы разной длины.
const LETTERS: usize = 286;
const FARS: usize = 24;
/// Длины кодов в битах, по шестнадцатеричной цифре на знак.
const LETTER_BITS: &[u8; LETTERS] = b"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb786b9b7b65b9576a778888998977b698b9988999a8aa98989a98999aaab8b8b8b6766577759867566a555688879786bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb45566677777878999abbbbbbbbbbbb";
/// То же для расстояний до повтора.
const FAR_BITS: &[u8; FARS] = b"999977554444444434454557";
/// Самый длинный код знака и расстояния.
const LONGEST: usize = 11;
const FARTHEST: usize = 9;
const SHORTEST: usize = 3;
const MOST: usize = 258;

const fn digit(byte: u8) -> usize {
    (if byte >= b'a' { byte - b'a' + 10 } else { byte - b'0' }) as usize
}
/// Код каждого знака. Коды одной длины идут подряд, а биты в них — задом наперёд: так их удобно брать из младших битов числа.
const fn codes<const N: usize>(bits: &[u8; N]) -> [u16; N] {
    let (mut result, mut code, mut length) = ([0u16; N], 0u32, 1);
    while length <= 15 {
        let mut letter = 0;
        while letter < N {
            if digit(bits[letter]) == length {
                result[letter] = (code.reverse_bits() >> (32 - length)) as u16;
                code += 1;
            }
            letter += 1;
        }
        code <<= 1;
        length += 1;
    }
    result
}
/// Таблица для чтения: по следующим битам — сразу знак (старшие биты) и длина его кода (младшие четыре).
const fn table<const N: usize, const SIZE: usize>(bits: &[u8; N]) -> [u16; SIZE] {
    let (codes, mut result, mut letter) = (codes(bits), [0u16; SIZE], 0);
    while letter < N {
        let length = digit(bits[letter]);
        let mut at = codes[letter] as usize;
        while at < SIZE {
            result[at] = (letter << 4 | length) as u16;
            at += 1 << length;
        }
        letter += 1;
    }
    result
}
static LETTER_CODES: [u16; LETTERS] = codes(LETTER_BITS);
static FAR_CODES: [u16; FARS] = codes(FAR_BITS);
static LETTER_TABLE: [u16; 1 << LONGEST] = table(LETTER_BITS);
static FAR_TABLE: [u16; 1 << FARTHEST] = table(FAR_BITS);

/// Длины повторов собраны в группы: в знаке — номер группы, а место внутри неё — лишними битами. Ответ: номер группы, сколько лишних
/// битов и что в них.
fn length_group(length: usize) -> (usize, u32, u32) {
    let length = (length - SHORTEST) as u32;
    if length < 8 {
        return (256 + length as usize, 0, 0);
    }
    let extra = 29 - length.leading_zeros();
    (256 + (4 * extra + (length >> extra)) as usize, extra, length & ((1 << extra) - 1))
}
fn far_group(far: usize) -> (usize, u32, u32) {
    let far = far as u32 - 1;
    if far < 4 {
        return (far as usize, 0, 0);
    }
    let extra = 30 - far.leading_zeros();
    ((2 * extra + (far >> extra)) as usize, extra, far & ((1 << extra) - 1))
}

/// Запись битами: младшие вперёд.
struct Writer {
    bytes: Vec<u8>,
    hold: u32,
    count: u32,
}
impl Writer {
    fn put(&mut self, bits: u32, count: u32) {
        self.hold |= bits << self.count;
        self.count += count;
        while self.count >= 8 {
            self.bytes.push(self.hold as u8);
            self.hold >>= 8;
            self.count -= 8;
        }
    }
}
/// Сжатый текст: куски стоят подряд, `starts` — где какой начинается.
pub struct Packed {
    size: usize,
    starts: Cow<'static, [u32]>,
    bytes: Cow<'static, [u8]>,
}
impl Packed {
    pub fn new(text: &[u8]) -> Packed {
        const NONE: u16 = u16::MAX;
        /// Сколько прошлых мест с тем же началом проверить.
        const TRIES: usize = 4;
        let mut to = Writer { bytes: Vec::with_capacity(text.len() * 2 / 5), hold: 0, count: 0 };
        let mut starts = Vec::with_capacity(text.len() / BLOCK + 2);
        // Где последний раз встречались такие три байта и где — перед тем местом.
        let (mut last, mut before) = (alloc::vec![NONE; 1024], alloc::vec![NONE; BLOCK]);
        for block in text.chunks(BLOCK) {
            starts.push(to.bytes.len() as u32);
            last.fill(NONE);
            let mut at = 0;
            while at < block.len() {
                let (mut best, mut far) = (0, 0);
                let key = |at: usize| (((block[at] as u32) << 16 | (block[at + 1] as u32) << 8 | block[at + 2] as u32).wrapping_mul(0x9E37_79B1) >> 22) as usize;
                if at + SHORTEST <= block.len() {
                    let (mut place, most) = (last[key(at)], (block.len() - at).min(MOST));
                    for _ in 0..TRIES {
                        if place == NONE {
                            break;
                        }
                        let from = place as usize;
                        let same = (0..most).take_while(|step| block[from + step] == block[at + step]).count();
                        if same > best {
                            (best, far) = (same, at - from);
                        }
                        place = before[from];
                    }
                }
                // Короткий повтор издалека записать дороже, чем сами байты.
                let step = if best > SHORTEST || best == SHORTEST && far < 512 { best } else { 1 };
                if step == 1 {
                    let letter = block[at] as usize;
                    to.put(LETTER_CODES[letter] as u32, digit(LETTER_BITS[letter]) as u32);
                } else {
                    let (letter, extra, rest) = length_group(step);
                    to.put(LETTER_CODES[letter] as u32, digit(LETTER_BITS[letter]) as u32);
                    to.put(rest, extra);
                    let (group, extra, rest) = far_group(far);
                    to.put(FAR_CODES[group] as u32, digit(FAR_BITS[group]) as u32);
                    to.put(rest, extra);
                }
                for place in at..(at + step).min((block.len() + 1).saturating_sub(SHORTEST)) {
                    let key = key(place);
                    before[place] = last[key];
                    last[key] = place as u16;
                }
                at += step;
            }
            // Следующий кусок начинается с целого байта.
            to.put(0, (8 - to.count) & 7);
        }
        to.bytes.shrink_to_fit();
        Packed { size: text.len(), starts: starts.into(), bytes: to.bytes.into() }
    }
    /// Сжатое заранее, при сборке браузера: см. `web/build.rs`.
    pub const fn ready(size: usize, starts: &'static [u32], bytes: &'static [u8]) -> Packed {
        Packed { size, starts: Cow::Borrowed(starts), bytes: Cow::Borrowed(bytes) }
    }
    pub fn parts(&self) -> (usize, &[u32], &[u8]) {
        (self.size, &self.starts, &self.bytes)
    }
    pub fn bytes(&self) -> usize {
        self.bytes.len() + self.starts.len() * 4
    }
    /// Весь текст целиком.
    pub fn whole(&self) -> Vec<u8> {
        let (mut all, mut part) = (Vec::with_capacity(self.size), Vec::new());
        for index in 0..self.size.div_ceil(BLOCK) {
            self.unpack(index, &mut part);
            all.extend_from_slice(&part);
        }
        all
    }
    /// Развернуть кусок номер `index` в `to`.
    fn unpack(&self, index: usize, to: &mut Vec<u8>) {
        let size = (self.size - index * BLOCK).min(BLOCK);
        let (mut from, mut hold, mut count) = (self.starts[index] as usize, 0u32, 0u32);
        to.clear();
        to.reserve_exact(BLOCK);
        macro_rules! more {
            () => {
                while count <= 24 {
                    hold |= (self.bytes.get(from).copied().unwrap_or(0) as u32) << count;
                    from += 1;
                    count += 8;
                }
            };
        }
        macro_rules! take {
            ($bits:expr) => {{
                let bits = $bits;
                let value = hold & ((1 << bits) - 1);
                hold >>= bits;
                count -= bits;
                value
            }};
        }
        while to.len() < size {
            more!();
            let one = LETTER_TABLE[hold as usize & ((1 << LONGEST) - 1)] as u32;
            take!(one & 15);
            let letter = one >> 4;
            if letter < 256 {
                to.push(letter as u8);
                continue;
            }
            let mut length = letter - 256;
            if length >= 8 {
                let extra = length / 4 - 1;
                length = ((4 + length % 4) << extra) + take!(extra);
            }
            more!();
            let one = FAR_TABLE[hold as usize & ((1 << FARTHEST) - 1)] as u32;
            take!(one & 15);
            let mut far = one >> 4;
            if far >= 4 {
                let extra = far / 2 - 1;
                far = ((2 + far % 2) << extra) + take!(extra);
            }
            let start = to.len() - far as usize - 1;
            // Повтор может захватить и то, что сам только что записал: поэтому по одному байту.
            for place in start..start + length as usize + SHORTEST {
                let byte = to[place];
                to.push(byte);
            }
        }
    }
}

/// Как хранится текст скрипта.
pub enum Store {
    Whole(Vec<u8>),
    Packed(Packed),
    /// Он на диске: номер, под которым его знает программа браузера, и длина.
    Away(u64, usize),
}
/// Прочитать с диска кусок текста с этим номером. `false` — не вышло.
pub type Kept = fn(u64, usize, &mut [u8]) -> bool;
impl Default for Store {
    fn default() -> Store {
        Store::Whole(Vec::new())
    }
}
impl From<Vec<u8>> for Store {
    fn from(text: Vec<u8>) -> Store {
        Store::Whole(text)
    }
}
impl From<Packed> for Store {
    fn from(text: Packed) -> Store {
        Store::Packed(text)
    }
}
impl Store {
    pub fn len(&self) -> usize {
        match self {
            Store::Whole(text) => text.len(),
            Store::Packed(packed) => packed.size,
            Store::Away(_, size) => *size,
        }
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// Сколько памяти занимает.
    pub fn bytes(&self) -> usize {
        match self {
            Store::Away(..) => 0,
            Store::Whole(text) => text.capacity(),
            Store::Packed(packed) => packed.bytes(),
        }
    }
    /// Весь текст целиком. `None` — на диске его больше нет.
    pub fn whole(self, kept: Kept) -> Option<Vec<u8>> {
        match self {
            Store::Whole(text) => Some(text),
            Store::Packed(packed) => Some(packed.whole()),
            Store::Away(number, size) => {
                let mut text = alloc::vec![0; size];
                kept(number, 0, &mut text).then_some(text)
            }
        }
    }
    /// Кусок текста. `shelf` — полка с кусками, которые развернули недавно.
    pub fn part<'a>(&'a self, shelf: &mut Shelf, from: usize, to: usize) -> Cow<'a, [u8]> {
        match self {
            Store::Whole(text) => return Cow::Borrowed(&text[from..to]),
            _ => {}
        }
        let (mut text, mut at) = (Vec::with_capacity(to - from), from);
        while at < to {
            let (index, first) = (at / BLOCK, at % BLOCK);
            let block = shelf.block(self, index);
            let last = (to - index * BLOCK).min(block.len());
            text.extend_from_slice(&block[first..last]);
            at = index * BLOCK + last;
        }
        Cow::Owned(text)
    }
    /// Строка и место в ней, считая с единицы. `lines` — ответ функции `lines` про этот же текст.
    pub fn place(&self, shelf: &mut Shelf, lines: &[u32], at: usize) -> (usize, usize) {
        let mut block = at / BLOCK;
        let before = lines.get(block).map_or(0, |count| *count as usize);
        let part = self.part(shelf, block * BLOCK, at.min(self.len()));
        let line = before + part.iter().filter(|byte| **byte == b'\n').count() + 1;
        let start = match part.iter().rposition(|byte| *byte == b'\n') {
            Some(end) => block * BLOCK + end + 1,
            None if before == 0 => 0,
            None => {
                // Строка началась раньше: в последнем из кусков, где кончалась хоть одна.
                while block > 0 && lines[block] == lines[block - 1] {
                    block -= 1;
                }
                let from = block.saturating_sub(1) * BLOCK;
                from + self.part(shelf, from, block * BLOCK).iter().rposition(|byte| *byte == b'\n').map_or(0, |end| end + 1)
            }
        };
        (line, at.saturating_sub(start) + 1)
    }
}
/// Сколько строк кончилось до каждого куска текста.
pub fn lines(text: &[u8]) -> Vec<u32> {
    let mut sum = 0;
    text.chunks(BLOCK)
        .map(|part| {
            let before = sum;
            sum += part.iter().filter(|byte| **byte == b'\n').count() as u32;
            before
        })
        .collect()
}
/// Недавно развёрнутые куски: функции, которые нужны одна за другой, часто и в тексте стоят рядом.
#[derive(Default)]
pub struct Shelf {
    /// Чей кусок (адрес сжатого текста или номер на диске), какой по счёту, когда брали и сам текст.
    places: Vec<(u64, usize, u32, Vec<u8>)>,
    tick: u32,
    /// Кто читает тексты с диска.
    pub kept: Option<Kept>,
}
impl Shelf {
    const PLACES: usize = 8;
    fn block(&mut self, store: &Store, index: usize) -> &[u8] {
        self.tick += 1;
        let owner = match store {
            Store::Packed(packed) => packed.bytes.as_ptr() as u64,
            Store::Away(number, _) => *number,
            _ => 0,
        };
        let at = match self.places.iter().position(|one| one.0 == owner && one.1 == index) {
            Some(at) => at,
            None => {
                let at = if self.places.len() < Shelf::PLACES {
                    self.places.push((0, 0, 0, Vec::new()));
                    self.places.len() - 1
                } else {
                    (0..Shelf::PLACES).min_by_key(|at| self.places[*at].2).unwrap_or(0)
                };
                let to = &mut self.places[at].3;
                match store {
                    Store::Packed(packed) => packed.unpack(index, to),
                    // Диск вынули — вместо текста нули. Разбор на них споткнётся, и вызов функции закончится ошибкой, а не чем-нибудь похуже.
                    store => {
                        to.clear();
                        to.resize((store.len() - index * BLOCK).min(BLOCK), 0);
                        if let (Store::Away(number, _), Some(read)) = (store, self.kept)
                            && !read(*number, index * BLOCK, to)
                        {
                            to.fill(0);
                        }
                    }
                }
                (self.places[at].0, self.places[at].1) = (owner, index);
                at
            }
        };
        self.places[at].2 = self.tick;
        &self.places[at].3
    }
    /// Освободить полку: странице сейчас не до скриптов.
    pub fn clear(&mut self) {
        self.places = Vec::new();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn places_of_lines() {
        // Короткие строки, потом одна на три куска, потом снова короткие.
        let mut text = Vec::new();
        for number in 0..900 {
            text.extend_from_slice(alloc::format!("line {number}\n").as_bytes());
        }
        text.resize(text.len() + 3 * BLOCK, b'x');
        text.extend_from_slice(b"\nlast\nend");
        let counts = lines(&text);
        let store = Store::Packed(Packed::new(&text));
        let mut shelf = Shelf::default();
        let (mut line, mut column) = (1, 1);
        for at in 0..=text.len() {
            if at % 7 == 0 || at + 20 > text.len() {
                assert_eq!(store.place(&mut shelf, &counts, at), (line, column), "{at}");
            }
            (line, column) = if text.get(at) == Some(&b'\n') { (line + 1, 1) } else { (line, column + 1) };
        }
    }
    #[test]
    fn packs_and_unpacks() {
        let mut seed = 1u32;
        let mut random = move || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            seed >> 16
        };
        let words = [&b"function(e,t){return "[..], b"this.", b"const ", b"=>", b"\"use strict\";", "Привет".as_bytes(), b"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"];
        for size in [0, 1, 2, 3, 100, 4095, 4096, 4097, 50_000] {
            let mut text = Vec::new();
            while text.len() < size {
                match random() % 3 {
                    0 => text.push(random() as u8),
                    _ => text.extend_from_slice(words[random() as usize % words.len()]),
                }
            }
            text.truncate(size);
            let (store, mut shelf) = (Store::Packed(Packed::new(&text)), Shelf::default());
            assert_eq!(&*store.part(&mut shelf, 0, size), &text[..]);
            for _ in 0..200 {
                let from = random() as usize % (size + 1);
                let to = from + random() as usize % (size - from + 1);
                assert_eq!(&*store.part(&mut shelf, from, to), &text[from..to]);
            }
        }
    }
    #[test]
    fn long_repeats() {
        for length in SHORTEST..=MOST + 5 {
            let text: Vec<u8> = core::iter::once(b'x').chain((0..length).map(|_| b'y')).chain(*b"z").collect();
            assert_eq!(&*Store::Packed(Packed::new(&text)).part(&mut Shelf::default(), 0, text.len()), &text[..]);
        }
    }
}
