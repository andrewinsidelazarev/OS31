//! Подгонка: строки картинки приходят по порядку сверху вниз, а складываются готовые точки RGB565 нужного размера.
//!
//! Уменьшение — усреднением, увеличение — плавными переходами; полосы на ровных переходах цвета убирает мелкий узор (дизеринг).
use crate::room;
use os::{Error, Result, alloc::vec::Vec};

/// Что просил клиент. Ширина и высота 0 — как в файле.
#[derive(Clone, Copy)]
pub struct Wish {
    pub width: usize,
    pub height: usize,
    /// Заполнить весь размер, лишнее обрезать; иначе — поместить целиком.
    pub cover: bool,
    /// Цвет под прозрачным.
    pub under: [u8; 3],
}

/// Готовая картинка: точки RGB565, строка дополнена до 4 байтов.
#[derive(Default)]
pub struct Picture {
    pub pixels: Vec<u8>,
    pub width: usize,
    pub height: usize,
    pub source: (usize, usize),
    /// В картинке есть прозрачное.
    pub clear: bool,
}
impl Picture {
    pub fn stride(&self) -> usize {
        self.width.div_ceil(2) * 4
    }
    /// Повернуть и отразить так, как просит Exif: число от 1 до 8.
    pub fn turned(self, turn: u8) -> Result<Picture> {
        if turn <= 1 {
            return Ok(self);
        }
        let swap = turn >= 5;
        let across = |(a, b): (usize, usize)| if swap { (b, a) } else { (a, b) };
        let (width, height) = across((self.width, self.height));
        let mut to = Picture { pixels: Vec::new(), width, height, source: across(self.source), clear: self.clear };
        let (stride, from) = (to.stride(), self.stride());
        to.pixels = room(stride * height)?;
        for (y, line) in to.pixels.chunks_exact_mut(stride).enumerate() {
            for (x, dot) in line.chunks_exact_mut(2).take(width).enumerate() {
                let (mut u, mut v) = across((x, y));
                if matches!(turn, 2 | 3 | 7 | 8) {
                    u = self.width - 1 - u;
                }
                if matches!(turn, 3 | 4 | 6 | 7) {
                    v = self.height - 1 - v;
                }
                dot.copy_from_slice(&self.pixels[v * from + u * 2..][..2]);
            }
        }
        Ok(to)
    }
}

/// Из каких исходных точек и с какими весами складывается каждая точка результата, по одной стороне.
#[derive(Default)]
struct Axis {
    /// Столько исходных точек самое большее складывается в одну.
    taps: usize,
    first: Vec<u32>,
    count: Vec<u32>,
    weight: Vec<i16>,
}

fn floor(x: f64) -> i32 {
    let whole = x as i32;
    if f64::from(whole) > x { whole - 1 } else { whole }
}
fn ceil(x: f64) -> i32 {
    -floor(-x)
}

impl Axis {
    /// `size` исходных точек от `from` ложатся в `out` точек результата. Чем дальше исходная от середины своей точки, тем меньше её вес.
    fn new(all: usize, out: usize, from: f64, size: f64) -> Result<Axis> {
        let step = size / out as f64;
        let reach = step.max(1.0);
        let taps = ceil(reach) as usize * 2 + 1;
        let mut a = Axis { taps, first: room(out)?, count: room(out)?, weight: room(out.checked_mul(taps).ok_or(Error::TOO_BIG)?)? };
        for (i, weights) in a.weight.chunks_exact_mut(taps).enumerate() {
            let middle = from + (i as f64 + 0.5) * step;
            let weigh = |k: i32| {
                let away = f64::from(k) + 0.5 - middle;
                (1.0 - away.max(-away) / reach).max(0.0)
            };
            let mut first = floor(middle - reach).clamp(0, all as i32 - 1);
            let mut last = ceil(middle + reach).min(all as i32);
            while first < last - 1 && weigh(first) <= 0.0 {
                first += 1;
            }
            while last > first + 1 && weigh(last - 1) <= 0.0 {
                last -= 1;
            }
            let last = last.max(first + 1).min(first + taps as i32);
            let sum: f64 = (first..last).map(weigh).sum();
            let (mut left, mut best) = (16384, 0);
            for (n, k) in (first..last).enumerate() {
                let whole = if sum > 0.0 { (weigh(k) / sum * 16384.0) as i16 } else { 0 };
                weights[n] = whole;
                left -= whole;
                if whole > weights[best] {
                    best = n;
                }
            }
            weights[best] += left; // веса вместе — ровно единица: белое останется белым
            a.first[i] = first as u32;
            a.count[i] = (last - first) as u32;
        }
        Ok(a)
    }
}

pub struct Fit {
    wish: Wish,
    out: Picture,
    scale: f64,
    /// Какая часть файла нужна: откуда и сколько.
    from: (f64, f64),
    part: (f64, f64),
    across: Axis,
    down: Axis,
    /// Последние строки, уже нужной ширины.
    lines: Vec<u8>,
    sum: Vec<i32>,
    taken: usize,
    next: usize,
}
impl Fit {
    pub fn new(wish: Wish) -> Fit {
        Fit {
            wish,
            out: Picture::default(),
            scale: 1.0,
            from: (0.0, 0.0),
            part: (0.0, 0.0),
            across: Axis::default(),
            down: Axis::default(),
            lines: Vec::new(),
            sum: Vec::new(),
            taken: 0,
            next: 0,
        }
    }
    /// Снимок потом ещё повернут: просить надо повёрнутый размер.
    pub fn turn(&mut self, how: u8) {
        if how >= 5 {
            core::mem::swap(&mut self.wish.width, &mut self.wish.height);
        }
    }
    /// Сколько точек в файле. `drawn` — их там нет вовсе, картинку рисуют любого размера.
    pub fn size(&mut self, width: usize, height: usize, drawn: bool) -> Result {
        // Четверть миллиарда точек — больше, чем у любого снимка. Файл в сотню байтов может назвать и триллион: разбирать его пришлось бы часами.
        if !drawn && width as u64 * height as u64 > 1 << 28 {
            return Err(Error::TOO_BIG);
        }
        self.out.source = (width, height);
        self.part = (width as f64, height as f64);
        (self.out.width, self.out.height) = (width, height);
        if self.wish.width != 0 {
            let (across, down) = (self.wish.width as f64 / width as f64, self.wish.height as f64 / height as f64);
            if self.wish.cover {
                self.scale = across.max(down);
                (self.out.width, self.out.height) = (self.wish.width, self.wish.height);
                self.part = (self.wish.width as f64 / self.scale, self.wish.height as f64 / self.scale);
                self.from = ((width as f64 - self.part.0) / 2.0, (height as f64 - self.part.1) / 2.0);
            } else {
                self.scale = across.min(down);
                if !drawn {
                    self.scale = self.scale.min(1.0);
                }
                let side = |size: usize| ((size as f64 * self.scale + 0.5) as usize).max(1);
                (self.out.width, self.out.height) = (side(width), side(height));
            }
        }
        if self.out.width > 0xFFFF || self.out.height > 0xFFFF {
            return Err(Error::TOO_BIG);
        }
        self.out.pixels = room(self.out.stride().checked_mul(self.out.height).ok_or(Error::TOO_BIG)?)?;
        Ok(())
    }
    /// Во столько раз картинка станет больше.
    pub fn scale(&self) -> f64 {
        self.scale
    }
    /// Откуда в файле начинается нужная часть.
    pub fn from(&self) -> (f64, f64) {
        self.from
    }
    pub fn width(&self) -> usize {
        self.out.width
    }
    pub fn height(&self) -> usize {
        self.out.height
    }
    pub fn under(&self) -> [u8; 3] {
        self.wish.under
    }
    /// Такими строками картинка придёт: разборщик мог уже уменьшить её сам.
    pub fn begin(&mut self, width: usize, height: usize) -> Result {
        let (across, down) = (width as f64 / self.out.source.0 as f64, height as f64 / self.out.source.1 as f64);
        self.across = Axis::new(width, self.out.width, self.from.0 * across, self.part.0 * across)?;
        self.down = Axis::new(height, self.out.height, self.from.1 * down, self.part.1 * down)?;
        self.lines = room(self.down.taps.checked_mul(self.out.width * 3).ok_or(Error::TOO_BIG)?)?;
        self.sum = room(self.out.width * 3)?;
        Ok(())
    }
    /// Разборщик отдаст ровно то, что нужно: ни подгонять, ни обрезать.
    pub fn exact(&mut self) -> Result {
        let (width, height) = (self.out.width, self.out.height);
        self.across = Axis::new(width, width, 0.0, width as f64)?;
        self.down = Axis::new(height, height, 0.0, height as f64)?;
        self.lines = room(self.down.taps * width * 3)?;
        self.sum = room(width * 3)?;
        Ok(())
    }
    /// Остальные строки не нужны.
    pub fn full(&self) -> bool {
        self.next == self.out.height
    }
    /// Цвет с непрозрачностью `solid` поверх того, что под картинкой.
    #[inline]
    pub fn blend(&mut self, color: [u8; 3], solid: u8) -> [u8; 3] {
        if solid == 255 {
            return color;
        }
        self.out.clear = true;
        let (solid, under) = (u32::from(solid), self.wish.under);
        core::array::from_fn(|k| ((u32::from(color[k]) * solid + u32::from(under[k]) * (255 - solid) + 127) / 255) as u8)
    }
    /// Следующая строка: по три байта на точку.
    pub fn row(&mut self, rgb: &[u8]) {
        let (number, width) = (self.taken, self.out.width);
        self.taken += 1;
        if self.full() || number < self.down.first[self.next] as usize {
            return; // обрезанный верх
        }
        let line = &mut self.lines[number % self.down.taps * width * 3..][..width * 3];
        let points = self.across.first.iter().zip(&self.across.count).zip(self.across.weight.chunks_exact(self.across.taps));
        for (to, ((&first, &count), weights)) in line.chunks_exact_mut(3).zip(points) {
            let mut sum = [8192; 3];
            for (dot, &weight) in rgb[first as usize * 3..][..count as usize * 3].chunks_exact(3).zip(weights) {
                for k in 0..3 {
                    sum[k] += i32::from(dot[k]) * i32::from(weight);
                }
            }
            for k in 0..3 {
                to[k] = (sum[k] >> 14) as u8;
            }
        }
        while !self.full() && (self.down.first[self.next] + self.down.count[self.next]) as usize <= number + 1 {
            self.finish();
        }
    }
    /// Все строки для очередной строки результата уже здесь.
    fn finish(&mut self) {
        const PATTERN: [[i32; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];
        let (next, size, taps, stride) = (self.next, self.out.width * 3, self.down.taps, self.out.stride());
        let (first, count) = (self.down.first[next] as usize, self.down.count[next] as usize);
        self.sum.fill(0);
        for (n, &weight) in self.down.weight[next * taps..][..count].iter().enumerate() {
            for (sum, &dot) in self.sum.iter_mut().zip(&self.lines[(first + n) % taps * size..][..size]) {
                *sum += i32::from(dot) * i32::from(weight);
            }
        }
        let pattern = &PATTERN[next & 3];
        for (i, (to, c)) in self.out.pixels[next * stride..][..stride].chunks_exact_mut(2).zip(self.sum.chunks_exact(3)).enumerate() {
            // У экрана 32 уровня красного и синего и 64 зелёного: 249 и 253 из 256 — это 31·8 и 63·4 из 255. Что между уровнями, решает узор.
            let dots = (pattern[i & 3] * 2 + 1) << 12;
            let (r, g, b) = (((c[0] * 249 >> 8) + dots) >> 17, ((c[1] * 253 >> 8) + dots / 2) >> 16, ((c[2] * 249 >> 8) + dots) >> 17);
            to.copy_from_slice(&((r << 11 | g << 5 | b) as u16).to_le_bytes());
        }
        self.next += 1;
    }
    /// Строк больше не будет: чего не хватило, закрасить.
    pub fn done(mut self) -> Picture {
        let [r, g, b] = self.wish.under.map(u16::from);
        let color = ((r >> 3) << 11 | (g >> 2) << 5 | b >> 3).to_le_bytes();
        let from = self.next * self.out.stride();
        self.out.pixels[from..].chunks_exact_mut(2).for_each(|dot| dot.copy_from_slice(&color));
        self.out
    }
}
