//! Контуры: из каких отрезков состоит фигура.
//!
//! Любая фигура — буква, значок, скруглённая рамка — это одна или несколько замкнутых ломаных. Дуги режутся на отрезки сразу, как
//! только встретились: так мелко, чтобы глаз не увидел углов. Дальше с дугами никто дела не имеет.
//!
//! ОБВОДКА. Линия толщиной в три точки — тоже фигура, которую надо закрасить. Поэтому обводка превращается в контур: каждый отрезок —
//! в прямоугольник вокруг него, каждый стык — в уголок или кружок. Прямоугольники накладываются друг на друга, и это не мешает: все они
//! обойдены в одну сторону, а место, обведённое в одну сторону дважды, закрашено так же, как обведённое один раз.
use crate::{
    css::{
        shape::{Matrix, apply},
        word::{Word, w},
    },
    float::{acos, atan2, ceil, cos, sin, sqrt},
};
use alloc::vec::Vec;

pub type Point = (f32, f32);
const PI: f32 = core::f32::consts::PI;

#[derive(Default, Clone)]
pub struct Path {
    pub points: Vec<Point>,
    /// Начало каждой ломаной в `points` и замкнул ли её автор. Для заливки незамкнутых не бывает, для обводки — бывают.
    pub parts: Vec<(u32, bool)>,
    /// Во сколько раз фигуру потом увеличат: от этого зависит, как мелко резать дуги.
    pub zoom: f32,
}
/// Как обводить.
pub struct Stroke {
    pub width: f32,
    pub cap: Word,
    pub join: Word,
    pub miter: f32,
    pub dash: Vec<f32>,
    pub offset: f32,
}
impl Path {
    pub fn new(zoom: f32) -> Path {
        Path { points: Vec::new(), parts: Vec::new(), zoom: zoom.max(0.001) }
    }
    fn here(&self) -> Point {
        self.points.last().copied().unwrap_or((0.0, 0.0))
    }
    pub fn start(&mut self, x: f32, y: f32) {
        self.parts.push((self.points.len() as u32, false));
        self.points.push((x, y));
    }
    pub fn line(&mut self, x: f32, y: f32) {
        if self.parts.is_empty() {
            return self.start(x, y);
        }
        self.points.push((x, y));
    }
    pub fn close(&mut self) {
        if let Some(part) = self.parts.last_mut() {
            part.1 = true;
        }
    }
    /// На сколько отрезков резать дугу, если её середина отходит от прямой на `bend`.
    fn pieces(&self, bend: f32) -> usize {
        (1.0 + sqrt(bend * self.zoom * 2.5)).min(64.0) as usize
    }
    /// Дуга с одной управляющей точкой.
    pub fn curve(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        let from = self.here();
        let bend = (from.0 - 2.0 * cx + x).abs() + (from.1 - 2.0 * cy + y).abs();
        let count = self.pieces(bend / 4.0);
        for piece in 1..=count {
            let t = piece as f32 / count as f32;
            let back = 1.0 - t;
            let (a, b, c) = (back * back, 2.0 * back * t, t * t);
            self.line(a * from.0 + b * cx + c * x, a * from.1 + b * cy + c * y);
        }
    }
    /// Дуга с двумя управляющими точками.
    pub fn cubic(&mut self, ax: f32, ay: f32, bx: f32, by: f32, x: f32, y: f32) {
        let from = self.here();
        let first = (from.0 - 2.0 * ax + bx).abs() + (from.1 - 2.0 * ay + by).abs();
        let second = (ax - 2.0 * bx + x).abs() + (ay - 2.0 * by + y).abs();
        let count = self.pieces(first.max(second) * 0.75);
        for piece in 1..=count {
            let t = piece as f32 / count as f32;
            let back = 1.0 - t;
            let (a, b, c, d) = (back * back * back, 3.0 * back * back * t, 3.0 * back * t * t, t * t * t);
            self.line(a * from.0 + b * ax + c * bx + d * x, a * from.1 + b * ay + c * by + d * y);
        }
    }
    /// Кусок эллипса, как его описывает SVG: по концам, а не по середине.
    pub fn arc(&mut self, rx: f32, ry: f32, turn: f32, large: bool, sweep: bool, x: f32, y: f32) {
        let from = self.here();
        let (mut rx, mut ry) = (rx.abs(), ry.abs());
        if rx < 1e-6 || ry < 1e-6 || from == (x, y) {
            return self.line(x, y);
        }
        // Формулы из приложения к описанию SVG: находим середину эллипса и углы начала и конца.
        let (turn_sin, turn_cos) = (sin(turn.to_radians()), cos(turn.to_radians()));
        let (half_x, half_y) = ((from.0 - x) / 2.0, (from.1 - y) / 2.0);
        let (px, py) = (turn_cos * half_x + turn_sin * half_y, turn_cos * half_y - turn_sin * half_x);
        let need = px * px / (rx * rx) + py * py / (ry * ry);
        if need > 1.0 {
            (rx, ry) = (rx * sqrt(need), ry * sqrt(need));
        }
        let (rx2, ry2) = (rx * rx, ry * ry);
        let low = rx2 * py * py + ry2 * px * px;
        let mut pull = sqrt(((rx2 * ry2 - low) / low.max(1e-12)).max(0.0));
        if large == sweep {
            pull = -pull;
        }
        let (mx, my) = (pull * rx * py / ry, -pull * ry * px / rx);
        let (cx, cy) = (turn_cos * mx - turn_sin * my + (from.0 + x) / 2.0, turn_sin * mx + turn_cos * my + (from.1 + y) / 2.0);
        let begin = atan2((py - my) / ry, (px - mx) / rx);
        let end = atan2((-py - my) / ry, (-px - mx) / rx);
        let mut sweep_by = end - begin;
        if sweep && sweep_by < 0.0 {
            sweep_by += 2.0 * PI;
        } else if !sweep && sweep_by > 0.0 {
            sweep_by -= 2.0 * PI;
        }
        let count = self.round_pieces(rx.max(ry), sweep_by.abs());
        for piece in 1..count {
            let angle = begin + sweep_by * piece as f32 / count as f32;
            let (ex, ey) = (rx * cos(angle), ry * sin(angle));
            self.line(turn_cos * ex - turn_sin * ey + cx, turn_sin * ex + turn_cos * ey + cy);
        }
        self.line(x, y);
    }
    /// Сколько отрезков нужно дуге круга: чтобы середина отрезка отходила от круга не больше чем на десятую долю точки.
    fn round_pieces(&self, radius: f32, angle: f32) -> usize {
        let size = (radius * self.zoom).max(0.5);
        let step = 2.0 * acos((1.0 - 0.1 / size).max(0.0));
        ceil(angle / step.max(0.02)).clamp(1.0, 256.0) as usize
    }
    pub fn rect(&mut self, x: f32, y: f32, width: f32, height: f32) {
        self.start(x, y);
        self.line(x + width, y);
        self.line(x + width, y + height);
        self.line(x, y + height);
        self.close();
    }
    pub fn ellipse(&mut self, cx: f32, cy: f32, rx: f32, ry: f32) {
        let count = self.round_pieces(rx.max(ry), 2.0 * PI).max(8);
        for piece in 0..count {
            let angle = 2.0 * PI * piece as f32 / count as f32;
            let (x, y) = (cx + rx * cos(angle), cy + ry * sin(angle));
            if piece == 0 { self.start(x, y) } else { self.line(x, y) }
        }
        self.close();
    }
    /// Прямоугольник с круглыми углами: радиусы — по ширине и высоте, от левого верхнего угла по часовой стрелке.
    pub fn rounded(&mut self, [x, y, width, height]: [f32; 4], radii: &[(f32, f32); 4]) {
        let (right, bottom) = (x + width, y + height);
        let corners = [(x + radii[0].0, y + radii[0].1), (right - radii[1].0, y + radii[1].1), (right - radii[2].0, bottom - radii[2].1), (x + radii[3].0, bottom - radii[3].1)];
        for (index, ((cx, cy), (rx, ry))) in corners.into_iter().zip(*radii).enumerate() {
            let begin = PI + index as f32 * PI / 2.0;
            let count = if rx <= 0.0 || ry <= 0.0 { 0 } else { self.round_pieces(rx.max(ry), PI / 2.0) };
            for piece in 0..=count {
                let angle = begin + if count > 0 { PI / 2.0 * piece as f32 / count as f32 } else { 0.0 };
                let (px, py) = if count > 0 { (cx + rx * cos(angle), cy + ry * sin(angle)) } else { [(x, y), (right, y), (right, bottom), (x, bottom)][index] };
                if index == 0 && piece == 0 { self.start(px, py) } else { self.line(px, py) }
            }
        }
        self.close();
    }
    pub fn turn(&mut self, matrix: &Matrix) {
        for point in &mut self.points {
            *point = apply(matrix, point.0, point.1);
        }
    }
    pub fn add(&mut self, other: &Path) {
        let base = self.points.len() as u32;
        self.parts.extend(other.parts.iter().map(|part| (part.0 + base, part.1)));
        self.points.extend_from_slice(&other.points);
    }
    pub fn part(&self, index: usize) -> &[Point] {
        let end = self.parts.get(index + 1).map_or(self.points.len(), |next| next.0 as usize);
        &self.points[self.parts[index].0 as usize..end]
    }
    /// Рамка вокруг фигуры: слева, сверху, справа, снизу.
    pub fn bounds(&self) -> Option<[f32; 4]> {
        let mut points = self.points.iter();
        let first = points.next()?;
        Some(points.fold([first.0, first.1, first.0, first.1], |edge, point| [edge[0].min(point.0), edge[1].min(point.1), edge[2].max(point.0), edge[3].max(point.1)]))
    }

    // ───────── Обводка ─────────

    /// Контур линии, проведённой по этому контуру.
    pub fn stroke(&self, how: &Stroke) -> Path {
        let mut pen = Pen { to: Path::new(self.zoom), half: how.width / 2.0, how };
        for index in 0..self.parts.len() {
            let mut points: Vec<Point> = Vec::with_capacity(self.part(index).len() + 1);
            for point in self.part(index) {
                if points.last().is_none_or(|last| distance(*last, *point) > 1e-5) {
                    points.push(*point);
                }
            }
            let mut closed = self.parts[index].1;
            if closed && points.len() > 1 && distance(points[0], points[points.len() - 1]) <= 1e-5 {
                points.pop();
            }
            closed &= points.len() > 1;
            if how.dash.iter().sum::<f32>() > 1e-3 {
                if closed {
                    points.push(points[0]);
                }
                pen.dashes(&points);
            } else {
                pen.polyline(&points, closed);
            }
        }
        pen.to
    }
}
fn distance(a: Point, b: Point) -> f32 {
    sqrt((a.0 - b.0) * (a.0 - b.0) + (a.1 - b.1) * (a.1 - b.1))
}
struct Pen<'a> {
    to: Path,
    half: f32,
    how: &'a Stroke,
}
impl Pen<'_> {
    /// Добавить выпуклый кусок, обойдя его всегда в одну сторону.
    fn piece(&mut self, points: &[Point]) {
        let mut area = 0.0;
        for (index, a) in points.iter().enumerate() {
            let b = points[(index + 1) % points.len()];
            area += a.0 * b.1 - b.0 * a.1;
        }
        self.to.parts.push((self.to.points.len() as u32, true));
        if area >= 0.0 { self.to.points.extend_from_slice(points) } else { self.to.points.extend(points.iter().rev()) }
    }
    fn circle(&mut self, at: Point) {
        self.to.ellipse(at.0, at.1, self.half, self.half);
    }
    /// Единичный шаг вдоль отрезка.
    fn step(a: Point, b: Point) -> Point {
        let long = distance(a, b).max(1e-9);
        ((b.0 - a.0) / long, (b.1 - a.1) / long)
    }
    fn segment(&mut self, a: Point, b: Point) {
        let (dx, dy) = Pen::step(a, b);
        let (nx, ny) = (-dy * self.half, dx * self.half);
        self.piece(&[(a.0 + nx, a.1 + ny), (b.0 + nx, b.1 + ny), (b.0 - nx, b.1 - ny), (a.0 - nx, a.1 - ny)]);
    }
    /// Стык двух отрезков: щель с наружной стороны поворота надо закрыть.
    fn join(&mut self, before: Point, at: Point, after: Point) {
        let (a, b) = (Pen::step(before, at), Pen::step(at, after));
        let cross = a.0 * b.1 - a.1 * b.0;
        let along = a.0 * b.0 + a.1 * b.1;
        if cross.abs() < 1e-3 && along > 0.0 {
            return;
        }
        // Дуги порезаны на короткие отрезки: на их стыках почти прямой угол не виден, хватит простого уголка.
        if self.how.join == w::round && along < 0.98 {
            return self.circle(at);
        }
        let side = if cross > 0.0 { -self.half } else { self.half };
        let (p, q) = ((at.0 - a.1 * side, at.1 + a.0 * side), (at.0 - b.1 * side, at.1 + b.0 * side));
        // Острый угол продолжается до места, где наружные стороны встретятся, — если оно не слишком далеко.
        let half_angle = sqrt(((1.0 + along) / 2.0).max(0.0));
        if self.how.join != w::bevel && half_angle > 1e-3 && 1.0 / half_angle <= self.how.miter {
            let (mx, my) = ((p.0 + q.0) / 2.0 - at.0, (p.1 + q.1) / 2.0 - at.1);
            let long = sqrt(mx * mx + my * my).max(1e-9);
            let far = self.half / half_angle / long;
            self.piece(&[at, p, (at.0 + mx * far, at.1 + my * far), q]);
        } else {
            self.piece(&[at, p, q]);
        }
    }
    fn cap(&mut self, at: Point, step: Point) {
        match self.how.cap {
            w::round => self.circle(at),
            w::square => self.segment(at, (at.0 + step.0 * self.half, at.1 + step.1 * self.half)),
            _ => {}
        }
    }
    fn polyline(&mut self, points: &[Point], closed: bool) {
        match points {
            [] => return,
            // Линия нулевой длины видна, только если у неё есть концы.
            [one] => {
                match self.how.cap {
                    w::round => self.circle(*one),
                    w::square => self.piece(&[(one.0 - self.half, one.1 - self.half), (one.0 + self.half, one.1 - self.half), (one.0 + self.half, one.1 + self.half), (one.0 - self.half, one.1 + self.half)]),
                    _ => {}
                }
                return;
            }
            _ => {}
        }
        points.windows(2).for_each(|pair| self.segment(pair[0], pair[1]));
        points.windows(3).for_each(|three| self.join(three[0], three[1], three[2]));
        let last = points.len() - 1;
        if closed {
            self.segment(points[last], points[0]);
            self.join(points[last - 1], points[last], points[0]);
            self.join(points[last], points[0], points[1]);
        } else {
            self.cap(points[0], Pen::step(points[1], points[0]));
            self.cap(points[last], Pen::step(points[last - 1], points[last]));
        }
    }
    /// Пунктир: контур режется на штрихи, и каждый обводится сам по себе.
    fn dashes(&mut self, points: &[Point]) {
        let dash = &self.how.dash;
        // Нечётное число длин повторяется дважды: штрих и просвет меняются местами.
        let count = if dash.len() % 2 == 1 { dash.len() * 2 } else { dash.len() };
        let whole: f32 = (0..count).map(|index| dash[index % dash.len()].max(0.0)).sum();
        let mut left = self.how.offset - (self.how.offset / whole) as i32 as f32 * whole;
        if left < 0.0 {
            left += whole;
        }
        let mut index = 0;
        while left >= dash[index % dash.len()] {
            left -= dash[index % dash.len()];
            index = (index + 1) % count;
        }
        let mut rest = dash[index % dash.len()] - left;
        let mut line: Vec<Point> = Vec::new();
        if index % 2 == 0 {
            line.extend(points.first());
        }
        let mut drawn = 0;
        for pair in points.windows(2) {
            let (step, mut long, mut at) = (Pen::step(pair[0], pair[1]), distance(pair[0], pair[1]), pair[0]);
            while long > rest {
                at = (at.0 + step.0 * rest, at.1 + step.1 * rest);
                long -= rest;
                if index % 2 == 0 {
                    line.push(at);
                    self.polyline(&line, false);
                    line.clear();
                } else {
                    line.push(at);
                }
                index = (index + 1) % count;
                rest = dash[index % dash.len()].max(1e-3);
                drawn += 1;
                if drawn > 4000 {
                    return;
                }
            }
            rest -= long;
            if index % 2 == 0 {
                line.push(pair[1]);
            }
        }
        if index % 2 == 0 {
            self.polyline(&line, false);
        }
    }
}

// ───────── Запись контура в SVG ─────────

/// Числа из текста: `10-20 .5.5e1` — это 10, −20, 0.5 и 5.
pub struct Numbers<'a> {
    pub text: &'a [u8],
    pub at: usize,
}
impl Numbers<'_> {
    pub fn blanks(&mut self) {
        while self.text.get(self.at).is_some_and(|byte| byte.is_ascii_whitespace() || *byte == b',') {
            self.at += 1;
        }
    }
    /// Флаг дуги: одна цифра, после которой пробел не обязателен.
    fn flag(&mut self) -> Option<bool> {
        self.blanks();
        let byte = *self.text.get(self.at)?;
        self.at += 1;
        matches!(byte, b'0' | b'1').then_some(byte == b'1')
    }
}
impl Iterator for Numbers<'_> {
    type Item = f32;
    fn next(&mut self) -> Option<f32> {
        self.blanks();
        let from = self.at;
        let (mut dot, mut any) = (false, false);
        while let Some(byte) = self.text.get(self.at) {
            match byte {
                b'0'..=b'9' => any = true,
                b'+' | b'-' if self.at == from => {}
                b'.' if !dot => dot = true,
                b'e' | b'E' if any && self.text.get(self.at + 1).is_some_and(|next| next.is_ascii_digit() || matches!(next, b'+' | b'-')) => {
                    self.at += 2;
                    while self.text.get(self.at).is_some_and(u8::is_ascii_digit) {
                        self.at += 1;
                    }
                    break;
                }
                _ => break,
            }
            self.at += 1;
        }
        core::str::from_utf8(&self.text[from..self.at]).ok()?.parse().ok()
    }
}
/// Контур из атрибута `d`. На первой ошибке чтение прекращается: что нарисовано до неё, остаётся.
pub fn read(text: &str, zoom: f32) -> Path {
    let mut path = Path::new(zoom);
    let mut numbers = Numbers { text: text.as_bytes(), at: 0 };
    let mut command = 0u8;
    // Начало ломаной и управляющая точка прошлой дуги: её повторяют зеркально команды `S` и `T`.
    let (mut begin, mut pull, mut before) = ((0.0, 0.0), (0.0, 0.0), 0u8);
    let mut here = (0.0f32, 0.0f32);
    loop {
        numbers.blanks();
        match numbers.text.get(numbers.at) {
            None => return path,
            Some(byte) if byte.is_ascii_alphabetic() => {
                command = *byte;
                numbers.at += 1;
            }
            // Число без буквы: прошлая команда повторяется.
            Some(_) => match command {
                b'M' => command = b'L',
                b'm' => command = b'l',
                0 | b'z' | b'Z' => return path,
                _ => {}
            },
        }
        let base = if command.is_ascii_lowercase() { here } else { (0.0, 0.0) };
        let mut next = [0.0f32; 7];
        let need = match command.to_ascii_uppercase() {
            b'M' | b'L' | b'T' => 2,
            b'H' | b'V' => 1,
            b'C' => 6,
            b'S' | b'Q' => 4,
            b'A' => 7,
            b'Z' => 0,
            _ => return path,
        };
        for (index, place) in next.iter_mut().enumerate().take(need) {
            let number = if need == 7 && matches!(index, 3 | 4) { numbers.flag().map(|flag| flag as u8 as f32) } else { numbers.next() };
            let Some(number) = number else { return path };
            *place = number;
        }
        let at = |index: usize| (base.0 + next[index], base.1 + next[index + 1]);
        // После `z` новая ломаная начинается там же, где прошлая.
        if before.eq_ignore_ascii_case(&b'z') && !matches!(command, b'M' | b'm' | b'z' | b'Z') {
            path.start(here.0, here.1);
        }
        let mirror = (2.0 * here.0 - pull.0, 2.0 * here.1 - pull.1);
        let after = before.to_ascii_uppercase();
        match command.to_ascii_uppercase() {
            b'M' => {
                here = at(0);
                begin = here;
                path.start(here.0, here.1);
            }
            b'L' => here = at(0),
            b'H' => here.0 = base.0 + next[0],
            b'V' => here.1 = base.1 + next[0],
            b'C' => {
                let (a, b, to) = (at(0), at(2), at(4));
                path.cubic(a.0, a.1, b.0, b.1, to.0, to.1);
                (pull, here) = (b, to);
            }
            b'S' => {
                let (a, b, to) = (if matches!(after, b'C' | b'S') { mirror } else { here }, at(0), at(2));
                path.cubic(a.0, a.1, b.0, b.1, to.0, to.1);
                (pull, here) = (b, to);
            }
            b'Q' => {
                let (a, to) = (at(0), at(2));
                path.curve(a.0, a.1, to.0, to.1);
                (pull, here) = (a, to);
            }
            b'T' => {
                let (a, to) = (if matches!(after, b'Q' | b'T') { mirror } else { here }, at(0));
                path.curve(a.0, a.1, to.0, to.1);
                (pull, here) = (a, to);
            }
            b'A' => {
                let to = at(5);
                path.arc(next[0], next[1], next[2], next[3] != 0.0, next[4] != 0.0, to.0, to.1);
                here = to;
            }
            _ => {
                path.close();
                here = begin;
            }
        }
        if matches!(command.to_ascii_uppercase(), b'L' | b'H' | b'V') {
            path.line(here.0, here.1);
        }
        before = command;
    }
}
