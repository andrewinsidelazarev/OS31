//! Ломаные — в точки. Край фигуры редко проходит точно по границе точки, поэтому считается, какую её часть фигура закрывает: так края
//! выходят гладкими.
//!
//! Каждая строка делится на восемь тонких. В тонкой строке находятся места, где её пересекает контур, и между ними закрашивается; вдоль
//! строки доля считается точно.
use super::path::{Lines, Matrix};
use os::codec::{add, room};
use os::{Error, Result, alloc::vec::Vec, sqrt};

const THIN: i32 = 8;
/// Точка закрыта целиком.
const FULL: i32 = 256 * THIN;

/// Чем красить: цвет и непрозрачность или градиент.
pub enum Brush {
    Color([u8; 3], f32),
    Gradient(Gradient),
}

/// Плавный переход: готовая полоса цветов и правило, какое место полосы под точкой.
pub struct Gradient {
    /// Цвета, уже умноженные на непрозрачность.
    strip: Vec<[f32; 4]>,
    /// Из точек картинки — в числа градиента.
    back: Matrix,
    linear: bool,
    line: [f32; 5],
    how: Beyond,
}
/// Что за краями полосы.
#[derive(Clone, Copy, PartialEq)]
enum Beyond {
    Same,
    Mirror,
    Again,
}
impl Gradient {
    /// `line`: у прямого — начало и конец, у круглого — откуда расходится, середина и радиус. `None` — такого не нарисовать.
    pub fn new(stops: &[(f32, [f32; 4])], line: [f32; 5], linear: bool, back: Matrix, how: &str) -> Result<Option<Gradient>> {
        let [x0, y0, x1, y1, r] = line;
        let mut line = line;
        if linear {
            let far = (x1 - x0) * (x1 - x0) + (y1 - y0) * (y1 - y0);
            if far <= 0.0 {
                return Ok(None);
            }
            line = [x0, y0, (x1 - x0) / far, (y1 - y0) / far, 0.0];
        } else {
            if r <= 0.0 {
                return Ok(None);
            }
            // Точка, откуда расходится свет, должна быть внутри круга.
            let far = sqrt((x0 - x1) * (x0 - x1) + (y0 - y1) * (y0 - y1));
            if far > r * 0.99 {
                let k = r * 0.99 / far;
                (line[0], line[1]) = (x1 + (x0 - x1) * k, y1 + (y0 - y1) * k);
            }
        }
        let mut strip = room::<[f32; 4]>(256)?;
        for (i, to) in strip.iter_mut().enumerate() {
            let t = i as f32 / 255.0;
            let next = stops.iter().position(|stop| stop.0 > t).unwrap_or(stops.len());
            let (a, b) = (stops[next.max(1) - 1], stops[next.min(stops.len() - 1)]);
            let k = if b.0 > a.0 { ((t - a.0) / (b.0 - a.0)).clamp(0.0, 1.0) } else { 0.0 };
            let color: [f32; 4] = core::array::from_fn(|c| a.1[c] + (b.1[c] - a.1[c]) * k);
            *to = [color[0] * color[3], color[1] * color[3], color[2] * color[3], color[3]];
        }
        let how = match how {
            "reflect" => Beyond::Mirror,
            "repeat" => Beyond::Again,
            _ => Beyond::Same,
        };
        Ok(Some(Gradient { strip, back, linear, line, how }))
    }
    fn color(&self, x: f32, y: f32) -> [f32; 4] {
        let (x, y) = self.back.of((x, y));
        let [x0, y0, x1, y1, r] = self.line;
        let (dx, dy) = (x - x0, y - y0);
        let t = if self.linear {
            dx * x1 + dy * y1
        } else {
            // На каком из кругов, что растут от начала к краю, лежит точка.
            let (cx, cy) = (x1 - x0, y1 - y0);
            let (a, b, c) = (r * r - cx * cx - cy * cy, dx * cx + dy * cy, dx * dx + dy * dy);
            (sqrt((b * b + a * c).max(0.0)) - b) / a
        };
        let part = |t: f32| t - (t as i32) as f32;
        let t = match self.how {
            Beyond::Same => t,
            Beyond::Again => {
                if t < 0.0 {
                    1.0 + part(t)
                } else {
                    part(t)
                }
            }
            Beyond::Mirror => {
                let t = part(t.abs() / 2.0) * 2.0;
                if t > 1.0 { 2.0 - t } else { t }
            }
        };
        self.strip[(t.clamp(0.0, 1.0) * 255.0 + 0.5) as usize]
    }
}

/// Отрезок контура: верх, низ, где он вверху и насколько смещается на строку; куда шёл — вниз или вверх.
struct Edge {
    top: f32,
    bottom: f32,
    x: f32,
    slope: f32,
    way: i32,
}

/// Чем заливается фигура: краской — на картинку — или ничем: только записать, какую часть каждой точки она закрыла.
pub enum Ink<'a> {
    Brush(&'a Brush),
    Cover(&'a mut Vec<u8>),
}

/// Слой. На точку — красный, зелёный, синий, уже умноженные на непрозрачность, и она сама.
struct Layer {
    dots: Vec<u8>,
    /// Где на нём что-то есть: слева, сверху, справа, снизу.
    used: [usize; 4],
}
/// Полоса картинки: слои друг на друге, рисуют на верхнем.
pub struct Canvas {
    layers: Vec<Layer>,
    width: usize,
    rows: usize,
    from: usize,
    edges: Vec<Edge>,
    active: Vec<u32>,
    /// Насколько меняется закрытая часть от точки к точке.
    change: Vec<i32>,
    crossings: Vec<(i32, i32)>,
}
impl Canvas {
    pub fn new(width: usize, rows: usize) -> Result<Canvas> {
        let mut canvas =
            Canvas { layers: Vec::new(), width, rows, from: 0, edges: Vec::new(), active: Vec::new(), change: room(width + 2)?, crossings: Vec::new() };
        canvas.open()?;
        Ok(canvas)
    }
    /// Чистая полоса, начиная со строки `from`.
    pub fn begin(&mut self, from: usize) {
        self.layers.truncate(1);
        self.layers[0].dots.fill(0);
        self.from = from;
    }
    pub fn rows(&self) -> impl Iterator<Item = &[u8]> {
        self.layers[0].dots.chunks_exact(self.width * 4)
    }
    /// Место для записи закрытых частей.
    pub fn cover(&self) -> Result<Vec<u8>> {
        room(self.width * self.rows)
    }
    pub fn open(&mut self) -> Result {
        if self.layers.len() > 8 {
            return Err(Error::TOO_BIG);
        }
        let dots = room(self.width * self.rows * 4)?;
        add(&mut self.layers, Layer { dots, used: [self.width, self.rows, 0, 0] })
    }
    /// Верхний слой — маска для слоя под ним.
    pub fn mask(&mut self, solid: bool) {
        let Some(mask) = self.layers.pop() else { return };
        let Some(to) = self.layers.last_mut() else { return };
        for (to, mask) in to.dots.chunks_exact_mut(4).zip(mask.dots.chunks_exact(4)) {
            if to[3] != 0 {
                let [r, g, b, a] = [0, 1, 2, 3].map(|k| u32::from(mask[k]));
                let share = if solid { a } else { (r * 54 + g * 183 + b * 19 + 128) >> 8 };
                to.iter_mut().for_each(|v| *v = ((u32::from(*v) * share + 127) / 255) as u8);
            }
        }
    }
    /// Положить верхний слой на тот, что под ним.
    pub fn close(&mut self, solid: f32) {
        let Some(top) = self.layers.pop() else { return };
        let Some(to) = self.layers.last_mut() else { return };
        let share = (solid * 256.0 + 0.5) as u32;
        let [x0, y0, x1, y1] = top.used;
        for y in y0..y1 {
            let line = (y * self.width + x0) * 4..(y * self.width + x1) * 4;
            for (to, dot) in to.dots[line.clone()].chunks_exact_mut(4).zip(top.dots[line].chunks_exact(4)) {
                if dot[3] != 0 {
                    let rest = 255 - (u32::from(dot[3]) * share >> 8);
                    to.iter_mut().zip(dot).for_each(|(to, &v)| *to = ((u32::from(v) * share >> 8) + (u32::from(*to) * rest + 127) / 255).min(255) as u8);
                }
            }
        }
        if x0 < x1 {
            grow(&mut to.used, top.used);
        }
    }

    /// Залить фигуру. `even_odd` — закрашено то, что обведено нечётное число раз; иначе — всё, что обведено.
    /// `clip` — какая часть каждой точки видна после обрезки.
    pub fn fill(&mut self, lines: &Lines, matrix: Matrix, even_odd: bool, mut ink: Ink, clip: Option<&[u8]>) -> Result {
        let (first, last) = (self.from as f32, (self.from + self.rows) as f32);
        self.edges.clear();
        for (points, _) in lines.each() {
            let Some(&end) = points.last() else { continue };
            let mut a = matrix.of(end);
            for &p in points {
                let b = matrix.of(p);
                let (up, down, way) = if a.1 < b.1 { (a, b, 1) } else { (b, a, -1) };
                a = b;
                // Прямые вдоль строки ничего не меняют; то, что выше и ниже полосы, — тоже.
                if up.1 < down.1 && down.1 > first && up.1 < last && up.0.abs() < 1e7 && down.0.abs() < 1e7 {
                    let slope = (down.0 - up.0) / (down.1 - up.1);
                    let top = up.1.max(first);
                    add(&mut self.edges, Edge { top, bottom: down.1.min(last), x: up.0 + (top - up.1) * slope, slope, way })?;
                }
            }
        }
        if self.edges.is_empty() {
            return Ok(());
        }
        self.edges.sort_unstable_by(|a, b| a.top.total_cmp(&b.top));
        self.active.clear();
        let mut next = 0;
        for row in self.edges[0].top as usize..self.from + self.rows {
            let (top, bottom) = (row as f32, (row + 1) as f32);
            while self.edges.get(next).is_some_and(|edge| edge.top < bottom) {
                add(&mut self.active, next as u32)?;
                next += 1;
            }
            let edges = &self.edges;
            self.active.retain(|&i| edges[i as usize].bottom > top);
            if self.active.is_empty() {
                if next == self.edges.len() {
                    break;
                }
                continue;
            }
            let (mut left, mut right) = (self.width, 0);
            for thin in 0..THIN {
                let y = top + (thin as f32 + 0.5) / THIN as f32;
                self.crossings.clear();
                for &i in &self.active {
                    let edge = &self.edges[i as usize];
                    if edge.top <= y && y < edge.bottom {
                        let x = (edge.x + (y - edge.top) * edge.slope).clamp(0.0, self.width as f32);
                        add(&mut self.crossings, ((x * 256.0 + 0.5) as i32, edge.way))?;
                    }
                }
                self.crossings.sort_unstable();
                let mut turns = 0;
                for &(x, way) in &self.crossings {
                    let was = turns != 0;
                    turns = if even_odd { turns ^ 1 } else { turns + way };
                    let side = i32::from(turns != 0) - i32::from(was); // начало закрашенного или конец
                    if side == 0 {
                        continue;
                    }
                    let (at, inside) = ((x >> 8) as usize, x & 255);
                    self.change[at] += side * (256 - inside);
                    self.change[at + 1] += side * inside;
                    (left, right) = (left.min(at), right.max(at + 1));
                }
            }
            if left < right {
                let (at, end) = ((row - self.from) * self.width, right.min(self.width));
                match &mut ink {
                    Ink::Brush(brush) => self.paint(row, left, end, brush, clip.map(|clip| &clip[at..at + self.width])),
                    Ink::Cover(to) => {
                        let mut covered = 0;
                        for (to, change) in to[at + left..at + end].iter_mut().zip(&self.change[left..end]) {
                            covered += change;
                            *to = (*to).max((covered * 255 / FULL).clamp(0, 255) as u8);
                        }
                    }
                }
                self.change[left..=right].fill(0);
            }
        }
        Ok(())
    }
    /// Положить цвет на точки строки: закрытая часть каждой уже сосчитана.
    fn paint(&mut self, row: usize, left: usize, right: usize, brush: &Brush, clip: Option<&[u8]>) {
        let Some(layer) = self.layers.last_mut() else { return };
        let row_here = row - self.from;
        grow(&mut layer.used, [left, row_here, right, row_here + 1]);
        let line = &mut layer.dots[row_here * self.width * 4..][..self.width * 4];
        let plain = match brush {
            Brush::Color([r, g, b], solid) if *solid >= 1.0 => Some([*r, *g, *b, 255]),
            _ => None,
        };
        let mut covered = 0;
        for x in left..right {
            covered += self.change[x];
            let seen = clip.map_or(255, |clip| clip[x]);
            if covered <= 0 || seen == 0 {
                continue;
            }
            let dot = &mut line[x * 4..][..4];
            if let Some(color) = plain.filter(|_| covered == FULL && seen == 255) {
                dot.copy_from_slice(&color);
                continue;
            }
            let share = covered as f32 / FULL as f32 * f32::from(seen) / 255.0;
            let color = match brush {
                Brush::Color(color, solid) => [f32::from(color[0]) * solid, f32::from(color[1]) * solid, f32::from(color[2]) * solid, *solid],
                Brush::Gradient(gradient) => gradient.color(x as f32 + 0.5, row as f32 + 0.5),
            };
            let rest = 1.0 - color[3] * share;
            for k in 0..3 {
                dot[k] = (f32::from(dot[k]) * rest + color[k] * share + 0.5) as u8;
            }
            dot[3] = (f32::from(dot[3]) * rest + 255.0 * color[3] * share + 0.5) as u8;
        }
    }
}
/// Расширить место так, чтобы в него вошло и другое.
fn grow(to: &mut [usize; 4], more: [usize; 4]) {
    *to = [to[0].min(more[0]), to[1].min(more[1]), to[2].max(more[2]), to[3].max(more[3])];
}
