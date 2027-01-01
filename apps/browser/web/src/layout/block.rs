//! Коробки столбиком, одна под другой, — обычный порядок на странице.
//!
//! Два правила здесь непривычны.
//!
//! СЛИЯНИЕ ОТСТУПОВ. Между абзацами с отступами 16 и 20 точек будет не 36, а 20: соседние верхние и нижние отступы сливаются в один
//! наибольший. Сливаются и отступы первого ребёнка с отступом родителя, если между ними нет ни рамки, ни поля. Поэтому верхний отступ
//! коробки узнаётся заранее (`lead`), вместе с отступами её первых детей, а нижний ещё не решён, пока не видно следующей (`tail`).
//!
//! ПЛАВАЮЩИЕ КОРОБКИ (`float`). Коробка прижимается к краю, а строки вокруг становятся короче — даже строки соседних абзацев. Поэтому
//! список плавающих (`Flow`) один на весь поток и передаётся внутрь вложенных коробок.
use super::*;

/// Плавающая коробка вместе с отступами, в точках потока.
#[derive(Clone, Copy, Debug)]
struct Raft {
    left: bool,
    x0: f32,
    x1: f32,
    y0: f32,
    y1: f32,
}
/// Поток: плавающие коробки и место содержимого той коробки, которая раскладывается сейчас.
#[derive(Default)]
pub struct Flow {
    list: Vec<Raft>,
    pub x: f32,
    pub y: f32,
}
impl Flow {
    /// Свободный промежуток на высоте `y`: от какой точки до какой, считая от левого края содержимого.
    pub fn room(&self, y: f32, high: f32, width: f32) -> (f32, f32) {
        let (mut from, mut to) = (0.0f32, width);
        let (top, bottom) = (self.y + y, self.y + y + high.max(0.01));
        for raft in self.list.iter().filter(|raft| raft.y0 < bottom && raft.y1 > top) {
            if raft.left {
                from = from.max(raft.x1 - self.x);
            } else {
                to = to.min(raft.x0 - self.x);
            }
        }
        (from, to.max(from))
    }
    /// Ближайшая высота ниже `y`, где какая-нибудь из плавающих коробок кончается.
    pub fn next(&self, y: f32) -> Option<f32> {
        self.list.iter().map(|raft| raft.y1 - self.y).filter(|end| *end > y + 0.001).reduce(f32::min)
    }
    /// Высота, ниже которой с этих сторон ничего не плавает.
    pub(super) fn clear(&self, side: Word) -> f32 {
        let hit = |raft: &&Raft| match side {
            w::left | w::inline_start => raft.left,
            w::right | w::inline_end => !raft.left,
            w::both => true,
            _ => false,
        };
        self.list.iter().filter(hit).map(|raft| raft.y1 - self.y).fold(f32::MIN, f32::max)
    }
    fn lowest(&self) -> f32 {
        self.clear(w::both)
    }
    fn is_calm(&self) -> bool {
        self.list.iter().all(|raft| raft.y1 <= self.y)
    }
    /// Найти место плавающей коробке: не выше предыдущих, у нужного края, где она помещается.
    fn put(&mut self, left: bool, (wide, high): (f32, f32), y: f32, width: f32) -> (f32, f32) {
        let mut y = self.list.iter().map(|raft| raft.y0 - self.y).fold(y, f32::max);
        let (x, y) = loop {
            let (from, to) = self.room(y, high, width);
            match self.next(y) {
                Some(next) if to - from < wide - 0.02 => y = next,
                _ => break (if left { from } else { to - wide }, y),
            }
        };
        if high > 0.0 {
            self.list.push(Raft { left, x0: self.x + x, x1: self.x + x + wide, y0: self.y + y, y1: self.y + y + high });
        }
        (x, y)
    }
}
/// Внутреннее место коробки: ширина содержимого, его высота, если она известна, и её границы.
#[derive(Clone, Copy, Debug)]
pub struct Inside {
    pub w: f32,
    pub h: Option<f32>,
    /// От чего считают высоту в процентах те, кто внутри.
    pub base: Option<f32>,
    pub low: f32,
    pub high: f32,
}
impl Layout {
    /// Разложить коробку, которая живёт сама по себе: чужие плавающие коробки ей не мешают.
    pub fn layout(&mut self, at: At, space: Space) {
        if !self[at].dirty && self[at].space.is(&space) {
            return;
        }
        self.layout_in(at, space, &mut Flow::default());
    }
    /// Узнать размер, не портя готовую раскладку, если ответ уже известен.
    pub fn size(&mut self, at: At, space: Space) -> (f32, f32) {
        if !self[at].dirty
            && let Some(known) = self[at].known.iter().find(|known| known.0.is(&space))
        {
            return known.1;
        }
        self.layout(at, space);
        (self[at].w, self[at].h)
    }
    fn layout_in(&mut self, at: At, space: Space, flow: &mut Flow) {
        let apart = self.is_apart(at);
        if !self[at].dirty && self[at].space.is(&space) && (apart || !self[at].leaks && flow.is_calm()) {
            return;
        }
        self.count += 1;
        self.edges(at, space.width);
        self[at].sink = 0.0;
        if self[at].dirty {
            self[at].known[0].0 = Seen::NEVER;
            self[at].known[1].0 = Seen::NEVER;
        }
        if self[at].sort == Sort::Image {
            let (w, h) = self.image_size(at, &space);
            let bx = &mut self[at];
            (bx.w, bx.h) = (w, h);
            bx.last_base = bx.natural().base.map(|base| (bx.border[TOP] + bx.padding[TOP] + h - bx.padding[BOTTOM] - bx.border[BOTTOM]) / 2.0 + base).into();
            bx.first_base = bx.last_base;
        } else {
            let wide = self.width_of(at, &space);
            let (low, high) = self.limits(at, space.height, false);
            let given = space.fixed_h.or_else(|| self.given(at, p::height, space.height, false).map(|value| value.min(high).max(low)));
            // Высота по отношению сторон: действует, только если её никто не назвал.
            let by_ratio = if given.is_none() { self.ratio(at).map(|ratio| self.other_side(at, wide, ratio, true)) } else { None };
            let (frame_w, frame_h) = (self[at].frame_w(), self[at].frame_h());
            self[at].w = wide;
            let own = given.or(by_ratio.map(|value| value.min(high).max(low))).map(|value| (value - frame_h).max(0.0));
            // У старых страниц проценты высоты считаются сквозь коробки, которым высоту не назвали, а `<html>` и `<body>` — во всё окно.
            let page = at == self.root || self[at].up == self.root;
            let gone = if page { frame_h + self[at].margin[TOP] + self[at].margin[BOTTOM] } else { 0.0 };
            let through = if self.quirks && self[at].sort == Sort::Block && self[at].role == Role::Flow || self.quirks && at == self.root { space.height.map(|value| (value - gone).max(0.0)) } else { None };
            let low = if page && through.is_some() && self[at].style.is(p::height, w::auto) { low.max(through.unwrap_or(0.0) + frame_h) } else { low };
            let inside = Inside {
                w: (wide - frame_w).max(0.0),
                h: own,
                base: own.or(through),
                low: (low - frame_h).max(0.0),
                high: (high - frame_h).max(0.0),
            };
            (self[at].first_base, self[at].last_base) = (Maybe::NONE, Maybe::NONE);
            self[at].tail = Strut::of(self[at].margin[BOTTOM]);
            self[at].leaks = false;
            let content = match self[at].sort {
                Sort::Flex => self.flex(at, inside),
                Sort::Grid => self.grid(at, inside),
                Sort::Table => self.table(at, inside),
                _ if apart => {
                    let mut own = Flow::default();
                    self.stack(at, inside, &mut own, true)
                }
                _ => {
                    let back = (flow.x, flow.y);
                    flow.x += self[at].inner_x();
                    flow.y += self[at].inner_y();
                    let content = self.stack(at, inside, flow, false);
                    (flow.x, flow.y) = back;
                    content
                }
            };
            let high_now = match given {
                Some(given) => given,
                None => {
                    let auto = by_ratio.map_or(content + frame_h, |value| if self[at].clips() { value } else { value.max(content + frame_h) });
                    auto.min(high).max(low)
                }
            };
            self[at].h = high_now;
            // Содержимое ниже верха: ячейки таблиц и кнопки ставят его посередине.
            let rest = high_now - frame_h - content;
            let middle = self[at].middle || self[at].sort == Sort::Cell && self[at].style.is(p::vertical_align, w::middle);
            let bottom = self[at].sort == Sort::Cell && self[at].style.is(p::vertical_align, w::bottom);
            if rest > 0.0 && (middle || bottom) {
                self.sink(at, if middle { rest / 2.0 } else { rest });
            }
        }
        let bx = &mut self[at];
        (bx.dirty, bx.space) = (false, space.into());
        if !bx.known.iter().any(|known| known.0.is(&space)) {
            bx.known = [(space.into(), (bx.w, bx.h)), bx.known[0]];
        }
    }
    /// Опустить содержимое коробки на столько точек от его обычного места.
    pub(super) fn sink(&mut self, at: At, depth: f32) {
        let step = depth - self[at].sink;
        if step == 0.0 {
            return;
        }
        for index in 0..self[at].kids.len() {
            let kid = self[at].kids[index];
            self[kid].y += step;
            self[kid].still.1 += step;
        }
        let bx = &mut self[at];
        bx.sink = depth;
        bx.first_base = bx.first_base.get().map(|base| base + step).into();
        bx.last_base = bx.last_base.get().map(|base| base + step).into();
        if let Some(inline) = &mut bx.inline {
            for line in &mut inline.lines {
                (line.y, line.base) = (line.y + step, line.base + step);
            }
            for frag in &mut inline.frags {
                frag.y += step;
            }
        }
    }

    // ───────── Размеры ─────────

    /// Вторая сторона по отношению сторон. `across` — известна ширина, нужна высота.
    pub(super) fn other_side(&self, at: At, value: f32, ratio: f32, across: bool) -> f32 {
        let bx = &self[at];
        let (own, other) = if across { (bx.frame_w(), bx.frame_h()) } else { (bx.frame_h(), bx.frame_w()) };
        let turn = |value: f32| if across { value / ratio } else { value * ratio };
        // Отношение из стиля при `border-box` — для всей коробки; у картинок — всегда для самой картинки.
        if bx.style.is(p::box_sizing, w::border_box) && bx.style.get(p::aspect_ratio).number().is_some() && bx.sort != Sort::Image {
            turn(value).max(other)
        } else {
            turn((value - own).max(0.0)) + other
        }
    }
    /// Ширина коробки вместе с рамкой.
    fn width_of(&mut self, at: At, space: &Space) -> f32 {
        if let Some(fixed) = space.fixed_w {
            return fixed;
        }
        let margins = self[at].margin[LEFT] + self[at].margin[RIGHT];
        let avail = (space.width - margins).max(0.0);
        let given = self.given(at, p::width, Some(space.width), true);
        let table = self[at].sort == Sort::Table;
        let wide = match given {
            Some(given) if table => given.max(self.measure(at).0),
            Some(given) => given,
            None => {
                let shrink = space.shrink || table;
                let tall = if shrink { space.fixed_h.or_else(|| self.given(at, p::height, space.height, false)) } else { None };
                match (tall, self.ratio(at)) {
                    (Some(tall), Some(ratio)) => self.other_side(at, tall, ratio, false),
                    _ if shrink => {
                        let (least, most) = self.measure(at);
                        most.min(avail.max(least))
                    }
                    _ => avail,
                }
            }
        };
        let (low, high) = self.limits(at, Some(space.width), true);
        wide.min(high).max(low)
    }
    /// Размер картинки: названное в стиле, её собственный размер и отношение сторон — вместе.
    fn image_size(&mut self, at: At, space: &Space) -> (f32, f32) {
        let natural = self[at].natural();
        let ratio = self.ratio(at);
        let (frame_w, frame_h) = (self[at].frame_w(), self[at].frame_h());
        // Места пока не знают (`measure`): тогда и доли от него ничего не значат.
        let room = space.width.is_finite().then_some(space.width);
        let wide = space.fixed_w.or_else(|| self.given(at, p::width, room, true));
        let tall = space.fixed_h.or_else(|| self.given(at, p::height, space.height, false));
        let (low_w, high_w) = self.limits(at, room, true);
        let (low_h, high_h) = self.limits(at, space.height, false);
        let fit_w = |value: f32| if space.fixed_w.is_some() { value } else { value.min(high_w).max(low_w) };
        let fit_h = |value: f32| if space.fixed_h.is_some() { value } else { value.min(high_h).max(low_h) };
        match (wide, tall) {
            (Some(wide), Some(tall)) => (fit_w(wide), fit_h(tall)),
            (Some(wide), None) => {
                let wide = fit_w(wide);
                let tall = ratio.map_or(natural.height.unwrap_or(150.0) + frame_h, |ratio| self.other_side(at, wide, ratio, true));
                (wide, fit_h(tall))
            }
            (None, Some(tall)) => {
                let tall = fit_h(tall);
                let wide = ratio.map_or(natural.width.unwrap_or(300.0) + frame_w, |ratio| self.other_side(at, tall, ratio, false));
                (fit_w(wide), tall)
            }
            (None, None) => {
                let margins = self[at].margin[LEFT] + self[at].margin[RIGHT];
                let wide = match (natural.width, natural.height, ratio) {
                    (Some(wide), ..) => wide + frame_w,
                    (None, Some(tall), Some(ratio)) => tall * ratio + frame_w,
                    (None, None, Some(_)) => room.map_or(0.0, |room| (room - margins).max(0.0)),
                    _ => 300.0 + frame_w,
                };
                let tall = match (natural.height, ratio) {
                    (Some(tall), _) if natural.width.is_some() || ratio.is_none() => tall + frame_h,
                    (_, Some(ratio)) => self.other_side(at, wide, ratio, true),
                    _ => 150.0 + frame_h,
                };
                let Some(ratio) = ratio else { return (fit_w(wide), fit_h(tall)) };
                // Урезали одну сторону — вторая уменьшается вместе с ней.
                let (mut w, mut h) = (wide, tall);
                if w > high_w {
                    (w, h) = (high_w, self.other_side(at, high_w, ratio, true).min(h));
                }
                if h > high_h {
                    (w, h) = (self.other_side(at, high_h, ratio, false).min(w), high_h);
                }
                if w < low_w {
                    (w, h) = (low_w, self.other_side(at, low_w, ratio, true).max(h).min(high_h));
                }
                if h < low_h {
                    (w, h) = (self.other_side(at, low_h, ratio, false).max(w).min(high_w), low_h);
                }
                (fit_w(w), fit_h(h))
            }
        }
    }
    /// Наименьшая и наибольшая полезная ширина коробки вместе с рамкой, но без отступов.
    pub(super) fn measure(&mut self, at: At) -> (f32, f32) {
        if let (least, Some(most)) = (self[at].range.1, self[at].range.0.get()) {
            return (least, most);
        }
        let kept = (self[at].margin, self[at].padding, self[at].border);
        self.edges(at, 0.0);
        let frame = self[at].frame_w();
        let keyword = matches!(self[at].style.get(p::width), Val::Word(w::min_content | w::max_content | w::fit_content));
        let given = if keyword { None } else { self.given(at, p::width, None, true) };
        let table = self[at].sort == Sort::Table;
        // Высота в процентах тоже решает: у картинки с `height: 100%` ширина выходит из высоты родителя, если та известна.
        let share = [p::height, p::max_height, p::min_height].iter().any(|prop| self[at].style.get(*prop).has_percent());
        let base = if share && at != self.root { self.height_in_style(self[at].up) } else { None };
        let mut range = match given {
            // При вычислении min-content у замещаемого элемента процентный
            // max-width зависит от ещё неизвестной ширины родителя. Даже при
            // width из HTML такая картинка может сжаться внутри inline-block.
            Some(given) if self[at].sort == Sort::Image && self[at].style.get(p::max_width).has_percent() => (frame, given),
            Some(given) if !table => (given, given),
            _ => {
                let (low, high) = match self[at].sort {
                    Sort::Image => {
                        let (w, _) = self.image_size(at, &Space { width: f32::INFINITY, height: base, shrink: true, ..Space::default() });
                        let bare = (w - frame).max(0.0);
                        // Картинка, чья ширина задана долей от родителя, может сжаться до нуля.
                        let soft = self[at].style.get(p::width).has_percent() || self[at].style.get(p::max_width).has_percent();
                        (if soft { 0.0 } else { bare }, if soft && self[at].natural().width.is_none() { 0.0 } else { bare })
                    }
                    Sort::Flex => self.flex_range(at),
                    Sort::Grid => self.grid_range(at),
                    Sort::Table => self.table_range(at),
                    _ if self[at].inline.is_some() => self.lines_range(at),
                    _ => self.stack_range(at),
                };
                let (mut low, mut high) = (low + frame, high.max(low) + frame);
                if let (Some(tall), Some(ratio)) = (self.given(at, p::height, base, false), self.ratio(at)) {
                    let wide = self.other_side(at, tall, ratio, false);
                    (low, high) = (wide, wide);
                }
                if let Some(given) = given {
                    (low, high) = (given.max(low), given.max(low));
                }
                match self[at].style.word(p::width) {
                    w::min_content => high = low,
                    w::max_content => low = high,
                    _ => {}
                }
                (low, high)
            }
        };
        // Предел может ссылаться на саму ширину (`min-width: min-content`): тогда ответ — то, что уже намерено.
        self[at].range = (Some(range.1).into(), range.0);
        let (low, high) = self.limits(at, None, true);
        range = (range.0.min(high).max(low), range.1.min(high).max(low));
        (self[at].margin, self[at].padding, self[at].border) = kept;
        if base.is_none() {
            self[at].range = (Some(range.1).into(), range.0);
        } else {
            self[at].range.0 = Maybe::NONE; // высота родителя может смениться, а эта коробка о том не узнает: каждый раз мерим заново
        }
        range
    }
    /// Высота содержимого, если она названа в стиле: своя или долей от такой же у родителя. Нужна там, где раскладки ещё не было.
    fn height_in_style(&mut self, at: At) -> Option<f32> {
        let base = if !self[at].style.get(p::height).has_percent() {
            None
        } else if at == self.root {
            return None;
        } else {
            Some(self.height_in_style(self[at].up)?)
        };
        let (low, high) = self.limits(at, base, false);
        let tall = self.given(at, p::height, base, false)?.min(high).max(low);
        Some((tall - self[at].frame_h()).max(0.0))
    }
    /// То же вместе с отступами.
    pub(super) fn measure_outer(&mut self, at: At) -> (f32, f32) {
        let style = self[at].style.clone();
        let margins: f32 = [LEFT, RIGHT].iter().map(|side| style.length(props::MARGIN[*side], 0.0).unwrap_or(0.0)).sum();
        let (low, high) = self.measure(at);
        ((low + margins).max(0.0), (high + margins).max(0.0))
    }
    pub(super) fn stack_range(&mut self, at: At) -> (f32, f32) {
        let (mut low, mut high, mut floats) = (0.0f32, 0.0f32, 0.0f32);
        for index in 0..self[at].kids.len() {
            let kid = self[at].kids[index];
            if self[kid].role == Role::Away {
                continue;
            }
            let (least, most) = self.measure_outer(kid);
            low = low.max(least);
            if self[kid].role == Role::Float {
                floats += most;
                high = high.max(floats);
            } else {
                if !self[kid].style.is(p::clear, w::none) {
                    floats = 0.0;
                }
                high = high.max(most);
            }
        }
        (low, high)
    }

    // ───────── Столбик ─────────

    /// Верхние отступы, которые сольются в один: свой и первых детей.
    fn lead(&mut self, at: At, width: f32) -> Strut {
        let style = self[at].style.clone();
        let own = Strut::of(style.length(p::margin_top, width).unwrap_or(0.0));
        if self.is_apart(at) || self[at].inline.is_some() || self.has_edge(at, TOP, width) {
            return own;
        }
        let mut lead = own;
        for index in 0..self[at].kids.len() {
            let kid = self[at].kids[index];
            if self[kid].role != Role::Flow {
                continue;
            }
            if !self[kid].style.is(p::clear, w::none) {
                return lead;
            }
            lead = lead.join(self.lead(kid, width));
            if !self.is_through(kid, width) {
                return lead;
            }
        }
        if self.is_through(at, width) { lead.join(Strut::of(style.length(p::margin_bottom, width).unwrap_or(0.0))) } else { lead }
    }
    fn has_edge(&self, at: At, side: usize, width: f32) -> bool {
        let style = &self[at].style;
        style.border(side) > 0.0 || style.length(props::PADDING[side], width).unwrap_or(0.0) > 0.0
    }
    /// Пустая коробка, сквозь которую отступы соседей видят друг друга.
    fn is_through(&self, at: At, width: f32) -> bool {
        let bx = &self[at];
        let style = &bx.style;
        !self.is_apart(at)
            && bx.inline.is_none()
            && !self.has_edge(at, TOP, width)
            && !self.has_edge(at, BOTTOM, width)
            && (style.is(p::height, w::auto) || style.length(p::height, 0.0) == Some(0.0) || style.get(p::height).has_percent())
            && style.length(p::min_height, 0.0).unwrap_or(0.0) == 0.0
            && style.get(p::aspect_ratio).number().is_none()
            && bx.kids.iter().all(|kid| self[*kid].role != Role::Flow || self.is_through(*kid, width))
    }
    /// Разложить детей столбиком. Ответ — высота содержимого.
    fn stack(&mut self, at: At, inside: Inside, flow: &mut Flow, apart: bool) -> f32 {
        if self[at].inline.is_some() {
            let high = self.lines(at, inside.w, inside.base, flow);
            return self.around_floats(at, high, flow, apart);
        }
        let (left, top) = (self[at].inner_x(), self[at].inner_y());
        let space = Space { width: inside.w, height: inside.base, ..Space::default() };
        let mut y = 0.0f32;
        let mut strut = Strut::default();
        // Отступы первых детей уже учёл родитель: они слились с отступом этой коробки.
        let mut consumed = !apart && !self.has_edge(at, TOP, inside.w);
        let mut last = 0;
        for index in 0..self[at].kids.len() {
            let kid = self[at].kids[index];
            let before = if consumed { 0.0 } else { strut.value() };
            match self[kid].role {
                Role::Away => {
                    self[kid].still = (left, top + y + before);
                    continue;
                }
                Role::Float => {
                    self.edges(kid, inside.w);
                    self.layout(kid, Space { shrink: true, ..space });
                    self.put_float(at, kid, y + before, inside.w, flow);
                    continue;
                }
                _ => {}
            }
            let lead = self.lead(kid, inside.w);
            let through = self.is_through(kid, inside.w);
            let side = self[kid].style.word(p::clear);
            // Пустая коробка стоит сразу под своим верхним отступом; нижний достанется тем, кто за ней.
            let above = if through { Strut::of(self[kid].style.length(p::margin_top, inside.w).unwrap_or(0.0)) } else { lead };
            let mut place = y + if consumed { 0.0 } else { strut.join(above).value() };
            if side != w::none {
                let clear = flow.clear(side);
                if clear > place {
                    // Коробка опускается под плавающие: отступы над ней больше ни с чем не сливаются.
                    place = clear;
                    consumed = false;
                }
            }
            self.edges(kid, inside.w);
            let wide = self[kid].style.clone();
            let auto = |side: usize| wide.is(props::MARGIN[side], w::auto);
            if self.is_apart(kid) && !flow.is_calm() {
                place = self.beside(kid, place, inside, flow);
            } else {
                let x = self[kid].margin[LEFT];
                let back = (flow.x, flow.y);
                (flow.x, flow.y) = (flow.x + x, flow.y + place);
                let shifted = auto(LEFT) || wide.is(p::justify_self, w::center);
                if shifted {
                    // Место по середине зависит от ширины, а от него — обтекание: ширина нужна заранее.
                    let known = self.width_of(kid, &space);
                    flow.x = back.0 + self.margin_left(at, kid, known, inside.w);
                }
                self.layout_in(kid, space, flow);
                (flow.x, flow.y) = back;
                let x = self.margin_left(at, kid, self[kid].w, inside.w);
                self[kid].x = left + x;
            }
            self[kid].y = top + place;
            if self[kid].leaks {
                self[at].leaks = true;
            }
            if through && self[kid].h == 0.0 {
                if !consumed {
                    strut = strut.join(lead);
                }
                continue;
            }
            y = place + self[kid].h;
            strut = self[kid].tail;
            consumed = false;
            last = kid;
            if let (Some(base), None) = (self[kid].first_base.get(), self[at].first_base.get()) {
                self[at].first_base = Some(self[kid].y + base).into();
            }
            if let Some(base) = self[kid].last_base.get() {
                self[at].last_base = Some(self[kid].y + base).into();
            }
        }
        if consumed {
            return self.around_floats(at, 0.0, flow, apart);
        }
        // Нижний отступ последнего ребёнка выходит наружу, если его ничто не держит.
        let open = !apart && !self.has_edge(at, BOTTOM, inside.w) && inside.h.is_none() && y >= inside.low && last != 0;
        if open {
            self[at].tail = self[at].tail.join(strut);
        } else {
            y = (y + strut.value()).max(0.0);
        }
        self.around_floats(at, y, flow, apart)
    }
    /// Плавающие коробки: своему потоку они прибавляют высоту, из чужого торчат наружу.
    fn around_floats(&mut self, at: At, high: f32, flow: &Flow, apart: bool) -> f32 {
        if apart {
            return high.max(flow.lowest());
        }
        let floats = self[at].kids.iter().any(|kid| self[*kid].role == Role::Float);
        self[at].leaks |= floats;
        high
    }
    /// Отступ слева у коробки, которая может стоять посередине.
    fn margin_left(&mut self, at: At, kid: At, wide: f32, width: f32) -> f32 {
        let style = self[kid].style.clone();
        let (left, right) = (style.is(p::margin_left, w::auto), style.is(p::margin_right, w::auto));
        // Отступы берём из стиля: в самой коробке уже может стоять ответ прошлого раза.
        let own = [LEFT, RIGHT].map(|side| style.length(props::MARGIN[side], width).unwrap_or(0.0));
        let rest = (width - wide - own[0] - own[1]).max(0.0);
        let (left, right) = match (left, right) {
            (true, true) => (rest / 2.0, rest / 2.0),
            (true, false) => (rest, own[1]),
            (false, true) => (own[0], rest),
            // Старое `<center>` ставит посередине и коробки, а не только строки.
            _ if self[at].style.is(p::text_align, w::webkit_center) => (own[0] + rest / 2.0, own[1]),
            _ if self[at].style.is(p::text_align, w::webkit_right) => (own[0] + rest, own[1]),
            _ => (own[0], own[1]),
        };
        (self[kid].margin[LEFT], self[kid].margin[RIGHT]) = (left, right);
        left
    }
    /// Коробка со своим потоком встаёт рядом с плавающими, а не под них, если помещается.
    fn beside(&mut self, kid: At, place: f32, inside: Inside, flow: &Flow) -> f32 {
        let up = self[kid].up;
        let left = self[up].inner_x();
        let mut y = place;
        loop {
            let (from, to) = flow.room(y, 1.0, inside.w);
            let whole = to - from >= inside.w - 0.02;
            // Проценты считаются от всей ширины, а без названной ширины коробка занимает оставшееся.
            let auto = self[kid].style.is(p::width, w::auto) && self[kid].sort != Sort::Table;
            let margins = self[kid].margin[LEFT] + self[kid].margin[RIGHT];
            let space = Space { width: inside.w, height: inside.base, fixed_w: if auto && !whole { Some((to - from - margins).max(self.measure(kid).0)) } else { None }, ..Space::default() };
            self.layout(kid, space);
            let fits = |layout: &Layout| {
                let (from, to) = flow.room(y, layout[kid].h, inside.w);
                to - from + 0.02 >= layout[kid].outer_w()
            };
            if whole || fits(self) || flow.next(y).is_none() {
                let (from, to) = flow.room(y, self[kid].h, inside.w);
                let wide = self[kid].w;
                let x = self.margin_left(up, kid, wide, to - from);
                self[kid].x = left + from + x;
                return y;
            }
            y = flow.next(y).unwrap_or(y + 1.0);
        }
    }
    /// Поставить плавающую коробку на её место.
    pub(super) fn put_float(&mut self, at: At, float: At, y: f32, width: f32, flow: &mut Flow) {
        let style = self[float].style.clone();
        let y = y.max(flow.clear(style.word(p::clear)));
        let left = matches!(style.word(p::float), w::left | w::inline_start);
        let size = (self[float].outer_w(), self[float].outer_h());
        let (x, y) = flow.put(left, size, y, width);
        let (inner_x, inner_y) = (self[at].inner_x(), self[at].inner_y());
        let bx = &mut self[float];
        (bx.x, bx.y) = (inner_x + x + bx.margin[LEFT], inner_y + y + bx.margin[TOP]);
    }
}
