//! Окна поверх листа: из чего сделаны «Открыть», «Сохранить как» и вопросы.
//!
//! Пока окно открыто, лист под ним затемнён и
//! не отвечает: сначала — ответ на вопрос.
//!
//! ПЕРЕРИСОВКА. Затемнение и тень полупрозрачны: положить их второй раз на то же место — станет вдвое темнее. Поэтому их
//! рисуют один раз, когда окно открылось (`fresh`), а потом переписывают только плотную середину.
use os::{
    abi::*,
    alloc::{string::String, vec::Vec},
    files::Files,
    icons::{self, Icon},
    screen::*,
    ui::{Canvas, Zone},
    words::Words,
};

/// Чем пользуются окна.
pub struct Env<'a> {
    pub screen: &'a Screen,
    pub look: &'static Look,
    pub words: &'a Words,
    pub files: &'static Files,
    pub size: (i32, i32),
}
impl Env<'_> {
    pub fn say(&self, key: &str) -> &'static str {
        self.words.say(key)
    }
}

/// На что можно показать мышью.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hit {
    Close,
    Up,
    Fresh,
    Crumb(usize),
    Disk(usize),
    Row(usize),
    /// Полоса прокрутки списка.
    Track,
    Name,
    Kind,
    Codec,
    /// Строка открытого списка.
    Choice(usize),
    Button(usize),
    /// Крестик в строке списка: перестать качать.
    Stop(usize),
}

/// Указатель над окном: на чём стоит, давно ли, показана ли подсказка.
#[derive(Default)]
pub struct Aim {
    pub hot: Option<Hit>,
    since: u64,
    pub tip: bool,
    /// На чём нажали: сработает, если там же и отпустят.
    held: Option<Hit>,
}
impl Aim {
    /// Указатель передвинулся. `true` — подсветка изменилась.
    pub fn at(&mut self, zones: &[Zone<Hit>], x: i32, y: i32) -> bool {
        // Нарисованное позже лежит выше: ищем с конца.
        let hot = zones.iter().rev().find(|zone| zone.at.has(x, y)).map(|zone| zone.act);
        if hot == self.hot {
            return false;
        }
        (self.hot, self.since, self.tip) = (hot, os::clock_us(), false);
        true
    }
    /// Нажали и отпустили на одном и том же месте.
    pub fn click(&mut self, mouse: &Mouse) -> Option<Hit> {
        if mouse.pressed(1) {
            (self.held, self.tip) = (self.hot, false);
        }
        if mouse.released(1) { self.held.take().filter(|held| Some(*held) == self.hot) } else { None }
    }
    /// Постоял 0,4 с — пора показать подсказку.
    pub fn ripe(&mut self) -> bool {
        let ripe = !self.tip && self.held.is_none() && self.hot.is_some() && os::clock_us() >= self.since + 400_000;
        self.tip |= ripe;
        ripe
    }
    /// Подсказка вот-вот появится: ждать событий надо недолго.
    pub fn waits(&self) -> bool {
        self.hot.is_some() && !self.tip
    }
}

/// Долгое дело: файл читается или пишется. Карта Evo пишет десятки килобайтов в секунду, и большой документ — это многие
/// секунды: человек должен видеть, что программа не зависла. Быстрое дело плашкой не мелькает.
pub struct Slow<'a> {
    pub env: Env<'a>,
    pub window: u32,
    /// Слова: «Читаю файл…».
    pub key: &'static str,
    pub since: u64,
    pub percent: Option<u64>,
}
impl<'a> Slow<'a> {
    pub fn new(env: Env<'a>, window: u32, key: &'static str) -> Slow<'a> {
        Slow { env, window, key, since: os::clock_us(), percent: None }
    }
    /// Сделано столько из стольких.
    pub fn tell(&mut self, done: usize, whole: usize) {
        let percent = done as u64 * 100 / whole.max(1) as u64;
        if self.percent == Some(percent) || self.percent.is_none() && os::clock_us() < self.since + 500_000 {
            return;
        }
        let (look, screen) = (self.env.look, self.env.screen);
        let at = middle(self.env.size, 428, 100);
        let mut steps = Steps::new();
        if self.percent.is_none() {
            steps.shape(at.moved(0, 5), 112 << 24 | look.shadow, 14, 0, 36);
        }
        steps.round(at, look.pop, 14);
        steps.border(at, look.edge, 14);
        let text = os::alloc::format!("{} {percent} %", self.env.say(self.key));
        // Место слов не зависит от числа: иначе они ездили бы от каждого процента.
        let widest = os::alloc::format!("{} 100 %", self.env.say(self.key));
        steps.text(LABEL, at.x + (at.w - screen.width(LABEL, &widest)) / 2, at.y + 36 - screen.line(LABEL) / 2, &text, look.ink);
        let track = Rect::new(at.x + 24, at.bottom() - 36, at.w - 48, 8);
        steps.round(track, look.lift, 4);
        steps.round(Rect { w: (track.w * percent as i32 / 100).max(8), ..track }, look.accent, 4);
        let _ = screen.draw(self.window, &steps);
        self.percent = Some(percent);
    }
}

/// Середина окна программы.
pub fn middle(size: (i32, i32), w: i32, h: i32) -> Rect {
    Rect::new((size.0 - w) / 2, (size.1 - h) / 2, w, h)
}
/// Корпус окна: шапка со значком, названием и крестиком.
pub fn frame(c: &mut Canvas<Hit>, at: Rect, fresh: bool, icon: Icon, title: &str, hot: Option<Hit>) {
    let look = c.look;
    if fresh {
        c.steps.shape(at.moved(0, 8), 144 << 24 | look.shadow, 18, 0, 60);
        c.steps.round(at, look.pop, 18);
        c.steps.border(at, look.edge, 18);
    } else {
        // Без углов: там нет ничего, а сглаженный край, положенный дважды, стал бы грубее. Рисуем `round`, а не `fill`:
        // краску они приводят к 65 тысячам цветов экрана по-разному, и углы вышли бы чуть другого цвета, чем середина.
        c.steps.round(Rect::new(at.x + 18, at.y + 1, at.w - 36, at.h - 2), look.pop, 1);
        c.steps.round(Rect::new(at.x + 1, at.y + 18, at.w - 2, at.h - 36), look.pop, 1);
    }
    let middle = at.y + 38;
    c.icon(icon, at.x + 24, middle - 12, 24, None);
    let close = Rect::new(at.right() - 24 - 32, middle - 16, 32, 32);
    c.short(TITLE, Rect::new(at.x + 62, middle - 20, close.x - at.x - 78, 40), title, look.ink);
    let lit = hot == Some(Hit::Close);
    if lit {
        c.steps.round(close, look.red, 8);
    }
    c.icon(icons::CLOSE, close.x + 7, close.y + 7, 18, Some(if lit { look.pop } else { look.dim }));
    c.zones.push(Zone { at: close, act: Hit::Close });
}
/// Кнопка внизу окна.
pub struct Button {
    pub text: &'static str,
    pub main: bool,
    pub off: bool,
}
/// Ряд кнопок у правого нижнего угла: главная — первая, «Отмена» — последняя, как во всей ОС. Ответ — где начинается первая.
pub fn buttons(c: &mut Canvas<Hit>, at: Rect, row: &[Button], hot: Option<Hit>, focus: Option<usize>) -> i32 {
    let look = c.look;
    let mut right = at.right() - 24;
    for (number, one) in row.iter().enumerate().rev() {
        let wide = (c.screen.width(BODY, one.text) + 32).max(104);
        let place = Rect::new(right - wide, at.bottom() - 24 - 40, wide, 40);
        let lit = hot == Some(Hit::Button(number)) && !one.off;
        let (back, ink) = match (one.off, one.main) {
            (true, _) => (look.hover, look.muted),
            (_, true) => (look.accent, look.deep),
            _ => (look.lift, look.ink),
        };
        c.steps.round(place, back, 9);
        if lit {
            c.steps.border(place, if one.main { look.ink } else { look.accent }, 9);
        }
        if focus == Some(number) {
            c.steps.border(place.inside(-3), look.accent, 12);
            c.steps.border(place.inside(-2), look.accent, 11);
        }
        c.center(BODY, place.inside(4), one.text, ink);
        c.zones.push(Zone { at: place, act: Hit::Button(number) });
        right = place.x - 10;
    }
    right + 10
}
/// Разбить текст на строки по словам.
pub fn wrap(screen: &Screen, font: u32, text: &str, width: i32) -> Vec<String> {
    let (mut rows, space): (Vec<String>, _) = (Vec::new(), screen.width(font, " "));
    for word in text.split(' ') {
        match rows.last_mut() {
            Some(row) if screen.width(font, row) + space + screen.width(font, word) <= width => {
                row.push(' ');
                row.push_str(word);
            }
            _ => rows.push(screen.fit(font, word, width)), // слово длиннее строки (имя файла) — с многоточием
        }
    }
    rows
}
/// Подсказка у кнопки: слова и клавиша. Не выходит за `room`. Ответ — её место вместе с тенью.
pub fn tip(c: &mut Canvas<Hit>, near: Rect, room: Rect, text: &str, keys: &str) -> Rect {
    let look = c.look;
    // Места может быть мало: список размеров уже самой длинной подсказки.
    let mut rows = wrap(c.screen, SMALL, text, 260.min(room.w - 34));
    if !keys.is_empty() {
        rows.push(keys.into());
    }
    let wide = rows.iter().map(|row| c.screen.width(SMALL, row)).max().unwrap_or(0) + 18;
    let tall = 18 + rows.len() as i32 * 18;
    let x = (near.x + (near.w - wide) / 2).min(room.right() - 8 - wide).max(room.x + 8);
    let below = near.bottom() + 8;
    let y = if below + tall + 8 <= room.bottom() { below } else { near.y - 8 - tall };
    let at = Rect::new(x, y, wide, tall);
    c.steps.shape(at.moved(0, 2), 0x5C << 24 | look.shadow, 8, 0, 10);
    c.steps.round(at, look.pop, 8);
    c.steps.border(at, look.edge, 8);
    for (number, row) in rows.iter().enumerate() {
        let color = if number + 1 == rows.len() && !keys.is_empty() { look.accent } else { look.ink };
        c.center(SMALL, Rect::new(at.x, at.y + 9 + number as i32 * 18, at.w, 18), row, color);
    }
    at.moved(0, 2).inside(-10)
}
/// Enter на обеих клавиатурах.
pub fn enter(key: &Key) -> bool {
    matches!(key.code, INPUT_KEY_ENTER | INPUT_KEY_PAD_ENTER)
}
