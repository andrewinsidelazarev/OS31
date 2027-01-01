//! WebP без потерь.
//!
//! Точки записаны по порядку: либо цвет, либо «возьми столько-то точек, которые уже были», либо номер недавнего цвета. Коды Хаффмана для
//! этого — свои у каждого места картинки. А чтобы чисел было меньше, перед записью картинку преобразили: вместо цвета — разница с
//! предсказанием по соседям, вместо красного и синего — разница с зелёным, вместо цвета — номер в палитре. Здесь это отматывается назад.
//!
//! Назад можно взять не дальше чем за 2²⁰ точек, поэтому помнить всю картинку не нужно: хватает кольца такого размера.
use super::tables::NEAR;
use crate::codes::{Bits, Code};
use os::codec::{add, room};
use os::{Error, Result, alloc::vec::Vec};

type Stream<'a> = Bits<&'a [u8]>;
/// Очередная строка готова. Ответ — нужны ли ещё.
type Row<'a> = &'a mut dyn FnMut(&[u32]) -> bool;

/// Коды одного места картинки: зелёный с длинами, красный, синий, непрозрачность, расстояние.
type Group = [Code; 5];

enum Change {
    /// Разница с предсказанием. Вид предсказания — свой у каждой клетки.
    Predict {
        bits: usize,
        across: usize,
        kinds: Vec<u32>,
        above: Vec<u32>,
    },
    /// Красный и синий без части зелёного.
    Mix {
        bits: usize,
        across: usize,
        shares: Vec<u32>,
    },
    Green,
    /// Номера цветов; маленькие — по нескольку в одной точке.
    Palette {
        bits: usize,
        width: usize,
        colors: Vec<u32>,
    },
}

/// Сложить все четыре цвета двух точек, каждый — в своём байте.
fn sum(a: u32, b: u32) -> u32 {
    ((a & 0xFF00_FF00).wrapping_add(b & 0xFF00_FF00) & 0xFF00_FF00) | ((a & 0x00FF_00FF).wrapping_add(b & 0x00FF_00FF) & 0x00FF_00FF)
}
fn half(a: u32, b: u32) -> u32 {
    (((a ^ b) & 0xFEFE_FEFE) >> 1) + (a & b)
}
/// То же действие над каждым из четырёх цветов.
fn each(a: u32, b: u32, c: u32, act: impl Fn(i32, i32, i32) -> i32) -> u32 {
    let (a, b, c) = (a.to_le_bytes(), b.to_le_bytes(), c.to_le_bytes());
    u32::from_le_bytes(core::array::from_fn(|k| act(a[k].into(), b[k].into(), c[k].into()).clamp(0, 255) as u8))
}
/// Предсказать точку по левой, верхней, верхней левой и верхней правой.
fn guess(kind: u32, l: u32, t: u32, tl: u32, tr: u32) -> u32 {
    match kind {
        1 => l,
        2 => t,
        3 => tr,
        4 => tl,
        5 => half(half(l, tr), t),
        6 => half(l, tl),
        7 => half(l, t),
        8 => half(tl, t),
        9 => half(t, tr),
        10 => half(half(l, tl), half(t, tr)),
        11 => {
            let (l4, t4, c4) = (l.to_le_bytes(), t.to_le_bytes(), tl.to_le_bytes());
            let away = |a: [u8; 4]| (0..4).map(|k| u32::from(a[k].abs_diff(c4[k]))).sum::<u32>();
            if away(l4) <= away(t4) { t } else { l } // к чему ближе «лево + верх − угол»
        }
        12 => each(l, t, tl, |l, t, tl| l + t - tl),
        13 => each(half(l, t), tl, 0, |both, tl, _| both + (both - tl) / 2),
        _ => 0xFF00_0000,
    }
}

impl Change {
    /// Отмотать одну строку.
    fn undo(&mut self, y: usize, line: &mut Vec<u32>) -> Result {
        match self {
            Change::Predict { bits, across, kinds, above } => {
                let kinds = &kinds[(y >> *bits) * *across..][..*across];
                for x in 0..line.len() {
                    let near = match (x, y) {
                        (0, 0) => 0xFF00_0000,
                        (_, 0) => line[x - 1],
                        (0, _) => above[0],
                        // У последней точки строки «верхняя правая» — первая точка этой же строки: в памяти она лежит следом.
                        _ => guess(kinds[x >> *bits] >> 8 & 15, line[x - 1], above[x], above[x - 1], *above.get(x + 1).unwrap_or(&line[0])),
                    };
                    line[x] = sum(line[x], near);
                }
                above.copy_from_slice(line);
            }
            Change::Mix { bits, across, shares } => {
                let shares = &shares[(y >> *bits) * *across..][..*across];
                for (dots, share) in line.chunks_mut(1 << *bits).zip(shares) {
                    let [green_red, green_blue, red_blue, _] = share.to_le_bytes().map(|b| i32::from(b as i8));
                    for dot in dots {
                        let [b, g, r, a] = dot.to_le_bytes();
                        let part = |share: i32, color: u8| (share * i32::from(color as i8) >> 5) as u8;
                        let r = r.wrapping_add(part(green_red, g));
                        let b = b.wrapping_add(part(green_blue, g)).wrapping_add(part(red_blue, r));
                        *dot = u32::from_le_bytes([b, g, r, a]);
                    }
                }
            }
            Change::Green => line.iter_mut().for_each(|dot| {
                let green = *dot >> 8 & 255;
                *dot = sum(*dot, green << 16 | green);
            }),
            Change::Palette { bits, width, colors } => {
                let size = 8 >> *bits; // разрядов на номер
                let packed = line.len();
                if *width > packed {
                    line.try_reserve_exact(*width - packed).map_err(|_| Error::NO_MEMORY)?;
                }
                line.resize(*width, 0);
                for x in (0..*width).rev() {
                    let (at, inside) = (x >> *bits, x & ((1 << *bits) - 1));
                    let number = line[at] >> 8 & 255;
                    line[x] = colors.get((number >> (inside * size)) as usize & ((1 << size) - 1)).copied().unwrap_or(0);
                }
            }
        }
        Ok(())
    }
}

/// Один код: или прямо названы один-два знака, или длины кодов всех знаков, которые тоже сжаты.
fn code(bits: &mut Stream, signs: usize) -> Result<Code> {
    let mut lengths = room::<u8>(signs)?;
    if bits.take(1) == 1 {
        let two = bits.take(1) == 1;
        let wide = if bits.take(1) == 1 { 8 } else { 1 };
        for size in [Some(wide), two.then_some(8)].into_iter().flatten() {
            *lengths.get_mut(bits.take(size) as usize).ok_or(Error::BAD_VALUE)? = 1;
        }
        return Code::new(&lengths, true);
    }
    const ORDER: [usize; 19] = [17, 18, 0, 1, 2, 3, 4, 5, 16, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15];
    let mut short = [0; 19];
    let given = bits.take(4) as usize + 4;
    ORDER[..given].iter().for_each(|&at| short[at] = bits.take(3) as u8);
    let short = Code::new(&short, true)?;
    let mut left = signs;
    if bits.take(1) == 1 {
        let size = 2 + 2 * bits.take(3);
        left = 2 + bits.take(size) as usize;
        if left > signs {
            return Err(Error::BAD_VALUE);
        }
    }
    let (mut at, mut last) = (0, 8);
    while at < signs && left > 0 {
        left -= 1;
        let (length, count) = match short.sign(bits).ok_or(Error::BAD_VALUE)? {
            0 => (0, 1),
            n @ 1..16 => {
                last = n as u8;
                (last, 1)
            }
            16 => (last, 3 + bits.take(2) as usize),
            17 => (0, 3 + bits.take(3) as usize),
            _ => (0, 11 + bits.take(7) as usize),
        };
        lengths.get_mut(at..at + count).ok_or(Error::BAD_VALUE)?.fill(length);
        at += count;
    }
    Code::new(&lengths, true)
}


/// Одни таблицы и один разбор команд для цвета и для сжатой маски ALPH.
struct Codes {
    map: Vec<u32>,
    groups: Vec<Group>,
    size: usize,
    across: usize,
}
fn codes(bits: &mut Stream, packed: usize, height: usize, whole: bool, cache: usize) -> Result<Codes> {
    // Группы кодов: одна на всю картинку или своя у каждой клетки.
    let (mut map, mut size) = (Vec::new(), 31);
    if whole && bits.take(1) == 1 {
        size = 2 + bits.take(3) as usize;
        map = small(bits, packed.div_ceil(1 << size), height.div_ceil(1 << size))?;
        map.iter_mut().for_each(|dot| *dot = *dot >> 8 & 0xFFFF);
    }
    let across = packed.div_ceil(1 << size);
    let listed = map.iter().max().map_or(1, |&most| most as usize + 1);
    // Названы могут быть и лишние группы: прочесть их надо, а хранить — нет.
    let mut used = room::<u32>(listed)?;
    map.iter().for_each(|&group| used[group as usize] = 1);
    let mut groups: Vec<Group> = Vec::new();
    for used in &mut used {
        let group: Group = [code(bits, 280 + cache)?, code(bits, 256)?, code(bits, 256)?, code(bits, 256)?, code(bits, 40)?];
        if bits.over() {
            return Err(Error::BAD_VALUE);
        }
        if *used != 0 || map.is_empty() {
            *used = groups.len() as u32;
            add(&mut groups, group)?;
        }
    }
    map.iter_mut().for_each(|group| *group = used[*group as usize]);
    Ok(Codes { map, groups, size, across })
}

#[inline]
fn command(bits: &mut Stream, group: &Group, packed: usize, at: usize, recent: &[u32]) -> Result<(u32, usize, usize)> {
    let sign = group[0].sign(bits).ok_or(Error::BAD_VALUE)?;
    let (dot, count, back) = match sign {
        0..256 => {
            let [r, b, a] = [1, 2, 3].map(|k| group[k].sign(bits).unwrap_or(0) as u32);
            (a << 24 | r << 16 | (sign as u32) << 8 | b, 1, 0)
        }
        256..280 => {
            let count = far(bits, sign - 256);
            let way = group[4].sign(bits).ok_or(Error::BAD_VALUE)?;
            let back = match far(bits, way) {
                way @ ..=120 => {
                    let near = usize::from(NEAR[way - 1]);
                    ((near >> 4) * packed + 8).saturating_sub(near & 15).max(1)
                }
                way => way - 120,
            };
            if back > at {
                return Err(Error::BAD_VALUE);
            }
            (0, count, back)
        }
        _ => (*recent.get(sign - 280).ok_or(Error::BAD_VALUE)?, 1, 0),
    };
    Ok((dot, count, back))
}

/// Палитра записана разностями. Маленькие индексы занимают долю байта.
fn palette(bits: &mut Stream) -> Result<(Vec<u32>, usize)> {
    let used = bits.take(8) as usize + 1;
    let mut colors = small(bits, used, 1)?;
    for i in 1..used { colors[i] = sum(colors[i], colors[i - 1]); }
    let shift = match used { 1..=2 => 3, 3..=4 => 2, 5..=16 => 1, _ => 0 };
    Ok((colors, shift))
}

/// В простом потоке ALPH зелёный байт — это сама маска или индексы палитры.
/// Ссылки смотрят на зелёный байт до фильтра ALPH. Вместо всего кадра храним
/// не больше 2²⁰ таких байтов и остаток повтора, перешедшего через край строки.
pub struct Alpha<'a> {
    bits: Stream<'a>,
    codes: Codes,
    palette: Option<(Vec<u32>, usize)>,
    ring: Vec<u8>,
    at: usize,
    left: usize,
    back: usize,
}
impl<'a> Alpha<'a> {
    pub fn open(data: &'a [u8], width: usize, height: usize) -> Result<Option<Self>> {
        let mut bits = Bits::new(data);
        // Остальные преобразования и кэш цветов требуют полного ARGB.
        let palette = if bits.take(1) != 0 {
            if bits.take(2) != 3 { return Ok(None) }
            let table = palette(&mut bits)?;
            if bits.take(1) != 0 { return Ok(None) }
            Some(table)
        } else { None };
        if bits.take(1) != 0 { return Ok(None) }
        let packed = width.div_ceil(1 << palette.as_ref().map_or(0, |p| p.1));
        let codes = codes(&mut bits, packed, height, true, 0)?;
        let ring = room::<u8>((packed * height).next_power_of_two().min(1 << 20))?;
        Ok(Some(Self { bits, codes, palette, ring, at: 0, left: 0, back: 0 }))
    }
    pub fn row(&mut self, line: &mut [u8]) -> Result {
        let Some((_, shift)) = self.palette else { return self.indices(line) };
        let width = line.len().div_ceil(1 << shift);
        self.indices(&mut line[..width])?;
        // Повторы ссылаются на исходные индексы. Раскрываем только выходную строку,
        // справа налево, чтобы не затереть следующий упакованный байт.
        let size = 8 >> shift;
        if let Some((colors, _)) = &self.palette {
            for x in (0..line.len()).rev() {
                let bit = (x & ((1 << shift) - 1)) * size;
                let index = (line[x >> shift] as usize >> bit) & ((1 << size) - 1);
                line[x] = colors.get(index).map_or(0, |v| (v >> 8) as u8);
            }
        }
        Ok(())
    }
    fn indices(&mut self, line: &mut [u8]) -> Result {
        let width = line.len();
        let y = self.at / width;
        let around = self.ring.len() - 1;
        let mut x = 0;
        while x < width {
            if self.left == 0 {
                if self.bits.over() {
                    line[x..].fill(0);
                    break;
                }
                let Codes { map, groups, size, across } = &self.codes;
                let group = &groups[map.get((y >> size) * across + (x >> size)).map_or(0, |&g| g as usize)];
                let (dot, count, back) = command(&mut self.bits, group, width, self.at, &[])?;
                if self.bits.over() { continue }
                if back == 0 {
                    let byte = (dot >> 8) as u8;
                    self.ring[self.at & around] = byte;
                    line[x] = byte;
                    self.at += 1;
                    x += 1;
                    continue;
                }
                if back > self.ring.len() { return Err(Error::BAD_VALUE) }
                self.left = count;
                self.back = back;
            }
            // Перекрывающиеся повторы продолжаются уже записанными байтами.
            let n = self.left.min(width - x);
            for dest in &mut line[x..x + n] {
                let b = self.ring[(self.at - self.back) & around];
                self.ring[self.at & around] = b;
                *dest = b;
                self.at += 1;
            }
            x += n;
            self.left -= n;
        }
        Ok(())
    }
}

/// Картинка внутри потока: сама картинка (`whole`) или служебная — клетки преобразований, палитра, номера групп кодов.
fn image(bits: &mut Stream, width: usize, height: usize, whole: bool, row: Row) -> Result {
    let mut changes: [Option<Change>; 4] = Default::default();
    let (mut count, mut seen, mut packed) = (0, 0, width);
    while whole && bits.take(1) == 1 {
        let kind = bits.take(2);
        if seen >> kind & 1 != 0 || bits.over() {
            return Err(Error::BAD_VALUE); // каждое бывает только раз
        }
        seen |= 1 << kind;
        changes[count] = Some(match kind {
            0 | 1 => {
                let size = 2 + bits.take(3) as usize;
                let across = packed.div_ceil(1 << size);
                let cells = small(bits, across, height.div_ceil(1 << size))?;
                if kind == 0 {
                    Change::Predict { bits: size, across, kinds: cells, above: room(packed)? }
                } else {
                    Change::Mix { bits: size, across, shares: cells }
                }
            }
            2 => Change::Green,
            _ => {
                let (colors, size) = palette(bits)?;
                let change = Change::Palette { bits: size, width: packed, colors };
                packed = packed.div_ceil(1 << size);
                change
            }
        });
        count += 1;
    }
    let mut recent = Vec::new(); // недавние цвета
    let mut recent_bits = 0;
    if bits.take(1) == 1 {
        recent_bits = bits.take(4);
        if !(1..=11).contains(&recent_bits) {
            return Err(Error::BAD_VALUE);
        }
        recent = room::<u32>(1 << recent_bits)?;
    }

    let Codes { map, groups, size, across } = codes(bits, packed, height, whole, recent.len())?;
    let total = packed * height;
    let mut ring = room::<u32>(total.next_power_of_two().min(1 << 20))?;
    let around = ring.len() - 1;
    let mut line: Vec<u32> = Vec::new();
    line.try_reserve_exact(width.max(packed)).map_err(|_| Error::NO_MEMORY)?;
    let (mut at, mut y) = (0, 0);
    while at < total {
        let x = at - y * packed;
        let group = &groups[map.get((y >> size) * across + (x >> size)).map_or(0, |&group| group as usize)];
        // Точки до конца клетки — тем же кодом.
        let end = at + (((x >> size) + 1) << size).min(packed) - x;
        while at < end {
            let (dot, count, back) = command(bits, group, packed, at, &recent)?;
            if bits.over() {
                return Ok(()); // файл оборвался: покажем то, что есть
            }
            for _ in 0..count.min(total - at) {
                let dot = if back == 0 { dot } else { ring[(at - back) & around] };
                ring[at & around] = dot;
                if recent_bits != 0 {
                    recent[(dot.wrapping_mul(0x1E35_A7BD) >> (32 - recent_bits)) as usize] = dot;
                }
                line.push(dot);
                at += 1;
                if line.len() == packed {
                    for change in changes.iter_mut().rev().flatten() {
                        change.undo(y, &mut line)?;
                    }
                    if !row(&line) {
                        return Ok(());
                    }
                    line.clear();
                    y += 1;
                }
            }
        }
    }
    Ok(())
}
/// Длина или расстояние: чем больше, тем больше уточняющих разрядов.
fn far(bits: &mut Stream, sign: usize) -> usize {
    if sign < 4 {
        return sign + 1;
    }
    let more = (sign - 2) >> 1;
    ((2 + (sign & 1)) << more) + bits.take(more as u32) as usize + 1
}
fn small(bits: &mut Stream, width: usize, height: usize) -> Result<Vec<u32>> {
    let mut all = room::<u32>(width * height)?;
    let mut lines = all.chunks_exact_mut(width);
    image(bits, width, height, false, &mut |line| {
        lines.next().is_some_and(|to| {
            to.copy_from_slice(line);
            true
        })
    })?;
    Ok(all)
}

/// Разобрать поток точек ARGB. Файл оборвался — строк будет меньше.
pub fn pixels(data: &[u8], width: usize, height: usize, row: Row) -> Result {
    image(&mut Bits::new(data), width, height, true, row)
}
