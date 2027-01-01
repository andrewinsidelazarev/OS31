//! Вынутые из потока коробки и вопросы «где это на экране?».
//!
//! `position: absolute` отсчитывает место от ближайшей коробки-предка, у которой названо `position`; `fixed` — от угла окна. Такая
//! коробка запоминает, от кого считала (`anchor`), и дальше едет вместе с ним.
use super::{inline::*, *};
use crate::{
    css::shape::{self, Matrix},
    dom::{Dom, Kind},
};

/// Четыре угла прямоугольника после поворотов: сверху слева, сверху справа, снизу справа, снизу слева.
pub type Quad = [(f32, f32); 4];
pub fn quad(x: f32, y: f32, w: f32, h: f32) -> Quad {
    [(x, y), (x + w, y), (x + w, y + h), (x, y + h)]
}
/// Прямоугольник вокруг четырёх углов.
pub fn bounds(quad: &Quad) -> [f32; 4] {
    let side = |pick: fn(&(f32, f32)) -> f32, best: fn(f32, f32) -> f32| quad.iter().map(pick).reduce(best).unwrap_or(0.0);
    let (x0, y0) = (side(|one| one.0, f32::min), side(|one| one.1, f32::min));
    let (x1, y1) = (side(|one| one.0, f32::max), side(|one| one.1, f32::max));
    [x0, y0, x1 - x0, y1 - y0]
}
/// Меняет ли стиль место точек: коробка становится началом отсчёта для всего, что внутри, даже для `fixed`.
pub fn is_turned(style: &Style) -> bool {
    [p::transform, p::translate, p::rotate, p::scale].iter().any(|prop| !style.is(*prop, w::none))
}
fn holds_fixed(style: &Style) -> bool {
    is_turned(style) || !style.is(p::filter, w::none) || !style.is(p::backdrop_filter, w::none) || style.get(p::contain).parts().iter().any(|part| matches!(part.word(), Some(w::paint | w::layout | w::strict | w::content)))
}
fn holds_away(style: &Style) -> bool {
    !style.is(p::position, w::r#static) || holds_fixed(style)
}
/// Поворот и сдвиг коробки вокруг её точки `transform-origin`.
pub fn matrix_of(style: &Style, w: f32, h: f32) -> Option<Matrix> {
    if !is_turned(style) {
        return None;
    }
    let origin = style.get(p::transform_origin).parts();
    let x = origin.first().and_then(|val| val.length(w)).unwrap_or(w / 2.0);
    let y = origin.get(1).and_then(|val| val.length(h)).unwrap_or(h / 2.0);
    let mut matrix = [1.0, 0.0, 0.0, 1.0, x, y];
    for prop in [p::translate, p::rotate, p::scale, p::transform] {
        if !style.is(prop, w::none) {
            matrix = shape::join(&matrix, &shape::of(prop, style.get(prop), w, h));
        }
    }
    Some(shape::join(&matrix, &[1.0, 0.0, 0.0, 1.0, -x, -y]))
}

impl Layout {
    /// Расставить всё, что вынуто из потока, внутри коробки `at`.
    pub(super) fn place_away(&mut self, at: At) {
        for index in 0..self[at].kids.len() {
            let kid = self[at].kids[index];
            if self[kid].role == Role::Away {
                self.place_one(kid);
            }
            self.place_away(kid);
        }
    }
    fn place_one(&mut self, at: At) {
        let style = self[at].style.clone();
        let fixed = style.is(p::position, w::fixed);
        // Элемент строки тоже бывает началом отсчёта: `<a style="position: relative">`.
        let mut area = None;
        let up = self[at].up;
        if let Some(inline) = &self[up].inline {
            let mut span = self[at].span;
            while span != 0 {
                let one = &inline.spans[span as usize];
                if one.real && if fixed { holds_fixed(&one.style) } else { holds_away(&one.style) } {
                    let frags = inline.frags.iter().filter(|frag| frag.what == Do::Open && frag.span == span);
                    let sides = frags.map(|frag| [frag.x, frag.y, frag.x + frag.w, frag.y + frag.h]).reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]);
                    area = sides.map(|sides| (up, [sides[0] + one.style.border(LEFT), sides[1] + one.style.border(TOP), sides[2] - sides[0] - one.style.border(LEFT) - one.style.border(RIGHT), sides[3] - sides[1] - one.style.border(TOP) - one.style.border(BOTTOM)]));
                    break;
                }
                span = one.up;
            }
        }
        // Обычное место коробки — в координатах того, от кого считаем.
        let mut still = self[at].still;
        let mut anchor = up;
        while area.is_none() && anchor != 0 && !if fixed { holds_fixed(&self[anchor].style) } else { holds_away(&self[anchor].style) } {
            still = (still.0 + self[anchor].x, still.1 + self[anchor].y);
            anchor = if self[anchor].role == Role::Away { self[anchor].anchor } else { self[anchor].up };
        }
        let (anchor, [x, y, wide, high]) = area.unwrap_or_else(|| {
            let bx = &self[anchor];
            match anchor {
                0 => (0, [0.0, 0.0, self.view.width, self.view.height]),
                _ => (anchor, [bx.border[LEFT], bx.border[TOP], bx.w - bx.border[LEFT] - bx.border[RIGHT], bx.h - bx.border[TOP] - bx.border[BOTTOM]]),
            }
        });
        // Гибкий ряд и сетка ставят такую коробку так, будто она у них одна.
        let parent = &self[up];
        let lonely = matches!(parent.sort, Sort::Flex | Sort::Grid);
        let inner = (parent.w - parent.frame_w(), parent.h - parent.frame_h());

        self.edges(at, wide);
        let get = |prop: Prop, base: f32| style.length(prop, base);
        let (left, right) = (get(p::left, wide), get(p::right, wide));
        let (top, bottom) = (get(p::top, high), get(p::bottom, high));
        let margin = self[at].margin;
        let mut space = Space { width: wide, height: Some(high), fixed_w: None, fixed_h: None, shrink: true };
        let image = self[at].sort == Sort::Image;
        if style.is(p::height, w::auto) && !image && let (Some(top), Some(bottom)) = (top, bottom) {
            let (low, most) = self.limits(at, Some(high), false);
            space.fixed_h = Some((high - top - bottom - margin[TOP] - margin[BOTTOM]).min(most).max(low));
        }
        let by_ratio = style.get(p::aspect_ratio).number().is_some() && (space.fixed_h.is_some() || !style.is(p::height, w::auto)) && (left.is_none() || right.is_none());
        if style.is(p::width, w::auto) && !image && !by_ratio && self[at].sort != Sort::Table {
            let (low, most) = self.limits(at, Some(wide), true);
            let room = wide - margin[LEFT] - margin[RIGHT];
            let size = match (left, right) {
                (Some(left), Some(right)) => room - left - right,
                _ => {
                    // Место без названных краёв начинается там, где коробка стояла бы в потоке.
                    let taken = left.or(right).unwrap_or(if lonely { 0.0 } else { (still.0 - x).max(0.0) });
                    let (least, best) = self.measure(at);
                    best.min((room - taken).max(least))
                }
            };
            space.fixed_w = Some(size.max(0.0).min(most).max(low));
        }
        self.layout(at, space);
        let (w, h) = (self[at].w, self[at].h);
        // Место вдоль одной оси. `auto` у отступов при названных краях ставит коробку посередине.
        let along = |from: Option<f32>, to: Option<f32>, room: f32, size: f32, (before, after): (f32, f32), autos: (bool, bool), still: f32| match (from, to) {
            (Some(from), Some(to)) => {
                let rest = room - from - to - size - before - after;
                match autos {
                    (true, true) => from + (rest / 2.0).max(0.0),
                    (true, false) => from + rest.max(0.0),
                    _ => from + before,
                }
            }
            (Some(from), None) => from + before,
            (None, Some(to)) => room - to - after - size,
            (None, None) => still + before,
        };
        let mut rest_still = (still.0 - x, still.1 - y);
        if lonely && (left.is_none() && right.is_none() || top.is_none() && bottom.is_none()) {
            let (dx, dy) = self.lonely_place(up, at, inner);
            rest_still = (rest_still.0 + dx, rest_still.1 + dy);
        }
        let auto = |prop: Prop| style.is(prop, w::auto);
        let new_x = x + along(left, right, wide, w, (margin[LEFT], margin[RIGHT]), (auto(p::margin_left), auto(p::margin_right)), rest_still.0);
        let new_y = y + along(top, bottom, high, h, (margin[TOP], margin[BOTTOM]), (auto(p::margin_top), auto(p::margin_bottom)), rest_still.1);
        let bx = &mut self[at];
        (bx.x, bx.y, bx.anchor) = (new_x, new_y, anchor);
    }
    fn lonely_place(&self, up: At, at: At, inner: (f32, f32)) -> (f32, f32) {
        let style = &self[up].style;
        let rest = (inner.0 - self[at].outer_w(), inner.1 - self[at].outer_h());
        let row = !matches!(style.word(p::flex_direction), w::column | w::column_reverse);
        let part = |word: Word| match word {
            w::center | w::space_around | w::space_evenly => 0.5,
            w::flex_end | w::end | w::right | w::self_end => 1.0,
            _ => 0.0,
        };
        let justify = part(flex::last_word(style.get(p::justify_content)));
        let align = part(self.align_of(up, at));
        if self[up].sort == Sort::Grid {
            let own = match flex::last_word(self[at].style.get(p::justify_self)) {
                w::auto => flex::last_word(style.get(p::justify_items)),
                word => word,
            };
            return (rest.0 * part(own), rest.1 * align);
        }
        if row { (rest.0 * justify, rest.1 * align) } else { (rest.0 * align, rest.1 * justify) }
    }
    /// Как далеко тянется содержимое каждой коробки: туда можно прокрутить.
    pub(super) fn reach(&mut self, at: At) {
        let bx = &self[at];
        let (mut far_x, mut far_y) = (bx.w - bx.border[RIGHT], bx.h - bx.border[BOTTOM]);
        if let Some(inline) = &bx.inline {
            for frag in &inline.frags {
                far_x = far_x.max(frag.x + frag.w);
            }
            if let Some(line) = inline.lines.last() {
                far_y = far_y.max(line.y + line.h);
            }
        }
        let scrolls = bx.scrolls();
        let (pad_x, pad_y) = (bx.padding[RIGHT], bx.padding[BOTTOM]);
        self[at].reach = (far_x, far_y);
        for index in 0..self[at].kids.len() {
            let kid = self[at].kids[index];
            self.reach(kid);
            let one = &self[kid];
            let (x, y) = if one.clips() { (one.w, one.h) } else { (one.reach.0.max(one.w), one.reach.1.max(one.h)) };
            let (x, y) = match matrix_of(&one.style, one.w, one.h) {
                Some(matrix) => {
                    let sides = bounds(&quad(0.0, 0.0, x, y).map(|(x, y)| shape::apply(&matrix, x, y)));
                    (sides[0] + sides[2], sides[1] + sides[3])
                }
                None => (x, y),
            };
            let (x, y) = (one.x + x, one.y + y);
            if one.role == Role::Away {
                // Растягивает того, от кого считается место; закреплённые на экране не растягивают никого.
                let anchor = one.anchor;
                if anchor != 0 {
                    let far = self[anchor].reach;
                    self[anchor].reach = (far.0.max(x), far.1.max(y));
                }
                continue;
            }
            let (margin_x, margin_y) = if scrolls { (one.margin[RIGHT].max(0.0) + pad_x, one.margin[BOTTOM].max(0.0) + pad_y) } else { (0.0, 0.0) };
            let far = self[at].reach;
            self[at].reach = (far.0.max(x + margin_x), far.1.max(y + margin_y));
        }
    }
    /// От угла какой коробки считается место этой.
    pub fn base_of(&self, at: At) -> At {
        if self[at].role == Role::Away { self[at].anchor } else { self[at].up }
    }
    /// Сдвиг из `position: relative`: место в потоке прежнее, а видно рядом.
    fn nudge(&self, style: &Style, base: (f32, Option<f32>)) -> (f32, f32) {
        let get = |prop: Prop, base: Option<f32>| if style.get(prop).has_percent() && base.is_none() { None } else { style.length(prop, base.unwrap_or(0.0)) };
        let x = get(p::left, Some(base.0)).or_else(|| get(p::right, Some(base.0)).map(|right| -right)).unwrap_or(0.0);
        let y = get(p::top, base.1).or_else(|| get(p::bottom, base.1).map(|bottom| -bottom)).unwrap_or(0.0);
        (x, y)
    }
    /// То же для элемента строки и всех, внутри кого он стоит.
    pub fn span_shift(&self, at: At, span: u16) -> (f32, f32) {
        let Some(inline) = &self[at].inline else { return (0.0, 0.0) };
        let (mut span, mut sum) = (span, (0.0, 0.0));
        while span != 0 {
            let one = &inline.spans[span as usize];
            if one.real && matches!(one.style.word(p::position), w::relative | w::sticky) {
                let (x, y) = self.nudge(&one.style, (self[at].w - self[at].frame_w(), None));
                sum = (sum.0 + x, sum.1 + y);
            }
            span = one.up;
        }
        sum
    }
    /// Насколько коробка видна не там, где стоит: `relative`, `sticky`, сдвинутый элемент строки вокруг неё.
    pub fn shift_of(&self, dom: &Dom, at: At) -> (f32, f32) {
        let bx = &self[at];
        let up = bx.up;
        let mut sum = if bx.span != 0 && bx.role != Role::Away { self.span_shift(up, bx.span) } else { (0.0, 0.0) };
        match bx.style.word(p::position) {
            w::relative => {
                let parent = &self[up];
                let base = if up == 0 { (self.view.width, Some(self.view.height)) } else { (parent.w - parent.frame_w(), Some(parent.h - parent.frame_h())) };
                let (x, y) = self.nudge(&bx.style, base);
                sum = (sum.0 + x, sum.1 + y);
            }
            w::sticky if up != 0 => {
                let (x, y) = self.stick(dom, at);
                sum = (sum.0 + x, sum.1 + y);
            }
            _ => {}
        }
        sum
    }
    /// `sticky`: коробка едет вместе со страницей, пока не упрётся в край окна, и дальше стоит — но из родителя не выходит.
    fn stick(&self, dom: &Dom, at: At) -> (f32, f32) {
        let bx = &self[at];
        let (mut x, mut y, mut base) = (bx.x, bx.y, self.base_of(at));
        while base != 0 && base != self.root && !self[base].scrolls() {
            let shift = if base == at { (0.0, 0.0) } else { self.shift_of(dom, base) };
            (x, y) = (x + self[base].x + shift.0, y + self[base].y + shift.1);
            base = self.base_of(base);
        }
        let whole = base == 0 || base == self.root;
        let ((scroll_x, scroll_y), (wide, high)) = if whole {
            (self.scroll, (self.view.width, self.view.height))
        } else {
            let area = &self[base];
            ((scroll_of(dom, area.node).0 + area.border[LEFT], scroll_of(dom, area.node).1 + area.border[TOP]), (area.w - area.border[LEFT] - area.border[RIGHT], area.h - area.border[TOP] - area.border[BOTTOM]))
        };
        if whole && base != 0 {
            (x, y) = (x + self[base].x, y + self[base].y);
        }
        let parent = &self[bx.up];
        let along = |from: Prop, to: Prop, place: f32, size: f32, scroll: f32, room: f32, own: f32, low: f32, high: f32| {
            let mut shift = 0.0f32;
            if let Some(to) = bx.style.length(to, room) {
                shift = shift.min(scroll + room - to - size - place).max((low - own).min(0.0));
            }
            if let Some(from) = bx.style.length(from, room) {
                shift = shift.max(scroll + from - place).min((high - own - size).max(0.0));
            }
            shift
        };
        (
            along(p::left, p::right, x, bx.w, scroll_x, wide, bx.x, parent.inner_x() + bx.margin[LEFT], parent.w - parent.padding[RIGHT] - parent.border[RIGHT] - bx.margin[RIGHT]),
            along(p::top, p::bottom, y, bx.h, scroll_y, high, bx.y, parent.inner_y() + bx.margin[TOP], parent.h - parent.padding[BOTTOM] - parent.border[BOTTOM] - bx.margin[BOTTOM]),
        )
    }
    /// Перевести четыре угла из координат коробки в координаты окна: со всеми сдвигами, поворотами и прокруткой.
    pub fn to_screen(&self, dom: &Dom, at: At, corners: Quad) -> Quad {
        let (mut at, mut corners) = (at, corners);
        while at != 0 {
            let bx = &self[at];
            if let Some(matrix) = matrix_of(&bx.style, bx.w, bx.h) {
                corners = corners.map(|(x, y)| shape::apply(&matrix, x, y));
            }
            let shift = self.shift_of(dom, at);
            let base = self.base_of(at);
            let (mut x, mut y) = (bx.x + shift.0, bx.y + shift.1);
            if base != 0 && base != self.root && self[base].scrolls() {
                let scroll = scroll_of(dom, self[base].node);
                (x, y) = (x - scroll.0, y - scroll.1);
            } else if at == self.root {
                let scroll = self.scroll;
                (x, y) = (x - scroll.0, y - scroll.1);
            } else if base == 0 && !bx.style.is(p::position, w::fixed) {
                // Место от угла страницы: начала отсчёта среди предков не нашлось.
                let scroll = self.scroll;
                (x, y) = (x - scroll.0, y - scroll.1);
            }
            corners = corners.map(|corner| (corner.0 + x, corner.1 + y));
            at = base;
        }
        corners
    }
    /// Коробка, в чьих строках надо искать элемент без своей коробки.
    fn home_of(&self, dom: &Dom, id: Id) -> At {
        let mut up = id;
        while up != 0 {
            if dom[up].layout != 0 {
                return dom[up].layout;
            }
            up = dom.parent_or_host(up);
        }
        0
    }
    /// У элемента сменился стиль, а коробки остались прежними: другой цвет, прозрачность или сдвиг. Отдать новый стиль его коробкам и кускам строк.
    pub fn wear(&mut self, dom: &Dom, id: Id) {
        let Some(style) = dom[id].style.clone() else { return };
        let home = self.home_of(dom, id);
        if home != 0 {
            self.wear_in(home, id, &style);
        }
    }
    fn wear_in(&mut self, at: At, id: Id, style: &Rc<Style>) {
        let named = |part: Part| match part {
            Part::Own => Some(style.clone()),
            Part::Before => style.before.clone(),
            Part::After => style.after.clone(),
            Part::Nameless => None,
        };
        if self[at].node == id {
            let fresh = if self[at].part == Part::Nameless {
                let mut own = style.nameless(&self.first);
                own.set(p::display, self[at].style.get(p::display).clone());
                Some(Rc::new(own))
            } else {
                named(self[at].part)
            };
            if let Some(fresh) = fresh {
                if let Some(inline) = &mut self[at].inline {
                    inline.spans[0].style = fresh.clone();
                }
                self[at].style = fresh;
            }
        }
        if let Some(inline) = &mut self[at].inline {
            for span in inline.spans.iter_mut().skip(1).filter(|span| span.node == id) {
                if let Some(fresh) = named(span.part) {
                    span.style = fresh;
                }
            }
        }
        for index in 0..self[at].kids.len() {
            let kid = self[at].kids[index];
            if self[kid].part != Part::Own {
                self.wear_in(kid, id, style);
            }
        }
    }
    fn look_in(&self, at: At, pick: &mut dyn FnMut(At, &Inline)) {
        if let Some(inline) = &self[at].inline {
            pick(at, inline);
        }
        for kid in &self[at].kids {
            if self[*kid].part == Part::Nameless {
                self.look_in(*kid, pick);
            }
        }
    }
    /// Куски строк, из которых состоит элемент без коробки: коробка со строками и прямоугольник в ней.
    pub fn pieces_of(&self, dom: &Dom, id: Id) -> Vec<(At, [f32; 4])> {
        let (mut list, mut split) = (Vec::new(), false);
        let home = self.home_of(dom, id);
        if home != 0 {
            self.look_in(home, &mut |at, inline| {
                for frag in inline.frags.iter().filter(|frag| frag.what == Do::Open) {
                    let span = &inline.spans[frag.span as usize];
                    if span.node == id && span.part == Part::Own {
                        split |= !span.right && span.real;
                        let shift = self.span_shift(at, frag.span);
                        list.push((at, [frag.x + shift.0, frag.y + shift.1, frag.w, frag.h]));
                    }
                }
            });
        }
        // Строку разорвал блок внутри неё: он тоже часть элемента. Бывает, что кроме блока там ничего и нет.
        if home != 0 && (split || list.iter().all(|one| one.1[2] == 0.0)) && !self.is_hidden(dom, id) {
            let lines = core::mem::take(&mut list);
            self.blocks_in(dom, id, &mut list);
            // Пустые куски строк вокруг блока места не занимают.
            let bare = !list.is_empty();
            list.extend(lines.into_iter().filter(|one| !bare || one.1[2] > 0.0));
            if list.is_empty() {
                list.push(self.empty_place(dom, home, id));
            }
        }
        list
    }
    /// Скрыт ли элемент без коробки: сам или вместе с кем-то из предков.
    fn is_hidden(&self, dom: &Dom, id: Id) -> bool {
        let mut up = id;
        while up != 0 && dom[up].layout == 0 {
            if dom[up].style.as_ref().is_none_or(|style| style.is(p::display, w::none) || up == id && style.is(p::display, w::contents)) {
                return true;
            }
            up = dom.parent_or_host(up);
        }
        false
    }
    fn blocks_in(&self, dom: &Dom, id: Id, list: &mut Vec<(At, [f32; 4])>) {
        for child in crate::layout::build::flat_children(dom, id) {
            let at = dom[child].layout;
            if at == 0 {
                if dom[child].kind == Kind::Element {
                    self.blocks_in(dom, child, list);
                }
            } else if self[at].role == Role::Flow {
                // Блок внутри строки берёт её всю: и часть элемента вокруг него — во всю ширину.
                let up = self[at].up;
                let wide = self[up].w - self[up].frame_w();
                list.push(if up == 0 { (at, [0.0, 0.0, self[at].w, self[at].h]) } else { (up, [self[up].inner_x(), self[at].y, wide, self[at].h]) });
            }
        }
    }
    /// Пустой элемент места не занимает, но стоит он всё же где-то: сразу за тем, что было перед ним.
    fn empty_place(&self, dom: &Dom, home: At, id: Id) -> (At, [f32; 4]) {
        let mut before = dom[id].prev;
        while before != 0 {
            let at = dom[before].layout;
            if at != 0 && self[at].role == Role::Flow {
                return (at, [0.0, self[at].h, 0.0, 0.0]);
            }
            before = dom[before].prev;
        }
        (home, [self[home].inner_x(), self[home].inner_y(), 0.0, 0.0])
    }
    /// Прямоугольники элемента на экране: у коробки он один, у куска текста — по одному на строку.
    pub fn rects(&self, dom: &Dom, id: Id) -> Vec<[f32; 4]> {
        if self.root == 0 || dom[id].kind != Kind::Element {
            return Vec::new();
        }
        let at = dom[id].layout;
        if at != 0 {
            let (w, h) = (self[at].w, self[at].h);
            return alloc::vec![bounds(&self.to_screen(dom, at, quad(0.0, 0.0, w, h)))];
        }
        self.pieces_of(dom, id).into_iter().map(|(at, [x, y, w, h])| bounds(&self.to_screen(dom, at, quad(x, y, w, h)))).collect()
    }
    /// Наибольшая прокрутка коробки; у страницы целиком — корень.
    pub fn scroll_room(&self, at: At) -> (f32, f32) {
        if at == 0 {
            return (0.0, 0.0);
        }
        let bx = &self[at];
        if at == self.root {
            return ((bx.x + bx.reach.0 - self.view.width).max(0.0), (bx.y + bx.reach.1.max(bx.h + bx.margin[BOTTOM]) - self.view.height).max(0.0));
        }
        ((bx.reach.0 - (bx.w - bx.border[RIGHT])).max(0.0), (bx.reach.1 - (bx.h - bx.border[BOTTOM])).max(0.0))
    }
}
/// Насколько прокручено содержимое элемента.
pub fn scroll_of(dom: &Dom, id: Id) -> (f32, f32) {
    dom[id].extra.as_ref().map_or((0.0, 0.0), |extra| extra.scroll)
}
