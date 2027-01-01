//! Сжатые данные одного файла: разряды старшим вперёд и коды Хаффмана.
//!
//! UnRAR source code may be used in any software to handle RAR archives without limitations free of charge, but cannot be used to develop RAR
//! (WinRAR) compatible archiver and to re-create RAR compression algorithm, which is proprietary. Distribution of modified UnRAR source code in
//! separate form or as a part of other software is permitted, provided that full text of this paragraph, starting from "UnRAR source code" words,
//! is included in license, or in documentation if license is not available, and in source code comments of resulting package.
use os::{Error, Result, alloc::vec::Vec, codec::room};

/// Байты архива с любого места: сколько прочлось. Меньше, чем просили, — файл кончился.
pub type Read<'r> = &'r mut dyn FnMut(u64, &mut [u8]) -> Result<usize>;

/// Столько сжатых байтов держим в запасе.
const BLOCK: usize = 8192;

/// Где остановилось чтение. Файл из непрерывного архива бросают на середине, а потом дочитывают: запас к тому времени не нужен,
/// хватит места.
#[derive(Clone, Copy, Default)]
pub struct Place {
    at: u64,
    left: u64,
    hold: u32,
    held: u32,
    taken: u32,
    past: u32,
}
impl Place {
    /// Сжатый файл лежит в архиве с байта `at`, и в нём их `size`.
    pub fn new(at: u64, size: u64) -> Place {
        Place { at, left: size, ..Place::default() }
    }
}

pub struct Input<'r> {
    read: Read<'r>,
    block: Vec<u8>,
    next: usize,
    have: usize,
    /// Место в архиве и остаток файла — после того, что уже в запасе.
    place: Place,
    /// Диск отказал.
    failed: Option<Error>,
}
impl<'r> Input<'r> {
    pub fn new(read: Read<'r>, place: Place) -> Result<Input<'r>> {
        let mut input = Input { read, block: room(BLOCK)?, next: 0, have: 0, place, failed: None };
        input.fill();
        Ok(input)
    }
    /// Запомнить место, чтобы продолжить отсюда.
    pub fn place(&self) -> Place {
        let spare = (self.have - self.next) as u64;
        Place { at: self.place.at - spare, left: self.place.left + spare, ..self.place }
    }
    fn more(&mut self) -> bool {
        (self.next, self.have) = (0, 0);
        let want = self.place.left.min(BLOCK as u64) as usize;
        if want != 0 && self.failed.is_none() {
            match (self.read)(self.place.at, &mut self.block[..want]) {
                Ok(got) => self.have = got,
                Err(why) => self.failed = Some(why),
            }
            self.place.at += self.have as u64;
            // Прочлось меньше: архив оборван, дальше ничего нет.
            self.place.left = if self.have < want { 0 } else { self.place.left - want as u64 };
        }
        self.have != 0
    }
    fn fill(&mut self) {
        while self.place.held <= 24 {
            let byte = if self.next < self.have || self.more() {
                self.next += 1;
                self.block[self.next - 1]
            } else {
                self.place.past = self.place.past.saturating_add(1);
                0
            };
            self.place.hold |= u32::from(byte) << (24 - self.place.held);
            self.place.held += 8;
            self.place.taken = self.place.taken.wrapping_add(1);
        }
    }
    /// Следующие шестнадцать разрядов, не забирая их.
    #[inline]
    pub fn look(&self) -> u32 {
        self.place.hold >> 16
    }
    /// Забрать разряды, не больше шестнадцати за раз.
    #[inline]
    pub fn drop(&mut self, count: u32) {
        self.place.hold <<= count;
        self.place.held -= count;
        if self.place.held < 16 {
            self.fill();
        }
    }
    /// Число из `count` разрядов, не больше шестнадцати.
    #[inline]
    pub fn take(&mut self, count: u32) -> u32 {
        // Два сдвига: сдвинуть сразу на все шестнадцать нельзя, когда нужно ноль разрядов.
        let value = self.look() << count >> 16;
        self.drop(count);
        value
    }
    pub fn byte(&mut self) -> u8 {
        self.take(8) as u8
    }
    /// Дойти до целого байта.
    pub fn align(&mut self) {
        self.drop(self.place.held & 7);
    }
    /// Сколько разрядов взято с начала файла. Счёт идёт по кругу, сравнивать можно только близкие места.
    #[inline]
    pub fn used(&self) -> u32 {
        self.place.taken.wrapping_mul(8).wrapping_sub(self.place.held)
    }
    /// Диск отказал: всё, что прочлось после этого, — нули, а не данные.
    pub fn failed(&self) -> Option<Error> {
        self.failed
    }
    /// В файле ещё есть столько байтов, считая начатый.
    pub fn remains(&self, bytes: u64) -> bool {
        self.place.past == 0 && self.place.left + (self.have - self.next) as u64 + u64::from(self.place.held.div_ceil(8)) >= bytes
    }
    /// Данных больше нет, а их всё берут: архив испорчен или диск отказал. Немного лишнего прочесть можно: так делает и сам UnRAR.
    pub fn check(&self) -> Result {
        match self.failed {
            Some(why) => Err(why),
            None if self.place.past > 16 => Err(Error::BAD_VALUE),
            None => Ok(()),
        }
    }
}

/// Самый большой набор знаков во всех версиях RAR.
const SIGNS: usize = 306;
const QUICK: usize = 9;

/// Код Хаффмана: у частого знака он короче. Короткие находятся сразу по таблице, длинные — сравнением с границами.
#[derive(Clone)]
pub struct Code {
    /// Коды длины `n`, прижатые к старшему краю шестнадцати разрядов, меньше `limit[n]`.
    limit: [u32; 16],
    /// С какого места в `signs` идут знаки с кодом длины `n`.
    start: [u32; 16],
    quick_bits: u32,
    /// Длина << 12 | знак.
    quick: [u16; 1 << QUICK],
    signs: [u16; SIGNS],
    count: u32,
}
impl Default for Code {
    fn default() -> Code {
        Code { limit: [0; 16], start: [0; 16], quick_bits: 0, quick: [0; 1 << QUICK], signs: [0; SIGNS], count: 0 }
    }
}
impl Code {
    /// По длинам кодов всех знаков. Ошибок здесь не бывает: что бы ни написал чужой архив, таблица ведёт только к своим знакам.
    pub fn set(&mut self, lengths: &[u8]) {
        let mut many = [0u32; 16];
        for &length in lengths {
            many[usize::from(length & 15)] += 1;
        }
        many[0] = 0;
        self.count = lengths.len() as u32;
        self.signs[..lengths.len()].fill(0);
        let mut upper = 0u32;
        for n in 1..16 {
            upper += many[n];
            self.limit[n] = upper << (16 - n);
            upper *= 2;
            self.start[n] = self.start[n - 1] + many[n - 1];
        }
        let mut next = self.start;
        for (sign, &length) in lengths.iter().enumerate().filter(|(_, length)| **length & 15 != 0) {
            let place = &mut next[usize::from(length & 15)];
            self.signs[*place as usize] = sign as u16;
            *place += 1;
        }
        // Большим наборам — таблица побольше: в них чаще встречаются длинные коды.
        self.quick_bits = if lengths.len() >= 298 { QUICK as u32 } else { QUICK as u32 - 3 };
        let mut length = 1;
        for code in 0..1 << self.quick_bits {
            let field = (code as u32) << (16 - self.quick_bits);
            while length < 16 && field >= self.limit[length] {
                length += 1;
            }
            // Код длиннее таблицы: сюда `sign` не заглянет.
            self.quick[code] = if length > QUICK { 0 } else { (length as u16) << 12 | self.at(length, field) };
        }
    }
    /// Знак с кодом длины `length`, который стоит в старших разрядах `field`.
    #[inline]
    fn at(&self, length: usize, field: u32) -> u16 {
        let place = self.start[length].wrapping_add(field.wrapping_sub(self.limit[length - 1]) >> (16 - length));
        self.signs[if place < self.count { place as usize } else { 0 }]
    }
    /// Следующий знак.
    #[inline]
    pub fn sign(&self, input: &mut Input) -> u32 {
        let field = input.look() & 0xFFFE;
        if field < self.limit[self.quick_bits as usize & 15] {
            let found = self.quick[(field >> (16 - self.quick_bits)) as usize & ((1 << QUICK) - 1)];
            input.drop(u32::from(found >> 12));
            return u32::from(found & 0xFFF);
        }
        let mut length = self.quick_bits as usize + 1;
        while length < 15 && field >= self.limit[length] {
            length += 1;
        }
        input.drop(length as u32);
        u32::from(self.at(length, field))
    }
}

/// Прочесть длины кодов, которыми записаны сами таблицы: по четыре разряда, а `15, n` — это `n + 2` нуля подряд.
pub fn short_lengths(input: &mut Input) -> [u8; 20] {
    let (mut lengths, mut at) = ([0; 20], 0);
    while at < lengths.len() {
        let length = input.take(4) as u8;
        if length == 15 {
            let zeros = input.take(4) as usize;
            if zeros != 0 {
                at += zeros + 2;
                continue;
            }
        }
        lengths[at] = length;
        at += 1;
    }
    lengths
}
/// Прочесть длины кодов таблиц: `code` даёт длину, «повтори прошлую» или «дальше нули». `old` — какими они были; в RAR 5 их не помнят.
pub fn long_lengths(input: &mut Input, code: &Code, table: &mut [u8], old: Option<&[u8]>) -> Result {
    let mut at = 0;
    while at < table.len() {
        input.check()?;
        let sign = code.sign(input);
        if sign < 16 {
            table[at] = (sign as u8 + old.map_or(0, |old| old[at])) & 15;
            at += 1;
            continue;
        }
        let many = if sign & 1 == 0 { input.take(3) + 3 } else { input.take(7) + 11 } as usize;
        let length = match sign {
            16 | 17 if at == 0 => return Err(Error::BAD_VALUE),
            16 | 17 => table[at - 1],
            _ => 0,
        };
        let end = (at + many).min(table.len());
        table[at..end].fill(length);
        at = end;
    }
    input.check()
}
