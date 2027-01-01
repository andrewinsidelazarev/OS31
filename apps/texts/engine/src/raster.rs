//! Растеризатор: из контура буквы — картинка со сглаженными краями.
//!
//! ЗАДАЧА. Контур — замкнутая линия из отрезков и дуг. Для каждой точки экрана надо узнать, какая её ДОЛЯ лежит внутри
//! контура: 0 — снаружи, 255 — целиком внутри, между ними — край буквы. По этим долям буква потом смешивается с фоном.
//!
//! СПОСОБ («накопление площадей», как в font-rs и stb_truetype). Вместо того чтобы для каждой точки проверять,
//! внутри ли она, идём по отрезкам контура. Каждый отрезок, пересекая строку точек, оставляет в ней запись: «начиная
//! отсюда и до правого края закрашено на столько-то». Отрезок, идущий вниз, пишет со знаком плюс, вверх — минус, и за
//! правой стороной буквы записи взаимно гасятся. Потом по каждой строке идём слева направо и складываем записи — это
//! и есть доля закраски. Каждая точка обходится в несколько действий, как бы сложен ни был контур, а сглаживание
//! получается точным, без пробных точек.
//!
//! Дуги перед этим режутся на короткие отрезки — так мелко, чтобы ломаная отходила от дуги меньше чем на треть точки.

use crate::num::{abs, ceil, floor, sqrt};
use crate::ttf::{Face, Pen};
use alloc::{vec, vec::Vec};

/// Готовая буква: доли закраски и место относительно пера.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bitmap {
    /// На сколько точек левый край картинки правее пера (бывает и меньше нуля).
    pub left: i32,
    /// На сколько точек верх картинки ВЫШЕ базовой линии.
    pub top: i32,
    pub width: usize,
    pub height: usize,
    /// Доли закраски, строка за строкой, сверху вниз: 0 — пусто, 255 — закрашено.
    pub alpha: Vec<u8>,
}

/// Какой нужна буква.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shape {
    /// Кегль в точках экрана: столько точек занимает высота кегля шрифта.
    pub size: f32,
    /// Доля точки, на которую буква сдвинута вправо (от 0 до 1). Перо в строке стоит не на целых точках: если каждую
    /// букву округлять до целой, расстояния между буквами станут неровными.
    pub shift: f32,
    /// Наклонить: курсив для шрифта, у которого своего курсивного файла нет.
    pub slant: bool,
    /// Утолщить на столько точек: жирный для шрифта без своего жирного файла. 0 — не надо.
    pub bold: f32,
}

/// Наклон искусственного курсива: на каждую точку вверх — пятая часть точки вправо (около 11°).
const SLANT: f32 = 0.2;
/// Больше этого букву не рисуем: такой кегль — уже не текст, а память под неё — мегабайты.
const SIDE: usize = 1024;

/// Кусок контура в точках экрана. Ось Y уже смотрит вниз.
#[derive(Clone, Copy)]
enum Step {
    Start(f32, f32),
    Line(f32, f32),
    Curve(f32, f32, f32, f32),
}

/// Перо, которое записывает контур, сразу переводя единицы шрифта в точки экрана.
struct Trace {
    steps: Vec<Step>,
    scale: f32,
    shift: f32,
    slant: f32,
}
impl Trace {
    fn place(&self, x: f32, y: f32) -> (f32, f32) {
        ((x + y * self.slant) * self.scale + self.shift, -y * self.scale)
    }
}
impl Pen for Trace {
    fn start(&mut self, x: f32, y: f32) {
        let (x, y) = self.place(x, y);
        self.steps.push(Step::Start(x, y));
    }
    fn line(&mut self, x: f32, y: f32) {
        let (x, y) = self.place(x, y);
        self.steps.push(Step::Line(x, y));
    }
    fn curve(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        let ((cx, cy), (x, y)) = (self.place(cx, cy), self.place(x, y));
        self.steps.push(Step::Curve(cx, cy, x, y));
    }
}

/// Нарисовать глиф. `None` — глиф не прочитался. Пустая картинка (ширина 0) — у знака нет рисунка: пробел.
pub fn draw(face: &Face, glyph: u16, shape: Shape) -> Option<Bitmap> {
    let mut trace = Trace { steps: Vec::new(), scale: shape.size / f32::from(face.units), shift: shape.shift, slant: if shape.slant { SLANT } else { 0.0 } };
    if !face.outline(glyph, &mut trace) {
        return None;
    }
    let empty = Bitmap { left: 0, top: 0, width: 0, height: 0, alpha: Vec::new() };
    // Рамка, в которую помещается весь контур. Управляющие точки дуг лежат снаружи дуги, так что рамка выйдет с запасом.
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    let mut grow = |x: f32, y: f32| (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
    for step in &trace.steps {
        match *step {
            Step::Start(x, y) | Step::Line(x, y) => grow(x, y),
            Step::Curve(cx, cy, x, y) => {
                grow(cx, cy);
                grow(x, y);
            }
        }
    }
    if x1 < x0 || y1 < y0 {
        return Some(empty);
    }
    let (left, top) = (floor(x0) as i32, floor(y0) as i32);
    let (width, height) = ((ceil(x1) as i32 - left).max(1) as usize, (ceil(y1) as i32 - top).max(1) as usize);
    if width > SIDE || height > SIDE {
        return None;
    }
    let mut canvas = Canvas::new(width, height);
    let (dx, dy) = (-(left as f32), -(top as f32));
    // Начало контура и текущая точка: контур замыкается отрезком от последней точки к первой.
    let (mut first, mut here) = ((0.0, 0.0), (0.0, 0.0));
    let mut open = false;
    for step in &trace.steps {
        match *step {
            Step::Start(x, y) => {
                if open {
                    canvas.line(here, first);
                }
                (first, here, open) = ((x + dx, y + dy), (x + dx, y + dy), true);
            }
            Step::Line(x, y) => {
                canvas.line(here, (x + dx, y + dy));
                here = (x + dx, y + dy);
            }
            Step::Curve(cx, cy, x, y) => {
                canvas.curve(here, (cx + dx, cy + dy), (x + dx, y + dy));
                here = (x + dx, y + dy);
            }
        }
    }
    if open {
        canvas.line(here, first);
    }
    let mut bitmap = Bitmap { left, top: -top, width, height, alpha: canvas.finish() };
    if shape.bold > 0.0 {
        bitmap = thicken(&bitmap, shape.bold);
    }
    Some(bitmap)
}

/// Холст накопления: на каждую точку — одно дробное число, плюс по две лишние точки справа в каждой строке (туда
/// падают записи отрезков, касающихся правого края).
struct Canvas {
    width: usize,
    height: usize,
    stride: usize,
    sums: Vec<f32>,
}
impl Canvas {
    fn new(width: usize, height: usize) -> Canvas {
        Canvas { width, height, stride: width + 2, sums: vec![0.0; (width + 2) * height] }
    }
    /// Записать отрезок. Он должен лежать внутри холста: по X от 0 до ширины, по Y — где угодно (лишнее отрежется).
    fn line(&mut self, from: (f32, f32), to: (f32, f32)) {
        if from.1 == to.1 {
            return; // горизонтальный отрезок ничего не закрашивает
        }
        // Идём всегда сверху вниз; направление помним знаком.
        let (sign, top, bottom) = if from.1 < to.1 { (1.0, from, to) } else { (-1.0, to, from) };
        let slope = (bottom.0 - top.0) / (bottom.1 - top.1); // на сколько X меняется за одну строку
        let mut x = top.0;
        if top.1 < 0.0 {
            x -= top.1 * slope;
        }
        let rows = (top.1.max(0.0) as usize, (ceil(bottom.1).max(0.0) as usize).min(self.height));
        let limit = self.width as f32;
        for row in rows.0..rows.1 {
            let line = row * self.stride;
            // Какая часть строки по высоте накрыта отрезком и где он из неё выходит.
            let high = (row as f32 + 1.0).min(bottom.1) - (row as f32).max(top.1);
            let next = x + slope * high;
            let area = high * sign;
            let (x0, x1) = if x < next { (x, next) } else { (next, x) };
            let (x0, x1) = (x0.clamp(0.0, limit), x1.clamp(0.0, limit));
            let start = floor(x0);
            let (cell, last) = (start as usize, ceil(x1) as usize);
            if last <= cell + 1 {
                // Отрезок в этой строке не вышел за одну точку: площадь делится между ней и всем, что правее.
                let part = 0.5 * (x0 + x1) - start;
                self.sums[line + cell] += area - area * part;
                self.sums[line + cell + 1] += area * part;
            } else {
                // Отрезок пересёк несколько точек: в первой и последней — треугольнички, в средних — ровные доли.
                let per = 1.0 / (x1 - x0);
                let head = 1.0 - (x0 - start);
                let first = 0.5 * per * head * head;
                let tail = x1 - (last as f32 - 1.0);
                let end = 0.5 * per * tail * tail;
                self.sums[line + cell] += area * first;
                if last == cell + 2 {
                    self.sums[line + cell + 1] += area * (1.0 - first - end);
                } else {
                    let second = per * (1.5 - (x0 - start));
                    self.sums[line + cell + 1] += area * (second - first);
                    for middle in cell + 2..last - 1 {
                        self.sums[line + middle] += area * per;
                    }
                    let before = second + (last - cell - 3) as f32 * per;
                    self.sums[line + last - 1] += area * (1.0 - before - end);
                }
                self.sums[line + last] += area * end;
            }
            x = next;
        }
    }
    /// Дуга: режем на отрезки. Чем сильнее она изогнута, тем на большее число кусков.
    fn curve(&mut self, from: (f32, f32), pull: (f32, f32), to: (f32, f32)) {
        // Насколько управляющая точка отстоит от середины хорды — мера изгиба.
        let (bend_x, bend_y) = (from.0 - 2.0 * pull.0 + to.0, from.1 - 2.0 * pull.1 + to.1);
        let bend = bend_x * bend_x + bend_y * bend_y;
        if bend < 0.333 {
            return self.line(from, to);
        }
        let pieces = 1 + floor(sqrt(sqrt(3.0 * bend))) as usize;
        let mut here = from;
        for piece in 1..pieces {
            let t = piece as f32 / pieces as f32;
            let back = 1.0 - t;
            let next = (back * back * from.0 + 2.0 * back * t * pull.0 + t * t * to.0, back * back * from.1 + 2.0 * back * t * pull.1 + t * t * to.1);
            self.line(here, next);
            here = next;
        }
        self.line(here, to);
    }
    /// Сложить записи слева направо: получаются доли закраски.
    fn finish(self) -> Vec<u8> {
        let mut alpha = Vec::with_capacity(self.width * self.height);
        for row in self.sums.chunks_exact(self.stride) {
            let mut sum = 0.0;
            for value in &row[..self.width] {
                sum += value;
                // Контуры, обойдённые в другую сторону, дают отрицательную сумму, наложенные друг на друга — больше единицы.
                alpha.push((abs(sum).min(1.0) * 255.0 + 0.5) as u8);
            }
        }
        alpha
    }
}

/// Утолщить букву на `by` точек: каждая точка берёт самое тёмное из себя и соседей слева. Целая часть `by` — сколько
/// соседей берётся целиком, дробная — доля ещё одного.
fn thicken(thin: &Bitmap, by: f32) -> Bitmap {
    let (whole, part) = (floor(by) as usize, by - floor(by));
    let extra = whole + usize::from(part > 0.0);
    let width = thin.width + extra;
    let mut alpha = vec![0u8; width * thin.height];
    for (row, out) in alpha.chunks_exact_mut(width).enumerate() {
        let line = &thin.alpha[row * thin.width..(row + 1) * thin.width];
        let at = |x: usize, back: usize| x.checked_sub(back).and_then(|x| line.get(x)).copied().unwrap_or(0);
        for (x, out) in out.iter_mut().enumerate() {
            let mut dark = (0..=whole).map(|back| at(x, back)).max().unwrap_or(0);
            if part > 0.0 {
                dark = dark.max((f32::from(at(x, whole + 1)) * part) as u8);
            }
            *out = dark;
        }
    }
    Bitmap { left: thin.left, top: thin.top, width, height: thin.height, alpha }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Квадрат 2×2 точки со сдвигом на полточки: середина закрашена целиком, края — наполовину, углы — на четверть.
    #[test]
    fn square() {
        let mut canvas = Canvas::new(3, 3);
        let corners = [(0.5, 0.5), (2.5, 0.5), (2.5, 2.5), (0.5, 2.5)];
        for i in 0..4 {
            canvas.line(corners[i], corners[(i + 1) % 4]);
        }
        assert_eq!(canvas.finish(), [64, 128, 64, 128, 255, 128, 64, 128, 64]);
    }
    /// Треугольник: закрашена ровно половина площади рамки.
    #[test]
    fn triangle() {
        let mut canvas = Canvas::new(8, 8);
        let corners = [(0.0, 0.0), (8.0, 8.0), (0.0, 8.0)];
        for i in 0..3 {
            canvas.line(corners[i], corners[(i + 1) % 3]);
        }
        let ink: u32 = canvas.finish().iter().map(|&value| u32::from(value)).sum();
        assert!((ink as f32 / 255.0 - 32.0).abs() < 0.1, "{ink}");
    }
    /// Четыре дуги с управляющими точками в углах квадрата — «скруглённый квадрат». Его площадь известна точно:
    /// четверть — это треугольник r²/2 и сегмент между хордой и дугой, а он у параболы равен двум третям
    /// треугольника из трёх её точек: r²/3. Ломаная из семи отрезков срезает с каждого сегмента 1/49 его площади.
    #[test]
    fn rounded() {
        let mut canvas = Canvas::new(40, 40);
        let (c, r) = (20.0, 18.0);
        let points = [(c + r, c), (c + r, c + r), (c, c + r), (c - r, c + r), (c - r, c), (c - r, c - r), (c, c - r), (c + r, c - r)];
        for i in 0..4 {
            canvas.curve(points[i * 2], points[i * 2 + 1], points[(i * 2 + 2) % 8]);
        }
        let ink: f32 = canvas.finish().iter().map(|&value| f32::from(value)).sum::<f32>() / 255.0;
        let wanted = 4.0 * (r * r / 2.0 + r * r / 3.0 * (1.0 - 1.0 / 49.0));
        assert!((ink - wanted).abs() < 0.5, "{ink} {wanted}");
    }
    #[test]
    fn thicker() {
        let thin = Bitmap { left: 1, top: 2, width: 3, height: 1, alpha: vec![0, 200, 0] };
        let bold = thicken(&thin, 1.5);
        assert_eq!((bold.width, bold.alpha), (5, vec![0, 200, 200, 100, 0]));
    }
}
