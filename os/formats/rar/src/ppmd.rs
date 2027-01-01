//! PPMd: текст в RAR 3 сжимают, угадывая следующую букву по предыдущим. Для каждой встреченной последовательности букв («контекста») модель
//! помнит, какие буквы за ней шли и как часто, и растёт, пока хватает памяти; потом начинает заново. Архиватор и распаковщик ведут одну и ту
//! же модель, поэтому каждый шаг здесь должен совпасть с тем, что делал архиватор, до последней дроби.
//!
//! Модель PPMd, вариант H, придумал и отдал всем Дмитрий Шкарин (1997–2000).
//!
//! UnRAR source code may be used in any software to handle RAR archives without limitations free of charge, but cannot be used to develop RAR
//! (WinRAR) compatible archiver and to re-create RAR compression algorithm, which is proprietary. Distribution of modified UnRAR source code in
//! separate form or as a part of other software is permitted, provided that full text of this paragraph, starting from "UnRAR source code" words,
//! is included in license, or in documentation if license is not available, and in source code comments of resulting package.
use crate::bits::Input;
use os::{Error, Result, alloc::vec::Vec, codec::room};

/// Место в памяти модели, в байтах. Ноль — «никуда».
type Place = u32;

/// Память выдаётся кусками, кратными двенадцати байтам. В таком куске — контекст: сколько в нём букв (2 байта), сумма частот (2), где список
/// букв (4) и где контекст короче на букву (4). Буква в списке — шесть байтов: сама буква, частота и куда она ведёт. Если буква одна, она
/// лежит прямо в контексте вместо суммы и списка.
const UNIT: u32 = 12;
const LETTER: u32 = 6;
/// Начало памяти: первые двенадцать байтов — голова кольца свободных кусков.
const START: Place = UNIT;
/// Сколько разных размеров бывает у кусков: 1–4, 6–12 через 2, 15–24 через 3 и 28–128 через 4.
const SIZES: usize = 38;
const UNITS: [u8; SIZES] = {
    let (mut units, mut at, mut size) = ([0; SIZES], 0, 0);
    while at < SIZES {
        size += if at < 4 {
            1
        } else if at < 8 {
            2
        } else if at < 12 {
            3
        } else {
            4
        };
        units[at] = size;
        at += 1;
    }
    units
};
/// Номер самого маленького размера, в который помещаются `n + 1` кусков.
const SIZE_OF: [u8; 128] = {
    let (mut sizes, mut at, mut units) = ([0; 128], 0, 0);
    while units < 128 {
        if (UNITS[at] as usize) < units + 1 {
            at += 1;
        }
        sizes[units] = at as u8;
        units += 1;
    }
    sizes
};
fn size_of(units: u32) -> usize {
    usize::from(SIZE_OF[units as usize - 1 & 127])
}

/// Память модели. Числа в ней лежат по два байта, а буквы текста — по одному.
struct Memory {
    halves: Vec<u16>,
    /// Сколько байтов раздаём.
    size: u32,
    /// Сколько просил архив. От этого зависит, когда модель начнёт заново.
    asked: u32,
    /// Текст растёт снизу вверх, списки букв — от `low`, контексты — вниз от `high`.
    text: Place,
    low: Place,
    high: Place,
    units_start: Place,
    /// Где, по мнению архиватора, начинаются куски. Сюда тексту нельзя.
    text_end: Place,
    free: [Place; SIZES],
    glue: u8,
}
impl Memory {
    #[inline]
    fn half(&self, at: Place) -> u32 {
        u32::from(self.halves[(at / 2) as usize])
    }
    #[inline]
    fn set_half(&mut self, at: Place, value: u32) {
        self.halves[(at / 2) as usize] = value as u16;
    }
    #[inline]
    fn word(&self, at: Place) -> u32 {
        let at = (at / 2) as usize;
        let pair = &self.halves[at..at + 2];
        u32::from(pair[0]) | u32::from(pair[1]) << 16
    }
    #[inline]
    fn set_word(&mut self, at: Place, value: u32) {
        let at = (at / 2) as usize;
        let pair = &mut self.halves[at..at + 2];
        (pair[0], pair[1]) = (value as u16, (value >> 16) as u16);
    }
    fn byte(&self, at: Place) -> u32 {
        self.half(at) >> (at % 2 * 8) & 0xFF
    }
    fn set_byte(&mut self, at: Place, value: u32) {
        let shift = at % 2 * 8;
        self.set_half(at, self.half(at) & !(0xFF << shift) | value << shift);
    }
    fn copy(&mut self, from: Place, to: Place, bytes: u32) {
        let from = (from / 2) as usize;
        self.halves.copy_within(from..from + (bytes / 2) as usize, (to / 2) as usize);
    }
    /// Место внутри того, что роздано контекстам и спискам.
    fn inside(&self, at: Place) -> bool {
        at > self.text && at <= START + self.size / UNIT * UNIT + UNIT
    }

    fn begin(&mut self) {
        self.free = [0; SIZES];
        self.text = START;
        let units = UNIT * (self.size / 8 / UNIT * 7);
        let text = self.size - units;
        self.units_start = START + text / UNIT * UNIT + UNIT;
        self.text_end = START + text;
        self.low = self.units_start;
        self.high = self.low + units;
        self.glue = 0;
    }
    fn give(&mut self, at: Place, size: usize) {
        self.set_word(at, self.free[size]);
        self.free[size] = at;
    }
    fn take(&mut self, size: usize) -> Place {
        let at = self.free[size];
        self.free[size] = self.word(at);
        at
    }
    /// От куска размера `old` нужно только `new`: остаток вернуть.
    fn split(&mut self, at: Place, old: usize, new: usize) {
        let mut rest = u32::from(UNITS[old] - UNITS[new]);
        let mut at = at + u32::from(UNITS[new]) * UNIT;
        let mut size = size_of(rest);
        if u32::from(UNITS[size]) != rest {
            size -= 1;
            self.give(at, size);
            at += u32::from(UNITS[size]) * UNIT;
            rest -= u32::from(UNITS[size]);
        }
        self.give(at, size_of(rest));
    }
    /// Склеить свободные куски, которые лежат рядом. На время склейки в куске: метка FFFF (2 байта), длина (2), следующий (4) и прошлый (4).
    fn join(&mut self) {
        const HEAD: Place = 0;
        const MARK: u32 = 0xFFFF;
        if self.low != self.high {
            self.set_half(self.low, self.half(self.low) & 0xFF00);
        }
        self.set_word(HEAD + 4, HEAD);
        self.set_word(HEAD + 8, HEAD);
        for size in 0..SIZES {
            while self.free[size] != 0 {
                let at = self.take(size);
                let next = self.word(HEAD + 4);
                self.set_word(at + 8, HEAD);
                self.set_word(at + 4, next);
                self.set_word(HEAD + 4, at);
                self.set_word(next + 8, at);
                self.set_half(at, MARK);
                self.set_half(at + 2, u32::from(UNITS[size]));
            }
        }
        let mut at = self.word(HEAD + 4);
        while at != HEAD {
            loop {
                let (units, beside) = (self.half(at + 2), at + self.half(at + 2) * UNIT);
                if self.half(beside) != MARK || units + self.half(beside + 2) >= 0x1_0000 {
                    break;
                }
                self.leave(beside);
                self.set_half(at + 2, units + self.half(beside + 2));
            }
            at = self.word(at + 4);
        }
        loop {
            let mut at = self.word(HEAD + 4);
            if at == HEAD {
                return;
            }
            self.leave(at);
            let mut units = self.half(at + 2);
            while units > 128 {
                self.give(at, SIZES - 1);
                at += 128 * UNIT;
                units -= 128;
            }
            let mut size = size_of(units);
            if u32::from(UNITS[size]) != units {
                size -= 1;
                let rest = units - u32::from(UNITS[size]);
                self.give(at + (units - rest) * UNIT, rest as usize - 1);
            }
            self.give(at, size);
        }
    }
    /// Вынуть кусок из кольца свободных.
    fn leave(&mut self, at: Place) {
        let (next, last) = (self.word(at + 4), self.word(at + 8));
        self.set_word(last + 4, next);
        self.set_word(next + 8, last);
    }
    /// Подряд места нет: поискать среди свободных. Ноль — памяти больше нет.
    fn search(&mut self, size: usize) -> Place {
        if self.glue == 0 {
            self.glue = 255;
            self.join();
            if self.free[size] != 0 {
                return self.take(size);
            }
        }
        if let Some(bigger) = (size + 1..SIZES).find(|&bigger| self.free[bigger] != 0) {
            let at = self.take(bigger);
            self.split(at, bigger, size);
            return at;
        }
        self.glue -= 1;
        let bytes = u32::from(UNITS[size]) * UNIT;
        if self.text_end.saturating_sub(self.text) <= bytes {
            return 0;
        }
        self.text_end -= bytes;
        self.units_start -= bytes;
        self.units_start
    }
    /// Список букв: два на кусок.
    fn list(&mut self, units: u32) -> Place {
        let size = size_of(units);
        if self.free[size] != 0 {
            return self.take(size);
        }
        let (at, bytes) = (self.low, u32::from(UNITS[size]) * UNIT);
        if self.high - self.low >= bytes {
            self.low += bytes;
            return at;
        }
        self.search(size)
    }
    fn context(&mut self) -> Place {
        if self.high != self.low {
            self.high -= UNIT;
            return self.high;
        }
        if self.free[0] != 0 { self.take(0) } else { self.search(0) }
    }
    /// Списку из `units` кусков нужен ещё один.
    fn expand(&mut self, at: Place, units: u32) -> Place {
        let size = size_of(units);
        if size == size_of(units + 1) {
            return at;
        }
        let new = self.list(units + 1);
        if new != 0 {
            self.copy(at, new, units * UNIT);
            self.give(at, size);
        }
        new
    }
    fn shrink(&mut self, at: Place, old: u32, new: u32) -> Place {
        let (from, to) = (size_of(old), size_of(new));
        if from == to {
            return at;
        }
        if self.free[to] == 0 {
            self.split(at, from, to);
            return at;
        }
        let place = self.take(to);
        self.copy(at, place, new * UNIT);
        self.give(at, from);
        place
    }

    // ---- Контекст и буква ----

    fn letters(&self, context: Place) -> u32 {
        self.half(context)
    }
    fn sum(&self, context: Place) -> u32 {
        self.half(context + 2)
    }
    fn set_sum(&mut self, context: Place, sum: u32) {
        self.set_half(context + 2, sum);
    }
    fn first(&self, context: Place) -> Place {
        self.word(context + 4)
    }
    /// Контекст без самой ранней буквы.
    fn shorter(&self, context: Place) -> Place {
        self.word(context + 8)
    }
    fn letter(&self, at: Place) -> Letter {
        let pair = self.half(at);
        Letter { sign: pair as u8, often: (pair >> 8) as u8, next: self.word(at + 2) }
    }
    fn set_letter(&mut self, at: Place, letter: Letter) {
        self.set_half(at, u32::from(letter.sign) | u32::from(letter.often) << 8);
        self.set_word(at + 2, letter.next);
    }
    fn sign(&self, at: Place) -> u8 {
        self.half(at) as u8
    }
    fn often(&self, at: Place) -> u32 {
        self.half(at) >> 8
    }
    fn set_often(&mut self, at: Place, often: u32) {
        self.set_half(at, self.half(at) & 0xFF | often << 8);
    }
    /// Буква с этим знаком в списке. Модель ищет только то, что в списке есть; если чужой архив её испортил, вернём последнюю.
    fn find(&self, context: Place, sign: u8) -> Place {
        let first = self.first(context);
        let last = first + self.letters(context).saturating_sub(1) * LETTER;
        (first..last).step_by(LETTER as usize).find(|&at| self.sign(at) == sign).unwrap_or(last)
    }
    fn swap(&mut self, one: Place, other: Place) {
        let (first, second) = (self.letter(one), self.letter(other));
        self.set_letter(one, second);
        self.set_letter(other, first);
    }
}
#[derive(Clone, Copy)]
struct Letter {
    sign: u8,
    /// Как часто она встречалась.
    often: u8,
    /// Контекст, который получится вместе с ней, или место в тексте, если до контекста ещё не дошло.
    next: Place,
}

/// Чаще этого букву не считаем: частоты делят пополам.
const MOST: u32 = 124;
/// Доли считаются из 2^14.
const WHOLE: u32 = 1 << 14;
/// Самый длинный контекст, какой бывает.
const LONGEST: usize = 64;

/// Как часто в похожих контекстах буквы не оказывалось.
#[derive(Clone, Copy, Default)]
struct Escape {
    sum: u16,
    shift: u8,
    count: u8,
}
impl Escape {
    fn mean(&mut self) -> u32 {
        let value = self.sum >> self.shift;
        self.sum -= value;
        u32::from(value) + u32::from(value == 0)
    }
    fn update(&mut self) {
        if self.shift < 7 {
            self.count = self.count.wrapping_sub(1);
            if self.count == 0 {
                self.sum = self.sum.wrapping_add(self.sum);
                self.count = (3u32 << self.shift) as u8;
                self.shift += 1;
            }
        }
    }
}

/// Число, в которое сжат текст: каждая буква сужает отрезок, в котором оно лежит.
#[derive(Default)]
struct Range {
    low: u32,
    code: u32,
    range: u32,
}
impl Range {
    fn new(input: &mut Input) -> Range {
        let code = (0..4).fold(0, |code, _| code << 8 | u32::from(input.byte()));
        Range { low: 0, code, range: u32::MAX }
    }
    /// На какую из `scale` долей отрезка показывает число.
    fn share(&mut self, scale: u32) -> u32 {
        self.range /= scale.max(1);
        self.code.wrapping_sub(self.low) / self.range.max(1)
    }
    /// Отрезок сузился до долей `from..to`.
    fn narrow(&mut self, from: u32, to: u32) {
        self.low = self.low.wrapping_add(self.range.wrapping_mul(from));
        self.range = self.range.wrapping_mul(to.wrapping_sub(from));
    }
    fn normalize(&mut self, input: &mut Input) {
        loop {
            if self.low ^ self.low.wrapping_add(self.range) >= 1 << 24 {
                if self.range >= 1 << 15 {
                    return;
                }
                self.range = self.low.wrapping_neg() & 0x7FFF;
            }
            self.code = self.code << 8 | u32::from(input.byte());
            self.range <<= 8;
            self.low <<= 8;
        }
    }
}

pub struct Model {
    memory: Memory,
    range: Range,
    /// Нынешний контекст и самый длинный.
    now: Place,
    longest: Place,
    /// Найденная буква. Ноль — такой в контексте не было.
    found: Place,
    /// Самая большая длина контекста и сколько до неё не хватает.
    order: u32,
    fall: u32,
    masked: u32,
    first_escape: u32,
    run: i32,
    first_run: i32,
    /// Буквы, которых уже точно нет: их номер в `mask` равен `escapes`.
    mask: [u8; 256],
    escapes: u8,
    success: u32,
    high: u32,
    /// Доли для контекстов с одной буквой: 128 частот по 64 случая.
    single: Vec<u16>,
    see: [[Escape; 16]; 25],
}

/// Насколько вероятно, что буквы нет, в самом начале.
const FIRST_SINGLE: [u16; 8] = [0x3CDD, 0x1F3F, 0x59BF, 0x48F3, 0x64A1, 0x5ABC, 0x6632, 0x6051];
const FIRST_ESCAPE: [u8; 16] = [25, 14, 9, 7, 5, 5, 4, 4, 4, 3, 3, 3, 2, 2, 2, 2];
/// Номер строки в `see` по числу букв.
const GROUP: [u8; 256] = {
    let (mut groups, mut at, mut group, mut left, mut step) = ([0; 256], 3, 3, 1, 1);
    (groups[1], groups[2]) = (1, 2);
    while at < 256 {
        groups[at] = group;
        left -= 1;
        if left == 0 {
            step += 1;
            left = step;
            group += 1;
        }
        at += 1;
    }
    groups
};
fn single_group(letters: u32) -> u32 {
    match letters {
        0 | 1 => 0,
        2 => 2,
        3..=11 => 4,
        _ => 6,
    }
}

impl Model {
    /// `size` байтов просит архив. Не дают столько — берём меньше: пока текст не занял всё, разницы нет, а когда займёт, честно откажемся.
    pub fn new(size: u32) -> Result<Model> {
        let mut real = size;
        let halves = loop {
            match room::<u16>((real / 2 + 2 * UNIT) as usize) {
                Ok(halves) => break halves,
                Err(why) if real <= 1 << 20 => return Err(why),
                Err(_) => real = (real - real / 4).max(1 << 20) & !0xFFFF,
            }
        };
        let memory = Memory { halves, size: real, asked: size, text: 0, low: 0, high: 0, units_start: 0, text_end: 0, free: [0; SIZES], glue: 0 };
        Ok(Model {
            memory,
            range: Range::default(),
            now: 0,
            longest: 0,
            found: 0,
            order: 0,
            fall: 0,
            masked: 0,
            first_escape: 0,
            run: 0,
            first_run: 0,
            mask: [0; 256],
            escapes: 1,
            success: 0,
            high: 0,
            single: room(128 * 64)?,
            see: [[Escape::default(); 16]; 25],
        })
    }
    pub fn size(&self) -> u32 {
        self.memory.asked
    }
    /// Начать заново с контекстами не длиннее `order` букв.
    pub fn start(&mut self, order: u32) -> Result {
        self.order = order;
        self.escapes = 1;
        self.restart()
    }
    /// Новый кусок сжатого текста. Модель остаётся прежней.
    pub fn open(&mut self, input: &mut Input) {
        self.range = Range::new(input);
    }
    fn restart(&mut self) -> Result {
        self.mask = [0; 256];
        self.memory.begin();
        self.first_run = -(self.order.min(12) as i32) - 1;
        self.run = self.first_run;
        self.fall = self.order;
        self.success = 0;
        let memory = &mut self.memory;
        self.now = memory.context();
        self.longest = self.now;
        self.found = memory.list(128);
        if self.now == 0 || self.found == 0 {
            return Err(Error::BAD_VALUE);
        }
        memory.set_half(self.now, 256);
        memory.set_sum(self.now, 257);
        memory.set_word(self.now + 4, self.found);
        memory.set_word(self.now + 8, 0);
        for sign in 0..=255u8 {
            memory.set_letter(self.found + u32::from(sign) * LETTER, Letter { sign, often: 1, next: 0 });
        }
        for (at, share) in self.single.iter_mut().enumerate() {
            *share = (WHOLE - u32::from(FIRST_SINGLE[at % 8]) / (at as u32 / 64 + 2)) as u16;
        }
        for (row, group) in self.see.iter_mut().zip(0u16..) {
            *row = [Escape { sum: (5 * group + 10) << 3, shift: 3, count: 4 }; 16];
        }
        Ok(())
    }
    /// Память кончилась: начать заново, как это сделал архиватор. А если у него она ещё была — дальше наши модели разойдутся.
    fn full(&mut self) -> Result {
        if self.memory.size < self.memory.asked {
            return Err(Error::NO_MEMORY);
        }
        self.restart()?;
        self.escapes = 0;
        Ok(())
    }

    /// Следующий байт.
    pub fn next(&mut self, input: &mut Input) -> Result<u8> {
        let bad = Error::BAD_VALUE;
        if !self.memory.inside(self.now) {
            return Err(bad);
        }
        if self.memory.letters(self.now) != 1 {
            if !self.memory.inside(self.memory.first(self.now)) {
                return Err(bad);
            }
            self.many()?;
        } else {
            self.one();
        }
        while self.found == 0 {
            self.range.normalize(input);
            loop {
                self.fall += 1;
                self.now = self.memory.shorter(self.now);
                if !self.memory.inside(self.now) {
                    return Err(bad);
                }
                if self.memory.letters(self.now) != self.masked {
                    break;
                }
            }
            self.rest()?;
        }
        let letter = self.memory.letter(self.found);
        if self.fall == 0 && letter.next > self.memory.text {
            self.now = letter.next;
            self.longest = letter.next;
        } else {
            self.update()?;
            if self.escapes == 0 {
                self.escapes = 1;
                self.mask = [0; 256];
            }
        }
        self.range.normalize(input);
        Ok(letter.sign)
    }
    /// В контексте одна буква: она это или нет.
    fn one(&mut self) {
        let memory = &mut self.memory;
        let at = self.now + 2;
        let letter = memory.letter(at);
        self.high = if memory.sign(self.found) >= 0x40 { 8 } else { 0 };
        let column = self.success
            + single_group(memory.letters(memory.shorter(self.now)))
            + self.high
            + if letter.sign >= 0x40 { 16 } else { 0 }
            + ((self.run >> 26) as u32 & 0x20);
        let share = &mut self.single[(usize::from(letter.often) + 127) % 128 * 64 + column as usize % 64];
        let was = u32::from(*share);
        let step = was + 32 >> 7;
        self.range.range >>= 14;
        if self.range.code.wrapping_sub(self.range.low) / self.range.range.max(1) < was {
            self.found = at;
            memory.set_often(at, u32::from(letter.often) + u32::from(letter.often < 128));
            self.range.narrow(0, was);
            *share = (was + 128 - step) as u16;
            self.success = 1;
            self.run += 1;
        } else {
            self.range.narrow(was, WHOLE);
            *share = (was - step) as u16;
            self.first_escape = u32::from(FIRST_ESCAPE[usize::from(*share >> 10) & 15]);
            self.masked = 1;
            self.mask[usize::from(letter.sign)] = self.escapes;
            self.success = 0;
            self.found = 0;
        }
    }
    /// В контексте несколько букв.
    fn many(&mut self) -> Result {
        let (context, first) = (self.now, self.memory.first(self.now));
        let scale = self.memory.sum(context);
        let share = self.range.share(scale);
        if share >= scale {
            return Err(Error::BAD_VALUE);
        }
        let mut to = self.memory.often(first);
        if share < to {
            self.success = u32::from(2 * to > scale);
            self.run += self.success as i32;
            self.range.narrow(0, to);
            self.found = first;
            self.memory.set_often(first, to + 4);
            self.memory.set_sum(context, scale + 4);
            if to + 4 > MOST {
                self.rescale();
            }
            return Ok(());
        }
        if self.found == 0 {
            return Err(Error::BAD_VALUE);
        }
        self.success = 0;
        let letters = self.memory.letters(context);
        let last = first + (letters - 1) * LETTER;
        let mut at = first;
        loop {
            if at == last {
                break;
            }
            at += LETTER;
            let often = self.memory.often(at);
            to += often;
            if to > share {
                self.range.narrow(to - often, to);
                self.found = at;
                self.memory.set_often(at, often + 4);
                self.memory.set_sum(context, scale + 4);
                if self.memory.often(at) > self.memory.often(at - LETTER) {
                    self.memory.swap(at, at - LETTER);
                    self.found = at - LETTER;
                    if self.memory.often(self.found) > MOST {
                        self.rescale();
                    }
                }
                return Ok(());
            }
        }
        self.high = if self.memory.sign(self.found) >= 0x40 { 8 } else { 0 };
        self.range.narrow(to, scale);
        for at in (first..=last).step_by(LETTER as usize) {
            self.mask[usize::from(self.memory.sign(at))] = self.escapes;
        }
        self.masked = letters;
        self.found = 0;
        Ok(())
    }
    /// То же в контексте покороче: буквы, которых точно нет, уже не считаем.
    fn rest(&mut self) -> Result {
        let bad = Error::BAD_VALUE;
        let (context, letters) = (self.now, self.memory.letters(self.now));
        let different = letters.checked_sub(self.masked).filter(|&different| different != 0).ok_or(bad)?;
        let first = self.memory.first(context);
        // Насколько вероятно, что буквы и здесь нет.
        let escape = if letters != 256 {
            let more = self.memory.letters(self.memory.shorter(context)).wrapping_sub(letters);
            let column = u32::from((different as i32) < more as i32)
                + 2 * u32::from(self.memory.sum(context) < 11 * letters)
                + 4 * u32::from(self.masked > different)
                + self.high;
            Some((usize::from(GROUP[different as usize - 1 & 255]).min(24), column as usize & 15))
        } else {
            None
        };
        let escaped = escape.map_or(1, |(row, column)| self.see[row][column].mean());
        let mut places = [0 as Place; 256];
        let (mut sum, mut at) = (0, first);
        for place in places.iter_mut().take(different as usize) {
            while self.mask[usize::from(self.memory.sign(at))] == self.escapes {
                at += LETTER;
                if at >= first + letters * LETTER {
                    return Err(bad);
                }
            }
            if at >= first + letters * LETTER {
                return Err(bad);
            }
            sum += self.memory.often(at);
            *place = at;
            at += LETTER;
        }
        let places = &places[..different as usize];
        let scale = escaped.wrapping_add(sum);
        let share = self.range.share(scale);
        if share >= scale {
            return Err(bad);
        }
        if share < sum {
            let mut to = 0;
            for &at in places {
                let often = self.memory.often(at);
                to += often;
                if to > share {
                    self.range.narrow(to - often, to);
                    if let Some((row, column)) = escape {
                        self.see[row][column].update();
                    }
                    self.found = at;
                    self.memory.set_often(at, often + 4);
                    self.memory.set_sum(context, self.memory.sum(context) + 4);
                    if often + 4 > MOST {
                        self.rescale();
                    }
                    self.escapes = self.escapes.wrapping_add(1);
                    self.run = self.first_run;
                    return Ok(());
                }
            }
            return Err(bad);
        }
        self.range.narrow(sum, scale);
        for &at in places {
            self.mask[usize::from(self.memory.sign(at))] = self.escapes;
        }
        if let Some((row, column)) = escape {
            let sum = &mut self.see[row][column].sum;
            *sum = sum.wrapping_add(scale as u16);
        }
        self.masked = letters;
        Ok(())
    }
    /// Частоты дошли до предела: поделить пополам. Найденная буква становится первой, буквы с нулём уходят.
    fn rescale(&mut self) {
        let memory = &mut self.memory;
        let (context, first) = (self.now, memory.first(self.now));
        let letters = memory.letters(context);
        let mut at = self.found;
        while at != first {
            memory.swap(at, at - LETTER);
            at -= LETTER;
        }
        let half = |often: u32| often + u32::from(self.fall != 0) >> 1;
        let mut whole = memory.sum(context) + 4;
        let often = memory.often(first) + 4;
        // Частота — один байт: и у архиватора она переходит через край так же.
        let often = often & 0xFF;
        let mut escape = whole.wrapping_sub(often);
        whole = half(often);
        memory.set_often(first, whole);
        for step in 1..letters {
            let mut at = first + step * LETTER;
            let mut letter = memory.letter(at);
            escape = escape.wrapping_sub(u32::from(letter.often));
            letter.often = half(u32::from(letter.often)) as u8;
            whole += u32::from(letter.often);
            // Частые — вперёд.
            while at != first && u32::from(letter.often) > memory.often(at - LETTER) {
                let before = memory.letter(at - LETTER);
                memory.set_letter(at, before);
                at -= LETTER;
            }
            memory.set_letter(at, letter);
        }
        let mut left = letters;
        while left > 1 && memory.often(first + (left - 1) * LETTER) == 0 {
            left -= 1;
        }
        escape = escape.wrapping_add(letters - left);
        if left != letters {
            memory.set_half(context, left);
            if left == 1 {
                let mut letter = memory.letter(first);
                while {
                    letter.often -= letter.often >> 1;
                    escape >>= 1;
                    escape > 1
                } {}
                memory.give(first, size_of(letters + 1 >> 1));
                memory.set_letter(context + 2, letter);
                self.found = context + 2;
                return;
            }
        }
        escape -= escape >> 1;
        memory.set_sum(context, whole + escape);
        let (old, new) = (letters + 1 >> 1, left + 1 >> 1);
        let first = if old != new { memory.shrink(first, old, new) } else { first };
        memory.set_word(context + 4, first);
        self.found = first;
    }
    /// Новые контексты для найденной буквы: от нынешнего к более коротким, пока не встретится готовый. Ноль — памяти нет.
    fn successors(&mut self, skip: bool, start: Place) -> Place {
        let memory = &mut self.memory;
        let found = memory.letter(self.found);
        let (mut places, mut count) = ([0 as Place; LONGEST], 0);
        let mut context = self.now;
        if !skip {
            places[0] = self.found;
            count = 1;
        }
        if skip || memory.shorter(context) != 0 {
            let mut known = start;
            loop {
                context = memory.shorter(context);
                if context == 0 {
                    return 0;
                }
                let at = match core::mem::take(&mut known) {
                    0 if memory.letters(context) != 1 => memory.find(context, found.sign),
                    0 => context + 2,
                    at => at,
                };
                let next = memory.letter(at).next;
                if next != found.next {
                    context = next;
                    break;
                }
                if count == LONGEST {
                    return 0;
                }
                places[count] = at;
                count += 1;
                if memory.shorter(context) == 0 {
                    break;
                }
            }
        }
        if count == 0 || context == 0 {
            return context;
        }
        // Буква, которая в тексте идёт следом.
        let sign = memory.byte(found.next) as u8;
        let often = if memory.letters(context) != 1 {
            if context <= memory.text {
                return 0;
            }
            let often = memory.often(memory.find(context, sign)).wrapping_sub(1);
            let others = memory.sum(context).wrapping_sub(memory.letters(context)).wrapping_sub(often);
            let guess = if 2 * often <= others { u32::from(5 * often > others) } else { (2 * often + 3 * others - 1).checked_div(2 * others).unwrap_or(0) };
            1 + guess
        } else {
            memory.often(context + 2)
        };
        for &at in places[..count].iter().rev() {
            let new = memory.context();
            if new == 0 {
                return 0;
            }
            memory.set_half(new, 1);
            memory.set_letter(new + 2, Letter { sign, often: often as u8, next: found.next + 1 });
            memory.set_word(new + 8, context);
            memory.set_word(at + 2, new);
            context = new;
        }
        context
    }
    /// Запомнить найденную букву во всех контекстах, где её не было.
    fn update(&mut self) -> Result {
        let mut found = self.memory.letter(self.found);
        let mut start = 0;
        let shorter = self.memory.shorter(self.now);
        if u32::from(found.often) < MOST / 4 && shorter != 0 {
            let memory = &mut self.memory;
            if memory.letters(shorter) != 1 {
                start = memory.find(shorter, found.sign);
                if start != memory.first(shorter) && memory.often(start) >= memory.often(start - LETTER) {
                    memory.swap(start, start - LETTER);
                    start -= LETTER;
                }
                let often = memory.often(start);
                if often < MOST - 9 {
                    memory.set_often(start, often + 2);
                    memory.set_sum(shorter, memory.sum(shorter) + 2);
                }
            } else {
                start = shorter + 2;
                let often = memory.often(start);
                memory.set_often(start, often + u32::from(often < 32));
            }
        }
        if self.fall == 0 {
            let new = self.successors(true, start);
            if new == 0 {
                return self.full();
            }
            self.memory.set_word(self.found + 2, new);
            (self.now, self.longest) = (new, new);
            return Ok(());
        }
        let text = self.memory.text;
        self.memory.set_byte(text, u32::from(found.sign));
        self.memory.text += 1;
        let mut next = self.memory.text;
        if next >= self.memory.text_end {
            return self.full();
        }
        if found.next != 0 {
            if found.next <= self.memory.text {
                found.next = self.successors(false, start);
                if found.next == 0 {
                    return self.full();
                }
            }
            self.fall -= 1;
            if self.fall == 0 {
                next = found.next;
                self.memory.text -= u32::from(self.longest != self.now);
            }
        } else {
            self.memory.set_word(self.found + 2, next);
            found.next = self.now;
        }
        let memory = &mut self.memory;
        let (letters, often) = (memory.letters(self.now), u32::from(found.often));
        let others = memory.sum(self.now).wrapping_sub(letters).wrapping_sub(often.wrapping_sub(1));
        let mut context = self.longest;
        while context != self.now {
            let had = memory.letters(context);
            let mut sum;
            if had != 1 {
                if had & 1 == 0 {
                    let list = memory.expand(memory.first(context), had >> 1);
                    if list == 0 {
                        return self.full();
                    }
                    memory.set_word(context + 4, list);
                }
                sum = memory.sum(context);
                sum += u32::from(2 * had < letters) + 2 * (u32::from(4 * had <= letters) & u32::from(sum <= 8 * had));
            } else {
                let list = memory.list(1);
                if list == 0 {
                    return self.full();
                }
                let mut only = memory.letter(context + 2);
                only.often = if u32::from(only.often) < MOST / 4 - 1 { only.often * 2 } else { MOST as u8 - 4 };
                memory.set_letter(list, only);
                memory.set_word(context + 4, list);
                sum = u32::from(only.often) + self.first_escape + u32::from(letters > 3);
            }
            sum &= 0xFFFF;
            let share = 2 * often * (sum + 6);
            let whole = others.wrapping_add(sum);
            let new = if share < whole.wrapping_mul(6) {
                sum += 3;
                1 + u32::from(share > whole) + u32::from(share >= whole.wrapping_mul(4))
            } else {
                let new = 4 + [9, 12, 15].iter().map(|&times| u32::from(share >= whole.wrapping_mul(times))).sum::<u32>();
                sum += new;
                new
            };
            memory.set_sum(context, sum);
            memory.set_letter(memory.first(context) + had * LETTER, Letter { sign: found.sign, often: new as u8, next });
            memory.set_half(context, had + 1);
            context = memory.shorter(context);
        }
        (self.now, self.longest) = (found.next, found.next);
        Ok(())
    }
}
