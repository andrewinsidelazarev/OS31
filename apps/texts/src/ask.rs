//! Вопросы: сохранить ли изменения, заменить ли файл, терять ли буквы, как назвать папку, согласны ли с лицензией шрифта.
//!
//! ПРАВИЛО. Ничего необратимого без ответа, и безопасный ответ — «Отмена» — выбран сразу: случайный Enter ничего не
//! испортит. Крестик и Esc значат то же самое, что «Отмена».
use crate::over::{self, Aim, Button, Env, Hit};
use crate::disk::Format;
use engine::plain::Encoding;
use os::{
    abi::*,
    alloc::{string::String, vec::Vec},
    icons::Icon,
    screen::*,
    ui::{Canvas, Line, Zone},
};

/// Что ответили.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Choice {
    Cancel,
    Save,
    /// Не сохранять.
    Drop,
    Replace,
    /// Записать, хотя что-то пропадёт.
    Lose,
    /// Выбрать другое имя или вид файла.
    Other,
    /// Записать в UTF-8: в ней есть все буквы.
    Utf8,
    /// Создать папку с набранным именем.
    Make,
    /// Согласиться с лицензией и скачать шрифт.
    Fetch,
    /// Прочитать файл заново в другой кодировке — или записать в ней этот текст.
    Read,
    Write,
}
/// О чём спросили: чтобы знать, что делать с ответом.
#[derive(Clone, PartialEq)]
pub enum About {
    Changes,
    /// Файл с таким именем уже есть.
    Replace(String, Format),
    /// В этой кодировке нет части букв.
    Loss(String, Format, Agreed),
    /// Вид файла — простой текст, а в документе есть оформление.
    Dress(String, Format, Agreed),
    /// На месте прежнего файла пропадёт то, чего программа из него не взяла.
    Old(String, Format, Agreed),
    /// Текст примечания: нового или того, что уже есть.
    Remark(Option<usize>),
    /// Другая кодировка: прочитать в ней файл или записать?
    Codec(Encoding),
    /// Новая папка — в этой.
    Folder(String),
    /// Шрифт этой гарнитуры — чужой: согласен ли человек с его лицензией. `true` — его выбрали, чтобы им писать.
    Font(String, bool),
}
/// Что человек уже согласился потерять в этом документе: второй раз о том же не спрашиваем.
#[derive(Clone, Copy, PartialEq, Default)]
pub struct Agreed {
    pub letters: bool,
    pub dress: bool,
    pub old: bool,
}

pub struct Ask {
    pub about: About,
    icon: Icon,
    title: &'static str,
    /// Имя, которое встанет в названии вместо «%».
    name: String,
    text: String,
    /// Последняя строка: слова и адрес, который они называют.
    link: Option<(&'static str, String)>,
    pub line: Option<Line>,
    pub trouble: Option<&'static str>,
    /// Кнопки слева направо: главная, остальные, «Отмена» — порядок у всех вопросов ОС один.
    row: Vec<(&'static str, Choice)>,
    /// Выбранная кнопка; число кнопок — выбрано поле.
    focus: usize,
    aim: Aim,
    zones: Vec<Zone<Hit>>,
    pub dirty: bool,
}
impl Ask {
    pub fn new(about: About, icon: Icon, title: &'static str, text: String, row: Vec<(&'static str, Choice)>) -> Ask {
        let focus = row.len() - 1; // «Отмена»
        Ask { about, icon, title, name: String::new(), text, link: None, line: None, trouble: None, row, focus, aim: Aim::default(), zones: Vec::new(), dirty: true }
    }
    /// С полем для имени: печатать можно сразу.
    pub fn with_line(self) -> Ask {
        Ask { line: Some(Line::default()), focus: self.row.len(), ..self }
    }
    /// С полем, где уже что-то написано.
    pub fn with_text(self, text: &str) -> Ask {
        Ask { line: Some(Line::new(text)), ..self.with_line() }
    }
    /// С именем в названии и строкой, где прочитать подробнее.
    pub fn with_link(self, name: &str, words: &'static str, address: &str) -> Ask {
        Ask { name: name.into(), link: Some((words, address.into())), ..self }
    }
    fn stops(&self) -> usize {
        self.row.len() + usize::from(self.line.is_some())
    }
    pub fn key(&mut self, key: &Key) -> Option<Choice> {
        self.dirty = true;
        self.aim.tip = false;
        let (count, typing) = (self.stops(), self.focus == self.row.len());
        match key.code {
            INPUT_KEY_ESC => return Some(Choice::Cancel),
            INPUT_KEY_TAB => self.focus = (self.focus + if key.shift { count - 1 } else { 1 }) % count,
            _ if over::enter(key) && typing => return self.row.first().map(|(_, choice)| *choice),
            _ if over::enter(key) => return Some(self.row[self.focus].1),
            INPUT_KEY_SPACE if !typing => return Some(self.row[self.focus].1),
            INPUT_KEY_LEFT if !typing => self.focus = self.focus.saturating_sub(1),
            INPUT_KEY_RIGHT if !typing => self.focus = (self.focus + 1).min(self.row.len() - 1),
            _ => {
                if let Some(line) = self.line.as_mut().filter(|_| typing) {
                    self.trouble = None;
                    line.key(key);
                }
            }
        }
        None
    }
    pub fn mouse(&mut self, mouse: &Mouse) -> Option<Choice> {
        self.dirty |= self.aim.at(&self.zones, mouse.x, mouse.y);
        if mouse.pressed(1) && self.aim.hot == Some(Hit::Name) {
            (self.focus, self.dirty) = (self.row.len(), true);
        }
        match self.aim.click(mouse)? {
            Hit::Close => Some(Choice::Cancel),
            Hit::Button(number) => Some(self.row[number].1),
            _ => None,
        }
    }
    pub fn tick(&mut self) {
        self.dirty |= self.aim.ripe();
    }
    pub fn waits(&self) -> bool {
        self.aim.waits()
    }
    pub fn draw(&mut self, env: &Env, c: &mut Canvas<Hit>, fresh: bool) {
        let look = env.look;
        c.zones.clear();
        let row: Vec<Button> = self.row.iter().enumerate().map(|(number, (key, _))| Button { text: env.say(key), main: number == 0, off: false }).collect();
        // Окно не уже своих кнопок: в итальянском они длиннее.
        let need: i32 = row.iter().map(|one| (env.screen.width(BODY, one.text) + 32).max(104) + 10).sum::<i32>() + 38;
        let wide = need.max(562);
        let lines = if self.text.is_empty() { Vec::new() } else { over::wrap(env.screen, LABEL, &self.text, wide - 48) };
        let count = lines.len() as i32 + if self.link.is_some() { 2 } else { 0 };
        let at = over::middle(env.size, wide, 208 + (count - 2).max(0) * 26);
        over::frame(c, at, fresh, self.icon, &env.say(self.title).replacen('%', &self.name, 1), self.aim.hot);
        for (number, line) in lines.iter().enumerate() {
            c.text(LABEL, at.x + 24, at.y + 88 - 13 + number as i32 * 26, 26, line, look.ink);
        }
        if let Some((words, address)) = &self.link {
            let y = at.y + 88 - 13 + lines.len() as i32 * 26;
            let words = env.say(words);
            c.text(LABEL, at.x + 24, y, 26, words, look.ink);
            let from = at.x + 24 + env.screen.width(LABEL, words) + env.screen.width(LABEL, " ");
            c.short(LABEL, Rect::new(from, y, at.right() - 24 - from, 26), address, look.accent);
        }
        if let Some(line) = &self.line {
            let field = Rect::new(at.x + 24, at.y + 74, at.w - 48, 44);
            line.draw(c, field, self.focus == self.row.len());
            c.zones.push(Zone { at: field, act: Hit::Name });
        }
        let left = over::buttons(c, at, &row, self.aim.hot, Some(self.focus).filter(|focus| *focus < self.row.len()));
        if let Some(why) = self.trouble {
            let room = Rect::new(at.x + 24, at.bottom() - 64, left - at.x - 40, 40);
            c.short(BODY, room, env.say(why), look.red);
        }
        if self.aim.tip && self.aim.hot == Some(Hit::Close) {
            let near = c.zones[0].at;
            c.steps.clip(Some(at.inside(1)));
            over::tip(c, near, at, env.say("cancel"), "Esc");
            c.steps.clip(None);
        }
        self.zones = core::mem::take(&mut c.zones);
        self.dirty = false;
    }
}
