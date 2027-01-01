//! То, что появляется поверх всего и уходит, когда больше не нужно: меню, календарь, громкость, сети Wi-Fi, вопросы и сообщения. «Пуск» —
//! в `start.rs`, окна о программах — в `ask.rs`.
//!
//! Всё это рисуется на одном прозрачном листе во весь экран: нажатие мимо плиты попадает в него же и закрывает её.
use crate::{
    ask::{Ask, Hunt, LONGEST},
    canvas::{Act, Canvas, Track},
    census::Census,
    play::Loading,
    playing,
    shelf::Shelf,
    start::{View, start},
    widgets::{self, Facts},
};
use os::{
    abi::*,
    alloc::{format, string::String, vec::Vec},
    icons::{self, Icon},
    screen::*,
    time::Date,
    ui::Field,
    words::Words,
};

pub enum Popup {
    /// Список под полем окна: его открыла сама программа.
    List(List),
    /// `top` — сколько строк прокручено вверх.
    Start {
        /// Какая страница открыта: программы, вкладки «Настроек» или открытые окна.
        view: View,
        query: String,
        top: usize,
    },
    Menu {
        title: String,
        icon: Icon,
        rows: Vec<Row>,
        x: i32,
        y: i32,
    },
    Calendar {
        year: u32,
        month: u32,
    },
    Networks(Networks),
    Sound,
    /// Прогноз погоды.
    Weather,
    /// «Сейчас играет». `focus` — что на плитке выбрано клавишами.
    Playing {
        focus: Option<Track>,
    },
    /// Сообщение или вопрос: заголовок, слова и кнопки, главная — первая. `ready` — Enter нажимает её, не дожидаясь, пока её выберут:
    /// так у окон, в которых она ничего не испортит.
    Message {
        icon: Icon,
        title: String,
        lines: Vec<String>,
        buttons: Vec<(&'static str, Act)>,
        ready: bool,
    },
    /// Вопрос о программе и поиск пропавшей.
    Ask(Ask),
    Hunt(Hunt),
    /// Игра Evo грузится.
    Loading(Loading),
    /// Первый запуск: на каком языке говорить.
    Language,
}
pub struct Row {
    pub icon: Icon,
    pub text: String,
    pub act: Act,
    /// Перед этим пунктом — черта.
    pub apart: bool,
    pub danger: bool,
    /// Не пункт, а заголовок раздела: о чём пункты под ним. На него не нажать.
    pub head: bool,
    /// Вторая строка, помельче.
    pub note: String,
    /// Выбран сейчас: галочка справа.
    pub now: bool,
    /// Клавиши, которыми то же делается без меню; пишутся в пункте справа.
    pub keys: String,
}
impl Row {
    pub fn new(icon: Icon, text: &str, act: Act) -> Row {
        Row { icon, text: text.into(), act, apart: false, danger: false, head: false, note: String::new(), now: false, keys: String::new() }
    }
}
#[derive(Default)]
pub struct Networks {
    pub list: Vec<wifi_network>,
    pub scanning: bool,
    /// Сколько сетей прокручено вверх.
    pub top: usize,
    pub asked: Option<Form>,
    pub joining: bool,
    /// Чем кончился вход: `WIFI_WHY_...`.
    pub why: u32,
}

/// Анкета: пароль сети или имя и пароль, по которым будут пускать к файлам.
pub struct Form {
    pub to: To,
    /// Имя и пароль; у сети — только пароль.
    pub fields: [String; 2],
    pub now: usize,
    /// Пароль показан буквами: человек нажал на «глаз». Обычно вместо букв — точки.
    pub seen: bool,
}
pub enum To {
    Network(String),
    Share(usize),
}
impl Form {
    pub fn first(&self) -> usize {
        if matches!(self.to, To::Network(_)) { 1 } else { 0 }
    }
    /// Всё ли заполнено.
    pub fn full(&self) -> bool {
        self.fields[self.first()..].iter().all(|field| !field.is_empty())
    }
}

/// Чего плитам не хватает в фактах виджетов.
pub struct Extra<'a> {
    pub shelf: &'a Shelf,
    pub census: &'a Census,
    /// Слова «Настроек»: названия вкладок и строк.
    pub options: &'a Words,
    /// Где кнопка «Пуск» или другой виджет, из которого плита растёт.
    pub from: Option<Rect>,
    pub size: (i32, i32),
}

pub fn network_name(network: &wifi_network) -> &str {
    let end = network.name.iter().position(|&byte| byte == 0).unwrap_or(network.name.len());
    core::str::from_utf8(&network.name[..end]).unwrap_or("?")
}

/// Плита рядом с виджетом, из которого она выросла: над ним или под ним, но целиком на экране.
pub fn beside(from: Option<Rect>, w: i32, h: i32, size: (i32, i32)) -> Rect {
    let Some(from) = from else { return Rect::new((size.0 - w) / 2, (size.1 - h) / 2, w, h) };
    let x = if from.x + from.w / 2 < size.0 / 2 { from.x } else { from.right() - w };
    let y = if from.y > size.1 / 2 { from.y - h - 12 } else { from.bottom() + 12 };
    keep(Rect::new(x, y, w, h), size)
}
/// Плита посреди экрана.
pub fn middle(w: i32, h: i32, size: (i32, i32)) -> Rect {
    Rect::new((size.0 - w) / 2, ((size.1 - h) / 2).max(8), w, h)
}
fn keep(at: Rect, size: (i32, i32)) -> Rect {
    Rect { x: at.x.min(size.0 - at.w - 8).max(8), y: at.y.min(size.1 - at.h - 8).max(8), ..at }
}

impl Popup {
    /// Вопросы ОС лежат выше всего, что человек открыл сам.
    pub fn floor(&self) -> i32 {
        match self {
            Popup::Message { .. } | Popup::Ask(_) | Popup::Hunt(_) | Popup::Loading(_) | Popup::Language => SCREEN_FLOOR_ASK as i32,
            _ => SCREEN_FLOOR_MENU as i32,
        }
    }
    /// Плиту можно бросить: Alt + Tab закрывает её и ведёт к другой программе. Нельзя — пока грузится игра Evo и пока не выбран язык.
    pub fn light(&self) -> bool {
        !matches!(self, Popup::Loading(_) | Popup::Language)
    }
    /// Нарисовать. Ответ — место плиты.
    pub fn draw(&self, c: &mut Canvas, facts: &Facts, extra: &Extra) -> Rect {
        match self {
            Popup::Start { view, query, top } => start(c, facts, extra, *view, query, *top),
            Popup::Menu { title, icon, rows, x, y } => menu(c, title, icon, rows, (*x, *y), extra),
            Popup::List(list) => list.draw(c, extra),
            Popup::Calendar { year, month } => calendar(c, facts, extra, *year, *month),
            Popup::Networks(networks) => networks.draw(c, facts, extra),
            Popup::Sound => sound(c, facts, extra),
            Popup::Weather => weather(c, facts, extra),
            Popup::Playing { focus } => {
                let plate = playing::beside(extra.from, extra.size);
                c.plate(plate, 16);
                playing::draw(c, facts, (plate.x, plate.y), *focus);
                plate
            }
            Popup::Message { icon, title, lines, buttons, .. } => message(c, icon, title, lines, buttons, extra.size),
            Popup::Ask(ask) => ask.draw(c, extra),
            Popup::Hunt(hunt) => hunt.draw(c, extra),
            Popup::Loading(loading) => loading.draw(c, extra),
            Popup::Language => language(c, extra.size),
        }
    }
    /// Клавиша для строки, которую сейчас правят: имя новой группы.
    pub fn edited(&mut self, key: &Key) -> bool {
        let Popup::Ask(Ask { typing: Some(line), .. }) = self else { return false };
        let full = line.text.chars().count() >= LONGEST;
        full && key.sign.is_some_and(|_| !key.ctrl && !key.alt) && key.code != INPUT_KEY_BACKSPACE || line.key(key)
    }
    /// Печатный знак. `true` — он сюда подошёл.
    pub fn typed(&mut self, sign: char) -> bool {
        let field = match self {
            Popup::Start { query, top, .. } => {
                *top = 0;
                query
            }
            Popup::Networks(Networks { asked: Some(form), joining: false, .. }) => &mut form.fields[form.now],
            _ => return false,
        };
        if field.chars().count() < 63 {
            field.push(sign);
        }
        true
    }
    pub fn erased(&mut self) -> bool {
        match self {
            Popup::Start { query, top, .. } => {
                *top = 0;
                query.pop().is_some()
            }
            Popup::Networks(Networks { asked: Some(form), joining: false, .. }) => form.fields[form.now].pop().is_some(),
            _ => false,
        }
    }
}

// ---- Подсказка у кнопки ----

/// Маленькая плашка: что кнопка делает и, тусклее, какими клавишами то же делается. Встаёт чуть ниже и правее указателя, а у
/// нижнего края экрана — выше него. Рисунок — от угла своего листа; ответ — где этому листу быть на экране.
pub fn hint(c: &mut Canvas, text: &str, keys: &str, pointer: (i32, i32), size: (i32, i32)) -> Rect {
    let look = c.look;
    // О программе говорим подробнее: первая строка — что это, под ней тусклее — остальное.
    if let Some((first, rest)) = text.split_once('\n') {
        let rows: Vec<&str> = rest.split('\n').collect();
        let wide = rows.iter().map(|row| c.screen.width(SMALL, row)).chain([c.screen.width(BODY, first)]).max().unwrap_or(0).min(size.0 - 80);
        let (w, h) = (wide + 24, 38 + 20 * rows.len() as i32);
        let y = if pointer.1 + 24 + h + 8 <= size.1 { pointer.1 + 24 } else { pointer.1 - h - 10 };
        let whole = Rect::new(0, 0, w, h);
        c.steps.round(whole, look.pop, 9);
        c.steps.border(whole, look.line, 9);
        c.short(BODY, Rect::new(12, 8, wide, 20), first, look.ink);
        for (row, y) in rows.iter().zip((29..).step_by(20)) {
            c.short(SMALL, Rect::new(12, y, wide, 20), row, look.dim);
        }
        return keep(Rect::new(pointer.0 + 12, y, w, h), size);
    }
    let words = c.screen.width(BODY, text).min(size.0 - 80);
    let more = if keys.is_empty() { 0 } else { c.screen.width(SMALL, keys) + 14 };
    let (w, h) = (words + more + 24, 32);
    let y = if pointer.1 + 24 + h + 8 <= size.1 { pointer.1 + 24 } else { pointer.1 - h - 10 };
    let at = keep(Rect::new(pointer.0 + 12, y, w, h), size);
    let whole = Rect::new(0, 0, w, h);
    c.steps.round(whole, look.pop, 8);
    c.steps.border(whole, look.line, 8);
    c.short(BODY, Rect::new(12, 0, words, h), text, look.ink);
    if more > 0 {
        c.text(SMALL, 12 + words + 14, 0, h, keys, look.dim);
    }
    at
}

/// Полное имя выделенного значка — одной строкой на своём листе, на месте его обычной подписи. Строка шире значка, и куда ей
/// расти, зависит от места значка на экране: у левого края — вправо, у правого — влево, а между ними — в обе стороны, тем
/// больше вправо, чем левее значок. Так она никогда не уходит за край. Ответ — где листу быть на экране.
pub fn wide_name(c: &mut Canvas, name: &str, cell: Rect, size: (i32, i32)) -> Rect {
    let look = c.look;
    let w = (c.screen.width(BODY, name) + 18).clamp(cell.w, size.0 - 16);
    // Доля пути значка от левого края к правому: 0 — у левого, 1 — у правого. Настолько же строка сдвинута влево.
    let way = (size.0 - cell.w).max(1);
    let x = cell.x - (w - cell.w) * cell.x.clamp(0, way) / way;
    let at = Rect::new(x.clamp(8, (size.0 - w - 8).max(8)), cell.y + 3 + 54, w, 23);
    let whole = Rect::new(0, 0, w, at.h);
    c.steps.round(whole, look.lift, 8);
    c.center(BODY, Rect::new(8, 0, w - 16, at.h), &c.screen.fit(BODY, name, w - 16), look.ink);
    at
}

// ---- Меню ----

/// Меню — там, где нажали, а если его вызвал виджет, — рядом с ним.
fn menu(c: &mut Canvas, title: &str, icon: &Icon, rows: &[Row], (x, y): (i32, i32), extra: &Extra) -> Rect {
    let look = c.look;
    // Ширина — по самой длинной строке: значок, слова и, если есть, клавиши справа от них.
    let keys = |c: &Canvas, row: &Row| if row.keys.is_empty() { 0 } else { c.screen.width(SMALL, &row.keys) + 24 };
    let wide = rows.iter().map(|row| c.screen.width(if row.head { LABEL } else { BODY }, &row.text) + 80 + keys(c, row)).max().unwrap_or(0);
    let tick = tick_room(rows);
    let wide = (wide + tick).clamp(250, 460);
    let apart = rows.iter().filter(|row| row.apart).count() as i32 * 13;
    let room = extra.size.1 - 16 - 76; // высота, которая остаётся строкам
    // Шаг строк. Обычно 39 точек; длинное меню на невысоком экране ставит строки теснее, чтобы поместиться целиком.
    let mut pitch = 39;
    while rows.len() as i32 * pitch + apart > room && pitch > 28 {
        pitch -= 1;
    }
    // И так не поместилось — продолжается рядом, вторым столбцом: строка за краем экрана всё равно что потеряна.
    let (mut starts, mut filled, mut longest) = (Vec::new(), 0, 0);
    for (number, row) in rows.iter().enumerate() {
        let one = pitch + if row.apart { 13 } else { 0 };
        if filled > 0 && filled + one > room {
            starts.push(number);
            filled = 0;
        }
        filled += one;
        longest = longest.max(filled);
    }
    let columns = starts.len() as i32 + 1;
    let column = wide.min((extra.size.0 - 16) / columns);
    let (wide, high) = (column * columns, 66 + longest + 10);
    let plate = if extra.from.is_some() { beside(extra.from, wide, high, extra.size) } else { keep(Rect::new(x, y, wide, high), extra.size) };
    c.plate(plate, 16);
    c.icon(icon, plate.x + 20, plate.y + 18, 24, None);
    c.short(LABEL, Rect::new(plate.x + 56, plate.y, plate.w - 72, 60), title, look.ink);
    c.line(plate.x + 16, plate.y + 59, plate.w - 32);
    let (mut left, mut top) = (plate.x, plate.y + 66);
    for (number, row) in rows.iter().enumerate() {
        if starts.contains(&number) {
            (left, top) = (left + column, plate.y + 66);
        }
        if row.apart {
            c.line(left + 16, top + 6, column - 32);
            top += 13;
        }
        let at = Rect::new(left + 10, top, column - 20, pitch - 3);
        if row.head {
            // Заголовок раздела выглядит как заголовок всего меню, только ниже ростом. Места для нажатия у него нет, поэтому и
            // клавиши со стрелками через него перешагивают.
            c.icon(row.icon, left + 20, at.y + (at.h - 24) / 2, 24, None);
            c.short(LABEL, Rect::new(left + 56, at.y, column - 72, at.h), &row.text, look.ink);
            top += pitch;
            continue;
        }
        item(c, at, row, true, tick);
        top += pitch;
    }
    plate
}
/// Место под галочку справа. Есть она хоть у одного пункта — оставляем его у всех: клавиши стоят ровным столбцом, а ширина не зависит от того, что выбрано.
fn tick_room(rows: &[Row]) -> i32 {
    if rows.iter().any(|row| row.now) { 28 } else { 0 }
}
/// Один пункт: одинаков и в меню, и в списке под полем. `icons` — у соседей есть значки, и слова стоят в один столбик.
fn item(c: &mut Canvas, at: Rect, row: &Row, icons: bool, tick: i32) {
    let look = c.look;
    let hot = c.zone(at, row.act.clone());
    if hot {
        c.steps.round(at, look.accent, 9);
    }
    let (ink, dim) = match (hot, row.danger) {
        (true, _) => (look.deep, look.deep),
        (_, true) => (look.red, look.dim),
        _ => (look.ink, look.dim),
    };
    if row.icon.as_ptr() != NONE.as_ptr() {
        c.icon(icons::sized(row.icon, 20), at.x + 12, at.y + (at.h - 20) / 2, 20, if hot || row.danger { Some(ink) } else { None });
    }
    let mut right = at.right() - 12;
    if row.now {
        c.icon(&icons::TICK, right - 18, at.y + (at.h - 18) / 2, 18, Some(if hot { look.deep } else { look.accent }));
    }
    right -= tick;
    if !row.keys.is_empty() {
        right = c.right(SMALL, right, at.y, at.h, &row.keys, dim) - 12;
    }
    let left = at.x + if icons { 44 } else { 14 };
    let text = Rect::new(left, at.y, right - left, at.h);
    if row.note.is_empty() {
        c.short(BODY, text, &row.text, ink);
    } else {
        c.short(BODY, Rect { y: at.y + at.h / 2 - 21, h: 22, ..text }, &row.text, ink);
        c.short(SMALL, Rect { y: at.y + at.h / 2, h: 18, ..text }, &row.note, dim);
    }
}
/// Значка у пункта нет.
pub static NONE: Icon = &[];

// ---- Список под полем ----

/// Список, который окно открыло под своим полем или кнопкой. Те же пункты, что в меню, но без «Пуска» и «Закрыть»: это часть самого окна.
pub struct List {
    pub window: u32,
    pub title: String,
    pub rows: Vec<Row>,
    /// Поле на экране: список встаёт под ним, а не помещается — над ним.
    pub field: Rect,
    /// Сколько строк прокручено вверх.
    pub top: usize,
}
impl List {
    const PAD: i32 = 8;
    const TITLE: i32 = 40;

    fn tall(row: &Row) -> i32 {
        (if row.note.is_empty() { 38 } else { 50 }) + if row.apart { 9 } else { 0 }
    }
    fn head(&self) -> i32 {
        if self.title.is_empty() { 0 } else { Self::TITLE }
    }
    /// Где встанет список и сколько строк в нём видно, если первая — `top`.
    fn place(&self, top: usize, size: (i32, i32)) -> (i32, i32, usize) {
        let frame = 2 * Self::PAD + self.head();
        let need = frame + self.rows.iter().map(Self::tall).sum::<i32>();
        let (below, above) = (size.1 - 12 - self.field.bottom(), self.field.y - 12);
        let under = need <= below || below >= above;
        let room = need.min(if under { below } else { above });
        let (mut high, mut seen) = (frame, 0);
        for row in self.rows.iter().skip(top) {
            if high + Self::tall(row) > room {
                break;
            }
            high += Self::tall(row);
            seen += 1;
        }
        (if under { self.field.bottom() + 4 } else { self.field.y - 4 - high }, high, seen.max(1))
    }
    /// На сколько строк можно прокрутить.
    pub fn hidden(&self, size: (i32, i32)) -> usize {
        (0..self.rows.len()).find(|&top| top + self.place(top, size).2 >= self.rows.len()).unwrap_or(0)
    }
    /// Открыть на том, что выбрано сейчас. Ответ — которое это место из видимых.
    pub fn aim(&mut self, size: (i32, i32)) -> Option<usize> {
        let now = self.rows.iter().position(|row| row.now)?;
        self.top = (0..=now).find(|&top| now < top + self.place(top, size).2).unwrap_or(now).min(self.hidden(size));
        Some(self.rows[self.top..now].iter().filter(|row| !row.head).count())
    }
    fn draw(&self, c: &mut Canvas, extra: &Extra) -> Rect {
        let look = c.look;
        let top = self.top.min(self.hidden(extra.size));
        let (y, high, seen) = self.place(top, extra.size);
        let scroll = seen < self.rows.len();
        let icons = self.rows.iter().any(|row| row.icon.as_ptr() != NONE.as_ptr());
        let tick = tick_room(&self.rows);
        let need = |row: &Row| {
            let words = c.screen.width(BODY, &row.text).max(c.screen.width(SMALL, &row.note));
            let keys = if row.keys.is_empty() { 0 } else { c.screen.width(SMALL, &row.keys) + 24 };
            words + keys + if icons { 44 } else { 14 } + 12 + tick + 2 * Self::PAD
        };
        // Длинные слова не растянут список больше 460 точек, а вот уже своего поля он не бывает.
        let wide = self.rows.iter().map(need).max().unwrap_or(0).min(460).max(self.field.w);
        let plate = Rect::new(self.field.x.min(extra.size.0 - wide - 8).max(8), y, wide, high);
        c.plate(plate, 12);
        if !self.title.is_empty() {
            c.short(LABEL, Rect::new(plate.x + Self::PAD + 14, plate.y + Self::PAD, wide - 44, Self::TITLE - 4), &self.title, look.ink);
        }
        let mut y = plate.y + Self::PAD + self.head();
        let across = wide - 2 * Self::PAD;
        for row in self.rows.iter().skip(top).take(seen) {
            if row.apart {
                c.line(plate.x + 16, y + 4, wide - 32);
                y += 9;
            }
            let high = Self::tall(row) - if row.apart { 9 } else { 0 };
            let at = Rect::new(plate.x + Self::PAD, y, across, high - 2);
            if row.head {
                c.short(SMALL, Rect::new(at.x + 14, at.y, at.w - 28, at.h), &row.text, look.dim);
            } else {
                item(c, at, row, icons, tick);
            }
            y += high;
        }
        if scroll {
            // Полоса — внутри правого поля, посередине: строкам оно остаётся таким же, как левое.
            let track = Rect::new(plate.right() - (Self::PAD + 4) / 2, plate.y + Self::PAD + self.head(), 4, high - 2 * Self::PAD - self.head());
            let grip = (track.h * seen as i32 / self.rows.len() as i32).max(24);
            let last = self.hidden(extra.size).max(1) as i32;
            c.steps.round(track, look.field, 2);
            c.steps.round(Rect::new(track.x, track.y + (track.h - grip) * top as i32 / last, 4, grip), look.muted, 2);
        }
        plate
    }
}

// ---- Календарь ----

fn calendar(c: &mut Canvas, facts: &Facts, extra: &Extra, year: u32, month: u32) -> Rect {
    let look = c.look;
    let plate = beside(extra.from, 340, 376, extra.size);
    c.plate(plate, 16);
    match &facts.now {
        Some(now) => {
            c.text(TITLE, plate.x + 24, plate.y + 14, 34, &widgets::time(facts, now), look.ink);
            c.short(BODY, Rect::new(plate.x + 24, plate.y + 48, plate.w - 48, 24), &widgets::date(c.words, "date.long", now), look.soft);
        }
        None => c.short(BODY, Rect::new(plate.x + 24, plate.y + 14, plate.w - 72, 34), c.say("time.none"), look.dim),
    }
    gear(c, plate.right() - 16, plate.y + 14, "time");
    c.line(plate.x + 16, plate.y + 82, plate.w - 32);
    let head = Rect::new(plate.x + 24, plate.y + 90, plate.w - 48, 36);
    c.short(LABEL, Rect { w: 200, ..head }, &format!("{} {year}", c.say(&format!("month{month}"))), look.ink);
    for (icon, x, step) in [(&icons::LEFT, head.right() - 76, -1), (&icons::RIGHT, head.right() - 36, 1)] {
        let button = Rect::new(x, head.y, 36, 36);
        if c.zone(button, Act::Month(step)) {
            c.steps.round(button, look.hover, 8);
        }
        c.icon(icon, x + 9, head.y + 9, 18, Some(look.soft));
    }
    let wide = (plate.w - 32) / 7;
    let cell = |column: u32, row: i32| Rect::new(plate.x + 16 + column as i32 * wide, plate.y + 132 + row * 34, wide, 32);
    // День недели в каждом столбике: неделя у людей начинается по-разному.
    let day_of = |column: u32| (column + facts.first) % 7;
    for column in 0..7 {
        let day = day_of(column);
        c.center(SMALL, cell(column, 0), c.say(&format!("d{}", day + 1)), if day < 5 { look.dim } else { look.red });
    }
    let first = Date { year, month, day: 1, hour: 0, minute: 0, second: 0 };
    let shift = (widgets::weekday(&first) + 7 - facts.first) % 7;
    for day in 1..=days_in(year, month) {
        let place = shift + day - 1;
        let at = cell(place % 7, 1 + place as i32 / 7);
        let today = facts.now.as_ref().is_some_and(|now| (now.year, now.month, now.day) == (year, month, day));
        if today {
            c.steps.round(Rect::new(at.x + (at.w - 32) / 2, at.y, 32, 32), look.accent, 16);
        }
        c.center(
            BODY,
            at,
            &format!("{day}"),
            if today {
                look.deep
            } else if day_of(place % 7) < 5 {
                look.ink
            } else {
                look.red
            },
        );
    }
    plate
}
pub fn days_in(year: u32, month: u32) -> u32 {
    match month {
        2 => 28 + u32::from(year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)),
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Шестерёнка в углу плиты: та же вещь, но подробно — в «Настройках». `right` — правый край. Ответ — левый.
fn gear(c: &mut Canvas, right: i32, y: i32, what: &'static str) -> i32 {
    let at = Rect::new(right - 34, y, 34, 34);
    let hot = c.zone(at, Act::Option(what));
    if hot {
        c.steps.round(at, c.look.hover, 8);
    }
    c.icon(&icons::GEAR, at.x + 6, at.y + 6, 22, if hot { None } else { Some(c.look.dim) });
    at.x - 6
}

// ---- Погода ----

/// Десятые доли словами: 123 → «12,3». Знак между целым и дробью у языков разный — он в словах (`decimal`).
fn tenths(c: &Canvas, value: u32) -> String {
    format!("{}{}{}", value / 10, c.say("decimal"), value % 10)
}
/// Где встать плите прогноза шириной `w` и высотой `h`. Растёт она из виджета погоды (`from`), а он бывает в трёх местах:
/// на панели внизу — плита над ней, правым краем к краю виджета; на полосе сверху — под ней; плиткой на обоях — слева от
/// всей правой колонки (часы, погода, значки), чтобы и часы, и громкость остались под рукой. Какой случай, видно по самому
/// виджету: плитка на обоях высотой 68.
fn weather_place(from: Option<Rect>, w: i32, h: i32, size: (i32, i32)) -> Rect {
    let Some(from) = from else { return beside(None, w, h, size) };
    let (x, y) = if from.h == 68 {
        (from.x - 12 - w, from.y)
    } else if from.y > size.1 / 2 {
        (from.right() - w, from.y - 12 - h)
    } else {
        (from.right() - w, from.bottom() + 9)
    };
    Rect::new(x.clamp(8, (size.0 - w - 8).max(8)), y.clamp(8, (size.1 - h - 8).max(8)), w, h)
}
/// Кнопка плиты: подложка, значок и слово одной группой посередине. `main` — главная: цвета выбора.
fn weather_button(c: &mut Canvas, at: Rect, icon: Option<Icon>, text: &str, act: Act, main: bool) {
    let look = c.look;
    let hot = c.zone(at, act);
    let (body, ink) = if main { (look.accent, look.deep) } else { (if hot { look.hover } else { look.lift }, look.ink) };
    c.steps.round(at, body, 9);
    if hot && main {
        // Главная кнопка под указателем: линия толщиной 2 внутри, с отступом 3.
        c.steps.border(at.inside(3), look.deep, 6);
        c.steps.border(at.inside(4), look.deep, 5);
    } else if hot {
        c.steps.border(at, look.edge, 9);
    }
    let wide = c.screen.width(BODY, text) + if icon.is_some() { 20 + 8 } else { 0 };
    let mut x = at.x + (at.w - wide) / 2;
    if let Some(icon) = icon {
        c.icon(icon, x, at.y + (at.h - 20) / 2, 20, Some(ink));
        x += 20 + 8;
    }
    c.text(BODY, x, at.y, at.h, text, ink);
}
/// Плита прогноза. Вид — дизайн Codex: `design/DESIGN.md`, раздел «Погода», размеры — `design/export/os_weather.h`. Все числа
/// ниже — оттуда: отсчёт от левого верхнего угла плиты, у текста и значков задана середина по высоте.
///
/// В каких единицах писать ветер и давление, решают слова языка: рядом с названием единицы (`unit.wind`) стоит число, на
/// которое делить присланное службой (`unit.wind.by`: 36 — метры в секунду, 10 — километры в час).
fn weather(c: &mut Canvas, facts: &Facts, extra: &Extra) -> Rect {
    let look = c.look;
    let weather = facts.side.weather.unwrap_or_default();
    let source = facts.side.sources.get(weather.source as usize).cloned().unwrap_or_default();
    let silent = weather.state == WEATHER_SILENT;
    // Шаг строк дней зависит от размера рабочей области: 100, 95 и 90 %.
    let step = match extra.size.1 {
        701.. => 42,
        670.. => 40,
        _ => 38,
    };
    let days = weather.report.map_or(0, |report| i32::from(report.count).min(WEATHER_DAYS as i32));
    // Верх подвала: под днями; дней нет — сразу под показателями; прогноза нет — под пояснением.
    let foot = match weather.report {
        Some(_) if days > 0 => 224 + days * step,
        Some(_) => 180,
        None => 108,
    };
    let plate = weather_place(extra.from, 480, foot + 76, extra.size);
    let (px, py) = (plate.x, plate.y);
    c.plate(plate, 16);
    // Середина строки высотой 30 на заданной высоте: `c.text` ставит текст посередине того, что ему дали.
    let row = |cy: i32| py + cy - 15;
    // Шестерёнка — выбор места; она на своём месте в любом состоянии.
    let gear = Rect::new(px + 424, py + 14, 40, 40);
    let hot = c.zone(gear, Act::Option("weather.place"));
    if hot {
        c.steps.round(gear, look.hover, 9);
    }
    c.icon(&icons::GEAR, px + 444 - 12, py + 34 - 12, 24, Some(if hot { look.accent } else { look.soft }));

    let Some(report) = weather.report else {
        // Прогноза нет: значок состояния, заголовок и пояснение.
        let seen = widgets::weather_seen(c.words, facts);
        c.icon(seen.as_ref().map_or(&icons::PIN as Icon, |seen| seen.icon), px + 46 - 22, py + 56 - 22, 44, None);
        let nowhere = weather.state == WEATHER_NO_PLACE;
        let title = if nowhere { String::from(c.say("weather")) } else { widgets::weather_place(c.words, facts) };
        c.short(TITLE, Rect::new(px + 86, row(38), 412 - 86, 30), &title, look.ink);
        let about = match weather.state {
            WEATHER_NO_PLACE => "weather.none",
            WEATHER_SILENT => "weather.silent",
            _ => "weather.waiting",
        };
        c.short(LABEL, Rect::new(px + 86, row(73), 456 - 86, 30), c.say(about), if silent { look.red } else { look.soft });
        if nowhere {
            weather_button(c, Rect::new(px + 24, py + 120, 432, 38), None, c.say("weather.choose"), Act::Option("weather.place"), true);
            return plate;
        }
        c.line(px + 24, py + foot, 432);
        c.short(BODY, Rect::new(px + 24, row(foot + 38), 270, 30), &source, look.soft);
        if silent {
            weather_button(c, Rect::new(px + 308, py + foot + 19, 148, 38), Some(&icons::RESTART), c.say("weather.refresh"), Act::AskWeather, false);
        }
        return plate;
    };

    // 1. Заголовок: небо, место, под ним — температура и небо словом.
    c.icon(widgets::sky_icon(report.sky, report.day != 0), px + 60 - 36, py + 52 - 36, 72, None);
    c.short(TITLE, Rect::new(px + 114, row(34), 412 - 114, 30), &os::weather::text(&report.place), look.ink);
    let degrees = os::weather::celsius(report.temperature.into());
    c.text(TITLE, px + 114, row(70), 30, &degrees, look.accent);
    let sky = px + 114 + c.screen.width(TITLE, &degrees) + 16;
    c.short(LABEL, Rect::new(sky, row(70), px + 456 - sky, 30), c.say(&format!("sky.{}", report.sky)), look.ink);

    // 2. Три показателя на одной подложке: ветер, давление, осадки за час.
    c.steps.round(Rect::new(px + 16, py + 104, 448, 76), look.head, 12);
    for x in [142, 306] {
        c.steps.fill(Rect::new(px + x, py + 118, 1, 166 - 118), look.line);
    }
    let by = |key: &str, usual: u32| c.say(key).parse::<u32>().ok().filter(|by| *by > 0).unwrap_or(usual);
    let wind = (u32::from(report.wind) + by("unit.wind.by", 10) / 2) / by("unit.wind.by", 10);
    let pressure = if u32::from(report.pressure) == WEATHER_UNKNOWN {
        String::from("—")
    } else {
        let per = by("unit.pressure.by", 1000);
        format!("{} {}", (u32::from(report.pressure) * 1000 + per / 2) / per, c.say("unit.pressure"))
    };
    let facts_now: [(i32, Icon, &str, String); 3] = [
        (79, &icons::WIND, "weather.wind", format!("{wind} {}", c.say("unit.wind"))),
        (224, &icons::PRESSURE, "weather.pressure", pressure),
        (385, &icons::DROP, "weather.rain", format!("{} {}", tenths(c, report.rain.into()), c.say("unit.rain"))),
    ];
    for (center, icon, name, value) in facts_now {
        let name = c.say(name);
        let x = px + center - (20 + 6 + c.screen.width(BODY, name)) / 2;
        c.icon(icon, x, py + 126 - 10, 20, Some(look.blue));
        c.text(BODY, x + 26, row(126), 30, name, look.soft);
        c.center(LABEL, Rect::new(px + center - 70, row(155), 140, 30), &value, look.ink);
    }

    if days > 0 {
        // 3. Заголовки столбцов.
        c.text(LABEL, px + 24, row(206), 30, c.say("weather.forecast"), look.ink);
        c.center(BODY, Rect::new(px + 190 - 44, row(206), 88, 30), c.say("weather.wet"), look.soft);
        c.right(BODY, px + 286, row(206), 30, c.say("weather.low"), look.soft);
        c.right(BODY, px + 456, row(206), 30, c.say("weather.high"), look.soft);
        // Какое сегодня число в самом месте: часы ОС по Гринвичу плюс пояс места.
        let today = facts.clock.map(|now| Date::of(now.saturating_add_signed(report.zone))).map(|date| (date.day, date.month));
        // Одна шкала на все дни: от самого холодного до самого тёплого.
        let shown = &report.days[..days as usize];
        let (coldest, warmest) =
            (shown.iter().map(|day| i32::from(day.low)).min().unwrap_or(0), shown.iter().map(|day| i32::from(day.high)).max().unwrap_or(0));
        let spread = warmest - coldest;
        let point = |degrees: i8| if spread == 0 { 347 } else { 303 + ((i32::from(degrees) - coldest) * 88 + spread / 2) / spread };
        for (number, day) in shown.iter().enumerate() {
            let top = 224 + number as i32 * step;
            let middle = top + step / 2;
            if number > 0 {
                c.line(px + 24, py + top, 432);
            }
            // 4. Когда: «Сегодня» или день недели с числом; выходные — красным.
            if today == Some((day.day.into(), day.month.into())) {
                c.text(LABEL, px + 24, row(middle), 30, c.say("weather.today"), look.accent);
            } else {
                let week = c.say(&format!("d{}", day.weekday % 7 + 1));
                c.text(LABEL, px + 24, row(middle), 30, week, if day.weekday % 7 < 5 { look.ink } else { look.red });
                c.text(LABEL, px + 54, row(middle), 30, &format!("{:02}.{:02}", day.day, day.month), look.soft);
            }
            // 5. Небо дня, осадки за сутки, самое холодное и самое тёплое.
            c.icon(widgets::sky_icon(day.sky, true), px + 124 - 13, py + middle - 13, 26, None);
            let (wet, ink) = if day.rain == 0 {
                (format!("0 {}", c.say("unit.rain")), look.dim)
            } else {
                (format!("{} {}", tenths(c, day.rain.into()), c.say("unit.rain")), look.blue)
            };
            c.center(BODY, Rect::new(px + 190 - 44, row(middle), 88, 30), &wet, ink);
            c.right(LABEL, px + 286, row(middle), 30, &os::weather::degrees(day.low.into()), look.soft);
            c.right(LABEL, px + 456, row(middle), 30, &os::weather::degrees(day.high.into()), look.ink);
            // 6. Шкала: дорожка и на ней отрезок от минимума до максимума этого дня.
            c.steps.round(Rect::new(px + 300, py + middle - 3, 94, 6), look.lift, 3);
            let (from, to) = (point(day.low), point(day.high));
            c.steps.round(Rect::new(px + from - 3, py + middle - 3, to - from + 6, 6), look.accent, 3);
        }
        c.line(px + 24, py + foot, 432);
    }

    // 7. Подвал: чей прогноз и когда получен; служба молчит — сказать об этом над этой строкой.
    let mut about = source;
    if weather.when != 0 {
        let got = Date::of(weather.when.saturating_add_signed(report.zone));
        let other_day = facts.clock.map(|now| Date::of(now.saturating_add_signed(report.zone))).is_some_and(|now| (now.day, now.month) != (got.day, got.month));
        let date = if other_day { format!("{:02}.{:02}, ", got.day, got.month) } else { String::new() };
        about = format!("{about}  ·  {date}{:02}:{:02}", got.hour, got.minute);
    }
    if silent {
        c.short(LABEL, Rect::new(px + 24, row(foot + 26), 270, 30), c.say("weather.silent"), look.red);
    }
    c.short(BODY, Rect::new(px + 24, row(foot + 38 + if silent { 12 } else { 0 }), 270, 30), &about, look.soft);
    // 8. «Обновить».
    weather_button(c, Rect::new(px + 308, py + foot + 19, 148, 38), Some(&icons::RESTART), c.say("weather.refresh"), Act::AskWeather, false);
    plate
}

// ---- Громкость ----

/// Ползунок — двадцать одно место для нажатия, через пять процентов: их и ведут мышью, не отпуская кнопку.
fn sound(c: &mut Canvas, facts: &Facts, extra: &Extra) -> Rect {
    let look = c.look;
    let plate = beside(extra.from, 340, 172, extra.size);
    c.plate(plate, 16);
    let Some(sound) = &facts.side.sound else {
        c.center(BODY, plate, c.say("sound.none"), look.dim);
        return plate;
    };
    c.icon(widgets::sound_icon(sound), plate.x + 20, plate.y + 18, 24, None);
    let edge = gear(c, plate.right() - 16, plate.y + 14, "sound");
    c.short(LABEL, Rect::new(plate.x + 56, plate.y + 14, edge - plate.x - 62, 34), &sound.name, look.ink);
    let track = Rect::new(plate.x + 24, plate.y + 76, plate.w - 48 - 64, 8);
    let step = track.w / 20;
    let end = track.x + sound.volume * step / 5;
    c.steps.round(Rect { w: 20 * step, ..track }, look.field, 4);
    if sound.volume > 0 {
        c.steps.round(Rect { w: end - track.x, ..track }, if sound.muted { look.muted } else { look.accent }, 4);
    }
    c.steps.round(Rect::new(end - 10, track.y - 6, 20, 20), if sound.muted { look.dim } else { look.ink }, 10);
    for place in 0..=20 {
        c.zone(Rect::new(track.x + place * step - step / 2, track.y - 18, step, 44), Act::Volume(place * 5));
    }
    c.right(LABEL, plate.right() - 24, plate.y + 62, 36, &format!("{} %", sound.volume), if sound.muted { look.muted } else { look.ink });
    let row = Rect::new(plate.x + 24, plate.bottom() - 54, plate.w - 48, 36);
    c.short(BODY, Rect { w: row.w - 70, ..row }, c.say("sound.mute"), look.soft);
    switch(c, row.right(), row.y + 4, sound.muted, Act::Mute(!sound.muted));
    plate
}

// ---- Сеть: Wi-Fi и доступ к файлам ----

pub const NETWORKS: usize = 5;

/// Выключатель. Ответ — где кончился его ряд слева.
fn switch(c: &mut Canvas, right: i32, y: i32, on: bool, act: Act) -> i32 {
    let look = c.look;
    let at = Rect::new(right - 52, y, 52, 28);
    let hot = c.zone(at, act);
    c.steps.round(at, if on { look.green } else { look.lift }, 14);
    if hot {
        c.steps.border(at, look.ink, 14);
    }
    c.steps.round(Rect::new(if on { at.right() - 25 } else { at.x + 3 }, at.y + 3, 22, 22), if on { look.pop } else { look.dim }, 11);
    at.x - 12
}

impl Networks {
    fn draw(&self, c: &mut Canvas, facts: &Facts, extra: &Extra) -> Rect {
        let look = c.look;
        let on = facts.wifi.state != WIFI_OFF;
        let plate = beside(extra.from, 420, 526, extra.size);
        c.plate(plate, 16);
        if let Some(form) = &self.asked {
            self.ask(c, Rect::new(plate.x + 24, plate.y + 20, plate.w - 48, plate.h - 40), form, facts);
            return plate;
        }
        c.text(TITLE, plate.x + 24, plate.y + 14, 34, "Wi-Fi", look.ink);
        let edge = gear(c, plate.right() - 16, plate.y + 14, "network");
        switch(c, edge - 6, plate.y + 18, on, Act::Switch(!on));
        let state = match facts.wifi.state {
            WIFI_OFF => c.say("wifi.off").into(),
            WIFI_JOINED => format!("{} {}", c.say("wifi.joined"), facts.wifi.name),
            WIFI_JOINING => format!("{} {}", c.say("wifi.joining"), facts.wifi.name),
            WIFI_SEARCHING => c.say("wifi.searching").into(),
            _ => c.say("wifi.alone").into(),
        };
        c.short(BODY, Rect::new(plate.x + 24, plate.y + 50, plate.w - 48, 24), &state, look.soft);
        let body = Rect::new(plate.x + 16, plate.y + 82, plate.w - 32, NETWORKS as i32 * 44);
        if on {
            self.show(c, body);
        } else {
            c.center(BODY, Rect { h: 60, ..body }, c.say("wifi.turn"), look.dim);
        }
        // Файлы этой ОС — на других компьютерах той же сети.
        let top = body.bottom() + 10;
        c.line(plate.x + 16, top, plate.w - 32);
        c.short(BODY, Rect::new(plate.x + 24, top + 10, plate.w - 48, 26), c.say("share"), look.soft);
        for (place, (_, _, link)) in widgets::SHARES.iter().enumerate() {
            let share = &facts.shares[place];
            let row = Rect::new(plate.x + 24, top + 44 + place as i32 * 62, plate.w - 48, 56);
            let on = share.state != SHARE_OFF;
            let right = switch(c, row.right(), row.y + 14, on, Act::Share(place, !on));
            c.icon(if place == 0 { &icons::FOLDER } else { &icons::NETWORK }, row.x, row.y + 14, 28, None);
            let text = Rect::new(row.x + 42, row.y + 2, right - row.x - 42, 26);
            c.short(BODY, text, c.say(if place == 0 { "share.smb" } else { "share.ftp" }), look.ink);
            // Папки Windows открывают по имени платы: `\\OS31`. Адрес стоит рядом — на случай, если на компьютере
            // имена NetBIOS выключены. По FTP имени нет: там только адрес.
            let named = place == 0 && !facts.host.is_empty();
            let state = match share.state {
                SHARE_OFF => c.say("share.off").into(),
                SHARE_WAITS => c.say("share.waits").into(),
                _ if facts.address.is_empty() => c.say("share.nonet").into(),
                _ if share.guests > 0 && named => format!("{link}{}  ·  {} {}", facts.host, c.say("share.guests"), share.guests),
                _ if share.guests > 0 => format!("{link}{}  ·  {} {}", facts.address, c.say("share.guests"), share.guests),
                _ if named => format!("{link}{}  ·  {}", facts.host, facts.address),
                _ => format!("{link}{}", facts.address),
            };
            c.short(BODY, text.moved(0, 26), &state, if share.state == SHARE_ON { look.accent } else { look.dim });
        }
        plate
    }
    fn show(&self, c: &mut Canvas, body: Rect) {
        let look = c.look;
        if self.list.is_empty() {
            c.center(BODY, Rect { h: 60, ..body }, c.say(if self.scanning { "wifi.scan" } else { "wifi.none" }), look.dim);
        }
        let hidden = self.list.len().saturating_sub(NETWORKS);
        let top = self.top.min(hidden);
        if hidden > 0 {
            let all = self.list.len() as i32;
            c.steps.round(Rect::new(body.right() + 4, body.y + body.h * top as i32 / all, 4, body.h * NETWORKS as i32 / all), look.muted, 2);
        }
        for (place, network) in self.list.iter().enumerate().skip(top).take(NETWORKS) {
            let row = Rect::new(body.x, body.y + (place - top) as i32 * 44, body.w, 40);
            let hot = c.zone(row, Act::Network(place));
            let current = network.flags as u32 & WIFI_CURRENT != 0;
            if hot || current {
                c.steps.round(row, if hot { look.hover } else { look.lift }, 9);
            }
            let bars = widgets::wifi_icon(&widgets::Wifi { state: WIFI_JOINED, signal: network.signal.into(), name: String::new() });
            c.icon(bars, row.x + 10, row.y + 8, 24, None);
            c.short(BODY, Rect::new(row.x + 46, row.y, row.w - 90, row.h), network_name(network), look.ink);
            let mark: Option<Icon> = if current {
                Some(&icons::TICK)
            } else if network.security != 0 {
                Some(&icons::LOCK)
            } else {
                None
            };
            if let Some(mark) = mark {
                c.icon(mark, row.right() - 32, row.y + 10, 20, Some(if current { look.green } else { look.muted }));
            }
        }
    }
    fn ask(&self, c: &mut Canvas, body: Rect, form: &Form, facts: &Facts) {
        let look = c.look;
        let title = match &form.to {
            To::Network(name) => name.as_str(),
            To::Share(place) => c.say(if *place == 0 { "share.smb" } else { "share.ftp" }),
        };
        c.heading(Rect { h: 34, ..body }, title, look.ink);
        let mut top = body.y + 44;
        if let To::Share(place) = form.to {
            // Что это за имя и пароль: их придумывают здесь, а вводят на другом компьютере.
            for key in ["share.why", if place == 0 { "share.why2" } else { "share.open" }] {
                c.short(BODY, Rect::new(body.x, top, body.w, 26), c.say(key), look.dim);
                top += 26;
            }
            top += 8;
        }
        for number in form.first()..2 {
            let key = match form.to {
                To::Network(_) => "wifi.password",
                _ if number == 0 => "share.user",
                _ => "share.password",
            };
            c.short(BODY, Rect::new(body.x, top, body.w, 26), c.say(key), look.dim);
            self.field(c, Rect::new(body.x, top + 30, body.w, 44), form, number);
            top += 86;
        }
        let why = match self.why {
            _ if self.joining => "wifi.wait",
            0 => "",
            WIFI_WHY_PASSWORD => "wifi.why.password",
            WIFI_WHY_ABSENT => "wifi.why.absent",
            WIFI_WHY_SECURITY => "wifi.why.security",
            _ => "wifi.why.other",
        };
        if !why.is_empty() {
            c.short(BODY, Rect::new(body.x, top, body.w, 26), c.say(why), if self.joining { look.soft } else { look.red });
        }
        let buttons = body.bottom() - 40;
        // Пароль скрыт точками, поэтому над кнопками написано, чем он сейчас набирается: язык ввода, Caps Lock и Num Lock
        // (решение пользователя 27.12.2026). Включённый Caps Lock — жёлтым: это самая частая причина «пароль не подошёл».
        let state = |c: &Canvas, light: u32| c.say(if facts.side.locks & light != 0 { "lock.on" } else { "lock.off" });
        let caps = facts.side.locks & INPUT_LIGHT_CAPS != 0;
        let parts = [
            (format!("{} {}", c.say("form.language"), facts.side.typing), look.dim),
            (format!("Caps Lock: {}", state(c, INPUT_LIGHT_CAPS)), if caps { look.yellow } else { look.dim }),
            (format!("Num Lock: {}", state(c, INPUT_LIGHT_NUM)), look.dim),
        ];
        let mut x = body.x;
        for (text, ink) in &parts {
            c.text(SMALL, x, buttons - 30, 22, text, *ink);
            x += c.screen.width(SMALL, text) + 18;
        }
        let half = (body.w - 12) / 2;
        if !self.joining && form.full() {
            c.button(Rect::new(body.x, buttons, half, 38), c.say(if matches!(form.to, To::Network(_)) { "wifi.join" } else { "share.on" }), Act::Join, true);
        }
        c.button(Rect::new(body.right() - half, buttons, half, 38), c.say("back"), Act::Networks, false);
    }
    /// Строка анкеты. Пароль (вторая строка) скрыт точками: экран часто видят и другие (решение пользователя 27.12.2026).
    /// В поле пароля справа стоит «глаз»: нажали — буквы видны, ещё раз — снова точки. Длинный показываем с конца.
    fn field(&self, c: &mut Canvas, field: Rect, form: &Form, number: usize) {
        let look = c.look;
        let now = form.now == number;
        c.zone(field, Act::Field(number));
        let secret = number == 1;
        let dots: String;
        let text: &str = if secret && !form.seen {
            dots = form.fields[number].chars().map(|_| '•').collect();
            &dots
        } else {
            &form.fields[number]
        };
        // «Глаз» занимает правый край поля пароля; словам и языку ввода остаётся место левее.
        c.field(Field { busy: if secret { 44 } else { 0 }, ..Field::new(field, text, now) });
        if secret {
            let eye = Rect::new(field.right() - 40, field.y + 4, 36, field.h - 8);
            let hot = c.zone(eye, Act::Peek);
            if hot {
                c.steps.round(eye, look.hover, 7);
            }
            c.icon(&icons::VIEW, eye.x + 8, eye.y + (eye.h - 20) / 2, 20, Some(if form.seen { look.accent } else { look.muted }));
        }
    }
}

// ---- Сообщения и вопросы ----

pub fn message(c: &mut Canvas, icon: &Icon, title: &str, lines: &[String], choice: &[(&'static str, Act)], size: (i32, i32)) -> Rect {
    let look = c.look;
    let wide = 520;
    // Слова переносятся по пробелам.
    let mut rows: Vec<String> = Vec::new();
    for line in lines {
        let mut row = String::new();
        for word in line.split(' ') {
            let longer = if row.is_empty() { String::from(word) } else { format!("{row} {word}") };
            if c.screen.width(BODY, &longer) > wide - 92 && !row.is_empty() {
                rows.push(core::mem::replace(&mut row, word.into()));
            } else {
                row = longer;
            }
        }
        rows.push(row);
    }
    let high = 74 + rows.len() as i32 * 26 + 74;
    let plate = middle(wide, high, size);
    c.plate(plate, 16);
    c.icon(icon, plate.x + 24, plate.y + 24, 28, None);
    c.short(LABEL, Rect::new(plate.x + 68, plate.y + 20, wide - 92, 36), title, look.ink);
    for (place, row) in rows.iter().enumerate() {
        c.short(BODY, Rect::new(plate.x + 68, plate.y + 66 + place as i32 * 26, wide - 92, 26), row, look.soft);
    }
    buttons(c, plate, choice);
    plate
}
/// Ряд кнопок внизу плиты, прижат вправо. Порядок — как читают, слева направо: первая — главная, последняя — отказ (решение пользователя
/// 29.12.2026). Так же стоят кнопки в «Файлах» и в «Настройках».
pub fn buttons(c: &mut Canvas, plate: Rect, all: &[(&str, Act)]) {
    let width = |c: &Canvas, key: &str| c.screen.width(BODY, c.say(key)).max(70) + 36;
    let mut x = plate.right() - 24 + 12 - all.iter().map(|(key, _)| width(c, key) + 12).sum::<i32>();
    for (place, (key, act)) in all.iter().enumerate() {
        let wide = width(c, key);
        c.button(Rect::new(x, plate.bottom() - 58, wide, 38), c.say(key), act.clone(), place == 0);
        x += wide + 12;
    }
}

fn language(c: &mut Canvas, size: (i32, i32)) -> Rect {
    let look = c.look;
    let all = c.words.all;
    let plate = Rect::new((size.0 - 420) / 2, (size.1 - 110 - all.len() as i32 * 58) / 2, 420, 110 + all.len() as i32 * 58);
    c.plate(plate, 16);
    c.center(TITLE, Rect::new(plate.x, plate.y + 14, plate.w, 40), OS_TITLE, look.ink);
    c.center(BODY, Rect::new(plate.x, plate.y + 54, plate.w, 26), "Language  ·  Язык  ·  Lingua", look.dim);
    for (place, language) in all.iter().enumerate() {
        let at = Rect::new(plate.x + 40, plate.y + 92 + place as i32 * 58, plate.w - 80, 48);
        c.button(at, language.name, Act::Set("shell.language", language.mark.into()), true);
    }
    plate
}

/// Время и настройки могут и не ответить: тогда плиты живут без них.
pub fn month_of(facts: &Facts) -> (u32, u32) {
    facts.now.as_ref().map_or((2026, 12), |now| (now.year, now.month))
}
