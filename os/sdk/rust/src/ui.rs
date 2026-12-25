//! Рисунок, на котором можно нажимать: шаги рисования (`screen::Steps`) и места с действиями. Кнопки и плиты выглядят одинаково во всей ОС.
use crate::{abi::*, icons::Icon, screen::*, words::Words};
use alloc::{string::String, vec::Vec};

/// Место, на которое можно нажать, и что тогда сделать. Действия у каждой программы свои.
pub struct Zone<A> {
    pub at: Rect,
    pub act: A,
}

pub struct Canvas<'a, A> {
    pub steps: Steps,
    pub zones: Vec<Zone<A>>,
    pub screen: &'a Screen,
    pub look: &'a Look,
    pub words: &'a Words,
    /// Какое место сейчас под указателем или выбрано клавишами.
    pub hot: Option<usize>,
}
impl<'a, A> Canvas<'a, A> {
    pub fn new(screen: &'a Screen, look: &'a Look, words: &'a Words, hot: Option<usize>) -> Canvas<'a, A> {
        Canvas { steps: Steps::new(), zones: Vec::new(), screen, look, words, hot }
    }
    pub fn say(&self, key: &str) -> &'static str {
        self.words.say(key)
    }
    /// Место, на которое можно нажать. Ответ — выбрано ли оно сейчас.
    pub fn zone(&mut self, at: Rect, act: A) -> bool {
        self.zones.push(Zone { at, act });
        self.hot == Some(self.zones.len() - 1)
    }

    /// Текст, верх строки которого подобран так, чтобы он стоял посередине высоты `h`.
    pub fn text(&mut self, font: u32, x: i32, y: i32, h: i32, text: &str, color: u32) {
        let top = y + (h - self.screen.line(font)) / 2;
        self.steps.text(font, x, top, text, color);
    }
    /// То же, но не шире `width`: лишнее заменит многоточие.
    pub fn short(&mut self, font: u32, at: Rect, text: &str, color: u32) {
        let text = self.screen.fit(font, text, at.w);
        self.text(font, at.x, at.y, at.h, &text, color);
    }
    /// Посередине.
    pub fn center(&mut self, font: u32, at: Rect, text: &str, color: u32) {
        let text = self.screen.fit(font, text, at.w);
        let x = at.x + (at.w - self.screen.width(font, &text)) / 2;
        self.text(font, x, at.y, at.h, &text, color);
    }
    /// У правого края. Ответ — где текст начался.
    pub fn right(&mut self, font: u32, right: i32, y: i32, h: i32, text: &str, color: u32) -> i32 {
        let x = right - self.screen.width(font, text);
        self.text(font, x, y, h, text, color);
        x
    }
    pub fn icon(&mut self, icon: Icon, x: i32, y: i32, size: i32, tint: Option<u32>) {
        self.steps.icon(icon, x, y, size, self.look, tint);
    }

    /// Плита меню и «Пуска»: тень, подложка, рамка.
    pub fn plate(&mut self, at: Rect, radius: i32) {
        self.steps.shape(at.moved(0, 8), 0x90 << 24 | self.look.shadow, radius, 0, 60);
        self.steps.round(at, self.look.pop, radius);
        self.steps.border(at, self.look.edge, radius);
    }
    pub fn line(&mut self, x: i32, y: i32, w: i32) {
        self.steps.fill(Rect::new(x, y, w, 1), self.look.line);
    }
    /// Кнопка со словами.
    pub fn button(&mut self, at: Rect, text: &str, act: A, main: bool) {
        let hot = self.zone(at, act);
        let look = self.look;
        let (body, ink) = match (main, hot) {
            (_, true) => (look.accent, look.deep),
            (true, false) => (look.lift, look.ink),
            (false, false) => (look.hover, look.soft),
        };
        self.steps.round(at, body, 9);
        self.center(BODY, at.inside(4), text, ink);
    }
    /// Подсказка: клавиша и что она делает. Ответ — где кончилась.
    pub fn key(&mut self, x: i32, y: i32, key: &str, text: &str) -> i32 {
        let wide = self.screen.width(SMALL, key) + 14;
        let chip = Rect::new(x, y, wide, 24);
        self.steps.round(chip, self.look.head, 6);
        self.steps.border(chip, self.look.edge, 6);
        self.center(SMALL, chip, key, self.look.accent);
        self.text(SMALL, chip.right() + 8, y, 24, text, self.look.dim);
        chip.right() + 8 + self.screen.width(SMALL, text) + 20
    }
}

/// Строка, которую человек правит: текст и место курсора в нём.
#[derive(Clone, Default)]
pub struct Line {
    pub text: String,
    /// Перед каким байтом курсор.
    pub at: usize,
}
impl Line {
    pub fn new(text: &str) -> Line {
        Line { text: text.into(), at: text.len() }
    }
    fn before(&self) -> usize {
        self.text[..self.at].chars().next_back().map_or(0, char::len_utf8)
    }
    fn after(&self) -> usize {
        self.text[self.at..].chars().next().map_or(0, char::len_utf8)
    }
    /// Нажали клавишу. `true` — она была для этой строки.
    pub fn key(&mut self, key: &Key) -> bool {
        match key.code {
            INPUT_KEY_LEFT => self.at -= self.before(),
            INPUT_KEY_RIGHT => self.at += self.after(),
            INPUT_KEY_HOME => self.at = 0,
            INPUT_KEY_END => self.at = self.text.len(),
            INPUT_KEY_BACKSPACE => {
                let size = self.before();
                self.at -= size;
                self.text.drain(self.at..self.at + size);
            }
            INPUT_KEY_DELETE => {
                let size = self.after();
                self.text.drain(self.at..self.at + size);
            }
            _ => {
                let Some(sign) = key.sign.filter(|_| !key.ctrl && !key.alt && self.text.chars().count() < 200) else { return false };
                self.text.insert(self.at, sign);
                self.at += sign.len_utf8();
            }
        }
        true
    }
    /// Поле с текстом. Длинный сдвигается так, чтобы курсор был виден.
    pub fn draw<A>(&self, c: &mut Canvas<A>, field: Rect, focus: bool) {
        let look = c.look;
        c.steps.round(field, look.field, 9);
        c.steps.border(field, if focus { look.accent } else { look.edge }, 9);
        let room = field.w - 28;
        let mut from = 0;
        while c.screen.width(LABEL, &self.text[from..self.at]) > room {
            from += self.text[from..].chars().next().map_or(1, char::len_utf8);
        }
        let mut to = self.text.len();
        while to > self.at && c.screen.width(LABEL, &self.text[from..to]) > room {
            to -= self.text[..to].chars().next_back().map_or(1, char::len_utf8);
        }
        c.text(LABEL, field.x + 12, field.y, field.h, &self.text[from..to], look.ink);
        if focus {
            let x = field.x + 12 + c.screen.width(LABEL, &self.text[from..self.at]);
            c.steps.fill(Rect::new(x, field.y + 11, 2, field.h - 22), look.accent);
        }
    }
}
