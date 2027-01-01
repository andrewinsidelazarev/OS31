//! ALAC — звук Apple без потерь: что внутри его кадра. Здесь из байтов кадра получаются ровно те отсчёты, какие были в записи.
//!
//! Устроен он просто. Следующий отсчёт УГАДЫВАЕМ по нескольким прошлым и храним только ошибку догадки: она маленькая, и
//! битов на неё идёт меньше, чем на сам отсчёт.
//!   ДОГАДКА — сумма прошлых отсчётов, каждый со своим весом. Веса лежат в начале кадра, а дальше после каждого отсчёта
//!   чуть подправляются: разборщик делает это так же, как делал кодер, поэтому их веса всегда одинаковы.
//!   ОШИБКИ записаны кодом Райса: сначала единицы — сколько раз по `2^k - 1`, — потом остаток из `k` битов. Число `k`
//!   нигде не записано: оба, кодер и разборщик, выводят его из того, как велики были последние ошибки.
//!   СТЕРЕО: каналы похожи, поэтому вместо левого и правого часто лежат смесь и разность.
//!   МЛАДШИЕ БАЙТЫ звука на 24 бита — почти чистый шум, угадывать его бесполезно: их кладут отдельно, как есть.
//!
//! Порядок счёта — по открытому описанию Apple (Apache 2.0); с ним звук совпадает до последнего бита.
use crate::bits::Bits;
use os::{Error, Result, alloc::vec::Vec, codec::room};

/// Описание кодера из файла.
#[derive(Clone, Copy)]
pub struct Config {
    /// Отсчётов на канал в целом кадре. Последний в песне бывает короче.
    pub block: usize,
    pub bits: u32,
    pub channels: usize,
    pub rate: u32,
    /// Чем кодер Райса начинает, как быстро привыкает и какое `k` у него самое большое.
    start: u32,
    speed: u32,
    most: u32,
}
impl Config {
    pub fn read(bytes: &[u8]) -> Result<Config> {
        let [a, b, c, d, _, bits, speed, start, most, channels, ..] = *bytes else { return Err(Error::BAD_VALUE) };
        let rate = bytes.get(20..24).map_or(0, |four| u32::from_be_bytes([four[0], four[1], four[2], four[3]]));
        let block = u32::from_be_bytes([a, b, c, d]) as usize;
        let config = Config { block, bits: bits.into(), channels: channels.into(), rate, start: start.into(), speed: speed.into(), most: most.into() };
        let good = (1..=1 << 16).contains(&block)
            && matches!(bits, 16 | 20 | 24 | 32)
            && (1..=8).contains(&channels)
            && most <= 20 // ноль — у файлов, где все отсчёты лежат как есть
            && (4000..=192_000).contains(&rate);
        if good { Ok(config) } else { Err(Error::NO_OPERATION) }
    }
}

/// Из каких частей состоит кадр.
const ONE: u32 = 0; // один канал
const PAIR: u32 = 1; // два канала вместе
const LOW: u32 = 3; // канал низких частот: устроен как обычный
const DATA: u32 = 4; // чужие данные
const FILL: u32 = 6; // пустое место
const END: u32 = 7;

/// Догадка одного канала: на сколько битов вправо сдвинуть сумму, вид и веса.
struct Guess {
    shift: u32,
    twice: bool,
    weights: [i32; 32],
    count: usize,
    /// Во сколько раз быстрее обычного привыкает код Райса, в четвертях.
    speed: u32,
}

pub struct Decoder {
    pub config: Config,
    /// Отсчёты последнего кадра, по каналам: каждому — место на целый кадр.
    sound: Vec<i32>,
}
impl Decoder {
    pub fn new(config: Config) -> Result<Decoder> {
        Ok(Decoder { config, sound: room(config.block * config.channels)? })
    }
    /// Отсчёты канала — числа из `config.bits` битов.
    pub fn channel(&self, number: usize) -> &[i32] {
        &self.sound[number * self.config.block..][..self.config.block]
    }
    /// Вместо кадра — тишина.
    pub fn quiet(&mut self) {
        self.sound.fill(0);
    }
    /// Разобрать кадр. Ответ — сколько в нём отсчётов на канал.
    pub fn read(&mut self, bits: &mut Bits) -> Result<usize> {
        let mut channel = 0;
        let mut size = self.config.block;
        while channel < self.config.channels {
            if bits.over() {
                return Err(Error::BAD_VALUE);
            }
            match bits.take(3) {
                ONE | LOW => {
                    size = self.part(bits, channel, 1)?;
                    channel += 1;
                }
                PAIR if channel + 2 <= self.config.channels => {
                    size = self.part(bits, channel, 2)?;
                    channel += 2;
                }
                DATA => {
                    bits.take(4);
                    let whole = bits.flag();
                    let mut size = bits.take(8);
                    if size == 255 {
                        size += bits.take(8);
                    }
                    if whole {
                        bits.align();
                    }
                    bits.at += size as usize * 8;
                }
                FILL => {
                    let mut size = bits.take(4);
                    if size == 15 {
                        size += bits.take(8).wrapping_sub(1);
                    }
                    bits.at += size as usize * 8;
                }
                END => break,
                _ => return Err(Error::BAD_VALUE),
            }
        }
        if bits.over() || channel == 0 {
            return Err(Error::BAD_VALUE);
        }
        self.sound[channel * self.config.block..].fill(0); // каналов в кадре меньше, чем обещано
        Ok(size)
    }
    /// Один канал или пара: заголовок, веса, младшие байты, ошибки. Ответ — сколько в них отсчётов.
    fn part(&mut self, bits: &mut Bits, first: usize, count: usize) -> Result<usize> {
        let Config { block, bits: wide, start, speed, most, .. } = self.config;
        bits.take(4 + 12); // номер части и место про запас
        let short = bits.flag();
        let low = bits.take(2) * 8; // столько младших битов лежит отдельно
        let plain = bits.flag();
        let size = if short { bits.take(32) as usize } else { block };
        if size == 0 || size > block {
            return Err(Error::BAD_VALUE);
        }
        let (left, right) = self.sound[first * block..][..count * block].split_at_mut(block);
        let (left, right) = (&mut left[..size], if count == 2 { &mut right[..size] } else { &mut [] });
        if plain {
            // Угадать не вышло — чистый шум: отсчёты лежат как есть.
            for at in 0..size {
                left[at] = signed(bits, wide);
                if count == 2 {
                    right[at] = signed(bits, wide);
                }
            }
            return Ok(size);
        }
        // У разности на бит больше, чем у самих каналов.
        let width = (wide + count as u32 - 1).checked_sub(low).filter(|width| (1..=32).contains(width) && most > 0).ok_or(Error::BAD_VALUE)?;
        let (mix_shift, mix) = (bits.take(8), bits.take(8) as u8 as i8);
        let mut guesses = [Guess::read(bits), if count == 2 { Guess::read(bits) } else { Guess::none() }];
        let tails = bits.at; // младшие байты всех отсчётов: к ним вернёмся в конце
        bits.at += low as usize * size * count;
        for (guess, sound) in guesses.iter_mut().zip([&mut *left, &mut *right]).take(count) {
            errors(bits, sound, width, start, speed * guess.speed / 4, most);
            if bits.over() {
                return Err(Error::BAD_VALUE);
            }
            guess.apply(sound, 32 - width);
        }
        if count == 2 && mix != 0 {
            let (mix, shift) = (i32::from(mix), mix_shift.min(31));
            for (left, right) in left.iter_mut().zip(&mut *right) {
                let one = left.wrapping_add(*right).wrapping_sub(mix.wrapping_mul(*right) >> shift);
                (*left, *right) = (one, one.wrapping_sub(*right));
            }
        }
        if low > 0 {
            let after = core::mem::replace(&mut bits.at, tails);
            for at in 0..size {
                left[at] = left[at] << low | bits.take(low) as i32;
                if count == 2 {
                    right[at] = right[at] << low | bits.take(low) as i32;
                }
            }
            bits.at = after;
        }
        Ok(size)
    }
}
/// Число со знаком из стольких битов.
#[inline(always)]
fn signed(bits: &mut Bits, count: u32) -> i32 {
    let up = 32 - count;
    ((bits.take(count) << up) as i32) >> up
}

impl Guess {
    fn none() -> Guess {
        Guess { shift: 0, twice: false, weights: [0; 32], count: 0, speed: 4 }
    }
    fn read(bits: &mut Bits) -> Guess {
        let mut guess = Guess::none();
        guess.twice = bits.take(4) != 0;
        guess.shift = bits.take(4);
        guess.speed = bits.take(3);
        guess.count = bits.take(5) as usize;
        // В файле первым идёт вес самого свежего отсчёта, а нам удобнее от старых к свежим.
        for at in (0..guess.count).rev() {
            guess.weights[at] = signed(bits, 16);
        }
        guess
    }
    /// Превратить ошибки в отсчёты. `up` — сколько старших битов числа лишние.
    fn apply(&mut self, sound: &mut [i32], up: u32) {
        /// Все веса заняты под знак «просто складывай ошибки».
        const SUM: usize = 31;
        if self.twice {
            add_up(sound, up);
        }
        let weights = &mut self.weights[..self.count];
        match self.count {
            0 => {}
            SUM => add_up(sound, up),
            // Кодеры почти всегда берут четыре веса или восемь: когда их число известно заранее, круг разворачивается целиком.
            4 => predict(sound, weights.first_chunk_mut::<4>().unwrap(), up, self.shift),
            8 => predict(sound, weights.first_chunk_mut::<8>().unwrap(), up, self.shift),
            _ => predict(sound, weights, up, self.shift),
        }
    }
}
/// Каждый отсчёт — прошлый плюс ошибка.
fn add_up(sound: &mut [i32], up: u32) {
    let mut last = 0i32;
    for value in sound {
        last = last.wrapping_add(*value) << up >> up;
        *value = last;
    }
}
/// Догадка по весам. Считаем не с самими отсчётами, а с их разностью от самого старого из видных: так числа меньше.
#[inline(always)]
fn predict<W: AsMut<[i32]> + ?Sized>(sound: &mut [i32], weights: &mut W, up: u32, shift: u32) {
    let weights = weights.as_mut();
    let count = weights.len();
    // Пока прошлых отсчётов мало — складываем ошибки.
    let first = sound.len().min(count + 1);
    add_up(&mut sound[..first], up);
    let half = if shift > 0 { 1 << (shift - 1) } else { 0 };
    for at in first..sound.len() {
        let (past, next) = sound.split_at_mut(at);
        let [oldest, recent @ ..] = &past[at - count - 1..] else { return };
        let recent = &recent[..count];
        let mut sum = 0i32;
        for (weight, value) in weights.iter().zip(recent) {
            sum = sum.wrapping_add(weight.wrapping_mul(value.wrapping_sub(*oldest)));
        }
        let mut error = next[0];
        next[0] = error.wrapping_add(*oldest).wrapping_add(sum.wrapping_add(half) >> shift) << up >> up;
        // Промахнулись — подвинуть веса на единицу туда, где ошибка была бы меньше, начиная со старых. Как только подвинули достаточно,
        // остальные не трогаем.
        let side = error.signum();
        if side == 0 {
            continue;
        }
        for (place, (weight, value)) in weights.iter_mut().zip(recent).enumerate() {
            let away = oldest.wrapping_sub(*value);
            let sign = away.signum() * side;
            *weight = i32::from((*weight - sign) as i16);
            error = error.wrapping_sub((place as i32 + 1).wrapping_mul(away.wrapping_mul(sign) >> shift));
            if error.wrapping_mul(side) <= 0 {
                break;
            }
        }
    }
}

/// Единиц подряд больше не бывает: дальше число лежит как есть.
const ONES: u32 = 9;
/// Одно число кода Райса: столько раз по `whole`, сколько единиц, и остаток из `k` битов. `width` — битов в числе, которое лежит как есть.
#[inline(always)]
fn code(bits: &mut Bits, k: u32, whole: u32, width: u32) -> u32 {
    let next = bits.peek();
    let ones = next.leading_ones();
    if ones >= ONES {
        bits.at += ONES as usize;
        return bits.take(width);
    }
    bits.at += ones as usize + 1;
    if k == 1 {
        return ones;
    }
    // Остаток «ноль» и «один» записан на бит короче: они встречаются чаще других.
    let rest = next << (ones + 1) >> (32 - k);
    if rest >= 2 {
        bits.at += k as usize;
        ones * whole + rest - 1
    } else {
        bits.at += k as usize - 1;
        ones * whole
    }
}
/// Прочитать ошибки догадок. `mean` — средняя величина последних, умноженная на 512: по ней и выбирается `k`.
fn errors(bits: &mut Bits, out: &mut [i32], width: u32, start: u32, speed: u32, most: u32) {
    const UNIT: u32 = 9;
    const LARGE: u32 = 0xFFFF;
    let mut mean = start;
    let mut skipped = 0; // после череды нулей ноль уже невозможен, и число пишут на единицу меньше
    let mut at = 0;
    while at < out.len() {
        let k = (31 - ((mean >> UNIT) + 3).leading_zeros()).min(most);
        let value = code(bits, k, (1 << k) - 1, width);
        let folded = value.wrapping_add(skipped);
        // Знак — в младшем бите: 0, -1, 1, -2, 2…
        out[at] = (folded.wrapping_add(1) >> 1) as i32 * if folded & 1 != 0 { -1 } else { 1 };
        at += 1;
        mean = speed.wrapping_mul(folded).wrapping_add(mean).wrapping_sub(speed.wrapping_mul(mean) >> UNIT);
        if value > LARGE {
            mean = LARGE;
        }
        skipped = 0;
        if mean < 128 && at < out.len() {
            // Почти тишина: дальше записано, сколько нулей подряд.
            let k = mean.leading_zeros() - 24 + ((mean + 16) >> 6);
            let count = code(bits, k, (1 << k.min(most)) - 1, 16);
            let end = out.len().min(at + count as usize);
            out[at..end].fill(0);
            at = end;
            skipped = u32::from(count < LARGE);
            mean = 0;
            if bits.over() {
                return;
            }
        }
    }
}
