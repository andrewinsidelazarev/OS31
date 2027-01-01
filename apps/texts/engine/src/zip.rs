//! ZIP: файл DOCX — это обычный архив ZIP, в котором лежат файлы XML и картинки.
//!
//! КАК УСТРОЕН АРХИВ. Файлы лежат друг за другом, перед каждым — короткий заголовок. А в самом конце архива стоит
//! ОГЛАВЛЕНИЕ: имена, размеры и где что начинается. Читать надо с конца: заголовкам перед файлами верить нельзя, там
//! размеры часто не заполнены.
//!
//! КАК СЖАТО. Способ один — DEFLATE. Лента состоит из букв и ПОВТОРОВ: «скопируй 40 байтов, которые были 5000 байтов
//! назад». Частое записано короткими кодами, редкое — длинными (коды Хаффмана). Чтение понимает все три вида кусков.
//! Записываем мы проще всех: повторы ищем, а коды берём готовые, одинаковые для всех файлов. XML так сжимается раз в
//! шесть-восемь, а таблиц в памяти почти не нужно.
//!
//! Испорченный архив — это `None`, а не падение программы.
use alloc::{string::String, vec, vec::Vec};

fn u16_at(bytes: &[u8], at: usize) -> Option<usize> {
    Some(usize::from(u16::from_le_bytes([*bytes.get(at)?, *bytes.get(at + 1)?])))
}
fn u32_at(bytes: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes([*bytes.get(at)?, *bytes.get(at + 1)?, *bytes.get(at + 2)?, *bytes.get(at + 3)?]) as usize)
}

struct Entry {
    name: String,
    /// 0 — лежит как есть, 8 — DEFLATE.
    method: usize,
    packed: usize,
    whole: usize,
    sum: u32,
    head: usize,
    locked: bool,
}
/// Открытый архив: оглавление и сами байты файла.
pub struct Zip<'a> {
    bytes: &'a [u8],
    entries: Vec<Entry>,
}
impl<'a> Zip<'a> {
    pub fn open(bytes: &'a [u8]) -> Option<Zip<'a>> {
        // Конец оглавления — последние 22 байта, если за ними нет примечания (оно не длиннее 65 535).
        let from = bytes.len().checked_sub(22)?;
        let end = (from.saturating_sub(65_535)..=from).rev().find(|at| bytes[*at..].starts_with(b"PK\x05\x06"))?;
        let (count, mut at) = (u16_at(bytes, end + 10)?, u32_at(bytes, end + 16)?);
        let mut entries = Vec::new();
        for _ in 0..count {
            if bytes.get(at..at + 4)? != b"PK\x01\x02" {
                return None;
            }
            let (name, extra, note) = (u16_at(bytes, at + 28)?, u16_at(bytes, at + 30)?, u16_at(bytes, at + 32)?);
            entries.push(Entry {
                name: String::from_utf8_lossy(bytes.get(at + 46..at + 46 + name)?).replace('\\', "/"),
                method: u16_at(bytes, at + 10)?,
                packed: u32_at(bytes, at + 20)?,
                whole: u32_at(bytes, at + 24)?,
                sum: u32_at(bytes, at + 16)? as u32,
                head: u32_at(bytes, at + 42)?,
                locked: u16_at(bytes, at + 8)? & 1 != 0,
            });
            at += 46 + name + extra + note;
        }
        Some(Zip { bytes, entries })
    }
    /// Имена файлов архива.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().map(|entry| entry.name.as_str())
    }
    /// Сколько байтов во всех файлах вместе, если их распаковать.
    pub fn whole(&self) -> usize {
        self.entries.iter().fold(0, |all, entry| all.saturating_add(entry.whole))
    }
    /// Распаковать файл. `limit` — больше этого он быть не может: крошечный архив умеет распаковаться в гигабайты.
    pub fn file(&self, name: &str, limit: usize) -> Option<Vec<u8>> {
        // Имена в DOCX сравнивают без учёта больших и маленьких букв.
        let entry = self.entries.iter().find(|entry| entry.name.eq_ignore_ascii_case(name))?;
        if entry.locked || entry.whole > limit || self.bytes.get(entry.head..entry.head + 4)? != b"PK\x03\x04" {
            return None;
        }
        let from = entry.head + 30 + u16_at(self.bytes, entry.head + 26)? + u16_at(self.bytes, entry.head + 28)?;
        let packed = self.bytes.get(from..from.checked_add(entry.packed)?)?;
        let whole = match entry.method {
            0 => packed.to_vec(),
            8 => unpack(packed, entry.whole)?,
            _ => return None,
        };
        (whole.len() == entry.whole && sum(&whole) == entry.sum).then_some(whole)
    }
}

/// Контрольная сумма CRC-32: по ней видно, что файл дошёл целым.
pub fn sum(bytes: &[u8]) -> u32 {
    !more(!0, bytes)
}
/// Продолжить счёт следующим куском. Начинают с `!0`, а в конце переворачивают биты.
fn more(sum: u32, bytes: &[u8]) -> u32 {
    const TABLE: [u32; 256] = {
        let mut table = [0; 256];
        let mut i = 0;
        while i < 256 {
            let (mut value, mut bit) = (i as u32, 0);
            while bit < 8 {
                value = if value & 1 != 0 { value >> 1 ^ 0xEDB8_8320 } else { value >> 1 };
                bit += 1;
            }
            table[i] = value;
            i += 1;
        }
        table
    };
    bytes.iter().fold(sum, |sum, byte| sum >> 8 ^ TABLE[((sum ^ u32::from(*byte)) & 255) as usize])
}

// ---- Распаковка ----

/// Биты ленты: байт за байтом, от младшего к старшему.
struct Bits<'a> {
    from: &'a [u8],
    at: usize,
    ready: u32,
    count: u32,
}
impl Bits<'_> {
    fn fill(&mut self) {
        while self.count <= 24 {
            // За концом ленты идут нули: последнему коду нужно заглянуть чуть дальше конца.
            self.ready |= u32::from(self.from.get(self.at).copied().unwrap_or(0)) << self.count;
            (self.at, self.count) = (self.at + 1, self.count + 8);
        }
    }
    /// До 16 битов за раз.
    fn take(&mut self, count: u32) -> usize {
        self.fill();
        let value = self.ready & ((1 << count) - 1);
        (self.ready, self.count) = (self.ready >> count, self.count - count);
        value as usize
    }
    /// Кончилась ли лента на самом деле.
    fn over(&self) -> bool {
        self.at.saturating_sub(self.count as usize / 8) > self.from.len()
    }
}
/// Коды Хаффмана. Короткие коды находятся сразу по таблице, длинные — перебором длин.
struct Codes {
    /// По первым `QUICK` битам: номер и длина кода. 0 — код длиннее.
    quick: Vec<u16>,
    count: [u16; 16],
    order: Vec<u16>,
}
const QUICK: u32 = 9;
impl Codes {
    fn new(lengths: &[u8]) -> Option<Codes> {
        let mut it = Codes { quick: vec![0; 1 << QUICK], count: [0; 16], order: Vec::with_capacity(lengths.len()) };
        for length in lengths.iter().filter(|length| **length > 0) {
            *it.count.get_mut(usize::from(*length))? += 1;
        }
        let mut code = 0u32;
        for length in 1..16u32 {
            for (what, _) in lengths.iter().enumerate().filter(|(_, one)| u32::from(**one) == length) {
                it.order.push(what as u16);
                if length <= QUICK {
                    // Код записан старшим битом вперёд, а биты мы берём с младшего: переворачиваем.
                    let first = (code.reverse_bits() >> (32 - length)) as usize;
                    it.quick.iter_mut().skip(first).step_by(1 << length).for_each(|place| *place = (what as u16) << 4 | length as u16);
                }
                code += 1;
            }
            if code > 1 << length {
                return None; // кодов больше, чем бывает
            }
            code <<= 1;
        }
        Some(it)
    }
    fn read(&self, bits: &mut Bits) -> Option<usize> {
        bits.fill();
        let what = self.quick[(bits.ready & ((1 << QUICK) - 1)) as usize];
        if what != 0 {
            bits.take(u32::from(what & 15));
            return Some(usize::from(what >> 4));
        }
        let (mut code, mut first, mut from) = (0u32, 0u32, 0u32);
        for length in 1..16 {
            code |= bits.ready >> (length - 1) & 1;
            let count = u32::from(self.count[length as usize]);
            if code.wrapping_sub(first) < count {
                bits.take(length);
                return self.order.get((from + code - first) as usize).map(|what| usize::from(*what));
            }
            (from, first, code) = (from + count, (first + count) << 1, code << 1);
        }
        None
    }
}
/// Длина повтора: с какой начинается и сколько битов добавить.
const LONG: [(u16, u8); 29] = [
    (3, 0), (4, 0), (5, 0), (6, 0), (7, 0), (8, 0), (9, 0), (10, 0), (11, 1), (13, 1), (15, 1), (17, 1), (19, 2), (23, 2), (27, 2), (31, 2), (35, 3), (43, 3), (51, 3), (59, 3), (67, 4), (83, 4), (99, 4),
    (115, 4), (131, 5), (163, 5), (195, 5), (227, 5), (258, 0),
];
/// Расстояние назад — так же.
const FAR: [(u16, u8); 30] = [
    (1, 0), (2, 0), (3, 0), (4, 0), (5, 1), (7, 1), (9, 2), (13, 2), (17, 3), (25, 3), (33, 4), (49, 4), (65, 5), (97, 5), (129, 6), (193, 6), (257, 7), (385, 7), (513, 8), (769, 8), (1025, 9), (1537, 9),
    (2049, 10), (3073, 10), (4097, 11), (6145, 11), (8193, 12), (12289, 12), (16385, 13), (24577, 13),
];
/// Готовые коды: буквы 0–143 по 8 битов, 144–255 по 9, повторы по 7 и 8.
fn ready_made() -> [u8; 288] {
    core::array::from_fn(|i| match i {
        0..=143 => 8,
        144..=255 => 9,
        256..=279 => 7,
        _ => 8,
    })
}
/// Распаковать DEFLATE. `whole` — сколько байтов должно выйти.
pub fn unpack(from: &[u8], whole: usize) -> Option<Vec<u8>> {
    let mut bits = Bits { from, at: 0, ready: 0, count: 0 };
    let mut out: Vec<u8> = Vec::new();
    // Обещанному размеру не верим: место берём по мере надобности, но не мельчим.
    out.try_reserve(whole.min(from.len().saturating_mul(8).saturating_add(1024))).ok()?;
    loop {
        let last = bits.take(1) == 1;
        let (letters, distances) = match bits.take(2) {
            0 => {
                // Кусок без сжатия: с границы байта, перед ним длина.
                bits.take(bits.count % 8);
                let (size, check) = (bits.take(16), bits.take(16));
                let at = bits.at - bits.count as usize / 8;
                if size != !check & 0xFFFF || out.len() + size > whole {
                    return None;
                }
                out.extend_from_slice(from.get(at..at + size)?);
                bits = Bits { from, at: at + size, ready: 0, count: 0 };
                if last {
                    return Some(out);
                }
                continue;
            }
            1 => (Codes::new(&ready_made())?, Codes::new(&[5; 30])?),
            2 => {
                // Свои таблицы: длины кодов, сами сжатые кодами.
                const ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];
                let (letters, distances, count) = (bits.take(5) + 257, bits.take(5) + 1, bits.take(4) + 4);
                let mut short = [0u8; 19];
                for place in &ORDER[..count] {
                    short[*place] = bits.take(3) as u8;
                }
                let (short, mut lengths) = (Codes::new(&short)?, Vec::with_capacity(320));
                while lengths.len() < letters + distances {
                    let (what, times) = match short.read(&mut bits)? {
                        what @ 0..=15 => (what as u8, 1),
                        16 => (*lengths.last()?, 3 + bits.take(2)),
                        17 => (0, 3 + bits.take(3)),
                        _ => (0, 11 + bits.take(7)),
                    };
                    lengths.resize(lengths.len() + times, what);
                }
                (Codes::new(&lengths[..letters])?, Codes::new(lengths.get(letters..letters + distances)?)?)
            }
            _ => return None,
        };
        loop {
            match letters.read(&mut bits)? {
                letter @ 0..=255 => {
                    if out.len() == whole {
                        return None;
                    }
                    out.push(letter as u8);
                }
                256 => break,
                what => {
                    let (base, more) = *LONG.get(what - 257)?;
                    let long = usize::from(base) + bits.take(u32::from(more));
                    let (base, more) = *FAR.get(distances.read(&mut bits)?)?;
                    let far = usize::from(base) + bits.take(u32::from(more));
                    let start = out.len().checked_sub(far)?;
                    if out.len() + long > whole {
                        return None;
                    }
                    if far >= long {
                        out.extend_from_within(start..start + long);
                    } else {
                        for at in start..start + long {
                            out.push(out[at]); // повтор заходит сам на себя: «ababab»
                        }
                    }
                }
            }
            if bits.over() {
                return None;
            }
        }
        if last {
            return Some(out);
        }
    }
}

// ---- Сжатие ----

/// Лента, которая сжимается по частям.
struct Packer {
    out: Vec<u8>,
    ready: u64,
    count: u32,
    /// Последние 32 КБ и то, что ещё не сжато.
    window: Vec<u8>,
    at: usize,
    /// Где в последний раз встретилась такая тройка байтов: место в ленте плюс один.
    seen: Vec<u32>,
    /// Сколько байтов уже ушло из окна.
    gone: usize,
    whole: usize,
}
const HASH: u32 = 12;
const BACK: usize = 32_768;
impl Packer {
    fn new() -> Packer {
        let mut it = Packer { out: Vec::new(), ready: 0, count: 0, window: Vec::new(), at: 0, seen: vec![0; 1 << HASH], gone: 0, whole: 0 };
        it.bits(1, 1); // единственный кусок — он же последний
        it.bits(1, 2); // коды готовые
        it
    }
    fn bits(&mut self, value: u32, count: u32) {
        self.ready |= u64::from(value) << self.count;
        self.count += count;
        while self.count >= 8 {
            self.out.push(self.ready as u8);
            (self.ready, self.count) = (self.ready >> 8, self.count - 8);
        }
    }
    fn code(&mut self, code: u32, length: u32) {
        self.bits(code.reverse_bits() >> (32 - length), length);
    }
    fn letter(&mut self, what: u32) {
        match what {
            0..=143 => self.code(0x30 + what, 8),
            144..=255 => self.code(0x190 + what - 144, 9),
            256..=279 => self.code(what - 256, 7),
            _ => self.code(0xC0 + what - 280, 8),
        }
    }
    fn add(&mut self, bytes: &[u8]) {
        self.whole += bytes.len();
        self.window.extend_from_slice(bytes);
        if self.window.len() - self.at > 16_384 {
            self.press(258);
        }
    }
    /// Сжать накопленное, оставив в запасе `keep` байтов: повтор может оказаться длиннее того, что уже пришло.
    fn press(&mut self, keep: usize) {
        while self.at + keep < self.window.len() {
            let rest = &self.window[self.at..];
            let mut repeat = None;
            if let [a, b, c, ..] = *rest {
                let slot = (u32::from_le_bytes([a, b, c, 0]).wrapping_mul(0x9E37_79B1) >> (32 - HASH)) as usize;
                let before = self.seen[slot] as usize;
                self.seen[slot] = (self.gone + self.at + 1) as u32;
                if before > self.gone && self.gone + self.at + 1 - before <= BACK {
                    let from = before - 1 - self.gone;
                    let long = self.window[from..].iter().zip(rest).take(258).take_while(|(old, new)| old == new).count();
                    if long >= 3 {
                        repeat = Some((long, self.at - from));
                    }
                }
            }
            match repeat {
                Some((long, far)) => {
                    let slot = LONG.iter().rposition(|(base, _)| usize::from(*base) <= long).unwrap_or(0);
                    self.letter(257 + slot as u32);
                    self.bits((long - usize::from(LONG[slot].0)) as u32, u32::from(LONG[slot].1));
                    let slot = FAR.iter().rposition(|(base, _)| usize::from(*base) <= far).unwrap_or(0);
                    self.code(slot as u32, 5);
                    self.bits((far - usize::from(FAR[slot].0)) as u32, u32::from(FAR[slot].1));
                    self.at += long;
                }
                None => {
                    self.letter(u32::from(rest[0]));
                    self.at += 1;
                }
            }
        }
        if self.at > BACK * 2 {
            let cut = self.at - BACK;
            self.window.drain(..cut);
            (self.at, self.gone) = (BACK, self.gone + cut);
        }
    }
    fn finish(mut self) -> (Vec<u8>, usize) {
        self.press(0);
        self.letter(256);
        self.bits(0, 7);
        (self.out, self.whole)
    }
}

/// Архив, который пишется. Файлы добавляются по одному, оглавление — в конце.
#[derive(Default)]
pub struct Writer {
    out: Vec<u8>,
    list: Vec<(String, u16, u32, usize, usize, usize)>,
}
impl Writer {
    fn put(&mut self, name: &str, method: u16, sum: u32, packed: &[u8], whole: usize) {
        self.list.push((name.into(), method, sum, packed.len(), whole, self.out.len()));
        self.out.extend_from_slice(b"PK\x03\x04");
        describe(&mut self.out, method, sum, packed.len(), whole, name.len());
        self.out.extend_from_slice(name.as_bytes());
        self.out.extend_from_slice(packed);
    }
    /// Положить как есть: картинки уже сжаты своим способом.
    pub fn store(&mut self, name: &str, bytes: &[u8]) {
        self.put(name, 0, sum(bytes), bytes, bytes.len());
    }
    /// Положить сжатым текст, который пишется кусками: целиком в памяти он не бывает.
    pub fn press_by(&mut self, name: &str, write: impl FnOnce(&mut dyn FnMut(&str))) {
        self.pack(name, |out| write(&mut |part| out(part.as_bytes())));
    }
    fn pack(&mut self, name: &str, write: impl FnOnce(&mut dyn FnMut(&[u8]))) {
        let (mut packer, mut all) = (Packer::new(), !0);
        write(&mut |part| {
            all = more(all, part);
            packer.add(part);
        });
        let (packed, whole) = packer.finish();
        self.put(name, 8, !all, &packed, whole);
    }
    pub fn finish(mut self) -> Vec<u8> {
        let from = self.out.len();
        for (name, method, sum, packed, whole, head) in &self.list {
            self.out.extend_from_slice(b"PK\x01\x02\x14\0");
            describe(&mut self.out, *method, *sum, *packed, *whole, name.len());
            self.out.extend_from_slice(&[0; 10]); // примечание, номер диска, свойства
            self.out.extend_from_slice(&(*head as u32).to_le_bytes());
            self.out.extend_from_slice(name.as_bytes());
        }
        let (size, count) = (self.out.len() - from, self.list.len() as u16);
        self.out.extend_from_slice(b"PK\x05\x06\0\0\0\0");
        for number in [count, count] {
            self.out.extend_from_slice(&number.to_le_bytes());
        }
        for number in [size as u32, from as u32] {
            self.out.extend_from_slice(&number.to_le_bytes());
        }
        self.out.extend_from_slice(&[0, 0]);
        self.out
    }
}
/// Общая часть заголовка файла и строки оглавления: версия, имена в UTF-8, способ, дата 1 января 1980, сумма, размеры.
fn describe(out: &mut Vec<u8>, method: u16, sum: u32, packed: usize, whole: usize, name: usize) {
    for number in [20, 0x800, method, 0, 0x21] {
        out.extend_from_slice(&number.to_le_bytes());
    }
    for number in [sum, packed as u32, whole as u32] {
        out.extend_from_slice(&number.to_le_bytes());
    }
    for number in [name as u16, 0] {
        out.extend_from_slice(&number.to_le_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(count: usize) -> Vec<u8> {
        (0..count).flat_map(|i| alloc::format!("<w:p><w:r><w:t>строка {i} {}</w:t></w:r></w:p>", i * 7919 % 1000).into_bytes()).collect()
    }
    /// Шум без повторов: сжиматься ему нечем, но и портиться нельзя.
    fn noise(count: usize) -> Vec<u8> {
        let mut seed = 1u32;
        (0..count).map(|_| { seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345); (seed >> 16) as u8 }).collect()
    }
    #[test]
    fn there_and_back() {
        let files = [("пусто", vec![]), ("a", b"a".to_vec()), ("повтор", vec![b'x'; 100_000]), ("xml", text(9000)), ("шум", noise(150_000))];
        let mut zip = Writer::default();
        files.iter().for_each(|(name, bytes)| zip.pack(name, |out| bytes.chunks(777).for_each(|part| out(part))));
        zip.store("как есть", &files[3].1);
        let bytes = zip.finish();
        let zip = Zip::open(&bytes).expect("архив");
        assert_eq!(zip.names().collect::<Vec<_>>(), ["пусто", "a", "повтор", "xml", "шум", "как есть"]);
        for (name, whole) in &files {
            assert!(zip.file(name, 1 << 20).as_ref() == Some(whole), "{name}");
        }
        assert!(zip.file("как есть", 1 << 20).as_ref() == Some(&files[3].1));
        assert_eq!((zip.file("xml", 1000), zip.file("нет", 1000)), (None, None));
        assert!(zip.entries[3].packed * 5 < files[3].1.len(), "{} из {}", zip.entries[3].packed, files[3].1.len());
    }
    /// Лента, сжатая чужой программой (zlib): свои таблицы кодов и кусок без сжатия.
    #[test]
    fn known_tapes() {
        assert_eq!(unpack(&[1, 3, 0, 0xFC, 0xFF, b'a', b'b', b'c'], 3).as_deref(), Some(&b"abc"[..]));
        const TAPE: [u8; 304] = [125, 213, 219, 113, 133, 48, 12, 4, 208, 86, 40, 65, 126, 75, 84, 157, 164, 18, 74, 138, 72, 136, 200, 213, 93, 246, 15, 155, 25, 205, 25, 140, 119, 101, 223, 202, 126, 124, 28, 159, 199, 215, 86, 175, 135, 107, 217, 94, 150, 215, 102, 7, 155, 215, 171, 177, 111, 243, 111, 212, 122, 29, 165, 104, 148, 61, 143, 42, 226, 172, 112, 149, 4, 43, 80, 86, 8, 173, 184, 173, 4, 174, 36, 93, 129, 188, 66, 124, 213, 125, 245, 254, 110, 201, 87, 161, 175, 18, 95, 117, 95, 13, 95, 77, 190, 10, 125, 149, 248, 154, 251, 90, 248, 90, 62, 88, 232, 107, 196, 215, 220, 215, 194, 215, 146, 175, 65, 95, 35, 190, 238, 190, 30, 190, 158, 124, 29, 255, 121, 196, 215, 221, 215, 195, 215, 147, 175, 67, 95, 39, 190, 225, 190, 17, 190, 145, 124, 3, 250, 6, 187, 26, 238, 27, 225, 27, 201, 55, 160, 111, 16, 223, 116, 223, 12, 223, 76, 190, 9, 125, 147, 248, 230, 121, 119, 195, 55, 147, 111, 66, 223, 36, 190, 229, 190, 21, 190, 149, 124, 11, 250, 22, 241, 45, 247, 173, 59, 92, 146, 111, 65, 223, 34, 62, 117, 159, 134, 79, 147, 79, 161, 79, 137, 79, 221, 167, 225, 211, 156, 126, 208, 167, 196, 103, 238, 179, 240, 89, 242, 25, 244, 25, 241, 153, 251, 44, 124, 150, 124, 134, 227, 153, 230, 243, 25, 208, 114, 39, 180, 228, 136, 22, 156, 209, 194, 66, 90, 206, 148, 150, 59, 166, 37, 231, 180, 224, 160, 22, 38, 253, 173, 146, 91, 250, 86, 38, 15, 109, 66, 235, 228, 167, 79, 254, 21, 202, 91, 163, 60, 84, 10, 235, 148, 111];
        let whole: String = (0..120).map(|i| alloc::format!("{i}:{} ", "абв".repeat(i % 5))).collect();
        assert_eq!(unpack(&TAPE, whole.len()).as_deref(), Some(whole.as_bytes()));
        assert_eq!(unpack(&TAPE, whole.len() - 1), None);
        assert_eq!(sum(b"123456789"), 0xCBF4_3926);
    }
    #[test]
    fn broken() {
        let mut zip = Writer::default();
        zip.pack("a", |out| out(&text(40)));
        let whole = zip.finish();
        for cut in 0..whole.len() {
            assert!(Zip::open(&whole[..cut]).is_none());
            let mut bad = whole.clone();
            bad[cut] ^= 0x55;
            if let Some(zip) = Zip::open(&bad) {
                let _ = zip.file("a", 1 << 20); // не упали — уже хорошо, а чужое содержимое отсеет сумма
            }
        }
    }
}
