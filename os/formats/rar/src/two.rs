//! Сжатие RAR 2: повторы, а для звука — угадывание следующего отсчёта по прошлым.
//!
//! UnRAR source code may be used in any software to handle RAR archives without limitations free of charge, but cannot be used to develop RAR
//! (WinRAR) compatible archiver and to re-create RAR compression algorithm, which is proprietary. Distribution of modified UnRAR source code in
//! separate form or as a part of other software is permitted, provided that full text of this paragraph, starting from "UnRAR source code" words,
//! is included in license, or in documentation if license is not available, and in source code comments of resulting package.
use crate::{
    bits::{Code, Input},
    three::{LENGTHS, NEAR, stretched},
    window::{Out, Window},
};
use os::{Error, Result, alloc::vec::Vec, codec::room};

const SIGNS: usize = 298;
const DISTANCES: usize = 48;
const AGAIN: usize = 28;
/// Знаков в наборе для звука: разность или конец таблиц.
const SOUND: usize = 257;

/// Расстояние и сколько к нему добавочных разрядов.
const FAR: [(u32, u8); DISTANCES] = {
    let (mut table, mut slot, mut from) = ([(0, 0); DISTANCES], 0, 0);
    while slot < DISTANCES {
        let bits = if slot < 4 {
            0
        } else if slot < 34 {
            slot / 2 - 1
        } else {
            16
        };
        table[slot] = (from, bits as u8);
        from += 1 << bits;
        slot += 1;
    }
    table
};

/// Один канал звука.
#[derive(Clone, Copy, Default)]
struct Channel {
    weights: [i32; 5],
    past: [i32; 4],
    change: i32,
    wrong: [u32; 11],
    count: u32,
    last: i32,
}

pub struct Two {
    /// Знаки, расстояния, длины при старом расстоянии и длины самих таблиц; за ними — по набору на канал звука.
    codes: Vec<Code>,
    table: Vec<u8>,
    ready: bool,
    /// Блок со звуком: сколько каналов и чей отсчёт следующий.
    sound: bool,
    channels: usize,
    channel: usize,
    change: i32,
    state: [Channel; 4],
    old: [usize; 4],
    next: usize,
    length: usize,
    distance: usize,
}
impl Two {
    pub fn new() -> Result<Two> {
        Ok(Two {
            codes: room(8)?,
            table: room(SOUND * 4)?,
            ready: false,
            sound: false,
            channels: 1,
            channel: 0,
            change: 0,
            state: [Channel::default(); 4],
            old: [usize::MAX; 4],
            next: 0,
            length: 0,
            distance: usize::MAX,
        })
    }
    pub fn open(&mut self, input: &mut Input) -> Result {
        if self.ready { Ok(()) } else { self.tables(input) }
    }
    fn tables(&mut self, input: &mut Input) -> Result {
        self.sound = input.take(1) != 0;
        if input.take(1) == 0 {
            self.table.fill(0);
        }
        if self.sound {
            self.channels = input.take(2) as usize + 1;
            if self.channel >= self.channels {
                self.channel = 0;
            }
        }
        let size = if self.sound { SOUND * self.channels } else { SIGNS + DISTANCES + AGAIN };
        let mut lengths = [0; 19];
        lengths.iter_mut().for_each(|length| *length = input.take(4) as u8);
        self.codes[3].set(&lengths);
        let mut at = 0;
        while at < size {
            input.check()?;
            let sign = self.codes[3].sign(input);
            let (many, length) = match sign {
                0..16 => (1, sign as u8 + self.table[at] & 15),
                16 if at == 0 => return Err(Error::BAD_VALUE),
                16 => (input.take(2) + 3, self.table[at - 1]),
                17 => (input.take(3) + 3, 0),
                _ => (input.take(7) + 11, 0),
            };
            let end = (at + many as usize).min(size);
            self.table[at..end].fill(length);
            at = end;
        }
        input.check()?;
        self.ready = true;
        if self.sound {
            for (code, lengths) in self.codes[4..].iter_mut().zip(self.table[..size].chunks(SOUND)) {
                code.set(lengths);
            }
        } else {
            self.codes[0].set(&self.table[..SIGNS]);
            self.codes[1].set(&self.table[SIGNS..SIGNS + DISTANCES]);
            self.codes[2].set(&self.table[SIGNS + DISTANCES..size]);
        }
        Ok(())
    }
    fn sample(&mut self, delta: u8) -> u8 {
        let state = &mut self.state[self.channel];
        state.count += 1;
        state.past = [state.change, state.change - state.past[0], state.past[1], state.past[2]];
        let sides = [state.past[0], state.past[1], state.past[2], state.past[3], self.change];
        let sum: i32 = sides.iter().zip(state.weights).map(|(side, weight)| side * weight).sum();
        let value = ((8 * state.last + sum >> 3) as u8).wrapping_sub(delta);
        let error = i32::from(delta as i8) << 3;
        state.wrong[0] = state.wrong[0].wrapping_add(error.unsigned_abs());
        for (at, side) in sides.iter().enumerate() {
            let pair = &mut state.wrong[at * 2 + 1..at * 2 + 3];
            pair[0] = pair[0].wrapping_add((error - side).unsigned_abs());
            pair[1] = pair[1].wrapping_add((error + side).unsigned_abs());
        }
        state.change = i32::from(value.wrapping_sub(state.last as u8) as i8);
        self.change = state.change;
        state.last = i32::from(value);
        // Каждые 32 отсчёта веса подправляют в ту сторону, где ошибка была меньше.
        if state.count & 31 == 0 {
            let least = (0..11).min_by_key(|&at| state.wrong[at]).unwrap_or(0);
            state.wrong = [0; 11];
            if least != 0 {
                let weight = &mut state.weights[(least - 1) / 2];
                match least & 1 {
                    1 if *weight >= -16 => *weight -= 1,
                    0 if *weight < 16 => *weight += 1,
                    _ => {}
                }
            }
        }
        value
    }
    pub fn run(&mut self, input: &mut Input, window: &mut Window, out: Out) -> Result<bool> {
        while window.left() > 0 {
            if window.full() {
                input.check()?;
                if !window.flush(out)? {
                    return Ok(false);
                }
            }
            if self.sound {
                let sign = self.codes[4 + self.channel].sign(input);
                if sign == 256 {
                    self.tables(input)?;
                    continue;
                }
                let value = self.sample(sign as u8);
                window.put(value);
                self.channel = if self.channel + 1 == self.channels { 0 } else { self.channel + 1 };
                continue;
            }
            let sign = self.codes[0].sign(input);
            match sign {
                0..256 => {
                    window.put(sign as u8);
                    continue;
                }
                256 => {
                    if self.length == 0 {
                        input.check()?;
                    }
                }
                257..261 => {
                    self.distance = self.old[self.next.wrapping_sub(sign as usize - 256) & 3];
                    let slot = self.codes[2].sign(input);
                    let far = [0x101, 0x2000, 0x4_0000].iter().filter(|&&far| self.distance >= far).count();
                    self.length = stretched(input, LENGTHS[slot as usize]) + 2 + far;
                }
                261..269 => {
                    self.distance = stretched(input, NEAR[sign as usize - 261]) + 1;
                    self.length = 2;
                }
                269 => {
                    self.tables(input)?;
                    continue;
                }
                _ => {
                    let length = stretched(input, LENGTHS[sign as usize - 270]) + 3;
                    let (from, bits) = FAR[self.codes[1].sign(input) as usize];
                    self.distance = from as usize + 1 + input.take(u32::from(bits)) as usize;
                    self.length = length + usize::from(self.distance >= 0x2000) + usize::from(self.distance >= 0x4_0000);
                }
            }
            self.old[self.next] = self.distance;
            self.next = self.next + 1 & 3;
            window.copy(self.length, self.distance);
        }
        // Таблицы для следующего файла непрерывного архива могут стоять уже здесь. А могут и не стоять: последний файл кончается раньше.
        if input.remains(5) {
            let (code, end) = if self.sound { (&self.codes[4 + self.channel], 256) } else { (&self.codes[0], 269) };
            if code.sign(input) == end {
                // Сам файл уже цел, а без этих таблиц не прочтётся следующий: он об этом и скажет.
                self.ready = self.tables(input).is_ok();
            }
        }
        window.flush(out).map(|_| true)
    }
}
