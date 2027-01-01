//! «Пуск»: программы, вкладки «Настроек», открытые окна и поиск по всему сразу.
use crate::{
    canvas::{Act, Canvas},
    census::{self, Census},
    options::{self, TABS},
    popup::{Extra, beside},
    shelf::{self, Place},
    widgets::{self, Facts},
};
use os::{
    alloc::{format, string::String, vec::Vec},
    icons::{self, Icon},
    passport::Passport,
    screen::*,
    ui::Field,
    words::Words,
};

const START: (i32, i32) = (680, 612);
/// Сколько по высоте занимают поле поиска сверху и страницы снизу: остальное — программам.
const AROUND: i32 = 164;

/// Высота плиты. Она одна на всех страницах и не зависит от набранного слова: иначе ряд страниц внизу и поле поиска уезжали бы
/// из-под указателя, и второй щелчок попадал бы мимо.
fn high(size: (i32, i32)) -> i32 {
    START.1.min(size.1 - 80)
}

/// Страница «Пуска»: что показано под полем поиска, пока в нём пусто.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum View {
    Programs,
    Settings,
    /// Открытые окна. Там, где нет панели с их кнопками, это единственный список открытого: по нему к окну и переходят.
    Windows,
    /// Всё, что лежит на дисках: файлы и программы по видам. Открывают это «Файлы».
    Library,
}

/// `top` — сколько строк прокручено вверх: программ, окон или найденного.
pub fn start(c: &mut Canvas, facts: &Facts, extra: &Extra, view: View, query: &str, top: usize) -> Rect {
    let plate = beside(extra.from, START.0, high(extra.size), extra.size);
    c.plate(plate, 16);
    let look = c.look;
    let field = Rect::new(plate.x + 20, plate.y + 20, plate.w - 40, 44);
    c.field(Field { search: true, hint: c.say("search"), ..Field::new(field, query, true) }); // пока «Пуск» открыт, печатают в него

    let page = Rect::new(plate.x + 20, field.bottom() + 16, plate.w - 40, plate.h - AROUND);
    if !query.is_empty() {
        results(c, facts, extra, page, query, top);
    } else {
        match view {
            View::Programs => programs(c, extra, page, top),
            View::Settings => tabs(c, extra, page),
            View::Windows => windows(c, facts, page, top),
            View::Library => library(c, extra.census, page),
        }
    }

    // Внизу — четыре страницы. Рядом с «Открытыми» — сколько их: видно, не открывая.
    let foot = plate.bottom() - 60;
    c.line(plate.x + 20, foot, plate.w - 40);
    let count = facts.windows.len();
    let opened = if count > 0 { format!("{} ({count})", c.say("opened")) } else { c.say("opened").into() };
    let tabs = [
        (c.say("apps").into(), Act::Applications, view == View::Programs),
        (opened, Act::Opened, view == View::Windows),
        (c.say("library").into(), Act::Library, view == View::Library),
        (c.say("settings").into(), Act::Settings, view == View::Settings),
    ];
    let whole = Rect::new(plate.x + 20, foot + 10, 508, 40);
    c.steps.round(whole, look.field, 10);
    c.steps.border(whole, look.line, 10);
    let (inset, gap) = (3, 2);
    let edge = |number: i32| whole.x + inset + (whole.w - 2 * inset + gap) * number / tabs.len() as i32;
    for (number, (text, act, on)) in tabs.iter().enumerate() {
        let (left, right) = (edge(number as i32), edge(number as i32 + 1) - gap);
        let tab = Rect::new(left, whole.y + inset, right - left, whole.h - 2 * inset);
        let hot = c.zone(tab, act.clone());
        if *on || hot {
            c.steps.round(tab, if *on { look.lift } else { look.hover }, 8);
        }
        if *on {
            c.steps.round(Rect::new((left + right - 24) / 2, tab.bottom() - 2, 24, 2), look.accent, 1);
        }
        c.center(BODY, tab, &c.screen.fit(BODY, text, tab.w - 8), if *on || hot { look.ink } else { look.soft });
    }
    // Набрано — Esc сначала стирает набранное, и только потом закрывает «Пуск».
    let close = c.say(if query.is_empty() { "hint.close" } else { "hint.clear" });
    let wide = c.screen.width(SMALL, "Esc") + 14 + 8 + c.screen.width(SMALL, close);
    c.key(plate.right() - 20 - wide, foot + 18, "Esc", close);
    plate
}
/// Полоска справа: где мы и сколько ещё.
fn bar(c: &mut Canvas, page: Rect, top: usize, seen: usize, all: usize) {
    if all > seen {
        let (top, seen, all) = (top as i32, seen as i32, all as i32);
        let track = Rect::new(page.right() + 8, page.y, 4, page.h);
        c.steps.round(track, c.look.field, 2);
        c.steps.round(Rect::new(track.x, track.y + track.h * top / all, 4, track.h * seen / all), c.look.muted, 2);
    }
}

// ---- Программы ----

struct Tile {
    icon: Icon,
    name: String,
    /// Чего ей не хватает: «нет диска». Такая стоит бледной.
    note: Option<&'static str>,
    /// Слова, по которым её тоже ищут, строчными буквами.
    words: String,
    /// Что это — справа от находки.
    kind: String,
    act: Act,
}
/// Строка страницы. Прокручивают её строками: заголовок группы — тоже строка.
enum Line {
    Head { group: String, count: usize, folded: bool },
    Tiles(Vec<Tile>),
}
struct Page {
    lines: Vec<Line>,
    high: i32,
    /// Высота ряда плиток: без заголовков им просторнее.
    row: i32,
}
/// Плиток в ряду и высота заголовка.
const COLUMNS: usize = 4;
const HEAD: i32 = 34;

impl Page {
    fn tall(&self, line: &Line) -> i32 {
        if matches!(line, Line::Head { .. }) { HEAD } else { self.row }
    }
    /// Сколько строк видно, если первая — `top`.
    fn seen(&self, top: usize) -> usize {
        let mut left = self.high;
        let mut fits = |line: &&Line| {
            left -= self.tall(line);
            left >= 0
        };
        self.lines[top..].iter().take_while(&mut fits).count()
    }
    /// На сколько строк можно прокрутить.
    fn hidden(&self) -> usize {
        (0..self.lines.len()).find(|&top| top + self.seen(top) == self.lines.len()).unwrap_or(0)
    }
    fn add(&mut self, tiles: Vec<Tile>) {
        let mut tiles = tiles.into_iter().peekable();
        while tiles.peek().is_some() {
            self.lines.push(Line::Tiles(tiles.by_ref().take(COLUMNS).collect()));
        }
    }
}
/// Программы самой ОС: они есть всегда и стоят первыми.
fn own(words: &Words) -> Vec<Tile> {
    ["files", "console", "wc", "music"].map(|name| built_in(words, name)).into()
}
fn built_in(words: &Words, name: &str) -> Tile {
    let (icon, key, act) = widgets::program(name);
    let tags = words.maybe(&format!("tags.{key}")).unwrap_or("").to_lowercase();
    Tile { icon, name: words.say(key).into(), note: None, words: tags, kind: words.say("kind.app").into(), act }
}
fn tile(words: &Words, extra: &Extra, tile: &shelf::Tile) -> Tile {
    let note = match tile.place {
        Place::Here => None,
        Place::NoDisk => Some(words.say("note.disk")),
        Place::Gone => Some(words.say("note.gone")),
    };
    let (theme, genre) = sort(extra, tile.app);
    let papers = extra.shelf.papers(&tile.app.path).map_or(String::new(), Passport::words).to_lowercase();
    let (evo, kinds) = (tile.app.evo() != 0, census::kinds(words, &theme, &genre));
    let kind = census::what(words, evo, &theme, &genre);
    Tile {
        icon: extra.shelf.icon(&tile.app.path, &theme),
        name: extra.shelf.name(words, tile.app),
        note,
        words: papers + "\n" + &kinds,
        kind,
        act: Act::Play(tile.app.path.clone()),
    }
}
/// Категория и жанр программы: как их знает библиотека, а пока она молчит — как написано в паспорте.
pub fn sort(extra: &Extra, app: &shelf::App) -> (String, String) {
    match extra.census.of(&app.path) {
        Some(known) => (known.theme.clone(), known.genre.clone()),
        None => (app.theme().into(), extra.shelf.papers(&app.path).map_or("", |papers| papers.get("genre")).into()),
    }
}
/// Подсказка у плитки: что это, откуда она и где лежит.
pub fn about(words: &Words, extra: &Extra, path: &str) -> Option<String> {
    let app = extra.shelf.app(path)?;
    let (theme, genre) = sort(extra, app);
    let what = census::what(words, app.evo() != 0, &theme, &genre).replace(" Evo", "");
    let how = match app.evo() {
        0 => {
            let version = extra.shelf.papers(path).map_or("", |papers| papers.get("version"));
            let version = if version.is_empty() { String::new() } else { format!(" · {} {version}", words.say("app.version")) };
            format!("{}{version}", words.say("app.program"))
        }
        kind => format!("{} · {}", words.say("evo.program"), words.say(&format!("evo.file.{kind}"))),
    };
    Some(format!("{what}\n{how}\n{}", census::place(words, path)))
}
fn page(words: &Words, extra: &Extra, high: i32) -> Page {
    let shelf = extra.shelf;
    let all = shelf.tiles();
    let tiles = |list: &mut dyn Iterator<Item = &shelf::Tile>| list.map(|one| tile(words, extra, one)).collect::<Vec<_>>();
    // Порядок — по тем именам, которые видны: на разных языках он разный.
    let sorted = |list: &mut dyn Iterator<Item = &shelf::Tile>| {
        let mut all = tiles(list);
        all.sort_by_cached_key(|one| one.name.to_lowercase());
        all
    };
    if !shelf.grouped() {
        let mut page = Page { lines: Vec::new(), high, row: high / 3 };
        page.add(own(words).into_iter().chain(sorted(&mut all.iter())).collect());
        return page;
    }
    let mut page = Page { lines: Vec::new(), high, row: 92 };
    page.add(own(words));
    let mut group = |group: String, tiles: Vec<Tile>| {
        let folded = shelf.folded(&group);
        page.lines.push(Line::Head { group, count: tiles.len(), folded });
        if !folded {
            page.add(tiles);
        }
    };
    let last = shelf.last();
    if !last.is_empty() {
        group(shelf::LAST.into(), tiles(&mut last.iter()));
    }
    for name in shelf.groups() {
        let inside = sorted(&mut all.iter().filter(|one| one.group == name));
        group(name, inside);
    }
    page
}
/// На сколько строк можно прокрутить страницу `view`, а когда набрано слово — найденное.
pub fn hidden(words: &Words, facts: &Facts, extra: &Extra, query: &str, view: View) -> usize {
    let high = high(extra.size) - AROUND;
    if !query.is_empty() {
        return last(&find(words, facts, extra, query), high);
    }
    match view {
        View::Programs => page(words, extra, high).hidden(),
        View::Settings | View::Library => 0,
        View::Windows => facts.windows.len().saturating_sub((high / PITCH) as usize),
    }
}
/// Текст, который обрежется, если не поместится. Ответ — где он кончился.
fn put(c: &mut Canvas, font: u32, at: Rect, text: &str, color: u32) -> i32 {
    let text = c.screen.fit(font, text, at.w);
    c.text(font, at.x, at.y, at.h, &text, color);
    at.x + c.screen.width(font, &text)
}
/// Заголовок страницы: слова и черта до правого края. Поля — по 12 от текста и от черты до поля поиска.
fn heading(c: &mut Canvas, at: Rect, y: i32, text: &str) -> i32 {
    let look = c.look;
    c.text(BODY, at.x + 12, y, HEAD, text, look.soft);
    let from = at.x + 12 + c.screen.width(BODY, text) + 12;
    c.line(from, y + HEAD / 2, at.right() - 13 - from);
    y + HEAD
}
fn programs(c: &mut Canvas, extra: &Extra, at: Rect, top: usize) {
    let look = c.look;
    let page = page(c.words, extra, at.h);
    let top = top.min(page.hidden());
    let seen = page.seen(top);
    bar(c, at, top, seen, page.lines.len());
    let wide = at.w / COLUMNS as i32;
    let mut y = at.y;
    for line in &page.lines[top..top + seen] {
        match line {
            Line::Head { group, count, folded } => {
                let whole = Rect::new(at.x, y, at.w, HEAD).inside(2);
                // «Все · 124»: на дисках таких программ больше, чем стоит здесь. Это своя кнопка, а не часть заголовка: он сворачивает группу.
                let all = if group.starts_with('=') { 0 } else { extra.census.theme(group) };
                let link = (all > *count).then(|| format!("{} · {all}", c.say("library.all")));
                let wide = link.as_ref().map_or(0, |link| c.screen.width(BODY, link) + 40);
                let row = Rect { w: whole.w - wide, ..whole };
                if c.zone(row, Act::Fold(group.clone())) {
                    c.steps.round(row, look.hover, 8);
                }
                c.icon(if *folded { &icons::RIGHT } else { &icons::DOWN }, row.x + 8, row.y + 7, 16, Some(look.dim));
                let name = shelf::title(c.words, group);
                let mut end = put(c, BODY, Rect::new(row.x + 32, row.y, row.w - 90, row.h), &name, look.soft) + 12;
                if *folded {
                    end = put(c, SMALL, Rect::new(end, row.y, 60, row.h), &format!("{count}"), look.dim) + 12;
                }
                let mut right = at.right() - 13;
                if let Some(link) = link {
                    let button = Rect::new(row.right(), whole.y, wide, whole.h);
                    let hot = c.zone(button, Act::Files(format!("/programs/Categories/{}", capital(group))));
                    if hot {
                        c.steps.round(button, look.hover, 8);
                    }
                    c.icon(&icons::RIGHT, at.right() - 24, row.y + 7, 16, Some(look.accent));
                    right = c.right(BODY, at.right() - 30, row.y, row.h, &link, look.accent) - 12;
                }
                c.line(end, row.y + row.h / 2, right - end);
            }
            Line::Tiles(tiles) => {
                for (place, one) in tiles.iter().enumerate() {
                    let cell = Rect::new(at.x + place as i32 * wide + 4, y, wide - 8, page.row);
                    // Тесный ряд — значок поменьше.
                    let (tile, size, middle) =
                        if page.row > 110 { (Rect { y: y + 4, h: page.row - 8, ..cell }, 48, 40) } else { (Rect { h: page.row - 10, ..cell }, 38, 27) };
                    if c.zone(tile, one.act.clone()) {
                        c.steps.round(tile, look.hover, if page.row > 110 { 12 } else { 10 });
                    }
                    c.icon(one.icon, tile.x + (tile.w - size) / 2, y + middle - size / 2, size, one.note.map(|_| look.muted));
                    let name = Rect::new(tile.x + 4, y + if page.row > 110 { 66 } else { 47 }, tile.w - 8, 24);
                    c.center(BODY, name, &one.name, if one.note.is_some() { look.muted } else { look.ink });
                    if let Some(note) = one.note {
                        c.center(SMALL, Rect { h: 18, ..name.moved(0, 22) }, note, look.dim);
                    }
                }
            }
        }
        y += page.tall(line);
    }
}

// ---- Библиотека ----

/// Имя папки на диске «Программы»: `games` — это `/programs/Categories/Games`.
fn capital(theme: &str) -> String {
    let mut letters = theme.chars();
    letters.next().map_or(String::new(), |first| first.to_uppercase().chain(letters).collect())
}
/// Число, которое легко прочесть: «1 204».
fn number(count: usize) -> String {
    let digits = format!("{count}");
    let first = digits.len() % 3;
    let mut parts: Vec<&str> = if first > 0 { [&digits[..first]].into() } else { Vec::new() };
    parts.extend((first..digits.len()).step_by(3).map(|at| &digits[at..at + 3]));
    parts.join("\u{A0}")
}
/// Три части: файлы по видам, программы этой ОС и самой Evo, программы по категориям. Каждая кнопка открывает своё место в «Файлах».
fn library(c: &mut Canvas, census: &Census, at: Rect) {
    /// Две широкие кнопки, заголовки и промежутки: остальное — трём рядам плиток.
    const FIXED: i32 = 3 * HEAD + 4 + 48 + 12;
    let look = c.look;
    let row = ((at.h - FIXED + 8) / 3).min(104);
    let unknown = census.looking && census.programs.is_empty();
    let say = |count: usize| if unknown { String::from("…") } else { number(count) };
    let tiles = |c: &mut Canvas, y: i32, items: &[(Icon, &str, usize, String)]| {
        let (size, wide) = (if row >= 96 { 38 } else { 30 }, at.w / COLUMNS as i32);
        for (place, (icon, name, count, path)) in items.iter().enumerate() {
            let tile = Rect::new(at.x + place as i32 * wide + 4, y, wide - 8, row - 8);
            // Пустой категории на дисках нет: открывать нечего.
            let empty = *count == 0;
            if !empty && c.zone(tile, Act::Files(path.clone())) {
                c.steps.round(tile, look.hover, 10);
            }
            c.icon(icon, tile.x + (tile.w - size) / 2, y + 6, size, empty.then_some(look.muted));
            let name_at = Rect::new(tile.x + 2, y + 6 + size, tile.w - 4, 24);
            c.center(BODY, name_at, name, if empty { look.muted } else { look.ink });
            let gap = if row >= 96 { 22 } else { 19 };
            c.center(SMALL, Rect { h: 20, ..name_at.moved(0, gap + 2) }, &say(*count), if empty { look.muted } else { look.dim });
        }
        y + row
    };
    let [music, pictures, video, documents] = census.files.map(|count| count as usize);
    let y = heading(c, at, at.y, c.say("library.files"));
    let y = tiles(
        c,
        y,
        &[
            (&icons::MUSIC, c.say("music"), music, "/media/Music".into()),
            (&icons::PICTURE, c.say("disk.pictures"), pictures, "/pictures".into()),
            (&icons::MOVIE, c.say("shelf.video"), video, "/media/Video".into()),
            (&icons::TEXT, c.say("disk.documents"), documents, "/documents".into()),
        ],
    );
    let y = heading(c, at, y, c.say("library.programs")) + 4;
    let evo = census.evo();
    let half = (at.w - 12) / 2;
    for (place, (name, count, path)) in
        [("library.os31", census.programs.len() - evo, "/programs/OS31"), ("library.evo", evo, "/programs/Evo")].into_iter().enumerate()
    {
        let button = Rect::new(at.x + place as i32 * (half + 12), y, half, 48);
        let hot = c.zone(button, Act::Files(path.into()));
        c.steps.round(button, if hot { look.hover } else { look.field }, 9);
        c.steps.border(button, look.line, 9);
        c.icon(if place == 0 { &icons::OS31_SET } else { &icons::EVO_SET }, button.x + 14, button.y + 8, 32, None);
        let end = c.right(BODY, button.right() - 16, button.y, button.h, &say(count), look.soft);
        c.short(BODY, Rect::new(button.x + 55, button.y, end - button.x - 67, button.h), c.say(name), look.ink);
    }
    let y = heading(c, at, y + 48 + 12, c.say("library.themes"));
    let names: Vec<String> = shelf::THEMES.iter().map(|(theme, _)| shelf::title(c.words, theme)).collect();
    let all: Vec<_> = shelf::THEMES
        .iter()
        .zip(&names)
        .map(|((theme, icon), name)| (*icon, name.as_str(), census.theme(theme), format!("/programs/Categories/{}", capital(theme))))
        .collect();
    let y = tiles(c, y, &all[..COLUMNS]);
    tiles(c, y, &all[COLUMNS..]);
}

// ---- Настройки ----

/// Те же вкладки, что в самом окне, в две колонки: первая половина — слева, сверху вниз.
fn tabs(c: &mut Canvas, extra: &Extra, page: Rect) {
    let look = c.look;
    let rows = TABS.len().div_ceil(2);
    let (wide, high) = (page.w / 2, page.h / rows as i32);
    for (place, tab) in TABS.iter().enumerate() {
        let tile = Rect::new(page.x + (place / rows) as i32 * wide, page.y + (place % rows) as i32 * high, wide, high).inside(2);
        if c.zone(tile, Act::Option(tab.name)) {
            c.steps.round(tile, look.hover, 10);
        }
        c.icon(tab.icon, tile.x + 14, tile.y + (tile.h - 30) / 2, 30, None);
        c.short(LABEL, Rect::new(tile.x + 60, tile.y, tile.w - 70, tile.h), extra.options.say(tab.title), look.ink);
    }
}

// ---- Открытые окна ----

/// Строка на каждое окно, в том порядке, в каком их открыли, — так же стоят их кнопки на панели. Нажали на строку —
/// окно выходит вперёд, а «Пуск» закрывается; крестик справа закрывает само окно, и «Пуск» остаётся: вдруг закрыть
/// надо несколько. Свёрнутое окно стоит бледным, у того, что впереди, — метка слева.
fn windows(c: &mut Canvas, facts: &Facts, page: Rect, top: usize) {
    let look = c.look;
    let mut all: Vec<&Window> = facts.windows.iter().collect();
    all.sort_by_key(|window| window.number);
    let seen = (page.h / PITCH) as usize;
    if all.is_empty() {
        c.center(LABEL, Rect::new(page.x, page.y, page.w, 80), c.say("opened.none"), look.dim);
    }
    let top = top.min(all.len().saturating_sub(seen));
    bar(c, page, top, seen, all.len());
    for (place, window) in all.into_iter().skip(top).take(seen).enumerate() {
        let whole = Rect::new(page.x, page.y + place as i32 * PITCH, page.w, PITCH - 4);
        // Строка и крестик — две кнопки рядом, не одна поверх другой: нажатие на крестик окно не показывает.
        let shut = Rect::new(whole.right() - 44, whole.y, 44, whole.h);
        let row = Rect { w: whole.w - 48, ..whole };
        let hot = c.zone(row, Act::Raise(window.number));
        if hot {
            c.steps.round(row, look.accent, 9);
        }
        let deep = hot.then_some(look.deep);
        if window.front {
            c.steps.round(Rect::new(row.x + 3, row.y + 12, 3, row.h - 24), deep.unwrap_or(look.accent), 1);
        }
        c.icon(widgets::window_icon(window), row.x + 14, row.y + (row.h - 24) / 2, 24, deep);
        let ink = if window.hidden { look.dim } else { look.ink };
        let mut name = Rect::new(row.x + 52, row.y, row.w - 64, row.h);
        if window.hidden {
            let note = c.right(BODY, row.right() - 12, row.y, row.h, c.say("opened.hidden"), deep.unwrap_or(look.dim));
            name.w = note - name.x - 12;
        }
        c.short(LABEL, name, &window.title, deep.unwrap_or(ink));
        let over = c.zone(shut, Act::Shut(window.number));
        if over {
            c.steps.round(shut, look.hover, 9);
        }
        c.icon(&icons::CLOSE, shut.x + (shut.w - 16) / 2, shut.y + (shut.h - 16) / 2, 16, Some(if over { look.red } else { look.dim }));
    }
}

// ---- Поиск ----

pub struct Found {
    icon: Icon,
    name: String,
    /// Где это лежит — после имени, бледно.
    place: String,
    /// Что это такое — справа, бледно.
    kind: String,
    act: Act,
}
/// Строка найденного.
pub enum Answer {
    Head(String),
    One(Found),
}
impl Answer {
    fn tall(&self) -> i32 {
        if matches!(self, Answer::Head(_)) { HEAD } else { PITCH }
    }
}
/// Найти среди программ, окон, значков стола и настроек. Сначала то, что с этих букв начинается, потом то, внутри чего они есть, потом то, у чего нужное
/// слово — в тегах, в жанре или в пояснении. Ниже — программы с дисков, которых в «Пуске» нет.
pub fn find(words: &Words, facts: &Facts, extra: &Extra, query: &str) -> Vec<Answer> {
    let wanted = options::plain(query);
    let mut found: Vec<(u8, Found)> = Vec::new();
    let mut add = |icon, name: String, tags: &str, kind: String, act| {
        if let Some(rank) = options::rank(&wanted, &name, tags) {
            found.push((rank, Found { icon, name, place: String::new(), kind, act }));
        }
    };
    for one in own(words).into_iter().chain([built_in(words, "settings")]).chain(extra.shelf.tiles().iter().map(|one| tile(words, extra, one))) {
        add(one.icon, one.name, &one.words, one.kind, one.act);
    }
    for window in &facts.windows {
        add(widgets::window_icon(window), window.title.clone(), "", words.say("kind.window").into(), Act::Raise(window.number));
    }
    for item in &facts.icons {
        add(item.icon(), item.title(words), "", words.say(if item.volume { "kind.disk" } else { "kind.desk" }).into(), Act::Open(item.path.clone()));
    }
    let options = extra.options;
    for (rank, number, row) in options::search(query, options) {
        let tab = &TABS[number];
        let (name, kind, open) = if row.is_empty() { (tab.title, words.say("kind.set"), tab.name) } else { (row, options.say(tab.title), row) };
        found.push((rank, Found { icon: tab.icon, name: options.say(name).into(), place: String::new(), kind: kind.into(), act: Act::Option(open) }));
    }
    found.sort_by_key(|(rank, _)| *rank);
    // «Музыка» стоит в «Пуске» своей плиткой, хотя и лежит на диске ОС.
    let shown = |path: &str| extra.shelf.shows(path) || shelf::system(path) && path.ends_with("/Music.app");
    let mut total = 0;
    let more: Vec<Found> = extra
        .census
        .find(words, &wanted)
        .into_iter()
        .filter(|program| !shown(&program.path))
        .inspect(|_| total += 1)
        .enumerate()
        .filter(|(number, _)| *number < MOST)
        .map(|(_, program)| {
            let kind = census::what(words, program.evo(), &program.theme, &program.genre);
            Found {
                icon: extra.shelf.icon(&program.path, &program.theme),
                name: program.title.clone(),
                place: census::place(words, &program.path),
                kind,
                act: Act::Open(program.path.clone()),
            }
        })
        .collect();
    let mut all = Vec::new();
    if !more.is_empty() && !found.is_empty() {
        all.push(Answer::Head(words.say("found.here").into()));
    }
    // Нашлось больше, чем показываем, — так и говорим: «60 из 134».
    let number = if total > more.len() { format!("{} {} {total}", more.len(), words.say("found.of")) } else { format!("{total}") };
    let head = if found.is_empty() { format!("{} · {number}", words.say("found.disks")) } else { format!("{} {number}", words.say("found.more")) };
    all.extend(found.into_iter().map(|(_, one)| Answer::One(one)));
    if !more.is_empty() {
        all.push(Answer::Head(head));
        all.extend(more.into_iter().map(Answer::One));
    }
    all
}
/// Больше стольких находок с дисков не показываем: такой список никто не читает — набирают ещё букву.
const MOST: usize = 60;
/// Высота строки с найденным.
const PITCH: i32 = 48;

/// Сколько строк помещается, если первая — `top`.
fn fit(rows: &[Answer], top: usize, high: i32) -> usize {
    let mut left = high;
    rows[top..]
        .iter()
        .take_while(|row| {
            left -= row.tall();
            left >= 0
        })
        .count()
}
/// На сколько строк можно прокрутить найденное.
fn last(rows: &[Answer], high: i32) -> usize {
    (0..rows.len()).find(|&top| top + fit(rows, top, high) == rows.len()).unwrap_or(0)
}

fn results(c: &mut Canvas, facts: &Facts, extra: &Extra, page: Rect, query: &str, top: usize) {
    let look = c.look;
    let found = find(c.words, facts, extra, query);
    if found.is_empty() {
        c.center(LABEL, Rect::new(page.x, page.y, page.w, 80), c.say("search.none"), look.dim);
    }
    let top = top.min(last(&found, page.h));
    let seen = fit(&found, top, page.h);
    bar(c, page, top, seen, found.len());
    let mut y = page.y;
    for answer in found.into_iter().skip(top).take(seen) {
        let one = match answer {
            Answer::Head(text) => {
                y = heading(c, page, y, &text);
                continue;
            }
            Answer::One(one) => one,
        };
        let row = Rect::new(page.x, y, page.w, PITCH);
        y += PITCH;
        // Рамка — у той, которую откроет Enter: у первой, пока не выбрали другую.
        if c.zone(row, one.act) || c.hot.is_none() && c.zones.len() == 1 {
            c.steps.round(row, look.lift, 9);
            c.steps.border(row, look.accent, 9);
            c.steps.border(row.inside(1), look.accent, 8);
        }
        c.icon(one.icon, row.x + 14, row.y + (row.h - 28) / 2, 28, None);
        let kind = c.right(SMALL, row.right() - 14, row.y, row.h, &one.kind, look.dim);
        let end = put(c, BODY, Rect::new(row.x + 54, row.y, kind - row.x - 70, row.h), &one.name, look.ink);
        if !one.place.is_empty() && kind - end > 60 {
            c.short(SMALL, Rect::new(end + 12, row.y, kind - end - 24, row.h), &one.place, look.dim);
        }
    }
}
