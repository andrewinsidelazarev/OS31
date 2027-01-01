//! Общее для разборщиков: числа из байтов, названия и отсчёты записей.
//!
//! Отсчёты лежат в файле по-разному: со знаком и без; разностями (насколько отсчёт отличается от прежнего — такие числа меньше и лучше
//! сжимаются); по четыре бита; сжатые программой Impulse Tracker. В памяти они у нас всегда одинаковы.
use crate::song::{Data, SPARE, Sample};
use os::{
    Error, Result,
    alloc::{string::String, vec::Vec},
    codec::{Source, room},
};

pub fn little16(bytes: &[u8]) -> i32 {
    i32::from(u16::from_le_bytes([bytes[0], bytes[1]]))
}
pub fn big16(bytes: &[u8]) -> i32 {
    i32::from(u16::from_be_bytes([bytes[0], bytes[1]]))
}
pub fn little32(bytes: &[u8]) -> u32 {
    u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}
/// Размер из файла: больше четверти гигабайта — испорченное число.
pub fn length(bytes: &[u8]) -> Result<i32> {
    let size = little32(bytes);
    if size <= 1 << 28 { Ok(size as i32) } else { Err(Error::BAD_VALUE) }
}
/// Название: до первого нуля. Кодировку никто не подписывал — угадываем.
pub fn title(bytes: &[u8]) -> String {
    crate::tags::unknown(bytes.split(|&byte| byte == 0).next().unwrap_or(&[]))
}
/// То же, но нули в начале и середине — это пробелы (так пишет Impulse Tracker).
pub fn title_with_gaps(bytes: &[u8]) -> String {
    let text: Vec<u8> = bytes.iter().map(|&byte| if byte == 0 { b' ' } else { byte }).collect();
    crate::tags::unknown(text.trim_ascii())
}

/// Как записаны отсчёты.
#[derive(Clone, Copy, PartialEq)]
pub enum How {
    Signed,
    Unsigned,
    /// Разностями.
    Steps,
    /// По четыре бита: шестнадцать шагов — в начале записи (ModPlug).
    Four,
    /// Сжато программой Impulse Tracker; `twice` — ещё и разностями (версия 2.15).
    Packed {
        twice: bool,
        unsigned: bool,
    },
}

/// Сколько от записей оставить в памяти.
#[derive(Clone, Copy, PartialEq)]
pub enum Keep {
    /// Ничего: песню не играют, а только спрашивают о ней.
    Nothing,
    /// По восемь битов на отсчёт: песня огромная, и целиком ей в свободной памяти тесно.
    Eight,
    All,
}

/// Прочитать отсчёты с этого места файла. `wide` — в файле их по шестнадцать битов.
pub fn sample(source: &mut Source, sample: &mut Sample, wide: bool, how: How, keep: Keep) -> Result {
    if sample.length <= 0 {
        return Ok(());
    }
    let left = source.size().saturating_sub(source.at());
    if keep == Keep::Nothing || left == 0 {
        let frame = if sample.stereo { 2 } else { 1 } * if wide { 2 } else { 1 };
        let size = match how {
            How::Four => 16 + (sample.length as u64).div_ceil(2),
            _ => sample.length as u64 * frame,
        };
        source.skip(size.min(left));
        return Ok(());
    }
    take_room(sample, left, wide, how, keep)?;
    load(source, sample, wide, how);
    Ok(())
}

/// Где в файле лежат отсчёты записи и как они записаны.
pub struct Body {
    /// Чьи они: номер записи в песне.
    pub sample: usize,
    pub place: u64,
    pub wide: bool,
    pub how: How,
}
/// Прочитать отсчёты всех записей сразу — для форматов, где заголовки записей лежат отдельно от звука.
///
/// Берём их В ТОМ ПОРЯДКЕ, В КАКОМ ОНИ ЛЕЖАТ В ФАЙЛЕ. Раньше после каждого звука модуль возвращался за заголовком следующего, и всё, что
/// уже было прочитано наперёд, приходилось читать с диска ещё раз: песня в четыре мегабайта открывалась на четверть дольше.
///
/// И память под все записи берём ДО ЧТЕНИЯ: не хватает на шестнадцать битов — узнаём об этом сразу, а не прочитав половину файла.
pub fn samples(source: &mut Source, samples: &mut [Sample], mut bodies: Vec<Body>, keep: Keep) -> Result {
    let size = source.size();
    bodies.retain(|body| samples[body.sample].length > 0 && body.place < size);
    if keep == Keep::Nothing {
        return Ok(());
    }
    bodies.sort_unstable_by_key(|body| body.place);
    let take =
        |samples: &mut [Sample], keep| bodies.iter().try_for_each(|body| take_room(&mut samples[body.sample], size - body.place, body.wide, body.how, keep));
    match take(samples, keep) {
        Err(Error::NO_MEMORY) if keep == Keep::All => {
            samples.iter_mut().for_each(|sample| sample.data = Data::Nothing);
            take(samples, Keep::Eight)?;
        }
        other => other?,
    }
    for body in &bodies {
        source.seek(body.place);
        load(source, &mut samples[body.sample], body.wide, body.how);
    }
    Ok(())
}

/// Взять память под отсчёты записи. `left` — сколько байтов в файле от её начала до конца.
fn take_room(sample: &mut Sample, left: u64, wide: bool, how: How, keep: Keep) -> Result {
    let channels = if sample.stereo { 2 } else { 1 };
    let frame = channels * if wide { 2 } else { 1 };
    // Файл оборван: играем то, что есть. Сжатая запись не длиннее, чем по отсчёту на бит.
    let most = match how {
        How::Four => left.saturating_sub(16) * 2,
        How::Packed { .. } => left * 8 / channels as u64,
        _ => left / frame as u64,
    };
    sample.length = (sample.length as u64).min(most) as i32;
    let frames = sample.length as usize;
    if frames != 0 {
        let size = (frames + SPARE) * channels;
        sample.data = if wide && keep == Keep::All { Data::Sixteen(room(size)?) } else { Data::Eight(room(size)?) };
    }
    Ok(())
}
/// Прочитать отсчёты в память, которую взял [`take_room`].
fn load(source: &mut Source, sample: &mut Sample, wide: bool, how: How) {
    let (frames, channels) = (sample.length as usize, if sample.stereo { 2 } else { 1 });
    match &mut sample.data {
        Data::Nothing => {}
        Data::Sixteen(data) => {
            fill(source, frames, channels, wide, how, |at, value| data[at] = value as i16);
            spare(data, frames * channels, channels);
        }
        Data::Eight(data) => {
            fill(source, frames, channels, wide, how, |at, value| data[at] = if wide { value >> 8 } else { value } as i8);
            spare(data, frames * channels, channels);
        }
    }
}
/// За концом записи повторяем последний кадр: мешатель заглядывает вперёд.
fn spare<P: Copy>(data: &mut [P], end: usize, channels: usize) {
    for at in end..data.len() {
        data[at] = data[at - channels];
    }
}
/// Разобрать отсчёты: `put` получает место и число. Стороны стерео в файле лежат одна за другой, а в памяти — через одну.
fn fill(source: &mut Source, frames: usize, channels: usize, wide: bool, how: How, mut put: impl FnMut(usize, i32)) {
    let flip = |value: i32, unsigned: bool| {
        if !unsigned {
            value
        } else if wide {
            value ^ 0x8000
        } else {
            value ^ 0x80
        }
    };
    for side in 0..channels {
        match how {
            How::Packed { twice, unsigned } => unpack(source, frames, wide, twice, |at, value| put(at * channels + side, flip(value, unsigned))),
            How::Four => {
                let (mut table, mut sum) = ([0; 16], 0i32);
                source.read(&mut table);
                for at in (0..frames).step_by(2) {
                    let byte = source.get().unwrap_or(0);
                    for (i, step) in [byte & 15, byte >> 4].into_iter().enumerate().take(frames - at) {
                        sum += i32::from(table[usize::from(step)] as i8);
                        put(at + i, sum);
                    }
                }
            }
            _ => {
                let (mut part, mut at, mut sum) = ([0; 2048], 0, 0i32);
                let one = if wide { 2 } else { 1 };
                while at < frames {
                    let count = (frames - at).min(part.len() / one);
                    let got = source.read(&mut part[..count * one]);
                    part[got..].fill(0);
                    for bytes in part[..count * one].chunks_exact(one) {
                        let value = if wide { little16(bytes) } else { i32::from(bytes[0]) };
                        let value = if how == How::Steps {
                            sum = sum.wrapping_add(value);
                            sum
                        } else {
                            flip(value, how == How::Unsigned)
                        };
                        put(at * channels + side, value);
                        at += 1;
                    }
                }
            }
        }
    }
}

/// Биты блока, начиная с младшего.
struct Bits {
    block: Vec<u8>,
    at: usize,
    bits: u64,
    have: u32,
}
impl Bits {
    fn take(&mut self, count: u32) -> Option<u32> {
        while self.have < count {
            self.bits |= u64::from(*self.block.get(self.at)?) << self.have;
            (self.at, self.have) = (self.at + 1, self.have + 8);
        }
        let value = self.bits & ((1 << count) - 1);
        (self.bits, self.have) = (self.bits >> count, self.have - count);
        Some(value as u32)
    }
}
/// СЖАТИЕ IMPULSE TRACKER. Отсчёт записан разностью с прежним и занимает столько битов, сколько хватает сейчас. Сменить их число велит
/// особое значение, которое для разности не годится: при узкой записи — самое маленькое отрицательное, при широкой — одно из восьми
/// (или шестнадцати) в середине. Блок — 32 килобайта звука; каждый начинается заново с самой широкой записи.
fn unpack(source: &mut Source, frames: usize, wide: bool, twice: bool, mut put: impl FnMut(usize, i32)) {
    let (full, size, digits) = if wide { (17, 0x4000, 4) } else { (9, 0x8000, 3) };
    let narrow = |value: i32| if wide { i32::from(value as i16) } else { i32::from(value as i8) };
    let mut done = 0;
    while done < frames {
        let mut head = [0; 2];
        if source.read(&mut head) < 2 {
            return;
        }
        let mut block = Vec::new();
        if block.try_reserve_exact(little16(&head) as usize).is_err() {
            return;
        }
        block.resize(little16(&head) as usize, 0);
        source.read(&mut block);
        let mut bits = Bits { block, at: 0, bits: 0, have: 0 };
        let (mut width, mut value, mut sum) = (full, 0, 0);
        let end = (done + size).min(frames);
        while done < end {
            if width == 0 || width > 31 {
                return;
            }
            let Some(taken) = bits.take(width) else { return };
            // Новая ширина: нынешнюю называть незачем, поэтому числа после неё сдвинуты на одно.
            let other = |new: u32, width: u32| if new < width { new } else { new + 1 & 0xFF };
            if width < 7 {
                if taken == 1 << (width - 1) {
                    let Some(new) = bits.take(digits) else { return };
                    width = other(new + 1, width);
                    continue;
                }
            } else if width < full {
                let edge = ((1 << (full - 1)) - 1 >> (full - width)) + (1 << (digits - 1));
                let least = edge - (1 << digits);
                if taken > least && taken <= edge {
                    width = other(taken - least, width);
                    continue;
                }
            } else if width > full {
                done += 1;
                continue;
            } else if taken >= 1 << (full - 1) {
                width = taken + 1 & 0xFF;
                continue;
            }
            let shift = 32 - width.min(full - 1);
            value = narrow(value + ((taken << shift) as i32 >> shift));
            sum = narrow(sum + value);
            put(done, if twice { sum } else { value });
            done += 1;
        }
    }
}
