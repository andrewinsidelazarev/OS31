//! SVG: рисунки из линий и фигур.
//!
//! Такой рисунок — не точки, а описание: «круг здесь, путь оттуда туда, залить синим». Поэтому он чёткий в любом размере. Описание
//! бывает прямо в странице (элемент `<svg>`), а бывает отдельным файлом: тогда из файла получается своё маленькое дерево со своими
//! стилями, оно рисуется один раз в нужном размере и дальше живёт как обычная картинка.
use super::{
    Brush, Player,
    image::Stock,
    ink::{Canvas, Dots, Spread, cross, is_empty},
    list::{Paint, Painter, Place},
    path::{self, Numbers, Path, Stroke},
    shade,
};
use crate::{
    css::{
        props::{Prop, p},
        shape::{self, Matrix, SAME, apply, back, join},
        sheet::{Reader, Sheet, View},
        style::{Style, Styles},
        value::{self, Unit, Val},
        word::w,
    },
    dom::{DOCUMENT, Dom, Id, Kind, Space},
    float::sqrt,
    font::Fonts,
    html::{Parser, Stop},
    layout::{Layout, inline::Tail},
    names::{Name, n},
    pictures::Pictures,
};
use alloc::{rc::Rc, string::String, vec::Vec};

/// Размер окна, в котором идёт рисунок: от него считаются проценты.
#[derive(Clone, Copy)]
pub struct Room {
    wide: f32,
    high: f32,
}
impl Room {
    fn diagonal(self) -> f32 {
        sqrt((self.wide * self.wide + self.high * self.high) / 2.0)
    }
}
/// Число из атрибута: `10`, `10px`, `50%`, `1.5em`.
fn number(dom: &Dom, id: Id, name: Name, base: f32) -> Option<f32> {
    let text = dom[id].attr(name)?.trim();
    let mut numbers = Numbers { text: text.as_bytes(), at: 0 };
    let value = numbers.next()?;
    Some(match &text[numbers.at..] {
        "%" => value * base / 100.0,
        "em" | "rem" => value * 16.0,
        "pt" => value * 4.0 / 3.0,
        "mm" => value * 96.0 / 25.4,
        "cm" => value * 96.0 / 2.54,
        "in" => value * 96.0,
        _ => value,
    })
}
/// На что ссылается `url(#имя)` или `href="#имя"`.
fn target(dom: &Dom, id: Id, address: &str) -> Id {
    let Some((_, name)) = address.split_once('#') else { return 0 };
    let mut top = dom.root_of(id);
    if top == 0 {
        top = DOCUMENT;
    }
    match dom.by_id(top, name) {
        0 if top != DOCUMENT => dom.by_id(DOCUMENT, name),
        found => found,
    }
}
fn link(dom: &Dom, id: Id) -> Option<&str> {
    dom[id].attr(n::href).or_else(|| dom[id].attr(n::xlink_href))
}
/// `transform="…"` в атрибуте или свойство CSS с тем же именем.
fn turn_of(dom: &Dom, id: Id, name: Name, style: Option<&Style>, room: Room) -> Matrix {
    if let Some(style) = style.filter(|_| name == n::transform)
        && [p::transform, p::rotate, p::scale, p::translate].iter().any(|prop| !style.is(*prop, w::none))
    {
        // Точка поворота считается от угла рисунка, пока её не назвали.
        let origin = style.get(p::transform_origin);
        let usual = origin.parts().iter().all(|part| *part == Val::Dim(50.0, Unit::Percent));
        let size = |at: usize, base: f32| if usual { 0.0 } else { origin.parts().get(at).and_then(|part| part.length(base)).unwrap_or(0.0) };
        let (x, y) = (size(0, room.wide), size(1, room.high));
        let mut matrix = [1.0, 0.0, 0.0, 1.0, x, y];
        for prop in [p::translate, p::rotate, p::scale, p::transform] {
            if !style.is(prop, w::none) {
                matrix = join(&matrix, &shape::of(prop, style.get(prop), room.wide, room.high));
            }
        }
        return join(&matrix, &[1.0, 0.0, 0.0, 1.0, -x, -y]);
    }
    let Some(text) = dom[id].attr(name) else { return SAME };
    let Some(val) = value::parse(text).and_then(|items| value::whole(&items)) else { return SAME };
    // В атрибуте углы пишут без единиц: `rotate(45)` — это 45 градусов.
    let mut matrix = SAME;
    for part in val.parts() {
        let Val::Func(func) = part else { continue };
        let args: Vec<Val> = func
            .args
            .iter()
            .filter(|arg| **arg != value::COMMA)
            .enumerate()
            .map(|(at, arg)| match arg {
                Val::Num(number) if matches!(func.name, w::skew_x | w::skew_y) || func.name == w::rotate && at == 0 => Val::Dim(*number, Unit::Deg),
                arg => arg.clone(),
            })
            .collect();
        matrix = join(&matrix, &shape::matrix(&value::func(func.name, args), room.wide, room.high));
    }
    matrix
}
/// Как вписать окно рисунка (`viewBox`) в отведённое место.
fn fit(dom: &Dom, id: Id, wide: f32, high: f32) -> Option<(Matrix, Room)> {
    let Some(text) = dom[id].attr(n::view_box) else { return Some((SAME, Room { wide, high })) };
    let area: Vec<f32> = Numbers { text: text.as_bytes(), at: 0 }.collect();
    let [x, y, own_w, own_h] = area[..] else { return Some((SAME, Room { wide, high })) };
    if own_w <= 0.0 || own_h <= 0.0 {
        return None;
    }
    let rule = dom[id].attr(n::preserve_aspect_ratio).unwrap_or("xMidYMid meet");
    let (mut sx, mut sy) = (wide / own_w, high / own_h);
    if !rule.contains("none") {
        let scale = if rule.contains("slice") { sx.max(sy) } else { sx.min(sy) };
        (sx, sy) = (scale, scale);
    }
    let part = |axis: [&str; 2]| if rule.contains(axis[0]) { 0.0 } else if rule.contains(axis[1]) { 1.0 } else { 0.5 };
    let (dx, dy) = if rule.contains("none") { (0.0, 0.0) } else { ((wide - own_w * sx) * part(["xMin", "xMax"]), (high - own_h * sy) * part(["YMin", "YMax"])) };
    Some(([sx, 0.0, 0.0, sy, dx - x * sx, dy - y * sy], Room { wide: own_w, high: own_h }))
}

impl Painter<'_> {
    /// Рисунок `<svg>` в прямоугольнике `content` коробки.
    pub fn svg(&mut self, id: Id, style: &Rc<Style>, place: &Place, content: [f32; 4]) {
        let Some((matrix, room)) = fit(self.dom, id, content[2], content[3]) else { return };
        let mut inner = *place;
        if !style.is(p::overflow_x, w::visible) || !style.is(p::overflow_y, w::visible) {
            inner.clip = self.clip(place, content, &[(0.0, 0.0); 4]);
        }
        // Целые точки: значок 24×24 должен лечь на экран ровно.
        let inner = if place.is_plain() {
            let area = super::list::snapped(place, content);
            Place { matrix: [1.0, 0.0, 0.0, 1.0, area[0] as f32, area[1] as f32], clip: inner.clip }
        } else {
            inner.moved(content[0], content[1])
        };
        let inner = Place { matrix: join(&inner.matrix, &matrix), clip: inner.clip };
        self.svg_children(id, style, &inner, room, false);
    }
    /// `fresh` — это копия из `<use>`: стили детей считаются заново, от того места, куда её поставили.
    fn svg_children(&mut self, id: Id, style: &Rc<Style>, place: &Place, room: Room, fresh: bool) {
        if self.depth > 24 {
            return;
        }
        self.depth += 1;
        let mut child = self.dom[id].first;
        while child != 0 {
            if self.dom[child].kind == Kind::Element {
                self.svg_node(child, style, place, room, fresh);
            }
            child = self.dom[child].next;
        }
        self.depth -= 1;
    }
    fn svg_style(&mut self, id: Id, parent: &Rc<Style>, fresh: bool) -> Rc<Style> {
        match &self.dom[id].style {
            Some(style) if !fresh => style.clone(),
            _ => self.styles.under(self.dom, id, parent),
        }
    }
    fn svg_node(&mut self, id: Id, parent: &Rc<Style>, place: &Place, room: Room, fresh: bool) {
        let node = &self.dom[id];
        let tag = node.tag;
        if !matches!(tag, n::svg | n::g | n::a | n::r#use | n::path | n::rect | n::circle | n::ellipse | n::line | n::polyline | n::polygon | n::text | n::image) && !(tag == n::symbol && fresh) || node.space != Space::Svg {
            return;
        }
        let style = self.svg_style(id, parent, fresh);
        if style.is(p::display, w::none) {
            return;
        }
        let mut own = Place { matrix: join(&place.matrix, &turn_of(self.dom, id, n::transform, Some(&style), room)), clip: place.clip };
        if let Some(Val::Url(address)) = style.get(p::clip_path).parts().first() {
            let clip = target(self.dom, id, address);
            if clip != 0 && self.dom[clip].tag == n::clip_path {
                let Some(path) = self.clip_outline(clip, id, &own, room) else { return };
                let mut cut = self.list.clips[own.clip as usize].clone();
                self.clip_path(&mut cut, &path);
                own.clip = self.add_clip(cut);
            }
        }
        self.with_effects(&style.clone(), &own, [[0.0, 0.0, room.wide, room.high]; 3], id, |me| me.svg_inside(id, tag, &style, &own, room, fresh));
    }
    fn svg_inside(&mut self, id: Id, tag: Name, style: &Rc<Style>, place: &Place, room: Room, fresh: bool) {
        let dom = self.dom;
        match tag {
            n::g | n::a => self.svg_children(id, style, place, room, fresh),
            n::svg | n::symbol => {
                let get = |name, base| number(dom, id, name, base);
                let (x, y) = if tag == n::svg { (get(n::x, room.wide).unwrap_or(0.0), get(n::y, room.high).unwrap_or(0.0)) } else { (0.0, 0.0) };
                let (wide, high) = (get(n::width, room.wide).unwrap_or(room.wide), get(n::height, room.high).unwrap_or(room.high));
                self.svg_window(id, style, &place.moved(x, y), (wide, high), fresh);
            }
            n::r#use => {
                let Some(address) = link(dom, id) else { return };
                let to = target(dom, id, address);
                if to == 0 || to == id || dom.contains(to, id) {
                    return;
                }
                let get = |name, base| number(dom, id, name, base);
                let inner = place.moved(get(n::x, room.wide).unwrap_or(0.0), get(n::y, room.high).unwrap_or(0.0));
                if matches!(dom[to].tag, n::symbol | n::svg) {
                    // Размер окна для знака называет сам `<use>`, а если молчит — знак занимает всё место.
                    let own = |name, base| get(name, base).or_else(|| number(dom, to, name, base)).unwrap_or(base);
                    let size = (own(n::width, room.wide), own(n::height, room.high));
                    let style = self.styles.under(dom, to, style);
                    self.depth += 1;
                    if self.depth < 24 && !style.is(p::display, w::none) {
                        self.svg_window(to, &style, &inner, size, true);
                    }
                    self.depth -= 1;
                } else {
                    self.depth += 1;
                    if self.depth < 24 {
                        self.svg_node(to, style, &inner, room, true);
                    }
                    self.depth -= 1;
                }
                self.styles.forget_shared();
            }
            n::text => {
                let (mut x, mut y) = (0.0, 0.0);
                self.svg_text(id, style, place, room, fresh, &mut x, &mut y);
            }
            n::image => self.svg_image(id, place, room),
            _ => {
                let Some(path) = outline(dom, id, style, room, place.zoom()) else { return };
                self.svg_shape(id, style, place, room, path);
            }
        }
    }
    fn svg_window(&mut self, id: Id, style: &Rc<Style>, place: &Place, (wide, high): (f32, f32), fresh: bool) {
        let Some((matrix, room)) = fit(self.dom, id, wide, high) else { return };
        let clip = if style.is(p::overflow_x, w::visible) && self.dom[id].tag == n::svg { place.clip } else { self.clip(place, [0.0, 0.0, wide, high], &[(0.0, 0.0); 4]) };
        self.svg_children(id, style, &Place { matrix: join(&place.matrix, &matrix), clip }, room, fresh);
    }
    fn svg_shape(&mut self, id: Id, style: &Rc<Style>, place: &Place, room: Room, path: Path) {
        if !style.is(p::visibility, w::visible) {
            return;
        }
        if let Some((x, y)) = self.aim {
            if !style.is(p::pointer_events, w::none) && back(&place.matrix).is_some_and(|m| covers(&path, apply(&m, x, y))) {
                self.found = id;
            }
            return;
        }
        let bounds = path.bounds().unwrap_or([0.0; 4]);
        let even_odd = style.is(p::fill_rule, w::evenodd);
        let part = style.number(p::fill_opacity);
        if let Some(paint) = self.svg_paint(id, style, p::fill, part, place, bounds, room) {
            self.shape(place, path.clone(), even_odd, paint);
        }
        let width = style.length(p::stroke_width, room.diagonal()).unwrap_or(1.0);
        if width <= 0.0 || style.is(p::stroke, w::none) {
            return;
        }
        if let Some(paint) = self.svg_paint(id, style, p::stroke, style.number(p::stroke_opacity), place, bounds, room) {
            let dash: Vec<f32> = match style.get(p::stroke_dasharray) {
                Val::Word(_) => Vec::new(),
                val => val.layers().iter().flat_map(|layer| layer.parts()).filter_map(|part| part.length(room.diagonal())).collect(),
            };
            let stroke = Stroke {
                width,
                cap: style.word(p::stroke_linecap),
                join: style.word(p::stroke_linejoin),
                miter: style.number(p::stroke_miterlimit).max(1.0),
                dash,
                offset: style.length(p::stroke_dashoffset, room.diagonal()).unwrap_or(0.0),
            };
            self.shape(place, path.stroke(&stroke), false, paint);
        }
    }
    /// Маска, которую рисует элемент `<mask>`. `None` — по этому адресу его нет.
    pub(super) fn svg_mask(&mut self, id: Id, address: &str, style: &Rc<Style>, place: &Place, size: (f32, f32)) -> Option<Id> {
        let mask = target(self.dom, id, address);
        if mask == 0 || self.dom[mask].tag != n::mask || self.depth > 8 {
            return None;
        }
        let own = self.svg_style(mask, style, false);
        // Размеры внутри маски — обычные или, если так написано, в долях от элемента.
        let by_shape = self.dom[mask].attr(n::mask_content_units) == Some("objectBoundingBox");
        let place = if by_shape { Place { matrix: join(&place.matrix, &[size.0, 0.0, 0.0, size.1, 0.0, 0.0]), clip: place.clip } } else { *place };
        let room = if by_shape { Room { wide: 1.0, high: 1.0 } } else { Room { wide: size.0, high: size.1 } };
        self.depth += 8;
        self.svg_children(mask, &own, &place, room, false);
        self.depth -= 8;
        Some(mask)
    }
    /// Чем закрасить: цвет или перелив из `<defs>`.
    #[allow(clippy::too_many_arguments)]
    fn svg_paint(&mut self, id: Id, style: &Rc<Style>, prop: Prop, part: f32, place: &Place, bounds: [f32; 4], room: Room) -> Option<Paint> {
        let color = match style.get(prop) {
            Val::Word(w::none) => return None,
            Val::Url(address) => {
                let source = target(self.dom, id, address);
                return if source != 0 { self.svg_gradient(source, part, place, bounds, room) } else { None };
            }
            val => style.tint(val),
        };
        let color = super::ink::faded(color, part);
        (color >> 24 != 0).then(|| Painter::plain(color))
    }
    fn svg_gradient(&mut self, id: Id, part: f32, place: &Place, bounds: [f32; 4], room: Room) -> Option<Paint> {
        let dom = self.dom;
        if !matches!(dom[id].tag, n::linear_gradient | n::radial_gradient) {
            return None;
        }
        // Чего нет у самого перелива, берётся у того, на кого он ссылается.
        let mut chain = alloc::vec![id];
        while let Some(next) = link(dom, chain[chain.len() - 1]).map(|address| target(dom, id, address)).filter(|next| *next != 0 && !chain.contains(next)) {
            chain.push(next);
        }
        let attr = |name: Name| chain.iter().find(|one| dom[**one].has_attr(name)).copied();
        let text = |name: Name| attr(name).and_then(|one| dom[one].attr(name)).unwrap_or("");
        let by_shape = text(n::gradient_units) != "userSpaceOnUse";
        let base = if by_shape { Room { wide: 1.0, high: 1.0 } } else { room };
        let get = |name: Name, size: f32, usual: f32| attr(name).and_then(|one| number(dom, one, name, size)).unwrap_or(usual * size);
        let owner = chain.iter().copied().find(|one| dom.elements(*one).any(|child| dom[child].tag == n::stop))?;
        let mut stops: Vec<(f32, u32)> = Vec::new();
        for stop in dom.elements(owner).filter(|child| dom[*child].tag == n::stop) {
            let style = self.styles.of(dom, stop, &|url| url.into());
            let place = number(dom, stop, n::offset, 1.0).unwrap_or(0.0).clamp(0.0, 1.0).max(stops.last().map_or(0.0, |last| last.0));
            stops.push((place, super::ink::faded(style.color(p::stop_color), style.number(p::stop_opacity) * part)));
        }
        let only = stops.last()?.1;
        let mut matrix = place.matrix;
        if by_shape {
            let (wide, high) = (bounds[2] - bounds[0], bounds[3] - bounds[1]);
            if wide <= 0.0 || high <= 0.0 {
                return Some(Painter::plain(only));
            }
            matrix = join(&matrix, &[wide, 0.0, 0.0, high, bounds[0], bounds[1]]);
        }
        if let Some(one) = attr(n::gradient_transform) {
            matrix = join(&matrix, &turn_of(dom, one, n::gradient_transform, None, base));
        }
        let spread = match text(n::spread_method) {
            "repeat" => Spread::Again,
            "reflect" => Spread::Mirror,
            _ => Spread::Stay,
        };
        let gradient = if dom[id].tag == n::linear_gradient {
            let from = (get(n::x1, base.wide, 0.0), get(n::y1, base.high, 0.0));
            let to = (get(n::x2, base.wide, 1.0), get(n::y2, base.high, 0.0));
            shade::line(&matrix, from, to, spread, &stops)
        } else {
            let center = (get(n::cx, base.wide, 0.5), get(n::cy, base.high, 0.5));
            shade::circle(&matrix, center, get(n::r, base.diagonal(), 0.5), spread, &stops)
        };
        Some(match gradient {
            Some(gradient) => self.gradient(gradient),
            None => Painter::plain(only),
        })
    }
    /// Контур из `<clipPath>` в точках экрана.
    fn clip_outline(&mut self, clip: Id, user: Id, place: &Place, room: Room) -> Option<Path> {
        let dom = self.dom;
        let mut matrix = place.matrix;
        if dom[clip].attr(n::clip_path_units) == Some("objectBoundingBox") {
            let style = self.styles.of(dom, user, &|url| url.into());
            let bounds = outline(dom, user, &style, room, 1.0)?.bounds()?;
            matrix = join(&matrix, &[bounds[2] - bounds[0], 0.0, 0.0, bounds[3] - bounds[1], bounds[0], bounds[1]]);
        }
        matrix = join(&matrix, &turn_of(dom, clip, n::transform, None, room));
        let mut whole = Path::new(1.0);
        for child in dom.elements(clip) {
            let mut one = child;
            let mut own = join(&matrix, &turn_of(dom, child, n::transform, None, room));
            if dom[child].tag == n::r#use {
                one = target(dom, child, link(dom, child).unwrap_or(""));
                if one == 0 {
                    continue;
                }
                own = join(&own, &turn_of(dom, one, n::transform, None, room));
            }
            let style = self.styles.of(dom, one, &|url| url.into());
            if let Some(mut path) = outline(dom, one, &style, room, (Place { matrix: own, clip: 0 }).zoom()) {
                path.turn(&own);
                whole.add(&path);
            }
        }
        Some(whole)
    }
    #[allow(clippy::too_many_arguments)]
    fn svg_text(&mut self, id: Id, style: &Rc<Style>, place: &Place, room: Room, fresh: bool, x: &mut f32, y: &mut f32) {
        let dom = self.dom;
        let get = |name, base| number(dom, id, name, base);
        *x = get(n::x, room.wide).unwrap_or(*x);
        *y = get(n::y, room.high).unwrap_or(*y);
        let mut child = dom[id].first;
        while child != 0 {
            if dom[child].is_text() {
                let text: String = dom[child].text.split_ascii_whitespace().collect::<Vec<_>>().join(" ");
                let font = self.fonts.of(style);
                let (wide, ascent) = (self.fonts.width(font, &text), self.fonts.list[font as usize].ascent);
                let shift = match style.word(p::text_anchor) {
                    w::middle => wide / 2.0,
                    w::end => wide,
                    _ => 0.0,
                };
                let bounds = [*x - shift, *y - ascent, *x - shift + wide, *y];
                self.aimed(place, [bounds[0], bounds[1], wide, ascent], style, id);
                if self.aim.is_none() && style.is(p::visibility, w::visible) && let Some(paint) = self.svg_paint(id, style, p::fill, style.number(p::fill_opacity), place, bounds, room) {
                    self.letters_with(style, place, (*x - shift, *y - ascent), &text, 0.0, Tail::None, Some(paint));
                }
                *x += wide;
            } else if dom[child].kind == Kind::Element && matches!(dom[child].tag, n::tspan | n::a) {
                let own = self.svg_style(child, style, fresh);
                self.svg_text(child, &own, place, room, fresh, x, y);
            }
            child = dom[child].next;
        }
    }
    fn svg_image(&mut self, id: Id, place: &Place, room: Room) {
        let dom = self.dom;
        let get = |name, base, usual| number(dom, id, name, base).unwrap_or(usual);
        let rect = [get(n::x, room.wide, 0.0), get(n::y, room.high, 0.0), get(n::width, room.wide, 0.0), get(n::height, room.high, 0.0)];
        let Some(address) = link(dom, id).filter(|_| rect[2] > 0.0 && rect[3] > 0.0) else { return };
        let zoom = place.zoom();
        let Some(number) = self.pictures.known(address) else {
            if self.aim.is_none() && !self.list.asks.iter().any(|one| **one == *address) {
                self.list.asks.push(address.into());
            }
            return;
        };
        let Some(dots) = self.stock.dots(self.pictures, number, (rect[2] * zoom + 0.99) as u32, (rect[3] * zoom + 0.99) as u32, &mut *self.fonts) else { return };
        // Картинка вписывается целиком, посередине.
        let scale = (rect[2] / dots.width.max(1) as f32).min(rect[3] / dots.height.max(1) as f32);
        let (wide, high) = (dots.width as f32 * scale, dots.height as f32 * scale);
        let to = [rect[0] + (rect[2] - wide) / 2.0, rect[1] + (rect[3] - high) / 2.0, wide, high];
        let back = super::list::mapping(&place.matrix, to, (dots.width as f32, dots.height as f32));
        let paint = self.dots(dots, super::ink::Shown { back, again: false, smooth: true, part: 255 });
        self.rect(place, to, paint);
    }
}
/// Контур фигуры в её собственных координатах.
fn outline(dom: &Dom, id: Id, style: &Style, room: Room, zoom: f32) -> Option<Path> {
    let node = &dom[id];
    // Те же размеры можно задать и в CSS: тогда они сильнее атрибута.
    let get = |name: Name, prop: Prop, base: f32| match style.get(prop) {
        Val::Word(_) => number(dom, id, name, base),
        val => val.length(base).filter(|long| *long != 0.0).or_else(|| number(dom, id, name, base)),
    };
    let plain = |name: Name, base: f32| number(dom, id, name, base).unwrap_or(0.0);
    let mut path = Path::new(zoom);
    match node.tag {
        n::path => return node.attr(n::d).map(|text| path::read(text, zoom)),
        n::rect => {
            let (x, y) = (get(n::x, p::x, room.wide).unwrap_or(0.0), get(n::y, p::y, room.high).unwrap_or(0.0));
            let (wide, high) = (get(n::width, p::width, room.wide)?, get(n::height, p::height, room.high)?);
            if wide <= 0.0 || high <= 0.0 {
                return None;
            }
            let (rx, ry) = (get(n::rx, p::rx, room.wide), get(n::ry, p::ry, room.high));
            let (rx, ry) = (rx.or(ry).unwrap_or(0.0).min(wide / 2.0), ry.or(rx).unwrap_or(0.0).min(high / 2.0));
            if rx > 0.0 && ry > 0.0 { path.rounded([x, y, wide, high], &[(rx, ry); 4]) } else { path.rect(x, y, wide, high) }
        }
        n::circle => {
            let radius = get(n::r, p::r, room.diagonal()).filter(|radius| *radius > 0.0)?;
            path.ellipse(get(n::cx, p::cx, room.wide).unwrap_or(0.0), get(n::cy, p::cy, room.high).unwrap_or(0.0), radius, radius);
        }
        n::ellipse => {
            let (rx, ry) = (get(n::rx, p::rx, room.wide)?, get(n::ry, p::ry, room.high)?);
            if rx <= 0.0 || ry <= 0.0 {
                return None;
            }
            path.ellipse(get(n::cx, p::cx, room.wide).unwrap_or(0.0), get(n::cy, p::cy, room.high).unwrap_or(0.0), rx, ry);
        }
        n::line => {
            path.start(plain(n::x1, room.wide), plain(n::y1, room.high));
            path.line(plain(n::x2, room.wide), plain(n::y2, room.high));
        }
        n::polyline | n::polygon => {
            let numbers: Vec<f32> = Numbers { text: node.attr(n::points)?.as_bytes(), at: 0 }.collect();
            for (at, pair) in numbers.chunks_exact(2).enumerate() {
                if at == 0 { path.start(pair[0], pair[1]) } else { path.line(pair[0], pair[1]) }
            }
            if node.tag == n::polygon {
                path.close();
            }
        }
        _ => return None,
    }
    Some(path)
}
/// Внутри ли фигуры точка: сколько раз контур обошёл вокруг неё.
fn covers(path: &Path, (x, y): (f32, f32)) -> bool {
    let mut turns = 0;
    for index in 0..path.parts.len() {
        let points = path.part(index);
        for (at, a) in points.iter().enumerate() {
            let b = points[(at + 1) % points.len()];
            if (a.1 <= y) != (b.1 <= y) && a.0 + (y - a.1) * (b.0 - a.0) / (b.1 - a.1) > x {
                turns += if a.1 < b.1 { 1 } else { -1 };
            }
        }
    }
    turns != 0
}

// ───────── Рисунок из отдельного файла ─────────

/// Нарисовать файл SVG в точках `wide`×`high`.
pub fn draw_file(pool: &super::pool::Pool, file: &[u8], wide: u32, high: u32, fonts: &mut Fonts) -> Option<Dots> {
    let text = String::from_utf8_lossy(file);
    let mut dom = Dom::default();
    let mut parser = Parser::new(false);
    parser.feed(&text);
    parser.close();
    while !matches!(parser.run(&mut dom), Stop::End) {}
    drop(parser);
    let top = dom.below(DOCUMENT).find(|id| dom[*id].tag == n::svg && dom[*id].space == Space::Svg)?;
    let view = View { width: wide as f32, height: high as f32, dark: false, bar: Default::default() };
    let mut styles = Styles::new(view);
    let sheets: Vec<String> = dom.below(top).filter(|id| dom[*id].tag == n::style).map(|id| dom.text_of(id)).collect();
    // Нулевая таблица — правила самого браузера; для рисунка их нет.
    styles.sheets.push(Rc::new(Sheet::default()));
    for sheet in sheets {
        let reader = Reader { names: &mut dom.names, sheet: Sheet::default(), layers: &mut styles.layers, start: 0, size: 0 };
        let sheet = reader.read(sheet, 0);
        styles.sheets.push(Rc::new(sheet));
    }
    styles.rebuild();
    styles.refresh(&mut dom, &|url: &str| url.into());
    let layout = Layout::new(view, &styles.first);
    let (pictures, mut stock) = (Pictures::default(), Stock::default());
    let mut brush = Brush::default();
    let style = dom[top].style.clone()?;
    let mut painter = Painter::new(&layout, &dom, &mut styles, fonts, &pictures, &mut stock, &mut brush.tools.corners);
    // Рисунок без `viewBox` растягивается вместе со своим размером.
    let mut place = Place { matrix: SAME, clip: 0 };
    let own = dom[top].attr(n::view_box).is_none().then(|| (number(&dom, top, n::width, wide as f32), number(&dom, top, n::height, high as f32)));
    let mut content = [0.0, 0.0, wide as f32, high as f32];
    if let Some((Some(own_w), Some(own_h))) = own
        && own_w > 0.0
        && own_h > 0.0
    {
        place.matrix = [wide as f32 / own_w, 0.0, 0.0, high as f32 / own_h, 0.0, 0.0];
        content = [0.0, 0.0, own_w, own_h];
    }
    painter.svg(top, &style, &place, content);
    let list = painter.list;
    let size = (wide * high) as usize;
    let (mut dots, mut solid) = (pool.block::<u16>(size)?, pool.block::<u8>(size)?);
    let mut full = true;
    // Полосами: иначе на время рисования понадобилось бы вчетверо больше памяти.
    const BAND: i32 = 32;
    let mut y = 0;
    while y < high as i32 {
        let band = cross([0, y, wide as i32, y + BAND], [0, 0, wide as i32, high as i32]);
        if is_empty(band) {
            break;
        }
        let mut canvas = Canvas::new(band, 0);
        Player { list: &list, fonts: &mut *fonts, brush: &mut brush }.play(0, list.items.len(), &mut canvas);
        for dot in &canvas.dots {
            let [r, g, b, a] = dot.to_le_bytes().map(u32::from);
            full &= a == 255;
            // Краски снова отдельно от непрозрачности.
            let own = |value: u32, most: u32| if a == 0 { 0 } else { ((value.min(a) * most * 2 + a) / (a * 2)) as u16 };
            dots.push(own(r, 31) << 11 | own(g, 63) << 5 | own(b, 31));
            solid.push(a as u8);
        }
        y += BAND;
    }
    Some(Dots { width: wide as usize, height: high as usize, stride: wide as usize, dots, solid: (!full).then_some(solid), serial: super::serial() })
}
