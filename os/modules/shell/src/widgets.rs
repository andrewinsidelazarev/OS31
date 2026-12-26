//! Виджеты: сколько места каждому нужно, как он выглядит и что бывает, если на него нажать.
//!
//! Виджет не знает, на чём стоит: на панели задач, на своей подложке или прямо на обоях. Он знает только своё место.
use crate::{
    canvas::{Act, Canvas},
    garden::{Kind, Plant},
    places::Item,
    shelf,
    sides::{Side, Sound},
};
use os::{
    alloc::{format, string::String, vec::Vec},
    icons::{self, Icon},
    screen::*,
    time::Date,
    words::Words,
};

/// Всё, что виджеты показывают.
#[derive(Default)]
pub struct Facts {
    /// Местное время; `None` — ОС его ещё не знает.
    pub now: Option<Date>,
    pub windows: Vec<Window>,
    /// Группы программ, которые человек поставил на панель.
    pub groups: Vec<String>,
    pub wifi: Wifi,
    /// Язык ввода, звук, Bluetooth.
    pub side: Side,
    /// Часы — на двенадцать часов, с AM и PM.
    pub twelve: bool,
    /// С какого дня начинается неделя: 0 — с понедельника.
    pub first: u32,
    /// Доступ к файлам ОС из местной сети и адрес, по которому нас там видно.
    pub shares: [Share; 2],
    pub address: String,
    /// Имя NetBIOS платы: по нему её находит Проводник Windows. Пусто — имени нет, остаётся адрес.
    pub host: String,
    pub icons: Vec<Item>,
    /// Почему папка стола не читается.
    pub trouble: bool,
    pub chosen: Option<usize>,
    /// На столе картинка, а не ровный цвет: словам на ней нужна подложка.
    pub wall: bool,
}
#[derive(Default, Clone, PartialEq)]
pub struct Wifi {
    pub state: u32,
    pub signal: i32,
    pub name: String,
}

/// Две службы доступа: начало их настроек, название и как набрать адрес на другом компьютере.
pub const SHARES: [(&str, &str, &str); 2] = [("smb", "share.smb", "\\\\"), ("ftp", "share.ftp", "ftp://")];
#[derive(Default, Clone, PartialEq)]
pub struct Share {
    /// `SHARE_OFF` и другие.
    pub state: u32,
    pub guests: u32,
}

pub fn time(facts: &Facts, now: &Date) -> String {
    if facts.twelve {
        return format!("{}:{:02} {}", (now.hour + 11) % 12 + 1, now.minute, if now.hour < 12 { "AM" } else { "PM" });
    }
    format!("{}:{:02}", now.hour, now.minute)
}
/// День недели, с понедельника. 1 января 1970 года — четверг.
pub fn weekday(date: &Date) -> u32 {
    (Date { hour: 0, minute: 0, second: 0, ..*date }.seconds().unwrap_or(0) / 86400 + 3) % 7
}
/// Число словами, как принято в этом языке: `%w` — день недели, `%d` — число, `%m` — месяц, `%y` — год.
pub fn date(words: &Words, key: &str, now: &Date) -> String {
    let mut text = String::new();
    let mut parts = words.say(key).split('%');
    text.push_str(parts.next().unwrap_or(""));
    for part in parts {
        let (sign, rest) = part.split_at(1.min(part.len()));
        match sign {
            "w" => text.push_str(words.say(&format!("day{}", weekday(now) + 1))),
            "W" => text.push_str(words.say(&format!("d{}", weekday(now) + 1))),
            "d" => text += &format!("{}", now.day),
            "n" => text += &format!("{:02}", now.month),
            "m" => text.push_str(words.say(&format!("of{}", now.month))),
            "y" => text += &format!("{}", now.year),
            _ => {}
        }
        text.push_str(rest);
    }
    text
}
pub fn wifi_icon(wifi: &Wifi) -> Icon {
    match wifi.signal {
        _ if wifi.state != os::abi::WIFI_JOINED => &icons::WIFI0,
        -59..=0 => &icons::WIFI3,
        -72..=-60 => &icons::WIFI2,
        _ => &icons::WIFI1,
    }
}
pub fn sound_icon(sound: &Sound) -> Icon {
    if sound.ears { &icons::HEADPHONES } else { &icons::SOUND }
}
/// Значок и имя встроенной программы.
pub fn program(name: &str) -> (Icon, &'static str, Act) {
    match name {
        "files" => (&icons::FOLDER, "files", Act::Files(String::new())),
        "wc" => (&icons::GAME, "wc", Act::Commander),
        "settings" => (&icons::GEAR, "settings", Act::Option("")),
        _ => (&icons::CODE, "console", Act::Console),
    }
}
fn small(plant: &Plant) -> bool {
    plant.get("size") == "small"
}
fn big(plant: &Plant) -> bool {
    plant.get("size") == "big"
}
/// Сторона квадратного виджета и значка в нём.
fn square(plant: &Plant) -> (i32, i32) {
    match plant.get("size") {
        "small" => (28, 18),
        "big" => (56, 36),
        _ => (40, 24),
    }
}
fn clock_lines(words: &Words, plant: &Plant, facts: &Facts) -> (String, String) {
    let Some(now) = &facts.now else { return (String::from("--:--"), String::new()) };
    let day = match plant.get("date") {
        "yes" => date(words, "date.short", now),
        "long" => date(words, if small(plant) || !big(plant) { "date.middle" } else { "date.long" }, now),
        _ => String::new(),
    };
    (time(facts, now), day)
}
const BUTTON: i32 = 176;
/// Подложка слов на обоях: картинка сквозь неё видна, но буквам не мешает.
const VEIL: u32 = 0xA8 << 24;

pub fn size(screen: &Screen, words: &Words, plant: &Plant, facts: &Facts) -> (i32, i32) {
    let (side, _) = square(plant);
    match plant.kind {
        Kind::Stretch | Kind::Panel | Kind::Folder => (0, 0),
        Kind::Gap => (plant.number("size", 8), plant.number("size", 8)),
        Kind::Start | Kind::App | Kind::Wifi => (side, side),
        Kind::Groups if facts.groups.is_empty() => (0, 0),
        Kind::Groups => (facts.groups.len() as i32 * (side + 4) - 4, side),
        // Этих может и не быть: язык один, вывести звук некуда, Bluetooth выключен.
        Kind::Language if !facts.side.language.is_empty() => (side.max(screen.width(BODY, &facts.side.language) + 14), side),
        Kind::Sound if facts.side.sound.is_some() => (side, side),
        Kind::Bluetooth if facts.side.air.is_some() => (side, side),
        Kind::Language | Kind::Sound | Kind::Bluetooth => (0, 0),
        Kind::Clock => {
            let (time, day) = clock_lines(words, plant, facts);
            if big(plant) {
                (screen.width(TITLE, &time).max(screen.width(LABEL, &day)) + 24, if day.is_empty() { 44 } else { 68 })
            } else if small(plant) || plant.get("date") == "long" {
                let gap = if day.is_empty() { 0 } else { 12 };
                (screen.width(BODY, &day) + gap + screen.width(BODY, &time) + 20, 26)
            } else {
                (screen.width(LABEL, &time).max(screen.width(SMALL, &day)) + 20, 40)
            }
        }
        Kind::Windows => {
            let (count, each) = (facts.windows.len() as i32, if plant.get("look") == "icons" { 48 } else { BUTTON });
            (count * each + (count - 1).max(0) * 4, 40)
        }
        Kind::Title => (front(facts).map_or(0, |window| screen.width(BODY, &window.title).min(420) + 20), 26),
    }
}
fn front(facts: &Facts) -> Option<&Window> {
    facts.windows.iter().find(|window| window.front)
}
/// Значок окна — по имени программы, если мы её знаем.
pub fn window_icon(words: &Words, window: &Window) -> Icon {
    if window.title == "Console" {
        &icons::CODE
    } else if window.title == words.say("files") {
        &icons::FOLDER
    } else if window.title == words.say("settings") {
        &icons::GEAR
    } else {
        &icons::VIEW
    }
}

pub fn draw(c: &mut Canvas, plant: &Plant, facts: &Facts, at: Rect) {
    let whole = Rect::new(0, 0, at.w, at.h);
    let look = c.look;
    let (side, icon) = square(plant);
    let middle = (side - icon) / 2;
    // Прямо на обоях или поверх чужой картинки словам и значкам нужна своя подложка.
    if (plant.over() || facts.wall && plant.alone()) && !matches!(plant.kind, Kind::Panel | Kind::Start) {
        c.steps.shape(whole, VEIL | look.bg, 10, 0, 0);
    }
    match plant.kind {
        Kind::Panel => match plant.get("look") {
            "none" => {}
            "dock" => {
                c.steps.shape(whole, 0xE8 << 24 | look.head, 16, 0, 0);
                c.steps.border(whole, look.line, 16);
            }
            _ if plant.get("long") == "yes" => {
                c.steps.fill(whole, look.head);
                match plant.get("place") {
                    "top" => c.steps.fill(Rect::new(0, at.h - 1, at.w, 1), look.line),
                    "left" => c.steps.fill(Rect::new(at.w - 1, 0, 1, at.h), look.line),
                    "right" => c.steps.fill(Rect::new(0, 0, 1, at.h), look.line),
                    _ => c.steps.fill(Rect::new(0, 0, at.w, 1), look.line),
                }
            }
            _ => {
                c.steps.round(whole, look.panel, 12);
                c.steps.border(whole, look.line, 12);
            }
        },
        Kind::Start => {
            let hot = c.zone(whole, Act::Start);
            c.steps.round(whole, if hot { look.accent } else { look.lift }, side / 5 + 2);
            c.icon(&icons::MENU, middle, middle, icon, Some(if hot { look.deep } else { look.ink }));
        }
        Kind::Groups => {
            for (place, group) in facts.groups.iter().enumerate() {
                let button = Rect::new(place as i32 * (side + 4), 0, side, side);
                let hot = c.zone(button, Act::Group(group.clone()));
                if hot {
                    c.steps.round(button, look.hover, side / 5 + 2);
                }
                // Картинки у своей группы нет — вместо неё первая буква имени.
                match group.strip_prefix('=').and_then(|name| name.chars().next()) {
                    Some(letter) => {
                        let plate = Rect::new(button.x + middle, middle, icon, icon);
                        c.steps.round(plate, look.accent, icon / 4);
                        let letter: String = letter.to_uppercase().collect();
                        c.center(if icon > 30 { TITLE } else { BODY }, plate, &letter, look.deep);
                    }
                    None => c.icon(shelf::icon(group), button.x + middle, middle, icon, None),
                }
            }
        }
        Kind::App => {
            let (picture, _, act) = program(plant.get("name"));
            if c.zone(whole, act) {
                c.steps.round(whole, look.hover, side / 5 + 2);
            }
            c.icon(picture, middle, middle, icon, None);
        }
        Kind::Language => {
            if c.zone(whole, Act::NextLanguage) {
                c.steps.round(whole, look.hover, side / 5 + 2);
            }
            c.center(BODY, whole, &facts.side.language, look.ink);
        }
        Kind::Sound => {
            let Some(sound) = &facts.side.sound else { return };
            if c.zone(whole, Act::Sound) {
                c.steps.round(whole, look.hover, side / 5 + 2);
            }
            let silent = sound.muted || sound.volume == 0;
            c.icon(sound_icon(sound), middle, middle, icon, silent.then_some(look.muted));
            if silent {
                // Крестик в углу: звука нет.
                let size = icon * 5 / 12;
                c.icon(&icons::CLOSE, middle + icon - size, middle + icon - size, size, Some(look.red));
            }
        }
        Kind::Bluetooth => {
            if c.zone(whole, Act::Option("bluetooth")) {
                c.steps.round(whole, look.hover, side / 5 + 2);
            }
            // Яркий — кто-то на связи.
            c.icon(&icons::BLUETOOTH, middle, middle, icon, (facts.side.air == Some(0)).then_some(look.dim));
        }
        Kind::Wifi => {
            if c.zone(whole, Act::Networks) {
                c.steps.round(whole, look.hover, side / 5 + 2);
            }
            c.icon(wifi_icon(&facts.wifi), middle, middle, icon, None);
        }
        Kind::Clock => {
            let (time, day) = clock_lines(c.words, plant, facts);
            if c.zone(whole, Act::Calendar) {
                c.steps.round(whole, look.hover, 8);
            }
            if big(plant) {
                let high = if day.is_empty() { at.h } else { 38 };
                c.right(TITLE, at.w - 12, 2, high, &time, look.ink);
                c.right(LABEL, at.w - 12, 38, 26, &day, look.soft);
            } else if small(plant) || plant.get("date") == "long" {
                let x = c.right(BODY, at.w - 10, 0, at.h, &time, look.ink);
                c.right(BODY, x - 12, 0, at.h, &day, look.soft);
            } else if day.is_empty() {
                c.center(LABEL, whole, &time, look.ink);
            } else {
                c.center(LABEL, Rect::new(0, 1, at.w, 21), &time, look.ink);
                c.center(SMALL, Rect::new(0, 21, at.w, 18), &day, look.dim);
            }
        }
        Kind::Title => {
            if let Some(window) = front(facts) {
                c.short(BODY, Rect::new(10, 0, at.w - 20, at.h), &window.title, look.ink);
            }
        }
        Kind::Windows => {
            let mut windows: Vec<&Window> = facts.windows.iter().collect();
            windows.sort_by_key(|window| window.number); // кнопки стоят в том порядке, в каком окна открыты
            let count = windows.len() as i32;
            let each = if count == 0 { 0 } else { (at.w - (count - 1) * 4) / count };
            for (place, window) in windows.into_iter().enumerate() {
                let button = Rect::new(place as i32 * (each + 4), 0, each, at.h);
                let hot = c.zone(button, Act::Window(window.number));
                if window.front || hot {
                    c.steps.round(button, if window.front { look.lift } else { look.hover }, 8);
                }
                let ink = if window.front { look.ink } else { look.dim };
                let picture = window_icon(c.words, window);
                if each < 80 {
                    c.icon(picture, button.x + (each - 24) / 2, (at.h - 24) / 2, 24, None);
                } else {
                    c.icon(picture, button.x + 10, (at.h - 20) / 2, 20, None);
                    c.short(BODY, Rect::new(button.x + 38, 0, each - 46, at.h), &window.title, ink);
                }
                // Чёрточка снизу: окно открыто; под тем, что впереди, — ярче.
                let wide = if window.front { 20 } else { 8 };
                c.steps.round(Rect::new(button.x + (each - wide) / 2, at.h - 3, wide, 3), if window.front { look.accent } else { look.muted }, 1);
            }
        }
        Kind::Stretch | Kind::Gap | Kind::Folder => {}
    }
}

// ---- Значки папки ----

const CELL: (i32, i32) = (136, 107);
const EDGE: i32 = 12;

/// Куда лягут значки: столбик за столбиком, в обход всего, что занято виджетами. Кому не хватило места, тех не видно.
pub fn cells(home: Rect, right: bool, busy: &[Rect], count: usize) -> Vec<Rect> {
    let mut found = Vec::new();
    let (columns, rows) = ((home.w - 2 * EDGE) / CELL.0, (home.h - 2 * EDGE) / CELL.1);
    for column in 0..columns {
        for row in 0..rows {
            let x = if right { home.right() - EDGE - (column + 1) * CELL.0 } else { home.x + EDGE + column * CELL.0 };
            let cell = Rect::new(x, home.y + EDGE + row * CELL.1, CELL.0, CELL.1);
            if found.len() < count && !busy.iter().any(|other| other.touches(&cell)) {
                found.push(cell);
            }
        }
    }
    found
}
/// Имя под значком: не поместилось в строку — в две, иначе «Nemo HDD Master» и «Nemo HDD Slave» выглядели бы одинаково. Переносим по
/// пробелу, а если от этого пропал бы конец — где придётся.
fn name_lines(screen: &Screen, name: &str, width: i32) -> [String; 2] {
    if screen.width(BODY, name) <= width {
        return [name.into(), String::new()];
    }
    let starts: Vec<usize> = name.char_indices().map(|(at, _)| at).collect();
    let fits = |letters: usize| screen.width(BODY, name[..starts[letters]].trim_end()) <= width;
    let (mut most, mut too_many) = (1, starts.len());
    while most + 1 < too_many {
        let middle = (most + too_many) / 2;
        *(if fits(middle) { &mut most } else { &mut too_many }) = middle;
    }
    let most = starts.get(most).copied().unwrap_or(name.len());
    let space = if name[most..].starts_with(' ') { Some(most) } else { name[..most].rfind(' ') };
    let whole = |at: &usize| screen.width(BODY, name[*at..].trim_start()) <= width;
    let (first, rest) = name.split_at(space.filter(whole).unwrap_or(most));
    [first.trim_end().into(), screen.fit(BODY, rest.trim_start(), width)]
}
/// Один столбик: лист занимает только его.
pub fn draw_icons(c: &mut Canvas, facts: &Facts, cells: &[(usize, Rect)], origin: (i32, i32)) {
    let look = c.look;
    for &(number, cell) in cells {
        let Some(item) = facts.icons.get(number) else { continue };
        let at = cell.moved(-origin.0, -origin.1).inside(3);
        let hot = c.zone(at, Act::Icon(number));
        let chosen = facts.chosen == Some(number);
        if chosen || hot {
            c.steps.shape(at, if chosen { 0xFF << 24 | look.lift } else { 0xA0 << 24 | look.hover }, 10, 0, 0);
        }
        c.icon(item.icon(), at.x + (at.w - 44) / 2, at.y + 7, 44, None);
        let mut line = Rect::new(at.x + 4, at.y + 55, at.w - 8, 21);
        for name in name_lines(c.screen, &item.title(c.words), line.w).iter().filter(|name| !name.is_empty()) {
            if facts.wall && !chosen {
                let wide = (c.screen.width(BODY, name) + 14).min(at.w);
                c.steps.shape(Rect::new(line.x + (line.w - wide) / 2, line.y - 1, wide, 23), VEIL | look.bg, 8, 0, 0);
            }
            c.center(BODY, line, name, look.ink);
            line.y += line.h;
        }
    }
}
