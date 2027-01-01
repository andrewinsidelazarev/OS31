//! Оболочка (`abi/shell.h`): открыть что-нибудь, как двойным нажатием, и дать свои пункты в меню правой кнопки.
//! В описании модуля — `wants shell 1.1`; значок заголовка меню, разделы и меню-продолжение — `wants shell 1.2`.
use crate::{Call, Event, Port, Result, Service, abi::*, bytes_of, picture::Picture, screen::Rect};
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
    /// Подсказка у кнопки: указатель встал на кнопку без слов — что она делает (`text`) и какими клавишами то же делается
    /// (`keys`, можно пусто). Ушёл с кнопки — пустой `text`. Рисует подсказку оболочка; человек может их выключить.
    pub fn hint(&self, window: u32, text: &str, keys: &str) -> Result {
        let mut data = String::from(text);
        if !keys.is_empty() {
            data.push('\t');
            data.push_str(keys);
        }
        self.0.call(Call::new(SHELL_HINT).args([window, 0, 0, 0]).send(data.as_bytes())).map(drop)
    }
    /// Системной папки `SYSTEM31/<kind>` (`FORMATS`, `FONTS`, `CACHE`, `SOUNDFONTS`) нет ни на одном диске: оболочка спросит человека, создать ли её
    /// и на каком диске, и создаст. Сама программа такие папки не создаёт: молча на диски ОС ничего не пишет. С версии 1.3.
    pub fn folder(&self, kind: &str) -> Result {
        self.0.call(Call::new(SHELL_FOLDER).send(kind.as_bytes())).map(drop)
    }
    /// Файла `name` нет ни на одном диске, а ОС знает, откуда его взять: оболочка спросит человека, скачает, сверит и положит куда нужно. Ждать
    /// ответа незачем: вышло — файл появится. С версии 1.7.
    pub fn need(&self, name: &str) -> Result {
        self.0.call(Call::new(SHELL_NEED).send(name.as_bytes())).map(drop)
    }
    /// «Я показываю файлы, которые мне передаёт оболочка»: когда человек откроет ещё один, в `port` придёт событие
    /// `SHELL_EV_FILE`, а путь отдаст [`take`](Self::take). Так у программы одно окно: новый файл появляется в нём же.
    pub fn files(&self, port: &Port) -> Result {
        self.0.watch(SHELL_FILES, &[], port)
    }
    /// Очередной файл для этой программы. `NOT_FOUND` — больше нет.
    pub fn take(&self) -> Result<String> {
        let mut path = alloc::vec![0; 1024];
        let answer = self.0.call(Call::new(SHELL_TAKE).receive(&mut path))?;
        path.truncate(answer.size);
        String::from_utf8(path).map_err(|_| crate::Error::BAD_VALUE)
    }
    /// Сделать картинку обоями рабочего стола. Нужно право `files`.
    pub fn wall(&self, path: &str) -> Result {
        self.0.call(Call::new(SHELL_WALL).send(path.as_bytes())).map(drop)
    }
    /// Рассказать, что программа играет, пока её окно свёрнуто: на столе появится виджет «Сейчас играет». `port` — куда присылать
    /// нажатия, `SHELL_EV_SONG`; его достаточно дать один раз. Состояние `SHELL_SONG_NONE` убирает виджет. С версии 1.4.
    pub fn song(&self, window: u32, song: &shell_song, port: Option<&Port>) -> Result {
        let call = Call::new(SHELL_SONG).args([window, 0, 0, 0]).send(bytes_of(core::slice::from_ref(song)));
        self.0.call(if let Some(port) = port { call.events_to(port) } else { call }).map(drop)
    }
    /// Обложка этой песни: квадрат `SHELL_COVER_SIDE`, углы скруглит оболочка. `None` — обложки нет.
    pub fn cover(&self, picture: Option<&Picture>) -> Result {
        self.0.call(Call::new(SHELL_COVER).send(picture.map_or(&[], |picture| &picture.pixels))).map(drop)
    }
    /// «Открыть с помощью»: оболочка покажет программы «Пуска» и запустит выбранную, передав ей путь файла параметром запуска.
    /// Нужно право `programs`. С версии 1.2 интерфейса.
    pub fn with(&self, path: &str) -> Result {
        self.0.call(Call::new(SHELL_WITH).send(path.as_bytes())).map(drop)
    }
    /// Сверить приложение с тем, что выложил его автор: ход и ответ покажет оболочка. Нужно право `programs`. С версии 1.6 интерфейса.
    pub fn check(&self, path: &str) -> Result {
        self.0.call(Call::new(SHELL_CHECK).send(path.as_bytes())).map(drop)
    }
    /// Добавить приложение в «Пуск»: группу спросит оболочка. Нужно право `programs`.
    pub fn add(&self, path: &str) -> Result {
        self.0.call(Call::new(SHELL_ADD).send(path.as_bytes())).map(drop)
    }
    /// Ответить на `Input::Items` своими пунктами. `at` — где в окне поставить меню, если его просили клавишей. Выбранное придёт в порт.
    pub fn menu(&self, window: u32, at: (i32, i32), title: &str, items: &[Item], port: &Port) -> Result {
        self.menu_of(window, at, "", title, items, port)
    }
    /// То же, но у заголовка свой значок: `icon` — его имя (`icons::named`), пустое — общий значок. Вызванное сразу после того,
    /// как пришёл выбранный пункт, такое меню встаёт на место прежнего: так делают вложенное меню. С версии 1.2 интерфейса.
    pub fn menu_of(&self, window: u32, at: (i32, i32), icon: &str, title: &str, items: &[Item], port: &Port) -> Result {
        let mut text = String::new();
        if !icon.is_empty() {
            text.push_str(icon);
            text.push('\t');
        }
        text.push_str(title);
        for item in items {
            text.push('\n');
            text.push_str(if item.apart { "-" } else { "" });
            text.push_str(if item.danger { "!" } else { "" });
            text.push_str(if item.head { "=" } else { "" });
            text.push_str(item.icon);
            text.push(' ');
            text.push_str(item.text);
            if !item.keys.is_empty() {
                text.push('\t');
                text.push_str(item.keys);
            }
        }
        self.menu_text(window, at, None, false, &text, port).map(drop)
    }
    /// `text` — строки меню, как их описывает `SHELL_MENU`; `list` — ширина и высота поля, под которым встаёт список. Программам — `os::menu::Menu`.
    /// `more` — только обновить строки открытого списка. Ответ — номер меню: по нему событие `SHELL_EV_CLOSED` узнаёт своё.
    pub fn menu_text(&self, window: u32, at: (i32, i32), list: Option<(i32, i32)>, more: bool, text: &str, port: &Port) -> Result<u32> {
        let two = |(x, y): (i32, i32)| (y as u32) << 16 | (x as u32 & 0xFFFF);
        let how = if list.is_some() { SHELL_MENU_LIST } else { 0 } | if more { SHELL_MENU_MORE } else { 0 };
        self.0.call(Call::new(SHELL_MENU).args([window, two(at), how, list.map_or(0, two)]).send(text.as_bytes()).events_to(port)).map(|reply| reply.ret[0])
    }
    /// На плитку своего окна нажали, а она такая же, как на рабочем столе: язык, громкость, сеть. Оболочка сделает то же, что по нажатию на свою;
    /// `menu` — нажали правой кнопкой (так отвечают на `Input::Items`). Прав на это не нужно. С версии 1.7 интерфейса.
    pub fn tile(&self, window: u32, at: Rect, tile: Tile, menu: bool) -> Result {
        let two = |x: i32, y: i32| (y as u32) << 16 | (x as u32 & 0xFFFF);
        let what = tile as u32 | if menu { SHELL_TILE_MENU } else { 0 };
        self.0.call(Call::new(SHELL_TILE).args([window, two(at.x, at.y), what, two(at.w, at.h)])).map(drop)
    }
}
/// Плитка рабочего стола, которую программа повторяет у себя.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u32)]
pub enum Tile {
    Language = SHELL_TILE_LANGUAGE,
    Sound = SHELL_TILE_SOUND,
    Network = SHELL_TILE_NETWORK,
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
    /// Не пункт, а заголовок раздела: значок и слова, на него не нажать. С версии 1.2 интерфейса.
    pub head: bool,
    /// Клавиши, которыми то же делается без меню: «F2», «Del, F8». Пишутся в пункте справа. С версии 1.2 интерфейса.
    pub keys: &'a str,
}
impl<'a> Item<'a> {
    pub fn new(icon: &'a str, text: &'a str) -> Item<'a> {
        Item { icon, text, apart: false, danger: false, head: false, keys: "" }
    }
    /// Заголовок раздела: перед ним черта.
    pub fn head(icon: &'a str, text: &'a str) -> Item<'a> {
        Item { icon, text, apart: true, danger: false, head: true, keys: "" }
    }
}
/// Текст для поля записи: хвост, который не поместился, отрезан по целым буквам, дальше — нули.
pub fn field<const SIZE: usize>(text: &str) -> [u8; SIZE] {
    let mut field = [0; SIZE];
    let end = text.floor_char_boundary(SIZE - 1);
    field[..end].copy_from_slice(&text.as_bytes()[..end]);
    field
}
/// Какой пункт выбрали: номер по порядку.
pub fn chosen(event: &Event) -> Option<usize> {
    (event.code == SHELL_EV_CHOICE).then_some(event.arg[1] as usize)
}
