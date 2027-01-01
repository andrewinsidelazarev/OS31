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
    /// Заголовок плашки. Крупно не помещается — буквами поменьше: слова в нём важнее величины.
    pub fn heading(&mut self, at: Rect, text: &str, color: u32) {
        let font = if self.screen.width(TITLE, text) <= at.w { TITLE } else { LABEL };
        self.short(font, at, text, color);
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
        self.key_name(chip, key);
        self.text(SMALL, chip.right() + 8, y, 24, text, self.look.dim);
        chip.right() + 8 + self.screen.width(SMALL, text) + 20
    }
    /// Название клавиши посередине её места. Стрелки влево и вправо в шрифте лежат низко, у самой строки: поднимаем их к середине.
    pub fn key_name(&mut self, chip: Rect, key: &str) {
        let up = if key.chars().all(|sign| matches!(sign, '←' | '→' | ' ')) { 2 } else { 0 };
        self.center(SMALL, chip.moved(0, -up), key, self.look.accent);
    }
}

/// Поле ввода — одно на всю систему. Программа говорит, что в нём, а рисует его `Canvas::field`: рамку, лупу, набранное, курсор
/// и справа — язык ввода. Поэтому поля везде одинаковы, и чему научили одно, то умеют все.
pub struct Field<'a> {
    pub at: Rect,
    /// Что набрано (пароль — уже точками) и перед каким байтом курсор.
    pub text: &'a str,
    pub cursor: usize,
    /// Выделенное: с какого байта и до какого. Одинаковые — не выделено ничего.
    pub chosen: (usize, usize),
    /// Печатают сейчас сюда: яркая рамка, курсор и язык ввода.
    pub focus: bool,
    /// Бледные слова в пустом поле: что сюда писать.
    pub hint: &'a str,
    /// Поле поиска: слева лупа.
    pub search: bool,
    /// Буквы помельче — где тесно.
    pub small: bool,
    /// Столько точек у правого края занимает кнопка поля: крестик, «глаз». Её рисует сама программа.
    pub busy: i32,
}
impl<'a> Field<'a> {
    /// Простое поле, курсор после последней буквы. Остальное меняют так: `Field { search: true, ..Field::new(…) }`.
    pub fn new(at: Rect, text: &'a str, focus: bool) -> Field<'a> {
        Field { at, text, cursor: text.len(), chosen: (0, 0), focus, hint: "", search: false, small: false, busy: 0 }
    }
    fn font(&self) -> u32 {
        if self.small { BODY } else { LABEL }
    }
    /// Место для букв и плашка языка справа от них. Плашка — каким языком наберутся буквы (решение пользователя 28.12.2026: в любом
    /// поле ввода, если языков больше одного). Значок на панели далеко от поля, а бывает и закрыт окном.
    fn room(&self, screen: &Screen) -> (Rect, Option<(Rect, String)>) {
        let at = self.at;
        let left = at.x + if self.search { 40 } else { 12 };
        let chip = typing().filter(|_| self.focus).map(|mark| {
            let w = screen.width(SMALL, &mark) + 16;
            (Rect::new(at.right() - self.busy.max(8) - w, at.y + (at.h - 24) / 2, w, 24), mark)
        });
        let right = chip.as_ref().map_or(at.right() - self.busy.max(12), |(chip, _)| chip.x - 8);
        (Rect::new(left, at.y, right - left, at.h), chip)
    }
    /// Какая часть длинной строки видна: она сдвигается так, чтобы был виден курсор.
    fn seen(&self, screen: &Screen, room: i32) -> (usize, usize) {
        let (font, text, cursor) = (self.font(), self.text, self.cursor);
        let first = |text: &str| text.chars().next().map_or(1, char::len_utf8);
        let (mut from, mut to) = (0, text.len());
        while from < cursor && screen.width(font, &text[from..cursor]) > room - 3 {
            from += first(&text[from..]);
        }
        while to > cursor && screen.width(font, &text[from..to]) > room {
            to -= text[..to].chars().next_back().map_or(1, char::len_utf8);
        }
        (from, to)
    }
    /// Перед какой буквой встать курсору, если нажали здесь: у той границы между буквами, что ближе.
    pub fn place(&self, screen: &Screen, x: i32) -> usize {
        let (room, _) = self.room(screen);
        // Пока сюда не печатали, строка показана с начала, что бы ни говорил курсор.
        let (from, to) = Field { cursor: if self.focus { self.cursor } else { 0 }, ..*self }.seen(screen, room.w);
        let far = |place: &usize| (room.x + screen.width(self.font(), &self.text[from..*place]) - x).abs();
        let places = self.text[from..to].char_indices().map(|(place, _)| from + place).chain([to]);
        places.min_by_key(far).unwrap_or(to)
    }
}
impl<A> Canvas<'_, A> {
    pub fn field(&mut self, field: Field) {
        let Field { at, text, cursor, chosen, focus, hint, search, .. } = field;
        let look = self.look;
        self.steps.round(at, look.field, 9);
        self.steps.border(at, if focus { look.accent } else { look.edge }, 9);
        if focus {
            self.steps.border(at.inside(1), look.accent, 8);
        }
        if search {
            self.icon(&crate::icons::SEARCH, at.x + 11, at.y + (at.h - 20) / 2, 20, Some(look.dim));
        }
        let (room, chip) = field.room(self.screen);
        if let Some((chip, mark)) = chip {
            self.steps.border(chip, look.edge, 7);
            self.center(SMALL, chip, &mark, look.soft);
        }
        let (font, left) = (field.font(), room.x);
        if text.is_empty() {
            self.short(font, room, hint, look.muted);
        } else if !focus {
            self.short(font, room, text, look.ink);
        }
        if !focus {
            return;
        }
        let (from, to) = field.seen(self.screen, room.w);
        self.text(font, left, at.y, at.h, &text[from..to], look.ink);
        // Выделенное — под прозрачной полосой главного цвета: буквы остаются своими. Вид нарисован для «Текстов», здесь он общий.
        let (start, end) = (chosen.0.clamp(from, to), chosen.1.clamp(from, to));
        if start < end {
            let (x, right) = (self.screen.width(font, &text[from..start]), self.screen.width(font, &text[from..end]));
            self.steps.shape(Rect::new(left + x, at.y + (at.h - 24) / 2, right - x, 24), 0x48 << 24 | look.accent, 3, 0, 0);
        }
        // Перед бледными словами курсор стоит чуть левее, чтобы не закрыть их первую букву.
        let shift = if text.is_empty() && !hint.is_empty() { -3 } else { self.screen.width(font, &text[from..cursor]) + 1 };
        self.steps.fill(Rect::new(left + shift, at.y + 11, 2, at.h - 22), look.accent);
    }
}

/// Строка, которую человек правит: текст и место курсора в нём.
#[derive(Clone, Default)]
pub struct Line {
    pub text: String,
    /// Перед каким байтом курсор.
    pub at: usize,
    /// Тайная строка — пароль: в буфер обмена её не копируют, оттуда её взяла бы любая программа.
    pub secret: bool,
    /// Откуда выделяли: выделено всё от этого байта до курсора. Набранное встаёт вместо выделенного.
    pub mark: Option<usize>,
}
impl Line {
    pub fn new(text: &str) -> Line {
        Line { text: text.into(), at: text.len(), ..Line::default() }
    }
    /// Имя, которое предлагаем сами: оно уже выделено, и своё можно набирать сразу, ничего не стирая. У файла выделено всё, кроме хвоста.
    pub fn offered(name: &str, stem: usize) -> Line {
        Line { at: stem, mark: Some(0), ..Line::new(name) }
    }
    /// Что выделено: с какого байта и до какого.
    pub fn chosen(&self) -> (usize, usize) {
        let mark = self.mark.unwrap_or(self.at);
        (mark.min(self.at), mark.max(self.at))
    }
    /// Нажали мышью: курсор встаёт туда, а выделение снимается.
    pub fn put(&mut self, at: usize) {
        (self.at, self.mark) = (at, None);
    }
    /// Стереть выделенное. `false` — ничего не выделено.
    fn wipe(&mut self) -> bool {
        let (from, to) = self.chosen();
        self.text.drain(from..to);
        self.put(from);
        from != to
    }
    fn before(&self) -> usize {
        self.text[..self.at].chars().next_back().map_or(0, char::len_utf8)
    }
    fn after(&self) -> usize {
        self.text[self.at..].chars().next().map_or(0, char::len_utf8)
    }
    /// Нажали клавишу. `true` — она была для этой строки.
    pub fn key(&mut self, key: &Key) -> bool {
        // Буфер обмена — один на всю систему (`clipboard`). Ctrl+C копирует строку, Ctrl+X вырезает, Ctrl+V вставляет текст из
        // буфера перед курсором. Не выделено ничего — копируется вся строка. Ctrl+A выделяет её целиком. Буква берётся по знаку, а не по месту
        // на клавиатуре: при русской раскладке служба ввода даёт командам с Ctrl латинский знак.
        if key.ctrl && !key.alt {
            match key.sign.map(|sign| sign.to_ascii_lowercase()) {
                Some(letter @ ('c' | 'x')) => {
                    if self.chosen().0 == self.chosen().1 {
                        (self.mark, self.at) = (Some(0), self.text.len());
                    }
                    let (from, to) = self.chosen();
                    let copied = !self.secret && from < to && crate::clipboard::put_text(&self.text[from..to]).is_ok();
                    if copied && letter == 'x' {
                        self.wipe();
                    }
                    return true;
                }
                Some('a') => {
                    (self.mark, self.at) = (Some(0), self.text.len());
                    return true;
                }
                Some('v') => {
                    // Перевод строки и табуляция в одной строке не живут: вместо них пробелы.
                    let text = crate::clipboard::text().unwrap_or_default();
                    if !text.trim_end().is_empty() {
                        self.wipe();
                    }
                    text.trim_end().chars().for_each(|sign| self.insert(if sign.is_control() { ' ' } else { sign }));
                    return true;
                }
                _ => {}
            }
        }
        let (from, to) = self.chosen();
        match key.code {
            INPUT_KEY_LEFT | INPUT_KEY_RIGHT | INPUT_KEY_HOME | INPUT_KEY_END => {
                // С Shift курсор тянет выделение за собой. Без него выделение снимается, и стрелка встаёт у его края.
                self.mark = if key.shift { self.mark.or(Some(self.at)) } else { None };
                self.at = match key.code {
                    INPUT_KEY_LEFT if from < to && !key.shift => from,
                    INPUT_KEY_RIGHT if from < to && !key.shift => to,
                    INPUT_KEY_LEFT => self.at - self.before(),
                    INPUT_KEY_RIGHT => self.at + self.after(),
                    INPUT_KEY_HOME => 0,
                    _ => self.text.len(),
                };
            }
            INPUT_KEY_BACKSPACE | INPUT_KEY_DELETE if self.wipe() => {}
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
                let Some(sign) = key.sign.filter(|_| !key.ctrl && !key.alt && (from < to || self.text.chars().count() < 200)) else { return false };
                self.wipe();
                self.insert(sign);
            }
        }
        true
    }
    /// Буква встаёт перед курсором. Длиннее 200 букв строка не бывает.
    fn insert(&mut self, sign: char) {
        if self.text.chars().count() < 200 {
            self.text.insert(self.at, sign);
            self.at += sign.len_utf8();
        }
    }
    /// Поле с этой строкой. Своё к нему добавляют так: `Field { search: true, ..line.field(…) }`.
    pub fn field(&self, at: Rect, focus: bool) -> Field<'_> {
        Field { cursor: self.at, chosen: self.chosen(), ..Field::new(at, &self.text, focus) }
    }
    pub fn draw<A>(&self, c: &mut Canvas<A>, field: Rect, focus: bool) {
        c.field(self.field(field, focus));
    }
}
