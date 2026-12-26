//! То, что появляется поверх всего и уходит, когда больше не нужно: меню, календарь, громкость, сети Wi-Fi, вопросы и сообщения. «Пуск» —
//! в `start.rs`, окна о программах — в `ask.rs`.
//!
//! Всё это рисуется на одном прозрачном листе во весь экран: нажатие мимо плиты попадает в него же и закрывает её.
use crate::{
    ask::{Ask, Hunt, LONGEST},
    canvas::{Act, Canvas},
    play::Loading,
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
    words::Words,
};

pub enum Popup {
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
}
impl Row {
    pub fn new(icon: Icon, text: &str, act: Act) -> Row {
        Row { icon, text: text.into(), act, apart: false, danger: false }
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
    /// Нарисовать. Ответ — место плиты.
    pub fn draw(&self, c: &mut Canvas, facts: &Facts, extra: &Extra) -> Rect {
        match self {
            Popup::Start { view, query, top } => start(c, facts, extra, *view, query, *top),
            Popup::Menu { title, icon, rows, x, y } => menu(c, title, icon, rows, (*x, *y), extra),
            Popup::Calendar { year, month } => calendar(c, facts, extra, *year, *month),
            Popup::Networks(networks) => networks.draw(c, facts, extra),
            Popup::Sound => sound(c, facts, extra),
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

// ---- Меню ----

/// Меню — там, где нажали, а если его вызвал виджет, — рядом с ним.
fn menu(c: &mut Canvas, title: &str, icon: &Icon, rows: &[Row], (x, y): (i32, i32), extra: &Extra) -> Rect {
    let look = c.look;
    const PITCH: i32 = 39;
    let wide = rows.iter().map(|row| c.screen.width(BODY, &row.text) + 80).max().unwrap_or(0).clamp(250, 420);
    let apart = rows.iter().filter(|row| row.apart).count() as i32 * 13;
    let high = 66 + rows.len() as i32 * PITCH + apart + 10;
    let plate = if extra.from.is_some() { beside(extra.from, wide, high, extra.size) } else { keep(Rect::new(x, y, wide, high), extra.size) };
    c.plate(plate, 16);
    c.icon(icon, plate.x + 20, plate.y + 18, 24, None);
    c.short(LABEL, Rect::new(plate.x + 56, plate.y, plate.w - 72, 60), title, look.ink);
    c.line(plate.x + 16, plate.y + 59, plate.w - 32);
    let mut top = plate.y + 66;
    for row in rows {
        if row.apart {
            c.line(plate.x + 16, top + 6, plate.w - 32);
            top += 13;
        }
        let at = Rect::new(plate.x + 10, top, plate.w - 20, PITCH - 3);
        let hot = c.zone(at, row.act.clone());
        if hot {
            c.steps.round(at, look.accent, 9);
        }
        let ink = if hot {
            look.deep
        } else if row.danger {
            look.red
        } else {
            look.ink
        };
        let tint = if hot || row.danger { Some(ink) } else { None };
        c.icon(row.icon, at.x + 12, at.y + 8, 20, tint);
        c.short(BODY, Rect::new(at.x + 44, at.y, at.w - 54, at.h), &row.text, ink);
        top += PITCH;
    }
    plate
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
            self.ask(c, Rect::new(plate.x + 24, plate.y + 20, plate.w - 48, plate.h - 40), form);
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
            let right = switch(c, row.right(), row.y + 12, on, Act::Share(place, !on));
            c.icon(if place == 0 { &icons::FOLDER } else { &icons::NETWORK }, row.x, row.y + 12, 28, None);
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
    fn ask(&self, c: &mut Canvas, body: Rect, form: &Form) {
        let look = c.look;
        let title = match &form.to {
            To::Network(name) => name.as_str(),
            To::Share(place) => c.say(if *place == 0 { "share.smb" } else { "share.ftp" }),
        };
        c.short(TITLE, Rect { h: 34, ..body }, title, look.ink);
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
        let half = (body.w - 12) / 2;
        if !self.joining && form.full() {
            c.button(Rect::new(body.x, buttons, half, 38), c.say(if matches!(form.to, To::Network(_)) { "wifi.join" } else { "share.on" }), Act::Join, true);
        }
        c.button(Rect::new(body.right() - half, buttons, half, 38), c.say("back"), Act::Networks, false);
    }
    /// Строка анкеты. Пароль видно: человек печатает его с бумажки, а не прячет от себя. Длинный показываем с конца.
    fn field(&self, c: &mut Canvas, field: Rect, form: &Form, number: usize) {
        let look = c.look;
        let now = form.now == number;
        c.zone(field, Act::Field(number));
        c.steps.round(field, look.field, 9);
        c.steps.border(field, if now { look.accent } else { look.edge }, 9);
        let whole = &form.fields[number];
        let mut from = 0;
        while c.screen.width(LABEL, &whole[from..]) > field.w - 28 {
            from += whole[from..].chars().next().map_or(1, char::len_utf8);
        }
        let text = &whole[from..];
        c.text(LABEL, field.x + 12, field.y, field.h, text, look.ink);
        if now {
            c.steps.fill(Rect::new(field.x + 13 + c.screen.width(LABEL, text), field.y + 11, 2, 22), look.accent);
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
/// Ряд кнопок внизу плиты, от правого края: первая — главная.
pub fn buttons(c: &mut Canvas, plate: Rect, all: &[(&str, Act)]) {
    let mut x = plate.right() - 24;
    for (place, (key, act)) in all.iter().enumerate() {
        let text = c.say(key);
        let width = c.screen.width(BODY, text).max(70) + 36;
        x -= width;
        c.button(Rect::new(x, plate.bottom() - 58, width, 38), text, act.clone(), place == 0);
        x -= 12;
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
