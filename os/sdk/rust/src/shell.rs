//! Оболочка (`abi/shell.h`): открыть что-нибудь, как двойным нажатием, и дать свои пункты в меню правой кнопки.
//! В описании модуля — `wants shell 1.1`.
use crate::{Call, Event, Port, Result, Service, abi::*};
use alloc::string::String;

pub struct Shell(Service);
impl Shell {
    pub fn open() -> Result<Shell> {
        Service::open("shell").map(Shell)
    }
    /// Открыть файл, папку или приложение. Чем — решит оболочка; не получится — она сама и скажет. Нужно право `programs`.
    pub fn show(&self, path: &str) -> Result {
        self.0.call(Call::new(SHELL_OPEN).send(path.as_bytes())).map(drop)
    }
    /// Добавить приложение в «Пуск»: группу спросит оболочка. Нужно право `programs`.
    pub fn add(&self, path: &str) -> Result {
        self.0.call(Call::new(SHELL_ADD).send(path.as_bytes())).map(drop)
    }
    /// Ответить на `Input::Items` своими пунктами. `at` — где в окне поставить меню, если его просили клавишей. Выбранное придёт в порт.
    pub fn menu(&self, window: u32, at: (i32, i32), title: &str, items: &[Item], port: &Port) -> Result {
        let mut text = String::from(title);
        for item in items {
            text.push('\n');
            text.push_str(if item.apart { "-" } else { "" });
            text.push_str(if item.danger { "!" } else { "" });
            text.push_str(item.icon);
            text.push(' ');
            text.push_str(item.text);
        }
        let place = (at.1 as u32) << 16 | (at.0 as u32 & 0xFFFF);
        self.0.call(Call::new(SHELL_MENU).args([window, place, 0, 0]).send(text.as_bytes()).events_to(port)).map(drop)
    }
}
/// Пункт меню: имя значка (`icons::named`) и слова.
#[derive(Clone, Copy)]
pub struct Item<'a> {
    pub icon: &'a str,
    pub text: &'a str,
    /// Перед пунктом — черта.
    pub apart: bool,
    /// Красный: удалить, закрыть.
    pub danger: bool,
}
impl<'a> Item<'a> {
    pub fn new(icon: &'a str, text: &'a str) -> Item<'a> {
        Item { icon, text, apart: false, danger: false }
    }
}
/// Какой пункт выбрали: номер по порядку.
pub fn chosen(event: &Event) -> Option<usize> {
    (event.code == SHELL_EV_CHOICE).then_some(event.arg[1] as usize)
}
