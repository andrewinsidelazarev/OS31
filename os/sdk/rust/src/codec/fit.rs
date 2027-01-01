//! Подгонка: строки картинки приходят по порядку сверху вниз, а складываются готовые точки RGB565 нужного размера.
//!
//! Уменьшение — усреднением, увеличение — плавными переходами; полосы на ровных переходах цвета убирает мелкий узор (дизеринг).
use super::{Host, room};
use crate::{Call, Error, Result, abi::*};
use alloc::vec::Vec;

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

/// Готовые строки — службе. Картинка целиком здесь не лежит: набралось строк на один вызов — ушли, и то же место годится
/// под следующие. Картинка во весь экран — почти два мегабайта, и 28.12.2026 она лежала в памяти трижды: у модуля, у службы
/// и у программы. Теперь — один раз, у программы.
struct Rows<'h> {
    host: &'h Host,
    job: u32,
    height: usize,
    stride: usize,
    band: Vec<u8>,
    mask: Vec<u8>,
    bits: u32,
    /// Номер первой строки в `band` и сколько их там уже готово.
    first: usize,
    have: usize,
}
impl<'h> Rows<'h> {
    /// Сказать службе размер картинки и приготовиться к строкам.
    fn new(host: &'h Host, job: u32, (width, height): (usize, usize), source: (usize, usize), bits: u32) -> Result<Rows<'h>> {
        let pair = |(width, height): (usize, usize)| (width | height << 16) as u32;
        host.0.call(Call::new(CODEC_PICTURE_HEAD).args([job, pair((width, height)), pair(source), bits << 8]))?;
        let stride = if bits == 0 { stride(width) } else { width * 2 };
        let mut lines = (32768 / (stride + (width * bits as usize).div_ceil(8))).clamp(1, height);
        // Первая точка каждой полосы A4 должна быть младшей половиной байта.
        if bits == 4 && width % 2 == 1 && lines < height {
            lines = (lines & !1).max(2);
        }
        let mask = if bits == 0 { Vec::new() } else { room((width * lines * bits as usize).div_ceil(8))? };
        Ok(Rows { host, job, height, stride, band: room(lines * stride)?, mask, bits, first: 0, have: 0 })
    }
    fn alpha(&mut self, x: usize, value: u8) {
        let at = self.have * (self.stride / 2) + x;
        if self.bits == 8 {
            self.mask[at] = value;
        } else {
            let a = ((u16::from(value) + 8) / 17) as u8;
            if at & 1 == 0 { self.mask[at / 2] = a } else { self.mask[at / 2] |= a << 4 }
        }
    }
    /// Место под очередную строку.
    fn line(&mut self) -> &mut [u8] {
        &mut self.band[self.have * self.stride..][..self.stride]
    }
    /// Эта строка готова. `clear` — в картинке уже встретилось прозрачное.
    fn next(&mut self, clear: bool) -> Result {
        self.have += 1;
        let size = self.have * self.stride;
        if size < self.band.len() && self.first + self.have < self.height {
            return Ok(());
        }
        self.host.0.call(Call::new(CODEC_PICTURE_ROWS).args([self.job, self.first as u32, clear.into(), 0]).send(&self.band[..size]))?;
        if self.bits != 0 {
            let n = (size / 2 * self.bits as usize).div_ceil(8);
            self.host.0.call(Call::new(CODEC_PICTURE_ROWS).args([self.job, self.first as u32, clear.into(), 1]).send(&self.mask[..n]))?;
        }
        (self.first, self.have) = (self.first + self.have, 0);
        Ok(())
    }
}
/// Байтов в строке точек RGB565: она дополнена до четырёх.
fn stride(width: usize) -> usize {
    width.div_ceil(2) * 4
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

pub struct Fit<'h> {
    host: &'h Host,
    job: u32,
    wish: Wish,
    rows: Option<Rows<'h>>,
    /// Размер результата — до поворота — и сколько точек было в файле.
    width: usize,
    height: usize,
    source: (usize, usize),
    /// Встретилось прозрачное.
    clear: bool,
    bits: u32,
    /// Как повернуть готовое: число Exif от 1 до 8. Повёрнутая строка собирается из всех строк сразу, поэтому такой снимок
    /// сначала складывается целиком, сюда.
    turned: u8,
    whole: Vec<u8>,
    /// Служба отказала: картинка больше не нужна.
    broken: Option<Error>,
    /// Файл оборвался или испорчен посередине: точки есть не все.
    torn: bool,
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
impl<'h> Fit<'h> {
    pub(super) fn new(host: &'h Host, job: u32, wish: Wish) -> Fit<'h> {
        Fit {
            host,
            job,
            wish,
            rows: None,
            width: 0,
            height: 0,
            source: (0, 0),
            clear: false,
            bits: 0,
            turned: 1,
            whole: Vec::new(),
            broken: None,
            torn: false,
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
    /// Модуль умеет передать отдельную непрозрачность. Перед size передать сюда arg[3] из работы.
    pub fn separate(&mut self, bits: u32) {
        if matches!(bits, 4 | 8) {
            self.bits = bits;
            self.wish.under = [0; 3];
        }
    }
    pub fn has_mask(&self) -> bool {
        self.bits != 0
    }
    /// Снимок потом ещё повернут: просить надо повёрнутый размер.
    pub fn turn(&mut self, how: u8) {
        self.turned = how;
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
        self.source = (width, height);
        self.part = (width as f64, height as f64);
        (self.width, self.height) = (width, height);
        if self.wish.width != 0 {
            let (across, down) = (self.wish.width as f64 / width as f64, self.wish.height as f64 / height as f64);
            if self.wish.cover {
                self.scale = across.max(down);
                (self.width, self.height) = (self.wish.width, self.wish.height);
                self.part = (self.wish.width as f64 / self.scale, self.wish.height as f64 / self.scale);
                self.from = ((width as f64 - self.part.0) / 2.0, (height as f64 - self.part.1) / 2.0);
            } else {
                self.scale = across.min(down);
                if !drawn {
                    self.scale = self.scale.min(1.0);
                }
                let side = |size: usize| ((size as f64 * self.scale + 0.5) as usize).max(1);
                (self.width, self.height) = (side(width), side(height));
            }
        }
        if self.width > 0xFFFF || self.height > 0xFFFF {
            return Err(Error::TOO_BIG);
        }
        if self.width == 0 || self.height == 0 {
            return Err(Error::BAD_VALUE);
        }
        if self.turned > 1 {
            if self.has_mask() { return Err(Error::NO_OPERATION); }
            self.whole = room(stride(self.width).checked_mul(self.height).ok_or(Error::TOO_BIG)?)?;
        }
        let across = |(a, b): (usize, usize)| if self.turned >= 5 { (b, a) } else { (a, b) };
        self.rows = Some(Rows::new(self.host, self.job, across((self.width, self.height)), across(self.source), self.bits)?);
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
        self.width
    }
    pub fn height(&self) -> usize {
        self.height
    }
    pub fn under(&self) -> [u8; 3] {
        self.wish.under
    }
    /// Такими строками картинка придёт: разборщик мог уже уменьшить её сам.
    pub fn begin(&mut self, width: usize, height: usize) -> Result {
        let (across, down) = (width as f64 / self.source.0 as f64, height as f64 / self.source.1 as f64);
        self.across = Axis::new(width, self.width, self.from.0 * across, self.part.0 * across)?;
        self.down = Axis::new(height, self.height, self.from.1 * down, self.part.1 * down)?;
        let count = self.width * if self.has_mask() { 4 } else { 3 };
        self.lines = room(self.down.taps.checked_mul(count).ok_or(Error::TOO_BIG)?)?;
        self.sum = room(count)?;
        Ok(())
    }
    /// Разборщик отдаст ровно то, что нужно: ни подгонять, ни обрезать.
    pub fn exact(&mut self) -> Result {
        let (width, height) = (self.width, self.height);
        self.across = Axis::new(width, width, 0.0, width as f64)?;
        self.down = Axis::new(height, height, 0.0, height as f64)?;
        let count = width * if self.has_mask() { 4 } else { 3 };
        self.lines = room(self.down.taps * count)?;
        self.sum = room(count)?;
        Ok(())
    }
    /// Разборщик дошёл не до конца: файл оборвался. Что успел прочитать, человек увидит, но узнает, что это не вся картинка. Если просто
    /// не хватило строк, это видно и так: говорить нужно, когда строки отданы все, а часть точек в них пустая.
    pub fn torn(&mut self) {
        self.torn = true;
    }
    /// Остальные строки не нужны.
    pub fn full(&self) -> bool {
        self.next == self.height || self.broken.is_some()
    }
    /// Цвет с непрозрачностью `solid` поверх того, что под картинкой.
    #[inline]
    pub fn blend(&mut self, color: [u8; 3], solid: u8) -> [u8; 3] {
        if solid == 255 {
            return color;
        }
        self.clear = true;
        let (solid, under) = (u32::from(solid), self.wish.under);
        core::array::from_fn(|k| ((u32::from(color[k]) * solid + u32::from(under[k]) * (255 - solid) + 127) / 255) as u8)
    }
    /// Следующая строка: по три байта на точку.
    pub fn row(&mut self, rgb: &[u8]) {
        self.row_alpha(rgb, &[]);
    }
    /// Цвет после blend на чёрном уже умножен на альфу. Масштабируем оба одними весами,
    /// чтобы у цветных предметов на прозрачном фоне не появлялась тёмная кайма.
    /// Пустая маска означает сплошную непрозрачную строку.
    pub fn row_alpha(&mut self, rgb: &[u8], mask: &[u8]) {
        if self.has_mask() { self.feed::<4>(rgb, mask) } else { self.feed::<3>(rgb, &[]) }
    }
    fn feed<const N: usize>(&mut self, rgb: &[u8], mask: &[u8]) {
        let (number, width) = (self.taken, self.width);
        self.taken += 1;
        if self.full() || number < self.down.first[self.next] as usize {
            return; // обрезанный верх
        }
        let line = &mut self.lines[number % self.down.taps * width * N..][..width * N];
        let points = self.across.first.iter().zip(&self.across.count).zip(self.across.weight.chunks_exact(self.across.taps));
        for (to, ((&first, &count), weights)) in line.chunks_exact_mut(N).zip(points) {
            let mut sum = [8192; 4];
            for (i, (dot, &weight)) in rgb[first as usize * 3..][..count as usize * 3].chunks_exact(3).zip(weights).enumerate() {
                for k in 0..3 {
                    sum[k] += i32::from(dot[k]) * i32::from(weight);
                }
                if N == 4 {
                    let a = if mask.is_empty() { 255 } else { mask[first as usize + i] };
                    sum[3] += i32::from(a) * i32::from(weight);
                }
            }
            for k in 0..N {
                to[k] = (sum[k] >> 14) as u8;
            }
        }
        while !self.full() && (self.down.first[self.next] + self.down.count[self.next]) as usize <= number + 1 {
            self.finish::<N>();
        }
    }
    /// Все строки для очередной строки результата уже здесь.
    fn finish<const N: usize>(&mut self) {
        const PATTERN: [[i32; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];
        let (next, size, taps, stride) = (self.next, self.width * N, self.down.taps, stride(self.width));
        let (first, count) = (self.down.first[next] as usize, self.down.count[next] as usize);
        self.sum.fill(0);
        for (n, &weight) in self.down.weight[next * taps..][..count].iter().enumerate() {
            for (sum, &dot) in self.sum.iter_mut().zip(&self.lines[(first + n) % taps * size..][..size]) {
                *sum += i32::from(dot) * i32::from(weight);
            }
        }
        let Some(rows) = &mut self.rows else { return };
        if N == 4 {
            for (i, c) in self.sum.chunks_exact_mut(4).enumerate() {
                let a = c[3];
                rows.alpha(i, ((a + 8192) >> 14) as u8);
                // Сначала убрать умножение на альфу, затем округлить до RGB565.
                if a != 0 && a < 255 << 14 {
                    for v in &mut c[..3] { *v = ((*v * 255 + a / 2) / a) << 14 }
                }
            }
        }
        let line = if self.turned > 1 { &mut self.whole[next * stride..][..stride] } else { rows.line() };
        let pattern = &PATTERN[next & 3];
        for (i, (to, c)) in line.chunks_exact_mut(2).zip(self.sum.chunks_exact(N)).enumerate() {
            // У экрана 32 уровня красного и синего и 64 зелёного: 249 и 253 из 256 — это 31·8 и 63·4 из 255. Что между уровнями, решает узор.
            let dots = (pattern[i & 3] * 2 + 1) << 12;
            let (r, g, b) = (((c[0] * 249 >> 8) + dots) >> 17, ((c[1] * 253 >> 8) + dots / 2) >> 16, ((c[2] * 249 >> 8) + dots) >> 17);
            to.copy_from_slice(&((r << 11 | g << 5 | b) as u16).to_le_bytes());
        }
        self.next += 1;
        if self.turned <= 1 {
            self.broken = rows.next(self.clear).err();
        }
    }
    /// Строк больше не будет: чего не хватило — закрасить, и отдать остаток. Ответ — вся ли это картинка: `true` — нет.
    pub(super) fn done(mut self) -> Result<bool> {
        let torn = self.torn || self.next < self.height;
        let Some(mut rows) = self.rows else { return Err(Error::BAD_VALUE) }; // разборщик не назвал даже размера
        if let Some(why) = self.broken {
            return Err(why);
        }
        if self.next == 0 {
            return Err(Error::BAD_VALUE); // ни одной строки: показывать нечего, и пустой прямоугольник за картинку не выдаём
        }
        let [r, g, b] = self.wish.under.map(u16::from);
        let color = ((r >> 3) << 11 | (g >> 2) << 5 | b >> 3).to_le_bytes();
        let paint = |line: &mut [u8]| line.chunks_exact_mut(2).for_each(|dot| dot.copy_from_slice(&color));
        if self.turned <= 1 {
            for _ in self.next..self.height {
                paint(rows.line());
                if self.bits != 0 {
                    self.clear = true;
                    for x in 0..self.width { rows.alpha(x, 0) }
                }
                rows.next(self.clear)?;
            }
            return Ok(torn);
        }
        let from = stride(self.width);
        paint(&mut self.whole[self.next * from..]);
        for y in 0..rows.height {
            for (x, dot) in rows.line().chunks_exact_mut(2).take(if self.turned >= 5 { self.height } else { self.width }).enumerate() {
                let (mut u, mut v) = if self.turned >= 5 { (y, x) } else { (x, y) };
                if matches!(self.turned, 2 | 3 | 7 | 8) {
                    u = self.width - 1 - u;
                }
                if matches!(self.turned, 3 | 4 | 6 | 7) {
                    v = self.height - 1 - v;
                }
                dot.copy_from_slice(&self.whole[v * from + u * 2..][..2]);
            }
            rows.next(self.clear)?;
        }
        Ok(torn)
    }
}
