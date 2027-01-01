//! Фигуры — в ломаные линии: кривые режутся на отрезки такой длины, чтобы на картинке этого не было видно. Обводка — тоже фигура.
use super::style::{Cap, Join, Numbers, Style, length};
use core::f32::consts::{FRAC_PI_2, PI};
use os::codec::add;
use os::{Result, alloc::vec::Vec, atan2, cos, sin, sqrt};

pub type Point = (f32, f32);

/// Преобразование: x' = a·x + c·y + e, y' = b·x + d·y + f.
#[derive(Clone, Copy)]
pub struct Matrix(pub [f32; 6]);
impl Matrix {
    pub const ONE: Matrix = Matrix([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    pub fn of(&self, (x, y): Point) -> Point {
        let [a, b, c, d, e, f] = self.0;
        (a * x + c * y + e, b * x + d * y + f)
    }
    /// Сначала `inner`, потом это.
    pub fn then(self, inner: Matrix) -> Matrix {
        let ([a, b, c, d, ..], [ia, ib, ic, id, ie, if_]) = (self.0, inner.0);
        let (e, f) = self.of((ie, if_));
        Matrix([a * ia + c * ib, b * ia + d * ib, a * ic + c * id, b * ic + d * id, e, f])
    }
    /// Обратное. Его нет, если всё сплющено в линию.
    pub fn back(self) -> Option<Matrix> {
        let [a, b, c, d, e, f] = self.0;
        let whole = a * d - b * c;
        if whole.abs() < 1e-12 || !whole.is_finite() {
            return None;
        }
        let (a, b, c, d) = (d / whole, -b / whole, -c / whole, a / whole);
        Some(Matrix([a, b, c, d, -(a * e + c * f), -(b * e + d * f)]))
    }
    /// Во сколько раз увеличивает — в среднем.
    pub fn size(&self) -> f32 {
        let [a, b, c, d, ..] = self.0;
        sqrt((a * d - b * c).abs())
    }
    /// Из свойства `transform`: действия подряд.
    pub fn read(mut text: &str) -> Matrix {
        let mut all = Matrix::ONE;
        while let Some((name, rest)) = text.split_once('(') {
            let Some((inside, rest)) = rest.split_once(')') else { break };
            text = rest;
            let mut numbers = Numbers::new(inside);
            let v: [Option<f32>; 6] = core::array::from_fn(|_| numbers.next());
            let first = v[0].unwrap_or(0.0);
            let turn = first * PI / 180.0;
            let one = match name.trim_matches(|c: char| c == ',' || c.is_ascii_whitespace()) {
                "matrix" => Matrix(v.map(|v| v.unwrap_or(0.0))),
                "translate" => Matrix([1.0, 0.0, 0.0, 1.0, first, v[1].unwrap_or(0.0)]),
                "scale" => Matrix([first, 0.0, 0.0, v[1].unwrap_or(first), 0.0, 0.0]),
                "rotate" => {
                    let (x, y, s, c) = (v[1].unwrap_or(0.0), v[2].unwrap_or(0.0), sin(turn), cos(turn));
                    Matrix([c, s, -s, c, x - c * x + s * y, y - s * x - c * y])
                }
                "skewX" => Matrix([1.0, 0.0, sin(turn) / cos(turn), 1.0, 0.0, 0.0]),
                "skewY" => Matrix([1.0, sin(turn) / cos(turn), 0.0, 1.0, 0.0, 0.0]),
                _ => Matrix::ONE,
            };
            all = all.then(one);
        }
        all
    }
}

/// Ломаные подряд: точки и где кончается каждая.
#[derive(Default)]
pub struct Lines {
    points: Vec<Point>,
    /// Конец ломаной в списке точек и замкнута ли она.
    ends: Vec<(usize, bool)>,
}
impl Lines {
    pub fn clear(&mut self) {
        self.points.clear();
        self.ends.clear();
    }
    /// Каждая ломаная и замкнута ли она.
    pub fn each(&self) -> impl Iterator<Item = (&[Point], bool)> {
        let mut from = 0;
        self.ends.iter().map(move |&(end, closed)| (&self.points[core::mem::replace(&mut from, end)..end], closed))
    }
    /// Место фигуры: слева, сверху, справа, снизу.
    pub fn bounds(&self) -> [f32; 4] {
        let far = f32::INFINITY;
        self.points.iter().fold([far, far, -far, -far], |[x0, y0, x1, y1], &(x, y)| [x0.min(x), y0.min(y), x1.max(x), y1.max(y)])
    }
    fn point(&mut self, p: Point) -> Result {
        if p.0.is_finite() && p.1.is_finite() { add(&mut self.points, p) } else { Ok(()) }
    }
    fn end(&mut self, closed: bool) -> Result {
        let from = self.ends.last().map_or(0, |end| end.0);
        if self.points.len() > from { add(&mut self.ends, (self.points.len(), closed)) } else { Ok(()) }
    }
    /// Кривая от `a` до `d`: `b` и `c` её притягивают. `size` — во сколько раз фигуру увеличат.
    fn curve(&mut self, a: Point, b: Point, c: Point, d: Point, size: f32) -> Result {
        let bend = |a: Point, b: Point, c: Point| (a.0 - 2.0 * b.0 + c.0).abs() + (a.1 - 2.0 * b.1 + c.1).abs();
        let count = (sqrt(bend(a, b, c).max(bend(b, c, d)) * size * 6.0) as u32 + 1).min(300);
        for i in 1..count {
            let t = i as f32 / count as f32;
            let u = 1.0 - t;
            let (ka, kb, kc, kd) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
            self.point((ka * a.0 + kb * b.0 + kc * c.0 + kd * d.0, ka * a.1 + kb * b.1 + kc * c.1 + kd * d.1))?;
        }
        self.point(d)
    }
    /// Часть эллипса вокруг `o` от угла `from` на угол `by`; сам эллипс повёрнут на `turn`.
    fn arc(&mut self, o: Point, (rx, ry): Point, turn: f32, from: f32, by: f32, size: f32) -> Result {
        let step = 2.0 * sqrt(0.2 / (rx.max(ry) * size).max(0.2));
        let count = ((by.abs() / step) as u32 + 1).min(400);
        let (s, c) = (sin(turn), cos(turn));
        for i in 1..=count {
            let angle = from + by * i as f32 / count as f32;
            let (x, y) = (rx * cos(angle), ry * sin(angle));
            self.point((o.0 + x * c - y * s, o.1 + x * s + y * c))?;
        }
        Ok(())
    }
    /// Дуга из команды `A`: файл называет не середину эллипса, а начало и конец дуги.
    fn arc_to(&mut self, a: Point, b: Point, radius: Point, turn: f32, large: bool, sweep: bool, size: f32) -> Result {
        let (mut rx, mut ry) = (radius.0.abs(), radius.1.abs());
        if rx < 1e-6 || ry < 1e-6 || a == b {
            return self.point(b);
        }
        let (s, c) = (sin(turn), cos(turn));
        let (dx, dy) = ((a.0 - b.0) / 2.0, (a.1 - b.1) / 2.0);
        let (x, y) = (c * dx + s * dy, c * dy - s * dx);
        let far = (x / rx) * (x / rx) + (y / ry) * (y / ry);
        if far > 1.0 {
            (rx, ry) = (rx * sqrt(far), ry * sqrt(far)); // до конца не достать: эллипс растёт
        }
        let (u, v) = (x / rx, y / ry);
        let k = sqrt(((1.0 - u * u - v * v) / (u * u + v * v)).max(0.0)) * if large == sweep { -1.0 } else { 1.0 };
        let (cx, cy) = (k * rx * v, -k * ry * u);
        let o = (c * cx - s * cy + (a.0 + b.0) / 2.0, s * cx + c * cy + (a.1 + b.1) / 2.0);
        let from = atan2((y - cy) / ry, (x - cx) / rx);
        let mut by = atan2((-y - cy) / ry, (-x - cx) / rx) - from;
        if sweep && by < 0.0 {
            by += 2.0 * PI;
        } else if !sweep && by > 0.0 {
            by -= 2.0 * PI;
        }
        self.arc(o, (rx, ry), turn, from, by, size)?;
        if let Some(last) = self.points.last_mut() {
            *last = b;
        }
        Ok(())
    }

    /// Фигура по имени элемента. `false` — такой нет или рисовать нечего.
    pub fn shape<'t>(&mut self, name: &str, get: impl Fn(&str) -> Option<&'t str>, view: (f32, f32), size: f32) -> Result<bool> {
        let across = |name: &str| get(name).and_then(|v| length(v, view.0));
        let down = |name: &str| get(name).and_then(|v| length(v, view.1));
        let (x, y) = (|name: &str| across(name).unwrap_or(0.0), |name: &str| down(name).unwrap_or(0.0));
        match name {
            "path" => self.path(get("d").unwrap_or(""), size)?,
            "rect" => {
                let (x, y, w, h) = (x("x"), y("y"), x("width"), y("height"));
                if w <= 0.0 || h <= 0.0 {
                    return Ok(false);
                }
                let (rx, ry) = (across("rx").or(down("ry")).unwrap_or(0.0).clamp(0.0, w / 2.0), down("ry").or(across("rx")).unwrap_or(0.0).clamp(0.0, h / 2.0));
                if rx <= 0.0 || ry <= 0.0 {
                    [(x, y), (x + w, y), (x + w, y + h), (x, y + h)].into_iter().try_for_each(|p| self.point(p))?;
                } else {
                    for (k, o) in [(x + w - rx, y + ry), (x + w - rx, y + h - ry), (x + rx, y + h - ry), (x + rx, y + ry)].into_iter().enumerate() {
                        let from = (k as f32 - 1.0) * FRAC_PI_2;
                        self.point((o.0 + rx * cos(from), o.1 + ry * sin(from)))?;
                        self.arc(o, (rx, ry), 0.0, from, FRAC_PI_2, size)?;
                    }
                }
                self.end(true)?;
            }
            "circle" | "ellipse" => {
                let r = get("r").and_then(|v| length(v, sqrt((view.0 * view.0 + view.1 * view.1) / 2.0)));
                let (rx, ry) = if name == "circle" {
                    (r.unwrap_or(0.0), r.unwrap_or(0.0))
                } else {
                    (across("rx").or(down("ry")).unwrap_or(0.0), down("ry").or(across("rx")).unwrap_or(0.0))
                };
                if rx <= 0.0 || ry <= 0.0 {
                    return Ok(false);
                }
                self.arc((x("cx"), y("cy")), (rx, ry), 0.0, 0.0, 2.0 * PI, size)?;
                self.end(true)?;
            }
            "line" => {
                self.point((x("x1"), y("y1")))?;
                self.point((x("x2"), y("y2")))?;
                self.end(false)?;
            }
            "polyline" | "polygon" => {
                let mut numbers = Numbers::new(get("points").unwrap_or(""));
                while let (Some(x), Some(y)) = (numbers.next(), numbers.next()) {
                    self.point((x, y))?;
                }
                self.end(name == "polygon")?;
            }
            _ => return Ok(false),
        }
        Ok(!self.ends.is_empty())
    }

    /// Контур из свойства `d`: буква — действие, за ней числа. Большая буква — места на картинке, маленькая — сдвиги от прошлого.
    /// Испорчен — рисуется то, что было до ошибки.
    fn path(&mut self, text: &str, size: f32) -> Result {
        let mut n = Numbers::new(text);
        let (mut at, mut start, mut pull) = ((0.0, 0.0), (0.0, 0.0), (0.0, 0.0)); // где перо, начало контура, чем притянута прошлая кривая
        let (mut act, mut before, mut drawing) = (0u8, 0u8, false);
        loop {
            Numbers::skip(&mut n);
            match n.0.split_first() {
                None => break,
                Some((&c, rest)) if c.is_ascii_alphabetic() => {
                    act = c;
                    n.0 = rest;
                }
                // Буква не повторена — действие прежнее; после «перейти» — «провести».
                _ => {
                    act = match act {
                        b'M' => b'L',
                        b'm' => b'l',
                        b'Z' | b'z' | 0 => break,
                        act => act,
                    }
                }
            }
            let (kind, base) = (act.to_ascii_uppercase(), if act.is_ascii_lowercase() { at } else { (0.0, 0.0) });
            if kind == b'Z' {
                self.end(true)?;
                (at, drawing, before) = (start, false, kind);
                continue;
            }
            let mut pair = || Some((n.next()? + base.0, n.next()? + base.1));
            if kind == b'M' {
                let Some(p) = pair() else { break };
                self.end(false)?;
                (at, start, drawing, before) = (p, p, false, kind);
                continue;
            }
            if !drawing {
                self.point(at)?;
                drawing = true;
            }
            // Гладкое продолжение: притягивает точка, обратная прошлой.
            let mirror = |same: &[u8]| if same.contains(&before) { (2.0 * at.0 - pull.0, 2.0 * at.1 - pull.1) } else { at };
            let to = match kind {
                b'L' => pair().map(|p| (p, p, p)),
                b'H' => n.next().map(|x| (x + base.0, at.1)).map(|p| (p, p, p)),
                b'V' => n.next().map(|y| (at.0, y + base.1)).map(|p| (p, p, p)),
                b'C' => (|| Some((pair()?, pair()?, pair()?)))(),
                b'S' => (|| Some((mirror(b"CS"), pair()?, pair()?)))(),
                b'Q' => (|| pair().zip(pair()).map(|(q, p)| (q, q, p)))(),
                b'T' => pair().map(|p| (mirror(b"QT"), mirror(b"QT"), p)),
                b'A' => {
                    let arc = (|| Some((n.next()?, n.next()?, n.next()?, n.flag()?, n.flag()?, n.next()? + base.0, n.next()? + base.1)))();
                    let Some((rx, ry, turn, large, sweep, x, y)) = arc else { break };
                    self.arc_to(at, (x, y), (rx, ry), turn * PI / 180.0, large, sweep, size)?;
                    (at, before) = ((x, y), kind);
                    continue;
                }
                _ => None,
            };
            let Some((b, c, p)) = to else { break };
            match kind {
                b'C' | b'S' => self.curve(at, b, c, p, size)?,
                b'Q' | b'T' => {
                    // Кривая с одной притягивающей точкой — та же, но точка поделена на две.
                    let part = |a: Point| (a.0 + (b.0 - a.0) * 2.0 / 3.0, a.1 + (b.1 - a.1) * 2.0 / 3.0);
                    self.curve(at, part(at), part(p), p, size)?;
                }
                _ => self.point(p)?,
            }
            (pull, at, before) = (c, p, kind);
        }
        self.end(false)
    }

    // ---- Обводка ----

    /// Обводка — тоже фигура: каждый отрезок становится полоской, а на изломах и концах добавляются уголки и круги. Все куски обходятся в
    /// одну сторону, поэтому там, где они лежат друг на друге, выходит одно сплошное пятно.
    pub fn outline(&self, style: &Style, size: f32, view: (f32, f32), to: &mut Lines) -> Result {
        let half = style.width / 2.0;
        let all = sqrt((view.0 * view.0 + view.1 * view.1) / 2.0);
        let mut dash: Vec<f32> = Vec::new();
        for part in style.dash.split(|c: char| c == ',' || c.is_ascii_whitespace()).filter(|part| !part.is_empty()) {
            add(&mut dash, length(part, all).unwrap_or(0.0).max(0.0))?;
        }
        if dash.len() % 2 == 1 {
            dash.extend_from_within(..);
        }
        let whole: f32 = dash.iter().sum();
        let mut clean: Vec<Point> = Vec::new();
        for (points, closed) in self.each() {
            clean.clear();
            for &p in points {
                if clean.last().is_none_or(|last| (last.0 - p.0).abs() + (last.1 - p.1).abs() > 1e-6) {
                    add(&mut clean, p)?;
                }
            }
            while closed && clean.len() > 1 && clean.first() == clean.last() {
                clean.pop();
            }
            // Слишком мелкий пунктир на картинке не виден: рисуется сплошной линией.
            if whole * size > 0.2 {
                if closed {
                    let first = clean[0];
                    add(&mut clean, first)?;
                }
                self.dashes(&clean, &dash, whole, style, half, size, to)?;
            } else {
                stroke(&clean, closed, style, half, size, to)?;
            }
        }
        Ok(())
    }
    #[allow(clippy::too_many_arguments)]
    fn dashes(&self, points: &[Point], dash: &[f32], whole: f32, style: &Style, half: f32, size: f32, to: &mut Lines) -> Result {
        let mut from = style.dash_from % whole;
        if from < 0.0 {
            from += whole;
        }
        let mut now = 0;
        while from >= dash[now] {
            from -= dash[now];
            now = (now + 1) % dash.len();
        }
        let mut left = dash[now] - from; // сколько осталось от нынешнего куска
        let mut piece: Vec<Point> = Vec::new();
        if now % 2 == 0 {
            add(&mut piece, points[0])?;
        }
        for pair in points.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let far = sqrt((b.0 - a.0) * (b.0 - a.0) + (b.1 - a.1) * (b.1 - a.1));
            let mut done = 0.0;
            while far - done > left {
                done += left;
                let p = (a.0 + (b.0 - a.0) * done / far, a.1 + (b.1 - a.1) * done / far);
                if now % 2 == 0 {
                    add(&mut piece, p)?;
                    stroke(&piece, false, style, half, size, to)?;
                    piece.clear();
                } else {
                    add(&mut piece, p)?;
                }
                now = (now + 1) % dash.len();
                left = dash[now];
            }
            left -= far - done;
            if now % 2 == 0 {
                add(&mut piece, b)?;
            }
        }
        stroke(&piece, false, style, half, size, to)
    }
    /// Выпуклый кусок обводки — всегда в одну сторону обхода.
    fn piece(&mut self, points: &[Point]) -> Result {
        let area: f32 = (0..points.len())
            .map(|i| (points[i], points[(i + 1) % points.len()]))
            .map(|(a, b)| (a.0 - points[0].0) * (b.1 - points[0].1) - (b.0 - points[0].0) * (a.1 - points[0].1))
            .sum();
        if area >= 0.0 {
            points.iter().try_for_each(|&p| self.point(p))?
        } else {
            points.iter().rev().try_for_each(|&p| self.point(p))?
        }
        self.end(true)
    }
    fn disk(&mut self, o: Point, r: f32, size: f32) -> Result {
        self.arc(o, (r, r), 0.0, 0.0, 2.0 * PI, size)?;
        self.end(true)
    }
}

/// Обвести одну ломаную.
fn stroke(points: &[Point], closed: bool, style: &Style, half: f32, size: f32, to: &mut Lines) -> Result {
    let Some(&first) = points.first() else { return Ok(()) };
    if points.len() == 1 {
        // Точка: видна, только если концы круглые или квадратные.
        return match style.cap {
            Cap::Butt => Ok(()),
            Cap::Round => to.disk(first, half, size),
            Cap::Square => to.piece(&[
                (first.0 - half, first.1 - half),
                (first.0 + half, first.1 - half),
                (first.0 + half, first.1 + half),
                (first.0 - half, first.1 + half),
            ]),
        };
    }
    let count = if closed { points.len() } else { points.len() - 1 };
    // Направление отрезка — длиной в половину толщины.
    let way = |i: usize| {
        let (a, b) = (points[i % points.len()], points[(i + 1) % points.len()]);
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let k = half / sqrt(dx * dx + dy * dy).max(1e-12);
        (dx * k, dy * k)
    };
    for i in 0..count {
        let ((mut a, mut b), (dx, dy)) = ((points[i], points[(i + 1) % points.len()]), way(i));
        if style.cap == Cap::Square && !closed {
            if i == 0 {
                a = (a.0 - dx, a.1 - dy);
            }
            if i + 1 == count {
                b = (b.0 + dx, b.1 + dy);
            }
        }
        to.piece(&[(a.0 - dy, a.1 + dx), (b.0 - dy, b.1 + dx), (b.0 + dy, b.1 - dx), (a.0 + dy, a.1 - dx)])?;
        if i + 1 == count && !closed {
            break;
        }
        // Излом между этим отрезком и следующим: клин снаружи.
        let (o, next) = (points[(i + 1) % points.len()], way(i + 1));
        let turn = dx * next.1 - dy * next.0;
        let side = if turn > 0.0 { 1.0 } else { -1.0 };
        let (p, q) = ((o.0 + side * dy, o.1 - side * dx), (o.0 + side * next.1, o.1 - side * next.0));
        let along = (dx * next.0 + dy * next.1) / (half * half); // косинус поворота
        if style.join == Join::Round && along < 0.95 {
            to.disk(o, half, size)?;
            continue;
        }
        // Острый угол продолжается до точки, где сходятся края, если она не дальше предела.
        let reach = 2.0 / (1.0 + along).max(1e-6); // квадрат её расстояния в половинах толщины
        if style.join == Join::Miter && reach <= style.miter * style.miter {
            let k = reach / 2.0;
            let tip = (o.0 + side * (dy + next.1) * k, o.1 - side * (dx + next.0) * k);
            to.piece(&[o, p, tip, q])?;
        } else {
            to.piece(&[o, p, q])?;
        }
    }
    if style.cap == Cap::Round && !closed {
        to.disk(first, half, size)?;
        to.disk(points[points.len() - 1], half, size)?;
    }
    Ok(())
}
