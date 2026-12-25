//! SVG: не точки, а описание фигур. Рисуется сразу в нужном размере, поэтому чётким остаётся всегда.
//!
//! | файл | что в нём |
//! |---|---|
//! | `xml` | текст файла — в дерево элементов |
//! | `style` | числа, цвета, свойства и правила CSS |
//! | `path` | фигуры и обводка — в ломаные линии |
//! | `paint` | ломаные — в точки, градиенты |
//!
//! Понимает контуры и фигуры, группы, `<use>`, преобразования, заливку и обводку с пунктиром, градиенты, прозрачность, обрезку, маски и CSS.
//! Текста внутри SVG на картинке не будет: для него нужны шрифты, а в файле их нет. Узоры, тени и снимки внутри SVG пропускаются.
mod paint;
mod path;
mod style;
mod xml;

use crate::{add, fit::Fit, room, source::Source};
use os::{
    Error, Result,
    alloc::{rc::Rc, string::String, vec::Vec},
};
use paint::{Brush, Canvas, Gradient, Ink};
use path::{Lines, Matrix};
use style::{Numbers, Paint, Rules, Style, length};
use xml::{NONE, Tree};

/// Это SVG? Текст, который начинается с тега, и `<svg` встречается в нём раньше, чем `<html`: иначе это страница, а не картинка.
pub fn is(head: &[u8]) -> bool {
    let head = head.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(head).trim_ascii_start(); // метка UTF-8
    if head.first() != Some(&b'<') {
        return false;
    }
    let found = head.windows(5).find(|w| w.eq_ignore_ascii_case(b"<html") || w.starts_with(b"<svg") || w == b"<svg:");
    found.is_some_and(|w| w.starts_with(b"<svg"))
}

/// Рисунок целиком: дерево, правила CSS, размер.
struct Drawing<'a> {
    tree: Tree<'a>,
    rules: Rules<'a>,
    /// Сколько единиц рисунка в ширину и высоту: от них считаются проценты.
    view: (f32, f32),
}

/// Что осталось сделать. Дела лежат стопкой: последнее положенное — первое. Поэтому глубина вложенности в файле не тратит стек службы.
enum Step<'a> {
    Visit(Visit<'a>),
    /// Начать чистый слой: полупрозрачная группа рисуется отдельно.
    Open,
    /// Верхний слой — маска: где она тёмная, там слой под ней прозрачен. `true` — считается не яркость, а непрозрачность.
    Mask(bool),
    /// Слой готов: положить его на то, что под ним, с такой непрозрачностью.
    Close(f32),
}
/// Обойти элемент: он сам, стиль и место его родителя.
#[derive(Clone)]
struct Visit<'a> {
    node: u32,
    style: Style<'a>,
    matrix: Matrix,
    clip: Option<Rc<Vec<u8>>>,
    /// Обойти и следующих братьев.
    brothers: bool,
    /// Как глубоко мы в `<use>` и масках. Маска считается за три: на неё уходят два слоя.
    inside: u8,
}

impl<'a> Drawing<'a> {
    /// Преобразование из `viewBox` в прямоугольник такого размера.
    fn fitted(&self, node: u32, width: f32, height: f32) -> Matrix {
        let Some([x, y, w, h]) = self.tree.get(node, "viewBox").and_then(four).filter(|b| b[2] > 0.0 && b[3] > 0.0) else { return Matrix::ONE };
        let how = self.tree.get(node, "preserveAspectRatio").unwrap_or("");
        let (across, down) = (width / w, height / h);
        if how.contains("none") {
            return Matrix([across, 0.0, 0.0, down, -x * across, -y * down]);
        }
        let k = if how.contains("slice") { across.max(down) } else { across.min(down) };
        let share = |low: &str, high: &str| {
            if how.contains(low) {
                0.0
            } else if how.contains(high) {
                1.0
            } else {
                0.5
            }
        };
        Matrix([k, 0.0, 0.0, k, (width - w * k) * share("xMin", "xMax") - x * k, (height - h * k) * share("YMin", "YMax") - y * k])
    }
    /// Собственный размер картинки. Не назван — как у `viewBox`, нет и его — 300×150, как в браузерах.
    fn size(&self, root: u32) -> (f32, f32) {
        let view = self.tree.get(root, "viewBox").and_then(four).filter(|b| b[2] > 0.0 && b[3] > 0.0);
        let own = |name: &str| self.tree.get(root, name).filter(|v| !v.contains('%')).and_then(|v| length(v, 0.0)).filter(|&v| v > 0.0);
        match (own("width"), own("height"), view) {
            (Some(w), Some(h), _) => (w, h),
            (Some(w), None, Some(v)) => (w, w * v[3] / v[2]),
            (None, Some(h), Some(v)) => (h * v[2] / v[3], h),
            (None, None, Some(v)) => (v[2], v[3]),
            (w, h, None) => (w.unwrap_or(300.0), h.unwrap_or(150.0)),
        }
    }

    /// Нарисовать всё, что задевает полосу холста.
    fn draw(&self, root: u32, matrix: Matrix, canvas: &mut Canvas) -> Result {
        let mut left: Vec<Step> = Vec::new();
        let mut lines = Lines::default();
        let mut visited = 0;
        add(&mut left, Step::Visit(Visit { node: root, style: Style::default(), matrix, clip: None, brothers: false, inside: 0 }))?;
        while let Some(step) = left.pop() {
            let visit = match step {
                Step::Visit(visit) => visit,
                Step::Open => {
                    canvas.open()?;
                    continue;
                }
                Step::Mask(solid) => {
                    canvas.mask(solid);
                    continue;
                }
                Step::Close(solid) => {
                    canvas.close(solid);
                    continue;
                }
            };
            visited += 1;
            if visited > 300_000 {
                return Err(Error::TOO_BIG); // копии внутри копий: так маленький файл разрастается без конца
            }
            let node = &self.tree.nodes[visit.node as usize];
            if visit.brothers && node.next != NONE {
                add(&mut left, Step::Visit(Visit { node: node.next, ..visit.clone() }))?;
            }
            self.visit(visit, root, canvas, &mut lines, &mut left)?;
        }
        Ok(())
    }
    fn visit(&self, visit: Visit<'a>, root: u32, canvas: &mut Canvas, lines: &mut Lines, left: &mut Vec<Step<'a>>) -> Result {
        let Visit { node: number, mut style, mut matrix, mut clip, mut inside, .. } = visit;
        let node = &self.tree.nodes[number as usize];
        self.rules.apply(&self.tree, number, &mut style);
        if style.gone {
            return Ok(());
        }
        let get = |name: &str| self.tree.get(number, name);
        if let Some(text) = get("transform") {
            matrix = matrix.then(Matrix::read(text));
        }
        lines.clear();
        let figure = lines.shape(node.name, get, self.view, matrix.size())?;
        if !figure && !matches!(node.name, "g" | "a" | "switch" | "svg" | "use") {
            return Ok(());
        }
        let bounds = figure.then(|| lines.bounds());
        if !style.clip.is_empty() {
            clip = self.clip(style.clip, clip, matrix, bounds, canvas)?;
        }

        // Полупрозрачное целиком и то, что под маской, рисуется на отдельном слое. Одной заливке или обводке слой не нужен.
        let mask = Some(style.mask)
            .filter(|mask| !mask.is_empty() && inside < 8)
            .and_then(|mask| self.tree.find(mask))
            .filter(|&mask| self.tree.nodes[mask as usize].name == "mask");
        let both = !matches!(style.fill, Paint::None) && !matches!(style.stroke, Paint::None);
        let solid = style.opacity;
        if mask.is_some() || solid < 1.0 && (!figure || both) {
            if solid <= 0.0 {
                return Ok(());
            }
            style.opacity = 1.0;
            add(left, Step::Close(solid))?;
            if let Some(mask) = mask {
                let mut look = Style::default();
                self.rules.apply(&self.tree, mask, &mut look);
                let kind =
                    self.tree.get(mask, "mask-type").or_else(|| self.tree.get(mask, "style")?.split_once("mask-type:").map(|parts| parts.1.trim_start()));
                add(left, Step::Mask(kind.is_some_and(|kind| kind.starts_with("alpha"))))?;
                let mut place = matrix;
                if self.tree.get(mask, "maskContentUnits") == Some("objectBoundingBox")
                    && let Some([x0, y0, x1, y1]) = bounds
                {
                    place = place.then(Matrix([x1 - x0, 0.0, 0.0, y1 - y0, x0, y0]));
                }
                let first = self.tree.nodes[mask as usize].first;
                if first != NONE {
                    add(left, Step::Visit(Visit { node: first, style: look, matrix: place, clip: None, brothers: true, inside: inside + 3 }))?;
                }
                add(left, Step::Open)?;
            }
            if figure {
                // Фигура рисуется сразу, поэтому и слой её открывается сразу.
                canvas.open()?;
                return self.figure(lines, &style, matrix, clip.as_deref(), canvas);
            }
            canvas.open()?;
        } else if figure {
            return self.figure(lines, &style, matrix, clip.as_deref(), canvas);
        }

        let side = |name: &str, all: f32| get(name).and_then(|v| length(v, all));
        let (x, y) = (side("x", self.view.0).unwrap_or(0.0), side("y", self.view.1).unwrap_or(0.0));
        let (w, h) = (side("width", self.view.0).unwrap_or(self.view.0), side("height", self.view.1).unwrap_or(self.view.1));
        let mut child = node.first;
        let mut brothers = true;
        match node.name {
            "svg" if number != root => matrix = matrix.then(Matrix([1.0, 0.0, 0.0, 1.0, x, y])).then(self.fitted(number, w, h)),
            "use" => {
                // «Нарисуй ещё раз вот это».
                let Some(target) = get("href").and_then(|link| self.tree.find(link.trim().strip_prefix('#')?)).filter(|_| inside < 8) else { return Ok(()) };
                matrix = matrix.then(Matrix([1.0, 0.0, 0.0, 1.0, x, y]));
                inside += 1;
                if self.tree.nodes[target as usize].name == "symbol" {
                    // `<symbol>` сам по себе не рисуется: рисуется то, что в нём.
                    self.rules.apply(&self.tree, target, &mut style);
                    matrix = matrix.then(self.fitted(target, w, h));
                    child = self.tree.nodes[target as usize].first;
                } else {
                    (child, brothers) = (target, false);
                }
            }
            _ => {}
        }
        if child != NONE {
            add(left, Step::Visit(Visit { node: child, style, matrix, clip, brothers, inside }))?;
        }
        Ok(())
    }

    /// Обрезка: какая часть каждой точки остаётся видна. Прежняя обрезка действует тоже.
    fn clip(&self, id: &str, mut whole: Option<Rc<Vec<u8>>>, matrix: Matrix, bounds: Option<[f32; 4]>, canvas: &mut Canvas) -> Result<Option<Rc<Vec<u8>>>> {
        let mut id = id;
        let mut lines = Lines::default();
        // У самой обрезки тоже бывает обрезка.
        for _ in 0..8 {
            let Some(node) = self.tree.find(id).filter(|&node| self.tree.nodes[node as usize].name == "clipPath") else { break };
            let mut look = Style::default();
            self.rules.apply(&self.tree, node, &mut look);
            let mut place = matrix;
            if let Some(text) = self.tree.get(node, "transform") {
                place = place.then(Matrix::read(text));
            }
            if self.tree.get(node, "clipPathUnits") == Some("objectBoundingBox") {
                let Some([x0, y0, x1, y1]) = bounds else { break };
                place = place.then(Matrix([x1 - x0, 0.0, 0.0, y1 - y0, x0, y0]));
            }
            let mut seen = canvas.cover()?;
            for child in self.tree.children(node) {
                let (mut child, mut style, mut place) = (child, look, place);
                for _ in 0..4 {
                    self.rules.apply(&self.tree, child, &mut style);
                    let get = |name: &str| self.tree.get(child, name);
                    if let Some(text) = get("transform") {
                        place = place.then(Matrix::read(text));
                    }
                    if self.tree.nodes[child as usize].name != "use" {
                        lines.clear();
                        if !style.gone && lines.shape(self.tree.nodes[child as usize].name, get, self.view, place.size())? {
                            canvas.fill(&lines, place, style.clip_even_odd, Ink::Cover(&mut seen), None)?;
                        }
                        break;
                    }
                    let side = |name: &str| get(name).and_then(|v| length(v, self.view.0)).unwrap_or(0.0);
                    place = place.then(Matrix([1.0, 0.0, 0.0, 1.0, side("x"), side("y")]));
                    let Some(target) = get("href").and_then(|link| self.tree.find(link.trim().strip_prefix('#')?)) else { break };
                    child = target;
                }
            }
            if let Some(before) = &whole {
                seen.iter_mut().zip(before.iter()).for_each(|(to, &before)| *to = (u32::from(*to) * u32::from(before) / 255) as u8);
            }
            whole = Some(Rc::new(seen));
            id = look.clip;
        }
        Ok(whole)
    }

    /// Залить и обвести одну фигуру.
    fn figure(&self, lines: &Lines, style: &Style<'a>, matrix: Matrix, clip: Option<&Vec<u8>>, canvas: &mut Canvas) -> Result {
        if !style.shown {
            return Ok(());
        }
        let clip = clip.map(Vec::as_slice);
        let bounds = lines.bounds();
        if let Some(brush) = self.brush(style.fill, style.fill_opacity * style.opacity, style, bounds, matrix)? {
            canvas.fill(lines, matrix, style.even_odd, Ink::Brush(&brush), clip)?;
        }
        if style.width <= 0.0 {
            return Ok(());
        }
        if let Some(brush) = self.brush(style.stroke, style.stroke_opacity * style.opacity, style, bounds, matrix)? {
            let mut outline = Lines::default();
            lines.outline(style, matrix.size(), self.view, &mut outline)?;
            canvas.fill(&outline, matrix, false, Ink::Brush(&brush), clip)?;
        }
        Ok(())
    }
    fn brush(&self, paint: Paint<'a>, solid: f32, style: &Style<'a>, bounds: [f32; 4], matrix: Matrix) -> Result<Option<Brush>> {
        let plain = |color: [u8; 4]| Some(Brush::Color([color[0], color[1], color[2]], f32::from(color[3]) / 255.0 * solid));
        Ok(match paint {
            _ if solid <= 0.0 => None,
            Paint::None => None,
            Paint::Color(color) => plain(color),
            Paint::Current => plain(style.color),
            Paint::Link(id, instead) => match self.tree.find(id).map(|node| self.gradient(node, style, bounds, matrix, solid)).transpose()?.flatten() {
                Some(gradient) => Some(gradient),
                None => instead.and_then(plain),
            },
        })
    }
    /// Градиент. Чего в нём не сказано, то берётся из другого, на который он ссылается.
    fn gradient(&self, node: u32, style: &Style<'a>, bounds: [f32; 4], matrix: Matrix, solid: f32) -> Result<Option<Brush>> {
        let linear = self.tree.nodes[node as usize].name == "linearGradient";
        if !linear && self.tree.nodes[node as usize].name != "radialGradient" {
            return Ok(None);
        }
        let mut chain = [node; 8];
        let mut count = 1;
        while let Some(next) = self.tree.get(chain[count - 1], "href").and_then(|link| self.tree.find(link.trim().strip_prefix('#')?)).filter(|_| count < 8) {
            chain[count] = next;
            count += 1;
        }
        let chain = &chain[..count];
        let get = |name: &str| chain.iter().find_map(|&node| self.tree.get(node, name));
        let whole = get("gradientUnits") == Some("userSpaceOnUse");
        let (w, h) = if whole { self.view } else { (1.0, 1.0) };
        let number = |name: &str, all: f32, usual: f32| get(name).and_then(|v| length(v, all)).unwrap_or(usual * all);

        let mut stops: Vec<(f32, [f32; 4])> = Vec::new();
        for &node in chain {
            for stop in self.tree.children(node).filter(|&n| self.tree.nodes[n as usize].name == "stop") {
                let mut look = *style;
                (look.stop, look.stop_opacity) = (Paint::Color([0, 0, 0, 255]), 1.0);
                self.rules.apply(&self.tree, stop, &mut look);
                let color = match look.stop {
                    Paint::Color(color) => color,
                    Paint::Current => look.color,
                    _ => [0; 4],
                };
                let at = self.tree.get(stop, "offset").and_then(|v| length(v, 1.0)).unwrap_or(0.0).clamp(0.0, 1.0);
                let at = stops.last().map_or(at, |last| at.max(last.0));
                let share = f32::from(color[3]) / 255.0 * look.stop_opacity * solid;
                add(&mut stops, (at, [color[0].into(), color[1].into(), color[2].into(), share]))?;
            }
            if !stops.is_empty() {
                break;
            }
        }
        let Some(&(_, last)) = stops.last() else { return Ok(None) };
        if stops.len() == 1 {
            return Ok(Some(Brush::Color([last[0] as u8, last[1] as u8, last[2] as u8], last[3])));
        }
        let mut place = matrix;
        if !whole {
            let [x0, y0, x1, y1] = bounds;
            if x1 <= x0 || y1 <= y0 {
                return Ok(None); // у прямой линии нет площади, и доли от неё считать не от чего
            }
            place = place.then(Matrix([x1 - x0, 0.0, 0.0, y1 - y0, x0, y0]));
        }
        if let Some(text) = get("gradientTransform") {
            place = place.then(Matrix::read(text));
        }
        let Some(back) = place.back() else { return Ok(None) };
        let line = if linear {
            [number("x1", w, 0.0), number("y1", h, 0.0), number("x2", w, 1.0), number("y2", h, 0.0), 0.0]
        } else {
            let (cx, cy) = (number("cx", w, 0.5), number("cy", h, 0.5));
            let r = number("r", os::sqrt((w * w + h * h) / 2.0), 0.5);
            [number("fx", w, cx / w), number("fy", h, cy / h), cx, cy, r]
        };
        Ok(Gradient::new(&stops, line, linear, back, get("spreadMethod").unwrap_or("pad"))?.map(Brush::Gradient))
    }
}

fn four(text: &str) -> Option<[f32; 4]> {
    let mut numbers = Numbers::new(text);
    Some([numbers.next()?, numbers.next()?, numbers.next()?, numbers.next()?])
}

pub fn read(source: &mut Source, fit: &mut Fit) -> Result {
    let file = source.rest(4 << 20)?;
    let fixed;
    let text = match core::str::from_utf8(&file) {
        Ok(text) => text,
        Err(_) => {
            fixed = String::from_utf8_lossy(&file); // буквы старых кодировок рисованию не мешают
            &*fixed
        }
    };
    let tree = Tree::read(text)?;
    let root = (0..tree.nodes.len() as u32).find(|&n| tree.nodes[n as usize].name == "svg").ok_or(Error::BAD_VALUE)?;
    let rules = Rules::read(&tree)?;
    let mut drawing = Drawing { tree, rules, view: (0.0, 0.0) };
    let (width, height) = drawing.size(root);
    if width > 1e6 || height > 1e6 {
        return Err(Error::TOO_BIG);
    }
    drawing.view = drawing.tree.get(root, "viewBox").and_then(four).filter(|b| b[2] > 0.0 && b[3] > 0.0).map_or((width, height), |b| (b[2], b[3]));
    let (across, down) = (((width + 0.5) as usize).max(1), ((height + 0.5) as usize).max(1));
    fit.size(across, down, true)?;
    fit.exact()?;
    let (scale, (x, y)) = (fit.scale() as f32, fit.from());
    let matrix = Matrix([scale, 0.0, 0.0, scale, -x as f32 * scale, -y as f32 * scale]).then(drawing.fitted(root, width, height));

    // Рисуем полосами: фигуры ради каждой обходятся заново, зато память нужна только на неё — а слоёв бывает несколько.
    let (out_width, out_height) = (fit.width(), fit.height());
    let rows = ((1 << 20) / (out_width * 4)).clamp(1, out_height);
    let mut canvas = Canvas::new(out_width, rows)?;
    let mut line = room::<u8>(out_width * 3)?;
    for from in (0..out_height).step_by(rows) {
        canvas.begin(from);
        drawing.draw(root, matrix, &mut canvas)?;
        for dots in canvas.rows().take(out_height - from) {
            for (to, dot) in line.chunks_exact_mut(3).zip(dots.chunks_exact(4)) {
                let mut color = [0; 3];
                if dot[3] != 0 {
                    color = core::array::from_fn(|k| ((u32::from(dot[k]) * 255 + u32::from(dot[3]) / 2) / u32::from(dot[3])).min(255) as u8);
                }
                to.copy_from_slice(&fit.blend(color, dot[3]));
            }
            fit.row(&line);
        }
    }
    Ok(())
}
