//! Панель браузера. Решения пользователя (04.11.2026, для первого TSafari; здесь они те же):
//! - в покое поверх страницы — ТОЛЬКО полупрозрачный глобус в левом верхнем углу, страница занимает весь экран, и ссылки рядом с углом работают;
//! - указатель в самый угол экрана — из-за левого края выезжают «Назад», «Вперёд», «Стоп», «Обновить», глобус встаёт справа от них;
//! - нажали на глобус или на Alt — из-под него вправо выезжает строка адреса, ещё раз — уезжает;
//! - глобус крутится, пока что-то грузится.
//!
//! Размеры, сроки и рисунки — из принятого дизайна (`TSafari VDAC4/design/DESIGN.md`), цвета — из `skin.rs`: тёмная тема такая же, как у первого
//! TSafari, светлая нарисована по ней. Там строку адреса открывала клавиша Windows; в OS31 она всегда открывает «Пуск», и пользователь
//! назначил вместо неё Alt (31.12.2026). Привычные по другим браузерам Ctrl + L и F6 тоже работают.
use crate::{
    book::{self, Place},
    engine::Face,
    glass::{Cover, Globe, Mask, Paint, STRIP, stamp},
    skin::{self, Skin},
};
use os::{
    alloc::{string::String, vec::Vec},
    screen::*,
    ui::Line,
    words::Words,
};

macro_rules! mask {
    ($name:literal, $size:literal) => {
        Mask { data: include_bytes!(concat!("../art/", $name, ".l4")), width: $size, height: $size }
    };
}
static BACK: Mask = mask!("back", 24);
static FORWARD: Mask = mask!("forward", 24);
static STOP: Mask = mask!("stop", 24);
static RELOAD: Mask = mask!("reload", 24);
static GO: Mask = mask!("go", 24);
static SETTINGS: Mask = mask!("settings", 24);
static BOOKMARK: Mask = mask!("bookmark", 24);
static HISTORY: Mask = mask!("history", 24);
pub static WARNING: Mask = mask!("warning", 24);
/// Двенадцать кадров оборота, один под другим.
static GLOBE: &[u8] = include_bytes!("../art/globe_strip.l4");
const GLOBE_FRAME: usize = 512;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Button {
    Back,
    Forward,
    Stop,
    Reload,
    Globe,
    /// Две кнопки внутри строки адреса: открыть и настройки.
    Go,
    Settings,
}
const ROW: [(Button, &Mask); 4] = [(Button::Back, &BACK), (Button::Forward, &FORWARD), (Button::Stop, &STOP), (Button::Reload, &RELOAD)];

/// Горячий угол: столько точек от края, и сколько указателю в нём постоять, мкс.
const CORNER: i32 = 4;
const CORNER_WAIT: u64 = 120_000;
const NAV_RIDE: u64 = 240_000;
const FIELD_RIDE: u64 = 200_000;
/// Столько панель стоит, когда указатель с неё ушёл.
const STAYS: u64 = 600_000;
const FRAME: u64 = 100_000;
/// Ширина кнопок вместе с промежутком до глобуса.
const NAV: i32 = 184;
/// Где начинается строка адреса и сколько отступает от правого края. Её левый конец закрыт глобусом.
const FIELD: i32 = 192;
const EDGE: i32 = 8;
/// Где начинается текст адреса и сколько места справа от него: там метка языка, «Открыть» и «Настройки».
const TEXT: i32 = 244;
const TAIL: i32 = 132;
/// Середины двух кнопок строки — от правого края экрана.
const GO_AT: i32 = 74;
const SETTINGS_AT: i32 = 28;
/// Подсказки: где они, сколько строк и какой высоты.
const LIST: (i32, i32) = (236, 54);
const ROWS: usize = 6;
const HIGH: i32 = 46;

/// То, что едет: куда и когда поехало.
#[derive(Clone, Copy, Default)]
struct Ride {
    open: bool,
    /// С какого места тронулось (0 — спрятано, 1 — на виду) и когда.
    from: f32,
    since: u64,
}
impl Ride {
    fn at(&self, now: u64, time: u64) -> f32 {
        let step = (now.saturating_sub(self.since) as f32 / time as f32).min(1.0);
        if self.open { (self.from + step).min(1.0) } else { (self.from - step).max(0.0) }
    }
    fn end(&self) -> f32 {
        f32::from(u8::from(self.open))
    }
    fn go(&mut self, open: bool, now: u64, time: u64) {
        if self.open != open {
            *self = Ride { open, from: self.at(now, time), since: now };
        }
    }
}
/// Что попросил человек.
#[derive(Clone, PartialEq, Debug)]
pub enum Wish {
    Press(Button),
    Go(String),
}
#[derive(Default)]
pub struct Bar {
    nav: Ride,
    field: Ride,
    line: Line,
    /// Мышью выделяют текст: от какого байта начали.
    grab: Option<usize>,
    /// Подсказки и выбранная из них.
    rows: Vec<(Place, bool)>,
    row: Option<usize>,
    hot: Option<Button>,
    held: Option<Button>,
    /// С какого времени указатель стоит в углу; с какого — ушёл с панели.
    corner: Option<u64>,
    left: Option<u64>,
    /// Панель изменилась, и её пора нарисовать; то же о подсказках.
    dirty: bool,
    list_dirty: bool,
    /// Где кнопки и строка нарисованы в последний раз. Едем, пока они не нарисованы там, где должны остановиться: кадр может опоздать, и считать
    /// по часам, что поездка кончилась, нельзя.
    drawn: (f32, f32),
    frame: usize,
    turned: u64,
    wide: i32,
}
impl Bar {
    pub fn size(&mut self, wide: i32) {
        self.wide = wide;
        (self.dirty, self.list_dirty) = (true, true);
    }
    pub fn stain(&mut self) {
        (self.dirty, self.list_dirty) = (true, true);
    }
    /// Набирают адрес: клавиши — строке.
    pub fn typing(&self) -> bool {
        self.field.open
    }
    pub fn moves(&self, now: u64) -> bool {
        self.corner.is_some() || self.left.is_some() || self.drawn != self.places(now) || self.drawn != (self.nav.end(), self.field.end())
    }
    /// Где сейчас кнопки и строка: 0 — спрятаны, 1 — на виду.
    fn places(&self, now: u64) -> (f32, f32) {
        (self.nav.at(now, NAV_RIDE), self.field.at(now, FIELD_RIDE))
    }
    fn globe_x(&self, now: u64) -> i32 {
        28 + (NAV as f32 * self.nav.at(now, NAV_RIDE)) as i32
    }
    fn field_at(&self) -> Rect {
        Rect::new(FIELD, 8, self.wide - FIELD - EDGE, 40)
    }
    fn list_at(&self) -> Rect {
        Rect::new(LIST.0, LIST.1, self.wide - LIST.0 - EDGE, 16 + self.rows.len() as i32 * HIGH)
    }
    pub fn has_list(&self) -> bool {
        self.field.open && !self.rows.is_empty()
    }

    // ---- Мышь ----

    fn button_at(&self, x: i32, y: i32, now: u64) -> Option<Button> {
        let globe = self.globe_x(now);
        if (x - globe).pow(2) + (y - 28).pow(2) <= 400 {
            return Some(Button::Globe);
        }
        if self.field.open && self.field.at(now, FIELD_RIDE) == 1.0 {
            for (button, at) in [(Button::Go, GO_AT), (Button::Settings, SETTINGS_AT)] {
                if (x - self.wide + at).pow(2) + (y - 28).pow(2) <= 17 * 17 {
                    return Some(button);
                }
            }
        }
        let shift = globe - 28 - NAV;
        let on = self.nav.open && (8..48).contains(&y) && (8..184).contains(&(x - shift));
        on.then(|| ROW[((x - shift - 8) / 44) as usize].0)
    }
    fn row_at(&self, x: i32, y: i32) -> Option<usize> {
        let at = self.list_at();
        let inside = !self.rows.is_empty() && self.field.open && at.has(x, y);
        inside.then(|| ((y - at.y - 8) / HIGH).clamp(0, self.rows.len() as i32 - 1) as usize)
    }
    /// Указатель сдвинулся. `true` — он над панелью, странице о нём знать не надо.
    pub fn point(&mut self, x: i32, y: i32, now: u64) -> bool {
        let hot = self.button_at(x, y, now);
        if hot != self.hot {
            (self.hot, self.dirty) = (hot, true);
        }
        let row = self.row_at(x, y);
        if row.is_some() && row != self.row {
            (self.row, self.list_dirty) = (row, true);
        }
        let corner = (0..CORNER).contains(&x) && (0..CORNER).contains(&y);
        self.corner = corner.then(|| self.corner.unwrap_or(now));
        let over = hot.is_some() || row.is_some() || self.field.open && self.field_at().has(x, y) || self.nav.open && y < STRIP && x < NAV + 48;
        self.left = if over || corner || self.field.open || !self.nav.open { None } else { self.left.or(Some(now)) };
        over
    }
    /// Мышь ушла из окна.
    pub fn leave(&mut self, now: u64) {
        self.point(-1000, -1000, now);
    }
    pub fn hot(&self) -> Option<Button> {
        self.hot
    }
    /// Указатель стоит на тексте адреса.
    pub fn over_text(&self, x: i32, y: i32) -> bool {
        self.field.open && self.hot.is_none() && self.field_at().has(x, y) && x >= LIST.0
    }
    /// Мышь с нажатой кнопкой тянет выделение. `true` — тянула и сейчас.
    pub fn drag(&mut self, screen: &Screen, x: i32) -> bool {
        let Some(from) = self.grab else { return false };
        let to = self.place(screen, x);
        if to != self.line.at || self.line.mark.is_none() {
            (self.line.at, self.line.mark, self.dirty) = (to, Some(from), true);
        }
        true
    }
    /// Нажали или отпустили левую кнопку. Второе в ответе — было ли это на панели.
    pub fn press(&mut self, screen: &Screen, down: bool, x: i32, y: i32, face: &Face, now: u64) -> (Option<Wish>, bool) {
        let over = self.point(x, y, now);
        if !down && self.grab.take().is_some() {
            return (None, true);
        }
        if down {
            // Нажатие на документ, включая ползунок у правого края,
            // не меняет панель. Лишний DRAW отозвал бы ключ PAN у окна.
            self.dirty |= over || self.held != self.hot;
            self.held = self.hot;
            if let Some(row) = self.row_at(x, y) {
                let address = self.rows[row].0.address.clone();
                self.shut(now);
                return (Some(Wish::Go(address)), true);
            }
            if self.over_text(x, y) {
                // Курсор встаёт туда, куда показали; поведут мышь дальше — текст выделится.
                let at = self.place(screen, x);
                self.line.put(at);
                self.grab = Some(at);
            } else if self.field.open && !over {
                self.shut(now); // нажали на страницу: строка закрывается, а нажатие достаётся странице
            }
            return (None, over);
        }
        let held = self.held.take();
        self.dirty |= held.is_some();
        let hit = held.filter(|held| self.hot == Some(*held));
        match hit {
            Some(Button::Globe) if self.field.open => self.shut(now),
            Some(Button::Globe) => self.open(&face.address, now),
            Some(Button::Go) => return (self.enter(now), true),
            Some(Button::Settings) => {
                self.shut(now);
                return (Some(Wish::Go("about:settings".into())), true);
            }
            Some(button) if self.can(button, face) => return (Some(Wish::Press(button)), true),
            _ => {}
        }
        (None, over || held.is_some())
    }
    fn can(&self, button: Button, face: &Face) -> bool {
        match button {
            Button::Back => face.back,
            Button::Forward => face.forward,
            Button::Stop => face.loading,
            Button::Reload => !face.loading,
            Button::Globe | Button::Go | Button::Settings => true,
        }
    }

    // ---- Строка адреса ----

    pub fn open(&mut self, address: &str, now: u64) {
        let address = if address.starts_with("about:") { "" } else { address };
        // Прежний адрес выделен целиком: первая же буква его заменит.
        self.line = Line { mark: (!address.is_empty()).then_some(0), ..Line::new(address) };
        self.grab = None;
        (self.rows, self.row) = (Vec::new(), None);
        self.nav.go(true, now, NAV_RIDE);
        // Сначала выезжают кнопки, за ними — строка.
        let late = if self.nav.at(now, NAV_RIDE) < 1.0 { NAV_RIDE } else { 0 };
        if !self.field.open {
            self.field = Ride { open: true, from: self.field.at(now, FIELD_RIDE), since: now + late };
        }
        (self.left, self.dirty, self.list_dirty) = (None, true, true);
    }
    pub fn shut(&mut self, now: u64) {
        self.field.go(false, now, FIELD_RIDE);
        (self.rows, self.row, self.grab) = (Vec::new(), None, None);
        (self.left, self.dirty, self.list_dirty) = (Some(now), true, true);
    }
    /// Открыть набранное или выбранную подсказку.
    fn enter(&mut self, now: u64) -> Option<Wish> {
        let text = self.row.and_then(|row| self.rows.get(row)).map_or_else(|| self.line.text.clone(), |row| row.0.address.clone());
        self.shut(now);
        (!text.trim().is_empty()).then_some(Wish::Go(text))
    }
    pub fn key(&mut self, key: &Key, now: u64) -> Option<Wish> {
        use os::abi::*;
        self.dirty = true;
        match key.code {
            INPUT_KEY_ESC if !self.rows.is_empty() => (self.rows, self.row, self.list_dirty) = (Vec::new(), None, true),
            INPUT_KEY_ESC => self.shut(now),
            INPUT_KEY_ENTER | INPUT_KEY_PAD_ENTER => return self.enter(now),
            INPUT_KEY_DOWN | INPUT_KEY_UP if !self.rows.is_empty() => {
                let count = self.rows.len();
                let step = if key.code == INPUT_KEY_DOWN { 1 } else { count };
                // Строка «ничего не выбрано» стоит между последней и первой.
                let next = (self.row.map_or(0, |row| row + 1) + step) % (count + 1);
                (self.row, self.list_dirty) = (next.checked_sub(1), true);
            }
            _ => {
                let before = self.line.text.clone();
                if self.line.key(key) && self.line.text != before {
                    self.rows = book::suggest(&self.line.text, ROWS);
                    (self.row, self.list_dirty) = (None, true);
                }
            }
        }
        None
    }

    // ---- Время ----

    /// Проверить сроки. `true` — панель пора нарисовать.
    pub fn tick(&mut self, face: &Face, now: u64) -> bool {
        if self.corner.is_some_and(|since| now - since >= CORNER_WAIT) {
            self.nav.go(true, now, NAV_RIDE);
        }
        if self.left.is_some_and(|since| now - since >= STAYS) && !self.field.open && self.held.is_none() {
            self.nav.go(false, now, NAV_RIDE);
            self.left = None;
        }
        if !face.loading && self.frame != 0 {
            (self.frame, self.dirty) = (0, true); // приехали: глобус встаёт, как стоял
        }
        if face.loading && now - self.turned >= FRAME {
            (self.frame, self.turned, self.dirty) = ((self.frame + 1) % 12, now, true);
        }
        let places = self.places(now);
        let moved = core::mem::replace(&mut self.drawn, places) != places;
        core::mem::take(&mut self.dirty) || moved
    }

    // ---- Рисунок ----

    pub fn cover(&self, screen: &Screen, skin: &Skin, words: &Words, face: &Face, now: u64) -> Cover {
        let globe = self.globe_x(now);
        let shift = globe - 28 - NAV;
        let mut cover = Cover { area: Rect::new(globe - 20, 8, 40, 40), ..Cover::default() };
        let paints = &mut cover.paints;
        let icon = |paints: &mut Vec<Paint>, mask: &Mask, x: i32, down: bool, color: u32| {
            paints.push(Paint::Mask { mask: *mask, x: x + i32::from(down), y: 16 + i32::from(down), color, part: 255 });
        };
        // Круг под значком: указатель над кнопкой или кнопка нажата.
        let circle = |paints: &mut Vec<Paint>, button: Button, center: i32, radius: i32| {
            let hot = self.hot == Some(button) && self.can(button, face);
            let down = hot && self.held == Some(button);
            if hot {
                let at = Rect::new(center - radius, 28 - radius, radius * 2, radius * 2);
                plate(paints, at, radius, if down { skin.pressed } else { skin.hover }, skin.state_border.then_some(skin.mint));
            }
            down
        };
        let ride = self.nav.at(now, NAV_RIDE);
        if ride > 0.0 {
            cover.area = Rect::new(0, 8, globe + 20, 40);
            plate(paints, Rect::new(8 + shift, 8, 176, 40), 10, skin.navy, skin.plate_border.then_some(skin.edge));
            for (number, (button, mask)) in ROW.iter().enumerate() {
                let center = 30 + shift + number as i32 * 44;
                let down = circle(paints, *button, center, 18);
                let color = if !self.can(*button, face) { skin.disabled } else if *button == Button::Stop { skin.amber } else { skin.ui_text };
                icon(paints, mask, center - 12, down, color);
            }
        }
        let field = self.field.at(now, FIELD_RIDE);
        let whole = self.field_at();
        // Строка выезжает из-под глобуса: пока едет, видна её правая часть.
        let away = ((1.0 - field) * whole.w as f32) as i32;
        if whole.w - away >= 40 {
            cover.area = Rect::new(0, 8, whole.right() - away, 40);
            plate(paints, Rect { w: whole.w - away, ..whole }, 20, skin.navy, Some(skin.mint));
            let right = self.wide - away;
            for x in [LIST.0, right - 52] {
                if x >= LIST.0 {
                    paints.push(Paint::Plate { at: Rect::new(x, 16, 1, 24), radius: 0, color: skin.edge, part: 255 });
                }
            }
            for (button, mask, at, color) in [(Button::Go, &GO, GO_AT, skin.mint), (Button::Settings, &SETTINGS, SETTINGS_AT, skin.ui_text)] {
                if right - at - 12 > LIST.0 {
                    let down = circle(paints, button, right - at, 17);
                    icon(paints, mask, right - at - 12, down, color);
                }
            }
            cover.room = Rect::new(LIST.0 + 1, 8, (right - 93 - LIST.0).max(0), 40);
            self.write(screen, skin, words, away, &mut cover.steps);
        }
        // Глобус — поверх всего; под рукой он плотнее, а рядом с кнопками непрозрачный.
        let hot = self.hot == Some(Button::Globe);
        let quiet = if hot { skin::HOVER } else { skin::REST };
        let part = quiet + ((skin::OPEN - quiet) as f32 * ride) as u32;
        let (disk, land) = if hot || ride > 0.0 { (skin.globe_bg, skin.globe) } else { (skin.globe_rest_bg, skin.globe_rest) };
        let map = Mask { data: &GLOBE[self.frame * GLOBE_FRAME..(self.frame + 1) * GLOBE_FRAME], width: 32, height: 32 };
        cover.paints.push(Paint::Globe(Globe { map, x: globe, y: 28, disk, land, part, whole: skin.globe_group_alpha, rim: skin.globe_border }));
        cover
    }
    /// Подсказка под кнопкой: что она делает и какими клавишами то же самое.
    pub fn tip(&self, screen: &Screen, skin: &Skin, words: &Words, button: Button, now: u64) -> (Rect, Steps) {
        let (text, keys) = about(button);
        let text = words.say(text);
        let (wide, more) = (screen.width(LABEL, text), if keys.is_empty() { 0 } else { screen.width(BODY, keys) + 24 });
        let center = match button {
            Button::Globe => self.globe_x(now),
            Button::Go => self.wide - GO_AT,
            Button::Settings => self.wide - SETTINGS_AT,
            _ => 30 + ROW.iter().position(|one| one.0 == button).unwrap_or(0) as i32 * 44,
        };
        let w = 24 + wide + more;
        let at = Rect::new((center - 22).min(self.wide - EDGE - w).max(EDGE), 62, w, 36);
        let mut steps = Steps::new();
        framed(&mut steps, at, 6, skin.navy, skin.plate_border.then_some(skin.edge));
        steps.text(LABEL, at.x + 12, at.y + (at.h - screen.line(LABEL)) / 2, text, skin.ui_text);
        if more > 0 {
            steps.text(BODY, at.x + 12 + wide + 24, at.y + (at.h - screen.line(BODY)) / 2, keys, skin.ui_muted);
        }
        (at, steps)
    }
    /// Какая часть адреса видна: длинный сдвигается так, чтобы был виден курсор.
    fn seen(&self, screen: &Screen) -> (usize, usize) {
        let (text, at, room) = (self.line.text.as_str(), self.line.at, self.wide - TAIL - TEXT);
        let (mut from, mut to) = (0, text.len());
        while from < at && screen.width(LABEL, &text[from..at]) > room {
            from += text[from..].chars().next().map_or(1, char::len_utf8);
        }
        while to > at && screen.width(LABEL, &text[from..to]) > room {
            to -= text[..to].chars().next_back().map_or(1, char::len_utf8);
        }
        (from, to)
    }
    /// Перед какой буквой встать курсору, если показали сюда: у той границы между буквами, что ближе.
    fn place(&self, screen: &Screen, x: i32) -> usize {
        let (from, to) = self.seen(screen);
        let text = &self.line.text;
        let far = |place: &usize| (TEXT + screen.width(LABEL, &text[from..*place]) - x).abs();
        text[from..to].char_indices().map(|(at, _)| from + at).chain([to]).min_by_key(far).unwrap_or(to)
    }
    /// Адрес, выделение, курсор и метка языка.
    fn write(&self, screen: &Screen, skin: &Skin, words: &Words, away: i32, steps: &mut Steps) {
        let (left, line) = (TEXT - away, screen.line(LABEL));
        let (text, at) = (self.line.text.as_str(), self.line.at);
        let (from, to) = self.seen(screen);
        let wide = |from: usize, to: usize| screen.width(LABEL, &text[from..to]);
        let y = 8 + (40 - line) / 2;
        let (start, end) = self.line.chosen();
        let (start, end) = (start.clamp(from, to), end.clamp(from, to));
        if text.is_empty() {
            steps.text(LABEL, left + 6, y, words.say("bar.hint"), skin.ui_muted);
        }
        steps.text(LABEL, left, y, &text[from..to], skin.ui_text);
        if start < end {
            let x = left + wide(from, start);
            steps.round(Rect::new(x - 2, 15, wide(start, end) + 4, 27), skin.selection, 2);
            steps.text(LABEL, x, y, &text[start..end], skin.selection_text);
        }
        let last = at == text.len();
        let caret = left + wide(from, at) + if last { 2 } else { -1 };
        steps.fill(Rect::new(caret, 17, 2, 23), if start < end { skin.selection_caret } else { skin.mint });
        // Каким языком наберутся буквы. Пока едем, метки нет: она появится вместе с готовой строкой.
        if let Some(mark) = typing().filter(|_| away == 0) {
            let chip = Rect::new(if last && start == end { caret + 6 } else { self.wide - TAIL + 6 }, 17, 32, 22);
            steps.border(chip, skin.mint, 5);
            steps.text(SMALL, chip.x + (chip.w - screen.width(SMALL, &mark)) / 2, chip.y + (chip.h - screen.line(SMALL)) / 2, &mark, skin.mint);
        }
    }
    /// Список подсказок, если он изменился: `Some(None)` — его больше нет.
    pub fn list(&mut self, screen: &Screen, skin: &Skin) -> Option<Option<(Rect, Steps)>> {
        if !core::mem::take(&mut self.list_dirty) {
            return None;
        }
        if !self.has_list() {
            return Some(None);
        }
        let at = self.list_at();
        let mut steps = Steps::new();
        framed(&mut steps, at, 8, skin.navy, Some(skin.edge));
        for (number, (place, mark)) in self.rows.iter().enumerate() {
            let row = Rect::new(at.x + 8, at.y + 8 + number as i32 * HIGH, at.w - 16, HIGH - 2);
            let chosen = self.row == Some(number);
            if chosen {
                framed(&mut steps, row, 6, skin.panel, skin.state_border.then_some(skin.mint));
            }
            let (icon, title) = if chosen { (skin.mint, skin.ui_text) } else { (skin.ui_muted, skin.suggestion_title) };
            stamp(&mut steps, if *mark { BOOKMARK } else { HISTORY }, row.x + 12, row.y + 10, icon, if chosen { skin.panel } else { skin.navy });
            let bare = place.address.split_once("://").map_or(place.address.as_str(), |(_, rest)| rest).trim_end_matches('/');
            let bare = screen.fit(BODY, bare, row.w * 2 / 5);
            let wide = screen.width(BODY, &bare);
            let name = screen.fit(LABEL, &place.title, row.w - 44 - 16 - 30 - wide);
            steps.text(LABEL, row.x + 44, row.y + (row.h - screen.line(LABEL)) / 2, &name, title);
            steps.text(BODY, row.right() - 16 - wide, row.y + (row.h - screen.line(BODY)) / 2, &bare, skin.suggestion_url);
        }
        Some(Some((at, steps)))
    }
}
/// Плашка с круглыми углами; край, если он есть, — внутри неё.
fn plate(paints: &mut Vec<Paint>, at: Rect, radius: i32, color: u32, edge: Option<u32>) {
    if let Some(color) = edge {
        paints.push(Paint::Plate { at, radius, color, part: 255 });
    }
    let by = i32::from(edge.is_some());
    paints.push(Paint::Plate { at: at.inside(by), radius: radius - by, color, part: 255 });
}
/// То же, но рисует служба экрана: для плашек поверх страницы.
pub fn framed(steps: &mut Steps, at: Rect, radius: i32, color: u32, edge: Option<u32>) {
    steps.round(at, color, radius);
    if let Some(edge) = edge {
        steps.border(at, edge, radius);
    }
}
/// Подсказка кнопки: ключ слов и клавиши.
fn about(button: Button) -> (&'static str, &'static str) {
    match button {
        Button::Back => ("tip.back", "Alt+←"),
        Button::Forward => ("tip.forward", "Alt+→"),
        Button::Stop => ("tip.stop", "Esc"),
        Button::Reload => ("tip.reload", "F5"),
        Button::Globe => ("tip.address", "Alt"),
        Button::Go => ("tip.go", "Enter"),
        Button::Settings => ("tip.settings", ""),
    }
}
