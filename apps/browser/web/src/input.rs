//! Мышь, колесо, клавиши: как страница узнаёт, что делает человек.
//!
//! Программа браузера получает события от системы и передаёт их сюда. Дальше порядок такой: сначала о событии узнают скрипты
//! страницы, и они могут сказать «я сам» (`preventDefault`). Если промолчали, браузер делает обычное: прокручивает, ставит курсор,
//! открывает ссылку.
use crate::{
    bind::{self, window},
    css::{props::p, sheet::View, word::w},
    dom::Id,
    layout::{BOTTOM, LEFT, RIGHT, TOP, place::scroll_of},
    names::n,
    page::{Page, after},
    url::Url,
    world::World,
};
use alloc::{string::String, vec::Vec};
use js::value::Value;

/// Каким должен быть указатель мыши.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Shape {
    #[default]
    Arrow,
    Hand,
    Text,
    Busy,
}
/// Полоса прокрутки, за которую держатся.
#[derive(Clone, Copy)]
struct Grip {
    node: Id,
    across: bool,
    /// Где была мышь и прокрутка, когда за полосу взялись.
    from: f32,
    start: f32,
    /// На сколько точек едет содержимое за одну точку мыши.
    scale: f32,
}
/// Что известно о мыши.
#[derive(Clone, Copy, Default)]
pub struct Mouse {
    pub at: (f32, f32),
    /// Мышь на странице.
    pub inside: bool,
    grip: Option<Grip>,
    /// Поле, в котором выделяют текст.
    field: Id,
    /// Содержимое уехало из-под мыши: когда пора заново узнать, что под ней.
    late: f64,
}
/// Ширина места у края, в котором мышь ловит полосу прокрутки: у блока и у самой страницы.
const EDGE: f32 = 11.0;
const PAGE_EDGE: f32 = 16.0;
/// Полоса страницы показывается, когда мышь ближе к краю, чем столько точек, и потом стоит ещё столько миллисекунд.
const BAR_NEAR: f32 = 20.0;
pub const BAR_STAYS: f64 = 700.0;
/// Ползунок страницы: где начинается, какой длины и сколько точек страницы в одной точке его хода.
pub struct Thumb {
    pub from: f32,
    pub long: f32,
    scale: f32,
}
impl Thumb {
    /// `high` — высота окна, `room` — на сколько страницу можно прокрутить, `scroll` — на сколько уже прокрутили.
    pub fn new(high: f32, room: f32, scroll: f32) -> Thumb {
        let track = (high - 16.0).max(1.0);
        let long = (track * high / (high + room)).max(32.0).min(track);
        let scale = (room / (track - long).max(1.0)).max(0.1);
        Thumb { from: 8.0 + scroll / scale, long, scale }
    }
}
/// Геометрия системной полосы. Окно и страница переводят движения мыши
/// в абсолютную координату по одной формуле, в том числе при занятом JS.
#[derive(Clone, Copy)]
pub struct PageBar {
    width: f32, height: f32, limit: f32, scroll: f32,
    colors: crate::css::sheet::Bar,
    held: Option<(f32, f32, f32)>,
}
impl PageBar {
    /// SCREEN_PAN. Для каждого шага передаём геометрию обеих позиций
    /// из того же расчёта, что и при захвате, и цвета текущей темы.
    pub fn rail(self, old: i32, new: i32) -> [u16;5] {
        let bar = |y:i32| Thumb::new(self.height,self.limit,(y as f32).clamp(0.0,self.limit));
        let pixel = |x:f32| crate::float::round(x) as u16;
        let rgb = |color:u32| {
            let [r,g,b,_]=color.to_le_bytes();
            (r as u16>>3)<<11 | (g as u16>>2)<<5 | b as u16>>3
        };
        let thumb = bar(new);
        let ink = if self.held.is_some() {self.colors.drag} else {self.colors.thumb};
        [pixel(bar(old).from),pixel(thumb.from),pixel(thumb.long),rgb(self.colors.track),rgb(ink)]
    }

    pub fn hit(&self, x: f32, y: f32) -> bool {
        x >= self.width - PAGE_EDGE && x < self.width && y >= 0.0 && y < self.height
    }
    /// Перед захватом мыши окно могло уже показать шаги клавиатуры.
    pub fn shown(&mut self, scroll: i32) {
        if self.held.is_none() { self.scroll = (scroll as f32).clamp(0.0,self.limit) }
    }
    pub fn grab(&mut self, x: f32, y: f32) -> Option<i32> {
        if !self.hit(x,y) { return None }
        let thumb = Thumb::new(self.height,self.limit,self.scroll);
        let start = if y >= thumb.from && y < thumb.from + thumb.long { self.scroll }
            else { crate::float::round(((y - thumb.long * 0.5 - 8.0) * thumb.scale).clamp(0.0,self.limit)) };
        self.held = Some((y,start,thumb.scale));
        Some(start as i32)
    }
    pub fn drag(&mut self, y: f32, release: bool) -> Option<i32> {
        let (from,start,scale) = self.held?;
        self.scroll = crate::float::round((start + (y-from)*scale).clamp(0.0,self.limit));
        if release { self.held = None }
        Some(self.scroll as i32)
    }
}
/// Сколько точек проезжает страница за нажатие стрелки.
const STEP: f32 = 40.0;

/// Одинаковое расстояние у окна и у DOM. Home и End требуют полной геометрии.
pub fn vertical_step(name: &str, bits: i32, high: f32) -> Option<f32> {
    if bits & 13 != 0 { return None }
    let page = (high * 0.875).max(STEP);
    Some(match name {
        "ArrowUp" => -STEP,
        "ArrowDown" => STEP,
        "PageUp" => -page,
        "PageDown" => page,
        " " => if bits & 2 != 0 { -page } else { page },
        _ => return None,
    })
}
/// События, ради которых стоит звать скрипт при каждом движении мыши.
const MOVES: [&str; 12] =
    ["mousemove", "mouseover", "mouseout", "mouseenter", "mouseleave", "pointermove", "pointerover", "pointerout", "pointerenter", "pointerleave", "dragstart", "pointerrawupdate"];

impl World {
    /// Поменялось, на ком мышь или фокус: стили тех, кого это касается, устарели.
    pub fn restyle_mood(&mut self, old: Id, new: Id) {
        for (from, other) in [(old, new), (new, old)] {
            let mut id = from;
            while id != 0 {
                if !self.dom[id].connected() {
                    break;
                }
                // Общие предки ничего не заметили.
                let mut up = other;
                while up != 0 && up != id {
                    up = self.dom.parent_or_host(up);
                }
                let next = self.dom.parent_or_host(id);
                if (up == 0 || id == from) && let Some(beside) = self.styles.moody(&self.dom, id) {
                    self.dom.restyle(if beside && next != 0 { next } else { id });
                }
                id = next;
            }
        }
    }
    fn set_hover(&mut self, id: Id) {
        let old = core::mem::replace(&mut self.live.hover, id);
        if old != id {
            self.restyle_mood(old, id);
        }
    }
    fn set_active(&mut self, id: Id) {
        let old = core::mem::replace(&mut self.live.active, id);
        if old != id {
            self.restyle_mood(old, id);
        }
    }
    /// Ближайший элемент, который может сдвинуться в эту сторону; страница — это `<html>`.
    fn scrollable(&self, from: Id, dx: f32, dy: f32) -> Id {
        let html = self.dom.html();
        let mut id = from;
        while id != 0 && id != html {
            let at = self.dom[id].layout;
            if at != 0 && self.layout[at].scrolls() && !(self.dom.quirks && id == self.dom.body()) {
                let style = &self.layout[at].style;
                let (room, now) = (self.layout.scroll_room(at), scroll_of(&self.dom, id));
                let can = |step: f32, now: f32, room: f32, prop| step != 0.0 && !style.is(prop, w::hidden) && (step < 0.0 && now > 0.5 || step > 0.0 && now < room - 0.5);
                if can(dx, now.0, room.0, p::overflow_x) || can(dy, now.1, room.1, p::overflow_y) {
                    return id;
                }
            }
            id = self.dom.parent_or_host(id);
        }
        html
    }
    /// Прокрутка страницы запрещена стилем: так делают, когда поверх открыто окно.
    fn page_is_held(&self) -> bool {
        [self.dom.html(), self.dom.body()].iter().any(|id| self.dom[*id].style.as_ref().is_some_and(|style| style.is(p::overflow_y, w::hidden)))
    }
    /// Пока JS занят, окно может сдвинуть готовую ленту. Вложенный
    /// скроллер, ввод текста и модальное окно остаются за страницей.
    pub fn window_scroll(&self) -> (bool, Option<(f32, f32)>) {
        if self.pan_limit() == 0 || self.page_is_held() || self.mouse.grip.is_some() {
            return (false, None)
        }
        let root = |id| [-1.0, 1.0].iter().all(|&dy| self.scrollable(id, 0.0, dy) == self.dom.html());
        (root(self.live.focus), (self.mouse.inside && root(self.live.hover)).then_some(self.mouse.at))
    }
    /// Держатся за полосу прокрутки самой страницы.
    pub fn holds_page(&self) -> bool {
        self.mouse.grip.is_some_and(|grip| grip.node == self.dom.html())
    }
    pub fn page_bar(&self) -> Option<PageBar> {
        let root = self.layout.root;
        if root == 0 || self.page_is_held() || self.layout[root].style.is(p::scrollbar_width,w::none) { return None }
        let limit = self.layout.scroll_room(root).1;
        if limit <= 0.5 || self.mouse.grip.is_some() && !self.holds_page() { return None }
        Some(PageBar { width:self.view.width, height:self.view.height, colors:self.view.bar, limit, scroll:self.layout.scroll.1,
            held:self.mouse.grip.map(|g|(g.from,g.start,g.scale)) })
    }
    fn move_grip(&mut self, grip: Grip, x: f32, y: f32) {
        if grip.node == self.dom.html() {
            if let Some(mut bar) = self.page_bar() && let Some(to) = bar.drag(y,false) {
                self.scroll_to(grip.node,self.layout.scroll.0,to as f32);
            }
        } else if self.dom[grip.node].connected() {
            let long = grip.start + (if grip.across { x } else { y } - grip.from) * grip.scale;
            let now = self.scroll_of(grip.node);
            let to = if grip.across { (long,now.1) } else { (now.0,long) };
            self.scroll_to(grip.node,to.0,to.1);
        }
    }
    fn near_bar(&self) -> bool {
        self.mouse.inside && self.mouse.at.0 >= self.view.width - BAR_NEAR
    }
    /// Когда самое позднее надо заняться страницей, даже если ничего не случится: сработать таймеру, мигнуть курсору, спрятаться полосе.
    pub fn next_due(&self) -> Option<f64> {
        let types = self.live.focus != 0 && self.dom[self.live.focus].connected() && self.typing(self.live.focus);
        let own = [types.then_some(self.caret_due), (self.bar_seen && !self.near_bar() && !self.holds_page()).then_some(self.bar_until), (self.mouse.inside && self.mouse.late != 0.0).then_some(self.mouse.late)];
        self.timers.iter().map(|timer| timer.due).chain(own.into_iter().flatten()).reduce(f64::min)
    }
    pub fn scroll_by(&mut self, id: Id, dx: f32, dy: f32) -> bool {
        if id == 0 || id == self.dom.html() && self.page_is_held() {
            return false;
        }
        let now = self.scroll_of(id);
        self.mouse.late = self.now() + 120.0;
        self.scroll_to(id, now.0 + dx, now.1 + dy)
    }
    /// Полоса прокрутки под точкой экрана.
    fn grip_at(&self, over: Id, x: f32, y: f32) -> Option<Grip> {
        let html = self.dom.html();
        let mut id = over;
        while id != 0 {
            let page = id == html;
            let at = if page { self.layout.root } else { self.dom[id].layout };
            if at != 0 && (page && !self.page_is_held() || !page && self.layout[at].scrolls()) {
                let bx = &self.layout[at];
                let rect = if page {
                    [0.0, 0.0, self.view.width, self.view.height]
                } else {
                    let outer = self.rect_now(id)?;
                    [outer[0] + bx.border[LEFT], outer[1] + bx.border[TOP], outer[2] - bx.border[LEFT] - bx.border[RIGHT], outer[3] - bx.border[TOP] - bx.border[BOTTOM]]
                };
                let (room, now) = (self.layout.scroll_room(at), self.scroll_of(id));
                let hidden = |prop| !page && matches!(bx.style.word(prop), w::hidden | w::clip) || bx.style.is(p::scrollbar_width, w::none);
                let (inside_x, inside_y) = (x >= rect[0] && x < rect[0] + rect[2], y >= rect[1] && y < rect[1] + rect[3]);
                if page {
                    if room.1 > 0.5 && x >= rect[2] - PAGE_EDGE && inside_x && inside_y && !hidden(p::overflow_y) {
                        return Some(Grip { node: id, across: false, from: y, start: now.1, scale: Thumb::new(rect[3], room.1, now.1).scale });
                    }
                    return None;
                }
                let scale = |size: f32, room: f32| (room / (size - bar_length(size, room)).max(1.0)).max(0.1);
                if room.1 > 0.5 && inside_y && inside_x && x >= rect[0] + rect[2] - EDGE && !hidden(p::overflow_y) {
                    return Some(Grip { node: id, across: false, from: y, start: now.1, scale: scale(rect[3], room.1) });
                }
                if room.0 > 0.5 && inside_x && inside_y && y >= rect[1] + rect[3] - EDGE && !hidden(p::overflow_x) {
                    return Some(Grip { node: id, across: true, from: x, start: now.0, scale: scale(rect[2], room.0) });
                }
            }
            id = self.dom.parent_or_host(id);
        }
        None
    }
    pub(crate) fn typing(&self, id: Id) -> bool {
        let node = &self.dom[id];
        node.is(n::textarea) || node.is(n::input) && !node.attr(n::r#type).is_some_and(|kind| ["checkbox", "radio", "button", "submit", "reset", "image", "range", "color", "file", "hidden"].iter().any(|one| kind.eq_ignore_ascii_case(one)))
    }
    fn shape(&self, id: Id) -> Shape {
        let Some(style) = &self.dom[id].style else { return Shape::Arrow };
        match style.get(p::cursor).parts().last().and_then(|val| val.word()) {
            Some(w::pointer) => Shape::Hand,
            Some(w::text | w::vertical_text) => Shape::Text,
            Some(w::wait | w::progress) => Shape::Busy,
            _ => Shape::Arrow,
        }
    }
    /// Ссылка, на которой стоит мышь.
    pub fn link_at(&self, id: Id) -> Option<String> {
        let mut up = id;
        while up != 0 {
            if matches!(self.dom[up].tag, n::a | n::area) && let Some(address) = self.dom[up].attr(n::href).or_else(|| self.dom[up].attr(n::xlink_href)) {
                return Url::parse(address, Some(&self.base())).map(|url| url.text());
            }
            if matches!(self.dom[up].tag, n::iframe | n::frame) && let Some(address) = self.dom[up].attr(n::src) {
                return Url::parse(address, Some(&self.base())).map(|url| url.text());
            }
            up = self.dom.parent_or_host(up);
        }
        None
    }
    /// Картинка, на которой стоит мышь.
    pub fn picture_at(&self, id: Id) -> Option<String> {
        let address = self.dom[id].attr(n::src).filter(|_| self.dom[id].is(n::img))?;
        Url::parse(address, Some(&self.base())).map(|url| url.text())
    }
    /// Пункты списка `<select>`: слова, можно ли выбрать, выбран ли сейчас. Номер строки — номер пункта.
    pub fn options(&self, list: Id) -> Vec<(String, bool, bool)> {
        let now = bind::element::chosen(&self.dom, list).first().copied().unwrap_or(0);
        bind::element::options(&self.dom, list).into_iter().map(|id| {
            let text = self.dom[id].attr(n::label).filter(|text| !text.is_empty()).map_or_else(|| self.dom.text_of(id), String::from);
            let shut = self.dom[id].has_attr(n::disabled) || self.dom.ancestors(id).any(|up| self.dom[up].is(n::optgroup) && self.dom[up].has_attr(n::disabled));
            (text.split_whitespace().collect::<Vec<_>>().join(" "), !shut, id == now)
        })
        .collect()
    }
    /// Подсказка из атрибута `title`.
    pub fn hint_at(&self, id: Id) -> Option<&str> {
        let mut up = id;
        while up != 0 {
            if let Some(text) = self.dom[up].attr(n::title) {
                return (!text.trim().is_empty()).then_some(text.trim());
            }
            up = self.dom.parent_or_host(up);
        }
        None
    }
}
/// Длина ползунка в полосе прокрутки.
pub fn bar_length(size: f32, room: f32) -> f32 {
    (size * size / (size + room)).max(24.0).min(size)
}

impl Page {
    fn listens(&mut self, names: &[&str]) -> bool {
        let heard = &self.world().heard;
        names.iter().any(|name| heard.contains(*name))
    }
    fn tell_mouse(&mut self, id: Id, what: i32, button: i32, buttons: i32, bits: i32) -> bool {
        let (x, y) = self.world().mouse.at;
        self.enter(|vm| {
            let node = if id == 0 { Value::NULL } else { bind::wrap(vm, id) };
            let run = bind::world(vm).calls.mouse;
            let (x, y) = (vm.number(x as f64), vm.number(y as f64));
            let good = window::call(vm, run, &[node, Value::int(what), x, y, Value::int(button), Value::int(buttons), Value::int(bits)]);
            let good = vm.truth(good);
            after(vm);
            good
        })
    }
    /// Мышь сдвинулась. Ответ — каким стать указателю.
    pub fn point(&mut self, x: f32, y: f32, buttons: i32, bits: i32) -> Shape {
        let world = self.world();
        world.mouse.at = (x, y);
        world.mouse.inside = true;
        if world.near_bar() || world.holds_page() {
            world.bar_until = world.now() + BAR_STAYS;
        }
        if let Some(grip) = world.mouse.grip {
            if buttons & 1 != 0 {
                world.move_grip(grip,x,y);
                return Shape::Arrow;
            }
            world.mouse.grip = None;
        }
        let field = world.mouse.field;
        if field != 0 {
            if buttons & 1 != 0 && world.dom[field].connected() {
                world.stretch_caret(field, x, y);
                self.follow_caret();
                return Shape::Text;
            }
            self.world().mouse.field = 0;
        }
        self.look_under(buttons, bits)
    }
    /// Узнать, что под мышью, и рассказать об этом стилям и скриптам.
    fn look_under(&mut self, buttons: i32, bits: i32) -> Shape {
        let world = self.world();
        world.mouse.late = 0.0;
        let (x, y) = world.mouse.at;
        let id = world.hit(x, y);
        world.set_hover(id);
        if self.listens(&MOVES) {
            self.tell_mouse(id, 0, 0, buttons, bits);
        }
        let world = self.world();
        if world.grip_at(id, x, y).is_some() { Shape::Arrow } else { world.shape(id) }
    }
    /// Мышь ушла со страницы.
    pub fn leave(&mut self) {
        let world = self.world();
        let inside = core::mem::replace(&mut world.mouse.inside, false);
        if world.mouse.grip.is_none() {
            world.set_hover(0);
            if inside && self.listens(&MOVES) {
                self.tell_mouse(0, 3, 0, 0, 0);
            }
        }
    }
    /// Кнопку мыши нажали или отпустили: 0 — левая, 1 — средняя, 2 — правая. `false` — страница сделала всё сама.
    pub fn press(&mut self, down: bool, x: f32, y: f32, button: i32, buttons: i32, bits: i32) -> bool {
        let world = self.world();
        world.mouse.at = (x, y);
        world.mouse.inside = true;
        // Полоса поверх документа. Захват и отпускание проходят до
        // hit-test, в том числе если кнопку отпустили в стороне от полосы.
        if !down && button == 0 && let Some(grip) = world.mouse.grip {
            world.move_grip(grip,x,y);
            let rail = world.holds_page() && world.scroll_surface;
            world.mouse.grip = None;
            world.rail_changed |= rail;
            world.redraw |= !rail;
            return false;
        }
        if down && button == 0 {
            world.want_scroll = None;
            if let Some(mut bar) = world.page_bar() && let Some(start) = bar.grab(x,y) {
                let node = world.dom.html();
                world.scroll_to(node, world.layout.scroll.0, start as f32);
                let (from, start, scale) = bar.held.unwrap();
                world.mouse.grip = Some(Grip { node, across:false, from, start, scale });
                world.bar_seen = true;
                world.rail_changed |= world.scroll_surface;
                world.redraw |= !world.scroll_surface;
                return false;
            }
        }
        let id = world.hit(x, y);
        if down && button == 0 && let Some(grip) = world.grip_at(id, x, y) {
            world.mouse.grip = Some(grip);
            world.redraw = true;
            return false;
        }
        world.set_hover(id);
        if button == 0 {
            world.set_active(if down { id } else { 0 });
        }
        if !down {
            world.mouse.field = 0;
        }
        let good = self.tell_mouse(id, if down { 1 } else { 2 }, button, buttons, bits);
        let world = self.world();
        if down && button == 0 && world.live.focus != 0 && world.typing(world.live.focus) {
            let focus = world.live.focus;
            world.mouse.field = if world.dom.contains(focus, id) { focus } else { 0 };
            self.wake_caret();
        }
        good
    }
    /// Колесо: на сколько точек сдвинуть.
    pub fn wheel(&mut self, x: f32, y: f32, dx: f32, dy: f32, bits: i32) {
        self.world().mouse.at = (x, y);
        let id = self.world().hit(x, y);
        if self.listens(&["wheel"]) {
            let good = self.enter(|vm| {
                let node = if id == 0 { Value::NULL } else { bind::wrap(vm, id) };
                let run = bind::world(vm).calls.wheel;
                let args = [node, vm.number(x as f64), vm.number(y as f64), vm.number(dx as f64), vm.number(dy as f64), Value::int(bits)];
                let good = window::call(vm, run, &args);
                let good = vm.truth(good);
                after(vm);
                good
            });
            if !good {
                return;
            }
        }
        let world = self.world();
        world.want_scroll = None;
        let id = world.scrollable(id, dx, dy);
        world.scroll_by(id, dx, dy);
    }
    /// Клавиша. `name` — её имя (`Enter`) или знак, `code` — место на клавиатуре (`KeyA`), `number` — старый номер (`keyCode`).
    /// `true` — клавиша пригодилась странице.
    pub fn key(&mut self, down: bool, name: &str, code: &str, number: i32, bits: i32, repeat: bool) -> bool {
        let used = self.enter(|vm| {
            let run = bind::world(vm).calls.key;
            let mark = vm.temps.len();
            let (name, code) = (vm.text(name), vm.text(code));
            vm.temps.extend([name, code]);
            let used = window::call(vm, run, &[Value::bool(down), name, code, Value::int(number), Value::int(bits), Value::bool(repeat)]);
            let used = vm.truth(used);
            vm.temps.truncate(mark);
            after(vm);
            used
        });
        if down {
            self.wake_caret();
        }
        if used || !down || bits & 13 != 0 {
            return used;
        }
        let world = self.world();
        let (focus, high) = (world.live.focus, world.view.height);
        let (dx, dy) = match name {
            "ArrowLeft" => (-STEP, 0.0),
            "ArrowRight" => (STEP, 0.0),
            "Home" => (0.0, -1e9),
            "End" => (0.0, 1e9),
            _ => match vertical_step(name, bits, high) {
                Some(step) => (0.0, step),
                None => return false,
            },
        };
        world.want_scroll = None;
        world.fresh();
        let id = world.scrollable(focus, dx, dy);
        world.scroll_by(id, dx, dy);
        true
    }
    /// В раскрывшемся списке (`World::popup`) выбрали пункт.
    pub fn choose(&mut self, list: Id, index: i32) {
        self.enter(|vm| {
            let (node, run) = (bind::wrap(vm, list), bind::world(vm).calls.choose);
            window::call(vm, run, &[node, Value::int(index)]);
            after(vm);
        });
    }
    /// Окно стало другого размера.
    pub fn resize(&mut self, view: View) {
        let world = self.world();
        if world.view == view {
            return;
        }
        world.view = view;
        world.styles.view = view;
        world.styles.rebuild();
        let html = world.dom.html();
        if html != 0 {
            world.dom.restyle(html);
        }
        world.brush.forget();
        world.redraw = true;
        self.enter(|vm| {
            let run = bind::world(vm).calls.resize;
            window::call(vm, run, &[]);
            after(vm);
        });
    }
    /// Сделать шаг по истории: `-1` — назад.
    pub fn travel(&mut self, steps: i32) {
        self.enter(|vm| window::travel(vm, steps));
    }

    // ───────── Курсор в поле ─────────

    /// После нажатия палочка курсора видна сразу, а не когда ей придёт черёд мигнуть.
    fn wake_caret(&mut self) {
        let world = self.world();
        world.caret_seen = true;
        world.caret_due = world.now() + 530.0;
        self.follow_caret();
    }
    /// Прокрутить поле так, чтобы курсор был виден.
    fn follow_caret(&mut self) {
        let world = self.world();
        let id = world.live.focus;
        if id != 0 && world.dom[id].connected() && world.typing(id) {
            world.show_caret(id);
        }
    }
    /// Дела, у которых есть время: мигание курсора, полоса прокрутки, мышь над уехавшей страницей, обещанная прокрутка.
    pub(crate) fn tend(&mut self) {
        let loaded = self.is_loaded();
        let world = self.world();
        let now = world.now();
        let focus = world.live.focus;
        if focus != 0 && now >= world.caret_due && world.dom[focus].connected() && world.typing(focus) {
            world.caret_seen = !world.caret_seen;
            world.caret_due = now + 530.0;
            world.redraw = true;
        }
        let bar = now < world.bar_until || world.near_bar() || world.holds_page();
        if bar != world.bar_seen {
            world.bar_seen = bar;
            world.rail_changed |= world.scroll_surface;
            world.redraw |= !world.scroll_surface;
        }
        if let Some(mut target) = world.want_scroll.take() && now <= target.until {
            let (x, y) = target.position;
            let html = world.dom.html();
            world.scroll_to(html, x, y);
            let at = world.scroll_of(html);
            let reached = (at.0 - x).abs() < 1.5 && (at.1 - y).abs() < 1.5;
            // После load список нередко ещё в сети. Даже если прокрутка уже поместилась, при
            // замене заглушки пустым списком раскладка обрежет её до нуля. Дождёмся данных.
            if target.document && (!loaded || !world.sent.is_empty() || !world.tasks.is_empty()) {
                target.quiet_since = None;
                world.want_scroll = Some(target);
            } else if target.document {
                let since = *target.quiet_since.get_or_insert(now);
                // Дать странице закончить перестройку. Если она так и осталась короткой, ждать не вечно.
                if now - since < if reached { 1000.0 } else { 15_000.0 } {
                    world.want_scroll = Some(target);
                }
            } else if !reached {
                world.want_scroll = Some(target);
            }
        }
        if world.mouse.inside && world.mouse.late != 0.0 && now >= world.mouse.late {
            self.look_under(0, 0);
        }
    }
}
