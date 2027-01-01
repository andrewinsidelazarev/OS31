//! Как выглядит окно. Рисунок делится на части; уходят на экран только те, что изменились.
use crate::{
    Act, Dialog, Explorer, Op,
    category::{self, Category},
    panel::{Column, Panel},
    places::{Item, disk_title, shelf_name},
};
use os::{
    alloc::{format, string::String, vec, vec::Vec},
    icons::{self, Icon},
    screen::*,
    time::Date,
    ui::{self, Line},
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

/// Столбик «Система» у программ: насколько он левее правого края «Размера».
const SYSTEM: i32 = 256;
#[derive(Clone, Copy, PartialEq)]
enum List {
    Files,
    /// Папки библиотеки: рядом с именем — сколько в них лежит. Слово — заголовок столбика.
    Folders(&'static str),
    /// Программы: ещё и для чего они — «OS31», «Evo · TRD».
    Programs,
}
/// Ширина вопроса «Категория».
const CATEGORY: i32 = 480;
/// Где в нём поле категории или жанра.
pub fn category_field(plate: Rect, genre: bool) -> Rect {
    Rect::new(plate.x + 148, plate.y + if genre { 159 } else { 107 }, CATEGORY - 172, 38)
}

impl Explorer {
    /// Место панели в окне. Одна панель занимает всё правее списка дисков. Когда панелей две, окно делится пополам: основная
    /// панель (номер 0) — справа, вторая (номер 1) — слева.
    pub fn place(&self, panel: usize) -> Rect {
        if !self.two {
            return Rect::new(SIDE, 0, self.size.0 - SIDE, self.size.1 - FOOT);
        }
        let width = self.size.0 / 2;
        Rect::new(if panel == 0 { width } else { 0 }, 0, width, self.size.1 - FOOT)
    }
    /// Место списка в панели.
    pub fn list(&self, panel: usize) -> Rect {
        let at = self.place(panel);
        Rect::new(at.x + 12, at.y + TOOLS + HEAD, at.w - 24, at.h - TOOLS - HEAD - STATUS)
    }
    /// Место строк в списке. До краёв листа слева и справа поровну, а полоса прокрутки стоит в поле справа.
    fn lines(&self, panel: usize) -> Rect {
        let list = self.list(panel);
        Rect::new(list.x + 6, list.y, list.w - 12, list.h)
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
            // Поля те же, что у кнопок над листом и у списка дисков слева.
            let plate = Rect::new(at.x + 8, at.y + TOOLS, at.w - 16, at.h - TOOLS);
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
        // Кнопка «Одна панель / Две панели» — у основной панели: она всегда у правого края окна.
        if panel.number == 0 {
            let text = c.say(if self.two { "one" } else { "two" });
            let button = Rect::new(right - c.screen.width(BODY, text) - 28, 7, c.screen.width(BODY, text) + 28, 36);
            c.button(button, text, Act::Do(Op::Two), false);
            right = button.x - 8;
        }
        // Путь: каждая его часть — кнопка. Не помещается — первые части прячутся.
        let field = Rect::new(x, 7, right - x, 36);
        c.steps.round(field, look.field, 9);
        let go = |path: String| Act::Go(panel.number, path);
        let mut parts: Vec<(String, Act)> = vec![(c.say("disks").into(), go("/".into()))];
        parts.extend(self.path_parts(&panel.path).into_iter().map(|(text, path)| (text, go(path))));
        // Показано найденное: последним в пути стоит, что искали. Нажатие на папку перед ним возвращает в неё, а на него самого — ищет снова.
        if let Some(found) = &panel.found {
            parts.push((format!("{}: {}", c.say("found"), found.query), Act::Again(panel.number)));
        }
        let wide = |c: &Canvas, text: &str| c.screen.width(BODY, text) + 16 + 16;
        while parts.len() > 1 && parts.iter().map(|(text, _)| wide(c, text)).sum::<i32>() > field.w - 8 {
            parts.remove(0);
        }
        let (mut x, last) = (field.x + 4, parts.len() - 1);
        for (place, (text, act)) in parts.into_iter().enumerate() {
            let button = Rect::new(x, field.y + 4, (c.screen.width(BODY, &text) + 16).min(field.right() - 4 - x), 28);
            let hot = c.zone(button, act);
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

    /// Путь по частям: что показать человеку и куда эта часть ведёт. Первая часть — диск под своим именем («Карта Evo»), а не
    /// под именем тома (`evo`).
    pub fn path_parts(&self, path: &str) -> Vec<(String, String)> {
        let mut parts = Vec::new();
        let mut whole = String::new();
        for (place, name) in path.split('/').filter(|name| !name.is_empty()).enumerate() {
            whole = format!("{whole}/{name}");
            let label = self.volumes.iter().find(|volume| place == 0 && volume.name == name).map_or("", |volume| volume.label.as_str());
            parts.push((
                if place == 0 { disk_title(&self.words, &whole, label) } else { shelf_name(&self.words, &whole).unwrap_or_else(|| name.into()) },
                whole.clone(),
            ));
        }
        parts
    }
    /// Имя папки или диска для человека: последняя часть пути. Имена томов (`evo`, `evo-nemo1`) человеку не показываем нигде.
    pub fn shown_name(&self, path: &str) -> String {
        self.path_parts(path).pop().map_or(String::new(), |(text, _)| text)
    }
    /// Весь путь для человека: «Карта Evo / MUSIC».
    pub fn shown_path(&self, path: &str) -> String {
        self.path_parts(path).into_iter().map(|(text, _)| text).collect::<Vec<_>>().join(" / ")
    }

    /// Где столбики: правый край размера и времени; 0 — столбика нет. После времени до края строки столько же, сколько от края до значка.
    fn columns(&self, at: Rect) -> (i32, i32) {
        let time = at.right() - 2;
        if self.two { (time, 0) } else { (time - 150, time) }
    }
    /// Что за список на панели: от этого зависят столбики.
    fn list_kind(&self, panel: &Panel) -> List {
        let programs = panel.path.starts_with("/programs");
        match () {
            _ if !panel.shelf() || panel.found.is_some() || panel.items.is_empty() => List::Files,
            _ if panel.items.iter().all(|item| item.info.folder && item.app().is_none()) => List::Folders(if programs { "programs" } else { "files.count" }),
            _ if programs && !self.two => List::Programs,
            _ => List::Files,
        }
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
        // Заголовки стоят над своими столбиками.
        let lines = self.lines(panel.number);
        let (size, time) = self.columns(lines);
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
        name(c, Column::Name, "name", Rect::new(lines.x + 40, at.y, 200, at.h - 2), true);
        match self.list_kind(panel) {
            // У папок библиотеки нет ни размера, ни времени — есть, сколько в них лежит.
            List::Folders(key) => {
                c.right(SMALL, time.max(size), at.y, at.h - 2, c.say(key), look.dim);
                return;
            }
            List::Programs => c.text(SMALL, size - SYSTEM, at.y, at.h - 2, c.say("system"), look.dim),
            List::Files => {}
        }
        name(c, Column::Size, "size", Rect::new(size - 90, at.y, 90, at.h - 2), false);
        if time > 0 {
            name(c, Column::Time, "time", Rect::new(time - 130, at.y, 130, at.h - 2), false);
        }
    }

    fn line(&self, c: &mut Canvas, panel: &Panel, row: usize) {
        let look = c.look;
        let lines = self.lines(panel.number);
        let at = Rect::new(lines.x, lines.y + row as i32 * ROW, lines.w, ROW);
        c.steps.fill(at, look.panel);
        let place = panel.top + row;
        let Some(item) = panel.items.get(place) else {
            if row == 0 && panel.items.is_empty() {
                // Пусто бывает по-разному: папку ещё читают, в ней ничего нет, поиск идёт или ничего не нашёл.
                let text = c.say(match &panel.found {
                    Some(found) if found.going => "finding",
                    Some(found) => found.short.filter(|key| *key == "found.library").unwrap_or("found.none"),
                    None if panel.known && !panel.loading => "empty",
                    None => "reading",
                });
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
        // Подсказки выключены (решение пользователя 27.12.2026): имя под курсором, если оно не помещается, а отмечен только этот
        // файл, занимает всю строку — размер и время на этой строке уступают ему место.
        let title = item.title(c.words);
        let alone = on && !self.hints && panel.marked().next().is_none();
        let whole = alone && c.screen.width(BODY, &title) > self.name_room(panel.number, item.volume);
        let kind = self.list_kind(panel);
        if let List::Folders(_) = kind {
            if item.info.size > 0 {
                right = c.right(BODY, time.max(size) - 8, at.y, ROW, &format!("{}", item.info.size), dim);
            }
        } else if !item.volume && !whole {
            if time > 0 {
                c.right(BODY, time - 8, at.y, ROW, &self.date(item.info.modified), dim);
            }
            let folder = item.info.folder && !(kind == List::Programs && item.info.size > 0); // у приложения размер — его программы
            let text = if folder { String::new() } else { self.size_text(item.info.size) };
            right = c.right(BODY, size - 8, at.y, ROW, &text, dim).min(size - 90);
        }
        if let (List::Programs, Some(system), false) = (kind, category::system(&item.name), whole) {
            right = size - 8 - SYSTEM;
            c.text(BODY, right, at.y, ROW, system, dim);
        }
        c.short(BODY, Rect::new(at.x + 40, at.y, right - at.x - 52, ROW), &title, ink);
    }
    /// Сколько точек в строке списка отведено имени: по этому видно, поместилось ли оно. У диска столбиков размера и времени нет.
    pub fn name_room(&self, panel: usize, volume: bool) -> i32 {
        let at = self.lines(panel);
        let (size, _) = self.columns(at);
        (if volume { at.right() - 10 } else { size - 90 }) - at.x - 52
    }
    /// Полоса прокрутки: где мы в длинном списке.
    fn bar(&self, c: &mut Canvas, panel: &Panel) {
        let look = c.look;
        let list = self.list(panel.number);
        let at = Rect::new(list.right() - 6, list.y + 2, 9, list.h - 4);
        c.steps.fill(at, look.panel);
        if let Some(thumb) = self.thumb(panel) {
            let hot = c.zone(at, Act::Bar(panel.number));
            c.steps.round(Rect::new(at.x + 3, at.y, 4, at.h), look.field, 2);
            c.steps.round(thumb, if hot || self.dragged == Some(panel.number) { look.accent } else { look.muted }, 2);
        }
    }
    pub fn thumb(&self, panel: &Panel) -> Option<Rect> {
        let list = self.list(panel.number);
        let (whole, count) = (list.h - 4, panel.items.len() as i32);
        let high = (whole * panel.rows as i32 / count.max(1)).max(24);
        (panel.last_top() > 0).then(|| Rect::new(list.right() - 3, list.y + 2 + (whole - high) * panel.top as i32 / panel.last_top() as i32, 4, high))
    }
    fn status(&self, c: &mut Canvas, panel: &Panel) {
        let look = c.look;
        let list = self.list(panel.number);
        let at = Rect::new(list.x + 6, list.bottom(), list.w - 12, STATUS - 4);
        c.steps.fill(at, look.panel);
        c.line(at.x - 6, at.y, at.w + 12);
        let marked = panel.marked().count();
        let mut left = if panel.found.as_ref().map_or(panel.looking, |found| found.going) {
            format!("{} {}", c.say("finding"), panel.items.len())
        } else if panel.loading {
            c.say("reading").into()
        } else if !self.seek.is_empty() && panel.number == self.active {
            format!("{}…", self.seek)
        } else if marked > 0 {
            // Складываются размеры файлов: сколько занимает папка, заранее не известно. Отмечены одни папки — размера не пишем
            // совсем: «0 Б» было бы неправдой.
            let files = panel.marked().any(|item| !item.info.folder);
            let size = if files { format!("  ·  {}", self.size_text(panel.size_of_marked())) } else { String::new() };
            format!("{} {marked}{size}", c.say("marked"))
        } else {
            format!("{} {}", c.say("count"), panel.items.len())
        };
        if let Some(why) = panel.found.as_ref().and_then(|found| found.short) {
            left += &format!("  ·  {}", c.say(why));
        }
        if !panel.known {
            left.clear();
        }
        let ink = if marked > 0 { look.yellow } else { look.dim };
        let mut end = at.right();
        if let Some(free) = panel.free {
            end = c.right(SMALL, at.right() - 10, at.y + 1, at.h, &format!("{} {}", c.say("free"), self.size_text(u64::from(free) * 1024)), look.dim) - 10;
        }
        c.short(SMALL, Rect::new(at.x + 10, at.y + 1, end - at.x - 14, at.h), &left, ink);
    }
    /// Внизу — что можно сделать сейчас. На любую подсказку можно и нажать.
    ///
    /// ПОРЯДОК (решение пользователя 27.12.2026). Клавиши F идут по возрастанию номера. Две панели — это коммандер: там показаны
    /// клавиши F (F5 копирует, F6 переносит, F8 удаляет). Одна панель — проводник: там копируют и переносят через Ctrl+C, Ctrl+X
    /// и Ctrl+V, они и показаны. Сами клавиши работают в обоих видах; разница только в том, о каких напоминает подсказка.
    fn keys(&self, c: &mut Canvas) {
        let look = c.look;
        let at = Rect::new(0, self.size.1 - FOOT, self.size.0, FOOT);
        c.steps.fill(at, look.bg);
        // Открыт вопрос — подсказываем его клавиши: остальные сейчас не действуют.
        if let Some(dialog) = &self.dialog {
            return self.answers(c, dialog, at.y + 11);
        }
        let panel = &self.panels[self.active];
        // Показано только то, что сейчас можно сделать: на диске «только для чтения» подсказок о правке нет.
        let can = self.possible();
        // При двух панелях «открыть» стоит среди клавиш F — это F3; Enter открывает тоже, но в подсказках его нет: места мало.
        // В пустой папке открывать нечего.
        let mut list: Vec<(&str, &str, Op)> = Vec::new();
        if !self.two && can.contains(&Op::Open) {
            list.push(("Enter", "key.open", Op::Open));
        }
        if !panel.root() {
            list.push(("Backspace", "key.up", Op::Up));
        }
        if self.two {
            list.push(("Tab", "key.other", Op::Other));
        }
        let order: &[(&str, &str, Op)] = if self.two {
            &[
                ("F2", "key.name", Op::Rename),
                ("F3", "key.open", Op::Open),
                ("F5", "key.copy", Op::CopyOver),
                ("F6", "key.move", Op::MoveOver),
                ("F7", "key.new", Op::New),
                ("F8", "key.delete", Op::Delete),
                ("F9", "key.wall", Op::Wall),
            ]
        } else {
            &[
                ("Ctrl+C", "key.copy", Op::Copy),
                ("Ctrl+X", "key.cut", Op::Cut),
                ("Ctrl+V", "key.paste", Op::Paste),
                ("Ctrl+F", "key.find", Op::Find),
                ("F2", "key.name", Op::Rename),
                ("F7", "key.new", Op::New),
                ("F9", "key.wall", Op::Wall),
                ("Del", "key.delete", Op::Delete),
            ]
        };
        // Искать можно в любой папке. Подсказка нужна прежде всего на дисках библиотеки, и место для неё там есть: правки на них нет.
        let find = |op: &Op| *op == Op::Find && panel.shelf();
        list.extend(order.iter().copied().filter(|(_, _, op)| can.contains(op) || find(op)));
        // Сама подсказка: плашка клавиши (её слова и 14 точек полей), 8 точек, слова. Вокруг неё — поля, между соседями — зазор.
        // Поместиться должны все: если при обычных полях им тесно, ставим подсказки плотнее. Только когда не помогает и это,
        // последние остаются за краем окна.
        let inner: Vec<i32> = list.iter().map(|(key, text, _)| c.screen.width(SMALL, key) + c.screen.width(SMALL, c.say(text)) + 22).collect();
        let fits = |pad: i32, gap: i32| 12 + inner.iter().map(|inner| inner + pad + gap).sum::<i32>() - gap <= at.right() - 4;
        let (left, pad, gap) = if fits(16, 6) { (6, 16, 6) } else { (3, 6, 2) };
        let mut x = 12;
        for ((key, text, op), inner) in list.into_iter().zip(inner.iter().copied()) {
            let text = c.say(text);
            let wide = inner + pad;
            if x + wide > at.right() - 4 {
                break;
            }
            let place = Rect::new(x, at.y + 7, wide, 32);
            if c.zone(place, Act::Do(op)) {
                c.steps.round(place, look.hover, 8);
            }
            c.key(x + left, at.y + 11, key, text);
            x += wide + gap;
        }
    }

    /// Клавиши открытого вопроса: Enter — кнопка, которую он нажмёт, Tab — выбрать другую, Esc — отказаться.
    fn answers(&self, c: &mut Canvas, dialog: &Dialog, y: i32) {
        let (buttons, usual) = crate::buttons(dialog);
        let mut x = 15;
        if let Some((key, _)) = self.pick.or(usual).and_then(|number| buttons.get(number)) {
            x = c.key(x, y, "Enter", c.say(key));
        }
        if buttons.len() > 1 {
            x = c.key(x, y, "Tab", c.say("key.button"));
        }
        // Единственную кнопку нажмут обе клавиши: о ней уже сказано.
        if let Some((key, _)) = buttons.iter().rev().find(|(_, act)| *act == Act::No).filter(|_| buttons.len() > 1 || usual.is_none() && self.pick.is_none()) {
            c.key(x, y, "Esc", c.say(key));
        }
    }

    // ---- Вопросы ----

    pub fn dialog_place(&self, dialog: &Dialog) -> Rect {
        let high = match dialog {
            Dialog::Name { .. } | Dialog::Unpack { .. } | Dialog::Pack { .. } | Dialog::Get { .. } | Dialog::Mask(_) | Dialog::Find(_) => 196,
            Dialog::Category(chosen) => 336 + if chosen.folder { 42 } else { 0 },
            _ => 186,
        };
        let wide = match dialog {
            Dialog::Category(_) => CATEGORY,
            Dialog::DiskBusy(_) => self.size.0.min(600),
            _ => 500,
        };
        Rect::new((self.size.0 - wide) / 2, (self.size.1 - high) / 2 - 20, wide, high)
    }
    /// Вопрос «Категория»: два списка, у папки — ещё и галочка «для всех». Числа — из `design/DESIGN.md`.
    fn category(&self, c: &mut Canvas, chosen: &Category, plate: Rect) {
        let look = c.look;
        let (left, right) = (plate.x + 24, plate.right() - 24);
        let row = |middle: i32| Rect::new(left, plate.y + middle - 19, right - left, 38);
        let icon = if chosen.folder { &icons::FOLDER } else { os::passport::app_icon(&chosen.theme, chosen.evo != 0) };
        c.icon(icon, left, plate.y + 28, 24, None);
        let folder = if chosen.folder { format!("{} ", c.say("category.folder")) } else { String::new() };
        let head = Rect { x: left + 38, w: right - left - 78, ..row(40) };
        c.short(LABEL, head, &format!("{} {folder}{}", c.say("category.title"), chosen.name), look.ink);
        c.short(BODY, Rect { x: left + 38, w: right - left - 38, ..row(68) }, &chosen.about(c.words), look.dim);
        let close = Rect::new(right - 32, plate.y + 24, 32, 32);
        if c.zone(close, Act::No) {
            c.steps.round(close, look.hover, 8);
        }
        c.icon(&icons::CLOSE, close.x + 8, close.y + 8, 16, Some(look.dim));
        let lists = [
            ("category.theme", Act::Theme, category::theme_name(c.words, &chosen.theme)),
            ("category.genre", Act::Genre, category::genre_name(c.words, &chosen.genre)),
        ];
        for (number, (label, act, value)) in lists.into_iter().enumerate() {
            let field = category_field(plate, number == 1);
            c.text(BODY, left, field.y, field.h, c.say(label), look.ink);
            // У «Остального» жанров нет: выбирать не из чего.
            let able = act == Act::Theme || !chosen.genres().is_empty();
            let hot = able && c.zone(field, act);
            c.steps.round(field, if hot { look.hover } else { look.lift }, 9);
            c.short(BODY, Rect { x: field.x + 16, w: field.w - 52, ..field }, &value, if able { look.ink } else { look.muted });
            c.icon(&icons::DOWN, field.right() - 27, field.y + 11, 16, Some(if able { look.ink } else { look.muted }));
        }
        let mut middle = 225;
        if chosen.folder {
            let tick = Rect::new(left, plate.y + middle - 11, 22, 22);
            let hot = c.zone(Rect { h: 30, y: tick.y - 4, ..row(middle) }, Act::All);
            c.steps.round(
                tick,
                if chosen.all {
                    look.accent
                } else if hot {
                    look.hover
                } else {
                    look.field
                },
                6,
            );
            if chosen.all {
                c.icon(&icons::TICK, tick.x + 2, tick.y + 2, 18, Some(look.deep));
            } else {
                c.steps.border(tick, look.edge, 6);
            }
            c.short(BODY, Rect { x: left + 32, w: right - left - 32, ..row(middle) }, &format!("{} {}", c.say("category.all"), chosen.count), look.ink);
            middle += 42;
        }
        let note = c.say(if chosen.folder { "category.notes" } else { "category.note" });
        let font = if c.screen.width(BODY, note) > right - left { SMALL } else { BODY };
        c.short(font, row(middle), note, look.dim);
        let half = (right - left - 10) / 2;
        let save = Rect::new(left, plate.bottom() - 62, half, 38);
        c.zone(save, Act::Yes);
        c.steps.round(save, look.accent, 9);
        c.center(BODY, save.inside(4), c.say("category.save"), look.deep);
        let cancel = save.moved(half + 10, 0);
        let hot = c.zone(cancel, Act::No);
        c.steps.round(cancel, if hot { look.hover } else { look.lift }, 9);
        c.center(BODY, cancel.inside(4), c.say("no"), look.ink);
        if let Some(number) = self.pick {
            ring(c, if number == 0 { save } else { cancel });
        }
    }
    fn dialog(&self, c: &mut Canvas, dialog: &Dialog) {
        let look = c.look;
        let plate = self.dialog_place(dialog);
        let body = plate.inside(22);
        c.steps.round(plate.inside(1), look.pop, 13);
        let title = Rect { h: 30, ..body };
        let line = |number: i32| Rect::new(body.x, body.y + 40 + number * 28, body.w, 28);
        let warning = |c: &mut Canvas, heading: &str, first: &str, second: &str| {
            c.icon(&icons::WARNING, body.x, body.y + 2, 24, None);
            c.short(LABEL, Rect { x: body.x + 36, w: body.w - 36, ..title }, heading, look.ink);
            c.short(BODY, line(0), first, look.soft);
            c.short(BODY, line(1), second, look.dim);
        };
        match dialog {
            Dialog::Category(chosen) => return self.category(c, chosen, plate),
            Dialog::Name { old, line: text, trouble } => {
                c.short(LABEL, title, c.say(if old.is_some() { "rename.title" } else { "new.title" }), look.ink);
                field(c, text, body);
                if let Some(key) = trouble {
                    c.short(BODY, Rect::new(body.x, body.y + 84, body.w, 26), c.say(key), look.red);
                }
            }
            // Папка, куда распаковать, или новый архив: имя подсказываем сами, а встанет это рядом с тем, что выбрали.
            // Так же спрашиваем адрес, с которого скачать файл.
            Dialog::Unpack { line: text, trouble, .. } | Dialog::Pack { line: text, trouble, .. } | Dialog::Get { line: text, trouble, .. } => {
                let (key, folder) = match dialog {
                    Dialog::Unpack { archive, .. } => ("unpack.title", crate::work::parent(archive)),
                    Dialog::Get { folder, .. } => ("get.title", folder.as_str()),
                    _ => ("pack.title", self.panels[self.active].path.as_str()),
                };
                c.short(LABEL, title, c.say(key), look.ink);
                field(c, text, body);
                let note = trouble.map_or_else(|| format!("{} {}", c.say("into"), self.shown_path(folder)), |key| c.say(key).into());
                c.short(BODY, Rect::new(body.x, body.y + 84, body.w, 26), &note, if trouble.is_some() { look.red } else { look.dim });
            }
            Dialog::Delete(paths) => {
                c.short(LABEL, title, c.say("delete.title"), look.ink);
                let text = match paths.as_slice() {
                    [one] => String::from(crate::work::name_of(one)),
                    many => format!("{} {}", c.say("marked"), many.len()),
                };
                c.short(BODY, line(0), &text, look.ink);
                c.short(BODY, line(1), c.say(if self.panels[self.active].shelf() { "delete.shelf" } else { "delete.text" }), look.dim);
            }
            Dialog::Mask(text) => {
                c.short(LABEL, title, c.say("mask.title"), look.ink);
                field(c, text, body);
                c.short(BODY, Rect::new(body.x, body.y + 84, body.w, 26), c.say("mask.text"), look.dim);
            }
            // Поиск: что искать. Окно то же, что у маски: поле, под ним — как писать.
            Dialog::Find(text) => {
                c.short(LABEL, title, c.say("find.title"), look.ink);
                field(c, text, body);
                c.short(
                    BODY,
                    Rect::new(body.x, body.y + 84, body.w, 26),
                    c.say(if self.panels[self.active].shelf() { "find.shelf" } else { "find.text" }),
                    look.dim,
                );
            }
            // Вопрос перед копированием и переносом: что и куда. Enter — «Да», Esc — «Нет».
            Dialog::Start(copy) => {
                // У ссылки два имени, как их назвал пользователь: в коммандере — «ссылка», в проводнике — «ярлык».
                let key = match (copy.link, copy.moving, self.two) {
                    _ if copy.unpack => "unpack.start",
                    (true, _, true) => "link.title",
                    (true, _, false) => "shortcut.title",
                    (_, true, _) => "move.title",
                    _ => "copy.title",
                };
                c.short(LABEL, title, c.say(key), look.ink);
                let text = match copy.from.as_slice() {
                    [one] => String::from(crate::work::name_of(one)),
                    many => format!("{} {}", c.say("marked"), many.len()),
                };
                c.short(BODY, line(0), &text, look.ink);
                c.short(BODY, line(1), &format!("{} {}", c.say("into"), self.shown_path(&copy.to)), look.dim);
            }
            Dialog::Exists(copy, same) => {
                let key = match (same.files, same.folders) {
                    (1, 0) => "exists.file",
                    (0, 1) => "exists.folder",
                    (_, 0) => "exists.files",
                    (0, _) => "exists.folders",
                    _ => "exists.both",
                };
                c.short(LABEL, title, c.say(key), look.ink);
                let count = same.files + same.folders;
                // Занято одно имя — называем его: «совпало имён: 1» не говорит, что именно заменится.
                if count == 1 && !same.name.is_empty() {
                    c.short(BODY, line(0), &same.name, look.ink);
                    c.short(BODY, line(1), &format!("{} {}", c.say("into"), self.shown_path(&copy.to)), look.dim);
                } else {
                    c.short(BODY, line(0), &format!("{} {count}", c.say(if copy.unpack { "exists.unpack" } else { "exists.text" })), look.soft);
                }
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
            }
            Dialog::Message(key, more) => {
                let heading = c.say(if key.starts_with("error.part") { "part.title" } else { "error.title" });
                let first = c.say(key);
                warning(c, heading, first, more);
            }
            Dialog::DiskBusy(text) => {
                let mut lines = text.lines();
                warning(c, lines.next().unwrap_or_default(), lines.next().unwrap_or_default(), lines.next().unwrap_or_default());
            }
        }
        // Главная кнопка — слева от остальных, все прижаты вправо. Ярче та, которую нажмёт Enter; выбранная клавишами ещё и обведена.
        let (buttons, usual) = crate::buttons(dialog);
        let now = self.pick.or(usual);
        let mut x = body.right();
        for (number, (key, act)) in buttons.into_iter().enumerate().rev() {
            let text = c.say(key);
            let wide = c.screen.width(BODY, text).max(60) + 32;
            x -= wide;
            let at = Rect::new(x, body.bottom() - 36, wide, 36);
            c.button(at, text, act, now == Some(number));
            if self.pick == Some(number) {
                ring(c, at);
            }
            x -= 10;
        }
    }

    // ---- Числа ----

    /// «12,3 КБ».
    pub fn size_text(&self, size: u64) -> String {
        self.words.size(size)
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
/// Поле ввода вопроса: на него нажимают, чтобы поставить курсор.
fn field(c: &mut Canvas, line: &Line, body: Rect) {
    let at = Rect::new(body.x, body.y + 38, body.w, 44);
    c.zone(at, Act::Line);
    line.draw(c, at, true);
}
/// Обводка кнопки, которую выбрали клавишами: такая же, как в «Настройках».
fn ring(c: &mut Canvas, at: Rect) {
    c.steps.border(at.inside(-3), c.look.accent, 11);
    c.steps.border(at.inside(-4), c.look.accent, 12);
}
