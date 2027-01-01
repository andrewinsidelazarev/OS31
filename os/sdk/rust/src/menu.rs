//! Меню правой кнопки и список под полем — одни на всю систему.
//!
//! Программа говорит только, ЧТО можно сделать: пункты, их значки и клавиши. КАК меню выглядит, где встаёт, как по нему ходят клавишами и чем оно
//! кончается, решает оболочка (`SHELL_MENU`). Поэтому меню в любой программе одинаковы, и чему научили одно, то умеют все. Своих меню не рисуем.
//!
//! ПРАВИЛА, общие для всех:
//! - правая кнопка, клавиша меню и правый Alt открывают список действий над тем, что под указателем; отмечать или запускать они не вправе;
//! - у пункта справа — клавиши, которыми то же делается без меню;
//! - сначала действия с тем, на что указали, потом — со всем окном; «Свернуть», «Закрыть» и «Пуск» дописывает оболочка;
//! - опасный пункт (удалить) — красный и отделён чертой;
//! - чего сейчас сделать нельзя, того в меню нет.
//!
//! ```ignore
//! let mut menu = Menu::new("music_app", "Песня");
//! menu.add(Do::Play, "play", words.say("play"), "Enter").danger(Do::Remove, "trash", words.say("remove"), "Delete");
//! self.menu = menu.show(self.window, at, &self.choice)?;      // правая кнопка: Input::Items
//! self.menu = menu.under(self.window, field, &self.choice)?;  // список под полем
//! // событие из порта choice:
//! if let Some(what) = self.menu.chosen(&event) { … }
//! ```
use crate::{Event, Port, Result, abi::SHELL_EV_CLOSED, screen::Rect, shell};
use alloc::{format, string::String, vec::Vec};

struct Row<A> {
    /// `None` — заголовок раздела: на него не нажать.
    act: Option<A>,
    icon: &'static str,
    text: String,
    keys: String,
    note: String,
    apart: bool,
    danger: bool,
    now: bool,
}
pub struct Menu<A> {
    icon: String,
    title: String,
    rows: Vec<Row<A>>,
    /// Перед следующим пунктом — черта.
    apart: bool,
}
impl<A> Menu<A> {
    /// `icon` — имя значка (`icons::named`). У списка под полем заголовок может быть пустым.
    pub fn new(icon: &str, title: &str) -> Menu<A> {
        Menu { icon: icon.into(), title: title.into(), rows: Vec::new(), apart: false }
    }
    pub fn icon(&mut self, icon: &str) -> &mut Self {
        self.icon = icon.into();
        self
    }
    pub fn title(&mut self, title: &str) -> &mut Self {
        self.title = title.into();
        self
    }
    fn row(&mut self, act: Option<A>, icon: &'static str, text: &str, keys: &str) -> &mut Self {
        let apart = core::mem::take(&mut self.apart) && !self.rows.is_empty();
        self.rows.push(Row { act, icon, text: text.into(), keys: keys.into(), note: String::new(), apart, danger: false, now: false });
        self
    }
    pub fn add(&mut self, act: A, icon: &'static str, text: &str, keys: &str) -> &mut Self {
        self.row(Some(act), icon, text, keys)
    }
    /// Опасный пункт: то, чего не вернуть.
    pub fn danger(&mut self, act: A, icon: &'static str, text: &str, keys: &str) -> &mut Self {
        self.apart().row(Some(act), icon, text, keys);
        self.rows.last_mut().into_iter().for_each(|row| row.danger = true);
        self
    }
    /// Черта перед следующим пунктом.
    pub fn apart(&mut self) -> &mut Self {
        self.apart = true;
        self
    }
    /// Заголовок раздела.
    pub fn head(&mut self, icon: &'static str, text: &str) -> &mut Self {
        self.row(None, icon, text, "")
    }
    /// Последний добавленный пункт — тот, что выбран сейчас: у него галочка, и список открывается на нём.
    pub fn now(&mut self, yes: bool) -> &mut Self {
        self.rows.last_mut().into_iter().for_each(|row| row.now = yes);
        self
    }
    /// Вторая строка у последнего пункта, помельче.
    pub fn note(&mut self, text: &str) -> &mut Self {
        self.rows.last_mut().into_iter().for_each(|row| row.note = text.into());
        self
    }
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
    fn text(&self) -> String {
        let clean = |text: &str| -> String { text.chars().map(|letter| if letter.is_control() { ' ' } else { letter }).collect() };
        let mut out = if self.icon.is_empty() { clean(&self.title) } else { format!("{}\t{}", self.icon, clean(&self.title)) };
        for row in &self.rows {
            let marks = [(row.apart, '-'), (row.danger, '!'), (row.act.is_none(), '='), (row.now, '*')];
            out.push('\n');
            out.extend(marks.iter().filter(|(on, _)| *on).map(|(_, mark)| mark));
            out += &format!("{} {}\t{}\t{}", row.icon, clean(&row.text), row.keys, clean(&row.note));
        }
        out
    }
    /// Меню правой кнопки, ответ на `Input::Items`. `at` — где нажали; `None` — просили клавишей: тогда меню встанет в точку `spot` окна.
    pub fn show(self, window: u32, at: Option<(i32, i32)>, spot: (i32, i32), port: &Port) -> Result<Shown<A>> {
        let number = shell::Shell::open()?.menu_text(window, at.unwrap_or(spot), None, false, &self.text(), port)?;
        Ok(self.shown(number))
    }
    /// Список под полем или кнопкой `field` (место в окне). Окно должно быть впереди.
    pub fn under(self, window: u32, field: Rect, port: &Port) -> Result<Shown<A>> {
        let number = shell::Shell::open()?.menu_text(window, (field.x, field.y), Some((field.w, field.h)), false, &self.text(), port)?;
        Ok(self.shown(number))
    }
    /// Новые строки у списка, который уже открыт. Его закрыли или из него уже выбрали — `NOT_FOUND`, и сам он не откроется.
    pub fn refresh(self, window: u32, port: &Port) -> Result<Shown<A>> {
        let number = shell::Shell::open()?.menu_text(window, (0, 0), Some((0, 0)), true, &self.text(), port)?;
        Ok(self.shown(number))
    }
    fn shown(self, number: u32) -> Shown<A> {
        Shown { acts: self.rows.into_iter().map(|row| row.act).collect(), number }
    }
}
/// Меню на экране: что значит каждый его пункт.
pub struct Shown<A> {
    acts: Vec<Option<A>>,
    /// Номер меню у оболочки.
    number: u32,
}
impl<A> Default for Shown<A> {
    fn default() -> Self {
        Shown { acts: Vec::new(), number: 0 }
    }
}
impl<A: Clone> Shown<A> {
    /// Что выбрал человек. `None` — меню закрыли, ничего не выбрав, или это другое событие.
    pub fn chosen(&self, event: &Event) -> Option<A> {
        self.acts.get(shell::chosen(event)?)?.clone()
    }
    /// Меню больше нет на экране: из него выбрали или его закрыли просто так. Кнопке, под которой оно было, пора стать обычной.
    pub fn closed(&self, event: &Event) -> bool {
        shell::chosen(event).is_some() || event.code == SHELL_EV_CLOSED && event.arg[1] == self.number
    }
}
