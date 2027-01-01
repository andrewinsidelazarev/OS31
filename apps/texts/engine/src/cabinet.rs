//! Архив CAB, сжатый методом LZX: так упакованы старые бесплатные шрифты Microsoft.
//!
//! Их раздают с 1996 года в виде программ для Windows (`arial32.exe`). Запускать такую программу негде, да и незачем:
//! сами шрифты лежат внутри неё обычным архивом CAB. Находим его и распаковываем.
//!
//! **CAB**: заголовок, описания файлов и куски сжатых данных. Все файлы сжаты подряд, одной лентой, а описание говорит,
//! с какого места распакованной ленты начинается файл и какой он длины.
//!
//! **LZX** — как ZIP, только хитрее. Лента состоит из букв и ПОВТОРОВ: «скопируй 40 байтов, которые были 5000 байтов
//! назад». Частые буквы и повторы записаны короткими кодами, редкие — длинными (коды Хаффмана); таблицы кодов идут прямо
//! в данных и меняются от блока к блоку. Три последних расстояния помнятся отдельно: они часто повторяются, и вместо
//! расстояния пишут «то же, что в прошлый раз».
//!
//! Всё проверяется: испорченный архив — это `None`, а не падение программы.
use alloc::{string::String, vec, vec::Vec};
use core::ops::Range;

/// Распакованный архив: вся лента и что где на ней лежит.
pub struct Cabinet {
    tape: Vec<u8>,
    files: Vec<(String, Range<usize>)>,
}
impl Cabinet {
    pub fn files(&self) -> impl Iterator<Item = (&str, &[u8])> {
        self.files.iter().map(|(name, place)| (name.as_str(), &self.tape[place.clone()]))
    }
}

fn u16_at(bytes: &[u8], at: usize) -> Option<usize> {
    Some(usize::from(u16::from_le_bytes([*bytes.get(at)?, *bytes.get(at + 1)?])))
}
fn u32_at(bytes: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes([*bytes.get(at)?, *bytes.get(at + 1)?, *bytes.get(at + 2)?, *bytes.get(at + 3)?]) as usize)
}

/// Найти архив внутри файла и распаковать. `limit` — больше этого распакованное быть не может.
pub fn open(file: &[u8], limit: usize) -> Option<Cabinet> {
    // «MSCF» попадается и просто как слово внутри программы-упаковки, поэтому пробуем все места подряд.
    let mut from = 0;
    while let Some(found) = file.get(from..)?.windows(4).position(|word| word == b"MSCF") {
        if let Some(cabinet) = read(&file[from + found..], limit) {
            return Some(cabinet);
        }
        from += found + 4;
    }
    None
}
fn read(cab: &[u8], limit: usize) -> Option<Cabinet> {
    let (size, files_at, folders, files, flags) = (u32_at(cab, 8)?, u32_at(cab, 16)?, u16_at(cab, 26)?, u16_at(cab, 28)?, u16_at(cab, 30)?);
    let cab = cab.get(..size)?;
    // Версия 1.3, одна лента, архив целиком в этом файле. Других у этих шрифтов не бывает.
    if cab.get(24..26)? != [3, 1] || folders != 1 || flags != 0 {
        return None;
    }
    let (mut at, blocks, kind) = (u32_at(cab, 36)?, u16_at(cab, 40)?, u16_at(cab, 42)?);
    if kind & 15 != 3 {
        return None; // сжато не LZX
    }
    // Куски: сумма, сколько байтов сжатых и сколько из них выйдет.
    let (mut packed, mut whole) = (Vec::new(), 0);
    for _ in 0..blocks {
        let (from, to) = (u16_at(cab, at + 4)?, u16_at(cab, at + 6)?);
        packed.extend_from_slice(cab.get(at + 8..at + 8 + from)?);
        (at, whole) = (at + 8 + from, whole + to);
    }
    if whole > limit {
        return None;
    }
    let tape = Lzx::new(&packed, (kind >> 8 & 31) as u32)?.unpack(whole)?;
    let mut list = Vec::new();
    let mut at = files_at;
    for _ in 0..files {
        let (size, start) = (u32_at(cab, at)?, u32_at(cab, at + 4)?);
        let name = cab.get(at + 16..)?;
        let name = &name[..name.iter().position(|byte| *byte == 0)?];
        let end = start.checked_add(size).filter(|end| *end <= tape.len())?;
        list.push((name.iter().map(|byte| char::from(*byte)).collect(), start..end));
        at += 17 + name.len();
    }
    Some(Cabinet { tape, files: list })
}

/// Биты сжатой ленты: словами по 16, от старшего к младшему.
struct Bits<'a> {
    from: &'a [u8],
    at: usize,
    /// Прочитанные, но не взятые биты прижаты к верхнему краю.
    ready: u32,
    count: u32,
}
impl Bits<'_> {
    /// Набрать не меньше 16 битов. За концом ленты идут нули: последним кодам нужно заглянуть чуть дальше конца.
    fn fill(&mut self) {
        while self.count <= 16 {
            let word = u16_at(self.from, self.at).unwrap_or(0) as u32;
            self.ready |= word << (16 - self.count);
            (self.at, self.count) = (self.at + 2, self.count + 16);
        }
    }
    fn take(&mut self, count: u32) -> u32 {
        if count == 0 {
            return 0;
        }
        self.fill();
        let value = self.ready >> (32 - count);
        (self.ready, self.count) = (self.ready << count, self.count - count);
        value
    }
    /// Число длиннее 16 битов — двумя частями, старшая впереди.
    fn long(&mut self, count: u32) -> u32 {
        if count > 16 { self.take(count - 16) << 16 | self.take(16) } else { self.take(count) }
    }
    /// Дойти до границы слова.
    fn align(&mut self) {
        self.take(self.count % 16);
    }
    /// Кончилась ли лента на самом деле.
    fn over(&self) -> bool {
        self.at.saturating_sub(self.count as usize / 8) > self.from.len() + 2
    }
}

/// Коды Хаффмана: по битам ленты — что ими записано.
struct Codes {
    /// Ответ сразу по первым `QUICK` битам: номер и длина кода. Длина 0 — код длиннее, искать во второй таблице.
    quick: Vec<u16>,
    /// Для длинных кодов: первый код каждой длины, сколько их и с какого места они стоят в `order`.
    first: [u32; 17],
    count: [u32; 17],
    start: [u32; 17],
    order: Vec<u16>,
}
const QUICK: u32 = 10;
impl Codes {
    /// Собрать таблицу по длинам кодов. Коды раздаются по порядку: сперва короткие, а среди равных — по номеру.
    fn new(lengths: &[u8]) -> Option<Codes> {
        let mut it = Codes { quick: vec![0; 1 << QUICK], first: [0; 17], count: [0; 17], start: [0; 17], order: Vec::with_capacity(lengths.len()) };
        for length in lengths.iter().filter(|length| **length > 0) {
            *it.count.get_mut(usize::from(*length))? += 1;
        }
        let mut code = 0;
        for length in 1..17 {
            (it.first[length], it.start[length]) = (code, it.order.len() as u32);
            it.order.extend((0..lengths.len()).filter(|&i| usize::from(lengths[i]) == length).map(|i| i as u16));
            code += it.count[length];
            if code > 1 << length {
                return None; // кодов больше, чем бывает
            }
            if length as u32 <= QUICK {
                for i in 0..it.count[length] {
                    let from = ((it.first[length] + i) << (QUICK - length as u32)) as usize;
                    let what = it.order[(it.start[length] + i) as usize] << 5 | length as u16;
                    it.quick[from..from + (1 << (QUICK - length as u32))].fill(what);
                }
            }
            code <<= 1;
        }
        Some(it)
    }
    fn read(&self, bits: &mut Bits) -> Option<usize> {
        bits.fill();
        let what = self.quick[(bits.ready >> (32 - QUICK)) as usize];
        if what != 0 {
            let length = u32::from(what & 31);
            (bits.ready, bits.count) = (bits.ready << length, bits.count - length);
            return Some(usize::from(what >> 5));
        }
        for length in QUICK + 1..17 {
            let number = (bits.ready >> (32 - length)).wrapping_sub(self.first[length as usize]);
            if number < self.count[length as usize] {
                (bits.ready, bits.count) = (bits.ready << length, bits.count - length);
                return self.order.get((self.start[length as usize] + number) as usize).map(|what| usize::from(*what));
            }
        }
        None
    }
}

/// Букв в таблице; за ними идут повторы.
const LETTERS: usize = 256;
/// Длин повтора, для которых есть своя таблица.
const LENGTHS: usize = 249;
/// Кусок ленты, после которого биты начинаются с целого слова.
const FRAME: usize = 32768;

struct Lzx<'a> {
    bits: Bits<'a>,
    /// Длины кодов прошлого блока: новые записаны как разница с ними.
    main: Vec<u8>,
    length: [u8; LENGTHS],
    /// Три последних расстояния.
    last: [usize; 3],
}
impl<'a> Lzx<'a> {
    /// `window` — насколько далеко назад может смотреть повтор: 2 в этой степени.
    fn new(from: &'a [u8], window: u32) -> Option<Lzx<'a>> {
        let slots = match window {
            15..=19 => window as usize * 2,
            20 => 42,
            21 => 50,
            _ => return None,
        };
        Some(Lzx { bits: Bits { from, at: 0, ready: 0, count: 0 }, main: vec![0; LETTERS + slots * 8], length: [0; LENGTHS], last: [1; 3] })
    }
    /// Длины кодов сами записаны кодами: маленькая таблица из 20 длин, а ею — «на сколько меньше, чем в прошлом блоке».
    fn lengths(bits: &mut Bits, to: &mut [u8]) -> Option<()> {
        let mut small = [0u8; 20];
        small.iter_mut().for_each(|length| *length = bits.take(4) as u8);
        let codes = Codes::new(&small)?;
        let less = |old: u8, by: usize| ((usize::from(old) + 17 - by) % 17) as u8;
        let mut at = 0;
        while at < to.len() {
            let what = codes.read(bits)?;
            let (count, value) = match what {
                17 => (4 + bits.take(4) as usize, 0),
                18 => (20 + bits.take(5) as usize, 0),
                19 => {
                    let count = 4 + bits.take(1) as usize;
                    (count, less(to[at], codes.read(bits).filter(|by| *by < 17)?))
                }
                by => (1, less(to[at], by)),
            };
            to.get_mut(at..at + count)?.fill(value);
            at += count;
        }
        Some(())
    }
    /// Сколько добавочных битов у расстояния и с какого числа оно начинается: чем дальше, тем грубее.
    fn slot(slot: usize) -> (u32, usize) {
        let extra = |slot: usize| if slot < 4 { 0 } else { (slot as u32 / 2 - 1).min(17) };
        // До 36-го места расстояния растут вдвое через одно, дальше — ровным шагом.
        let base = match slot {
            0..=3 => slot,
            4..=35 => (2 + slot % 2) << (slot / 2 - 1),
            _ => (slot - 34) << 17,
        };
        (extra(slot), base)
    }
    fn unpack(mut self, whole: usize) -> Option<Vec<u8>> {
        let mut out = Vec::with_capacity(whole);
        // Адреса переходов в программах перед сжатием переделывают: так они лучше сжимаются. Тогда здесь — длина файла.
        let calls = if self.bits.take(1) == 1 { self.bits.long(32) } else { 0 };
        let mut frame = FRAME;
        while out.len() < whole {
            let (kind, size) = (self.bits.take(3), self.bits.long(24) as usize);
            let end = out.len() + size;
            if size == 0 || end > whole {
                return None;
            }
            if kind == 3 {
                self.plain(&mut out, end, &mut frame)?;
                continue;
            }
            // Вид 2: у далёких повторов три младших бита расстояния записаны своими кодами.
            let near = match kind {
                1 => None,
                2 => {
                    let mut small = [0u8; 8];
                    small.iter_mut().for_each(|length| *length = self.bits.take(3) as u8);
                    Some(Codes::new(&small)?)
                }
                _ => return None,
            };
            let (letters, repeats) = self.main.split_at_mut(LETTERS);
            Self::lengths(&mut self.bits, letters)?;
            Self::lengths(&mut self.bits, repeats)?;
            let main = Codes::new(&self.main)?;
            Self::lengths(&mut self.bits, &mut self.length)?;
            let length = Codes::new(&self.length)?;
            while out.len() < end {
                if out.len() == frame {
                    self.bits.align();
                    frame += FRAME;
                }
                if self.bits.over() {
                    return None; // данные кончились раньше, чем обещано
                }
                let what = main.read(&mut self.bits)?;
                if what < LETTERS {
                    out.push(what as u8);
                    continue;
                }
                let (short, slot) = ((what - LETTERS) & 7, (what - LETTERS) >> 3);
                let count = 2 + if short == 7 { 7 + length.read(&mut self.bits)? } else { short };
                let back = if slot < 3 {
                    self.last.swap(0, slot);
                    self.last[0]
                } else {
                    let (extra, base) = Self::slot(slot);
                    let more = match &near {
                        Some(near) if extra >= 3 => (self.bits.long(extra - 3) as usize) << 3 | near.read(&mut self.bits)?,
                        _ => self.bits.long(extra) as usize,
                    };
                    self.last = [base - 2 + more, self.last[0], self.last[1]];
                    self.last[0]
                };
                // Повтор не пересекает границу куска; если пересёк — архив испорчен.
                if back == 0 || back > out.len() || out.len() + count > end.min(frame) {
                    return None;
                }
                let from = out.len() - back;
                if back >= count {
                    out.extend_from_within(from..from + count);
                } else {
                    // Повтор заходит сам на себя: «ababab» — это «ab» и «2 назад, 4 байта».
                    (from..from + count).for_each(|at| out.push(out[at]));
                }
            }
        }
        if calls != 0 {
            restore(&mut out, calls);
        }
        Some(out)
    }
    /// Блок без сжатия: три расстояния и байты как есть.
    fn plain(&mut self, out: &mut Vec<u8>, end: usize, frame: &mut usize) -> Option<()> {
        // До границы слова; если уже на ней — пропускается целое слово.
        self.bits.fill();
        let skip = if self.bits.count % 16 == 0 { 16 } else { self.bits.count % 16 };
        self.bits.take(skip);
        let mut at = self.bits.at - self.bits.count as usize / 8;
        for last in &mut self.last {
            *last = u32_at(self.bits.from, at)?;
            at += 4;
        }
        while out.len() < end {
            if out.len() == *frame {
                *frame += FRAME;
            }
            let count = end.min(*frame) - out.len();
            out.extend_from_slice(self.bits.from.get(at..at + count)?);
            at += count;
        }
        at += at & 1;
        self.bits = Bits { from: self.bits.from, at, ready: 0, count: 0 };
        Some(())
    }
}
/// Вернуть адреса переходов (команда E8 процессора x86) к настоящему виду.
fn restore(out: &mut [u8], size: u32) {
    let size = size as i32;
    for (number, frame) in out.chunks_mut(FRAME).enumerate().take(32768) {
        if frame.len() <= 10 {
            return;
        }
        let (start, last, mut at) = ((number * FRAME) as i32, frame.len() - 10, 0);
        while at < last {
            if frame[at] != 0xE8 {
                at += 1;
                continue;
            }
            let here = start + at as i32;
            let to = i32::from_le_bytes([frame[at + 1], frame[at + 2], frame[at + 3], frame[at + 4]]);
            if to >= -here && to < size {
                let fixed = if to >= 0 { to - here } else { to + size };
                frame[at + 1..at + 5].copy_from_slice(&fixed.to_le_bytes());
            }
            at += 5;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distances_go_without_gaps() {
        // Каждое следующее место начинается там, где кончились расстояния прошлого.
        for slot in 0..49 {
            let ((extra, base), (_, next)) = (Lzx::slot(slot), Lzx::slot(slot + 1));
            assert_eq!(base + (1 << extra), next, "{slot}");
        }
        assert_eq!(Lzx::slot(49), (17, 15 << 17));
    }
    #[test]
    fn long_and_short_codes() {
        // Длины 1, 2, 3 … 12, 12: коды 0, 10, 110 … — короткие находятся по таблице, длинные — перебором.
        let mut lengths: Vec<u8> = (1..=12).collect();
        lengths.push(12);
        let codes = Codes::new(&lengths).unwrap();
        for what in 0..13usize {
            let code: u16 = if what == 12 { 0xFFF0 } else { !(0xFFFFu32 >> what) as u16 };
            let bytes = [code.to_le_bytes(), [0, 0]].concat();
            assert_eq!(codes.read(&mut Bits { from: &bytes, at: 0, ready: 0, count: 0 }), Some(what), "{what}");
        }
        assert!(Codes::new(&[1, 1, 1]).is_none());
    }
    #[test]
    fn rubbish_is_refused() {
        assert!(open(b"", 1000).is_none());
        assert!(open(b"MSCF", 1000).is_none());
        // Любой испорченный байт — отказ или другой результат, но не падение.
        let mut cab: Vec<u8> = b"MSCF\0\0\0\0\0\0\0\0\0\0\0\0,\0\0\0\0\0\0\0\x03\x01\x01\0\x01\0\0\0\0\0\0\0".to_vec();
        cab.extend([72, 0, 0, 0, 1, 0, 3, 15]);
        cab.extend([0; 40]);
        cab.extend((0..200u32).map(|i| (i * i + 7) as u8));
        cab[8..12].copy_from_slice(&(248u32).to_le_bytes());
        for at in 0..cab.len() {
            for bit in 0..8 {
                let mut bad = cab.clone();
                bad[at] ^= 1 << bit;
                let _ = open(&bad, 1 << 20);
            }
        }
    }
}
