//! Строки и имена.
//!
//! Строка JavaScript — это 16-битные коды UTF-16. Если все коды меньше 256, хранится по байту на знак, иначе по два.
//! Ячейка: `[вид и признаки][длина][хеш][коды…]`.
//!
//! Сумма двух длинных строк — «верёвка»: ячейка помнит обе половины и склеивает их, только когда понадобились сами знаки.
//! Программа, которая тысячу раз дописывает в конец, не копирует тысячу раз всё начало.
//!
//! Имена свойств и переменных — «атомы»: каждая такая строка в куче одна. Сравнить два имени — сравнить два адреса.
use crate::{Vm, heap::Heap, value::*};
use alloc::{string::String, vec::Vec};

const TEXT: u32 = 12;
/// Короче этого половины склеиваются сразу: верёвка заняла бы больше места.
const ROPE_FROM: u32 = 24;
pub const LONGEST: u32 = 1 << 27;

/// Поиск кода Latin-1. Без Zbb используем обычный Rust.
#[cfg(not(all(target_arch = "riscv32", target_feature = "zbb", target_endian = "little")))]
#[inline]
fn find_byte(bytes: &[u8], needle: u8) -> Option<usize> {
    bytes.iter().position(|&x| x == needle)
}

#[cfg(all(target_arch = "riscv32", target_feature = "zbb", target_endian = "little"))]
#[inline]
fn find_byte(bytes: &[u8], needle: u8) -> Option<usize> {
    // SAFETY: любая четвёрка байтов допустима как u32. align_to даёт
    // выровненную середину и не читает до начала или после конца среза.
    let (head, words, tail) = unsafe { bytes.align_to::<u32>() };
    if let Some(i) = head.iter().position(|&x| x == needle) { return Some(i) }
    let pattern = u32::from_ne_bytes([needle; 4]);
    for (i, &word) in words.iter().enumerate() {
        let different: u32;
        // Rust: word.to_le_bytes().map(|x| if x == needle { 0u8 } else { 255 }).
        // SAFETY: Zbb проверен при сборке, orc.b читает только входной регистр.
        unsafe {
            core::arch::asm!("orc.b {mask}, {xor}", mask = out(reg) different,
                xor = in(reg) word ^ pattern, options(pure, nomem, nostack));
        }
        if different != u32::MAX {
            // Rust: word.to_le_bytes().iter().position(|&x| x == needle).
            // LLVM выдаёт ctz только при совпадении. Младший байт идёт первым.
            return Some(head.len() + 4 * i + ((!different).trailing_zeros() >> 3) as usize);
        }
    }
    tail.iter().position(|&x| x == needle).map(|i| bytes.len() - tail.len() + i)
}

/// Коды строки, как они лежат в памяти.
#[derive(Clone, Copy)]
pub enum Chars<'a> {
    Narrow(&'a [u8]),
    Wide(&'a [u16]),
}
impl<'a> Chars<'a> {
    #[inline(always)]
    pub fn len(&self) -> usize {
        match self {
            Chars::Narrow(codes) => codes.len(),
            Chars::Wide(codes) => codes.len(),
        }
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    #[inline(always)]
    pub fn at(&self, index: usize) -> u16 {
        match self {
            Chars::Narrow(codes) => codes[index] as u16,
            Chars::Wide(codes) => codes[index],
        }
    }
    pub fn part(&self, from: usize, to: usize) -> Chars<'a> {
        match self {
            Chars::Narrow(codes) => Chars::Narrow(&codes[from..to]),
            Chars::Wide(codes) => Chars::Wide(&codes[from..to]),
        }
    }
    pub fn iter(self) -> impl DoubleEndedIterator<Item = u16> + Clone + 'a {
        (0..self.len()).map(move |index| self.at(index))
    }
    pub fn same(&self, other: &Chars) -> bool {
        match (self, other) {
            // Имена короткие: сравнить их на месте быстрее, чем звать общее сравнение памяти.
            (Chars::Narrow(a), Chars::Narrow(b)) if a.len() < 16 => a.len() == b.len() && a.iter().zip(*b).all(|(a, b)| a == b),
            (Chars::Narrow(a), Chars::Narrow(b)) => a == b,
            (Chars::Wide(a), Chars::Wide(b)) => a == b,
            _ => self.len() == other.len() && self.iter().eq(other.iter()),
        }
    }
    pub fn is(&self, text: &str) -> bool {
        match self {
            Chars::Narrow(codes) if text.is_ascii() => *codes == text.as_bytes(),
            _ => self.iter().eq(text.encode_utf16()),
        }
    }
    /// Полный код знака и сколько 16-битных кодов он занял: знаки за пределами первых 65536 записаны парой.
    pub fn point(&self, index: usize) -> (u32, usize) {
        let first = self.at(index) as u32;
        if first & 0xFC00 == 0xD800 && index + 1 < self.len() {
            let second = self.at(index + 1) as u32;
            if second & 0xFC00 == 0xDC00 {
                return (0x10000 + ((first & 0x3FF) << 10) + (second & 0x3FF), 2);
            }
        }
        (first, 1)
    }
    pub fn find(&self, what: &Chars, from: usize) -> Option<usize> {
        let (size, want) = (self.len(), what.len());
        if want == 0 {
            return (from <= size).then_some(from);
        }
        if want > size {
            return None;
        }
        let first = what.at(0);
        if let Chars::Narrow(bytes) = self {
            let needle = u8::try_from(first).ok()?;
            if want == 1 {
                return find_byte(bytes.get(from..)?, needle).map(|i| from + i);
            }
        }
        (from..=size - want).find(|at| self.at(*at) == first && self.part(*at, at + want).same(what))
    }
    pub fn find_last(&self, what: &Chars, from: usize) -> Option<usize> {
        let last = self.len().checked_sub(what.len())?.min(from);
        (0..=last).rev().find(|at| self.part(*at, at + what.len()).same(what))
    }
    pub fn hash(&self) -> u32 {
        let mut hash = Hash::NEW;
        match self {
            Chars::Narrow(codes) => codes.iter().for_each(|code| hash.add(*code as u32)),
            Chars::Wide(codes) => codes.iter().for_each(|code| hash.add(*code as u32)),
        }
        hash.done()
    }
    /// Одинокая половина пары — ошибка в UTF-16; вместо неё встаёт знак «�».
    pub fn text(&self) -> String {
        match self {
            Chars::Narrow(codes) => codes.iter().map(|code| *code as char).collect(),
            Chars::Wide(codes) => String::from_utf16_lossy(codes),
        }
    }
    /// Номер элемента, если строка — обычная запись целого числа: «0», «17», но не «017» и не «+1».
    pub fn index(&self) -> Option<u32> {
        let size = self.len();
        if size == 0 || size > 10 || (size > 1 && self.at(0) == b'0' as u16) {
            return None;
        }
        let mut number = 0u32;
        for code in self.iter() {
            let digit = (code as u32).wrapping_sub(48);
            if digit > 9 {
                return None;
            }
            number = number.checked_mul(10)?.checked_add(digit)?;
        }
        (number != u32::MAX).then_some(number)
    }
}

#[cfg(test)]
mod search_tests {
    use super::Chars;

    #[test]
    fn narrow_find_all_alignments_and_boundaries() {
        for needle in [0u8, 1, 0x7f, 0x80, 0xff] {
            for offset in 0..4 {
                for len in 0..25 {
                    for hit in 0..=len {
                        let mut buf = [needle; 32]; // Совпадения за обоими краями запрещены.
                        let bytes = &mut buf[offset..offset+len];
                        bytes.fill(!needle);
                        if hit < len { bytes[hit] = needle }
                        for from in (0..=len + 1).chain([usize::MAX]) {
                            let expected = (from <= hit && hit < len).then_some(hit);
                            let s = Chars::Narrow(bytes);
                            assert_eq!(s.find(&Chars::Narrow(&[needle]), from), expected);
                            assert_eq!(s.find(&Chars::Wide(&[needle as u16]), from), expected);
                        }
                    }
                }
            }
        }
        let s = Chars::Narrow(b"\0a\0a");
        assert_eq!(s.find(&Chars::Wide(&[256]), 0), None);
        assert_eq!(s.find(&Chars::Narrow(b""), 4), Some(4));
        assert_eq!(s.find(&Chars::Narrow(b""), 5), None);
        assert_eq!(s.find(&Chars::Narrow(b"\0a"), 1), Some(2));
        assert_eq!(s.find(&Chars::Narrow(b"a"), 0), Some(1));
    }
}

/// Коды строки, которая лежит целиком. Ссылка годна, пока жива сама строка: ячейки не переезжают.
#[inline(always)]
pub fn chars<'a>(string: u32) -> Chars<'a> {
    let size = rd(string + 4) as usize;
    let from = (string + TEXT) as usize;
    unsafe {
        if has(string, WIDE) { Chars::Wide(core::slice::from_raw_parts(from as *const u16, size)) } else { Chars::Narrow(core::slice::from_raw_parts(from as *const u8, size)) }
    }
}
#[inline(always)]
pub fn length(string: Value) -> u32 {
    rd(string.0 + 4)
}

/// Собирает новую строку по частям. Пока все знаки помещаются в байт, она узкая.
#[derive(Default)]
pub struct Text {
    narrow: Vec<u8>,
    wide: Vec<u16>,
    is_wide: bool,
    /// Строка так выросла, что памяти на неё не хватило: дальше знаки пропадают, а вместо строки выйдет ошибка.
    lost: bool,
}
impl Text {
    /// Место ещё под столько знаков. Короткие строки растут вдвое, как заведено, а длинные — понемногу и с оглядкой на остаток памяти.
    #[inline(never)]
    fn grow(&mut self, more: usize) {
        let (size, unit) = if self.is_wide { (self.wide.len(), 2) } else { (self.narrow.len(), 1) };
        let more = more.max(if size < 64 << 10 { size } else { size / 4 }).max(16);
        if size > 16 << 10 && crate::room() < (size + more) * unit + crate::LAST {
            self.lost = true;
            (self.narrow, self.wide) = (Vec::new(), Vec::new());
        } else if self.is_wide {
            self.wide.reserve_exact(more);
        } else {
            self.narrow.reserve_exact(more);
        }
    }
    /// Нет места ещё под столько знаков?
    #[inline(always)]
    fn full(&mut self, more: usize) -> bool {
        let left = if self.is_wide { self.wide.capacity() - self.wide.len() } else { self.narrow.capacity() - self.narrow.len() };
        if left < more {
            if !self.lost {
                self.grow(more);
            }
            return self.lost;
        }
        false
    }
    /// Заранее известно, сколько знаков будет: одно большое место дешевле, чем переезжать из меньших.
    pub fn expect(&mut self, count: usize, wide: bool) {
        if wide && !self.is_wide {
            self.widen();
        }
        self.full(count);
    }
    pub fn is_lost(&self) -> bool {
        self.lost
    }
    pub fn new() -> Text {
        Text::default()
    }
    pub fn len(&self) -> usize {
        if self.is_wide { self.wide.len() } else { self.narrow.len() }
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    fn widen(&mut self) {
        let narrow = core::mem::take(&mut self.narrow);
        self.is_wide = true;
        if !self.full(narrow.len() + 16) {
            self.wide.extend(narrow.iter().map(|code| *code as u16));
        }
    }
    #[inline]
    pub fn push(&mut self, code: u16) {
        if !self.is_wide && code > 255 {
            self.widen();
        }
        if self.full(1) {
            return;
        }
        if self.is_wide {
            self.wide.push(code);
        } else {
            self.narrow.push(code as u8);
        }
    }
    /// Забыть всё после знака `size`.
    pub fn cut(&mut self, size: usize) {
        self.narrow.truncate(size);
        self.wide.truncate(size);
    }
    pub fn push_point(&mut self, point: u32) {
        if point >= 0x10000 {
            self.push((0xD800 + ((point - 0x10000) >> 10)) as u16);
            self.push((0xDC00 + ((point - 0x10000) & 0x3FF)) as u16);
        } else {
            self.push(point as u16);
        }
    }
    pub fn push_str(&mut self, text: &str) {
        if !self.is_wide && text.is_ascii() {
            if !self.full(text.len()) {
                self.narrow.extend_from_slice(text.as_bytes());
            }
        } else {
            text.encode_utf16().for_each(|code| self.push(code));
        }
    }
    pub fn push_chars(&mut self, codes: Chars) {
        if !self.is_wide && matches!(codes, Chars::Wide(_)) {
            self.widen();
        }
        if self.full(codes.len()) {
            return;
        }
        match codes {
            Chars::Narrow(codes) if !self.is_wide => self.narrow.extend_from_slice(codes),
            Chars::Wide(codes) => self.wide.extend_from_slice(codes),
            Chars::Narrow(codes) => self.wide.extend(codes.iter().map(|code| *code as u16)),
        }
    }
    pub fn chars(&self) -> Chars<'_> {
        if self.is_wide { Chars::Wide(&self.wide) } else { Chars::Narrow(&self.narrow) }
    }
}

/// Число, которое получается из всех знаков строки: по нему имя находят в таблице, не перебирая остальные.
#[derive(Clone, Copy)]
pub struct Hash(u32);
impl Hash {
    pub const NEW: Hash = Hash(0x811C_9DC5);
    #[inline(always)]
    pub fn add(&mut self, code: u32) {
        self.0 = (self.0 ^ code).wrapping_mul(0x0100_0193);
    }
    #[inline(always)]
    pub fn done(self) -> u32 {
        self.0 ^ self.0 >> 15
    }
}

/// Удалить мёртвые ячейки из таблицы имён или форм. Ответ — сколько осталось и нужен ли другой размер таблицы.
/// Поиск идёт от места, которое даёт хеш, до первого пустого. Если на этом пути что-то удалили, оставшиеся ячейки надо
/// придвинуть к началу пути. За местом, пустовавшим ещё до уборки, поиск начинается заново — там хеши можно не считать.
pub(crate) fn purge_table(table: &mut [u32], live: impl Fn(u32) -> bool, hash: impl Fn(u32) -> u32) -> (usize, Option<usize>) {
    if table.is_empty() {
        return (0, Some(64));
    }
    // Хотя бы одно свободное место всегда есть: при заполнении на 15/16 таблица растёт (см. wider).
    let gap = table.iter().position(|cell| *cell == 0).unwrap();
    let mask = table.len() - 1;
    let (mut count, mut hole) = (0usize, false);
    for step in 1..=mask {
        let here = (gap + step) & mask;
        let cell = table[here];
        if cell == 0 {
            hole = false;
            continue;
        }
        if !live(cell) {
            table[here] = 0;
            hole = true;
            continue;
        }
        count += 1;
        if hole {
            table[here] = 0;
            let mut at = hash(cell) as usize & mask;
            while table[at] != 0 {
                at = (at + 1) & mask;
            }
            table[at] = cell;
        }
    }
    // Новую таблицу берём, только если хватит места на обе сразу.
    let size = (count * 3 / 2 + 64).next_power_of_two();
    (count, (size != table.len() && crate::room() >= size * 4 + crate::LAST).then_some(size))
}

#[test]
fn purge_across_end() {
    // У 6 и 14 одно место, за ними 7 и 8 уже попадают в начало таблицы. Проверяем все варианты удаления.
    let keys = [6u32, 14, 7, 8, 3, 11];
    for keep in 0..1 << keys.len() {
        let mut table = [7, 8, 0, 3, 11, 0, 6, 14];
        let live = |cell| keep & (1 << keys.iter().position(|key| *key == cell).unwrap()) != 0;
        let (count, _) = purge_table(&mut table, live, |cell| cell);
        assert_eq!(count, keys.iter().filter(|key| live(**key)).count());
        for key in keys {
            let mut at = key as usize & 7;
            while table[at] != 0 && table[at] != key {
                at = (at + 1) & 7;
            }
            assert_eq!(table[at] == key, live(key));
        }
    }
}

/// Каких размеров нужна хеш-таблица, где `size` мест и уже `count` ячеек, чтобы принять ещё одну. `None` — хватит этой.
///
/// Обычно таблица растёт, когда занято три четверти. Памяти под новую нет — потерпим до пятнадцати шестнадцатых: поиск станет дольше.
pub(crate) fn wider(size: usize, count: usize) -> Option<usize> {
    let (more, need) = ((size * 2).max(1024), count + 1);
    (need * 4 > size * 3 && (need * 16 > size * 15 || crate::room() > more * 4 + crate::LAST)).then_some(more)
}

/// Таблица имён: по содержимому находит единственную строку-имя.
#[derive(Default)]
pub struct Atoms {
    table: Vec<u32>,
    count: usize,
}
impl Atoms {
    fn place(&self, codes: &Chars, hash: u32) -> usize {
        let mask = self.table.len() - 1;
        let mut at = hash as usize & mask;
        while self.table[at] != 0 {
            let string = self.table[at];
            if rd(string + 8) == hash && chars(string).same(codes) {
                break;
            }
            at = (at + 1) & mask;
        }
        at
    }
    fn rebuild(&mut self, size: usize) {
        let old = core::mem::replace(&mut self.table, alloc::vec![0; size]);
        self.count = 0;
        for string in old.into_iter().filter(|string| *string != 0) {
            let mut at = rd(string + 8) as usize & (size - 1);
            while self.table[at] != 0 {
                at = (at + 1) & (size - 1);
            }
            self.table[at] = string;
            self.count += 1;
        }
    }
    /// После пометки: забыть имена, которых больше нигде нет.
    pub fn purge(&mut self, heap: &Heap) {
        let (count, size) = purge_table(&mut self.table, |string| heap.marked(string), |string| rd(string + 8));
        self.count = count;
        if let Some(size) = size {
            self.rebuild(size);
        }
    }
    /// Перед новым именем: пора ли брать таблицу побольше.
    fn grow(&mut self) {
        if let Some(size) = wider(self.table.len(), self.count) {
            self.rebuild(size);
        }
    }
}

/// Новая ячейка-строка. `ascii`-текст или готовые коды.
pub fn make(heap: &mut Heap, codes: Chars) -> u32 {
    // Широкая строка, в которой все коды узкие, хранится узкой: тогда равные строки лежат одинаково.
    if let Chars::Wide(wide) = codes
        && wide.iter().any(|code| *code > 255)
    {
        let bytes = TEXT + wide.len() as u32 * 2;
        let cell = heap.take(bytes);
        wr(cell, kind::STRING as u32 | WIDE);
        wr(cell + 4, wide.len() as u32);
        wr(cell + 8, 0);
        unsafe { core::ptr::copy_nonoverlapping(wide.as_ptr(), (cell + TEXT) as usize as *mut u16, wide.len()) };
        return cell;
    }
    let bytes = TEXT + codes.len() as u32;
    let cell = heap.take(bytes);
    wr(cell, kind::STRING as u32);
    wr(cell + 4, codes.len() as u32);
    wr(cell + 8, 0);
    let to = (cell + TEXT) as usize as *mut u8;
    match codes {
        Chars::Narrow(narrow) => unsafe { core::ptr::copy_nonoverlapping(narrow.as_ptr(), to, narrow.len()) },
        Chars::Wide(wide) => wide.iter().enumerate().for_each(|(index, code)| unsafe { to.add(index).write(*code as u8) }),
    }
    cell
}

impl Vm {
    pub fn text(&mut self, text: &str) -> Value {
        if text.is_ascii() {
            return self.chars_value(Chars::Narrow(text.as_bytes()));
        }
        // Сразу на место: промежуточная копия большого текста стоила бы ещё столько же памяти.
        let (mut size, mut wide) = (0, false);
        for one in text.chars() {
            size += one.len_utf16();
            wide |= one as u32 > 255;
        }
        let bytes = if wide { size * 2 } else { size };
        if size > 16 << 10 && self.crowded(bytes) {
            return self.empty;
        }
        let cell = self.heap.take(TEXT + bytes as u32);
        wr(cell, kind::STRING as u32 | if wide { WIDE } else { 0 });
        wr(cell + 4, size as u32);
        wr(cell + 8, 0);
        let to = (cell + TEXT) as usize;
        for (at, code) in text.encode_utf16().enumerate() {
            // SAFETY: место взято ровно под столько знаков.
            unsafe { if wide { (to as *mut u16).add(at).write(code) } else { (to as *mut u8).add(at).write(code as u8) } }
        }
        Value(cell)
    }
    /// То же, но нехватка памяти — ошибка, которую программа страницы может поймать.
    pub fn text_or_error(&mut self, text: &str) -> crate::Res<Value> {
        if text.len() > 16 << 10 && !self.heap.room(text.len() * 2) {
            return Err(self.range_error("Invalid string length"));
        }
        Ok(self.text(text))
    }
    pub fn chars_value(&mut self, codes: Chars) -> Value {
        match codes.len() {
            0 => self.empty,
            // Строка из одного знака нужна постоянно: s[i], s.charAt(i), split('').
            1 if codes.at(0) < 128 => self.letters[codes.at(0) as usize],
            // Большой строке может не хватить места. Кто готов к отказу, спросил заранее (`built`); остальным — пустая, а страницу закроют.
            size if size > 16 << 10 && self.crowded(size * 2) => self.empty,
            _ => Value(make(&mut self.heap, codes)),
        }
    }
    /// Готовая строка. Слишком большая — ошибка, которую программа страницы может поймать.
    pub fn built(&mut self, text: Text) -> crate::Res<Value> {
        let size = text.len();
        if text.lost || size > 16 << 10 && !self.heap.room(size * if text.is_wide { 2 } else { 1 } + 16) {
            return Err(self.range_error("Invalid string length"));
        }
        Ok(self.chars_value(text.chars()))
    }
    /// Часть строки.
    pub fn part(&mut self, string: Value, from: usize, to: usize) -> Value {
        if from == 0 && to == length(string) as usize {
            return string;
        }
        let codes = self.chars(string).part(from, to);
        self.chars_value(codes)
    }
    /// Знаки строки. Верёвка при этом склеивается.
    #[inline(always)]
    pub fn chars<'a>(&mut self, string: Value) -> Chars<'a> {
        chars(self.flat(string))
    }
    #[inline(always)]
    pub fn flat(&mut self, string: Value) -> u32 {
        if kind_of(string.0) == kind::STRING { string.0 } else { self.glue(string.0) }
    }
    #[inline(never)]
    fn glue(&mut self, rope: u32) -> u32 {
        if rd(rope + 12) == 0 {
            return rd(rope + 8);
        }
        // Половины сами могут быть верёвками, и вложенность бывает в тысячи: поэтому не рекурсия, а список того, что ещё не выписано.
        let mut left = alloc::vec![rope];
        let (size, wide) = (rd(rope + 4), has(rope, WIDE));
        let bytes = TEXT + if wide { size * 2 } else { size };
        if size > 16 << 10 && self.crowded(bytes as usize) {
            return self.empty.0;
        }
        // Пишем сразу на место: промежуточная копия стоила бы ещё столько же памяти.
        let whole = self.heap.take(bytes);
        wr(whole, kind::STRING as u32 | if wide { WIDE } else { 0 });
        wr(whole + 4, size);
        wr(whole + 8, 0);
        let mut to = (whole + TEXT) as usize;
        while let Some(piece) = left.pop() {
            if kind_of(piece) == kind::STRING {
                // SAFETY: длина верёвки — сумма длин её кусков, поэтому они помещаются ровно.
                unsafe {
                    match chars(piece) {
                        Chars::Narrow(codes) if !wide => {
                            core::ptr::copy_nonoverlapping(codes.as_ptr(), to as *mut u8, codes.len());
                            to += codes.len();
                        }
                        Chars::Narrow(codes) => {
                            codes.iter().enumerate().for_each(|(index, code)| (to as *mut u16).add(index).write(*code as u16));
                            to += codes.len() * 2;
                        }
                        Chars::Wide(codes) => {
                            core::ptr::copy_nonoverlapping(codes.as_ptr(), to as *mut u16, codes.len());
                            to += codes.len() * 2;
                        }
                    }
                }
            } else if rd(piece + 12) == 0 {
                left.push(rd(piece + 8));
            } else {
                left.push(rd(piece + 12));
                left.push(rd(piece + 8));
            }
        }
        wr(rope + 8, whole);
        wr(rope + 12, 0);
        whole
    }
    pub fn join(&mut self, a: Value, b: Value) -> crate::Res<Value> {
        let (first, second) = (length(a), length(b));
        if first == 0 {
            return Ok(b);
        }
        if second == 0 {
            return Ok(a);
        }
        if first + second > LONGEST {
            return Err(self.range_error("Invalid string length"));
        }
        if first + second < ROPE_FROM {
            let (left, right) = (self.chars(a), self.chars(b));
            let mut text = Text::new();
            text.push_chars(left);
            text.push_chars(right);
            return self.built(text);
        }
        let cell = self.heap.take(16);
        wr(cell, kind::ROPE as u32 | (rd(a.0) | rd(b.0)) & WIDE);
        wr(cell + 4, first + second);
        wrv(cell + 8, a);
        wrv(cell + 12, b);
        Ok(Value(cell))
    }
    pub fn same_strings(&mut self, a: Value, b: Value) -> bool {
        if a == b {
            return true;
        }
        if length(a) != length(b) || (has(a.0, ATOM) && has(b.0, ATOM)) {
            return false;
        }
        let (a, b) = (self.chars(a), self.chars(b));
        a.same(&b)
    }

    // ───────── Имена ─────────

    pub fn atom_of(&mut self, codes: Chars) -> Value {
        self.atom_with(codes, codes.hash())
    }
    /// То же, когда число имени уже посчитано.
    pub fn atom_with(&mut self, codes: Chars, hash: u32) -> Value {
        self.atoms.grow();
        let at = self.atoms.place(&codes, hash);
        if self.atoms.table[at] != 0 {
            return Value(self.atoms.table[at]);
        }
        let string = make(&mut self.heap, codes);
        self.remember(string, hash, at)
    }
    fn remember(&mut self, string: u32, hash: u32, at: usize) -> Value {
        set_flag(string, ATOM);
        wr(string + 8, hash);
        self.atoms.table[at] = string;
        self.atoms.count += 1;
        Value(string)
    }
    pub fn name(&mut self, text: &str) -> Value {
        if text.is_ascii() {
            return self.atom_of(Chars::Narrow(text.as_bytes()));
        }
        let codes: Vec<u16> = text.encode_utf16().collect();
        self.atom_of(Chars::Wide(&codes))
    }
    /// Имя свойства из строки: «17» — это номер элемента, остальное — атом.
    #[inline]
    pub fn string_key(&mut self, string: Value) -> Value {
        if kind_of(string.0) == kind::STRING && has(string.0, ATOM) {
            // Атомом может стать и запись числа: имя переменной ею не бывает, а строковая постоянная — бывает.
            if rd(string.0 + 4) > 10 || !(48..58).contains(&chars(string.0).iter().next().unwrap_or(0)) {
                return string;
            }
        }
        let codes = self.chars(string);
        if let Some(index) = codes.index()
            && index <= INT_MAX as u32
        {
            return Value::int(index as i32);
        }
        self.atoms.grow();
        let hash = codes.hash();
        let at = self.atoms.place(&codes, hash);
        if self.atoms.table[at] != 0 {
            return Value(self.atoms.table[at]);
        }
        // Сама строка становится именем — если она лежит в самом экономном виде.
        let string = self.flat(string);
        let tight = !has(string, WIDE) || codes.iter().any(|code| code > 255);
        let string = if tight { string } else { make(&mut self.heap, codes) };
        self.remember(string, hash, at)
    }
    /// Имя свойства — строкой: номер элемента превращается обратно в текст.
    pub fn key_string(&mut self, key: Value) -> Value {
        if key.is_int() { self.number_string(key) } else { key }
    }
    pub fn new_symbol(&mut self, about: Value, flags: u32) -> Value {
        let cell = self.heap.take(16);
        wr(cell, kind::SYMBOL as u32 | flags);
        wrv(cell + 4, about);
        wr(cell + 8, 0);
        wr(cell + 12, 0);
        Value(cell)
    }
}

/// Имена, которые нужны самому движку.
macro_rules! names {
    ($($id:ident $text:literal,)*) => {
        #[allow(non_camel_case_types, clippy::upper_case_acronyms)]
        #[derive(Clone, Copy, PartialEq, Eq)]
        #[repr(u16)]
        pub enum N { $($id,)* }
        pub const NAMES: &[&str] = &[$($text,)*];
    };
}
names! {
    length "length", prototype "prototype", constructor "constructor", name "name", message "message", stack "stack", cause "cause",
    errors "errors", value "value", done "done", next "next", ret "return", throw "throw", get "get", set "set", writable "writable",
    enumerable "enumerable", configurable "configurable", to_string "toString", value_of "valueOf", to_json "toJSON", then "then",
    index "index", input "input", groups "groups", last_index "lastIndex", raw "raw", callee "callee", proto "__proto__", this "this",
    arguments "arguments", new_target "new.target", undefined "undefined", nan "NaN", infinity "Infinity", global_this "globalThis",
    default "default", empty "", fields "%fields", home "%home", eval "eval", join "join", size "size", has "has", add "add",
    anonymous "anonymous", status "status", reason "reason", fulfilled "fulfilled", rejected "rejected", promise "promise", resolve "resolve",
    reject "reject", exec "exec", flags "flags", source "source", global "global", unicode "unicode", sticky "sticky", own_keys "ownKeys",
    get_prototype_of "getPrototypeOf", set_prototype_of "setPrototypeOf", is_extensible "isExtensible", prevent_extensions "preventExtensions",
    get_own_property_descriptor "getOwnPropertyDescriptor", define_property "defineProperty", delete_property "deleteProperty", apply "apply",
    construct "construct", as_ "as", async_ "async", of "of", let_ "let", static_ "static", await_ "await", yield_ "yield", star "*default*", with_ "with",
    indices "indices", class_env "%class", meta "meta", target "target", from "from",
}
impl Vm {
    #[inline(always)]
    pub fn n(&self, name: N) -> Value {
        self.names[name as usize]
    }
}
