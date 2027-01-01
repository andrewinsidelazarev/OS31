//! Фоны: переливы и картинки, которыми выстлана коробка.
//!
//! Фон — это плитка. У неё есть размер (`background-size`), место (`background-position`) и правило, повторять ли её
//! (`background-repeat`). Плиткой бывает картинка или перелив цветов: `linear-gradient(to right, red, blue)`.
use super::{
    ink::{Gradient, Kind, Shown, Spread, Tile},
    list::{Mask, Paint, Painter, Place, inner_radii, mapping, radii, shrunk, snapped},
};
use crate::{
    css::{
        color,
        props::p,
        shape::{Matrix, back, join},
        style::Style,
        value::{COMMA, Func, Unit, Val},
        word::w,
    },
    dom::{Id, Space},
    float::{atan2, ceil, cos, floor, round, sin, sqrt},
};
use alloc::{rc::Rc, vec::Vec};

const PI: f32 = core::f32::consts::PI;

/// Остановки перелива: место (1 — это длина `size`) и цвет.
fn stops(groups: &[&[Val]], style: &Style, size: f32, round_trip: bool) -> Vec<(f32, u32)> {
    let place = |val: &Val| match val {
        Val::Dim(angle, Unit::Deg) if round_trip => Some(angle / 360.0),
        Val::Word(_) | Val::Color(_) | Val::Name(_) => None,
        val => val.length(size).map(|long| if size > 0.0 { long / size } else { 0.0 }),
    };
    // Место без цвета — подсказка: здесь должна быть середина между соседними цветами.
    let mut list: Vec<(Option<f32>, Option<u32>)> = Vec::new();
    for group in groups {
        let color = group.iter().find(|val| place(val).is_none()).map(|val| style.tint(val));
        let places: Vec<f32> = group.iter().filter_map(place).collect();
        match (color, places.is_empty()) {
            (color, true) => list.push((None, color)),
            (color, false) => list.extend(places.iter().map(|one| (Some(*one), color))),
        }
    }
    if list.is_empty() {
        return Vec::new();
    }
    let last = list.len() - 1;
    list[0].0.get_or_insert(0.0);
    list[last].0.get_or_insert(1.0);
    // Место не может быть раньше предыдущего, а неназванные делят промежуток поровну.
    let mut most = f32::MIN;
    for one in list.iter_mut() {
        if let Some(at) = &mut one.0 {
            most = most.max(*at);
            *at = most;
        }
    }
    let mut from = 0;
    for at in 1..list.len() {
        let Some(end) = list[at].0 else { continue };
        let begin = list[from].0.unwrap_or(0.0);
        for middle in from + 1..at {
            list[middle].0 = Some(begin + (end - begin) * (middle - from) as f32 / (at - from) as f32);
        }
        from = at;
    }
    let near = |at: usize, step: isize| {
        let mut at = at as isize + step;
        while at >= 0 && (at as usize) < list.len() {
            if let Some(color) = list[at as usize].1 {
                return color;
            }
            at += step;
        }
        color::CLEAR
    };
    (0..list.len()).map(|at| (list[at].0.unwrap_or(0.0), list[at].1.unwrap_or_else(|| color::between(near(at, -1), near(at, 1), 0.5)))).collect()
}
/// Перелив из CSS, растянутый на прямоугольник `rect`; `matrix` переводит точки страницы в точки экрана.
pub fn css(image: &Val, style: &Style, rect: [f32; 4], matrix: &Matrix) -> Option<Gradient> {
    let Val::Func(func) = image else { return None };
    let [x, y, wide, high] = rect;
    if wide <= 0.0 || high <= 0.0 {
        return None;
    }
    let to_box = back(&join(matrix, &[1.0, 0.0, 0.0, 1.0, x, y]))?;
    let groups: Vec<&[Val]> = func.args.split(|arg| *arg == COMMA).collect();
    // Первая часть до запятой — направление, если в ней нет цвета.
    let is_color = |val: &Val| matches!(val, Val::Color(_) | Val::Word(w::current | w::transparent)) || matches!(val, Val::Func(func) if matches!(func.name, w::color_mix | w::light_dark));
    let about: &[Val] = groups.first().filter(|group| !group.iter().any(is_color)).map_or(&[], |group| group);
    let groups = if about.is_empty() { &groups[..] } else { &groups[1..] };
    let again = matches!(func.name, w::repeating_linear_gradient | w::repeating_radial_gradient | w::repeating_conic_gradient);
    let spread = if again { Spread::Again } else { Spread::Stay };
    match func.name {
        w::linear_gradient | w::repeating_linear_gradient | w::webkit_linear_gradient => {
            let (dx, dy) = direction(func, about, wide, high);
            let long = (wide * dx).abs() + (high * dy).abs();
            let mut stops = stops(groups, style, long, false);
            let (first, last) = (stops.first()?.0, stops.last()?.0);
            let span = (last - first).max(1e-4);
            stops.iter_mut().for_each(|stop| stop.0 = (stop.0 - first) / span);
            // Вдоль направления: 0 у первого цвета, 1 у последнего.
            let scale = 1.0 / (long * span).max(1e-6);
            let shift = 0.5 / span - first / span - (wide / 2.0 * dx + high / 2.0 * dy) * scale;
            let along = [dx * scale, 0.0, dy * scale, 0.0, shift, 0.0];
            Some(Gradient::new(Kind::Line, join(&along, &to_box), spread, &stops))
        }
        w::radial_gradient | w::repeating_radial_gradient | w::webkit_radial_gradient => {
            let ((cx, cy), about) = center(about, wide, high);
            let (rx, ry) = radius(about, (cx, cy), (wide, high));
            let mut stops = stops(groups, style, rx, false);
            let last = stops.last()?.0.max(1e-4);
            stops.iter_mut().for_each(|stop| stop.0 /= last);
            let (sx, sy) = (1.0 / (rx * last).max(1e-6), 1.0 / (ry * last).max(1e-6));
            Some(Gradient::new(Kind::Circle, join(&[sx, 0.0, 0.0, sy, -cx * sx, -cy * sy], &to_box), spread, &stops))
        }
        w::conic_gradient | w::repeating_conic_gradient => {
            let ((cx, cy), about) = center(about, wide, high);
            let from = about.iter().find_map(|val| if let Val::Dim(angle, Unit::Deg) = val { Some(angle.to_radians()) } else { None }).unwrap_or(0.0);
            let mut stops = stops(groups, style, 1.0, true);
            let (first, last) = (stops.first()?.0, stops.last()?.0);
            if again && last - first > 1e-3 {
                let once = stops.clone();
                let mut turn = 1.0;
                while first + (last - first) * turn < 1.0 && stops.len() < 2000 {
                    stops.extend(once.iter().map(|stop| (stop.0 + (last - first) * turn, stop.1)));
                    turn += 1.0;
                }
            }
            let (c, s) = (cos(-from), sin(-from));
            let spin = join(&[c, s, -s, c, 0.0, 0.0], &[1.0, 0.0, 0.0, 1.0, -cx, -cy]);
            Some(Gradient::new(Kind::Around, join(&spin, &to_box), Spread::Stay, &stops))
        }
        _ => None,
    }
}
/// Куда идёт перелив: единичная стрелка. Угол считается от направления вверх по часовой стрелке.
fn direction(func: &Func, about: &[Val], wide: f32, high: f32) -> (f32, f32) {
    let old = func.name == w::webkit_linear_gradient;
    if let Some(angle) = about.iter().find_map(|val| if let Val::Dim(angle, Unit::Deg) = val { Some(*angle) } else { None }) {
        // В старой записи угол шёл от направления вправо против часовой стрелки.
        let angle = (if old { 90.0 - angle } else { angle }).to_radians();
        return (sin(angle), -cos(angle));
    }
    let has = |word| about.iter().any(|val| val.is(word));
    let across = has(w::right) as i32 - has(w::left) as i32;
    let down = has(w::bottom) as i32 - has(w::top) as i32;
    // В старой записи называли не конец, а начало.
    let (across, down) = if old { (-across, -down) } else { (across, down) };
    match (across, down) {
        (0, 0) => (0.0, 1.0),
        (0, down) => (0.0, down as f32),
        (across, 0) => (across as f32, 0.0),
        (across, down) => {
            // В угол: линия середины перелива проходит через два других угла.
            let long = sqrt(wide * wide + high * high);
            (across as f32 * high / long, down as f32 * wide / long)
        }
    }
}
/// Середина круга (`at 30% top`) и то, что написано до неё.
fn center(about: &[Val], wide: f32, high: f32) -> ((f32, f32), &[Val]) {
    let Some(at) = about.iter().position(|val| val.is(w::at)) else { return ((wide / 2.0, high / 2.0), about) };
    let place = crate::css::props::position(&about[at + 1..]);
    let size = |index: usize, base: f32| place.as_ref().and_then(|place| place.parts().get(index)).and_then(|val| val.length(base)).unwrap_or(base / 2.0);
    ((size(0, wide), size(1, high)), &about[..at])
}
fn radius(about: &[Val], (cx, cy): (f32, f32), (wide, high): (f32, f32)) -> (f32, f32) {
    let sizes: Vec<&Val> = about.iter().filter(|val| val.word().is_none()).collect();
    match sizes[..] {
        [one] => {
            let radius = one.length(wide).unwrap_or(0.0);
            return (radius, radius);
        }
        [a, b, ..] => return (a.length(wide).unwrap_or(0.0), b.length(high).unwrap_or(0.0)),
        [] => {}
    }
    let word = about.iter().filter_map(Val::word).find(|word| matches!(*word, w::closest_side | w::farthest_side | w::closest_corner | w::farthest_corner)).unwrap_or(w::farthest_corner);
    let circle = about.iter().any(|val| val.is(w::circle));
    let closest = matches!(word, w::closest_side | w::closest_corner);
    let pick = |a: f32, b: f32| if closest { a.abs().min(b.abs()) } else { a.abs().max(b.abs()) };
    let (dx, dy) = (pick(cx, wide - cx), pick(cy, high - cy));
    let corner = matches!(word, w::closest_corner | w::farthest_corner);
    match (circle, corner) {
        (true, true) => {
            let long = color::length_of(dx, dy);
            (long, long)
        }
        (true, false) => {
            let long = pick(dx, dy);
            (long, long)
        }
        // Эллипс через угол: стороны относятся так же, как у эллипса до боков.
        (false, true) => (dx * core::f32::consts::SQRT_2, dy * core::f32::consts::SQRT_2),
        (false, false) => (dx, dy),
    }
}
/// Перелив из SVG. `matrix` переводит точки, в которых он описан, в точки экрана.
pub fn line(matrix: &Matrix, from: (f32, f32), to: (f32, f32), spread: Spread, stops: &[(f32, u32)]) -> Option<Gradient> {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let long = dx * dx + dy * dy;
    if long < 1e-12 {
        return None;
    }
    let along = [dx / long, 0.0, dy / long, 0.0, -(from.0 * dx + from.1 * dy) / long, 0.0];
    Some(Gradient::new(Kind::Line, join(&along, &back(matrix)?), spread, stops))
}
pub fn circle(matrix: &Matrix, (cx, cy): (f32, f32), radius: f32, spread: Spread, stops: &[(f32, u32)]) -> Option<Gradient> {
    let scale = 1.0 / radius.max(1e-6);
    Some(Gradient::new(Kind::Circle, join(&[scale, 0.0, 0.0, scale, -cx * scale, -cy * scale], &back(matrix)?), spread, stops))
}
/// Угол стрелки от середины: нужен проверкам.
pub fn angle_of(x: f32, y: f32) -> f32 {
    let angle = atan2(x, -y) * 180.0 / PI;
    if angle < 0.0 { angle + 360.0 } else { angle }
}

impl Painter<'_> {
    /// Выстлать коробку. `boxes` — она с рамкой, без рамки и без полей. `screen` — рисовать не в самой коробке, а на весь экран: так ведёт себя
    /// фон страницы.
    pub(super) fn background_images(&mut self, style: &Style, place: &Place, boxes: [[f32; 4]; 3], radii: &[(f32, f32); 4], screen: Option<(Place, [f32; 4])>) {
        let images = style.get(p::background_image).layers();
        let layer = |prop, at: usize| {
            let list = style.get(prop).layers();
            &list[at % list.len()]
        };
        // Первая в списке лежит выше всех.
        for (at, image) in images.iter().enumerate().rev() {
            if image.is(w::none) {
                continue;
            }
            let clip_word = layer(p::background_clip, at).word().unwrap_or(w::border_box);
            if clip_word == w::text {
                continue;
            }
            let clip = if clip_word == w::padding_box { boxes[1] } else if clip_word == w::content_box { boxes[2] } else { boxes[0] };
            let clip_radii = inner_radii(radii, &sides(boxes[0], clip));
            let fixed = layer(p::background_attachment, at).is(w::fixed);
            let still = Place { matrix: crate::css::shape::SAME, clip: place.clip };
            let (base, origin) = if fixed {
                (still, [0.0, 0.0, self.layout.view.width, self.layout.view.height])
            } else {
                let origin = match layer(p::background_origin, at).word() {
                    Some(w::border_box) => boxes[0],
                    Some(w::content_box) => boxes[2],
                    _ => boxes[1],
                };
                (*place, origin)
            };
            let (draw, area, area_radii) = match &screen {
                Some((place, area)) => (*place, *area, [(0.0, 0.0); 4]),
                None => (*place, clip, clip_radii),
            };
            self.tile(style, image, &base, origin, [layer(p::background_size, at), layer(p::background_position, at), layer(p::background_repeat, at)], (&draw, area, &area_radii), fixed);
        }
    }
    /// Дописать в опись маски элемента. `None` — маски есть только на словах: сам элемент рисуется как обычно.
    pub(super) fn masks(&mut self, style: &Rc<Style>, place: &Place, boxes: [[f32; 4]; 3], id: Id) -> Option<Vec<Mask>> {
        let images = style.get(p::mask_image).layers();
        let layer = |prop, at: usize| {
            let list = style.get(prop).layers();
            &list[at % list.len()]
        };
        let pick = |val: &Val| match val.word() {
            Some(w::padding_box) => boxes[1],
            Some(w::content_box) => boxes[2],
            _ => boxes[0],
        };
        let mut masks = Vec::new();
        for (at, image) in images.iter().enumerate().rev() {
            if image.is(w::none) {
                continue;
            }
            let from = self.list.items.len() as u32;
            let mode = layer(p::mask_mode, at);
            let mut light = mode.is(w::luminance);
            let found = if let Val::Url(address) = image { self.svg_mask(id, &**address, style, place, (boxes[0][2], boxes[0][3])) } else { None };
            if found.is_some() {
                light = !mode.is(w::alpha);
            } else {
                // Адрес внутри страницы, по которому нет `<mask>`: такой маски просто нет.
                if self.dom[id].space == Space::Svg {
                    continue;
                }
                let rules = [layer(p::mask_size, at), layer(p::mask_position, at), layer(p::mask_repeat, at)];
                let clip = pick(layer(p::mask_clip, at));
                let corners = inner_radii(&radii(style, boxes[0][2], boxes[0][3]), &sides(boxes[0], clip));
                self.tile(style, image, place, pick(layer(p::mask_origin, at)), rules, (place, clip, &corners), false);
            }
            masks.push(Mask { from, to: self.list.items.len() as u32, way: layer(p::mask_composite, at).word().unwrap_or(w::add), light });
        }
        (!masks.is_empty()).then_some(masks)
    }
    /// Один слой фона. `rules` — размер, место и повторение; `to` — где рисовать.
    #[allow(clippy::too_many_arguments)]
    fn tile(&mut self, style: &Style, image: &Val, base: &Place, origin: [f32; 4], rules: [&Val; 3], to: (&Place, [f32; 4], &[(f32, f32); 4]), _fixed: bool) {
        let (room_w, room_h) = (origin[2], origin[3]);
        let picture = match image {
            Val::Url(url) => {
                let Some(number) = self.background(url) else { return };
                Some(number)
            }
            _ => None,
        };
        let natural = picture.map(|number| self.pictures.get(number).map_or((0.0, 0.0), |picture| picture.size));
        // Размер плитки.
        let (mut natural_w, mut natural_h) = natural.unwrap_or((room_w, room_h));
        if room_w <= 0.0 || room_h <= 0.0 || natural_w <= 0.0 || natural_h <= 0.0 {
            return;
        }
        let ratio = natural_w / natural_h;
        // У рисунка SVG может не быть своей ширины и высоты, только соотношение сторон: тогда он занимает всё место, какое есть.
        if let Some(known) = picture.and_then(|number| self.pictures.get(number)).map(|picture| picture.natural)
            && known.width.is_none()
            && known.height.is_none()
        {
            let scale = (room_w / natural_w).min(room_h / natural_h);
            (natural_w, natural_h) = if known.ratio.is_some() { (natural_w * scale, natural_h * scale) } else { (room_w, room_h) };
        }
        let (mut wide, mut high) = match rules[0].parts() {
            [Val::Word(word @ (w::cover | w::contain))] if picture.is_some() => {
                let (by_w, by_h) = (room_w / natural_w, room_h / natural_h);
                let scale = if *word == w::cover { by_w.max(by_h) } else { by_w.min(by_h) };
                (natural_w * scale, natural_h * scale)
            }
            [Val::Word(w::cover | w::contain)] => (room_w, room_h),
            parts => {
                let across = parts.first().and_then(|val| val.length(room_w));
                let down = parts.get(1).and_then(|val| val.length(room_h));
                match (across, down) {
                    (None, None) => (natural_w, natural_h),
                    (Some(across), None) => (across, if picture.is_some() { across / ratio } else { room_h }),
                    (None, Some(down)) => (if picture.is_some() { down * ratio } else { room_w }, down),
                    (Some(across), Some(down)) => (across, down),
                }
            }
        };
        if wide < 0.5 || high < 0.5 {
            return;
        }
        let repeats = rules[2].parts();
        let (repeat_x, repeat_y) = match repeats {
            [Val::Word(w::repeat_x)] => (w::repeat, w::no_repeat),
            [Val::Word(w::repeat_y)] => (w::no_repeat, w::repeat),
            [Val::Word(one)] => (*one, *one),
            [Val::Word(a), Val::Word(b)] => (*a, *b),
            _ => (w::repeat, w::repeat),
        };
        // `round`: плитку сжимают или растягивают, чтобы поместилось целое число.
        if repeat_x == w::round {
            wide = room_w / round(room_w / wide).max(1.0);
        }
        if repeat_y == w::round {
            high = room_h / round(room_h / high).max(1.0);
        }
        let spot = rules[1].parts();
        let x = origin[0] + spot.first().and_then(|val| val.length(room_w - wide)).unwrap_or(0.0);
        let y = origin[1] + spot.get(1).and_then(|val| val.length(room_h - high)).unwrap_or(0.0);
        // Целые точки: иначе одинаковые плитки вышли бы чуть разными.
        let tile = if base.is_plain() {
            let area = snapped(base, [x, y, wide, high]);
            let (dx, dy) = (base.matrix[4], base.matrix[5]);
            [area[0] as f32 - dx, area[1] as f32 - dy, if picture.is_some() { (area[2] - area[0]).max(1) as f32 } else { wide }, if picture.is_some() { (area[3] - area[1]).max(1) as f32 } else { high }]
        } else {
            [x, y, wide, high]
        };
        let (place, area, radii) = to;
        let once = (repeat_x == w::no_repeat, repeat_y == w::no_repeat);
        // Что из места под фон плитка закроет.
        let (dx, dy) = (base.matrix[4] - place.matrix[4], base.matrix[5] - place.matrix[5]);
        let own = [tile[0] + dx, tile[1] + dy, tile[2], tile[3]];
        let part = |at: usize, once: bool| {
            let (from, end) = (area[at], area[at] + area[at + 2]);
            if once { (from.max(own[at]), end.min(own[at] + own[at + 2])) } else { (from, end) }
        };
        let ((left, right), (top, bottom)) = (part(0, once.0), part(1, once.1));
        if right - left <= 0.0 || bottom - top <= 0.0 {
            return;
        }
        let visible = [left, top, right - left, bottom - top];
        let whole = visible == area;
        let covers = own[0] <= visible[0] + 0.01 && own[1] <= visible[1] + 0.01 && own[0] + own[2] >= visible[0] + visible[2] - 0.01 && own[1] + own[3] >= visible[1] + visible[3] - 0.01;
        let paint = match picture {
            Some(number) => {
                let zoom = base.zoom();
                let Some(dots) = self.stock.dots(self.pictures, number, ceil(tile[2] * zoom) as u32, ceil(tile[3] * zoom) as u32, &mut *self.fonts) else { return };
                let back = mapping(&base.matrix, tile, (dots.width as f32, dots.height as f32));
                self.dots(dots, Shown { back, again: !covers, smooth: !is_sharp(style), part: 255 })
            }
            None => {
                if covers {
                    let Some(gradient) = css(image, style, tile, &base.matrix) else { return };
                    self.gradient(gradient)
                } else {
                    let Some(mut gradient) = css(image, style, [0.0, 0.0, wide, high], &crate::css::shape::SAME) else { return };
                    let Some(back) = back(&join(&base.matrix, &[1.0, 0.0, 0.0, 1.0, tile[0], tile[1]])) else { return };
                    gradient.tile = Some(Tile { back, size: (wide, high) });
                    self.gradient(gradient)
                }
            }
        };
        self.lay(place, visible, whole, area, radii, paint);
    }
    /// Положить краску на часть скруглённого места.
    fn lay(&mut self, place: &Place, visible: [f32; 4], whole: bool, area: [f32; 4], radii: &[(f32, f32); 4], paint: Paint) {
        if whole || radii.iter().all(|one| one.0 < 0.5 || one.1 < 0.5) {
            return self.rounded(place, visible, if whole { radii } else { &[(0.0, 0.0); 4] }, None, paint);
        }
        let clip = self.clip(place, area, radii);
        self.rect(&Place { matrix: place.matrix, clip }, visible, paint);
    }
    /// Номер картинки для фона, если она уже пришла. Не пришла — записать, что она нужна.
    fn background(&mut self, url: &str) -> Option<u32> {
        match self.pictures.known(url) {
            Some(number) if self.pictures.get(number).is_some_and(|one| one.state == crate::pictures::State::Ready) => Some(number),
            Some(number) if self.pictures.get(number).is_some_and(|one| one.state != crate::pictures::State::Idle) => None,
            _ => {
                if self.aim.is_none() && !self.list.asks.iter().any(|one| **one == *url) {
                    self.list.asks.push(url.into());
                }
                None
            }
        }
    }
}
/// На сколько прямоугольник `inner` меньше `outer` с каждой стороны: сверху, справа, снизу, слева.
fn sides(outer: [f32; 4], inner: [f32; 4]) -> [f32; 4] {
    [inner[1] - outer[1], outer[0] + outer[2] - inner[0] - inner[2], outer[1] + outer[3] - inner[1] - inner[3], inner[0] - outer[0]]
}
/// Просит ли стиль не сглаживать увеличенную картинку.
pub fn is_sharp(style: &Style) -> bool {
    matches!(style.word(p::image_rendering), w::pixelated | w::crisp_edges)
}
/// Коробка без полей.
pub fn content_of(inside: [f32; 4], padding: &[f32; 4]) -> [f32; 4] {
    shrunk(inside, padding)
}
/// Ближайшее целое вниз — для тех, кому нужны номера плиток.
pub fn whole_part(value: f32) -> i32 {
    floor(value) as i32
}
