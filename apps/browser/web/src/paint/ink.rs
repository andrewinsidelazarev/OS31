//! Краска: как цвет ложится на точки.
//!
//! ХОЛСТ — прямоугольник точек. В каждой четыре числа: красный, зелёный, синий и непрозрачность, причём цвета уже УМНОЖЕНЫ на
//! непрозрачность. Полупрозрачный красный (255, 0, 0) наполовину хранится как (128, 0, 0, 128). Так наложить одно на другое проще всего:
//! новое = верхнее + нижнее × (1 − непрозрачность верхнего).
//!
//! Всё рисуется строками точек. Фигура говорит, какая ДОЛЯ каждой точки строки ею закрыта (0–255), обрезка эту долю уменьшает, краска
//! говорит, какого точка цвета. Доли на краях фигур и дают гладкие края вместо лесенки.
use crate::{
    css::{
        color,
        shape::Matrix,
        word::{Word, w},
    },
    float::{atan2, ceil, exp, floor, sqrt},
};
use alloc::{boxed::Box, collections::BTreeMap, rc::Rc, vec::Vec};

#[cfg(target_arch = "riscv32")]
#[path = "rgb565.rs"]
mod rgb565;

/// Слева, сверху, справа, снизу; правый и нижний края уже снаружи.
pub type Area = [i32; 4];
pub fn cross(a: Area, b: Area) -> Area {
    [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])]
}
pub fn is_empty(area: Area) -> bool {
    area[0] >= area[2] || area[1] >= area[3]
}

// ───────── Один цвет ─────────

const PAIR: u32 = 0x00FF_00FF;
/// Все четыре числа точки × `part` / 255.
#[inline]
pub fn scale(dot: u32, part: u32) -> u32 {
    let low = (dot & PAIR) * part + 0x0080_0080;
    let high = (dot >> 8 & PAIR) * part + 0x0080_0080;
    (low + (low >> 8 & PAIR)) >> 8 & PAIR | (high + (high >> 8 & PAIR)) & !PAIR
}
/// Положить `top` на `under`.
#[inline]
pub fn over(under: u32, top: u32) -> u32 {
    top + scale(under, 255 - (top >> 24))
}
/// Цвет из CSS → точка холста.
pub fn premultiplied(color: u32) -> u32 {
    let part = color >> 24;
    scale(color & 0xFF_FFFF, part) & 0xFF_FFFF | part << 24
}
/// Цвет CSS, ставший прозрачнее в `part` раз.
pub fn faded(color: u32, part: f32) -> u32 {
    if part >= 1.0 { color } else { color & 0xFF_FFFF | ((color::alpha(color) as f32 * part.max(0.0) + 0.5) as u32) << 24 }
}

// ───────── Холст ─────────

pub struct Canvas {
    pub area: Area,
    pub dots: Vec<u32>,
}
impl Canvas {
    pub fn new(area: Area, fill: u32) -> Canvas {
        let size = ((area[2] - area[0]).max(0) * (area[3] - area[1]).max(0)) as usize;
        Canvas { area, dots: alloc::vec![fill; size] }
    }
    pub fn wide(&self) -> usize {
        (self.area[2] - self.area[0]).max(0) as usize
    }
    fn row(&mut self, y: i32, from: i32, to: i32) -> &mut [u32] {
        let wide = self.wide();
        let line = (y - self.area[1]) as usize * wide;
        &mut self.dots[line + (from - self.area[0]) as usize..line + (to - self.area[0]) as usize]
    }
    /// Готовые точки экрана: по 5 битов красного и синего, 6 зелёного, с округлением.
    pub fn finish(&self, out: &mut Vec<u16>) {
        out.clear();
        #[cfg(target_arch = "riscv32")]
        {
            let count = self.dots.len();
            out.reserve(count);
            rgb565::pack(&self.dots, &mut out.spare_capacity_mut()[..count]);
            // SAFETY: pack заполнил все count точек, включая повторы.
            unsafe { out.set_len(count) };
        }
        #[cfg(not(target_arch = "riscv32"))]
        self.finish_rust(out);
    }
    #[cfg(not(target_arch = "riscv32"))]
    fn finish_rust(&self, out: &mut Vec<u16>) {
        // На одноцветном фоне большинство соседних точек одинаковы. Округляем цвет один раз на всю полосу.
        // Ноль в обоих представлениях — чёрный.
        let (mut last, mut color) = (0, 0);
        out.extend(self.dots.iter().map(|&dot| {
            if dot == last {
                return color;
            }
            let (r, g, b) = (dot & 255, dot >> 8 & 255, dot >> 16 & 255);
            let near = |value: u32, most: u32| (value * most * 2 + 255) / 510;
            let red = near(r, 31);
            // У зелёного ступеней вдвое больше, и серый вышел бы то зеленоватым, то розовым. Серое оставляем серым.
            color = if r.abs_diff(g) < 3 && g.abs_diff(b) < 3 {
                (red << 11 | (red << 1 | red >> 4) << 5 | red) as u16
            } else {
                (red << 11 | near(g, 63) << 5 | near(b, 31)) as u16
            };
            last = dot;
            color
        }));
    }
}
/// Точка экрана → точка холста.
#[inline]
pub fn unpacked(dot: u16) -> u32 {
    let (r, g, b) = ((dot >> 11) as u32, (dot >> 5 & 63) as u32, (dot & 31) as u32);
    (r << 3 | r >> 2) | (g << 2 | g >> 4) << 8 | (b << 3 | b >> 2) << 16 | 0xFF00_0000
}

// ───────── Готовая картинка ─────────

pub struct Dots {
    /// Номер, по которому видно, что картинка другая.
    pub serial: u32,
    pub width: usize,
    pub height: usize,
    /// RGB565, строка за строкой; в строке `stride` точек.
    pub stride: usize,
    pub dots: super::pool::Block<u16>,
    /// Маска A8 или A4 (полбайта на точку). Без маски картинка непрозрачна.
    pub solid: Option<super::pool::Block<u8>>,
}
impl Dots {
    /// Распаковка того же файла после вытеснения не меняет пиксели.
    /// Считаем один раз в потоке декодера, сразу по RGB565 и маске.
    /// Смена размера или альфы обязана изменить и отпечаток.
    pub fn raster_mark(&self) -> u32 {
        let mix = |v:u32, x:u32| (v ^ x).wrapping_mul(0x0100_0193).rotate_left(7);
        let mut h = mix(mix(self.width as u32,self.height as u32),self.stride as u32);
        let mut pairs = self.dots[..self.stride*self.height].chunks_exact(2);
        for pair in &mut pairs { h = mix(h,pair[0] as u32 | ((pair[1] as u32)<<16)) }
        if let Some(&v) = pairs.remainder().first() { h = mix(h,v as u32) }
        if let Some(alpha) = self.mask() {
            h = mix(h,alpha.len() as u32);
            let mut chunks = alpha.chunks_exact(4);
            for b in &mut chunks { h = mix(h,u32::from_le_bytes([b[0],b[1],b[2],b[3]])) }
            for &v in chunks.remainder() { h = mix(h,v as u32) }
        }
        h.max(1)
    }
    /// Маска может быть в отдельном блоке либо сразу после RGB565.
    #[inline]
    pub fn mask(&self) -> Option<&[u8]> {
        if let Some(mask) = &self.solid { return Some(mask) }
        let rgb = self.stride*self.height;
        if self.dots.len() <= rgb { return None }
        let tail = &self.dots[rgb..];
        let count = self.width*self.height;
        let n = if count >= 256*256 { count.div_ceil(2) } else { count };
        // SAFETY: читаем инициализированные байты хвоста блока,
        // с временем жизни &self, без последнего байта выравнивания.
        unsafe { core::slice::from_raw_parts(tail.as_ptr().cast::<u8>(),core::mem::size_of_val(tail)) }.get(..n)
    }
    #[inline]
    fn at(&self, x: usize, y: usize) -> u32 {
        let at = y * self.stride + x;
        let dot = unpacked(self.dots.get(at).copied().unwrap_or(0));
        match self.mask() {
            Some(solid) => match {
                let i = y * self.width + x;
                if solid.len() < self.width * self.height {
                    (solid.get(i / 2).copied().unwrap_or(0) >> ((i & 1) * 4) & 15) * 17
                } else {
                    solid.get(i).copied().unwrap_or(0)
                }
            } {
                255 => dot,
                0 => 0,
                a => scale(dot, a as u32),
            },
            None => dot,
        }
    }
    pub fn bytes(&self) -> usize {
        self.stride*self.height*2 + self.mask().map_or(0, |p| p.len())
    }
}
#[test]
fn odd_mask_keeps_rgb_at_native_resolution() {
    let pool = super::pool::Pool::default();
    let mut dots = pool.block::<u16>(3).unwrap();
    let mut a = pool.block::<u8>(2).unwrap();
    for pixel in [0xf800,0x07e0,0x001f] { dots.push(pixel); }
    a.push(0x0f);
    a.push(0x08);
    let image = Dots { serial:1, width:3, height:1, stride:3, dots, solid:Some(a) };
    assert_eq!(image.at(0,0),unpacked(0xf800));
    assert_eq!(image.at(1,0),0);
    assert_eq!(image.at(2,0),scale(unpacked(0x001f),136));
}
/// Картинка на странице.
#[derive(Clone, Copy)]
pub struct Shown {
    /// Из точек экрана в точки картинки.
    pub back: Matrix,
    /// Кончилась — начать сначала: так картинкой выстилают фон.
    pub again: bool,
    /// Смешивать соседние точки, если размер не тот же самый.
    pub smooth: bool,
    pub part: u8,
}

// ───────── Переливы ─────────

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Line,
    Circle,
    Around,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Spread {
    /// За краями — цвет края.
    Stay,
    Again,
    Mirror,
}
/// Перелив цветов: готовая лента из 256 цветов и правило, какое её место приходится на точку экрана.
pub struct Gradient {
    pub kind: Kind,
    /// Из точек экрана туда, где перелив идёт от 0 до 1: вдоль оси X, от середины круга или вокруг неё.
    pub back: Matrix,
    pub spread: Spread,
    pub tape: Box<[u32; 256]>,
    /// Перелив повторяется плитками: тогда `back` считается от угла плитки.
    pub tile: Option<Tile>,
}
pub struct Tile {
    /// Из точек экрана в точки плиток.
    pub back: Matrix,
    pub size: (f32, f32),
}
impl Gradient {
    /// `stops` — место от 0 до 1 и цвет CSS, по порядку.
    pub fn new(kind: Kind, back: Matrix, spread: Spread, stops: &[(f32, u32)]) -> Gradient {
        let mut tape = Box::new([0u32; 256]);
        let mut next = 0;
        for (index, to) in tape.iter_mut().enumerate() {
            let place = index as f32 / 255.0;
            while next < stops.len() && stops[next].0 <= place {
                next += 1;
            }
            *to = match (next.checked_sub(1).and_then(|at| stops.get(at)), stops.get(next)) {
                (Some(a), Some(b)) => mixed(a.1, b.1, (place - a.0) / (b.0 - a.0).max(1e-6)),
                (Some(one), None) | (None, Some(one)) => premultiplied(one.1),
                (None, None) => 0,
            };
        }
        // По краям — ровно крайние цвета, даже если все остановки сошлись в одном месте.
        if let (Some(first), Some(last)) = (stops.first(), stops.last()) {
            (tape[0], tape[255]) = (premultiplied(first.1), premultiplied(last.1));
        }
        Gradient { kind, back, spread, tape, tile: None }
    }
    fn place(&self, t: f32) -> usize {
        let t = match self.spread {
            Spread::Stay => t,
            Spread::Again => t - floor(t),
            Spread::Mirror => {
                let t = t - 2.0 * floor(t / 2.0);
                if t > 1.0 { 2.0 - t } else { t }
            }
        };
        (t.clamp(0.0, 1.0) * 255.0 + 0.5) as usize
    }
    fn colors(&self, y: i32, x: i32, out: &mut [u32]) {
        let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
        let m = &self.back;
        let (mut u, mut v) = (m[0] * px + m[2] * py + m[4], m[1] * px + m[3] * py + m[5]);
        for (index, to) in out.iter_mut().enumerate() {
            if let Some(tile) = &self.tile {
                let (px, t) = (px + index as f32, &tile.back);
                let (x, y) = (t[0] * px + t[2] * py + t[4], t[1] * px + t[3] * py + t[5]);
                let (x, y) = (x - floor(x / tile.size.0) * tile.size.0, y - floor(y / tile.size.1) * tile.size.1);
                (u, v) = (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]);
            }
            let t = match self.kind {
                Kind::Line => u,
                Kind::Circle => sqrt(u * u + v * v),
                Kind::Around => {
                    let turn = atan2(u, -v) / (2.0 * core::f32::consts::PI);
                    if turn < 0.0 { turn + 1.0 } else { turn }
                }
            };
            *to = grain(self.tape[self.place(t)], x + index as i32, y);
            u += m[0];
            v += m[1];
        }
    }
}
/// Между двумя цветами CSS; ответ — точка холста.
fn mixed(a: u32, b: u32, part: f32) -> u32 {
    let (a, b) = (premultiplied(a).to_le_bytes(), premultiplied(b).to_le_bytes());
    let blend = |index: usize| (a[index] as f32 + (b[index] as f32 - a[index] as f32) * part + 0.5) as u8;
    u32::from_le_bytes([blend(0), blend(1), blend(2), blend(3)])
}
/// Экран различает только 32 ступени красного и синего, и плавный перелив распался бы на полосы. Маленькая рябь, разная у соседних
/// точек, эти полосы размывает: издалека глаз видит средний цвет.
#[inline]
fn grain(dot: u32, x: i32, y: i32) -> u32 {
    const RIPPLE: [[i32; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];
    if dot >> 24 != 255 {
        return dot;
    }
    let by = RIPPLE[(y & 3) as usize][(x & 3) as usize] - 8;
    let add = |value: u32, by: i32| (value as i32 + by).clamp(0, 255) as u32;
    add(dot & 255, by / 2) | add(dot >> 8 & 255, by / 4) << 8 | add(dot >> 16 & 255, by / 2) << 16 | 0xFF00_0000
}

// ───────── Чем красить ─────────

#[derive(Clone, Copy)]
pub enum Ink<'a> {
    /// Точка холста.
    Plain(u32),
    Gradient(&'a Gradient),
    Picture(&'a Dots, Shown),
}
impl Ink<'_> {
    fn colors(&self, y: i32, x: i32, out: &mut [u32]) {
        match self {
            Ink::Plain(color) => out.fill(*color),
            Ink::Gradient(gradient) => gradient.colors(y, x, out),
            Ink::Picture(dots, shown) => picture(dots, shown, y, x, out),
        }
    }
}
/// Фрагмент строки без масштабирования. Общая ветка разрешает повторы и
/// выход за край, здесь один раз проверяем границы и разбираем маску группами.
fn actual_row(dots: &Dots, x: usize, y: usize, out: &mut [u32]) -> bool {
    if y >= dots.height || x > dots.width || out.len() > dots.width-x { return false }
    let from = y*dots.stride+x;
    let Some(row) = dots.dots.get(from..from+out.len()) else { return false };
    let opaque = |dst:&mut [u32],src:&[u16]| {
        for (d,s) in dst.iter_mut().zip(src) { *d = unpacked(*s) }
    };
    let Some(mask) = dots.mask() else { opaque(out,row); return true };
    let first = y*dots.width+x;
    let a4 = mask.len() < dots.width*dots.height;
    let mut i = 0;
    while i < row.len() {
        let n = first+i;
        let byte = if a4 { n/2 } else { n };
        let group = if a4 { 8 } else { 4 };
        if (!a4 || n&1 == 0) && row.len()-i >= group && byte+4 <= mask.len()
            && (mask[byte..].as_ptr() as usize & 3) == 0 {
            // SAFETY: четыре доступных байта, начало выровнено на слово.
            let v = unsafe { mask.as_ptr().add(byte).cast::<u32>().read() };
            // Одна загрузка вместо восьми извлечений A4 из тех же байтов.
            if v == 0 {
                out[i..i+group].fill(0);
                i += group;
                continue
            }
            if v == u32::MAX {
                opaque(&mut out[i..i+group],&row[i..i+group]);
                i += group;
                continue
            }
        }
        let v = mask.get(byte).copied().unwrap_or(0);
        let a = if a4 { ((v >> (4*(n&1))) & 15)*17 } else { v };
        out[i] = match a { 0=>0, 255=>unpacked(row[i]), _=>scale(unpacked(row[i]),a as u32) };
        i+=1;
    }
    true
}

#[test]
fn actual_rows_match_scalar_for_odd_width_and_both_masks() {
    for w in [15usize,257] {
        let pool = super::pool::Pool::default();
        let h = w;
        let n = w*h;
        let a4 = n >= 65536;
        let m = if a4 {n.div_ceil(2)} else {n};
        let mut b = pool.block::<u16>(n+m.div_ceil(2)).unwrap();
        for i in 0..n { b.push((i*3119) as u16) }
        for i in 0..m.div_ceil(2) { b.push([0xffff,0xffff,0xffff,0xffff,0,0,0,0,0xf85a,0x68b4][i%10]) }
        let dots = Dots { serial:1,width:w,height:h,stride:w,dots:b,solid:None };
        assert_eq!(dots.mask().unwrap().len(),m);
        for y in [0,1,2,h-1] {
            for x in 0..w {
                let mut out = alloc::vec![0;w-x];
                assert!(actual_row(&dots,x,y,&mut out));
                assert!(out.iter().enumerate().all(|(i,&c)| c==dots.at(x+i,y)));
            }
        }
    }
}

fn picture(dots: &Dots, shown: &Shown, y: i32, x: i32, out: &mut [u32]) {
    if dots.width == 0 || dots.height == 0 {
        return out.fill(0);
    }
    let m = &shown.back;
    let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
    let (u, v) = (m[0] * px + m[2] * py + m[4], m[1] * px + m[3] * py + m[5]);
    let straight = m[1] == 0.0 && m[2] == 0.0;
    let same = straight && (m[0] - 1.0).abs() < 1e-4 && (m[3] - 1.0).abs() < 1e-4;
    let (width, height) = (dots.width as i32, dots.height as i32);
    let hold = |value: i32, most: i32| (if shown.again { value.rem_euclid(most) } else { value.clamp(0, most - 1) }) as usize;
    if same || !shown.smooth {
        // Дробная часть хранится целым числом: так быстрее.
        let fixed = |value: f32| (value * 65536.0) as i64;
        let (mut u, mut v) = (fixed(u), fixed(v));
        let (du, dv) = (fixed(m[0]), fixed(m[1]));
        if du != 65536 || dv != 0 || !actual_row(dots,(u >> 16) as usize,(v >> 16) as usize,out) {
            for to in out.iter_mut() {
                *to = dots.at(hold((u >> 16) as i32, width), hold((v >> 16) as i32, height));
                u += du;
                v += dv;
            }
        }
    } else if straight && m[0] == 0.5 && !shown.again && u.abs() < 65536.0 {
        doubled(dots, u - 0.5, v - 0.5, out);
    } else {
        let (mut u, mut v) = (u - 0.5, v - 0.5);
        for to in out.iter_mut() {
            let (left, top) = (floor(u), floor(v));
            let (part_x, part_y) = (((u - left) * 256.0) as u32, ((v - top) * 256.0) as u32);
            let (x0, y0) = (hold(left as i32, width), hold(top as i32, height));
            let (x1, y1) = (hold(left as i32 + 1, width), hold(top as i32 + 1, height));
            let upper = blend(dots.at(x0, y0), dots.at(x1, y0), part_x);
            let lower = blend(dots.at(x0, y1), dots.at(x1, y1), part_x);
            *to = blend(upper, lower, part_y);
            u += m[0];
            v += m[1];
        }
    }
    if shown.part < 255 {
        out.iter_mut().for_each(|dot| *dot = scale(*dot, shown.part as u32));
    }
}
/// Увеличение вдвое по горизонтали после уменьшения в пуле. На два пикселя
/// результата читаем один новый столбец из двух строк вместо восьми выборок.
/// Сначала смешиваем по X, затем по Y, с тем же округлением, что выше.
fn doubled(dots: &Dots, u: f32, v: f32, out: &mut [u32]) {
    let (left, top) = (floor(u), floor(v));
    let mut fx = ((u - left) * 256.0) as u32;
    let fy = ((v - top) * 256.0) as u32;
    let (mut x,y) = (left as i32,top as i32);
    let last = dots.height as i32 - 1;
    let y0 = y.clamp(0,last) as usize;
    let y1 = y.saturating_add(1).clamp(0,last) as usize;
    let column = |x: i32| {
        let x = x.clamp(0,dots.width as i32-1) as usize;
        (dots.at(x,y0),dots.at(x,y1))
    };
    let (mut a, mut b) = (column(x),column(x+1));
    for dst in out {
        *dst = blend(blend(a.0,b.0,fx),blend(a.1,b.1,fx),fy);
        fx += 128;
        if fx >= 256 {
            fx -= 256;
            x += 1;
            a = b;
            b = column(x+1);
        }
    }
}

#[test]
fn doubled_alpha_matches_general_filter() {
    let pool = super::pool::Pool::default();
    let mut rgb = pool.block::<u16>(63).unwrap();
    let mut a = pool.block::<u8>(63).unwrap();
    for i in 0..63 {
        rgb.push((i*3119) as u16);
        a.push([0,31,255,255,180][i%5]);
    }
    let dots = Dots { serial:1, width:9, height:7, stride:9, dots:rgb, solid:Some(a) };
    for y in -2..17 {
        for x in -2..5 {
            let mut reference = [0;24];
            let mut fast = [0;24];
            // Повтор отключён обоим. Малая ненулевая внедиагональная
            // компонента выбирает общий путь без изменения округления.
            let mut shown = Shown {back:[0.5, 0.0, 0.0, 0.5, 0.0, 0.0], again:false,smooth:true,part:255};
            picture(&dots,&shown,y,x,&mut fast);
            shown.back[1] = f32::MIN_POSITIVE;
            picture(&dots,&shown,y,x,&mut reference);
            assert_eq!(fast,reference);
        }
    }
}
/// Между двумя точками: `part` от 0 до 256.
#[inline]
fn blend(a: u32, b: u32, part: u32) -> u32 {
    let low = ((a & PAIR) * (256 - part) + (b & PAIR) * part) >> 8 & PAIR;
    let high = ((a >> 8 & PAIR) * (256 - part) + (b >> 8 & PAIR) * part) & !PAIR;
    low | high
}

// ───────── Скруглённый прямоугольник ─────────

/// Доли закраски левого верхнего угла; остальные углы — его отражения.
pub struct Corner {
    /// Радиусы одним числом.
    pub mark: u32,
    width: i32,
    height: i32,
    parts: Vec<u8>,
}
#[derive(Default)]
pub struct Corners(BTreeMap<(u32, u32), Rc<Corner>>);
impl Corners {
    fn get(&mut self, rx: f32, ry: f32) -> Rc<Corner> {
        let key = ((rx * 16.0) as u32, (ry * 16.0) as u32);
        if self.0.len() > 64 {
            self.0.clear();
        }
        self.0.entry(key).or_insert_with(|| Rc::new(Corner::new(rx, ry))).clone()
    }
}
impl Corner {
    fn new(rx: f32, ry: f32) -> Corner {
        let (width, height) = (ceil(rx) as i32, ceil(ry) as i32);
        let mut parts = alloc::vec![0u8; (width * height) as usize];
        const FINE: i32 = 8;
        for y in 0..height {
            // В каждой строке точек — восемь тонких линий: у каждой свой отступ от края.
            for fine in 0..FINE {
                let down = 1.0 - (y as f32 + (fine as f32 + 0.5) / FINE as f32) / ry;
                let inset = rx - rx * sqrt((1.0 - down * down).max(0.0));
                for x in 0..width {
                    let part = (x as f32 + 1.0 - inset).clamp(0.0, 1.0);
                    parts[(y * width + x) as usize] += (part * 31.875) as u8;
                }
            }
        }
        parts.iter_mut().filter(|part| **part >= 248).for_each(|part| *part = 255);
        Corner { mark: rx.to_bits().wrapping_mul(0x9E37_79B1).rotate_left(11) ^ ry.to_bits(), width, height, parts }
    }
}
#[derive(Clone)]
pub struct Round {
    pub area: Area,
    /// От левого верхнего по часовой стрелке; у прямого угла — ничего.
    pub corners: [Option<Rc<Corner>>; 4],
}
impl Round {
    pub fn new(area: Area, radii: &[(f32, f32); 4], corners: &mut Corners) -> Round {
        Round { area, corners: radii.map(|(rx, ry)| (rx >= 0.5 && ry >= 0.5).then(|| corners.get(rx, ry))) }
    }
    pub fn is_square(&self) -> bool {
        self.corners.iter().all(Option::is_none)
    }
    /// Углы этой строки: слева и справа.
    fn sides(&self, y: i32) -> [Option<(&Corner, i32)>; 2] {
        let pick = |top: usize, bottom: usize| {
            let above = self.corners[top].as_deref().filter(|one| y < self.area[1] + one.height).map(|one| (one, y - self.area[1]));
            above.or_else(|| self.corners[bottom].as_deref().filter(|one| y >= self.area[3] - one.height).map(|one| (one, self.area[3] - 1 - y)))
        };
        [pick(0, 3), pick(1, 2)]
    }
    /// Закрыта ли строка целиком, без углов.
    pub fn is_full(&self, y: i32, from: i32, to: i32) -> bool {
        if y < self.area[1] || y >= self.area[3] || from < self.area[0] || to > self.area[2] {
            return false;
        }
        let [left, right] = self.sides(y);
        left.is_none_or(|(one, _)| from >= self.area[0] + one.width) && right.is_none_or(|(one, _)| to <= self.area[2] - one.width)
    }
    /// Умножить доли строки `y`, начиная с точки `x`, на доли этой фигуры.
    pub fn cut(&self, y: i32, x: i32, parts: &mut [u8]) {
        self.each(y, x, parts, |part, own| *part = (*part as u32 * own as u32 / 255) as u8);
    }
    /// То же наоборот: оставить только то, что снаружи.
    pub fn cut_out(&self, y: i32, x: i32, parts: &mut [u8]) {
        self.each(y, x, parts, |part, own| *part = (*part as u32 * (255 - own as u32) / 255) as u8);
    }
    fn each(&self, y: i32, x: i32, parts: &mut [u8], change: impl Fn(&mut u8, u8)) {
        let inside = y >= self.area[1] && y < self.area[3];
        let sides = if inside { self.sides(y) } else { [None, None] };
        for (index, part) in parts.iter_mut().enumerate() {
            let at = x + index as i32;
            if !inside || at < self.area[0] || at >= self.area[2] {
                change(part, 0);
                continue;
            }
            let mut own = 255;
            if let Some((corner, line)) = sides[0]
                && at - self.area[0] < corner.width
            {
                own = corner.parts[(line * corner.width + at - self.area[0]) as usize];
            }
            if let Some((corner, line)) = sides[1]
                && self.area[2] - 1 - at < corner.width
            {
                own = own.min(corner.parts[(line * corner.width + self.area[2] - 1 - at) as usize]);
            }
            change(part, own);
        }
    }
}

// ───────── Обрезка ─────────

#[derive(Clone, Default)]
pub struct Clip {
    pub area: Area,
    pub rounds: Vec<Round>,
    /// Произвольные фигуры: куски общего списка отрезков.
    pub shapes: Vec<(u32, u32)>,
}
impl Clip {
    fn is_plain(&self, y: i32, from: i32, to: i32) -> bool {
        self.shapes.is_empty() && self.rounds.iter().all(|round| round.is_full(y, from, to))
    }
}

// ───────── Заливка фигуры из отрезков ─────────

/// Отрезок: откуда и куда. Направление важно: по нему видно, внутри фигуры точка или снаружи.
pub type Edge = [f32; 4];

/// Черновики, общие на всё рисование.
#[derive(Default)]
pub struct Tools {
    sums: Vec<f32>,
    parts: Vec<u8>,
    colors: Vec<u32>,
    pub corners: Corners,
}
/// Положить строку краски: `parts` — доли, `None` — всё закрыто целиком.
fn lay(canvas: &mut Canvas, y: i32, from: i32, to: i32, parts: Option<&[u8]>, ink: &Ink, colors: &mut Vec<u32>) {
    let row = canvas.row(y, from, to);
    if let Ink::Plain(color) = *ink {
        match parts {
            None if color >> 24 == 255 => row.fill(color),
            None => row.iter_mut().for_each(|dot| *dot = over(*dot, color)),
            Some(parts) => {
                for (dot, part) in row.iter_mut().zip(parts) {
                    match *part {
                        0 => {}
                        255 => *dot = over(*dot, color),
                        part => *dot = over(*dot, scale(color, part as u32)),
                    }
                }
            }
        }
        return;
    }
    colors.clear();
    colors.resize(row.len(), 0);
    ink.colors(y, from, colors);
    match parts {
        None => row.iter_mut().zip(colors.iter()).for_each(|(dot, top)| *dot = if top >> 24 == 255 { *top } else { over(*dot, *top) }),
        Some(parts) => row.iter_mut().zip(colors.iter()).zip(parts).filter(|(_, part)| **part > 0).for_each(|((dot, top), part)| *dot = over(*dot, scale(*top, *part as u32))),
    }
}
impl Tools {
    /// Прямоугольник из целых точек.
    pub fn rect(&mut self, canvas: &mut Canvas, area: Area, clip: &Clip, edges: &[Edge], ink: &Ink) {
        self.shape(canvas, area, clip, edges, ink, |_, _, _, _| false);
    }
    /// Скруглённый прямоугольник, у которого может быть вырезана середина: так рисуются рамки.
    pub fn round(&mut self, canvas: &mut Canvas, outer: &Round, hole: Option<&Round>, clip: &Clip, edges: &[Edge], ink: &Ink) {
        self.shape(canvas, outer.area, clip, edges, ink, |y, from, to, parts: &mut [u8]| {
            let whole = outer.is_full(y, from, to);
            if whole && hole.is_none_or(|hole| y < hole.area[1] || y >= hole.area[3]) {
                return false;
            }
            if !whole {
                outer.cut(y, from, parts);
            }
            if let Some(hole) = hole {
                hole.cut_out(y, from, parts);
            }
            true
        });
    }
    /// Общий ход: по строкам, с обрезкой. `cut` уменьшает доли и отвечает `true` или говорит, что строка закрыта целиком.
    fn shape(&mut self, canvas: &mut Canvas, area: Area, clip: &Clip, edges: &[Edge], ink: &Ink, cut: impl Fn(i32, i32, i32, &mut [u8]) -> bool) {
        let area = cross(cross(area, clip.area), canvas.area);
        if is_empty(area) {
            return;
        }
        let shapes = self.clip_shapes(area, clip, edges);
        let wide = (area[2] - area[0]) as usize;
        let mut parts = core::mem::take(&mut self.parts);
        for y in area[1]..area[3] {
            parts.clear();
            parts.resize(wide, 255);
            let mut partial = cut(y, area[0], area[2], &mut parts);
            if !clip.is_plain(y, area[0], area[2]) {
                partial = true;
                clip.rounds.iter().for_each(|round| round.cut(y, area[0], &mut parts));
                if let Some(shapes) = &shapes {
                    let row = &shapes[(y - area[1]) as usize * wide..][..wide];
                    parts.iter_mut().zip(row).for_each(|(part, own)| *part = (*part as u32 * *own as u32 / 255) as u8);
                }
            }
            lay(canvas, y, area[0], area[2], partial.then_some(&parts), ink, &mut self.colors);
        }
        self.parts = parts;
    }
    /// Доли точек, оставшиеся после обрезки произвольными фигурами.
    fn clip_shapes(&mut self, area: Area, clip: &Clip, edges: &[Edge]) -> Option<Vec<u8>> {
        let mut result: Option<Vec<u8>> = None;
        for (from, to) in &clip.shapes {
            let own = self.cover(area, &edges[*from as usize..*to as usize], false);
            match &mut result {
                Some(before) => before.iter_mut().zip(&own).for_each(|(part, own)| *part = (*part as u32 * *own as u32 / 255) as u8),
                None => result = Some(own),
            }
        }
        result
    }
    /// Доли точек прямоугольника `area`, закрытые фигурой.
    ///
    /// Каждый отрезок пишет в свою строку: «отсюда и вправо закрашено на столько-то», вниз — со знаком плюс, вверх — минус. Потом записи
    /// складываются слева направо. Подробнее — в `font/raster.rs`.
    pub fn cover(&mut self, area: Area, edges: &[Edge], even_odd: bool) -> Vec<u8> {
        let (wide, high) = ((area[2] - area[0]) as usize, (area[3] - area[1]) as usize);
        let stride = wide + 2;
        self.sums.clear();
        self.sums.resize(stride * high, 0.0);
        let (left, top, limit) = (area[0] as f32, area[1] as f32, wide as f32);
        for edge in edges {
            let (sign, a, b) = if edge[1] < edge[3] { (1.0, (edge[0] - left, edge[1] - top), (edge[2] - left, edge[3] - top)) } else { (-1.0, (edge[2] - left, edge[3] - top), (edge[0] - left, edge[1] - top)) };
            if a.1 == b.1 || b.1 <= 0.0 || a.1 >= high as f32 {
                continue;
            }
            let slope = (b.0 - a.0) / (b.1 - a.1);
            let mut x = if a.1 < 0.0 { a.0 - a.1 * slope } else { a.0 };
            for row in a.1.max(0.0) as usize..(ceil(b.1) as usize).min(high) {
                let tall = (row as f32 + 1.0).min(b.1) - (row as f32).max(a.1);
                let next = x + slope * tall;
                mark(&mut self.sums[row * stride..(row + 1) * stride], x, next, tall * sign, limit);
                x = next;
            }
        }
        let mut parts = Vec::with_capacity(wide * high);
        for row in self.sums.chunks_exact(stride) {
            let mut sum = 0.0f32;
            for value in &row[..wide] {
                sum += value;
                // Обведённое дважды по правилу «чёт — нечет» пустое, по обычному — закрашено.
                let part = if even_odd { (sum - 2.0 * floor(sum / 2.0 + 0.5)).abs() } else { sum.abs().min(1.0) };
                parts.push((part * 255.0 + 0.5) as u8);
            }
        }
        parts
    }
    /// Залить фигуру.
    pub fn fill(&mut self, canvas: &mut Canvas, area: Area, figure: &[Edge], even_odd: bool, clip: &Clip, edges: &[Edge], ink: &Ink) {
        let area = cross(cross(area, clip.area), canvas.area);
        if is_empty(area) {
            return;
        }
        let cover = self.cover(area, figure, even_odd);
        self.stamp(canvas, area, &cover, clip, edges, ink);
    }
    /// Положить краску по готовым долям: `cover` — на каждую точку прямоугольника `area`, он весь внутри холста и обрезки.
    fn stamp(&mut self, canvas: &mut Canvas, area: Area, cover: &[u8], clip: &Clip, edges: &[Edge], ink: &Ink) {
        let wide = (area[2] - area[0]) as usize;
        self.shape(canvas, area, clip, edges, ink, |y, _, _, parts: &mut [u8]| {
            parts.copy_from_slice(&cover[(y - area[1]) as usize * wide..][..wide]);
            true
        });
    }
    /// Буква: готовые доли, левый верхний угол — в точке `x`, `y`.
    pub fn glyph(&mut self, canvas: &mut Canvas, [x, y]: [i32; 2], width: usize, cover: &[u8], clip: &Clip, edges: &[Edge], ink: &Ink) {
        if width == 0 {
            return;
        }
        let own = [x, y, x + width as i32, y + (cover.len() / width) as i32];
        let area = cross(cross(own, clip.area), canvas.area);
        if is_empty(area) {
            return;
        }
        if let (Ink::Plain(color), true) = (ink, clip.rounds.is_empty() && clip.shapes.is_empty()) {
            // Так идёт почти весь текст, поэтому без черновиков.
            for line in area[1]..area[3] {
                let from = (line - y) as usize * width + (area[0] - x) as usize;
                for (dot, part) in canvas.row(line, area[0], area[2]).iter_mut().zip(&cover[from..]) {
                    if *part > 0 {
                        *dot = over(*dot, scale(*color, *part as u32));
                    }
                }
            }
            return;
        }
        self.shape(canvas, area, clip, edges, ink, |line, from, to, parts: &mut [u8]| {
            let at = (line - y) as usize * width + (from - x) as usize;
            parts.copy_from_slice(&cover[at..at + (to - from) as usize]);
            true
        });
    }
    /// Мягкая тень прямоугольника. `sigma` — насколько размыта; `inner` — тень внутри рамки, а не вокруг неё.
    #[allow(clippy::too_many_arguments)]
    pub fn shadow(&mut self, canvas: &mut Canvas, area: Area, body: [f32; 4], radius: f32, sigma: f32, inner: bool, hole: &Round, clip: &Clip, edges: &[Edge], color: u32, phase: i32) {
        let ink = Ink::Plain(color);
        let half = ((body[2] - body[0]) / 2.0, (body[3] - body[1]) / 2.0);
        let middle = ((body[0] + body[2]) / 2.0, (body[1] + body[3]) / 2.0);
        // Прямые углы размываются по каждой стороне отдельно, и доли просто умножаются. У круглых доля зависит от расстояния до дуги.
        let square = radius < sigma * 1.2;
        let radius = if square { 0.0 } else { radius.min(half.0.min(half.1).max(0.0)) };
        let table = soft_edge();
        // Узкая фигура при сильном размытии бледнеет: ей не хватает ширины.
        let depth = |size: f32| if sigma <= 0.01 { 1.0 } else { 1.0 - 2.0 * table_at(&table, size / sigma) };
        let most = depth(half.0) * depth(half.1);
        // На экране всего 32 ступени красного и синего, и бледная тень ложится полосами. Лёгкая зернистость, меньше одной ступени, их прячет.
        let spread = 1020.0 / (color >> 24).max(4) as f32;
        self.shape(canvas, area, clip, edges, &ink, |y, from, _, parts: &mut [u8]| {
            let dy = ((y as f32 + 0.5 - middle.1).abs() - half.1 + radius).max(0.0);
            let rise = (y as f32 + 0.5 - middle.1).abs() - half.1;
            for (index, part) in parts.iter_mut().enumerate() {
                let x = from + index as i32;
                if !inner && hole.is_full(y, x, x + 1) {
                    *part = 0;
                    continue;
                }
                let run = (x as f32 + 0.5 - middle.0).abs() - half.0;
                let dx = (run + radius).max(0.0);
                // Расстояние до края: снаружи больше нуля, внутри меньше.
                let away = if dx > 0.0 && dy > 0.0 { sqrt(dx * dx + dy * dy) - radius } else { run.max(rise) };
                let shade = if square && sigma > 0.01 {
                    table_at(&table, run / sigma) * table_at(&table, rise / sigma) * most
                } else if sigma <= 0.01 { (0.5 - away).clamp(0.0, 1.0) } else { table_at(&table, away / sigma) * most };
                let value = (if inner { 1.0 - shade } else { shade }) * 255.0;
                let grain = GRAIN[(y + phase) as usize & 3][x as usize & 3] as f32 / 8.0 - 0.9375;
                *part = (value + grain * spread.min(value).min(255.0 - value) + 0.5) as u8;
            }
            if inner { hole.cut(y, from, parts) } else { hole.cut_out(y, from, parts) }
            true
        });
    }
}
/// Запись отрезка в одной строке точек: он входит в точке `x`, выходит в `next`, а `area` — какую часть её высоты он занял.
#[inline]
fn mark(row: &mut [f32], x: f32, next: f32, area: f32, limit: f32) {
    let (x0, x1) = if x < next { (x, next) } else { (next, x) };
    let (x0, x1) = (x0.clamp(0.0, limit), x1.clamp(0.0, limit));
    let (cell, last) = (x0 as usize, ceil(x1) as usize);
    let start = cell as f32;
    if last <= cell + 1 {
        let part = 0.5 * (x0 + x1) - start;
        row[cell] += area - area * part;
        row[cell + 1] += area * part;
        return;
    }
    let per = 1.0 / (x1 - x0);
    let head = 1.0 - (x0 - start);
    let first = 0.5 * per * head * head;
    let tail = x1 - (last as f32 - 1.0);
    let end = 0.5 * per * tail * tail;
    row[cell] += area * first;
    if last == cell + 2 {
        row[cell + 1] += area * (1.0 - first - end);
    } else {
        let second = per * (1.5 - (x0 - start));
        row[cell + 1] += area * (second - first);
        row[cell + 2..last - 1].iter_mut().for_each(|one| *one += area * per);
        let before = second + (last - cell - 3) as f32 * per;
        row[last - 1] += area * (1.0 - before - end);
    }
    row[last] += area * end;
}
/// Порядок, в котором зажигаются точки клетки 4×4: так зерно ложится ровно, без пятен.
const GRAIN: [[u8; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];
/// Край размытой тени: какая её часть осталась на расстоянии от −3 до 3 размытий. Это площадь под колоколом Гаусса.
fn soft_edge() -> [f32; 49] {
    let mut table = [0.0; 49];
    let mut sum = 0.0;
    let bell = |at: usize| {
        let x = at as f32 / 8.0 - 3.0;
        exp(-x * x / 2.0)
    };
    for (at, to) in table.iter_mut().enumerate() {
        *to = sum;
        sum += (bell(at) + bell(at + 1)) / 2.0;
    }
    let whole = table[48];
    table.iter_mut().for_each(|one| *one = 1.0 - *one / whole);
    table
}
fn table_at(table: &[f32; 49], away: f32) -> f32 {
    let place = (away * 8.0 + 24.0).clamp(0.0, 47.999);
    let at = place as usize;
    table[at] + (table[at + 1] - table[at]) * (place - at as f32)
}

// ───────── Слои ─────────

impl Tools {
    /// Положить готовый слой на холст.
    pub fn merge(&mut self, canvas: &mut Canvas, layer: &Canvas, part: f32, mode: Word, clip: &Clip, edges: &[Edge]) {
        let area = cross(cross(layer.area, clip.area), canvas.area);
        if is_empty(area) {
            return;
        }
        let shapes = self.clip_shapes(area, clip, edges);
        let part = (part.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
        let wide = (area[2] - area[0]) as usize;
        let mut parts = alloc::vec![255u8; wide];
        for y in area[1]..area[3] {
            parts.fill(255);
            if !clip.is_plain(y, area[0], area[2]) {
                clip.rounds.iter().for_each(|round| round.cut(y, area[0], &mut parts));
                if let Some(shapes) = &shapes {
                    let row = &shapes[(y - area[1]) as usize * wide..][..wide];
                    parts.iter_mut().zip(row).for_each(|(part, own)| *part = (*part as u32 * *own as u32 / 255) as u8);
                }
            }
            let line = (y - layer.area[1]) as usize * layer.wide() + (area[0] - layer.area[0]) as usize;
            let from = &layer.dots[line..line + wide];
            for ((under, top), own) in canvas.row(y, area[0], area[2]).iter_mut().zip(from).zip(&parts) {
                let part = if *own == 255 { part } else { part * *own as u32 / 255 };
                let top = if part == 255 { *top } else { scale(*top, part) };
                if top >> 24 != 0 {
                    *under = if mode == w::normal { over(*under, top) } else { mix_mode(*under, top, mode) };
                }
            }
        }
    }
}
/// `mix-blend-mode`: верхний цвет не закрывает нижний, а считается вместе с ним.
fn mix_mode(under: u32, top: u32, mode: Word) -> u32 {
    let (b, s) = (under.to_le_bytes().map(|one| one as f32 / 255.0), top.to_le_bytes().map(|one| one as f32 / 255.0));
    let (ab, a) = (b[3], s[3]);
    let own = |value: f32, part: f32| if part > 0.0 { value / part } else { 0.0 };
    let hard = |b: f32, s: f32| if s <= 0.5 { 2.0 * b * s } else { 1.0 - 2.0 * (1.0 - b) * (1.0 - s) };
    let mut result = [0u8; 4];
    for index in 0..3 {
        let (cb, cs) = (own(b[index], ab), own(s[index], a));
        let both = match mode {
            w::multiply => cb * cs,
            w::screen => cb + cs - cb * cs,
            w::overlay => hard(cs, cb),
            w::hard_light => hard(cb, cs),
            w::darken => cb.min(cs),
            w::lighten => cb.max(cs),
            w::difference => (cb - cs).abs(),
            w::exclusion => cb + cs - 2.0 * cb * cs,
            w::color_dodge => if cb <= 0.0 { 0.0 } else if cs >= 1.0 { 1.0 } else { (cb / (1.0 - cs)).min(1.0) },
            w::color_burn => if cb >= 1.0 { 1.0 } else if cs <= 0.0 { 0.0 } else { 1.0 - ((1.0 - cb) / cs).min(1.0) },
            w::soft_light => {
                if cs <= 0.5 {
                    cb - (1.0 - 2.0 * cs) * cb * (1.0 - cb)
                } else {
                    let d = if cb <= 0.25 { ((16.0 * cb - 12.0) * cb + 4.0) * cb } else { sqrt(cb) };
                    cb + (2.0 * cs - 1.0) * (d - cb)
                }
            }
            w::plus_lighter => (cb * ab + cs * a).min(1.0),
            _ => cs,
        };
        let value = s[index] * (1.0 - ab) + b[index] * (1.0 - a) + a * ab * both;
        result[index] = (value.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    }
    result[3] = ((a + ab * (1.0 - a)) * 255.0 + 0.5) as u8;
    u32::from_le_bytes(result)
}
impl Canvas {
    /// Перевести все цвета по таблице: три новых цвета из трёх старых и постоянной добавки. Так работают `brightness`, `grayscale` и другие.
    pub fn recolor(&mut self, table: &[f32; 12]) {
        for dot in &mut self.dots {
            let part = *dot >> 24;
            if part == 0 {
                continue;
            }
            let [r, g, b, a] = dot.to_le_bytes().map(f32::from);
            let one = |at: usize| (table[at] * r + table[at + 1] * g + table[at + 2] * b + table[at + 3] * a).clamp(0.0, a) as u8;
            *dot = u32::from_le_bytes([one(0), one(4), one(8), part as u8]);
        }
    }
    /// Размыть. Три прохода подряд, где каждая точка становится средним своих соседей, почти не отличить от настоящего размытия.
    pub fn blur(&mut self, sigma: f32) {
        let size = (sigma * 1.88 + 0.5) as usize;
        if size < 2 {
            return;
        }
        let (wide, high) = (self.wide(), (self.area[3] - self.area[1]).max(0) as usize);
        let mut line = Vec::new();
        // У чётного числа соседей нет середины: первый проход берёт её левее, второй правее, третий — на одного соседа больше.
        let half = size / 2;
        let steps = if size % 2 == 1 { [(size, half); 3] } else { [(size, half), (size, half - 1), (size + 1, half)] };
        for (size, before) in steps {
            for y in 0..high {
                average(&mut self.dots, y * wide, 1, wide, (size, before), &mut line);
            }
            for x in 0..wide {
                average(&mut self.dots, x, wide, high, (size, before), &mut line);
            }
        }
    }
    /// Сделать из рисунка маску: чем точка ярче, тем она непрозрачнее.
    pub fn lights(&mut self) {
        for dot in &mut self.dots {
            let [r, g, b, _] = dot.to_le_bytes().map(u32::from);
            *dot = (r * 54 + g * 183 + b * 19) / 256 << 24;
        }
    }
    /// Соединить маску с той, что под ней. Важна только прозрачность.
    pub fn compose(&mut self, under: &Canvas, way: Word) {
        for (dot, under) in self.dots.iter_mut().zip(&under.dots) {
            let (top, under) = (*dot >> 24, *under >> 24);
            let part = match way {
                w::subtract => top * (255 - under),
                w::intersect => top * under,
                w::exclude => top * (255 - under) + under * (255 - top),
                _ => top * 255 + under * (255 - top),
            };
            *dot = part / 255 << 24;
        }
    }
    /// Оставить от слоя только то, где маска непрозрачна.
    pub fn keep(&mut self, mask: &Canvas) {
        self.dots.iter_mut().zip(&mask.dots).for_each(|(dot, mask)| *dot = scale(*dot, *mask >> 24));
    }
    /// Тень по форме слоя: цвет один, прозрачность — его.
    pub fn tinted(&self, color: u32, dx: i32, dy: i32) -> Canvas {
        let color = premultiplied(color);
        let area = [self.area[0] + dx, self.area[1] + dy, self.area[2] + dx, self.area[3] + dy];
        Canvas { area, dots: self.dots.iter().map(|dot| scale(color, *dot >> 24)).collect() }
    }
}
/// Заменить каждую из `count` точек, лежащих через `step`, средним из `size` соседей, из которых `before` стоят раньше неё.
fn average(dots: &mut [u32], start: usize, step: usize, count: usize, (size, before): (usize, usize), line: &mut Vec<u32>) {
    line.clear();
    line.extend((0..count).map(|index| dots[start + index * step]));
    let mut sum = [0u32; 4];
    let add = |sum: &mut [u32; 4], at: isize, plus: bool| {
        let dot = if at >= 0 && (at as usize) < count { line[at as usize] } else { 0 };
        for (total, value) in sum.iter_mut().zip(dot.to_le_bytes()) {
            *total = if plus { *total + value as u32 } else { *total - value as u32 };
        }
    };
    for at in 0..size as isize {
        add(&mut sum, at - before as isize, true);
    }
    for index in 0..count {
        dots[start + index * step] = u32::from_le_bytes(sum.map(|total| (total / size as u32) as u8));
        let left = index as isize - before as isize;
        add(&mut sum, left, false);
        add(&mut sum, left + size as isize, true);
    }
}
