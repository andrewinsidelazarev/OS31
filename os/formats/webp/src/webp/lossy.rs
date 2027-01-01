//! WebP с потерями — один кадр видео VP8 (RFC 6386).
//!
//! Картинка разбита на клетки 16×16. Каждая сначала предсказана по соседям сверху и слева, а записана только разница — волнами, как в JPEG.
//! Яркость хранится полной, цвет — вдвое реже. После этого границы клеток сглаживаются. Предсказывать надо по несглаженным точкам, поэтому
//! сглаживание идёт на ряд позже, а нижние строки ряда отдаются только вместе со следующим.
use super::tables::{AC, CHANGES, COEFFICIENTS, DC, MODES};
use os::codec::room;
use os::{Error, Result, alloc::vec::Vec};

/// Разряды, у каждого из которых своя вероятность быть нулём: `p` из 256.
struct Guess<'a> {
    data: &'a [u8],
    value: u32,
    range: u32,
    /// Столько разрядов в запасе; меньше нуля — пора взять ещё.
    spare: i32,
    /// Столько байтов взято за концом данных.
    past: u32,
}
impl<'a> Guess<'a> {
    fn new(data: &'a [u8]) -> Guess<'a> {
        Guess { data, value: 0, range: 255, spare: -8, past: 0 }
    }
    #[inline]
    fn bit(&mut self, p: u8) -> bool {
        if self.spare < 0 {
            while self.spare <= 16 {
                let byte = self.data.split_off_first().copied().unwrap_or_else(|| {
                    self.past = self.past.saturating_add(1);
                    0
                });
                self.value = self.value << 8 | u32::from(byte);
                self.spare += 8;
            }
        }
        let split = 1 + (((self.range - 1) * u32::from(p)) >> 8);
        let one = self.value >= split << self.spare;
        if one {
            self.value -= split << self.spare;
            self.range -= split;
        } else {
            self.range = split;
        }
        let shift = self.range.leading_zeros() - 24;
        self.range <<= shift;
        self.spare -= shift as i32;
        one
    }
    fn yes(&mut self) -> bool {
        self.bit(128)
    }
    fn number(&mut self, bits: u32) -> i32 {
        (0..bits).fold(0, |value, _| value << 1 | i32::from(self.yes()))
    }
    fn signed(&mut self, bits: u32) -> i32 {
        let value = self.number(bits);
        if self.yes() { -value } else { value }
    }
    /// Число со знаком, если оно записано.
    fn maybe(&mut self, bits: u32) -> i32 {
        if self.yes() { self.signed(bits) } else { 0 }
    }
    /// Данные кончились, и давно: дальше только выдумывать.
    fn over(&self) -> bool {
        self.past > 6
    }
}

/// Шаги яркости: [среднее, волны].
type Steps = [i32; 2];
/// Как сглаживать клетку: предел, внутренний предел, с какой разницы граница считается настоящей.
#[derive(Clone, Copy, Default)]
struct Smooth {
    limit: i32,
    inner: i32,
    sharp: i32,
}
#[derive(Clone, Copy, Default)]
struct Segment {
    y: Steps,
    y2: Steps,
    uv: Steps,
    /// Для клеток, предсказанных целиком, и для разбитых на квадраты 4×4.
    smooth: [Smooth; 2],
}

/// Что помнят о соседней клетке: у каких её крайних квадратов были волны и как они предсказаны.
#[derive(Clone, Copy, Default)]
struct Side {
    y: [bool; 4],
    uv: [[bool; 2]; 2],
    dc: bool,
    modes: [u8; 4],
}

/// Последний ряд клеток и тот, что над ним. По вертикали: 16 строк прошлого ряда, 16 нынешнего (у цвета — по 8).
struct Plane {
    points: Vec<u8>,
    stride: usize,
    /// Нижняя строка прошлого ряда до сглаживания.
    top: Vec<u8>,
    size: usize,
}
impl Plane {
    fn new(cells: usize, size: usize) -> Result<Plane> {
        let stride = cells * size;
        let mut top = room(stride)?;
        top.fill(127);
        Ok(Plane { points: room(stride * size * 2)?, stride, top, size })
    }
    /// Точка нынешнего ряда.
    fn at(&self, x: usize, y: usize) -> usize {
        (self.size + y) * self.stride + x
    }
    /// Клетка вместе с соседями сверху и слева: так её удобно предсказывать.
    fn take(&self, cell: usize, row: usize) -> Block {
        let mut b = Block { points: [0; 17 * WIDE] };
        let (size, from) = (self.size, cell * self.size);
        b.points[1..=size].copy_from_slice(&self.top[from..from + size]);
        b.points[0] = match (cell, row) {
            (_, 0) => 127,
            (0, _) => 129,
            _ => self.top[from - 1],
        };
        for y in 0..size {
            b.points[(y + 1) * WIDE] = if cell == 0 { 129 } else { self.points[self.at(from - 1, y)] };
        }
        b
    }
    fn put(&mut self, cell: usize, b: &Block) {
        for y in 0..self.size {
            let at = self.at(cell * self.size, y);
            self.points[at..at + self.size].copy_from_slice(&b.points[(y + 1) * WIDE + 1..][..self.size]);
        }
    }
    /// Ряд собран: запомнить его нижнюю строку, пока её не сгладили.
    fn keep(&mut self) {
        let from = self.at(0, self.size - 1);
        self.top.copy_from_slice(&self.points[from..from + self.stride]);
    }
    /// Нынешний ряд становится прошлым.
    fn next(&mut self) {
        let half = self.stride * self.size;
        self.points.copy_within(half.., 0);
    }
}

const WIDE: usize = 32;
struct Block {
    points: [u8; 17 * WIDE],
}
fn level(value: i32) -> u8 {
    value.clamp(0, 255) as u8
}
impl Block {
    /// Предсказать квадрат `size`×`size` целиком: 0 — средним, 1 — плавным переходом, 2 — сверху, 3 — слева.
    fn whole(&mut self, mode: u8, size: usize, top: bool, left: bool) {
        let above: [u8; 16] = core::array::from_fn(|x| self.points[1 + x]);
        let before: [u8; 16] = core::array::from_fn(|y| self.points[(y + 1) * WIDE]);
        let corner = i32::from(self.points[0]);
        let sum = |side: &[u8; 16], there: bool| if there { side[..size].iter().map(|&v| u32::from(v)).sum() } else { 0 };
        let count = (u32::from(top) + u32::from(left)) * size as u32;
        let same = if count == 0 { 128 } else { ((sum(&above, top) + sum(&before, left) + count / 2) / count) as u8 };
        for y in 0..size {
            let line = &mut self.points[(y + 1) * WIDE + 1..][..size];
            match mode {
                0 => line.fill(same),
                1 => line.iter_mut().zip(&above).for_each(|(to, &up)| *to = level(i32::from(before[y]) + i32::from(up) - corner)),
                2 => line.copy_from_slice(&above[..size]),
                _ => line.fill(before[y]),
            }
        }
    }
    /// Предсказать квадрат 4×4 с левым верхним углом в `x`, `y`.
    fn quarter(&mut self, mode: u8, x: usize, y: usize) {
        let at = y * WIDE + x; // точка слева сверху от квадрата
        let up = |i: usize| i32::from(self.points[at + i]);
        let side = |i: usize| i32::from(self.points[at + i * WIDE]);
        // Соседи подряд: слева снизу вверх, угол, сверху слева направо. Угол — четвёртый.
        let edge: [i32; 13] = core::array::from_fn(|i| if i < 4 { side(4 - i) } else { up(i - 4) });
        let two = |i: usize| (edge[i] + edge[i + 1] + 1) >> 1;
        let three = |i: usize| (edge[i - 1] + 2 * edge[i] + edge[i + 1] + 2) >> 2; // среднее вокруг i
        let value = |x: usize, y: usize| match mode {
            0 => (edge[..4].iter().sum::<i32>() + edge[5..9].iter().sum::<i32>() + 4) >> 3,
            1 => edge[5 + x] + edge[3 - y] - edge[4],
            2 => three(5 + x),
            3 if y == 3 => (edge[1] + 3 * edge[0] + 2) >> 2,
            3 => three(3 - y),
            4 => three(4 + x - y), // вниз вправо
            5 => match (2 * x as i32) - y as i32 {
                n if n >= 0 && n & 1 == 0 => two(4 + n as usize / 2),
                n if n >= 0 => three(4 + n as usize / 2 + 1),
                -1 => three(4),
                _ => three(5 - y),
            },
            6 if x + y == 6 => (edge[11] + 3 * edge[12] + 2) >> 2, // вниз влево
            6 => three(6 + x + y),
            7 => match (x, y) {
                (3, 2) => three(10),
                (3, 3) => three(11),
                _ if y & 1 == 0 => two(5 + x + y / 2),
                _ => three(6 + x + y / 2),
            },
            8 => match (2 * y as i32) - x as i32 {
                n if n >= 0 && n & 1 == 0 => two(3 - n as usize / 2),
                n if n >= 0 => three(3 - n as usize / 2),
                -1 => three(4),
                _ => three(3 + x),
            },
            _ => match x + 2 * y {
                n @ 0..=4 if n & 1 == 0 => two(2 - n / 2),
                n @ 0..=3 => three(2 - n / 2),
                5 => (edge[1] + 3 * edge[0] + 2) >> 2,
                _ => edge[0],
            },
        };
        let square: [u8; 16] = core::array::from_fn(|i| level(value(i & 3, i >> 2)));
        for (y, line) in square.chunks_exact(4).enumerate() {
            self.points[at + (y + 1) * WIDE + 1..][..4].copy_from_slice(line);
        }
    }
    /// Прибавить разницу, записанную волнами.
    fn add(&mut self, waves: &[i32], x: usize, y: usize) {
        if waves[1..16].iter().all(|&w| w == 0) {
            if waves[0] != 0 {
                let same = (waves[0] + 4) >> 3;
                (0..4).for_each(|row| self.points[(y + row + 1) * WIDE + x + 1..][..4].iter_mut().for_each(|to| *to = level(i32::from(*to) + same)));
            }
            return;
        }
        let (less, more) = (|v: i32| (v * 35468) >> 16, |v: i32| ((v * 20091) >> 16) + v); // умножить на √2·sin 22,5° и √2·cos 22,5°
        let turn = |v: [i32; 4], round: i32| {
            let (a, b) = (v[0] + round + v[2], v[0] + round - v[2]);
            let (c, d) = (less(v[1]) - more(v[3]), more(v[1]) + less(v[3]));
            [a + d, b + c, b - c, a - d]
        };
        let columns: [[i32; 4]; 4] = core::array::from_fn(|i| turn([waves[i], waves[4 + i], waves[8 + i], waves[12 + i]], 0));
        for row in 0..4 {
            let sums = turn([columns[0][row], columns[1][row], columns[2][row], columns[3][row]], 4);
            let line = &mut self.points[(y + row + 1) * WIDE + x + 1..][..4];
            line.iter_mut().zip(sums).for_each(|(to, sum)| *to = level(i32::from(*to) + (sum >> 3)));
        }
    }
}

/// Сгладить границу: `step` — через сколько лежит точка по другую её сторону, `along` — следующая точка вдоль неё.
#[derive(Clone, Copy)]
struct Edge {
    at: usize,
    step: usize,
    along: usize,
    count: usize,
}
fn small(value: i32) -> i32 {
    value.clamp(-128, 127)
}
impl Edge {
    fn simple(self, p: &mut [u8], limit: i32) {
        for i in 0..self.count {
            let at = self.at + i * self.along;
            let v = |k: usize| i32::from(p[at + k * self.step - 2 * self.step]);
            let [p1, p0, q0, q1] = [v(0), v(1), v(2), v(3)];
            if 4 * (p0 - q0).abs() + (p1 - q1).abs() <= 2 * limit + 1 {
                self.two(p, at, [p1, p0, q0, q1]);
            }
        }
    }
    fn two(self, p: &mut [u8], at: usize, [p1, p0, q0, q1]: [i32; 4]) {
        let a = 3 * (q0 - p0) + small(p1 - q1);
        p[at - self.step] = level(p0 + (small(a + 3) >> 3));
        p[at] = level(q0 - (small(a + 4) >> 3));
    }
    /// `wide` — граница между клетками: там сглаживаются по три точки с каждой стороны, внутри клетки — по две.
    fn normal(self, p: &mut [u8], limit: i32, smooth: Smooth, wide: bool) {
        for i in 0..self.count {
            let (at, step) = (self.at + i * self.along, self.step);
            let v = |k: usize| i32::from(p[at + k * step - 4 * step]);
            let [p3, p2, p1, p0, q0, q1, q2, q3] = [v(0), v(1), v(2), v(3), v(4), v(5), v(6), v(7)];
            let near = |a: i32, b: i32| (a - b).abs() <= smooth.inner;
            if 4 * (p0 - q0).abs() + (p1 - q1).abs() > 2 * limit + 1
                || !(near(p3, p2) && near(p2, p1) && near(p1, p0) && near(q3, q2) && near(q2, q1) && near(q1, q0))
            {
                continue;
            }
            if (p1 - p0).abs() > smooth.sharp || (q1 - q0).abs() > smooth.sharp {
                self.two(p, at, [p1, p0, q0, q1]);
            } else if wide {
                let a = small(3 * (q0 - p0) + small(p1 - q1));
                let part = |k: i32| (k * a + 63) >> 7;
                p[at - 3 * step] = level(p2 + part(9));
                p[at - 2 * step] = level(p1 + part(18));
                p[at - step] = level(p0 + part(27));
                p[at] = level(q0 - part(27));
                p[at + step] = level(q1 - part(18));
                p[at + 2 * step] = level(q2 - part(9));
            } else {
                let a = 3 * (q0 - p0);
                let (a1, a2) = (small(a + 4) >> 3, small(a + 3) >> 3);
                let a3 = (a1 + 1) >> 1;
                p[at - 2 * step] = level(p1 + a3);
                p[at - step] = level(p0 + a2);
                p[at] = level(q0 - a1);
                p[at + step] = level(q1 - a3);
            }
        }
    }
}

pub struct Frame<'a> {
    pub width: usize,
    pub height: usize,
    cells: (usize, usize),
    head: Guess<'a>,
    parts: Vec<Guess<'a>>,
    segments: [Segment; 4],
    /// Вероятности номера вида клетки; `None` — все одного вида.
    pick: Option<[u8; 3]>,
    simple: bool,
    smooth: bool,
    waves: [[[[u8; 11]; 3]; 8]; 4],
    /// Вероятность того, что у клетки есть разница с предсказанием.
    skip: Option<u8>,
}

impl<'a> Frame<'a> {
    pub fn new(data: &'a [u8]) -> Result<Frame<'a>> {
        let &[t0, t1, t2, 0x9D, 0x01, 0x2A, w0, w1, h0, h1, ref data @ ..] = data else { return Err(Error::BAD_VALUE) };
        let tag = u32::from_le_bytes([t0, t1, t2, 0]);
        let (width, height) = (usize::from(u16::from_le_bytes([w0, w1]) & 0x3FFF), usize::from(u16::from_le_bytes([h0, h1]) & 0x3FFF));
        let size = (tag >> 5) as usize;
        if tag & 1 != 0 || width == 0 || height == 0 || size > data.len() {
            return Err(Error::BAD_VALUE);
        }
        let (head, mut data) = data.split_at(size);
        let mut head = Guess::new(head);
        head.number(2); // цвета и ограничение точек: другими не бывают
        // Виды клеток: у каждого свои шаги яркости и сглаживание.
        let (mut quants, mut levels, mut exact, mut pick) = ([0; 4], [0; 4], false, None);
        let kinds = head.yes();
        if kinds {
            let map = head.yes();
            if head.yes() {
                exact = head.yes();
                quants = core::array::from_fn(|_| head.maybe(7));
                levels = core::array::from_fn(|_| head.maybe(6));
            }
            if map {
                pick = Some(core::array::from_fn(|_| if head.yes() { head.number(8) as u8 } else { 255 }));
            }
        }
        let (simple, base_level, sharpness) = (head.yes(), head.number(6), head.number(3));
        let (mut whole, mut split) = (0, 0); // поправки уровня: для всех клеток и для разбитых на квадраты
        if head.yes() && head.yes() {
            let changes: [i32; 8] = core::array::from_fn(|_| head.maybe(6));
            (whole, split) = (changes[0], changes[4]);
        }
        let count = 1 << head.number(2);
        let base = head.number(7);
        let [y_dc, y2_dc, y2_ac, uv_dc, uv_ac] = core::array::from_fn(|_| head.maybe(4));
        let segments = core::array::from_fn(|i| {
            let from = |own: i32, all: i32| {
                if !kinds {
                    all
                } else if exact {
                    own
                } else {
                    own + all
                }
            };
            let q = from(quants[i], base);
            let dc = |more: i32, most: i32| i32::from(DC[(q + more).clamp(0, most) as usize]);
            let ac = |more: i32| i32::from(AC[(q + more).clamp(0, 127) as usize]);
            let smooth = [whole, whole + split].map(|more| {
                let level = (from(levels[i], base_level) + more).clamp(0, 63);
                if level == 0 {
                    return Smooth::default();
                }
                let mut inner = level;
                if sharpness > 0 {
                    inner = (inner >> if sharpness > 4 { 2 } else { 1 }).min(9 - sharpness);
                }
                let inner = inner.max(1);
                Smooth { limit: 2 * level + inner, inner, sharp: i32::from(level >= 40) + i32::from(level >= 15) }
            });
            Segment { y: [dc(y_dc, 127), ac(0)], y2: [dc(y2_dc, 127) * 2, (ac(y2_ac) * 101_581 >> 16).max(8)], uv: [dc(uv_dc, 117), ac(uv_ac)], smooth }
        });
        head.yes();
        let mut waves = COEFFICIENTS;
        for (kind, kinds) in waves.iter_mut().enumerate() {
            for (band, bands) in kinds.iter_mut().enumerate() {
                for (near, questions) in bands.iter_mut().enumerate() {
                    for (question, p) in questions.iter_mut().enumerate() {
                        if head.bit(CHANGES[kind][band][near][question]) {
                            *p = head.number(8) as u8;
                        }
                    }
                }
            }
        }
        let skip = if head.yes() { Some(head.number(8) as u8) } else { None };
        if head.over() {
            return Err(Error::BAD_VALUE);
        }
        // Волны клеток разложены по частям: ряд — в первую, следующий — во вторую и так по кругу.
        let sizes = data.split_off(..(count - 1) * 3).ok_or(Error::BAD_VALUE)?;
        let mut parts = Vec::new();
        parts.try_reserve_exact(count).map_err(|_| Error::NO_MEMORY)?;
        for size in sizes.chunks_exact(3) {
            let size = u32::from_le_bytes([size[0], size[1], size[2], 0]) as usize;
            parts.push(Guess::new(data.split_off(..size.min(data.len())).unwrap_or(&[])));
        }
        parts.push(Guess::new(data));
        Ok(Frame { width, height, cells: (width.div_ceil(16), height.div_ceil(16)), head, parts, segments, pick, simple, smooth: base_level > 0, waves, skip })
    }

    /// Разобрать точки. `row` получает каждую строку — по три байта на точку — и отвечает, нужны ли ещё.
    pub fn read(mut self, row: &mut dyn FnMut(&mut [u8]) -> bool) -> Result {
        let (across, down) = self.cells;
        let (mut y, mut u, mut v) = (Plane::new(across, 16)?, Plane::new(across, 8)?, Plane::new(across, 8)?);
        let mut above = room::<Side>(across)?;
        let mut smooth = room::<(Smooth, bool)>(across)?;
        let mut line = room::<u8>(self.width * 3)?;
        let mut mixed = room::<[u16; 2]>(self.width.div_ceil(2))?;
        let count = self.parts.len();
        let mut shown = 0;
        for number in 0..down {
            let mut left = Side::default();
            for cell in 0..across {
                smooth[cell] = self.cell(number, cell, number % count, &mut above[cell], &mut left, [&mut y, &mut u, &mut v]);
                if self.head.over() || self.parts[number % count].over() {
                    return Ok(()); // файл оборвался: покажем то, что есть
                }
            }
            [&mut y, &mut u, &mut v].into_iter().for_each(Plane::keep);
            if self.smooth {
                smooth.iter().enumerate().for_each(|(cell, &how)| self.round(cell, number, how, [&mut y, &mut u, &mut v]));
            }
            // Нижние восемь строк ещё изменит сглаживание следующего ряда.
            let ready = if number + 1 == down { self.height } else { number * 16 + 8 };
            for at in shown..ready {
                let inside = |at: usize, size: usize| (at + size) - number * size; // строка картинки — в строку рядов
                let (near, far) = (at / 2, if at & 1 == 0 { (at / 2).saturating_sub(1) } else { (at / 2 + 1).min((self.height - 1) / 2) });
                for (k, plane) in [&u, &v].into_iter().enumerate() {
                    let line = |at: usize| &plane.points[inside(at, 8) * plane.stride..][..mixed.len()];
                    let (near, far) = (line(near), line(far));
                    mixed.iter_mut().zip(near.iter().zip(far)).for_each(|(to, (&near, &far))| to[k] = u16::from(near) * 3 + u16::from(far));
                }
                colors(&y.points[inside(at, 16) * y.stride..], &mixed, &mut line);
                if !row(&mut line) {
                    return Ok(());
                }
            }
            shown = ready;
            [&mut y, &mut u, &mut v].into_iter().for_each(Plane::next);
        }
        Ok(())
    }

    /// Одна клетка: как предсказана, разница с предсказанием, готовые точки. Возвращает, как её сгладить.
    fn cell(&mut self, row: usize, cell: usize, part: usize, above: &mut Side, left: &mut Side, [y, u, v]: [&mut Plane; 3]) -> (Smooth, bool) {
        let head = &mut self.head;
        let segment = self.pick.map_or(0, |p| if head.bit(p[0]) { 2 + usize::from(head.bit(p[2])) } else { usize::from(head.bit(p[1])) });
        let segment = self.segments[segment];
        let empty = self.skip.is_some_and(|p| head.bit(p));
        let split = !head.bit(145);
        let mut modes = [0; 16];
        if split {
            for (i, to) in modes.iter_mut().enumerate() {
                let (x, y) = (i & 3, i >> 2);
                *to = mode(head, &MODES[usize::from(above.modes[x])][usize::from(left.modes[y])]);
                (above.modes[x], left.modes[y]) = (*to, *to);
            }
        } else {
            let mode = if head.bit(156) {
                if head.bit(128) { 1 } else { 3 }
            } else if head.bit(163) {
                2
            } else {
                0
            };
            (modes[0], above.modes, left.modes) = (mode, [mode; 4], [mode; 4]);
        }
        let color = if !head.bit(142) {
            0
        } else if !head.bit(114) {
            2
        } else if head.bit(183) {
            1
        } else {
            3
        };

        let mut waves = [0i32; 384];
        let mut some = false;
        if empty {
            let dc = |side: &Side| Side { dc: side.dc && split, modes: side.modes, ..Side::default() };
            (*above, *left) = (dc(above), dc(left));
        } else {
            some = self.waves(part, split, &segment, above, left, &mut waves);
        }

        let mut b = y.take(cell, row);
        if split {
            // Над правой частью клетки — нижняя строка её соседа справа сверху; у нижних квадратов — она же.
            let from = (cell + 1) * 16;
            let right: [u8; 4] = core::array::from_fn(|i| *y.top.get(from + i).unwrap_or(&y.top[from - 1]));
            (0..4).for_each(|row| b.points[row * 4 * WIDE + 17..][..4].copy_from_slice(&right));
            for i in 0..16 {
                let (x, y) = ((i & 3) * 4, (i >> 2) * 4);
                b.quarter(modes[i], x, y);
                b.add(&waves[i * 16..][..16], x, y);
            }
        } else {
            b.whole(modes[0], 16, row > 0, cell > 0);
            (0..16).for_each(|i| b.add(&waves[i * 16..][..16], (i & 3) * 4, (i >> 2) * 4));
        }
        y.put(cell, &b);
        for (k, plane) in [u, v].into_iter().enumerate() {
            let mut b = plane.take(cell, row);
            b.whole(color, 8, row > 0, cell > 0);
            (0..4).for_each(|i| b.add(&waves[256 + k * 64 + i * 16..][..16], (i & 1) * 4, (i >> 1) * 4));
            plane.put(cell, &b);
        }
        (segment.smooth[usize::from(split)], split || some)
    }

    /// Волны всех квадратов клетки. Возвращает, есть ли среди них хоть одна.
    fn waves(&mut self, part: usize, split: bool, segment: &Segment, above: &mut Side, left: &mut Side, to: &mut [i32; 384]) -> bool {
        let (from, tables) = (&mut self.parts[part], &self.waves);
        let mut some = false;
        let (mut first, mut kind) = (0, 3);
        if !split {
            // Средние шестнадцати квадратов записаны отдельно — своими волнами.
            let mut averages = [0; 16];
            let count = square(from, &tables[1], usize::from(above.dc) + usize::from(left.dc), segment.y2, 0, &mut averages);
            (above.dc, left.dc) = (count > 0, count > 0);
            gather(&averages, to);
            (first, kind) = (1, 0);
            some |= to.iter().any(|&w| w != 0);
        }
        for (i, waves) in to[..256].chunks_exact_mut(16).enumerate() {
            let (up, side) = (&mut above.y[i & 3], &mut left.y[i >> 2]);
            let there = square(from, &tables[kind], usize::from(*up) + usize::from(*side), segment.y, first, waves) > first;
            (*up, *side) = (there, there);
            some |= there;
        }
        for (i, waves) in to[256..].chunks_exact_mut(16).enumerate() {
            let (up, side) = (&mut above.uv[i >> 2][i & 1], &mut left.uv[i >> 2][i >> 1 & 1]);
            let there = square(from, &tables[2], usize::from(*up) + usize::from(*side), segment.uv, 0, waves) > 0;
            (*up, *side) = (there, there);
            some |= there;
        }
        some
    }

    /// Сгладить границы клетки.
    fn round(&self, cell: usize, row: usize, (smooth, inside): (Smooth, bool), [y, u, v]: [&mut Plane; 3]) {
        if smooth.limit == 0 {
            return;
        }
        let planes = if self.simple { [Some(y), None, None] } else { [Some(y), Some(u), Some(v)] };
        for plane in planes.into_iter().flatten() {
            let (size, stride, corner) = (plane.size, plane.stride, plane.at(cell * plane.size, 0));
            for down in [false, true] {
                for k in (0..size).step_by(4) {
                    let there = if k > 0 {
                        inside
                    } else if down {
                        row > 0
                    } else {
                        cell > 0
                    };
                    if !there {
                        continue;
                    }
                    let edge = if down {
                        Edge { at: corner + k * stride, step: stride, along: 1, count: size }
                    } else {
                        Edge { at: corner + k, step: 1, along: stride, count: size }
                    };
                    let limit = smooth.limit + if k == 0 { 4 } else { 0 };
                    if self.simple { edge.simple(&mut plane.points, limit) } else { edge.normal(&mut plane.points, limit, smooth, k == 0) }
                }
            }
        }
    }
}

/// Как предсказан квадрат 4×4.
fn mode(from: &mut Guess, p: &[u8; 9]) -> u8 {
    if !from.bit(p[0]) {
        0
    } else if !from.bit(p[1]) {
        1
    } else if !from.bit(p[2]) {
        2
    } else if !from.bit(p[3]) {
        if !from.bit(p[4]) { 3 } else { 4 + u8::from(from.bit(p[5])) }
    } else if !from.bit(p[6]) {
        6
    } else if !from.bit(p[7]) {
        7
    } else {
        8 + u8::from(from.bit(p[8]))
    }
}

/// Волны одного квадрата, начиная с `first`. Возвращает, на какой они кончились.
fn square(from: &mut Guess, tables: &[[[u8; 11]; 3]; 8], near: usize, steps: Steps, first: usize, to: &mut [i32]) -> usize {
    const BANDS: [usize; 17] = [0, 1, 2, 3, 6, 4, 5, 6, 6, 6, 6, 6, 6, 6, 6, 7, 0];
    const ORDER: [usize; 16] = [0, 1, 4, 8, 5, 2, 3, 6, 9, 12, 13, 10, 7, 11, 14, 15];
    let mut p = &tables[BANDS[first]][near];
    let mut n = first;
    while n < 16 {
        if !from.bit(p[0]) {
            return n; // прошлая волна была последней
        }
        while !from.bit(p[1]) {
            n += 1;
            if n == 16 {
                return 16;
            }
            p = &tables[BANDS[n]][0];
        }
        let value = if from.bit(p[2]) { large(from, p) } else { 1 };
        p = &tables[BANDS[n + 1]][if value > 1 { 2 } else { 1 }];
        let value = if from.yes() { -value } else { value };
        to[ORDER[n]] = i32::from((value * steps[usize::from(n > 0)]) as i16);
        n += 1;
    }
    16
}
fn large(from: &mut Guess, p: &[u8; 11]) -> i32 {
    if !from.bit(p[3]) {
        return if from.bit(p[4]) { 3 + i32::from(from.bit(p[5])) } else { 2 };
    }
    if !from.bit(p[6]) {
        return if from.bit(p[7]) { 7 + 2 * i32::from(from.bit(165)) + i32::from(from.bit(145)) } else { 5 + i32::from(from.bit(159)) };
    }
    const MORE: [&[u8]; 4] = [&[173, 148, 140], &[176, 155, 140, 135], &[180, 157, 141, 134, 130], &[254, 254, 243, 230, 196, 177, 153, 140, 133, 130, 129]];
    let high = usize::from(from.bit(p[8]));
    let kind = 2 * high + usize::from(from.bit(p[9 + high]));
    MORE[kind].iter().fold(0, |value, &p| value << 1 | i32::from(from.bit(p))) + 3 + (8 << kind)
}
/// Средние шестнадцати квадратов — из их волн.
fn gather(from: &[i32; 16], to: &mut [i32; 384]) {
    let turn = |v: [i32; 4], round: i32| {
        let (a, b, c, d) = (v[0] + round + v[3], v[1] + v[2], v[1] - v[2], v[0] + round - v[3]);
        [a + b, d + c, a - b, d - c]
    };
    let columns: [[i32; 4]; 4] = core::array::from_fn(|i| turn([from[i], from[4 + i], from[8 + i], from[12 + i]], 0));
    for row in 0..4 {
        let sums = turn([columns[0][row], columns[1][row], columns[2][row], columns[3][row]], 3);
        (0..4).for_each(|x| to[(row * 4 + x) * 16] = i32::from((sums[x] >> 3) as i16));
    }
}

/// Строка яркости и вдвое более редкая строка цвета (уже смешанная из двух соседних) — в красный, зелёный, синий.
fn colors(light: &[u8], mixed: &[[u16; 2]], to: &mut [u8]) {
    let part = |value: i32, share: i32| (value * share) >> 8;
    let level = |value: i32| (value >> 6).clamp(0, 255) as u8;
    for (x, (to, &light)) in to.chunks_exact_mut(3).zip(light).enumerate() {
        let near = mixed[x / 2];
        let far = mixed[if x & 1 == 0 { (x / 2).saturating_sub(1) } else { (x / 2 + 1).min(mixed.len() - 1) }];
        let [u, v] = [0, 1].map(|k| (i32::from(near[k]) * 3 + i32::from(far[k]) + 8) >> 4);
        let light = part(light.into(), 19077);
        to[0] = level(light + part(v, 26149) - 14234);
        to[1] = level(light - part(u, 6419) - part(v, 13320) + 8708);
        to[2] = level(light + part(u, 33050) - 17685);
    }
}
