//! Как выглядит окно. Рисунок делится на части; уходят на экран только те, что изменились.
use crate::{
    Act, Dialog, Explorer, Op,
    panel::{Column, Panel},
    places::{Item, disk_title},
};
use os::{
    alloc::{format, string::String, vec, vec::Vec},
    icons::{self, Icon},
    screen::*,
    time::Date,
    ui,
};

pub type Canvas<'a> = ui::Canvas<'a, Act>;

/// Часть рисунка. Меньшие номера лежат ниже.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Part {
    /// Подложки: изменилась такая — рисуем заново всё, что на ней.
    Base,
    Side,
    Tools(usize),
    Head(usize),
    Row(usize, usize),
    Bar(usize),
    Status(usize),
    Keys,
    /// Тень и подложка вопроса; потом сам вопрос.
    Shade,
    Dialog,
}
pub struct Drawn {
    pub part: Part,
    pub steps: Steps,
    pub zones: Vec<ui::Zone<Act>>,
}

pub const ROW: i32 = 30;
const SIDE: i32 = 196;
const FOOT: i32 = 46;
const TOOLS: i32 = 50;
const HEAD: i32 = 30;
const STATUS: i32 = 30;

impl Explorer {
    /// Место панели в окне.
    pub fn place(&self, panel: usize) -> Rect {
        let (left, width) = if self.two { (0, self.size.0 / 2) } else { (SIDE, self.size.0 - SIDE) };
        Rect::new(left + panel as i32 * width, 0, width, self.size.1 - FOOT)
    }
    /// Место списка в панели.
    pub fn list(&self, panel: usize) -> Rect {
        let at = self.place(panel);
        Rect::new(at.x + 10, at.y + TOOLS + HEAD, at.w - 20, at.h - TOOLS - HEAD - STATUS)
    }

    /// Нарисовать окно целиком. `hot` — какое место в этой части сейчас под указателем.
    pub fn picture(&self, hot: &dyn Fn(Part) -> Option<usize>) -> Vec<Drawn> {
        let mut all = Vec::new();
        let mut part = |part: Part, draw: &dyn Fn(&mut Canvas)| {
            let mut canvas = Canvas::new(&self.screen, self.look, &self.words, hot(part));
            draw(&mut canvas);
            all.push(Drawn { part, steps: canvas.steps, zones: canvas.zones });
        };
        part(Part::Base, &|c| self.base(c));
        if !self.two {
            part(Part::Side, &|c| self.side(c));
        }
        for number in 0..if self.two { 2 } else { 1 } {
            let panel = &self.panels[number];
            part(Part::Tools(number), &|c| self.tools(c, panel));
            part(Part::Head(number), &|c| self.head(c, panel));
            for row in 0..panel.rows {
                part(Part::Row(number, row), &|c| self.line(c, panel, row));
            }
            part(Part::Bar(number), &|c| self.bar(c, panel));
            part(Part::Status(number), &|c| self.status(c, panel));
        }
        part(Part::Keys, &|c| self.keys(c));
        if let Some(dialog) = &self.dialog {
            part(Part::Shade, &|c| c.plate(self.dialog_place(dialog), 14));
            part(Part::Dialog, &|c| self.dialog(c, dialog));
        }
        all
    }

    fn base(&self, c: &mut Canvas) {
        let look = c.look;
        c.steps.fill(Rect::new(0, 0, self.size.0, self.size.1), look.bg);
        for number in 0..if self.two { 2 } else { 1 } {
            let at = self.place(number);
            let plate = Rect::new(at.x + 6, at.y + TOOLS, at.w - 12, at.h - TOOLS);
            c.steps.round(plate, look.panel, 12);
            c.steps.border(plate, if self.two && number == self.active { look.accent } else { look.line }, 12);
        }
    }
    /// Слева, когда панель одна, — диски.
    fn side(&self, c: &mut Canvas) {
        let look = c.look;
        c.steps.fill(Rect::new(0, 0, SIDE - 1, self.size.1 - FOOT), look.bg);
        c.text(SMALL, 20, 12, 28, c.say("disks"), look.dim);
        for (place, item) in crate::places::disks(&self.volumes, crate::work::SYSTEM.load(core::sync::atomic::Ordering::Acquire)).iter().enumerate() {
            let row = Rect::new(8, TOOLS + place as i32 * 42, SIDE - 16, 38);
            let here = self.panels[0].path == item.path || self.panels[0].path.starts_with(&format!("{}/", item.path));
            let hot = c.zone(row, Act::Go(0, item.path.clone()));
            if here || hot {
                c.steps.round(row, if here { look.lift } else { look.hover }, 9);
            }
            c.icon(item.icon(), row.x + 10, row.y + 7, 24, None);
            c.short(BODY, Rect::new(row.x + 44, row.y, row.w - 52, row.h), &item.title(c.words), look.ink);
        }
    }

    /// Кнопки и путь.
    fn tools(&self, c: &mut Canvas, panel: &Panel) {
        let look = c.look;
        let at = self.place(panel.number);
        c.steps.fill(Rect::new(at.x, 0, at.w, TOOLS), look.bg);
        let mut x = at.x + 8;
        for (icon, act, on) in [(&icons::BACK, Act::Back(panel.number), !panel.past.is_empty()), (&icons::UP, Act::Up(panel.number), !panel.root())] {
            let button = Rect::new(x, 7, 36, 36);
            if on && c.zone(button, act) {
                c.steps.round(button, look.hover, 9);
            }
            c.icon(icon, x + 8, 15, 20, Some(if on { look.soft } else { look.muted }));
            x += 40;
        }
        let mut right = at.right() - 8;
        if panel.number + 1 == if self.two { 2 } else { 1 } {
            let text = c.say(if self.two { "one" } else { "two" });
            let button = Rect::new(right - c.screen.width(BODY, text) - 28, 7, c.screen.width(BODY, text) + 28, 36);
            c.button(button, text, Act::Do(Op::Two), false);
            right = button.x - 8;
        }
        // Путь: каждая его часть — кнопка. Не помещается — первые части прячутся.
        let field = Rect::new(x, 7, right - x, 36);
        c.steps.round(field, look.field, 9);
        let mut parts: Vec<(String, String)> = vec![(c.say("disks").into(), "/".into())];
        let mut whole = String::new();
        for (place, name) in panel.path.split('/').filter(|name| !name.is_empty()).enumerate() {
            whole = format!("{whole}/{name}");
            let label = self.volumes.iter().find(|volume| place == 0 && volume.name == name).map_or("", |volume| volume.label.as_str());
            parts.push((if place == 0 { disk_title(c.words, &whole, label) } else { name.into() }, whole.clone()));
        }
        let wide = |c: &Canvas, text: &str| c.screen.width(BODY, text) + 16 + 16;
        while parts.len() > 1 && parts.iter().map(|(text, _)| wide(c, text)).sum::<i32>() > field.w - 8 {
            parts.remove(0);
        }
        let (mut x, last) = (field.x + 4, parts.len() - 1);
        for (place, (text, path)) in parts.into_iter().enumerate() {
            let button = Rect::new(x, field.y + 4, (c.screen.width(BODY, &text) + 16).min(field.right() - 4 - x), 28);
            let hot = c.zone(button, Act::Go(panel.number, path));
            if hot {
                c.steps.round(button, look.hover, 7);
            }
            c.center(BODY, button.inside(4), &text, if place == last || hot { look.ink } else { look.dim });
            x = button.right();
            if place != last {
                c.icon(&icons::RIGHT, x + 1, field.y + 11, 14, Some(look.muted));
            }
            x += 16;
        }
    }

    /// Где столбики: правый край размера и времени; 0 — столбика нет.
    fn columns(&self, at: Rect) -> (i32, i32) {
        let time = at.right() - 18;
        if self.two { (time, 0) } else { (time - 150, time) }
    }
    fn head(&self, c: &mut Canvas, panel: &Panel) {
        let look = c.look;
        let list = self.list(panel.number);
        let at = Rect::new(list.x, list.y - HEAD + 1, list.w, HEAD - 2);
        c.steps.fill(at.inside(1), look.panel);
        c.line(at.x, at.bottom() - 1, at.w);
        if panel.root() {
            return;
        }
        // Заголовок кончается там же, где числа под ним: справа от строк — полоса прокрутки.
        let (size, time) = self.columns(Rect { w: at.w - 12, ..at });
        let (size, time) = (size - 8, time - 8);
        let name = |c: &mut Canvas, column: Column, key: &str, place: Rect, left: bool| {
            let hot = c.zone(place, Act::Sort(panel.number, column));
            let on = panel.sort.0 == column;
            let ink = if hot {
                look.ink
            } else if on {
                look.soft
            } else {
                look.dim
            };
            let text = c.say(key);
            let x = if left { place.x } else { place.right() - c.screen.width(SMALL, text) };
            c.text(SMALL, x, at.y, at.h - 2, text, ink);
            if on {
                let arrow = if left { x + c.screen.width(SMALL, text) + 5 } else { x - 17 };
                c.icon(if panel.sort.1 { &icons::DOWN } else { &icons::UP }, arrow, at.y + 7, 12, Some(ink));
            }
        };
        name(c, Column::Name, "name", Rect::new(at.x + 40, at.y, 200, at.h - 2), true);
        name(c, Column::Size, "size", Rect::new(size - 90, at.y, 90, at.h - 2), false);
        if time > 0 {
            name(c, Column::Time, "time", Rect::new(time - 130, at.y, 130, at.h - 2), false);
        }
    }

    fn line(&self, c: &mut Canvas, panel: &Panel, row: usize) {
        let look = c.look;
        let list = self.list(panel.number);
        let at = Rect::new(list.x, list.y + row as i32 * ROW, list.w - 12, ROW);
        c.steps.fill(at, look.panel);
        let place = panel.top + row;
        let Some(item) = panel.items.get(place) else {
            if row == 0 && panel.items.is_empty() {
                let text = c.say(if panel.known && !panel.loading { "empty" } else { "reading" });
                c.center(BODY, at, text, look.dim);
            }
            return;
        };
        let mine = panel.number == self.active;
        let plate = Rect::new(at.x, at.y + 1, at.w, ROW - 2);
        let hot = c.zone(at, Act::Row(panel.number, place));
        let cursor = place == panel.cursor;
        let marked = panel.marks.get(place) == Some(&true);
        let on = cursor && mine;
        if on {
            c.steps.round(plate, look.accent, 7);
        } else if hot {
            c.steps.round(plate, look.hover, 7);
        }
        if cursor && !mine {
            c.steps.border(plate, look.edge, 7);
        }
        let ink = if on {
            look.deep
        } else if marked {
            look.yellow
        } else {
            look.ink
        };
        let dim = if on {
            look.deep
        } else if marked {
            look.yellow
        } else {
            look.dim
        };
        c.icon(if marked { &icons::TICK as &Icon } else { &item.icon() }, at.x + 9, at.y + 4, 22, (on || marked).then_some(ink));
        let (size, time) = self.columns(at);
        let mut right = at.right() - 10;
        if !item.volume {
            if time > 0 {
                c.right(BODY, time - 8, at.y, ROW, &self.date(item.info.modified), dim);
            }
            let text = if item.info.folder { String::new() } else { self.size_text(item.info.size) };
            right = c.right(BODY, size - 8, at.y, ROW, &text, dim).min(size - 90);
        }
        c.short(BODY, Rect::new(at.x + 40, at.y, right - at.x - 52, ROW), &item.title(c.words), ink);
    }
    /// Полоса прокрутки: где мы в длинном списке.
    fn bar(&self, c: &mut Canvas, panel: &Panel) {
        let look = c.look;
        let list = self.list(panel.number);
        let at = Rect::new(list.right() - 10, list.y + 2, 10, list.h - 4);
        c.steps.fill(at, look.panel);
        if let Some(thumb) = self.thumb(panel) {
            let hot = c.zone(at, Act::Bar(panel.number));
            c.steps.round(Rect::new(at.x + 2, at.y, 6, at.h), look.field, 3);
            c.steps.round(thumb, if hot || self.dragged == Some(panel.number) { look.accent } else { look.muted }, 3);
        }
    }
    pub fn thumb(&self, panel: &Panel) -> Option<Rect> {
        let list = self.list(panel.number);
        let (whole, count) = (list.h - 4, panel.items.len() as i32);
        let high = (whole * panel.rows as i32 / count.max(1)).max(24);
        (panel.last_top() > 0).then(|| Rect::new(list.right() - 8, list.y + 2 + (whole - high) * panel.top as i32 / panel.last_top() as i32, 6, high))
    }
    fn status(&self, c: &mut Canvas, panel: &Panel) {
        let look = c.look;
        let list = self.list(panel.number);
        let at = Rect::new(list.x + 6, list.bottom(), list.w - 12, STATUS - 4);
        c.steps.fill(at, look.panel);
        c.line(at.x - 6, at.y, at.w + 12);
        let marked = panel.marked().count();
        let mut left = if panel.loading {
            c.say("reading").into()
        } else if !self.seek.is_empty() && panel.number == self.active {
            format!("{}…", self.seek)
        } else if marked > 0 {
            format!("{} {marked}  ·  {}", c.say("marked"), self.size_text(panel.size_of_marked()))
        } else {
            format!("{} {}", c.say("count"), panel.items.len())
        };
        if !panel.known {
            left.clear();
        }
        let ink = if marked > 0 { look.yellow } else { look.dim };
        let mut end = at.right();
        if let Some(free) = panel.free {
            end = c.right(SMALL, at.right() - 4, at.y + 1, at.h, &format!("{} {}", c.say("free"), self.size_text(u64::from(free) * 1024)), look.dim) - 10;
        }
        c.short(SMALL, Rect::new(at.x + 4, at.y + 1, end - at.x - 8, at.h), &left, ink);
    }
    /// Внизу — что можно сделать сейчас. На любую подсказку можно и нажать.
    fn keys(&self, c: &mut Canvas) {
        let look = c.look;
        let at = Rect::new(0, self.size.1 - FOOT, self.size.0, FOOT);
        c.steps.fill(at, look.bg);
        let panel = &self.panels[self.active];
        let mut list: Vec<(&str, &str, Op)> = vec![("Enter", "key.open", Op::Open)];
        if !panel.root() {
            list.push(("Backspace", "key.up", Op::Up));
        }
        if self.two {
            list.push(("Tab", "key.other", Op::Other));
        }
        for op in self.possible() {
            match op {
                Op::Wall => list.push(("F9", "key.wall", op)),
                Op::Rename => list.push(("F2", "key.name", op)),
                Op::Copy if !self.two => list.push(("Ctrl+C", "key.copy", op)),
                Op::Paste => list.push(("Ctrl+V", "key.paste", op)),
                Op::CopyOver => list.push(("F5", "key.copy", op)),
                Op::MoveOver => list.push(("F6", "key.move", op)),
                Op::New => list.push(("F7", "key.new", op)),
                Op::Delete => list.push(("Del", "key.delete", op)),
                _ => {}
            }
        }
        let mut x = 12;
        for (key, text, op) in list {
            let text = c.say(text);
            let wide = c.screen.width(SMALL, key) + c.screen.width(SMALL, text) + 14 + 8 + 16;
            if x + wide > at.right() - 4 {
                break;
            }
            let place = Rect::new(x, at.y + 7, wide, 32);
            if c.zone(place, Act::Do(op)) {
                c.steps.round(place, look.hover, 8);
            }
            c.key(x + 6, at.y + 11, key, text);
            x += wide + 6;
        }
    }

    // ---- Вопросы ----

    pub fn dialog_place(&self, dialog: &Dialog) -> Rect {
        let high = match dialog {
            Dialog::Name { .. } => 196,
            _ => 186,
        };
        Rect::new((self.size.0 - 500) / 2, (self.size.1 - high) / 2 - 20, 500, high)
    }
    fn dialog(&self, c: &mut Canvas, dialog: &Dialog) {
        let look = c.look;
        let plate = self.dialog_place(dialog);
        let body = plate.inside(22);
        c.steps.round(plate.inside(1), look.pop, 13);
        let title = Rect { h: 30, ..body };
        let line = |number: i32| Rect::new(body.x, body.y + 40 + number * 28, body.w, 28);
        let buttons: Vec<(&str, Act, bool)>;
        match dialog {
            Dialog::Name { old, line: text, trouble } => {
                c.short(LABEL, title, c.say(if old.is_some() { "rename.title" } else { "new.title" }), look.ink);
                text.draw(c, Rect::new(body.x, body.y + 38, body.w, 44), true);
                if let Some(key) = trouble {
                    c.short(BODY, Rect::new(body.x, body.y + 84, body.w, 26), c.say(key), look.red);
                }
                buttons = vec![("yes", Act::Yes, true), ("no", Act::No, false)];
            }
            Dialog::Delete(paths) => {
                c.short(LABEL, title, c.say("delete.title"), look.ink);
                let text = match paths.as_slice() {
                    [one] => String::from(crate::work::name_of(one)),
                    many => format!("{} {}", c.say("marked"), many.len()),
                };
                c.short(BODY, line(0), &text, look.ink);
                c.short(BODY, line(1), c.say("delete.text"), look.dim);
                buttons = vec![("delete", Act::Yes, true), ("no", Act::No, false)];
            }
            Dialog::Exists(_, count) => {
                c.short(LABEL, title, c.say("exists.title"), look.ink);
                c.short(BODY, line(0), &format!("{} {count}", c.say("exists.text")), look.soft);
                buttons = vec![("replace", Act::Yes, true), ("skip", Act::Skip, false), ("cancel", Act::No, false)];
            }
            Dialog::Busy { what, name, done, total } => {
                c.short(LABEL, title, c.say(what), look.ink);
                c.short(BODY, line(0), name, look.soft);
                let bar = Rect::new(body.x, body.y + 78, body.w, 10);
                c.steps.round(bar, look.field, 5);
                if *total > 0 {
                    let done = (*done).min(*total);
                    c.steps.round(Rect { w: ((bar.w as u64 * done / *total) as i32).max(10), ..bar }, look.accent, 5);
                    // То же словами: «37 % · 2,8 МБ из 7,6 МБ» — по полоске не понять, много ли осталось. Место — слева от кнопки
                    // «Отмена», в её строке. У удаления общего объёма нет (total = 0): там только полоска и имя.
                    let percent = c.say("percent").replace('#', &format!("{}", done * 100 / *total));
                    let text = format!("{percent} · {} {} {}", self.size_text(done), c.say("of"), self.size_text(*total));
                    c.short(BODY, Rect::new(body.x, body.bottom() - 36, body.w - 130, 36), &text, look.soft);
                }
                buttons = vec![("cancel", Act::No, false)];
            }
            Dialog::Message(key, more) => {
                c.icon(&icons::WARNING, body.x, body.y + 2, 24, None);
                c.short(LABEL, Rect { x: body.x + 36, w: body.w - 36, ..title }, c.say("error.title"), look.ink);
                c.short(BODY, line(0), c.say(key), look.soft);
                c.short(BODY, line(1), more, look.dim);
                buttons = vec![("yes", Act::No, true)];
            }
        }
        // Главная кнопка — слева от остальных, все прижаты вправо.
        let mut x = body.right();
        for (key, act, main) in buttons.into_iter().rev() {
            let text = c.say(key);
            let wide = c.screen.width(BODY, text).max(60) + 32;
            x -= wide;
            c.button(Rect::new(x, body.bottom() - 36, wide, 36), text, act, main);
            x -= 10;
        }
    }

    // ---- Числа ----

    /// «12,3 КБ».
    pub fn size_text(&self, size: u64) -> String {
        let mut unit = 0;
        let mut tenths = size.saturating_mul(10);
        while tenths >= 10240 && unit < 3 {
            tenths = tenths.div_ceil(1024);
            unit += 1;
        }
        let unit_text = self.words.say(["b", "kb", "mb", "gb"][unit]);
        if unit == 0 || tenths >= 1000 {
            format!("{} {unit_text}", tenths / 10)
        } else {
            format!("{}{}{} {unit_text}", tenths / 10, self.words.say("point"), tenths % 10)
        }
    }
    fn date(&self, seconds: u32) -> String {
        if seconds == 0 {
            return String::new();
        }
        let Date { year, month, day, hour, minute, .. } = Date::of(seconds.saturating_add_signed(self.zone));
        format!("{day:02}.{month:02}.{:02}  {hour:02}:{minute:02}", year % 100)
    }
}
/// Что лежит под курсором, — для заголовка меню.
pub fn title_of(items: &[&Item], words: &os::words::Words) -> String {
    match items {
        [] => words.say("files").into(),
        [one] => one.title(words),
        many => format!("{} {}", words.say("marked"), many.len()),
    }
}
