//! Виджеты: сколько места каждому нужно, как он выглядит и что бывает, если на него нажать.
//!
//! Виджет не знает, на чём стоит: на панели задач, на своей подложке или прямо на обоях. Он знает только своё место.
use crate::{
    canvas::{Act, Canvas},
    garden::{Kind, Plant},
    places::Item,
    playing::{self, Playing},
    sides::{Side, Sound},
};
use os::{
    abi::{
        SHELL_SONG_NONE, WEATHER_CLEAR, WEATHER_DRIZZLE, WEATHER_FOG, WEATHER_NO_PLACE, WEATHER_PARTLY, WEATHER_RAIN, WEATHER_SILENT, WEATHER_SLEET,
        WEATHER_SNOW, WEATHER_STORM,
    },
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
    /// Значок, чьё длинное имя сейчас показано целиком на отдельном листе: под значком его имя не рисуем.
    pub wide: Option<usize>,
    /// На столе картинка, а не ровный цвет: словам на ней нужна подложка.
    pub wall: bool,
    /// Программа, которая рассказала, что играет; открыта ли раскрытая плитка; что держат мышью; куда тащат ручку времени — место на полосе.
    pub playing: Option<Playing>,
    pub playing_open: bool,
    pub held: Option<Act>,
    pub seek: Option<i32>,
    /// Сейчас по Гринвичу, секунды с 1970 года: по нему плита погоды узнаёт, какая строка прогноза — «сегодня».
    pub clock: Option<u32>,
    /// Место для погоды из настройки: пока прогноза нет, имя берётся отсюда.
    pub place: String,
    /// Плита прогноза открыта: виджет погоды отмечен.
    pub weather_open: bool,
    /// Виджет передачи спрятан, а передача идёт; `Some(true)` — к нам. О ней напоминает стрелка у значка сети.
    pub arrow: Option<bool>,
}
#[derive(Default, Clone, PartialEq)]
pub struct Wifi {
    pub state: u32,
    pub signal: i32,
    pub name: String,
}

impl Facts {
    /// Что показывать виджету «Сейчас играет»: песню, пока окно её программы свёрнуто. Окно, закрытое другим, — не свёрнутое.
    pub fn song(&self) -> Option<&Playing> {
        let hidden = |number: u32| self.windows.iter().any(|window| window.number == number && window.hidden);
        self.playing.as_ref().filter(|playing| playing.state() != SHELL_SONG_NONE && hidden(playing.window))
    }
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
        "files" => (&icons::APP_FILES, "files", Act::Files(String::new())),
        "wc" => (&icons::EVO_TOOLS, "wc", Act::Commander),
        "music" => (&icons::APP_MUSIC, "music", Act::Music),
        "settings" => (&icons::APP_SETTINGS, "settings", Act::Option("")),
        _ => (&icons::APP_CONSOLE, "console", Act::Console),
    }
}
fn small(plant: &Plant) -> bool {
    plant.get("size") == "small"
}
pub fn big(plant: &Plant) -> bool {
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
/// Значок неба — по таблице дизайна (`design/DESIGN.md`, «Небо»): у ясного и переменного неба ночью свой значок.
pub fn sky_icon(sky: u8, day: bool) -> Icon {
    match (u32::from(sky), day) {
        (WEATHER_CLEAR, true) => &icons::SUN,
        (WEATHER_CLEAR, false) => &icons::MOON,
        (WEATHER_PARTLY, true) => &icons::PARTLY,
        (WEATHER_PARTLY, false) => &icons::PARTLY_NIGHT,
        (WEATHER_FOG, _) => &icons::FOG,
        (WEATHER_DRIZZLE, _) => &icons::DRIZZLE,
        (WEATHER_RAIN, _) => &icons::RAIN,
        (WEATHER_SLEET, _) => &icons::SLEET,
        (WEATHER_SNOW, _) => &icons::SNOW,
        (WEATHER_STORM, _) => &icons::STORM,
        _ => &icons::CLOUD,
    }
}
/// Что виджет погоды показывает до нажатия.
pub struct Seen {
    pub icon: Icon,
    /// Слово рядом со значком на панели: градусы, «Погода» или «Ждём…».
    pub short: String,
    /// Верхняя и нижняя строка плитки на обоях: градусы и место.
    pub top: String,
    pub bottom: String,
    /// Служба погоды молчит, а на экране прежний прогноз: рядом с градусами — знак предупреждения.
    pub alert: bool,
}
/// Имя места: из прогноза, а пока его нет — из настройки; совсем нет — «Погода».
pub fn weather_place(words: &Words, facts: &Facts) -> String {
    let named = facts.side.weather.and_then(|weather| weather.report).map(|report| os::weather::text(&report.place));
    named.filter(|name| !name.is_empty()).or_else(|| Some(facts.place.clone()).filter(|name| !name.is_empty())).unwrap_or_else(|| words.say("weather").into())
}
/// `None` — службы погоды нет: виджет не занимает места.
pub fn weather_seen(words: &Words, facts: &Facts) -> Option<Seen> {
    let weather = facts.side.weather.as_ref()?;
    let place = weather_place(words, facts);
    let word = |key: &str| String::from(words.say(key));
    Some(match (weather.report, weather.state) {
        (Some(report), state) => {
            let degrees = os::weather::degrees(report.temperature.into());
            Seen { icon: sky_icon(report.sky, report.day != 0), short: degrees.clone(), top: degrees, bottom: place, alert: state == WEATHER_SILENT }
        }
        (None, WEATHER_NO_PLACE) => Seen { icon: &icons::PIN, short: word("weather"), top: word("weather"), bottom: word("weather.choose"), alert: false },
        (None, WEATHER_SILENT) => Seen { icon: &icons::WARNING, short: word("weather"), top: word("weather.mute"), bottom: place, alert: false },
        (None, _) => Seen { icon: &icons::CLOCK, short: word("weather.wait"), top: word("weather.wait"), bottom: place, alert: false },
    })
}
/// Размеры виджета погоды на панели: ширина клетки, значок, кегль, зазор и знак предупреждения. Ширина постоянна: градусы
/// сменились или служба замолчала — соседние кнопки остаются на местах.
fn weather_cell(plant: &Plant) -> (i32, i32, u32, i32, i32) {
    if small(plant) { (94, 18, BODY, 6, 18) } else { (108, 24, LABEL, 8, 20) }
}
/// Ширина плитки погоды на обоях: по самой длинной из двух строк, но не уже 160 и не шире 268.
fn weather_tile(screen: &Screen, seen: &Seen) -> i32 {
    let top = screen.width(TITLE, &seen.top) + if seen.alert { 8 + 22 } else { 0 };
    (68 + top.max(screen.width(LABEL, &seen.bottom)) + 12).clamp(160, 268)
}
const BUTTON: i32 = 176;
/// Стрелка передачи у значка сети: 20 точек и зазор.
const ARROW: i32 = 24;
/// Подложка слов на обоях: картинка сквозь неё видна, но буквам не мешает.
const VEIL: u32 = 0xA8 << 24;
/// Подложка под значком программы: непрозрачна на 77 %.
const PLATE: u32 = 0xC4 << 24;
/// «Стекло» — подложка виджета, который стоит прямо на обоях: сквозь неё обои видны сильнее, чем сквозь подпись значка.
/// Число — непрозрачность из 255: 0x70 — меньше половины (решение пользователя 27.12.2026: было 0xA8, просил прозрачнее).
const GLASS: u32 = 0x70 << 24;

pub fn size(screen: &Screen, words: &Words, plant: &Plant, facts: &Facts) -> (i32, i32) {
    let (side, _) = square(plant);
    match plant.kind {
        Kind::Stretch | Kind::Panel | Kind::Folder => (0, 0),
        Kind::Gap => (plant.number("size", 8), plant.number("size", 8)),
        Kind::Start | Kind::App => (side, side),
        Kind::Wifi => (side + if facts.arrow.is_some() { ARROW } else { 0 }, side),
        Kind::Groups if facts.groups.is_empty() => (0, 0),
        Kind::Groups => (facts.groups.len() as i32 * (side + 4) - 4, side),
        // Этих может и не быть: язык один, вывести звук некуда. Значок Bluetooth стоит всегда (решение пользователя 27.12.2026):
        // выключенный Bluetooth отсюда же и включают.
        Kind::Language if !facts.side.language.is_empty() => (side.max(screen.width(BODY, &facts.side.language) + 14), side),
        Kind::Sound if facts.side.sound.is_some() => (side, side),
        Kind::Bluetooth => (side, side),
        Kind::Language | Kind::Sound => (0, 0),
        // Погода (вид — дизайн Codex): на панели — значок и градусы в клетке постоянной ширины; большая, на обоях, — плитка
        // с местом под градусами, как число под большими часами.
        Kind::Weather => match weather_seen(words, facts) {
            None => (0, 0),
            Some(seen) if big(plant) => (weather_tile(screen, &seen), 68),
            Some(_) => (weather_cell(plant).0, side),
        },
        Kind::Playing if facts.song().is_none() => (0, 0),
        Kind::Playing if big(plant) => playing::SIZE,
        Kind::Playing => playing::cell_size(small(plant)),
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
/// Значок, который назвало само окно; не назвало — общий.
pub fn window_icon(window: &Window) -> Icon {
    icons::named(&window.icon).unwrap_or(&icons::APP_OTHER)
}

pub fn draw(c: &mut Canvas, plant: &Plant, facts: &Facts, at: Rect) {
    let whole = Rect::new(0, 0, at.w, at.h);
    let look = c.look;
    let (side, icon) = square(plant);
    let middle = (side - icon) / 2;
    // Прямо на обоях или поверх чужой картинки словам и значкам нужна своя подложка.
    if plant.kind == Kind::Playing && big(plant) {
        // Под цветными подписями стекло плотнее, чем под часами: иначе на пёстрых обоях их не прочесть (дизайн, «Now playing»).
        c.steps.shape(whole, 0xB8 << 24 | look.bg, 10, 0, 0);
    } else if (plant.over() || facts.wall && plant.alone()) && !matches!(plant.kind, Kind::Panel | Kind::Start) {
        c.steps.shape(whole, GLASS | look.bg, 10, 0, 0);
    }
    match plant.kind {
        Kind::Panel => match plant.get("look") {
            "none" => {}
            // Общая подложка группы виджетов — то же стекло, что у виджета, стоящего отдельно, и нужна там же: на обоях или
            // поверх чужой картинки. На ровном фоне без обоев слова видны и так.
            "glass" => {
                if plant.over() || facts.wall {
                    c.steps.shape(whole, GLASS | look.bg, 10, 0, 0);
                }
            }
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
                    None => c.icon(os::passport::theme_icon(group), button.x + middle, middle, icon, None),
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
            // Яркий — кто-то на связи; тусклый — включён, но никого нет; тусклый с крестиком — выключен.
            let off = facts.side.air.is_none();
            c.icon(&icons::BLUETOOTH, middle, middle, icon, (off || facts.side.air == Some(0)).then_some(if off { look.muted } else { look.dim }));
            if off {
                let size = icon * 5 / 12;
                c.icon(&icons::CLOSE, middle + icon - size, middle + icon - size, size, Some(look.red));
            }
        }
        Kind::Wifi => {
            let cell = Rect::new(at.w - side, 0, side, side);
            if c.zone(cell, Act::Networks) {
                c.steps.round(cell, look.hover, side / 5 + 2);
            }
            c.icon(wifi_icon(&facts.wifi), cell.x + middle, middle, icon, None);
            if let Some(comes) = facts.arrow {
                let place = Rect::new(0, (side - ARROW) / 2, ARROW, ARROW);
                if c.zone(place, Act::Traffic(false)) {
                    c.steps.round(place, look.hover, 6);
                }
                let (icon, tone) = if comes { (&icons::ARRIVE, look.green) } else { (&icons::DEPART, look.blue) };
                c.icon(icon, 2, place.y + 2, 20, Some(tone));
            }
        }
        Kind::Weather => {
            let Some(seen) = weather_seen(c.words, facts) else { return };
            let hot = c.zone(whole, Act::Weather);
            if big(plant) {
                // Плитка на обоях. Наведение — тонкая рамка изнутри, открытая плита — рамка цвета выбора потолще.
                if facts.weather_open {
                    c.steps.border(whole, look.accent, 10);
                    c.steps.border(whole.inside(1), look.accent, 9);
                } else if hot {
                    c.steps.border(whole, look.soft, 10);
                }
                c.icon(seen.icon, 34 - 22, 34 - 22, 44, None);
                let right = at.w - 12;
                if seen.alert {
                    c.icon(&icons::WARNING, at.w - 23 - 11, 21 - 11, 22, None);
                }
                c.right(TITLE, if seen.alert { at.w - 42 } else { right }, 21 - 15, 30, &seen.top, look.ink);
                let bottom = c.screen.fit(LABEL, &seen.bottom, right - 68);
                c.right(LABEL, right, 51 - 15, 30, &bottom, look.ink);
            } else {
                // Клетка на панели: значок, слово и, если служба молчит, знак — одной группой посередине.
                let (_, picture, font, gap, alert) = weather_cell(plant);
                let radius = if small(plant) { 7 } else { 8 };
                if facts.weather_open {
                    c.steps.round(whole, look.lift, radius);
                    c.steps.round(Rect::new((at.w - 24) / 2, at.h - 2 - 2, 24, 2), look.accent, 1);
                } else if hot {
                    c.steps.round(whole, look.hover, radius);
                }
                let text = c.screen.width(font, &seen.short);
                let mut x = (at.w - (picture + gap + text + if seen.alert { gap + alert } else { 0 })) / 2;
                c.icon(seen.icon, x, (at.h - picture) / 2, picture, None);
                x += picture + gap;
                c.text(font, x, 0, at.h, &seen.short, look.ink);
                if seen.alert {
                    c.icon(&icons::WARNING, x + text + gap, (at.h - alert) / 2, alert, None);
                }
            }
        }
        Kind::Playing if big(plant) => playing::draw(c, facts, (0, 0), None),
        Kind::Playing => playing::draw_cell(c, facts, small(plant)),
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
                let picture = window_icon(window);
                if each < 80 {
                    c.icon(picture, button.x + (each - 24) / 2, (at.h - 24) / 2, 24, None);
                } else {
                    c.icon(icons::sized(picture, 20), button.x + 10, (at.h - 20) / 2, 20, None);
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
/// пробелу, а если от этого пропал бы конец — перед расширением («Испорченный» и «.zip», а не «Испорченный.zi» и «p») или где придётся.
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
    let tail = || name[..most].rfind('.').filter(|&at| at > 0 && name[at..].chars().count() <= 9);
    let (first, rest) = name.split_at(space.filter(whole).or_else(tail).unwrap_or(most));
    [first.trim_end().into(), screen.fit(BODY, rest.trim_start(), width)]
}
/// Имя значка целиком, если на столе оно обрезано: его покажет подсказка. `None` — имя и так видно всё.
pub fn long_name(screen: &Screen, words: &Words, item: &Item) -> Option<String> {
    let title = item.title(words);
    let shown = name_lines(screen, &title, CELL.0 - 6 - 8);
    let letters = |text: &str| text.chars().filter(|sign| !sign.is_whitespace() && *sign != '…').count();
    (letters(&shown[0]) + letters(&shown[1]) < letters(&title)).then_some(title)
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
        let mark = Rect::new(at.x + (at.w - 44) / 2, at.y + 7, 44, 44);
        // Внутри значка программы — прорези: на пёстрых обоях им нужна своя подложка (design/DESIGN.md, «Значки программ OS31 и Evo»).
        if facts.wall && item.runs() {
            c.steps.shape(mark, PLATE | look.bg, 10, 0, 0);
        }
        c.icon(item.icon(), mark.x, mark.y, 44, None);
        let mut line = Rect::new(at.x + 4, at.y + 55, at.w - 8, 21);
        if facts.wide == Some(number) {
            continue; // имя этого значка показано целиком на своём листе
        }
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
