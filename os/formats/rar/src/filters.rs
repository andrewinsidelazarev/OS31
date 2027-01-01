//! Фильтры: перед сжатием архиватор переставляет байты так, чтобы они сжались лучше, а здесь они возвращаются на место.
//!
//! UnRAR source code may be used in any software to handle RAR archives without limitations free of charge, but cannot be used to develop RAR
//! (WinRAR) compatible archiver and to re-create RAR compression algorithm, which is proprietary. Distribution of modified UnRAR source code in
//! separate form or as a part of other software is permitted, provided that full text of this paragraph, starting from "UnRAR source code" words,
//! is included in license, or in documentation if license is not available, and in source code comments of resulting package.
use os::{Error, Result, alloc::vec::Vec, codec::room};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    /// Программа x86: адреса переходов E8 (и E9, если `true`) записаны от начала файла, а не от самого перехода. Второе — RAR 5: там адреса
    /// считают по кругу в 16 МБ.
    X86(bool, bool),
    Arm,
    Itanium,
    /// Разности соседних байтов, каналы лежат один за другим.
    Delta(u32),
    /// Картинка: ширина строки в байтах и где в точке красный.
    Rgb(u32, u32),
    /// Звук, столько каналов.
    Audio(u32),
    /// Оставить как есть: фильтр отменили, когда часть его данных уже собралась.
    Nothing,
    /// Такого не знаем.
    Unknown,
}
#[derive(Clone, Copy)]
pub struct Filter {
    pub kind: Kind,
    /// С какого байта потока и сколько их.
    pub start: u64,
    pub count: u32,
}

impl Kind {
    /// Вернуть байты на место. `at` — где они в файле.
    pub fn run(self, data: &mut Vec<u8>, at: u32) -> Result {
        match self {
            Kind::X86(jumps, round) => x86(data, at, jumps, round),
            Kind::Arm => arm(data, at),
            Kind::Itanium => itanium(data, at),
            Kind::Delta(channels) => {
                let mut whole = room(data.len())?;
                delta(data, &mut whole, channels as usize);
                *data = whole;
            }
            Kind::Rgb(width, red) => {
                let mut whole = room(data.len())?;
                if rgb(data, &mut whole, width, red as usize) {
                    *data = whole;
                }
            }
            Kind::Audio(channels) => {
                let mut whole = room(data.len())?;
                audio(data, &mut whole, channels as usize);
                *data = whole;
            }
            Kind::Nothing => {}
            Kind::Unknown => return Err(Error::NO_OPERATION),
        }
        Ok(())
    }
}

fn x86(data: &mut [u8], start: u32, jumps: bool, round: bool) {
    const SPACE: u32 = 0x100_0000;
    let mut at = 0;
    while at + 4 < data.len() {
        let code = data[at];
        at += 1;
        if code == 0xE8 || jumps && code == 0xE9 {
            let here = start.wrapping_add(at as u32);
            let here = if round { here % SPACE } else { here };
            let place: &mut [u8; 4] = (&mut data[at..at + 4]).try_into().unwrap_or_else(|_| unreachable!());
            let address = u32::from_le_bytes(*place);
            if address & 1 << 31 != 0 {
                if address.wrapping_add(here) & 1 << 31 == 0 {
                    *place = address.wrapping_add(SPACE).to_le_bytes();
                }
            } else if address < SPACE {
                *place = address.wrapping_sub(here).to_le_bytes();
            }
            at += 4;
        }
    }
}
fn arm(data: &mut [u8], start: u32) {
    for (at, code) in data.chunks_exact_mut(4).enumerate().filter(|(_, code)| code[3] == 0xEB) {
        let jump = u32::from_le_bytes([code[0], code[1], code[2], 0]).wrapping_sub(start.wrapping_add(at as u32 * 4) / 4);
        code[..3].copy_from_slice(&jump.to_le_bytes()[..3]);
    }
}
fn itanium(data: &mut [u8], start: u32) {
    const MASKS: [u8; 16] = [4, 4, 6, 6, 0, 0, 7, 7, 4, 4, 0, 0, 4, 4, 0, 0];
    if data.len() < 21 {
        return;
    }
    // Команда занимает 41 разряд, по три в шестнадцати байтах.
    let mut here = start >> 4;
    for at in (0..data.len() - 21).step_by(16) {
        let mask = (data[at] & 0x1F).checked_sub(0x10).map_or(0, |kind| MASKS[usize::from(kind)]);
        for slot in (0..3).filter(|slot| mask & 1 << slot != 0) {
            let place = slot * 41 + 5;
            let field = |data: &[u8], bit: usize| {
                let from = at + bit / 8;
                u32::from_le_bytes([data[from], data[from + 1], data[from + 2], data[from + 3]]) >> (bit % 8)
            };
            if field(data, place + 37) & 15 == 5 {
                let (bit, from) = (place + 13, at + (place + 13) / 8);
                let address = (field(data, bit) & 0xF_FFFF).wrapping_sub(here) & 0xF_FFFF;
                let old = u32::from_le_bytes([data[from], data[from + 1], data[from + 2], data[from + 3]]);
                let new = old & !(0xF_FFFF << (bit % 8)) | address << (bit % 8);
                data[from..from + 4].copy_from_slice(&new.to_le_bytes());
            }
        }
        here = here.wrapping_add(1);
    }
}
fn delta(data: &[u8], whole: &mut [u8], channels: usize) {
    let mut from = data.iter();
    for channel in 0..channels {
        let mut last = 0u8;
        for (place, &byte) in whole.iter_mut().skip(channel).step_by(channels).zip(&mut from) {
            last = last.wrapping_sub(byte);
            *place = last;
        }
    }
}
/// `false` — числа неверны, данные остаются как есть.
fn rgb(data: &[u8], whole: &mut [u8], width: u32, red: usize) -> bool {
    let width = width.wrapping_sub(3) as usize;
    if data.len() < 3 || width > data.len() || red > 2 {
        return false;
    }
    let mut from = data.iter();
    for channel in 0..3 {
        let mut last = 0u8;
        for at in (channel..data.len()).step_by(3) {
            let guess = if at >= width + 3 {
                // Над точкой и слева над ней. Берём ту из трёх соседних, которая ближе к «слева + сверху − угол».
                let (up, corner) = (whole[at - width], whole[at - width - 3]);
                let sum = i32::from(last) + i32::from(up) - i32::from(corner);
                let far = |near: u8| (sum - i32::from(near)).abs();
                if far(last) <= far(up) && far(last) <= far(corner) {
                    last
                } else if far(up) <= far(corner) {
                    up
                } else {
                    corner
                }
            } else {
                last
            };
            last = guess.wrapping_sub(*from.next().unwrap_or(&0));
            whole[at] = last;
        }
    }
    for at in (red..data.len() - 2).step_by(3) {
        let green = whole[at + 1];
        whole[at] = whole[at].wrapping_add(green);
        whole[at + 2] = whole[at + 2].wrapping_add(green);
    }
    true
}
fn audio(data: &[u8], whole: &mut [u8], channels: usize) {
    let mut from = data.iter();
    for channel in 0..channels {
        // Следующий отсчёт угадываем по трём прошлым разностям; веса каждые 32 отсчёта подправляем в ту сторону, где ошибка была меньше.
        let (mut last, mut change, mut wrong) = (0u8, 0i32, [0u32; 7]);
        let (mut past, mut weights) = ([0i32; 3], [0i32; 3]);
        for (count, place) in whole.iter_mut().skip(channel).step_by(channels).enumerate() {
            past = [change, change - past[0], past[1]];
            let sum: i32 = past.iter().zip(weights).map(|(past, weight)| past * weight).sum();
            let guess = (8 * i32::from(last) + sum >> 3) as u8;
            let byte = *from.next().unwrap_or(&0);
            *place = guess.wrapping_sub(byte);
            change = i32::from(place.wrapping_sub(last) as i8);
            last = *place;
            let error = i32::from(byte as i8) << 3;
            let sides = [0, -past[0], past[0], -past[1], past[1], -past[2], past[2]];
            wrong.iter_mut().zip(sides).for_each(|(wrong, side)| *wrong = wrong.wrapping_add((error + side).unsigned_abs()));
            if count & 31 == 0 {
                let least = (0..7).min_by_key(|&at| wrong[at]).unwrap_or(0);
                wrong = [0; 7];
                if least != 0 {
                    let weight = &mut weights[(least - 1) / 2];
                    match least & 1 {
                        1 if *weight >= -16 => *weight -= 1,
                        0 if *weight < 16 => *weight += 1,
                        _ => {}
                    }
                }
            }
        }
    }
}
