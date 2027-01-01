//! Сжатие RAR 1.5. Коды здесь постоянные, а таблицы знаков перестраиваются после каждого: чем чаще знак встречается, тем ближе он к началу.
//! Каким набором кодов писать следующий знак, решают средние значения прошлых.
//!
//! UnRAR source code may be used in any software to handle RAR archives without limitations free of charge, but cannot be used to develop RAR
//! (WinRAR) compatible archiver and to re-create RAR compression algorithm, which is proprietary. Distribution of modified UnRAR source code in
//! separate form or as a part of other software is permitted, provided that full text of this paragraph, starting from "UnRAR source code" words,
//! is included in license, or in documentation if license is not available, and in source code comments of resulting package.
use crate::{
    bits::Input,
    window::{Out, Window},
};
use os::{Result, alloc::vec::Vec, codec::room};

/// Постоянный код: самая короткая длина, границы и номер первого знака у каждой длины.
struct Fixed {
    shortest: u32,
    limits: &'static [u32],
    places: [u32; 13],
}
const SHORT: Fixed = Fixed {
    shortest: 2,
    limits: &[0x8000, 0xA000, 0xC000, 0xD000, 0xE000, 0xEA00, 0xEE00, 0xF000, 0xF200, 0xF200, 0xFFFF],
    places: [0, 0, 0, 2, 3, 5, 7, 11, 16, 20, 24, 32, 32],
};
const LONG: Fixed = Fixed {
    shortest: 3,
    limits: &[0xA000, 0xC000, 0xD000, 0xE000, 0xEA00, 0xEE00, 0xF000, 0xF200, 0xF240, 0xFFFF],
    places: [0, 0, 0, 0, 5, 7, 9, 13, 18, 22, 26, 34, 36],
};
/// От самых частых знаков в начале таблицы — к почти ровному.
const EVEN: [Fixed; 5] = [
    Fixed {
        shortest: 4,
        limits: &[0x8000, 0xC000, 0xE000, 0xF200, 0xF200, 0xF200, 0xF200, 0xF200, 0xFFFF],
        places: [0, 0, 0, 0, 0, 8, 16, 24, 33, 33, 33, 33, 33],
    },
    Fixed { shortest: 5, limits: &[0x2000, 0xC000, 0xE000, 0xF000, 0xF200, 0xF200, 0xF7E0, 0xFFFF], places: [0, 0, 0, 0, 0, 0, 4, 44, 60, 76, 80, 80, 127] },
    Fixed { shortest: 5, limits: &[0x1000, 0x2400, 0x8000, 0xC000, 0xFA00, 0xFFFF, 0xFFFF, 0xFFFF], places: [0, 0, 0, 0, 0, 0, 2, 7, 53, 117, 233, 0, 0] },
    Fixed { shortest: 6, limits: &[0x800, 0x2400, 0xEE00, 0xFE80, 0xFFFF, 0xFFFF, 0xFFFF], places: [0, 0, 0, 0, 0, 0, 0, 2, 16, 218, 251, 0, 0] },
    Fixed { shortest: 8, limits: &[0xFF00, 0xFFFF, 0xFFFF, 0xFFFF, 0xFFFF, 0xFFFF], places: [0, 0, 0, 0, 0, 0, 0, 0, 0, 255, 0, 0, 0] },
];
impl Fixed {
    fn sign(&self, input: &mut Input) -> u32 {
        let field = input.look() & 0xFFF0;
        let at = self.limits.iter().position(|&limit| limit > field).unwrap_or(0);
        let length = self.shortest + at as u32;
        input.drop(length);
        let from = if at == 0 { 0 } else { self.limits[at - 1] };
        (field - from >> (16 - length)) + self.places[length as usize]
    }
}
/// Коротким повторам — свой код: длина и сам код в старших разрядах байта. У одного из них длина меняется на ходу.
const NEAR: [(u8, u8); 15] = [
    (1, 0),
    (3, 0xA0),
    (4, 0xD0),
    (4, 0xE0),
    (5, 0xF0),
    (6, 0xF8),
    (7, 0xFC),
    (8, 0xFE),
    (8, 0xFF),
    (4, 0xC0),
    (4, 0x80),
    (5, 0x90),
    (6, 0x98),
    (6, 0x9C),
    (4, 0xB0),
];
const NEAR_LONG: [(u8, u8); 15] = [
    (2, 0),
    (3, 0x40),
    (3, 0x60),
    (3, 0xA0),
    (4, 0xD0),
    (4, 0xE0),
    (5, 0xF0),
    (6, 0xF8),
    (6, 0xFC),
    (4, 0xC0),
    (4, 0x80),
    (5, 0x90),
    (6, 0x98),
    (6, 0x9C),
    (4, 0xB0),
];

/// Таблица знаков, где частые стоят впереди. В старшем байте — знак, в младшем — сколько раз он встретился, до предела.
struct Order {
    signs: Vec<u16>,
    /// Куда переставить знак, который встретился столько раз.
    places: [u8; 256],
}
impl Order {
    fn new(sign: impl Fn(u16) -> u16) -> Result<Order> {
        let mut signs = room(256)?;
        signs.iter_mut().zip(0..).for_each(|(place, at)| *place = sign(at));
        Ok(Order { signs, places: [0; 256] })
    }
    /// Счётчики дошли до предела: начать их заново.
    fn settle(&mut self) {
        for (at, sign) in self.signs.iter_mut().enumerate() {
            *sign = *sign & 0xFF00 | 7 - (at / 32) as u16;
        }
        self.places = [0; 256];
        for at in 0..7 {
            self.places[at] = (7 - at as u8) * 32;
        }
    }
    /// Знак с этого места, и передвинуть его вперёд. `most` — до скольких считать, самое большее 255.
    fn take(&mut self, at: usize, most: u16) -> u16 {
        loop {
            let sign = self.signs[at];
            let count = usize::from(sign & 0xFF);
            let place = usize::from(self.places[count]);
            self.places[count] = self.places[count].wrapping_add(1);
            let next = sign.wrapping_add(1);
            if next & 0xFF == 0 || next & 0xFF > most {
                self.settle();
                continue;
            }
            self.signs[at] = self.signs[place];
            self.signs[place] = next;
            return sign;
        }
    }
}

pub struct One {
    bytes: Order,
    fars: Order,
    flags: Order,
    nears: Vec<u16>,
    /// Разряды «повтор или байт» и сколько их осталось.
    flag: u32,
    flags_left: i32,
    /// Средние прошлых значений: места байтов, места и длины повторов.
    byte_place: u32,
    far_place: u32,
    near_length: u32,
    far_length: u32,
    far_short: u32,
    longer: u32,
    bytes_run: u32,
    many_bytes: u32,
    many_fars: u32,
    limit: usize,
    /// Идут одни байты, без разрядов «повтор или байт».
    plain: bool,
    repeats: u32,
    old: [usize; 4],
    next: usize,
    length: usize,
    distance: usize,
}
impl One {
    pub fn new() -> Result<One> {
        let mut fars = Order::new(|at| at << 8)?;
        fars.settle();
        let mut nears = room(256)?;
        nears.iter_mut().zip(0..).for_each(|(place, at)| *place = at);
        Ok(One {
            bytes: Order::new(|at| at << 8)?,
            fars,
            flags: Order::new(|at| at.wrapping_neg() << 8)?,
            nears,
            flag: 0,
            flags_left: 0,
            byte_place: 0x3500,
            far_place: 0,
            near_length: 0,
            far_length: 0,
            far_short: 0,
            longer: 0,
            bytes_run: 0,
            many_bytes: 0x80,
            many_fars: 0x80,
            limit: 0x2001,
            plain: false,
            repeats: 0,
            old: [usize::MAX; 4],
            next: 0,
            length: 0,
            distance: usize::MAX,
        })
    }
    pub fn open(&mut self, input: &mut Input, window: &Window) -> Result {
        (self.flag, self.plain, self.repeats) = (0, false, 0);
        if window.left() > 0 {
            self.more_flags(input);
        }
        self.flags_left = 8;
        Ok(())
    }
    fn more_flags(&mut self, input: &mut Input) {
        let at = EVEN[2].sign(input) as usize;
        if at < 256 {
            self.flag = u32::from(self.flags.take(at, 0xFF) >> 8);
        }
    }
    /// Следующий разряд «повтор или байт».
    fn flag(&mut self, input: &mut Input) -> bool {
        self.flags_left -= 1;
        if self.flags_left < 0 {
            self.more_flags(input);
            self.flags_left = 7;
        }
        self.flag <<= 1;
        self.flag & 0x100 != 0
    }
    fn copy(&mut self, window: &mut Window, count: usize, back: usize) {
        (self.length, self.distance) = (count, back);
        window.copy(count, back);
    }
    fn remember(&mut self, distance: usize) {
        self.old[self.next] = distance;
        self.next = self.next + 1 & 3;
    }
    fn near(&mut self, input: &mut Input, window: &mut Window) {
        self.bytes_run = 0;
        let mut field = input.look();
        if self.repeats == 2 {
            input.drop(1);
            if field >= 0x8000 {
                return self.copy(window, self.length, self.distance);
            }
            field <<= 1;
            self.repeats = 0;
        }
        let field = field >> 8;
        // Длина второго кода (в другой таблице — четвёртого) меняется.
        let (codes, changing) = if self.near_length < 37 { (&NEAR, 1) } else { (&NEAR_LONG, 3) };
        let size = |at: usize| if at == changing { self.longer + 3 } else { u32::from(codes[at].0) };
        let kind = (0..15).find(|&at| (field ^ u32::from(codes[at].1)) & !(0xFF >> size(at)) == 0).unwrap_or(14);
        input.drop(size(kind));
        match kind {
            9 => {
                self.repeats += 1;
                self.copy(window, self.length, self.distance);
            }
            14 => {
                self.repeats = 0;
                let count = LONG.sign(input) as usize + 5;
                let back = input.take(15) as usize | 0x8000;
                self.copy(window, count, back);
            }
            10..14 => {
                self.repeats = 0;
                let back = self.old[self.next.wrapping_sub(kind - 9) & 3];
                let mut count = SHORT.sign(input) as usize + 2;
                if count == 0x101 && kind == 10 {
                    self.longer ^= 1;
                    return;
                }
                count += usize::from(back > 256) + usize::from(back >= self.limit);
                self.remember(back);
                self.copy(window, count, back);
            }
            _ => {
                self.repeats = 0;
                self.near_length += kind as u32;
                self.near_length -= self.near_length >> 4;
                let at = EVEN[2].sign(input) as usize & 0xFF;
                let back = self.nears[at];
                if at != 0 {
                    self.nears.swap(at, at - 1);
                }
                self.remember(usize::from(back) + 1);
                self.copy(window, kind + 2, usize::from(back) + 1);
            }
        }
    }
    fn far(&mut self, input: &mut Input, window: &mut Window) {
        self.bytes_run = 0;
        self.many_fars += 16;
        if self.many_fars > 0xFF {
            self.many_fars = 0x90;
            self.many_bytes >>= 1;
        }
        let was = self.far_length;
        let mut count = if self.far_length >= 122 {
            LONG.sign(input)
        } else if self.far_length >= 64 {
            SHORT.sign(input)
        } else {
            let field = input.look();
            if field < 0x100 {
                input.drop(16);
                field
            } else {
                let zeros = field.leading_zeros() - 16;
                input.drop(zeros + 1);
                zeros
            }
        };
        self.far_length += count;
        self.far_length -= self.far_length >> 5;
        let table = match self.far_place {
            0x2900.. => 2,
            0x700.. => 1,
            _ => 0,
        };
        let place = EVEN[table].sign(input);
        self.far_place += place;
        self.far_place -= self.far_place >> 8;
        // В старшем байте — старшие разряды расстояния, остальные семь — в данных.
        let high = self.fars.take(place as usize & 0xFF, 0xFF) & 0xFF00;
        let back = (u32::from(high) | input.look() >> 8) as usize >> 1;
        input.drop(7);
        let short = self.far_short;
        if count != 1 && count != 4 {
            if count == 0 && back <= self.limit {
                self.far_short += 1;
                self.far_short -= self.far_short >> 8;
            } else {
                self.far_short = self.far_short.saturating_sub(1);
            }
        }
        count += 3 + u32::from(back >= self.limit) + if back <= 256 { 8 } else { 0 };
        self.limit = if short > 0xB0 || self.byte_place >= 0x2A00 && was < 0x40 { 0x7F00 } else { 0x2001 };
        self.remember(back);
        self.copy(window, count as usize, back);
    }
    fn byte(&mut self, input: &mut Input, window: &mut Window) {
        let field = input.look();
        let table = match self.byte_place {
            0x7600.. => 4,
            0x5E00.. => 3,
            0x3600.. => 2,
            0xE00.. => 1,
            _ => 0,
        };
        let mut place = EVEN[table].sign(input) & 0xFF;
        if self.plain {
            if place == 0 && field > 0xFFF {
                place = 0x100;
            }
            if place == 0 {
                if input.take(1) != 0 {
                    (self.bytes_run, self.plain) = (0, false);
                    return;
                }
                let count = if input.take(1) != 0 { 4 } else { 3 };
                let back = (EVEN[2].sign(input) << 5 | input.take(5)) as usize;
                // Это расстояние RAR не запоминает.
                return window.copy(count, back);
            }
            place -= 1;
        } else {
            if self.bytes_run >= 16 && self.flags_left == 0 {
                self.plain = true;
            }
            self.bytes_run += 1;
        }
        self.byte_place += place;
        self.byte_place -= self.byte_place >> 8;
        self.many_bytes += 16;
        if self.many_bytes > 0xFF {
            self.many_bytes = 0x90;
            self.many_fars >>= 1;
        }
        window.put((self.bytes.signs[place as usize & 0xFF] >> 8) as u8);
        self.bytes.take(place as usize & 0xFF, 0xA1);
    }
    pub fn run(&mut self, input: &mut Input, window: &mut Window, out: Out) -> Result<bool> {
        while window.left() > 0 {
            if window.full() {
                input.check()?;
                if !window.flush(out)? {
                    return Ok(false);
                }
            }
            if self.plain {
                self.byte(input, window);
                input.check()?;
                continue;
            }
            // «1» — то, что в последнее время бывает чаще, «01» — то, что реже, «00» — короткий повтор.
            let often = self.many_fars > self.many_bytes;
            if self.flag(input) {
                if often { self.far(input, window) } else { self.byte(input, window) }
            } else if self.flag(input) {
                // Счётчики за это время не менялись.
                if often { self.byte(input, window) } else { self.far(input, window) }
            } else {
                self.near(input, window);
                input.check()?;
            }
        }
        window.flush(out).map(|_| true)
    }
}
