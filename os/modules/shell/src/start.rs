//! «Пуск»: программы, вкладки «Настроек», открытые окна и поиск по всему сразу.
use crate::{
    canvas::{Act, Canvas},
    options::{self, TABS},
    popup::{Extra, beside},
    shelf::{self, Place, Shelf},
    widgets::{self, Facts},
};
use os::{
    alloc::{format, string::String, vec::Vec},
    icons::{self, Icon},
    screen::*,
    words::Words,
};

const START: (i32, i32) = (680, 548);
/// Сколько по высоте занимают поле поиска сверху и страницы снизу: остальное — программам.
const AROUND: i32 = 164;

/// Высота плиты. Программ много — она выше, но не выше экрана. От набранного слова не зависит: иначе поле уезжало бы из-под глаз.
fn high(shelf: &Shelf, size: (i32, i32)) -> i32 {
    if shelf.grouped() { (size.1 - 80).min(640) } else { START.1 }
}

/// Страница «Пуска»: что показано под полем поиска, пока в нём пусто.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum View {
    Programs,
    Settings,
    /// Открытые окна. Там, где нет панели с их кнопками, это единственный список открытого: по нему к окну и переходят.
    Windows,
}

/// `top` — сколько строк прокручено вверх: программ, окон или найденного.
pub fn start(c: &mut Canvas, facts: &Facts, extra: &Extra, view: View, query: &str, top: usize) -> Rect {
    let plate = beside(extra.from, START.0, high(extra.shelf, extra.size), extra.size);
    c.plate(plate, 16);
    let look = c.look;
    let field = Rect::new(plate.x + 20, plate.y + 20, plate.w - 40, 44);
    c.steps.round(field, look.field, 9);
    c.steps.border(field, if query.is_empty() { look.edge } else { look.accent }, 9);
    c.icon(&icons::SEARCH, field.x + 12, field.y + 11, 22, Some(look.dim));
    let text = Rect::new(field.x + 46, field.y, field.w - 60, field.h);
    if query.is_empty() {
        c.short(LABEL, Rect { x: text.x + 7, ..text }, c.say("search"), look.muted);
    } else {
        c.short(LABEL, text, query, look.ink);
    }
    let cursor = text.x + c.screen.width(LABEL, query).min(text.w) + 1;
    c.steps.fill(Rect::new(cursor, field.y + 11, 2, 22), look.accent);

    let page = Rect::new(plate.x + 20, field.bottom() + 16, plate.w - 40, plate.h - AROUND);
    if !query.is_empty() {
        results(c, facts, extra, page, query, top);
    } else {
        match view {
            View::Programs => programs(c, extra, page, top),
            View::Settings => tabs(c, extra, page),
            View::Windows => windows(c, facts, page, top),
        }
    }

    // Внизу — три страницы и подсказки. Третья, «Открытые», стоит там, где раньше было имя системы: на столе без
    // панели других кнопок у открытых окон нет. Рядом с ней — сколько их: видно, не открывая.
    let foot = plate.bottom() - 60;
    c.line(plate.x + 20, foot, plate.w - 40);
    let mut x = plate.x + 20;
    let count = facts.windows.len();
    for (key, act, on) in [("apps", Act::Applications, view == View::Programs), ("settings", Act::Settings, view == View::Settings), ("opened", Act::Opened, view == View::Windows)] {
        let text = if key == "opened" && count > 0 { format!("{} {count}", c.say(key)) } else { c.say(key).into() };
        let tab = Rect::new(x, foot + 11, c.screen.width(BODY, &text) + 32, 38);
        let on = on && query.is_empty();
        let hot = c.zone(tab, act);
        if on || hot {
            c.steps.round(tab, if on { look.lift } else { look.hover }, 9);
        }
        c.center(BODY, tab, &text, if on || hot { look.ink } else { look.dim });
        x = tab.right() + 8;
    }
    let (enter, close) = (c.say("hint.open"), c.say("hint.close"));
    let wide = c.screen.width(SMALL, "Enter") + c.screen.width(SMALL, enter) + c.screen.width(SMALL, "Esc") + c.screen.width(SMALL, close) + 28 + 16 + 20;
    let hints = plate.right() - 20 - wide;
    let x = c.key(hints, foot + 18, "Enter", enter);
    c.key(x, foot + 18, "Esc", close);
    plate
}
/// Полоска справа: где мы и сколько ещё.
fn bar(c: &mut Canvas, page: Rect, top: usize, seen: usize, all: usize) {
    if all > seen {
        let (top, seen, all) = (top as i32, seen as i32, all as i32);
        let track = Rect::new(page.right() + 6, page.y, 4, page.h);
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
    let tile = |(icon, key, act): (Icon, &str, Act)| Tile { icon, name: words.say(key).into(), note: None, act };
    ["files", "console", "wc"].map(widgets::program).into_iter().map(tile).collect()
}
fn tile(words: &Words, tile: &shelf::Tile) -> Tile {
    let note = match tile.place {
        Place::Here => None,
        Place::NoDisk => Some(words.say("note.disk")),
        Place::Gone => Some(words.say("note.gone")),
    };
    Tile { icon: tile.app.icon(), name: tile.app.name().into(), note, act: Act::Play(tile.app.path.clone()) }
}
fn page(words: &Words, shelf: &Shelf, high: i32) -> Page {
    let all = shelf.tiles();
    let tiles = |list: &mut dyn Iterator<Item = &shelf::Tile>| list.map(|one| tile(words, one)).collect::<Vec<_>>();
    if !shelf.grouped() {
        let mut page = Page { lines: Vec::new(), high, row: high / 3 };
        page.add(own(words).into_iter().chain(tiles(&mut all.iter())).collect());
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
        let inside = tiles(&mut all.iter().filter(|one| one.group == name));
        group(name, inside);
    }
    page
}
/// На сколько строк можно прокрутить страницу `view`, а когда набрано слово — найденное.
pub fn hidden(words: &Words, options: &Words, facts: &Facts, shelf: &Shelf, size: (i32, i32), query: &str, view: View) -> usize {
    let high = high(shelf, size) - AROUND;
    let rows = |count: usize| count.saturating_sub((high / PITCH) as usize);
    if !query.is_empty() {
        return rows(find(words, options, facts, shelf, query).len());
    }
    match view {
        View::Programs => page(words, shelf, high).hidden(),
        View::Settings => 0,
        View::Windows => rows(facts.windows.len()),
    }
}
fn programs(c: &mut Canvas, extra: &Extra, at: Rect, top: usize) {
    let look = c.look;
    let page = page(c.words, extra.shelf, at.h);
    let top = top.min(page.hidden());
    let seen = page.seen(top);
    bar(c, at, top, seen, page.lines.len());
    let wide = at.w / COLUMNS as i32;
    let mut y = at.y;
    for line in &page.lines[top..top + seen] {
        match line {
            Line::Head { group, count, folded } => {
                let row = Rect::new(at.x, y, at.w, HEAD).inside(2);
                let hot = c.zone(row, Act::Fold(group.clone()));
                if hot {
                    c.steps.round(row, look.hover, 8);
                }
                c.icon(if *folded { &icons::RIGHT } else { &icons::DOWN }, row.x + 8, row.y + 7, 16, Some(look.dim));
                let name = shelf::title(c.words, group);
                c.short(BODY, Rect::new(row.x + 32, row.y, row.w - 90, row.h), &name, look.soft);
                let end = row.x + 32 + c.screen.width(BODY, &name).min(row.w - 90) + 12;
                if *folded {
                    c.text(SMALL, end, row.y, row.h, &format!("{count}"), look.dim);
                } else {
                    c.line(end, row.y + row.h / 2, row.right() - end - 8);
                }
            }
            Line::Tiles(tiles) => {
                for (place, one) in tiles.iter().enumerate() {
                    let tile = Rect::new(at.x + place as i32 * wide, y, wide, page.row).inside(4);
                    if c.zone(tile, one.act.clone()) {
                        c.steps.round(tile, look.hover, 12);
                    }
                    // Тесный ряд — значок поменьше.
                    let (size, gap) = if page.row > 110 { (48, 12) } else { (38, 4) };
                    c.icon(one.icon, tile.x + (tile.w - size) / 2, tile.y + gap, size, one.note.map(|_| look.muted));
                    let name = Rect::new(tile.x + 4, tile.y + gap + size + 2, tile.w - 8, 24);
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
        c.icon(widgets::window_icon(c.words, window), row.x + 14, row.y + (row.h - 24) / 2, 24, deep);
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
    /// Что это такое — справа, бледно.
    kind: &'static str,
    act: Act,
}
/// Найти среди программ, окон, значков стола и настроек. Сначала то, что с этих букв начинается, потом то, внутри чего они есть, и только
/// потом настройки, у которых нужное слово — в пояснении.
pub fn find(words: &Words, options: &Words, facts: &Facts, shelf: &Shelf, query: &str) -> Vec<Found> {
    let wanted = options::plain(query);
    let mut found: Vec<(u8, Found)> = Vec::new();
    let mut add = |icon, name: String, kind, act| {
        if let Some(rank) = options::rank(&wanted, &name, "") {
            found.push((rank, Found { icon, name, kind: words.say(kind), act }));
        }
    };
    for one in own(words).into_iter().chain(shelf.tiles().iter().map(|one| tile(words, one))) {
        add(one.icon, one.name, "kind.app", one.act);
    }
    let (icon, name, act) = widgets::program("settings");
    add(icon, words.say(name).into(), "kind.app", act);
    for window in &facts.windows {
        add(&icons::VIEW, window.title.clone(), "kind.window", Act::Raise(window.number));
    }
    for item in &facts.icons {
        add(item.icon(), item.title(words), if item.volume { "kind.disk" } else { "kind.desk" }, Act::Open(item.path.clone()));
    }
    for (rank, number, row) in options::search(query, options) {
        let tab = &TABS[number];
        let (name, kind, open) = if row.is_empty() { (tab.title, words.say("kind.set"), tab.name) } else { (row, options.say(tab.title), row) };
        found.push((rank, Found { icon: tab.icon, name: options.say(name).into(), kind, act: Act::Option(open) }));
    }
    found.sort_by_key(|(rank, _)| *rank);
    found.into_iter().map(|(_, one)| one).collect()
}
/// Высота строки с найденным.
const PITCH: i32 = 48;

fn results(c: &mut Canvas, facts: &Facts, extra: &Extra, page: Rect, query: &str, top: usize) {
    let look = c.look;
    let found = find(c.words, extra.options, facts, extra.shelf, query);
    let seen = (page.h / PITCH) as usize;
    if found.is_empty() {
        c.center(LABEL, Rect::new(page.x, page.y, page.w, 80), c.say("search.none"), look.dim);
    }
    let top = top.min(found.len().saturating_sub(seen));
    bar(c, page, top, seen, found.len());
    for (place, one) in found.into_iter().skip(top).take(seen).enumerate() {
        let row = Rect::new(page.x, page.y + place as i32 * PITCH, page.w, PITCH - 4);
        let hot = c.zone(row, one.act);
        if hot {
            c.steps.round(row, look.accent, 9);
        }
        let deep = hot.then_some(look.deep);
        c.icon(one.icon, row.x + 12, row.y + (row.h - 24) / 2, 24, deep);
        let kind = c.right(BODY, row.right() - 14, row.y, row.h, one.kind, deep.unwrap_or(look.dim));
        c.short(LABEL, Rect::new(row.x + 50, row.y, kind - row.x - 66, row.h), &one.name, deep.unwrap_or(look.ink));
    }
}
