//! Сжатие RAR 3 и RAR 4 (в заголовках файлов — версия 2.9). Блок сжат или повторами, как в RAR 5, или моделью PPMd. Фильтры записаны
//! программами для маленькой придуманной машины, но программ этих всего шесть, и узнают их по контрольной сумме.
//!
//! UnRAR source code may be used in any software to handle RAR archives without limitations free of charge, but cannot be used to develop RAR
//! (WinRAR) compatible archiver and to re-create RAR compression algorithm, which is proprietary. Distribution of modified UnRAR source code in
//! separate form or as a part of other software is permitted, provided that full text of this paragraph, starting from "UnRAR source code" words,
//! is included in license, or in documentation if license is not available, and in source code comments of resulting package.
use crate::{
    bits::{Code, Input, long_lengths, short_lengths},
    crc::crc32,
    filters::Kind,
    ppmd::Model,
    window::{Out, Window},
};
use os::{
    Error, Result,
    alloc::{boxed::Box, vec::Vec},
    codec::{add, room},
};

const SIGNS: usize = 299;
const DISTANCES: usize = 60;
const LOW: usize = 17;
const AGAIN: usize = 28;
const TABLE: usize = SIGNS + DISTANCES + LOW + AGAIN;
/// Столько разных фильтров бывает в одном файле самое большее.
const PROGRAMS: usize = 8192;
/// Память машины фильтров: больше за один раз ей не дать.
const FILTERED: u32 = 0x4_0000;

/// Длина повтора и сколько к ней добавочных разрядов.
pub const LENGTHS: [(u8, u8); 28] = [
    (0, 0),
    (1, 0),
    (2, 0),
    (3, 0),
    (4, 0),
    (5, 0),
    (6, 0),
    (7, 0),
    (8, 1),
    (10, 1),
    (12, 1),
    (14, 1),
    (16, 2),
    (20, 2),
    (24, 2),
    (28, 2),
    (32, 3),
    (40, 3),
    (48, 3),
    (56, 3),
    (64, 4),
    (80, 4),
    (96, 4),
    (112, 4),
    (128, 5),
    (160, 5),
    (192, 5),
    (224, 5),
];
/// Близкие расстояния для повтора двух байтов.
pub const NEAR: [(u8, u8); 8] = [(0, 2), (4, 2), (8, 3), (16, 4), (32, 5), (64, 6), (128, 6), (192, 6)];
/// Расстояние и сколько к нему добавочных разрядов.
const FAR: [(u32, u8); DISTANCES] = {
    let many = [4, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 14, 0, 12];
    let (mut table, mut slot, mut bits, mut from) = ([(0, 0); DISTANCES], 0, 0, 0);
    while bits < many.len() {
        let mut left = many[bits];
        while left != 0 {
            table[slot] = (from, bits as u8);
            from += 1 << bits;
            slot += 1;
            left -= 1;
        }
        bits += 1;
    }
    table
};
/// Число по таблице: начало и добавочные разряды.
pub fn stretched(input: &mut Input, (from, bits): (u8, u8)) -> usize {
    usize::from(from) + input.take(u32::from(bits)) as usize
}

/// Программа фильтра.
#[derive(Clone, Copy)]
enum Program {
    X86(bool),
    Itanium,
    Delta,
    Rgb,
    Audio,
    Unknown,
}
impl Program {
    fn known(code: &[u8]) -> Program {
        match (code.len(), crc32(0, code)) {
            (53, 0xAD57_6887) => Program::X86(false),
            (57, 0x3CD7_E57E) => Program::X86(true),
            (120, 0x3769_893F) => Program::Itanium,
            (29, 0x0E06_077D) => Program::Delta,
            (149, 0x1C2C_5DC8) => Program::Rgb,
            (216, 0xBC85_E701) => Program::Audio,
            _ => Program::Unknown,
        }
    }
    /// Фильтр с этими числами в регистрах машины. `None` — такие не годятся, и данные остаются как есть.
    fn with(self, registers: [u32; 7]) -> Option<Kind> {
        let channels = registers[0];
        // Этим фильтрам нужно место и для данных, и для ответа.
        if registers[4] > FILTERED / 2 && matches!(self, Program::Delta | Program::Rgb | Program::Audio) {
            return None;
        }
        match self {
            Program::X86(jumps) => Some(Kind::X86(jumps, false)),
            Program::Itanium => Some(Kind::Itanium),
            Program::Delta => (1..=1024).contains(&channels).then_some(Kind::Delta(channels)),
            Program::Rgb => Some(Kind::Rgb(channels, registers[1])),
            Program::Audio => (1..=128).contains(&channels).then_some(Kind::Audio(channels)),
            Program::Unknown => Some(Kind::Unknown),
        }
    }
}

/// Описание фильтра лежит в данных отдельным куском, тоже по разрядам.
struct Bytes<'c> {
    code: &'c [u8],
    bit: usize,
}
impl Bytes<'_> {
    fn take(&mut self, count: usize) -> u32 {
        let mut value = 0;
        for bit in self.bit..self.bit + count {
            value = value << 1 | u32::from(self.code.get(bit / 8).map_or(0, |byte| byte >> (7 - bit % 8) & 1));
        }
        self.bit += count;
        value
    }
    fn number(&mut self) -> u32 {
        match self.take(2) {
            0 => self.take(4),
            1 => match self.take(8) {
                small @ 0..16 => 0xFFFF_FF00 | small << 4 | self.take(4),
                value => value,
            },
            2 => self.take(16),
            _ => self.take(32),
        }
    }
}

pub struct Three {
    /// Знаки, расстояния, младшие разряды расстояний, длины при старом расстоянии и длины самих таблиц.
    codes: Vec<Code>,
    /// Прежние длины: новые записаны разностью с ними.
    table: Vec<u8>,
    ready: bool,
    old: [usize; 4],
    length: usize,
    /// Младшие разряды расстояния повторяются: какие и сколько ещё раз.
    low: usize,
    low_left: u32,
    /// Блок сжат моделью.
    text: bool,
    model: Option<Box<Model>>,
    /// Байт, после которого в тексте идёт не буква, а команда.
    escape: u8,
    /// Программы фильтров этого потока и длина данных, с которой каждую звали в прошлый раз.
    programs: Vec<(Program, u32)>,
    program: usize,
}
impl Three {
    pub fn new() -> Result<Three> {
        Ok(Three {
            codes: room(5)?,
            table: room(TABLE)?,
            ready: false,
            old: [usize::MAX; 4],
            length: 0,
            low: 0,
            low_left: 0,
            text: false,
            model: None,
            escape: 2,
            programs: Vec::new(),
            program: 0,
        })
    }
    pub fn open(&mut self, input: &mut Input) -> Result {
        if self.ready { Ok(()) } else { self.tables(input) }
    }
    fn tables(&mut self, input: &mut Input) -> Result {
        input.align();
        if input.look() & 0x8000 != 0 {
            self.text = true;
            return self.model(input);
        }
        (self.text, self.low, self.low_left) = (false, 0, 0);
        if input.take(2) & 1 == 0 {
            self.table.fill(0);
        }
        let lengths = short_lengths(input);
        self.codes[4].set(&lengths);
        let mut table = [0; TABLE];
        long_lengths(input, &self.codes[4], &mut table, Some(&self.table))?;
        self.table.copy_from_slice(&table);
        let (signs, rest) = table.split_at(SIGNS);
        let (distances, rest) = rest.split_at(DISTANCES);
        let (low, again) = rest.split_at(LOW);
        for (code, lengths) in self.codes.iter_mut().zip([signs, distances, low, again]) {
            code.set(lengths);
        }
        self.ready = true;
        Ok(())
    }
    fn model(&mut self, input: &mut Input) -> Result {
        let flags = input.byte();
        let size = if flags & 0x20 != 0 { Some((u32::from(input.byte()) + 1) << 20) } else { None };
        if flags & 0x40 != 0 {
            self.escape = input.byte();
        }
        if let Some(size) = size {
            if self.model.as_ref().is_none_or(|model| model.size() != size) {
                self.model = None; // сначала отдать прежнюю память
                self.model = Some(Box::new(Model::new(size)?));
            }
        }
        let model = self.model.as_mut().ok_or(Error::BAD_VALUE)?;
        if size.is_some() {
            match u32::from(flags & 31) + 1 {
                1 => return Err(Error::BAD_VALUE),
                order @ 2..=16 => model.start(order)?,
                order => model.start(16 + (order - 16) * 3)?,
            }
        }
        model.open(input);
        Ok(())
    }
    /// Описание фильтра из `size` байтов уже прочитано в `code`.
    fn filter(&mut self, flags: u8, code: &[u8], window: &mut Window) -> Result {
        let mut code = Bytes { code, bit: 0 };
        if flags & 0x80 != 0 {
            self.program = match code.number() {
                0 => {
                    window.forget_filters();
                    self.programs.clear();
                    0
                }
                number => number as usize - 1,
            };
        }
        let at = self.program;
        if at > self.programs.len() || at > PROGRAMS {
            return Err(Error::BAD_VALUE);
        }
        let new = at == self.programs.len();
        let mut start = code.number();
        if flags & 0x40 != 0 {
            start = start.wrapping_add(258);
        }
        let mut count = self.programs.get(at).map_or(0, |(_, count)| *count);
        if flags & 0x20 != 0 {
            count = code.number();
        }
        let mut registers = [0; 7];
        registers[4] = count;
        if flags & 0x10 != 0 {
            let mask = code.take(7);
            for (at, register) in registers.iter_mut().enumerate() {
                // Разряды маски идут от старшего регистра к младшему.
                if mask & 1 << at != 0 {
                    *register = code.number();
                }
            }
        }
        if new {
            let size = code.number() as usize;
            if size == 0 || size >= 0x1_0000 || code.bit / 8 + size > code.code.len() {
                return Err(Error::BAD_VALUE);
            }
            let mut program = room::<u8>(size)?;
            program.iter_mut().for_each(|byte| *byte = code.take(8) as u8);
            add(&mut self.programs, (Program::known(&program), count))?;
        }
        self.programs[at].1 = count;
        // Длину данных может назвать и регистр, но у готовых программ она всегда та же.
        if count > FILTERED || registers[4] != count {
            return Err(Error::BAD_VALUE);
        }
        match self.programs[at].0.with(registers) {
            Some(kind) => window.filter(kind, start, count),
            None => Ok(()),
        }
    }
    /// Описание фильтра среди повторов.
    fn filter_here(&mut self, input: &mut Input, window: &mut Window) -> Result {
        let flags = input.byte();
        let size = match flags & 7 {
            6 => u32::from(input.byte()) + 7,
            7 => input.take(16),
            small => u32::from(small) + 1,
        };
        let mut code = room::<u8>(size as usize)?;
        code.iter_mut().for_each(|byte| *byte = input.byte());
        input.check()?;
        self.filter(flags, &code, window)
    }
    /// Описание фильтра среди текста: байты сжаты моделью, как и всё вокруг.
    fn filter_in_text(&mut self, input: &mut Input, window: &mut Window) -> Result {
        let model = self.model.as_mut().ok_or(Error::BAD_VALUE)?;
        let flags = model.next(input)?;
        let size = match flags & 7 {
            6 => u32::from(model.next(input)?) + 7,
            7 => u32::from(model.next(input)?) << 8 | u32::from(model.next(input)?),
            small => u32::from(small) + 1,
        };
        let mut code = room::<u8>(size as usize)?;
        for byte in &mut code {
            *byte = model.next(input)?;
        }
        self.filter(flags, &code, window)
    }
    /// Следующая буква текста. `true` — файл кончился.
    fn letter(&mut self, input: &mut Input, window: &mut Window) -> Result<bool> {
        let model = self.model.as_mut().ok_or(Error::BAD_VALUE)?;
        let letter = model.next(input)?;
        if letter != self.escape {
            window.put(letter);
            return Ok(false);
        }
        input.check()?;
        match model.next(input)? {
            0 => self.tables(input)?,
            2 => return Ok(true),
            3 => self.filter_in_text(input, window)?,
            4 => {
                let mut back = 0;
                for _ in 0..3 {
                    back = back << 8 | usize::from(model.next(input)?);
                }
                let count = usize::from(model.next(input)?) + 32;
                window.copy(count, back + 2);
            }
            5 => {
                let count = usize::from(model.next(input)?) + 4;
                window.copy(count, 1);
            }
            // Сам байт-команда встретился в тексте.
            _ => window.put(letter),
        }
        Ok(false)
    }
    fn distance(&mut self, input: &mut Input) -> usize {
        let slot = self.codes[1].sign(input);
        let (from, bits) = FAR[slot as usize];
        let mut distance = from as usize + 1;
        if slot <= 9 {
            return distance + input.take(u32::from(bits)) as usize;
        }
        if bits > 4 {
            distance += (input.take(u32::from(bits) - 4) as usize) << 4;
        }
        if self.low_left > 0 {
            self.low_left -= 1;
        } else {
            match self.codes[2].sign(input) {
                16 => self.low_left = 15,
                low => self.low = low as usize,
            }
        }
        distance + self.low
    }
    pub fn run(&mut self, input: &mut Input, window: &mut Window, out: Out) -> Result<bool> {
        loop {
            if window.full() {
                input.check()?;
                if !window.flush(out)? {
                    return Ok(false);
                }
            }
            if self.text {
                if self.letter(input, window)? {
                    return window.flush(out).map(|_| true);
                }
                continue;
            }
            let sign = self.codes[0].sign(input);
            match sign {
                0..256 => {
                    window.put(sign as u8);
                    continue;
                }
                256 => {
                    // Блок кончился. 1 — дальше новые таблицы, 01 — новый файл с новыми таблицами, 00 — новый файл с прежними.
                    input.check()?;
                    if input.take(1) == 0 {
                        self.ready = input.take(1) == 0;
                        return window.flush(out).map(|_| true);
                    }
                    self.ready = false;
                    self.tables(input)?;
                    continue;
                }
                257 => {
                    self.filter_here(input, window)?;
                    continue;
                }
                258 => {
                    if self.length == 0 {
                        input.check()?;
                        continue;
                    }
                }
                259..263 => {
                    self.old[..=sign as usize - 259].rotate_right(1);
                    let slot = self.codes[3].sign(input);
                    self.length = stretched(input, LENGTHS[slot as usize]) + 2;
                }
                263..271 => {
                    self.old.rotate_right(1);
                    self.old[0] = stretched(input, NEAR[sign as usize - 263]) + 1;
                    self.length = 2;
                }
                _ => {
                    let length = stretched(input, LENGTHS[sign as usize - 271]) + 3;
                    let distance = self.distance(input);
                    self.length = length + usize::from(distance >= 0x2000) + usize::from(distance >= 0x4_0000);
                    self.old.rotate_right(1);
                    self.old[0] = distance;
                }
            }
            window.copy(self.length, self.old[0]);
        }
    }
}
