//! SBC — сжатие звука, которое понимают все наушники, колонки и телефоны с Bluetooth (спецификация A2DP, приложение B).
//!
//! Звук делится на полосы частот, их восемь или четыре. В каждой полосе за один кадр (это 128 отсчётов, 3 мс) находят самое громкое место —
//! масштаб — и записывают отсчёты полосы долями этого масштаба. Чем больше разрядов на отсчёт, тем тише шум округления. Разрядов на кадр
//! дано заранее, сколько именно — говорит `bitpool`; громким полосам их достаётся больше. Приёмник распределяет разряды по тем же
//! правилам сам, поэтому передавать, кому сколько, не надо.
//!
//! Полосы получаются так: последние 80 отсчётов умножаются на окно (`window`), складываются с шагом 16, а потом умножаются на косинусы.
//! Обратно — то же в другом порядке.
use os::{
    alloc::{boxed::Box, vec::Vec},
    fma,
};

pub const MONO: u8 = 0;
pub const DUAL: u8 = 1;
pub const STEREO: u8 = 2;
/// Стерео, где вместо двух каналов можно записать их полусумму и полуразность: у похожих каналов она мала.
pub const JOINT: u8 = 3;
const SYNC: u8 = 0x9C;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Format {
    /// 0 — 16000 Гц, 1 — 32000, 2 — 44100, 3 — 48000.
    pub rate: u8,
    /// 4, 8, 12 или 16: сколько раз по `bands` отсчётов в кадре.
    pub blocks: u8,
    pub mode: u8,
    /// Как делить разряды: по громкости полосы или с поправкой на то, что высокие звуки ухо слышит хуже.
    pub snr: bool,
    pub bands: u8,
    pub bitpool: u8,
}
impl Format {
    pub fn channels(&self) -> usize {
        if self.mode == MONO { 1 } else { 2 }
    }
    /// Отсчётов каждого канала в одном кадре.
    pub fn samples(&self) -> usize {
        usize::from(self.blocks) * usize::from(self.bands)
    }
    /// Байтов в одном кадре.
    pub fn size(&self) -> usize {
        let (blocks, bands, pool) = (usize::from(self.blocks), usize::from(self.bands), usize::from(self.bitpool));
        let bits = match self.mode {
            MONO => blocks * pool,
            DUAL => blocks * pool * 2,
            STEREO => blocks * pool,
            _ => bands + blocks * pool,
        };
        4 + bands * self.channels() / 2 + bits.div_ceil(8)
    }
    pub fn hertz(&self) -> u32 {
        [16000, 32000, 44100, 48000][usize::from(self.rate & 3)]
    }
    fn head(&self) -> [u8; 3] {
        [SYNC, self.rate << 6 | (self.blocks / 4 - 1) << 4 | self.mode << 2 | u8::from(self.snr) << 1 | u8::from(self.bands == 8), self.bitpool]
    }
    /// Прочесть начало кадра.
    pub fn read(data: &[u8]) -> Option<Format> {
        let &[SYNC, kind, bitpool, _, ..] = data else { return None };
        let format = Format {
            rate: kind >> 6,
            blocks: (kind >> 4 & 3) * 4 + 4,
            mode: kind >> 2 & 3,
            snr: kind & 2 != 0,
            bands: if kind & 1 != 0 { 8 } else { 4 },
            bitpool,
        };
        format.good().then_some(format)
    }
    pub fn good(&self) -> bool {
        let most = u16::from(self.bands) * if self.mode >= STEREO { 32 } else { 16 };
        (2..=250).contains(&self.bitpool) && u16::from(self.bitpool) <= most
    }
}

type Bands = [[f32; 8]; 16];
type Table = [[usize; 8]; 2];

/// Сколько разрядов дать отсчётам каждой полосы. `loud` — масштабы, какие записаны в кадре.
fn share(format: &Format, loud: &Table) -> Table {
    /// На сколько хуже слышны полосы: сначала для 4 полос, потом для 8.
    const LESS_4: [[i32; 4]; 4] = [[-1, 0, 0, 0], [-2, 0, 0, 1], [-2, 0, 0, 1], [-2, 0, 0, 1]];
    const LESS_8: [[i32; 8]; 4] = [[-2, 0, 0, 0, 0, 0, 0, 1], [-3, 0, 0, 0, 0, 0, 1, 2], [-4, 0, 0, 0, 0, 0, 1, 2], [-4, 0, 0, 0, 0, 0, 1, 2]];
    let (bands, rate, pool) = (usize::from(format.bands), usize::from(format.rate), i32::from(format.bitpool));
    let mut need = [[0; 8]; 2];
    for (need, loud) in need.iter_mut().zip(loud) {
        for band in 0..bands {
            let less = if bands == 4 { LESS_4[rate][band] } else { LESS_8[rate][band] };
            need[band] = match loud[band] as i32 {
                loud if format.snr => loud,
                0 => -5,
                loud if loud > less => (loud - less) / 2,
                loud => loud - less,
            };
        }
    }
    let mut out = [[0; 8]; 2];
    // В стерео разряды на оба канала общие, иначе у каждого свои.
    let groups: &[&[usize]] = match format.mode {
        MONO => &[&[0]],
        DUAL => &[&[0], &[1]],
        _ => &[&[0, 1]],
    };
    for &group in groups {
        let cells = || (0..bands).flat_map(|band| group.iter().map(move |&channel| (channel, band)));
        // Уровень опускается, пока разрядов хватает: полосы громче него получают ещё по одному.
        let (mut used, mut step) = (0, 0);
        let mut level = cells().map(|(channel, band)| need[channel][band]).max().unwrap_or(0) + 1;
        loop {
            level -= 1;
            used += step;
            step = cells()
                .map(|(channel, band)| match need[channel][band] - level {
                    2..16 => 1,
                    1 => 2, // первый раз — сразу два: одним разрядом отсчёт не записать
                    _ => 0,
                })
                .sum();
            if used + step >= pool {
                break;
            }
        }
        if used + step == pool {
            used += step;
            level -= 1;
        }
        for (channel, band) in cells() {
            let own = need[channel][band];
            out[channel][band] = if own < level + 2 { 0 } else { (own - level).min(16) as usize };
        }
        // Остаток — по одному, начиная с низких.
        for (channel, band) in cells() {
            if used >= pool {
                break;
            }
            let bits = &mut out[channel][band];
            if (2..16).contains(bits) {
                *bits += 1;
                used += 1;
            } else if need[channel][band] == level + 1 && pool > used + 1 {
                *bits = 2;
                used += 2;
            }
        }
        for (channel, band) in cells() {
            if used >= pool {
                break;
            }
            if out[channel][band] < 16 {
                out[channel][band] += 1;
                used += 1;
            }
        }
    }
    out
}

/// Контрольная сумма начала кадра: `x⁸ + x⁴ + x³ + x² + 1`. Считается по разрядам: их число не всегда кратно восьми.
struct Sum(u8);
impl Sum {
    fn add(&mut self, value: u8, bits: u32) {
        for bit in (0..bits).rev() {
            let one = self.0 >> 7 ^ (value >> bit & 1);
            self.0 = self.0 << 1 ^ if one != 0 { 0x1D } else { 0 };
        }
    }
    /// Сумма двух байтов заголовка, признаков полусуммы и масштабов.
    fn of(format: &Format, joined: u8, loud: &Table) -> u8 {
        let (mut sum, bands) = (Sum(0x0F), u32::from(format.bands));
        let head = format.head();
        sum.add(head[1], 8);
        sum.add(head[2], 8);
        if format.mode == JOINT {
            sum.add(joined, bands);
        }
        for loud in &loud[..format.channels()] {
            loud[..bands as usize].iter().for_each(|&loud| sum.add(loud as u8, 4));
        }
        sum.0
    }
}

/// Косинусы: `cos((i + ½)·k·π / M)`.
struct Waves<const M: usize>([[f32; M]; M]);
impl<const M: usize> Waves<M> {
    fn new() -> Waves<M> {
        let mut table = [[0.0; M]; M];
        for (i, row) in table.iter_mut().enumerate() {
            for (k, value) in row.iter_mut().enumerate() {
                *value = cosine((2 * i + 1) * k, M);
            }
        }
        Waves(table)
    }
}
/// `cos(n·π / 2M)`.
fn cosine(n: usize, m: usize) -> f32 {
    // Угол приводится к четверти круга: там ряд сходится быстро.
    let turn = n % (4 * m);
    let (turn, sign) = if turn > 2 * m { (4 * m - turn, 1.0) } else { (turn, 1.0) };
    let (turn, sign) = if turn > m { (2 * m - turn, -sign) } else { (turn, sign) };
    let x = turn as f64 * core::f64::consts::PI / (2 * m) as f64;
    let (mut term, mut sum) = (1.0, 1.0);
    for i in 1..12 {
        term *= -x * x / f64::from((2 * i - 1) * (2 * i));
        sum += term;
    }
    (sum * sign) as f32
}

/// Окно. Вторая половина зеркальна первой, только на границах кусков знак другой.
fn window(bands: usize, i: usize) -> f32 {
    const FOUR: [f32; 21] = [
        0.0,
        5.365_489_8E-4,
        1.491_883_6E-3,
        2.733_709E-3,
        3.837_202E-3,
        3.892_051_5E-3,
        1.865_817E-3,
        -3.060_122_9E-3,
        1.091_376_2E-2,
        2.043_850_9E-2,
        2.887_573_9E-2,
        3.219_392_9E-2,
        2.587_678_1E-2,
        6.132_452E-3,
        -2.882_172_7E-2,
        -7.764_635E-2,
        1.355_932_7E-1,
        1.949_878_4E-1,
        2.466_366_6E-1,
        2.818_282E-1,
        2.943_153_3E-1,
    ];
    const EIGHT: [f32; 41] = [
        0.0,
        1.565_754E-4,
        3.432_564_3E-4,
        5.546_202E-4,
        8.239_195E-4,
        1.139_925_1E-3,
        1.476_401_7E-3,
        1.783_717_3E-3,
        2.011_825_4E-3,
        2.103_719_9E-3,
        1.994_545_5E-3,
        1.616_562_8E-3,
        9.021_545E-4,
        -1.788_053_6E-4,
        -1.649_731E-3,
        -3.497_174_5E-3,
        5.659_494_7E-3,
        8.029_412E-3,
        1.045_844_4E-2,
        1.274_723_3E-2,
        1.465_252_6E-2,
        1.590_456E-2,
        1.622_084_7E-2,
        1.531_841_1E-2,
        1.293_718_1E-2,
        8.857_575E-3,
        2.924_084_4E-3,
        -4.915_78E-3,
        -1.464_040_8E-2,
        -2.610_987_5E-2,
        -3.907_513_8E-2,
        -5.318_730_3E-2,
        6.799_894_3E-2,
        8.298_476E-2,
        9.757_539E-2,
        1.111_966_9E-1,
        1.232_645_5E-1,
        1.332_644_2E-1,
        1.407_535E-1,
        1.453_898_5E-1,
        1.469_550_7E-1,
    ];
    let (table, middle): (&[f32], usize) = if bands == 4 { (&FOUR, 20) } else { (&EIGHT, 40) };
    match i {
        i if i <= middle => table[i],
        i if i.is_multiple_of(2 * bands) => -table[2 * middle - i],
        i => table[2 * middle - i],
    }
}

// ---- Сжать ----

pub struct Encoder {
    pub format: Format,
    window: [f32; 80],
    waves: Waves<8>,
    /// Конец прежнего звука (72 отсчёта) и новый кадр.
    line: [[f32; 72 + 128]; 2],
    bands: Box<[Bands; 2]>,
}

impl Encoder {
    /// Полос у нас всегда восемь: приёмники обязаны их понимать, а звук с ними лучше, чем с четырьмя.
    pub fn new(format: Format) -> Encoder {
        let window = core::array::from_fn(|i| window(8, i));
        Encoder { format: Format { bands: 8, ..format }, window, waves: Waves::new(), line: [[0.0; 200]; 2], bands: Box::new([[[0.0; 8]; 16]; 2]) }
    }
    /// Сжать `format.samples()` кадров звука и дописать к `out`.
    pub fn encode(&mut self, sound: &[[i32; 2]], out: &mut Vec<u8>) {
        let (blocks, channels) = (usize::from(self.format.blocks), self.format.channels());
        let fresh = blocks * 8;
        debug_assert_eq!(sound.len(), fresh);
        for (channel, line) in self.line[..channels].iter_mut().enumerate() {
            // SBC считает в 16 разрядах, но дробную часть терять незачем.
            for (to, frame) in line[72..].iter_mut().zip(sound) {
                *to = if channels == 1 { (frame[0] as f32 + frame[1] as f32) * 0.5 } else { frame[channel] as f32 } / 65536.0;
            }
            for (block, bands) in self.bands[channel][..blocks].iter_mut().enumerate() {
                let near: &[f32; 80] = line[block * 8..block * 8 + 80].try_into().unwrap_or(&[0.0; 80]);
                split(near, &self.window, &self.waves, bands);
            }
            line.copy_within(fresh..fresh + 72, 0);
        }
        self.write(out);
    }
    fn write(&mut self, out: &mut Vec<u8>) {
        let (format, blocks, channels) = (self.format, usize::from(self.format.blocks), self.format.channels());
        let mut loud = [[0; 8]; 2];
        let mut joined = 0;
        for band in 0..8 {
            let [left, right] = &mut *self.bands;
            let most = |bands: &Bands| bands[..blocks].iter().fold(0f32, |most, block| most.max(block[band].abs()));
            let own = [scale(most(left)), if channels == 2 { scale(most(right)) } else { 0 }];
            [loud[0][band], loud[1][band]] = own;
            if format.mode != JOINT || band == 7 {
                continue; // самая высокая полоса полусуммой не бывает: места для её признака нет
            }
            let (mut sum, mut less) = (0f32, 0f32);
            for (left, right) in left[..blocks].iter().zip(&*right) {
                sum = sum.max((left[band] + right[band]).abs() * 0.5);
                less = less.max((left[band] - right[band]).abs() * 0.5);
            }
            let other = [scale(sum), scale(less)];
            if other[0] + other[1] < own[0] + own[1] {
                [loud[0][band], loud[1][band]] = other;
                joined |= 1 << (7 - band);
                for (left, right) in left[..blocks].iter_mut().zip(right) {
                    [left[band], right[band]] = [(left[band] + right[band]) * 0.5, (left[band] - right[band]) * 0.5];
                }
            }
        }
        let bits = share(&format, &loud);
        let mut pen = Pen { out, hand: 0, bits: 0 };
        pen.out.extend_from_slice(&format.head());
        pen.out.push(Sum::of(&format, joined, &loud));
        if format.mode == JOINT {
            pen.put(u32::from(joined), 8);
        }
        loud[..channels].iter().flatten().for_each(|&loud| pen.put(loud as u32, 4));
        // Отсчёт в долях масштаба: от -1 до 1 — в целое от 0 до levels.
        let mut slope = [[(0.0, 0.0); 8]; 2];
        for channel in 0..channels {
            for band in 0..8 {
                let levels = ((1u32 << bits[channel][band]) - 1) as f32;
                slope[channel][band] = (levels * 0.5 / (2u32 << loud[channel][band]) as f32, levels * 0.5);
            }
        }
        for block in 0..blocks {
            for channel in 0..channels {
                for band in 0..8 {
                    let bits = bits[channel][band];
                    if bits != 0 {
                        let (slope, middle) = slope[channel][band];
                        let value = fma(self.bands[channel][block][band], slope, middle) as u32; // отрицательное `as` превращает в ноль
                        pen.put(value.min((1 << bits) - 2), bits as u32);
                    }
                }
            }
        }
        pen.finish();
    }
}
/// Масштаб: наименьшая степень двойки, которая больше `most`. Записывается без единицы: 0 — это 2, 15 — 65536.
fn scale(most: f32) -> usize {
    ((most.to_bits() >> 23) as usize).saturating_sub(127).min(15)
}
/// Разделить новые восемь отсчётов на полосы. В `near` новейший — последний.
///
/// Это делается одиннадцать тысяч раз в секунду, поэтому записано так, чтобы процессор не ждал: умножение со сложением — одной командой, и
/// суммы копятся по четыре сразу. Следующее сложение с той же суммой может начаться, только когда кончится прежнее, а с другой — сразу.
fn split(near: &[f32; 80], window: &[f32; 80], waves: &Waves<8>, out: &mut [f32; 8]) {
    #[inline(always)]
    fn four(near: &[f32; 80], window: &[f32; 80], places: [usize; 4]) -> [f32; 4] {
        let mut sums = places.map(|i| near[79 - i] * window[i]);
        for turn in 1..5 {
            sums = core::array::from_fn(|n| fma(near[79 - 16 * turn - places[n]], window[16 * turn + places[n]], sums[n]));
        }
        sums
    }
    // Косинус чётный и повторяется, поэтому из 16 сумм остаётся восемь, а двенадцатая не нужна вовсе: косинус там ноль.
    let [a0, a1, a2, a3] = four(near, window, [0, 1, 2, 3]);
    let [a4, a5, a6, a7] = four(near, window, [4, 5, 6, 7]);
    let [a8, a9, a10, a11] = four(near, window, [8, 9, 10, 11]);
    let [a13, a14, a15, _] = four(near, window, [13, 14, 15, 15]);
    let half = [a4, a5 + a3, a6 + a2, a7 + a1, a8 + a0, a9 - a15, a10 - a14, a11 - a13];
    // Строка косинусов номер 7 − i — та же, что i, только нечётные места с другим знаком: хватает половины умножений.
    for (i, row) in waves.0[..4].iter().enumerate() {
        let even = (fma(row[2], half[2], half[0]), fma(row[6], half[6], row[4] * half[4]));
        let odd = (fma(row[3], half[3], row[1] * half[1]), fma(row[7], half[7], row[5] * half[5]));
        let (even, odd) = (even.0 + even.1, odd.0 + odd.1);
        (out[i], out[7 - i]) = (even + odd, even - odd);
    }
}

/// Пишет числа по разрядам, старший первым.
struct Pen<'a> {
    out: &'a mut Vec<u8>,
    hand: u32,
    bits: u32,
}
impl Pen<'_> {
    fn put(&mut self, value: u32, bits: u32) {
        self.hand = self.hand << bits | value;
        self.bits += bits;
        while self.bits >= 8 {
            self.bits -= 8;
            self.out.push((self.hand >> self.bits) as u8);
        }
    }
    fn finish(&mut self) {
        if self.bits != 0 {
            self.put(0, 8 - self.bits);
        }
    }
}

// ---- Разобрать ----

pub struct Decoder {
    /// Окно и косинусы для нынешнего числа полос.
    bands: usize,
    window: [f32; 80],
    four: Waves<4>,
    eight: Waves<8>,
    /// Последние десять кусков каждого канала, по кругу; `at` — новейший.
    past: Box<[[[f32; 16]; 10]; 2]>,
    at: [usize; 2],
    values: Box<[Bands; 2]>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Fault {
    /// Это не начало кадра, или кадр обрывается.
    Shape,
    /// Контрольная сумма не сошлась.
    Sum,
}

impl Decoder {
    pub fn new() -> Decoder {
        Decoder {
            bands: 0,
            window: [0.0; 80],
            four: Waves::new(),
            eight: Waves::new(),
            past: Box::new([[[0.0; 16]; 10]; 2]),
            at: [0; 2],
            values: Box::new([[[0.0; 8]; 16]; 2]),
        }
    }
    /// Разобрать один кадр и дописать звук к `out`. Возвращает, сколько байтов он занял.
    pub fn decode(&mut self, data: &[u8], out: &mut Vec<[i32; 2]>) -> Result<usize, Fault> {
        let format = Format::read(data).ok_or(Fault::Shape)?;
        let (size, blocks, bands, channels) = (format.size(), usize::from(format.blocks), usize::from(format.bands), format.channels());
        let mut eye = Eye { data: data.get(4..size).ok_or(Fault::Shape)?, hand: 0, bits: 0 };
        let joined = if format.mode == JOINT { eye.take(bands as u32) as u8 } else { 0 };
        let mut loud = [[0; 8]; 2];
        for loud in &mut loud[..channels] {
            loud[..bands].iter_mut().for_each(|loud| *loud = eye.take(4) as usize);
        }
        if Sum::of(&format, joined, &loud) != data[3] {
            return Err(Fault::Sum);
        }
        let bits = share(&format, &loud);
        let mut slope = [[(0.0, 0.0); 8]; 2];
        for channel in 0..channels {
            for band in 0..bands {
                let (levels, loud) = (((1u32 << bits[channel][band]) - 1) as f32, (2u32 << loud[channel][band]) as f32);
                slope[channel][band] = (2.0 * loud / levels, loud / levels - loud);
            }
        }
        for block in 0..blocks {
            for channel in 0..channels {
                for band in 0..bands {
                    let (bits, (slope, low)) = (bits[channel][band] as u32, slope[channel][band]);
                    self.values[channel][block][band] = if bits == 0 { 0.0 } else { eye.take(bits) as f32 * slope + low };
                }
            }
        }
        let [left, right] = &mut *self.values;
        for band in (0..bands).filter(|band| joined >> (bands - 1 - band) & 1 != 0) {
            for (left, right) in left[..blocks].iter_mut().zip(&mut *right) {
                [left[band], right[band]] = [left[band] + right[band], left[band] - right[band]];
            }
        }
        if self.bands != bands {
            self.bands = bands;
            self.window = core::array::from_fn(|i| if i < 10 * bands { window(bands, i) * -(bands as f32) } else { 0.0 });
            *self.past = [[[0.0; 16]; 10]; 2];
        }
        let start = out.len();
        out.resize(start + blocks * bands, [0; 2]);
        for channel in 0..channels {
            for (block, sound) in out[start..].chunks_exact_mut(bands).enumerate() {
                let mut joint = [0f32; 8];
                let (past, at) = (&mut self.past[channel], &mut self.at[channel]);
                *at = (*at + 9) % 10;
                if bands == 4 {
                    join(&self.values[channel][block], &self.four, &self.window, past, *at, &mut joint);
                } else {
                    join(&self.values[channel][block], &self.eight, &self.window, past, *at, &mut joint);
                }
                for (sound, value) in sound.iter_mut().zip(joint) {
                    let value = (value * 65536.0) as i32; // громче предела `as` не выпустит
                    if channels == 1 { *sound = [value; 2] } else { sound[channel] = value }
                }
            }
        }
        Ok(size)
    }
}
/// Собрать отсчёты из полос.
fn join<const M: usize>(values: &[f32; 8], waves: &Waves<M>, window: &[f32; 80], past: &mut [[f32; 16]; 10], at: usize, out: &mut [f32; 8]) {
    // Умножение на косинусы: разных строк столько же, сколько полос, остальные — они же с другим знаком.
    let mut sums = [0f32; M];
    for (waves, value) in waves.0.iter().zip(values) {
        for (sum, wave) in sums.iter_mut().zip(waves) {
            *sum += wave * value;
        }
    }
    let new = &mut past[at];
    for (k, new) in new[..2 * M].iter_mut().enumerate() {
        *new = match k + M / 2 {
            j if j < M => sums[j],
            j if j == M => 0.0,
            j if j <= 2 * M => -sums[2 * M - j],
            j => -sums[j - 2 * M],
        };
    }
    for piece in 0..10 {
        let old = &past[(at + piece) % 10];
        let old = if piece % 2 == 0 { &old[..M] } else { &old[M..2 * M] };
        for ((out, old), window) in out.iter_mut().zip(old).zip(&window[piece * M..]) {
            *out += old * window;
        }
    }
}

/// Читает числа по разрядам, старший первым. Данные кончились — читает нули: длину кадра проверили заранее.
struct Eye<'a> {
    data: &'a [u8],
    hand: u32,
    bits: u32,
}
impl Eye<'_> {
    fn take(&mut self, bits: u32) -> u32 {
        while self.bits < bits {
            let byte = self.data.split_off_first().copied().unwrap_or(0);
            self.hand = self.hand << 8 | u32::from(byte);
            self.bits += 8;
        }
        self.bits -= bits;
        self.hand >> self.bits & ((1 << bits) - 1)
    }
}
