//! Кадр AAC: он состоит из частей, и у каждой впереди номер её вида.
//!
//! Один канал, пара каналов, низкие частоты, чьи-то чужие данные, добавка… Звук — в каналах и парах. Верхние частоты HE-AAC лежат в добавке
//! сразу за каналом, к которому относятся: старый разборщик её пропустит и сыграет хотя бы нижние.
use crate::{
    bits::{Bits, pack},
    lines::{self, BLOCK, Channel, Shape, Tables, Voice, Windows},
    upper::{Shared, Upper},
};
use os::{
    Error, Result,
    alloc::{vec, vec::Vec},
};

/// Канал или пара каналов со всем, что помнится между кадрами.
struct Part {
    channels: Vec<Channel>,
    voices: Vec<Voice>,
    /// Верхние частоты HE-AAC, если они есть в файле.
    upper: Option<Upper>,
    /// Низкие частоты для отдельной колонки: в двух колонках их не играют — так принято.
    bass: bool,
}
impl Part {
    fn new(count: usize, bass: bool, upper: bool) -> Result<Part> {
        let upper = if upper && !bass { Some(Upper::new(count)?) } else { None };
        let mut part = Part { channels: Vec::new(), voices: Vec::new(), upper, bass };
        for _ in 0..count {
            part.channels.push(Channel::new()?);
            part.voices.push(Voice::new()?);
        }
        Ok(part)
    }
}

/// С какого числа начинается шум. Любое годится, но всегда одно: тогда одна и та же песня звучит до отсчёта одинаково.
const DICE: u32 = 0x1f2e_3d4c;

pub struct Decoder {
    tables: Tables,
    /// Появляется с первым звуком: чтобы только узнать о песне, эти таблицы не нужны.
    windows: Option<Windows>,
    parts: Vec<Part>,
    dice: u32,
    /// Номер частоты и всё для верхних частот, если их рисуем.
    rate: usize,
    raises: bool,
    shared: Option<Shared>,
    /// В кадре были верхние частоты.
    pub upper: bool,
    /// Звук каналов по очереди: как в файле и с верхними частотами.
    sound: Vec<f32>,
    whole: Vec<f32>,
    /// Байты кадра, разложенные по словам: так биты берутся быстрее.
    words: Vec<u32>,
}
impl Decoder {
    /// `rate` — номер частоты.
    pub fn new(rate: usize) -> Result<Decoder> {
        Ok(Decoder {
            tables: Tables::new(rate)?,
            windows: None,
            parts: Vec::new(),
            dice: DICE,
            rate,
            raises: false,
            shared: None,
            upper: false,
            sound: Vec::new(),
            whole: Vec::new(),
            words: Vec::new(),
        })
    }
    /// Начать играть с чистого листа. `raises` — рисовать верхние частоты HE-AAC: звук тогда вдвое подробнее. Ответ — сколько каналов будет
    /// отдавать [`Decoder::frame`]: один или два.
    pub fn begin(&mut self, raises: bool) -> usize {
        // Один канал с верхними частотами в любой миг может стать стерео.
        let channels = if raises || self.parts.iter().map(|part| part.channels.len()).sum::<usize>() > 1 { 2 } else { 1 };
        self.raises = raises;
        self.parts.clear();
        self.dice = DICE;
        channels
    }
    pub fn raises(&self) -> bool {
        self.raises
    }
    pub fn forget(&mut self) {
        self.dice = DICE;
        self.parts.iter_mut().flat_map(|part| &mut part.voices).for_each(Voice::forget);
        self.parts.iter_mut().filter_map(|part| part.upper.as_mut()).for_each(Upper::forget);
    }
    /// Разобрать кадр и добавить его звук в `out`: каналы через один. Больше двух каналов сводятся в два.
    pub fn frame(&mut self, bytes: &[u8], out: &mut Vec<f32>) -> Result {
        if self.raises && self.shared.is_none() {
            self.shared = Some(Shared::new()?);
        }
        self.read(bytes)?;
        self.mix(out)
    }
    /// Разобрать кадр, но не считать звук.
    pub fn read(&mut self, bytes: &[u8]) -> Result {
        let mut words = core::mem::take(&mut self.words);
        pack(bytes, &mut words);
        let done = self.parse(Bits::new(&words, bytes.len()));
        self.words = words;
        done
    }
    fn parse(&mut self, mut bits: Bits) -> Result {
        let mut count = 0;
        loop {
            match bits.take(3) {
                kind @ (0 | 1 | 3) => {
                    bits.take(4);
                    let channels = if kind == 1 { 2 } else { 1 };
                    if self.parts.get(count).is_none_or(|part| part.channels.len() != channels || part.bass != (kind == 3)) {
                        self.parts.truncate(count);
                        self.parts.push(Part::new(channels, kind == 3, self.shared.is_some())?);
                    }
                    self.part(&mut bits, count)?;
                    count += 1;
                }
                2 => return Err(Error::NO_OPERATION), // канал-добавка к другим каналам: на деле не встречается
                4 => {
                    // Чужие данные.
                    bits.take(4);
                    let align = bits.flag();
                    let mut size = bits.take(8) as usize;
                    size += if size == 255 { bits.take(8) as usize } else { 0 };
                    if align {
                        bits.align();
                    }
                    bits.at += size * 8;
                }
                5 => places(&mut bits),
                6 => {
                    let mut size = bits.take(4) as usize;
                    size += if size == 15 { bits.take(8) as usize - 1 } else { 0 };
                    let end = bits.at + size * 8;
                    // Верхние частоты канала, который был перед этим.
                    if size > 0 && matches!(bits.peek() >> 28, 13 | 14) {
                        self.upper = true;
                        let upper = self.parts[..count].last_mut().and_then(|part| part.upper.as_mut());
                        if let (Some(upper), Some(shared)) = (upper, &self.shared) {
                            upper.read(&mut bits, shared, self.rate - 3, end);
                        }
                    }
                    bits.at = end;
                }
                _ => break,
            }
            if bits.over() {
                return Err(Error::BAD_VALUE);
            }
        }
        if count == 0 {
            return Err(Error::BAD_VALUE);
        }
        self.parts.truncate(count);
        Ok(())
    }
    fn part(&mut self, bits: &mut Bits, number: usize) -> Result {
        let (tables, dice, part) = (&self.tables, &mut self.dice, &mut self.parts[number]);
        if let [left, right] = &mut part.channels[..] {
            let common = if bits.flag() {
                let shape = Shape::read(bits)?;
                let how = bits.take(2);
                let mix = if how == 0 || how == 3 { None } else { Some((lines::mixed(bits, &shape, how == 2), how == 2)) };
                Some((shape, mix))
            } else {
                None
            };
            let shape = common.as_ref().map(|(shape, _)| shape);
            left.read(bits, tables, shape, dice)?;
            right.read(bits, tables, shape, dice)?;
            if let Some((_, mix)) = common {
                let (mix, all) = mix.unwrap_or(([false; 128], false));
                lines::join(left, right, tables, &mix, all);
            }
        } else {
            part.channels[0].read(bits, tables, None, dice)?;
        }
        Ok(())
    }
    fn mix(&mut self, out: &mut Vec<f32>) -> Result {
        if self.windows.is_none() {
            self.windows = Some(Windows::new()?);
        }
        let Some(windows) = &mut self.windows else { return Ok(()) };
        let count: usize = self.parts.iter().map(|part| part.channels.len()).sum();
        self.sound.resize(count * BLOCK, 0.0);
        let mut sounds = self.sound.chunks_exact_mut(BLOCK);
        for part in &mut self.parts {
            for ((channel, voice), sound) in part.channels.iter_mut().zip(&mut part.voices).zip(&mut sounds) {
                channel.settle();
                windows.sound(channel, voice, sound);
            }
        }
        let (count, size) = if self.shared.is_some() { self.raise(count) } else { (count, BLOCK) };
        if count < 3 {
            match self.sound.split_at_checked(size) {
                Some((left, right)) if count == 2 => out.extend(left.iter().zip(right).flat_map(|(left, right)| [*left, *right])),
                _ => out.extend_from_slice(&self.sound),
            }
            return Ok(());
        }
        // Передние — как есть, центр и задние — тише, и всё вместе не громче единицы.
        const LESS: f32 = core::f32::consts::FRAC_1_SQRT_2;
        let (mut gains, mut pairs, mut sum) = (Vec::new(), 0, 0.0);
        for part in &self.parts {
            let by = if part.bass {
                0.0
            } else if part.channels.len() == 2 && pairs == 0 {
                1.0
            } else {
                LESS
            };
            pairs += usize::from(part.channels.len() == 2);
            gains.extend(if part.channels.len() == 2 { vec![(by, 0.0), (0.0, by)] } else { vec![(by, by)] });
            sum += by;
        }
        out.extend((0..size).flat_map(|at| {
            let (mut left, mut right) = (0.0, 0.0);
            for (number, (to_left, to_right)) in gains.iter().enumerate() {
                let one = self.sound[number * size + at];
                (left, right) = (left + one * to_left, right + one * to_right);
            }
            [left / sum, right / sum]
        }));
        Ok(())
    }
}
impl Decoder {
    /// Дорисовать верхние частоты. Ответ — сколько стало каналов и отсчётов в каждом.
    fn raise(&mut self, count: usize) -> (usize, usize) {
        let Some(shared) = &mut self.shared else { return (count, BLOCK) };
        let wide = if count == 1 { 2 } else { count };
        let mut whole = core::mem::take(&mut self.whole);
        whole.resize(wide * 2 * BLOCK, 0.0);
        let mut at = 0;
        for part in &mut self.parts {
            let channels = part.channels.len();
            if let Some(upper) = &mut part.upper {
                let to = if count == 1 { wide } else { at + channels };
                upper.raise(shared, &self.sound[at * BLOCK..(at + channels) * BLOCK], &mut whole[at * 2 * BLOCK..to * 2 * BLOCK]);
            } else {
                whole[at * 2 * BLOCK..(at + channels) * 2 * BLOCK].fill(0.0);
            }
            at += channels;
        }
        self.whole = core::mem::replace(&mut self.sound, whole);
        (wide, 2 * BLOCK)
    }
}
/// Где стоят колонки: описание необычного расположения. Каналы и так идут по порядку, поэтому только пропускаем его.
fn places(bits: &mut Bits) {
    bits.take(4 + 2 + 4);
    let counts = [4, 4, 4, 2, 3, 4].map(|size| bits.take(size) as usize);
    for size in [4, 4, 3] {
        if bits.flag() {
            bits.take(size);
        }
    }
    // Передние, боковые и задние — с пометкой «это пара»; остальные — без неё или тоже с одним лишним битом.
    bits.at += (counts[0] + counts[1] + counts[2] + counts[5]) * 5 + (counts[3] + counts[4]) * 4;
    bits.align();
    let note = bits.take(8) as usize;
    bits.at += note * 8;
}
