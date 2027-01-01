//! Меню правой кнопки: что предложить. Собирает и рисует его ОС (`os::menu`) — у всех программ оно одинаковое.
//!
//! ПРАВИЛА OS31: сначала действия с тем, на что показали, потом — со страницей; чего сейчас сделать нельзя, того нет; справа — клавиши, которыми
//! то же делается без меню. «Свернуть», «Закрыть» и «Пуск» внизу добавляет сама оболочка.
use crate::{
    book,
    engine::{Aim, Face},
};
use os::{alloc::string::String, menu::Menu, words::Words};

#[derive(Clone, PartialEq, Debug)]
pub enum Do {
    Go(String),
    Copy(String),
    Save(String),
    Back,
    Forward,
    Stop,
    Reload,
    Address,
    Languages(bool),
    Translation(String, String),
    Mark,
    Home,
    Marks,
    Past,
    Settings,
    Help,
    Full,
    /// Пункт списка на странице: какой список и который пункт.
    Choose(u32, i32),
}
pub fn page(words: &Words, face: &Face, aim: &Aim, full: bool) -> Menu<Do> {
    let mut menu = Menu::new("globe", if face.title.is_empty() { words.say("title") } else { &face.title });
    let say = |key: &str| words.say(key);
    if let Some(link) = &aim.link {
        menu.head("link", link);
        menu.add(Do::Go(link.clone()), "right", say("menu.open"), "");
        menu.add(Do::Copy(link.clone()), "copy", say("menu.copy.link"), "");
        menu.add(Do::Save(link.clone()), "arrive", say("menu.save.link"), "");
        menu.apart();
    }
    if let Some(picture) = &aim.picture {
        menu.head("picture", say("menu.picture"));
        menu.add(Do::Go(picture.clone()), "picture", say("menu.open.picture"), "");
        menu.add(Do::Save(picture.clone()), "arrive", say("menu.save.picture"), "");
        menu.apart();
    }
    if face.back {
        menu.add(Do::Back, "back", say("tip.back"), "Alt+←");
    }
    if face.forward {
        menu.add(Do::Forward, "right", say("tip.forward"), "Alt+→");
    }
    if face.loading {
        menu.add(Do::Stop, "close", say("tip.stop"), "Esc");
    } else {
        menu.add(Do::Reload, "restart", say("tip.reload"), "F5");
    }
    menu.add(Do::Address, "globe", say("tip.address"), "Alt");
    if face.languages.is_some() {
        menu.add(Do::Languages(false), "globe", say("menu.languages"), "F8");
    }
    menu.apart();
    if face.address.starts_with("http") {
        menu.add(Do::Mark, "pin", say("menu.mark"), "Ctrl+D").now(book::is_marked(&face.address));
        menu.add(Do::Copy(face.address.clone()), "copy", say("menu.copy.address"), "");
    }
    menu.add(Do::Home, "search", say("menu.home"), "Alt+Home");
    menu.add(Do::Marks, "list", say("menu.marks"), "Ctrl+Shift+O");
    menu.add(Do::Past, "clock", say("menu.past"), "Ctrl+H");
    menu.add(Do::Settings, "gear", say("settings"), "");
    menu.add(Do::Help, "info", say("menu.help"), "F1");
    menu.add(Do::Full, if full { "window" } else { "fullscreen" }, say(if full { "menu.window" } else { "menu.full" }), "F11");
    menu
}
