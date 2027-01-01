//! Один канал AAC: биты кадра → частоты (стандарт ISO/IEC 14496-3, часть 4).
//!
//! КАК ЭТО УСТРОЕНО. Кодер режет музыку на блоки по 1024 отсчёта и превращает каждый в 1024 частоты. Частоты поделены на полосы: внизу по
//! четыре, вверху по шестьдесят, — так же неравномерно слышит и ухо. У полосы своя громкость, а числа внутри неё округлены: чем меньше
//! ухо заметит ошибку, тем грубее. Округлённые числа почти все маленькие и записаны кодом Хаффмана: частым — короткие слова.
//!
//! ДЛИННЫЕ И КОРОТКИЕ ОКНА. Ровный звук выгоднее хранить одним длинным окном. Но удар барабана в нём «размазался» бы и был слышен раньше
//! самого удара, поэтому на резких местах вместо одного окна пишут восемь коротких, по 128 частот. Похожие соседние окна объединяют в
//! группы: громкость полос у группы одна.
//!
//! ТРИ УЛОВКИ, чтобы тратить меньше битов:
//! - ШУМ (PNS). Шорох щёток по тарелкам на слух — просто шум. Вместо сотен чисел пишут одно: «здесь шум такой-то силы».
//! - ОБЩИЙ РИСУНОК (intensity). Наверху ухо не отличает левый канал от правого: пишут один, а для второго — насколько он тише.
//! - ВЫРАВНИВАНИЕ ШУМА (TNS). Ошибки округления внутри блока ложатся туда, где музыка громче и сама их прячет.
use crate::{
    bits::{Bits, Book},
    tables::*,
};
use core::f32::consts::PI;
use os::{
    Error, Result,
    alloc::{boxed::Box, vec::Vec},
    codec::room,
    float::{exp2, fma, sin, sqrt},
};

pub const BLOCK: usize = 1024;
/// Полос на группу в списках канала: у длинного окна их до 51 и группа одна, у коротких — до 15 на каждую из восьми.
const STEP: usize = 16;

/// Какие числа стоят за номером полосы.
const SILENT: u8 = 0;
const ESCAPE: u8 = 11;
const NOISY: u8 = 13;
const AGAINST: u8 = 14;
const ALIKE: u8 = 15;

/// Как поделён блок: сколько в нём окон, полос и групп.
#[derive(Clone, Default)]
pub struct Shape {
    pub short: bool,
    /// Чем блок начинается и кончается: 0 — длинными склонами, 1 — за ним пойдут короткие окна, 2 — сами короткие, 3 — короткие были перед ним.
    pub order: u8,
    /// Склон окна: `false` — синус, `true` — Кайзер.
    pub steep: bool,
    /// Полос, в которых что-то записано.
    bands: usize,
    /// Сколько окон в каждой группе.
    groups: Vec<usize>,
}
impl Shape {
    pub fn read(bits: &mut Bits) -> Result<Shape> {
        bits.take(1);
        let mut shape = Shape { order: bits.take(2) as u8, steep: bits.flag(), ..Shape::default() };
        shape.short = shape.order == 2;
        shape.groups.push(1);
        if shape.short {
            shape.bands = bits.take(4) as usize;
            // Семь битов — по одному на окно, начиная со второго: единица — оно в одной группе с прежним.
            for _ in 0..7 {
                match shape.groups.last_mut() {
                    Some(last) if bits.flag() => *last += 1,
                    _ => shape.groups.push(1),
                }
            }
        } else {
            shape.bands = bits.take(6) as usize;
            if bits.flag() {
                return Err(Error::NO_OPERATION); // предсказание по прошлым блокам: такого в музыке не встречается
            }
        }
        Ok(shape)
    }
    /// Место полосы в списках канала.
    fn place(&self, group: usize, band: usize) -> usize {
        group * STEP + band
    }
}

/// Числа, посчитанные один раз.
pub struct Tables {
    spectrum: Vec<Book>,
    scale: Book,
    /// Число из файла → громкость частоты: степень четыре трети. Кодер округлял громкое грубее тихого.
    powers: Vec<f32>,
    /// Что значат слова кодов частот: сразу готовые громкости.
    fours: [Vec<[f32; 4]>; 2],
    pairs: Vec<[f32; 2]>,
    long: &'static [u16],
    small: &'static [u16],
    tns: [usize; 2],
}
/// Кубический корень: приближённо, а потом шаг Ньютона, который удваивает число верных знаков.
fn root(x: f32) -> f32 {
    let near = exp2(os::float::log2(x) / 3.0);
    near - (near * near * near - x) / (3.0 * near * near)
}
fn power(number: usize) -> f32 {
    if number < 2 { number as f32 } else { number as f32 * root(number as f32) }
}
impl Tables {
    /// `rate` — номер частоты.
    pub fn new(rate: usize) -> Result<Tables> {
        let rate = rate.min(11);
        let mut tables = Tables {
            spectrum: Vec::new(),
            scale: Book::new(&SCALE[0])?,
            powers: (0..256).map(power).collect(),
            fours: [Vec::new(), Vec::new()],
            pairs: Vec::new(),
            long: LONG_EDGES[usize::from(LONG_KIND[rate])],
            small: SHORT_EDGES[usize::from(SHORT_KIND[rate])],
            tns: [usize::from(TNS_LONG[rate]), usize::from(TNS_SHORT[rate])],
        };
        for code in &SPECTRUM {
            tables.spectrum.push(Book::new(code)?);
        }
        let digit = |sign: usize, weight: usize| sign / weight % 3;
        for (signed, list) in tables.fours.iter_mut().enumerate() {
            let value = |digit: usize| if signed == 1 { digit as f32 - 1.0 } else { power(digit) };
            list.extend((0..81).map(|sign| [27, 9, 3, 1].map(|weight| value(digit(sign, weight)))));
        }
        // Пары лежат подряд: по девять чисел со знаком, по восемь, по тринадцать и по семнадцать без знака.
        for (count, signed) in PAIRS {
            let value = |digit: usize| if signed { power(digit.abs_diff(4)) * if digit < 4 { -1.0 } else { 1.0 } } else { power(digit) };
            tables.pairs.extend((0..count * count).map(|sign| [value(sign / count), value(sign % count)]));
        }
        Ok(tables)
    }
    pub fn edges(&self, short: bool) -> &'static [u16] {
        if short { self.small } else { self.long }
    }
}
/// Пары чисел в кодах 5–11: сколько чисел в ряду и бывают ли они со знаком.
const PAIRS: [(usize, bool); 4] = [(9, true), (8, false), (13, false), (17, false)];
const PAIR_FROM: [usize; 4] = [0, 81, 81 + 64, 81 + 64 + 169];

struct Filter {
    /// От какой частоты до какой.
    from: usize,
    to: usize,
    back: bool,
    order: usize,
    factors: [f32; 32],
}

pub struct Channel {
    pub shape: Shape,
    /// По полосам: каким кодом записана и какая у неё громкость.
    kinds: [u8; 128],
    loud: [f32; 128],
    filters: Vec<Filter>,
    pub lines: Vec<f32>,
}
impl Channel {
    pub fn new() -> Result<Channel> {
        Ok(Channel { shape: Shape::default(), kinds: [0; 128], loud: [0.0; 128], filters: Vec::new(), lines: room(BLOCK)? })
    }
    /// Прочитать канал. `shape` — деление блока, если оно у пары каналов общее.
    pub fn read(&mut self, bits: &mut Bits, tables: &Tables, shape: Option<&Shape>, dice: &mut u32) -> Result {
        let loud = bits.take(8) as i32;
        self.shape = match shape {
            Some(shape) => shape.clone(),
            None => Shape::read(bits)?,
        };
        if self.shape.bands >= tables.edges(self.shape.short).len() {
            return Err(Error::BAD_VALUE);
        }
        self.sections(bits)?;
        self.scales(bits, tables, loud)?;
        let pulses = if bits.flag() { Some(self.pulses(bits, tables)?) } else { None };
        self.filters.clear();
        if bits.flag() {
            self.filters(bits, tables)?;
        }
        if bits.flag() {
            return Err(Error::NO_OPERATION); // управление громкостью: только в AAC-SSR, а его никто не пишет
        }
        self.spectrum(bits, tables, dice)?;
        for (at, more) in pulses.into_iter().flatten() {
            self.pulse(tables, at, more);
        }
        Ok(())
    }
    /// Каким кодом записана каждая полоса: «столько-то полос — таким-то».
    fn sections(&mut self, bits: &mut Bits) -> Result {
        let size = if self.shape.short { 3 } else { 5 };
        let most = (1 << size) - 1;
        self.kinds.fill(SILENT);
        for group in 0..self.shape.groups.len() {
            let mut band = 0;
            while band < self.shape.bands {
                let kind = bits.take(4) as u8;
                let mut end = band;
                loop {
                    let more = bits.take(size) as usize;
                    end += more;
                    if more != most || bits.over() {
                        break;
                    }
                }
                if kind == 12 || end > self.shape.bands || bits.over() {
                    return Err(Error::BAD_VALUE);
                }
                let from = self.shape.place(group, 0);
                self.kinds[from + band..from + end].fill(kind);
                band = end;
            }
        }
        Ok(())
    }
    /// Громкость полос: каждая — разностью с прежней. У частот, шума и общего рисунка счёт свой.
    fn scales(&mut self, bits: &mut Bits, tables: &Tables, first: i32) -> Result {
        let (mut loud, mut noise, mut side) = (first, first - 90, 0);
        let mut noisy = false;
        for group in 0..self.shape.groups.len() {
            for band in 0..self.shape.bands {
                let place = self.shape.place(group, band);
                let mut step = || tables.scale.take(bits) as i32 - 60;
                self.loud[place] = match self.kinds[place] {
                    SILENT => 0.0,
                    AGAINST | ALIKE => {
                        side += step();
                        exp2(-side as f32 / 4.0)
                    }
                    NOISY => {
                        // Первая полоса шума записана целиком: девятью битами.
                        noise += if noisy { step() } else { bits.take(9) as i32 - 256 };
                        noisy = true;
                        exp2(noise.clamp(-200, 200) as f32 / 4.0)
                    }
                    _ => {
                        loud += step();
                        if !(0..256).contains(&loud) {
                            return Err(Error::BAD_VALUE);
                        }
                        exp2((loud - 100) as f32 / 4.0)
                    }
                };
            }
        }
        Ok(())
    }
    /// Отдельные частоты, которые громче соседей настолько, что не влезли в код: где и на сколько больше.
    fn pulses(&self, bits: &mut Bits, tables: &Tables) -> Result<Vec<(usize, u32)>> {
        let (count, first) = (bits.take(2) + 1, bits.take(6) as usize);
        let mut at = usize::from(*tables.long.get(first).filter(|_| !self.shape.short).ok_or(Error::BAD_VALUE)?);
        let mut pulses = Vec::new();
        for _ in 0..count {
            at += bits.take(5) as usize;
            if at >= BLOCK {
                return Err(Error::BAD_VALUE);
            }
            pulses.push((at, bits.take(4)));
        }
        Ok(pulses)
    }
    fn pulse(&mut self, tables: &Tables, at: usize, more: u32) {
        let band = tables.long.partition_point(|edge| usize::from(*edge) <= at) - 1;
        let loud = self.loud[band];
        if band >= self.shape.bands || loud == 0.0 || self.kinds[band] > ESCAPE {
            return;
        }
        // Назад, к целому числу из файла: оно в степени три четверти.
        let value = (self.lines[at] / loud).abs();
        let number = (sqrt(value) * sqrt(sqrt(value)) + 0.5) as usize + more as usize;
        // Там, где стоял ноль, знака нет: стандарт берёт минус.
        self.lines[at] = if self.lines[at] > 0.0 { power(number) * loud } else { -power(number) * loud };
    }
    fn filters(&mut self, bits: &mut Bits, tables: &Tables) -> Result {
        let short = self.shape.short;
        let edges = tables.edges(short);
        let (windows, sizes) = if short { (8, [1, 4, 3]) } else { (1, [2, 6, 5]) };
        for window in 0..windows {
            let count = bits.take(sizes[0]);
            let fine = if count > 0 { bits.take(1) } else { 0 };
            let mut top = edges.len() - 1;
            for _ in 0..count {
                let bottom = top.saturating_sub(bits.take(sizes[1]) as usize);
                let order = bits.take(sizes[2]) as usize;
                if order > if short { 7 } else { 20 } {
                    return Err(Error::BAD_VALUE);
                }
                if order > 0 {
                    let back = bits.flag();
                    let size = fine + 3 - bits.take(1);
                    let edge = |band: usize| window * 128 + usize::from(edges[band.min(tables.tns[usize::from(short)]).min(self.shape.bands)]);
                    let mut filter = Filter { from: edge(bottom), to: edge(top), back, order, factors: [0.0; 32] };
                    for at in 0..order {
                        // Число со знаком — это доля прямого угла, а множитель — её синус.
                        let number = (bits.take(size) << (32 - size)).cast_signed() >> (32 - size);
                        let half = if number >= 0 { -0.5 } else { 0.5 };
                        let one = sin(number as f32 * PI / 2.0 / ((1 << (fine + 2)) as f32 + half));
                        // Из отражений — множители самого фильтра: каждое новое меняет все прежние.
                        let before = filter.factors;
                        for earlier in 0..at {
                            filter.factors[earlier] = fma(one, before[at - 1 - earlier], before[earlier]);
                        }
                        filter.factors[at] = one;
                    }
                    self.filters.push(filter);
                }
                top = bottom;
            }
        }
        Ok(())
    }
    /// Сами частоты.
    fn spectrum(&mut self, bits: &mut Bits, tables: &Tables, dice: &mut u32) -> Result {
        let edges = tables.edges(self.shape.short);
        // Тишину пишем только там, где она есть: остальное место займут прочитанные частоты.
        let end = usize::from(edges[self.shape.bands]);
        self.lines.chunks_exact_mut(if self.shape.short { 128 } else { BLOCK }).for_each(|lines| lines[end..].fill(0.0));
        let mut first = 0;
        for (group, &windows) in self.shape.groups.iter().enumerate() {
            for band in 0..self.shape.bands {
                let place = self.shape.place(group, band);
                let (kind, loud) = (self.kinds[place], self.loud[place]);
                for window in first..first + windows {
                    let lines = &mut self.lines[window * 128 + usize::from(edges[band])..window * 128 + usize::from(edges[band + 1])];
                    match kind {
                        SILENT | AGAINST.. => lines.fill(0.0),
                        NOISY => noise(lines, loud, dice),
                        1..=4 => tables.four(bits, usize::from(kind), loud, lines),
                        _ => tables.pair(bits, usize::from(kind), loud, lines),
                    }
                }
                if bits.over() {
                    return Err(Error::BAD_VALUE);
                }
            }
            first += windows;
        }
        Ok(())
    }
    /// Выровнять шум: каждая частота зависит от нескольких соседних.
    pub fn settle(&mut self) {
        for filter in &self.filters {
            let (lines, factors) = (&mut self.lines[filter.from..filter.to.max(filter.from)], &filter.factors[..filter.order]);
            let size = lines.len();
            for step in 0..size {
                let at = if filter.back { size - 1 - step } else { step };
                let mut value = lines[at];
                for (away, factor) in factors.iter().enumerate().take(step) {
                    let near = if filter.back { at + 1 + away } else { at - 1 - away };
                    value = fma(-lines[near], *factor, value);
                }
                lines[at] = value;
            }
        }
    }
}
/// Шум нужной силы: случайные числа, поделённые на их собственную громкость.
fn noise(lines: &mut [f32], loud: f32, dice: &mut u32) {
    let mut sum = 0.0;
    for line in &mut *lines {
        *dice = dice.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        *line = dice.cast_signed() as f32;
        sum = fma(*line, *line, sum);
    }
    let by = loud / sqrt(sum.max(1.0));
    lines.iter_mut().for_each(|line| *line *= by);
}

impl Tables {
    /// Частоты по четыре в слове.
    fn four(&self, bits: &mut Bits, kind: usize, loud: f32, lines: &mut [f32]) {
        let book = &self.spectrum[kind - 1];
        let signed = kind < 3;
        let values = &self.fours[usize::from(signed)];
        for lines in lines.chunks_exact_mut(4) {
            let next = bits.peek();
            let (mut length, sign) = book.find(next);
            for (line, value) in lines.iter_mut().zip(&values[sign]) {
                *line = value * loud;
                // Числа без знака: за словом стоит по биту на каждое, кроме нулей.
                if !signed && *value != 0.0 {
                    *line = f32::from_bits(line.to_bits() ^ next << length & 1 << 31);
                    length += 1;
                }
            }
            bits.at += length as usize;
        }
    }
    /// Частоты парами. Последний код особый: 16 в нём значит «больше, чем пятнадцать, а сколько — дальше».
    fn pair(&self, bits: &mut Bits, kind: usize, loud: f32, lines: &mut [f32]) {
        let book = &self.spectrum[kind - 1];
        let signed = kind < 7;
        let values = &self.pairs[PAIR_FROM[(kind - 5) / 2]..];
        for lines in lines.chunks_exact_mut(2) {
            let next = bits.peek();
            let (mut length, sign) = book.find(next);
            for (line, value) in lines.iter_mut().zip(&values[sign]) {
                *line = value * loud;
                if !signed && *value != 0.0 {
                    *line = f32::from_bits(line.to_bits() ^ next << length & 1 << 31);
                    length += 1;
                }
            }
            bits.at += length as usize;
            if kind == usize::from(ESCAPE) {
                for (line, digit) in lines.iter_mut().zip([sign / 17, sign % 17]) {
                    if digit == 16 {
                        let number = self.long(bits);
                        let value = self.powers.get(number).copied().unwrap_or_else(|| power(number)) * loud;
                        *line = if *line < 0.0 { -value } else { value };
                    }
                }
            }
        }
    }
    /// Большое число: сколько единиц — столько битов сверх четырёх у него записано.
    fn long(&self, bits: &mut Bits) -> usize {
        let more = bits.peek().leading_ones().min(9);
        bits.at += more as usize + 1;
        (1 << (more + 4)) + bits.take(more + 4) as usize
    }
}

/// Два канала вместо «левого» и «правого» записаны суммой и разностью, а наверху — одним рисунком на двоих.
/// `mix` — в каких полосах сумма и разность; `all` — во всех.
pub fn join(left: &mut Channel, right: &mut Channel, tables: &Tables, mix: &[bool; 128], all: bool) {
    let edges = tables.edges(left.shape.short);
    let mut first = 0;
    for (group, &windows) in right.shape.groups.iter().enumerate() {
        for band in 0..right.shape.bands {
            let place = right.shape.place(group, band);
            let kind = right.kinds[place];
            for window in first..first + windows {
                let range = window * 128 + usize::from(edges[band])..window * 128 + usize::from(edges[band + 1]);
                let (left_lines, right_lines) = (&mut left.lines[range.clone()], &mut right.lines[range]);
                if kind >= AGAINST {
                    // Пометка «сумма и разность» здесь значит другое: правый — с обратным знаком.
                    let turned = (kind == AGAINST) != (mix[place] && !all);
                    let by = if turned { -right.loud[place] } else { right.loud[place] };
                    right_lines.iter_mut().zip(left_lines).for_each(|(right, left)| *right = *left * by);
                } else if mix[place] && kind < NOISY && left.kinds[place] < NOISY {
                    for (left, right) in left_lines.iter_mut().zip(right_lines) {
                        (*left, *right) = (*left + *right, *left - *right);
                    }
                }
            }
        }
        first += windows;
    }
}
/// В каких полосах сумма и разность: по биту на полосу каждой группы.
pub fn mixed(bits: &mut Bits, shape: &Shape, all: bool) -> [bool; 128] {
    let mut mix = [all; 128];
    if !all {
        for group in 0..shape.groups.len() {
            for band in 0..shape.bands {
                mix[shape.place(group, band)] = bits.flag();
            }
        }
    }
    mix
}

/// Из частот — звук: преобразование, склоны окон и сложение с хвостом прошлого блока.
pub struct Voice {
    /// Склон прошлого блока и вторая его половина, которая ещё звучит.
    steep: bool,
    tail: Vec<f32>,
}
impl Voice {
    pub fn new() -> Result<Voice> {
        Ok(Voice { steep: false, tail: room(BLOCK)? })
    }
    pub fn forget(&mut self) {
        self.tail.fill(0.0);
        self.steep = false;
    }
}
pub struct Windows {
    long: crate::waves::Waves,
    short: crate::waves::Waves,
    /// Склоны: длинный синус, длинный Кайзера, короткие такие же.
    slopes: [Vec<f32>; 4],
    work: [Vec<crate::waves::Point>; 2],
    whole: Box<[f32]>,
}
impl Windows {
    pub fn new() -> Result<Windows> {
        let (short, long) = (BLOCK / 8, BLOCK);
        let slopes = [sine(long)?, kaiser(long, 4.0)?, sine(short)?, kaiser(short, 6.0)?];
        Ok(Windows {
            long: crate::waves::Waves::new(2 * long)?,
            short: crate::waves::Waves::new(2 * short)?,
            slopes,
            work: [Vec::new(), Vec::new()],
            whole: room(2 * BLOCK)?.into(),
        })
    }
    pub fn sound(&mut self, channel: &mut Channel, voice: &mut Voice, out: &mut [f32]) {
        // В файле громкость такая, как у шестнадцатиразрядного звука: переводим к единице.
        const LONG: f32 = 1.0 / 1024.0 / 32768.0;
        const SHORT: f32 = 1.0 / 128.0 / 32768.0;
        const HALF: usize = BLOCK / 2;
        let shape = &channel.shape;
        let slope = |short: bool, steep: bool| &self.slopes[usize::from(short) * 2 + usize::from(steep)][..];
        let (out, tail) = (&mut out[..BLOCK], &mut voice.tail[..BLOCK]);
        if shape.short {
            // Восемь коротких блоков внахлёст посреди места одного длинного.
            let whole = &mut self.whole;
            whole.fill(0.0);
            for (number, lines) in channel.lines.chunks_exact_mut(128).enumerate() {
                self.short.sound(lines, &mut self.work);
                let (up, down) = (slope(true, if number == 0 { voice.steep } else { shape.steep }), slope(true, shape.steep));
                let from = 448 + 128 * number;
                for at in 0..128 {
                    whole[from + at] = fma(self.short.sample(lines, at) * SHORT, up[at], whole[from + at]);
                    whole[from + 128 + at] = self.short.sample(lines, 128 + at) * SHORT * down[127 - at];
                }
            }
            let (now, later) = whole.split_at(BLOCK);
            out.iter_mut().zip(now).zip(&*tail).for_each(|((out, one), tail)| *out = one + tail);
            tail.copy_from_slice(later);
        } else {
            self.long.sound(&mut channel.lines, &mut self.work);
            let lines = &channel.lines[..BLOCK];
            let sample = |at: usize| self.long.sample(lines, at) * LONG;
            // Начало блока — вторая половина середины и её отражение, конец — отражение первой половины и она сама. Поэтому идём сразу
            // с двух сторон: каждое число середины нужно дважды.
            let (low, high) = lines.split_at(HALF);
            if shape.order == 3 {
                let up = slope(true, voice.steep);
                out.copy_from_slice(tail);
                (0..128).for_each(|at| out[448 + at] = fma(sample(448 + at), up[at], out[448 + at]));
                (576..BLOCK).for_each(|at| out[at] += sample(at));
            } else {
                let ((up, up_back), (tail, tail_back), (out, out_back)) =
                    (slope(false, voice.steep)[..BLOCK].split_at(HALF), tail.split_at(HALF), out.split_at_mut(HALF));
                let front = out.iter_mut().zip(up).zip(tail);
                let back = out_back.iter_mut().rev().zip(up_back.iter().rev()).zip(tail_back.iter().rev());
                for ((((out, up), tail), ((out_back, up_back), tail_back)), one) in front.zip(back).zip(high) {
                    let one = one * LONG;
                    (*out, *out_back) = (fma(one, *up, *tail), fma(-one, *up_back, *tail_back));
                }
            }
            if shape.order == 1 {
                let down = slope(true, shape.steep);
                tail.fill(0.0);
                (0..448).for_each(|at| tail[at] = sample(BLOCK + at));
                (0..128).for_each(|at| tail[448 + at] = sample(BLOCK + 448 + at) * down[127 - at]);
            } else {
                let ((down, down_back), (tail, tail_back)) = (slope(false, shape.steep)[..BLOCK].split_at(HALF), tail.split_at_mut(HALF));
                let front = tail.iter_mut().rev().zip(down_back);
                for (((tail, down), (tail_back, down_back)), one) in front.zip(tail_back.iter_mut().zip(down.iter().rev())).zip(low) {
                    let one = one * -LONG;
                    (*tail, *tail_back) = (one * down, one * down_back);
                }
            }
        }
        voice.steep = shape.steep;
    }
}
fn sine(half: usize) -> Result<Vec<f32>> {
    let mut slope: Vec<f32> = room(half)?;
    slope.iter_mut().enumerate().for_each(|(at, one)| *one = sin((at as f32 + 0.5) / half as f32 * PI / 2.0));
    Ok(slope)
}
/// Склон Кайзера и Бесселя: корень из нарастающей суммы колокола.
fn kaiser(half: usize, steepness: f64) -> Result<Vec<f32>> {
    // Функция Бесселя рядом: её члены быстро убывают, тридцати хватает с запасом.
    let bessel = |square: f64| (1..30).rev().fold(1.0, |sum, at| sum * square / f64::from(at * at) + 1.0);
    let by = (core::f64::consts::PI * steepness / half as f64) * (core::f64::consts::PI * steepness / half as f64);
    let bell = |at: usize| bessel((at * (half - at)) as f64 * by);
    // Колокол одинаков с обеих сторон: считаем половину.
    let bells: Vec<f64> = (0..=half / 2).map(bell).collect();
    let bell = |at: usize| bells[at.min(half - at)];
    let whole: f64 = (0..=half).map(bell).sum();
    let mut slope: Vec<f32> = room(half)?;
    let mut sum = 0.0;
    for (at, one) in slope.iter_mut().enumerate() {
        sum += bell(at);
        *one = sqrt((sum / whole) as f32);
    }
    Ok(slope)
}
