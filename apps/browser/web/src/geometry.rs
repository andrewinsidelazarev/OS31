//! Где что стоит на странице — ответы скриптам.
//!
//! Спросить размер может программа в любую минуту, в том числе сразу после того, как сама же всё поменяла. Поэтому каждый вопрос
//! начинается с `fresh`: если что-то изменилось, стили и раскладка сначала приводятся в порядок.
use crate::{
    css::{props::p, word::w},
    dom::{Dom, Id, Kind},
    layout::{BOTTOM, Bx, LEFT, RIGHT, TOP, place},
    names::n,
    world::*,
};
use alloc::{string::String, vec::Vec};

impl World {
    /// Привести стили и раскладку в порядок.
    pub fn fresh(&mut self) {
        // Раскладка берёт память сразу под все новые элементы. Не поместятся — не начинать: страницу закроют, а программа останется жива.
        let new = self.dom.nodes.len().saturating_sub(self.laid);
        let mut after_styles = 0;
        if new > 256 && (self.system.room)() < js::LAST + new * 3 * size_of::<Bx>() {
            self.save_memory();
            // При тесноте считаем по типам, включая ещё не присоединённые узлы.
            // Комментарии и фрагменты не рисуются. На текст оставляем коробку,
            // на элемент ещё одну для стиля, детей и служебной раскладки.
            let (mut elements, mut text) = (0, 0);
            for at in self.laid..self.dom.nodes.len() {
                match self.dom.nodes[at].kind {
                    Kind::Element => elements += 1,
                    Kind::Text => text += 1,
                    _ => {}
                }
            }
            let need = js::LAST + (elements * 2 + text) * size_of::<Bx>();
            self.too_big |= (self.system.room)() < need;
            after_styles = js::LAST + (elements + text / 2) * size_of::<Bx>();
        }
        if self.too_big {
            return;
        }
        self.refresh_styles();
        // Сложные стили могли взять больше ожидаемого. Последний резерв
        // оставляем под коробки и текст до начала неделимой пересборки.
        if after_styles != 0 && (self.system.room)() < after_styles {
            self.styles.save_memory();
            self.too_big |= (self.system.room)() < after_styles;
        }
        self.too_big |= self.styles.short;
        if self.too_big {
            return;
        }
        // Если не хватило памяти на стили, после остановки JS ещё раз
        // проверим резерв под все узлы, для которых не созданы коробки.
        self.laid = self.dom.nodes.len();
        (self.layout.quirks, self.layout.loose) = (self.dom.quirks, self.dom.loose);
        let moved = self.layout.update(&mut self.dom, self.view, &self.pictures);
        let worn = core::mem::take(&mut self.styles.worn);
        let look = !worn.is_empty();
        for id in worn {
            self.layout.wear(&self.dom, id);
        }
        if moved {
            let room = self.layout.scroll_room(self.layout.root);
            let now = self.layout.scroll;
            self.layout.scroll = (now.0.min(room.0).max(0.0), now.1.min(room.1).max(0.0));
            self.look = true;
        }
        self.redraw |= moved || look;
    }
    /// Прямоугольник элемента на экране; `None` — его не видно вовсе.
    pub fn screen_rect(&mut self, id: Id) -> Option<[f32; 4]> {
        self.fresh();
        self.rect_now(id)
    }
    /// То же, если раскладка точно свежая.
    pub fn rect_now(&self, id: Id) -> Option<[f32; 4]> {
        self.layout.rects(&self.dom, id).into_iter().reduce(|a, b| {
            let (x, y) = (a[0].min(b[0]), a[1].min(b[1]));
            [x, y, (a[0] + a[2]).max(b[0] + b[2]) - x, (a[1] + a[3]).max(b[1] + b[3]) - y]
        })
    }
    pub fn screen_rects(&mut self, id: Id) -> Vec<[f32; 4]> {
        self.fresh();
        self.layout.rects(&self.dom, id)
    }
    pub fn used_sizes(&mut self, id: Id) -> Option<Sizes> {
        self.fresh();
        let at = self.dom[id].layout;
        if at == 0 {
            return None;
        }
        let bx = &self.layout[at];
        let border = bx.style.is(p::box_sizing, w::border_box);
        let (width, height) = if border { (bx.w, bx.h) } else { (bx.w - bx.frame_w(), bx.h - bx.frame_h()) };
        Some(Sizes { width, height, margin: bx.margin, padding: bx.padding })
    }
    pub fn measure(&mut self, id: Id, which: Measure) -> f32 {
        self.fresh();
        let at = self.dom[id].layout;
        let html = self.dom.html();
        if at == 0 {
            // У элемента строки внутренних размеров нет, внешние — вокруг всех его кусков.
            let Some(rect) = self.rect_now(id) else { return 0.0 };
            return match which {
                Measure::OffsetWidth => rect[2],
                Measure::OffsetHeight => rect[3],
                Measure::OffsetLeft => rect[0] - self.offset_base(id).0,
                Measure::OffsetTop => rect[1] - self.offset_base(id).1,
                _ => 0.0,
            };
        }
        let bx = &self.layout[at];
        let inner = (bx.w - bx.border[LEFT] - bx.border[RIGHT], bx.h - bx.border[TOP] - bx.border[BOTTOM]);
        let page = id == html || self.dom.quirks && id == self.dom.body();
        let view = (self.view.width, self.view.height);
        match which {
            Measure::ClientWidth => if page { view.0 } else { inner.0 },
            Measure::ClientHeight => if page { view.1 } else { inner.1 },
            Measure::ClientLeft => bx.border[LEFT],
            Measure::ClientTop => bx.border[TOP],
            Measure::ScrollWidth => if page { view.0 + self.layout.scroll_room(self.layout.root).0 } else { inner.0 + self.layout.scroll_room(at).0 },
            Measure::ScrollHeight => if page { view.1 + self.layout.scroll_room(self.layout.root).1 } else { inner.1 + self.layout.scroll_room(at).1 },
            Measure::OffsetWidth => bx.w,
            Measure::OffsetHeight => bx.h,
            Measure::OffsetLeft | Measure::OffsetTop => {
                let Some(rect) = self.rect_now(id) else { return 0.0 };
                let base = self.offset_base(id);
                if which == Measure::OffsetLeft { rect[0] - base.0 } else { rect[1] - base.1 }
            }
        }
    }
    /// Угол, от которого считаются `offsetLeft` и `offsetTop`.
    fn offset_base(&self, id: Id) -> (f32, f32) {
        let up = self.parent_for_offset(id);
        let scroll = self.layout.scroll;
        if up == 0 || up == self.dom.body() && self.dom[up].style.as_ref().is_none_or(|style| style.is(p::position, w::r#static)) {
            return (-scroll.0, -scroll.1);
        }
        let border = self.layout[self.dom[up].layout].border;
        self.rect_now(up).map_or((0.0, 0.0), |rect| (rect[0] + border[LEFT], rect[1] + border[TOP]))
    }
    fn parent_for_offset(&self, id: Id) -> Id {
        let body = self.dom.body();
        if id == body || id == self.dom.html() || self.dom[id].style.as_ref().is_none_or(|style| style.is(p::position, w::fixed)) {
            return 0;
        }
        let mut up = self.dom[id].parent;
        while up != 0 && self.dom[up].is_element() {
            let node = &self.dom[up];
            let placed = node.style.as_ref().is_some_and(|style| !style.is(p::position, w::r#static) || place::is_turned(style));
            if placed || up == body || node.is(n::td) || node.is(n::th) || node.is(n::table) {
                return up;
            }
            up = node.parent;
        }
        0
    }
    pub fn offset_parent(&mut self, id: Id) -> Id {
        self.fresh();
        if self.rect_now(id).is_none() { 0 } else { self.parent_for_offset(id) }
    }

    // ───────── Прокрутка ─────────

    fn is_page(&self, id: Id) -> bool {
        id == self.dom.html() || self.dom.quirks && id == self.dom.body()
    }
    pub fn scroll_of(&self, id: Id) -> (f32, f32) {
        if self.is_page(id) { self.layout.scroll } else { place::scroll_of(&self.dom, id) }
    }
    /// Прокрутить содержимое элемента. Ответ — сдвинулось ли оно.
    pub fn scroll_to(&mut self, id: Id, x: f32, y: f32) -> bool {
        self.fresh();
        let page = self.is_page(id);
        let at = if page { self.layout.root } else { self.dom[id].layout };
        if at == 0 || !page && !self.layout[at].scrolls() {
            return false;
        }
        let room = self.layout.scroll_room(at);
        let to = (crate::float::round(x.min(room.0).max(0.0)), crate::float::round(y.min(room.1).max(0.0)));
        if to == self.scroll_of(id) {
            return false;
        }
        let slide = page && self.scroll_surface && self.layout.scroll.0 == to.0;
        if page {
            self.layout.scroll = to;
            self.bar_until = self.now() + crate::input::BAR_STAYS;
        } else {
            self.dom.extra(id).scroll = to;
        }
        self.look = true;
        self.redraw |= !slide;
        let target = if page { crate::dom::DOCUMENT } else { id };
        if !self.tasks.iter().any(|task| matches!(task, Task::Fire(id, "scroll") if *id == target)) {
            self.tasks.push_back(Task::Fire(target, "scroll"));
        }
        true
    }
    /// Прокрутить всё, внутри чего стоит элемент, чтобы его стало видно.
    pub fn show(&mut self, id: Id, block: &str) {
        let Some(mut rect) = self.screen_rect(id) else { return };
        let margin = self.dom[id].style.as_ref().map_or(0.0, |style| style.length(p::scroll_margin_top, 0.0).unwrap_or(0.0));
        rect[1] -= margin;
        rect[3] += margin;
        let html = self.dom.html();
        let mut up = self.dom.parent_or_host(id);
        while up != 0 {
            let at = self.dom[up].layout;
            let page = up == html;
            if at != 0 && (page || self.layout[at].scrolls() && !self.is_page(up)) {
                let area = if page {
                    [0.0, 0.0, self.view.width, self.view.height]
                } else {
                    let border = self.layout[at].border;
                    let outer = self.rect_now(up).unwrap_or_default();
                    [outer[0] + border[LEFT], outer[1] + border[TOP], outer[2] - border[LEFT] - border[RIGHT], outer[3] - border[TOP] - border[BOTTOM]]
                };
                let near = |from: f32, size: f32, area: f32, room: f32| {
                    let (before, after) = (from - area, from + size - area - room);
                    if before < 0.0 && after < 0.0 || before > 0.0 && after > 0.0 && size > room { before } else if before < 0.0 { before } else if after > 0.0 { after.min(before) } else { 0.0 }
                };
                let step_y = match block {
                    "start" => rect[1] - area[1],
                    "center" => rect[1] + rect[3] / 2.0 - area[1] - area[3] / 2.0,
                    "end" => rect[1] + rect[3] - area[1] - area[3],
                    _ => near(rect[1], rect[3], area[1], area[3]),
                };
                let step_x = near(rect[0], rect[2], area[0], area[2]);
                let now = self.scroll_of(up);
                self.scroll_to(up, now.0 + step_x, now.1 + step_y);
                let done = self.scroll_of(up);
                rect[0] -= done.0 - now.0;
                rect[1] -= done.1 - now.1;
            }
            up = self.dom.parent_or_host(up);
        }
    }

    // ───────── Текст ─────────

    /// Текст, как его видно: без спрятанного, с переводами строк между абзацами.
    pub fn shown_text(&mut self, id: Id) -> String {
        self.fresh();
        if !self.dom[id].connected() || self.dom[id].style.as_ref().is_none_or(|style| style.is(p::display, w::none)) {
            return self.dom.text_of(id);
        }
        let mut text = String::new();
        self.gather_text(id, &mut text);
        text.trim_matches([' ', '\n']).into()
    }
    fn gather_text(&self, id: Id, out: &mut String) {
        for child in crate::layout::build::flat_children(&self.dom, id) {
            let node = &self.dom[child];
            if node.kind == Kind::Text {
                let keep = self.dom[id].style.as_ref().is_some_and(|style| matches!(style.word(p::white_space), w::pre | w::pre_wrap | w::break_spaces));
                if self.dom[id].style.as_ref().is_some_and(|style| !style.is(p::visibility, w::visible)) {
                    continue;
                }
                for letter in node.text.chars() {
                    let blank = matches!(letter, ' ' | '\n' | '\t' | '\r' | '\x0C');
                    if !blank || keep {
                        out.push(letter);
                    } else if !out.is_empty() && !out.ends_with([' ', '\n', '\t']) {
                        out.push(' ');
                    }
                }
                continue;
            }
            let Some(style) = node.style.as_ref().filter(|style| node.is_element() && !style.is(p::display, w::none)) else { continue };
            if node.is(n::br) {
                while out.ends_with(' ') {
                    out.pop();
                }
                out.push('\n');
                continue;
            }
            let shown = style.word(p::display);
            let lines = match shown {
                w::block | w::flex | w::grid | w::list_item | w::table | w::table_caption | w::flow_root | w::table_row => if node.is(n::p) { 2 } else { 1 },
                _ => 0,
            };
            let edge = |out: &mut String| {
                while lines > 0 && out.ends_with(' ') {
                    out.pop();
                }
                while lines > 0 && !out.is_empty() && !out.ends_with(if lines == 2 { "\n\n" } else { "\n" }) {
                    out.push('\n');
                }
            };
            edge(out);
            self.gather_text(child, out);
            edge(out);
            if shown == w::table_cell && self.dom[child].next != 0 {
                out.push('\t');
            }
        }
    }
    /// Размер картинки, как она показана.
    pub fn shown_size(&mut self, id: Id) -> (f32, f32) {
        self.fresh();
        let at = self.dom[id].layout;
        if at == 0 {
            return self.picture_size(id);
        }
        let bx = &self.layout[at];
        (bx.w - bx.frame_w(), bx.h - bx.frame_h())
    }

    // ───────── Мышь ─────────

    /// Что лежит под точкой экрана: самое верхнее.
    pub fn hit(&mut self, x: f32, y: f32) -> Id {
        self.fresh();
        self.find_under(x, y)
    }
    /// Поставить курсор в поле туда, куда щёлкнули.
    pub fn place_caret(&mut self, id: Id, x: f32, y: f32) {
        self.fresh();
        let (at, text) = (self.dom[id].layout, crate::css::select::field_value(&self.dom, id));
        if at == 0 {
            return;
        }
        let place = self.field_letter(id, at, &text, x, y);
        self.dom.extra(id).caret = (place, place);
        self.redraw = true;
    }
    /// Растянуть выделение в поле до точки экрана.
    pub fn stretch_caret(&mut self, id: Id, x: f32, y: f32) {
        self.fresh();
        let (at, text) = (self.dom[id].layout, crate::css::select::field_value(&self.dom, id));
        if at != 0 {
            let place = self.field_letter(id, at, &text, x, y);
            self.dom.extra(id).caret.1 = place;
            self.redraw = true;
        }
    }
    /// Прокрутить поле ввода так, чтобы курсор был на виду.
    pub fn show_caret(&mut self, id: Id) {
        self.fresh();
        let at = self.dom[id].layout;
        if at == 0 {
            return;
        }
        let text = crate::css::select::field_value(&self.dom, id);
        let bx = &self.layout[at];
        let style = bx.style.clone();
        let (wide, tall) = (bx.w - bx.frame_w(), bx.h - bx.frame_h());
        let area = self.dom[id].is(n::textarea);
        let secret = self.dom[id].attr(n::r#type).is_some_and(|kind| kind.eq_ignore_ascii_case("password"));
        let caret = self.dom.extra(id).caret.1 as usize;
        let mut units = 0;
        let offset = text.char_indices().find(|(_, letter)| {
            units += letter.len_utf16();
            units > caret
        });
        let offset = offset.map_or(text.len(), |(at, _)| at);
        let fonts = &mut self.layout.fonts;
        let font = fonts.of(&style);
        let high = style.line_height().unwrap_or(fonts.list[font as usize].line);
        let lines = crate::layout::inline::field_lines(fonts, font, &text, if area { wide } else { f32::MAX }, secret);
        let row = lines.iter().rposition(|line| line.0 <= offset).unwrap_or(0);
        let from = lines.get(row).map_or(0, |line| line.0);
        let hidden: String = if secret { text[from..offset].chars().map(|_| '•').collect() } else { text[from..offset].into() };
        let x = fonts.width(font, &hidden);
        let y = row as f32 * high;
        let scroll = &mut self.dom.extra(id).scroll;
        let old = *scroll;
        if !area {
            scroll.0 = scroll.0.min((x - 20.0).max(0.0)).max(x + 2.0 - wide).max(0.0);
        } else {
            scroll.1 = scroll.1.min(y).max(y + high - tall).max(0.0);
        }
        self.redraw |= old != *scroll;
    }
    /// Буква поля ввода под точкой экрана.
    fn field_letter(&mut self, id: Id, at: u32, text: &str, x: f32, y: f32) -> u32 {
        let Some(rect) = self.rect_now(id) else { return 0 };
        let bx = &self.layout[at];
        let style = bx.style.clone();
        let scroll = place::scroll_of(&self.dom, id);
        let (x, y) = (x - rect[0] - bx.inner_x() + scroll.0, y - rect[1] - bx.inner_y() + scroll.1);
        let wide = bx.w - bx.frame_w();
        let area = self.dom[id].is(n::textarea);
        let secret = self.dom[id].attr(n::r#type).is_some_and(|kind| kind.eq_ignore_ascii_case("password"));
        let font = self.layout.fonts.of(&style);
        let lines = crate::layout::inline::field_lines(&mut self.layout.fonts, font, text, if area { wide } else { f32::MAX }, secret);
        let high = style.line_height().unwrap_or(self.layout.fonts.list[font as usize].line);
        let row = if area { (y / high).max(0.0) as usize } else { 0 };
        let Some((from, to)) = lines.get(row).copied().or(lines.last().copied()) else { return 0 };
        let mut place = 0.0;
        let units = |text: &str| text.encode_utf16().count() as u32;
        for (offset, letter) in text[from..to].char_indices() {
            let step = self.layout.fonts.letter(font, if secret { '•' } else { letter });
            if x < place + step / 2.0 {
                return units(&text[..from + offset]);
            }
            place += step;
        }
        units(&text[..to])
    }
}
/// Узел, на чью строку или коробку указывает кусок раскладки.
pub fn is_shown(dom: &Dom, id: Id) -> bool {
    dom[id].style.as_ref().is_some_and(|style| style.is(p::visibility, w::visible))
}
