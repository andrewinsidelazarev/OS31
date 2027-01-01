//! Плитки в правом нижнем углу — по образцу рабочего стола ОС.
//!
//! Сверху вниз: страница, место в документе и слова; время и число (без дня недели); погода; язык ввода, громкость и Wi-Fi. Размеры,
//! шрифты и значки — те же, что у виджетов стола (`OS31/os/modules/shell/src/widgets.rs`). Нет погоды — нет и её плитки: остальные
//! стоят внизу, как стояли.
//!
//! Ничего не мигает и не едет: плитки всё время на глазах у того, кто пишет. Нижний ряд — кнопки. Что они делают, решает оболочка ОС
//! (вызов `SHELL_TILE`): язык сменится на следующий, громкость и сеть откроют её панели у нашей плитки — как на рабочем столе. Менять их
//! сама программа не может, и прав на это ей не нужно. Подсказки тоже рисует оболочка.
//!
//! ПРОСТОЙ ТЕКСТ. Страниц у него нет: вместо них строка и столбец, где стоит курсор, а под ними — кодировка файла и концы его
//! строк. Обе можно сменить прямо здесь. Вид всегда малый: строки идут до правого края окна.
//!
//! ДВА ВИДА. Обычно плитки стоят на столе справа от листа. Если лист крупный и заходит под них, остаётся одна, низкая и слегка
//! прозрачная: закрыть строку документа она не должна.
use crate::around::{Sound, Wifi};
use os::{
    abi::*,
    alloc::{string::String, vec::Vec},
    icons::{self, Icon},
    screen::*,
};

pub const WIDE: i32 = 158;
/// От краёв экрана: справа и снизу.
const EDGE: (i32, i32) = (9, 8);
/// Поля слева и справа: у плиток и у малого вида.
const PAD: (i32, i32) = (12, 7);
/// Высоты плиток сверху вниз и промежуток между ними.
const PAGES: i32 = 70;
const TIME: i32 = 68;
const SKY: i32 = 68;
const KEYS: i32 = 48;
const GAP: i32 = 8;
const RADIUS: i32 = 10;
/// Малый вид: высота и насколько он виден, 0–255.
const LOW: i32 = 58;
/// Ряд с кодировкой и концами строк: его высота и ширина первой клетки.
const FILE: i32 = 24;
const CODEC: i32 = 82;
const ALPHA: u32 = 234;

// Краски: каждая пара — для тёмной темы и для светлой.
const PAPER: [u32; 2] = [0x20273B, 0xFFFFFF];
const PAGE: [u32; 2] = [0xE4EDFF, 0x2B3954];
const WORDS: [u32; 2] = [0x6DE6D1, 0x00685F];
const TRACK: [u32; 2] = [0x455774, 0xD5E6EE];
const FILL: [u32; 2] = [0x54D7C2, 0x008880];
const LINE: [u32; 2] = [0x526283, 0xAFBED6];

/// Что стоит в нижнем ряду.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Button {
    Language,
    Sound,
    Wifi,
    /// Простой текст: кодировка и концы строк.
    Codec,
    Ends,
}
/// Погода для плитки: значок, градусы и место.
#[derive(Clone, PartialEq)]
pub struct Sky {
    /// `WEATHER_CLEAR`…; `true` — там сейчас день.
    pub kind: (u8, bool),
    pub degrees: String,
    pub place: String,
}
/// Значок неба — тот же, что у погоды на рабочем столе: у ясного и переменного неба ночью свой.
fn sky_icon((kind, day): (u8, bool)) -> Icon {
    match (u32::from(kind), day) {
        (WEATHER_CLEAR, true) => icons::SUN,
        (WEATHER_CLEAR, false) => icons::MOON,
        (WEATHER_PARTLY, true) => icons::PARTLY,
        (WEATHER_PARTLY, false) => icons::PARTLY_NIGHT,
        (WEATHER_FOG, _) => icons::FOG,
        (WEATHER_DRIZZLE, _) => icons::DRIZZLE,
        (WEATHER_RAIN, _) => icons::RAIN,
        (WEATHER_SLEET, _) => icons::SLEET,
        (WEATHER_SNOW, _) => icons::SNOW,
        (WEATHER_STORM, _) => icons::STORM,
        _ => icons::CLOUD,
    }
}
fn wifi_icon(wifi: &Wifi) -> Icon {
    match wifi.signal {
        _ if wifi.state != WIFI_JOINED => icons::WIFI0,
        -59..=0 => icons::WIFI3,
        -72..=-60 => icons::WIFI2,
        _ => icons::WIFI1,
    }
}

/// Что показать. Изменилось хоть что-то — плитки рисуются заново.
#[derive(Clone, PartialEq, Default)]
pub struct Corner {
    /// «Страница 3 из 12» и короче: «Стр. 3 из 12».
    pub page: [String; 2],
    /// «Выделено 3 слова» и короче: «3 слова». Обычно обе строки одинаковы.
    pub words: [String; 2],
    pub clock: String,
    /// «30 декабря 2026» и короче: «30 декабря».
    pub date: [String; 2],
    pub weather: Option<Sky>,
    /// «RU». Пусто — выбирать не из чего: язык один.
    pub language: String,
    pub sound: Option<Sound>,
    pub wifi: Option<Wifi>,
    /// Кнопка под указателем.
    pub hot: Option<Button>,
    /// Где курсор в документе, тысячные доли.
    pub part: i32,
    /// Лист заходит под плитки.
    pub small: bool,
    /// И курсор документа сейчас под ними: плиток нет, пока он не уйдёт.
    pub away: bool,
    /// Простой текст: кодировка и концы строк. Тогда `page` — «Строка 128, столбец 14» и то же короче.
    pub file: Option<[&'static str; 2]>,
}
impl Corner {
    /// Всё место плиток.
    pub fn place(&self, size: (i32, i32)) -> Rect {
        let sky = if self.weather.is_some() { SKY + GAP } else { 0 };
        let keys = if self.buttons().is_empty() { 0 } else { KEYS + GAP };
        let low = LOW + if self.file.is_some() { FILE } else { 0 };
        let high = if self.small { low } else { PAGES + GAP + TIME + sky + keys };
        Rect::new(size.0 - EDGE.0 - WIDE, size.1 - EDGE.1 - high, WIDE, high)
    }
    /// Левый край: до него лист может доходить свободно.
    pub fn left(size: (i32, i32)) -> i32 {
        size.0 - EDGE.0 - WIDE
    }
    fn buttons(&self) -> Vec<Button> {
        let all = [(!self.language.is_empty(), Button::Language), (self.sound.is_some(), Button::Sound), (self.wifi.is_some(), Button::Wifi)];
        all.into_iter().filter(|(there, _)| *there).map(|(_, button)| button).collect()
    }
    /// Кнопки и их места: в полном виде — ряд равных клеток, в малом — рядом с часами, язык шире остальных.
    fn cells(&self, size: (i32, i32)) -> Vec<(Button, Rect)> {
        let (at, all) = (self.place(size), self.buttons());
        let count = all.len().max(1) as i32;
        let mut x = at.x + 4;
        let cell = |button: Button| {
            let wide = if !self.small { (WIDE - 8) / count } else if button == Button::Language { 40 } else { 28 };
            let here = if self.small { Rect::new(x, at.bottom() - 4 - 28, wide, 28) } else { Rect::new(x, at.bottom() - KEYS + 4, wide, KEYS - 8) };
            x += wide;
            (button, here)
        };
        let mut cells: Vec<(Button, Rect)> = all.into_iter().map(cell).collect();
        if self.file.is_some() {
            let y = at.bottom() - 4 - 28 - FILE;
            cells.push((Button::Codec, Rect::new(at.x + 4, y, CODEC, FILE - 2)));
            cells.push((Button::Ends, Rect::new(at.x + 4 + CODEC, y, WIDE - 8 - CODEC, FILE - 2)));
        }
        cells
    }
    /// Какая кнопка под указателем и где она.
    pub fn under(&self, size: (i32, i32), x: i32, y: i32) -> Option<(Button, Rect)> {
        self.cells(size).into_iter().find(|(_, at)| at.has(x, y))
    }
    pub fn draw(&self, screen: &Screen, to: &mut Steps, look: &'static Look, size: (i32, i32)) {
        let (at, tone) = (self.place(size), usize::from(look.light));
        if self.small {
            to.shape(at, ALPHA << 24 | PAPER[tone], RADIUS, 0, 0);
            to.border(at, LINE[tone], RADIUS);
            if self.file.is_some() { self.spot(screen, to, at, tone) } else { self.line(screen, to, at, tone) }
            let middle = at.bottom() - 4 - 14;
            to.text(LABEL, at.right() - PAD.1 - screen.width(LABEL, &self.clock), middle - screen.line(LABEL) / 2, &self.clock, look.ink);
        } else {
            let mut y = at.y;
            let mut tile = |to: &mut Steps, high: i32| {
                let place = Rect::new(at.x, y, WIDE, high);
                to.round(place, PAPER[tone], RADIUS);
                y += high + GAP;
                place
            };
            let place = tile(to, PAGES);
            self.pages(screen, to, place, tone);
            let place = tile(to, TIME);
            let right = |to: &mut Steps, font: u32, y: i32, text: &str, color: u32| {
                to.text(font, place.right() - PAD.0 - screen.width(font, text), y - screen.line(font) / 2, text, color);
            };
            right(to, TITLE, place.y + 21, &self.clock, look.ink);
            let (font, date) = fit(screen, [&self.date[0], &self.date[1]], &[LABEL, BODY], WIDE - 2 * PAD.0);
            right(to, font, place.y + 51, &date, look.soft);
            if let Some(sky) = &self.weather {
                let place = tile(to, SKY);
                to.icon(sky_icon(sky.kind), place.x + 34 - 22, place.y + 34 - 22, 44, look, None);
                right(to, TITLE, place.y + 21, &sky.degrees, look.ink);
                right(to, LABEL, place.y + 51, &screen.fit(LABEL, &sky.place, WIDE - PAD.0 - 68), look.ink);
            }
            if !self.buttons().is_empty() {
                tile(to, KEYS);
            }
        }
        for (button, place) in self.cells(size) {
            self.button(screen, to, look, button, place);
        }
    }
    /// Страница, полоска «где я в документе» и сколько слов.
    fn pages(&self, screen: &Screen, to: &mut Steps, at: Rect, tone: usize) {
        let whole = WIDE - 2 * PAD.0;
        let (font, page) = fit(screen, [&self.page[0], &self.page[1]], &[BODY], whole);
        to.text(font, at.x + (WIDE - screen.width(font, &page)) / 2, at.y + 17 - screen.line(font) / 2, &page, PAGE[tone]);
        let track = Rect::new(at.x + PAD.0, at.y + 33 - 2, whole, 4);
        let center = 4 + (whole - 8) * self.part.clamp(0, 1000) / 1000;
        to.round(track, TRACK[tone], 2);
        to.round(Rect { w: center, ..track }, FILL[tone], 2);
        to.round(Rect::new(track.x + center - 4, track.y - 2, 8, 8), FILL[tone], 4);
        let (font, words) = fit(screen, [&self.words[0], &self.words[1]], &[LABEL, BODY, SMALL], whole);
        // Цифры стоят на одной и той же линии, каким бы шрифтом ни вышла строка: 905 из 1149 долей её высоты — над линией.
        let top = at.bottom() - 11 - screen.line(font) * 905 / 1149;
        to.text(font, at.x + (WIDE - screen.width(font, &words)) / 2, top, &words, WORDS[tone]);
    }
    fn button(&self, screen: &Screen, to: &mut Steps, look: &'static Look, button: Button, at: Rect) {
        if self.hot == Some(button) {
            to.round(at, look.hover, 8);
        }
        let size = if self.small { 20 } else { 28 };
        let (x, y) = (at.x + at.w / 2, at.y + at.h / 2);
        let mut icon = |icon: Icon, tint: Option<u32>| to.icon(icon, x - size / 2, y - size / 2, size, look, tint);
        match button {
            Button::Codec | Button::Ends => {
                let Some(file) = self.file else { return };
                // Полное имя кодировки, а тесно — одно её число: «Windows-1251» → «1251».
                let text = file[usize::from(button == Button::Ends)];
                let text = if screen.width(SMALL, text) + 20 > at.w { text.rsplit(['-', ' ']).next().unwrap_or(text) } else { text };
                let wide = screen.width(SMALL, text) + 2 + 14;
                let left = x - wide / 2;
                to.text(SMALL, left, y - screen.line(SMALL) / 2, text, look.accent);
                to.icon(icons::DOWN, left + wide - 14, y - 7, 14, look, Some(look.accent));
                if button == Button::Ends {
                    to.fill(Rect::new(at.x, at.y + 4, 1, 14), LINE[usize::from(look.light)]);
                }
            }
            Button::Language => {
                let font = if self.small { LABEL } else { TITLE };
                to.text(font, x - screen.width(font, &self.language) / 2, y - screen.line(font) / 2, &self.language, look.ink);
            }
            Button::Wifi => {
                if let Some(wifi) = &self.wifi {
                    icon(wifi_icon(wifi), None);
                }
            }
            Button::Sound => {
                let Some(sound) = &self.sound else { return };
                icon(if sound.ears { icons::HEADPHONES } else { icons::SOUND }, sound.silent().then_some(look.muted));
                if sound.silent() {
                    // Крестик в углу: звука нет. Так же он стоит и на рабочем столе.
                    let cross = size * 5 / 12;
                    to.icon(icons::CLOSE, x + size / 2 - cross, y + size / 2 - cross, cross, look, Some(look.red));
                }
            }
        }
    }
    /// Верхняя строка простого текста: где стоит курсор. Тесно — сначала уже промежутки, потом короче слова.
    fn spot(&self, screen: &Screen, to: &mut Steps, at: Rect, tone: usize) {
        let (room, y) = (WIDE - 8, at.y + 14 - screen.line(SMALL) / 2);
        for text in &self.page {
            let whole = (Vec::from([(text.clone(), 0)]), screen.width(SMALL, text));
            for (parts, wide) in [whole, tight(screen, text)] {
                if wide <= room {
                    let left = at.x + (at.w - wide) / 2;
                    return parts.iter().for_each(|(part, x)| to.text(SMALL, left + x, y, part, PAGE[tone]));
                }
            }
        }
        to.text(SMALL, at.x + 4, y, &screen.fit(SMALL, &self.page[1], room), PAGE[tone]);
    }
    /// Верхняя строка малого вида: страница и слова у своих краёв, а не поместились — одна страница.
    fn line(&self, screen: &Screen, to: &mut Steps, at: Rect, tone: usize) {
        let (page, words) = (&self.page[1], &self.words[1]);
        let (left, right, top) = (at.x + PAD.1, at.right() - PAD.1, at.y + 14 - screen.line(SMALL) / 2);
        let whole = |text: &str| (Vec::from([(String::from(text), 0)]), screen.width(SMALL, text));
        for (page, words) in [(whole(page), whole(words)), (tight(screen, page), tight(screen, words))] {
            if page.1 + 6 + words.1 <= right - left {
                for (parts, from, color) in [(page.0, left, PAGE[tone]), (words.0, right - words.1, WORDS[tone])] {
                    parts.iter().for_each(|(part, x)| to.text(SMALL, from + x, top, part, color));
                }
                return;
            }
        }
        to.text(SMALL, at.x + (at.w - screen.width(SMALL, page)) / 2, top, page, PAGE[tone]);
    }
}
/// Слова по одному, с промежутком в три точки: так строка чуть короче, чем с обычным пробелом. Ответ — слова, место каждого
/// и вся ширина.
fn tight(screen: &Screen, text: &str) -> (Vec<(String, i32)>, i32) {
    let (mut parts, mut x) = (Vec::new(), 0);
    for part in text.split(' ') {
        parts.push((part.into(), x));
        x += screen.width(SMALL, part) + 3;
    }
    (parts, x - 3)
}
/// Самое крупное, что помещается в `room`: сначала меньше шрифт, потом короче слова.
fn fit(screen: &Screen, texts: [&str; 2], fonts: &[u32], room: i32) -> (u32, String) {
    let all = texts.iter().flat_map(|text| fonts.iter().map(move |font| (*font, *text)));
    let found = all.clone().find(|(font, text)| screen.width(*font, text) <= room);
    found.or(all.last()).map_or((SMALL, String::new()), |(font, text)| (font, screen.fit(font, text, room)))
}
