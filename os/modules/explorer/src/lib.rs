//! «Файлы»: одна панель — проводник, две — коммандер.
//!
//! ЧТО ГДЕ. `panel.rs` — папка, курсор, отметки. `view.rs` — как всё выглядит. `work.rs` — чтение, копирование и удаление в своём потоке.
//! `places.rs` — значки и имена дисков, общие с рабочим столом. Здесь — окно, мышь, клавиши и меню.
//!
//! ПАНЕЛИ. Панель номер 0 — основная: она остаётся, когда панель одна, и в ней курсор сразу после открытия окна. Когда панелей
//! две, основная стоит СПРАВА, а вторая (номер 1) встаёт слева от неё (решение пользователя 27.12.2026). Номер панели и её место
//! на экране — разные вещи: где какая стоит, знают только `place` в `view.rs` и `panel_at` здесь.
//!
//! ВОПРОС ПЕРЕД ДЕЛОМ. Копирование, перенос и удаление начинаются только после ответа «Да» (решение пользователя 27.12.2026):
//! нажатая по ошибке клавиша ничего на дисках не меняет.
//!
//! КОГДА РАБОТАЕТ. Запускается, когда кто-нибудь просит открыть папку (интерфейс `app.files`), и заканчивается вместе с окном: память
//! возвращается ОС.
//!
//! Файлы и приложения открывает не она: двойное нажатие уходит оболочке (`SHELL_OPEN`). Меню правой кнопки тоже рисует оболочка,
//! отсюда — только пункты.
//!
//! Настройки: `explorer.two` — `yes`: панелей две; `explorer.hidden` — `yes`: показывать и спрятанное; `explorer.system` —
//! `yes`: показывать диск самой ОС.
#![no_std]
use category::Category;
use core::sync::atomic::Ordering;
use core::time::Duration;
use os::{
    Error, Event, Message, Port, Result,
    abi::*,
    alloc::{format, string::String, vec, vec::Vec},
    files::{Files, Volume},
    library::Library,
    menu::{Menu, Shown},
    screen::*,
    settings::{News, Settings},
    shell::Shell,
    time::Clock,
    ui::Line,
    words::{Language, Words},
};
use panel::{Column, Panel};
use view::{Drawn, Part, ROW};
use work::{Copy, DISKS, Done, Job, NET, STOP, name_of, parent};

mod category;
mod panel;
#[path = "../../common/places.rs"]
mod places;
#[path = "../../common/tree.rs"]
mod tree;
mod view;
mod work;

os::program!(main);

/// Имя значка: оболочке значок заголовка меню передают по имени (`icons::named`).
fn icon_name(icon: os::icons::Icon) -> &'static str {
    os::icons::name_of(icon).unwrap_or("file")
}

static LANGUAGES: [Language; 3] = [
    Language {
        mark: "en",
        name: "English",
        words: concat!(include_str!("../words/en.txt"), include_str!("../../common/genres/en.txt"), include_str!("../../common/places/en.txt")),
    },
    Language {
        mark: "ru",
        name: "Русский",
        words: concat!(include_str!("../words/ru.txt"), include_str!("../../common/genres/ru.txt"), include_str!("../../common/places/ru.txt")),
    },
    Language {
        mark: "it",
        name: "Italiano",
        words: concat!(include_str!("../words/it.txt"), include_str!("../../common/genres/it.txt"), include_str!("../../common/places/it.txt")),
    },
];

/// Путь, который можно запомнить: у файла на диске библиотеки — настоящий.
fn real(path: &str) -> String {
    let real = if places::on_shelf(path) { Files::open().and_then(|files| files.real(path)).ok() } else { None };
    real.unwrap_or_else(|| path.into())
}

/// Ссылка, которую скопировали: адрес и больше ничего.
fn link() -> Option<String> {
    let text = os::clipboard::text()?;
    let text = text.trim();
    (os::http::Url::parse(text).is_some() && !text.contains(char::is_whitespace)).then(|| text.into())
}
/// Адрес, который набрал человек: «https://» он может и не писать.
fn address(text: &str) -> Option<os::http::Url> {
    let text = text.trim();
    let whole = if text.contains("://") { text.into() } else { format!("https://{text}") };
    os::http::Url::parse(&whole).filter(|link| link.host.contains('.'))
}
/// Может ли так называться файл или папка.
fn can_be(name: &str) -> bool {
    !(name.is_empty() || name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|']) || name == "." || name == "..")
}

/// Что можно сделать с файлами: клавишей, нажатием на подсказку внизу или из меню.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Op {
    Open,
    /// «Открыть с помощью…»: какой программой открыть, спросит оболочка.
    With,
    Up,
    Other,
    Two,
    Refresh,
    Rename,
    Copy,
    Cut,
    Paste,
    /// Разложить архив в папку, где он лежит; в новую папку рядом с ним.
    Unpack,
    UnpackTo,
    /// Упаковать выбранное в ZIP.
    Pack,
    CopyOver,
    MoveOver,
    /// Положить в другую панель не копии, а ссылки на выбранное: «Копировать как ссылку» (решение пользователя 28.12.2026).
    LinkOver,
    /// Найти файлы по имени в этой папке и во вложенных (решение пользователя 27.12.2026); перейти к найденному в его папку.
    Find,
    Reveal,
    /// Положить сюда ссылки на то, что скопировано: «Вставить ярлык», когда панель одна.
    PasteLink,
    /// Скачать сюда файл по ссылке; бросить загрузки.
    Get,
    Leave,
    New,
    Delete,
    All,
    /// «Отметить…» — дверь во вложенное меню. В нём: всё (`All`), снять отметки, отметить по маске.
    Marks,
    Unmark,
    Mask,
    /// Показывать эту папку на рабочем столе; эту картинку — под ним.
    Desktop,
    Wall,
    /// Добавить приложение в «Пуск».
    Shelf,
    /// Категория и жанр программы или всех программ папки.
    Category,
    /// Сверить приложение с тем, что выложил автор.
    Check,
}
#[derive(Clone, PartialEq, Debug)]
pub enum Act {
    Do(Op),
    Back(usize),
    Up(usize),
    Go(usize, String),
    /// Найденное: искать то же самое ещё раз.
    Again(usize),
    /// Поле ввода в вопросе: курсор встаёт туда, куда нажали.
    Line,
    Row(usize, usize),
    Sort(usize, Column),
    Bar(usize),
    /// Кнопки вопроса.
    Yes,
    Skip,
    No,
    /// Вопрос о категории: выбрать её из списка, выбрать жанр, для всех ли программ папки.
    Theme,
    Genre,
    All,
}
pub enum Dialog {
    /// Новое имя: `old` — чему, `None` — новой папке.
    Name {
        old: Option<String>,
        line: Line,
        trouble: Option<&'static str>,
    },
    /// В какую папку распаковать архив: она встанет рядом с ним.
    Unpack {
        archive: String,
        line: Line,
        trouble: Option<&'static str>,
    },
    /// Как назвать архив: он встанет в эту же папку.
    Pack {
        from: Vec<String>,
        line: Line,
        trouble: Option<&'static str>,
    },
    /// С какого адреса скачать файл и в какую папку.
    Get {
        folder: String,
        line: Line,
        trouble: Option<&'static str>,
    },
    Delete(Vec<String>),
    /// Вопрос перед копированием и переносом: что и куда. Дело начинается только после «Да».
    Start(Copy),
    /// Маска, по которой отметить: `*.jpg`.
    Mask(Line),
    /// Что искать: часть имени или маска.
    Find(Line),
    /// Имена заняты: файл или папка уже существует.
    Exists(Copy, work::Same),
    Busy {
        what: &'static str,
        name: String,
        done: u64,
        total: u64,
    },
    Message(&'static str, String),
    DiskBusy(String),
    Category(Category),
}
impl Dialog {
    /// Поле, в которое здесь печатают.
    fn line(&mut self) -> Option<&mut Line> {
        match self {
            Dialog::Name { line, .. } | Dialog::Unpack { line, .. } | Dialog::Pack { line, .. } | Dialog::Get { line, .. } => Some(line),
            Dialog::Mask(line) | Dialog::Find(line) => Some(line),
            _ => None,
        }
    }
}
/// Кнопки вопроса слева направо и та из них, которую нажмёт Enter, пока человек не выбрал другую. На опасный вопрос — удалить или записать поверх — это
/// безопасный ответ: нажатый по привычке Enter ничего не сотрёт. Другую кнопку выбирают Tab или стрелками.
pub fn buttons(dialog: &Dialog) -> (Vec<(&'static str, Act)>, Option<usize>) {
    match dialog {
        Dialog::Delete(_) => (vec![("ask.yes", Act::Yes), ("ask.no", Act::No)], Some(1)),
        Dialog::Exists(..) => (vec![("replace", Act::Yes), ("skip", Act::Skip), ("cancel", Act::No)], Some(1)),
        Dialog::Start(_) => (vec![("ask.yes", Act::Yes), ("ask.no", Act::No)], Some(0)),
        Dialog::Name { .. } | Dialog::Unpack { .. } | Dialog::Pack { .. } => (vec![("yes", Act::Yes), ("no", Act::No)], Some(0)),
        Dialog::Get { .. } => (vec![("get.go", Act::Yes), ("no", Act::No)], Some(0)),
        Dialog::Mask(_) => (vec![("mark", Act::Yes), ("no", Act::No)], Some(0)),
        Dialog::Find(_) => (vec![("find.go", Act::Yes), ("no", Act::No)], Some(0)),
        Dialog::Category(_) => (vec![("category.save", Act::Yes), ("no", Act::No)], Some(0)),
        // Дело идёт: Enter, нажатый раньше времени, его не отменяет.
        Dialog::Busy { .. } => (vec![("cancel", Act::No)], None),
        Dialog::Message(..) | Dialog::DiskBusy(_) => (vec![("close", Act::No)], Some(0)),
    }
}

/// Что выбрали в меню: действие, а в списке под полем вопроса — категорию или жанр.
#[derive(Clone)]
enum Pick {
    Op(Op),
    Go(usize, String),
    CheckDisk(String),
    Theme(String),
    Genre(String),
}

/// Как назвать папку для распакованного: имя архива без хвоста. У «игры.tar.gz» хвоста два.
fn folder_name(archive: &str) -> &str {
    let name = stem(archive);
    if os::names::extension(name).eq_ignore_ascii_case("tar") { stem(name) } else { name }
}
/// Имя без хвоста. «.config» — это имя целиком.
fn stem(name: &str) -> &str {
    name.rsplit_once('.').map_or(name, |(stem, _)| if stem.is_empty() { name } else { stem })
}
/// Дела, для которых ничего выбирать не нужно: их можно сделать всегда.
fn free(op: Op) -> bool {
    matches!(op, Op::Leave | Op::Up | Op::Other | Op::Two | Op::Refresh | Op::All | Op::Marks | Op::Unmark | Op::Mask | Op::Find)
}

pub struct Explorer {
    screen: Screen,
    settings: Settings,
    port: Port,
    /// Сюда оболочка пришлёт, какой пункт меню выбрали.
    choice: Port,
    look: &'static Look,
    words: Words,
    /// На сколько секунд местное время впереди Гринвича.
    zone: i32,
    state: Option<State>,
    /// Номер окна; 0 — его нет.
    window: u32,
    size: (i32, i32),
    two: bool,
    /// Подсказки у кнопок включены (настройка оболочки `shell.hints`). Выключены — длинное имя под курсором раскрывается в строке.
    hints: bool,
    active: usize,
    panels: [Panel; 2],
    volumes: Vec<Volume>,
    /// Расширения архивов, с которыми ОС справится.
    archives: Vec<String>,
    dialog: Option<Dialog>,
    /// Кнопка вопроса, которую выбрали клавишами.
    pick: Option<usize>,
    /// Что скопировано или вырезано и ждёт «Вставить»: копия того, что лежит в общем буфере обмена (`clipboard`). Положили мы
    /// или другая программа — служба сообщает, и копия обновляется; так «Вставить» знает, есть ли что вставлять, никого не спрашивая.
    kept: Option<(Vec<String>, bool)>,
    /// В общий буфер оно не поместилось: помним его одни мы.
    alone: bool,
    /// О какой кнопке или строке сейчас сказано оболочке для подсказки: слова и клавиши.
    hinted: Option<(String, &'static str)>,
    /// Меню или список под полем вопроса, которые сейчас на экране.
    offered: Shown<Pick>,
    drawn: Vec<Drawn>,
    over: Option<(i32, i32)>,
    held: Option<(Part, Act)>,
    hand: bool,
    /// Полосу прокрутки какой панели тащат.
    dragged: Option<usize>,
    click: Option<(usize, usize)>,
    /// Начало имени, которое человек набирает, и до какого времени ждать следующую букву.
    seek: String,
    /// Где стоял курсор, когда просили скачать файл.
    stood: Option<String>,
    seek_until: u64,
    ctrl: bool,
    shift: bool,
    dirty: bool,
    looked: u64,
    /// Библиотека изменилась, а папку на её диске ещё не перечитали; когда перечитывали в прошлый раз.
    stale: bool,
    listed: u64,
    /// Загрузка не удалась, а сказать об этом сейчас негде: на экране другой вопрос.
    unsaid: Option<(&'static str, String)>,
    /// Сейчас переезжает то, что вырезали: вставить это второй раз будет уже неоткуда.
    moving: bool,
    finished: bool,
}

fn main() -> Result {
    let calls = Port::serve("app.files")?;
    let settings = Settings::open()?;
    let news = News::new(&settings, &["shell.language", "shell.hints", "explorer.", "clock.zone"])?;
    let screen = Screen::open()?;
    let port = Port::new()?;
    // Свой порт: в порт окна «служба ушла» приходит и тогда, когда закрылось само окно.
    let view = Port::new()?;
    screen.watch(&view)?;
    DISKS.start(work::work)?;
    NET.start(work::fetch)?;
    // Общий буфер обмена: о переменах в нём служба скажет в этот порт.
    // Библиотека говорит в этот порт, что на её дисках прибавилось или убавилось. Подписываемся, только когда открыли её диск: с подписчиком
    // она обходит все диски, а тому, кто смотрит карту Evo, это лишь мешало бы.
    let shelves = Port::new()?;
    let mut library: Option<Library> = None;
    let clips = Port::new()?;
    let shared = os::clipboard::Watch::new(&clips).ok();
    let mut it = Explorer {
        two: false,
        hints: true,
        zone: 0,
        state: screen.state().ok(),
        screen,
        settings,
        port,
        choice: Port::new()?,
        look: &DARK,
        words: Words::new(&LANGUAGES),
        window: 0,
        size: (0, 0),
        active: 0,
        panels: [Panel::new(0), Panel::new(1)],
        volumes: Vec::new(),
        archives: Vec::new(),
        dialog: None,
        pick: None,
        kept: os::clipboard::files(),
        alone: false,
        hinted: None,
        offered: Shown::default(),
        drawn: Vec::new(),
        over: None,
        held: None,
        hand: false,
        dragged: None,
        click: None,
        seek: String::new(),
        stood: None,
        seek_until: 0,
        ctrl: false,
        shift: false,
        dirty: true,
        looked: 0,
        stale: false,
        listed: 0,
        unsaid: None,
        moving: false,
        finished: false,
    };
    it.choose();
    let mut buffer = vec![0; 1024];
    // Окно закрыли посреди копирования: дело уже остановлено, но недописанный файл за собой оно убирает само — ждём, пока закончит.
    // А загрузку по ссылке доводим до конца и без окна: ради неё его держать незачем.
    while !it.finished || DISKS.busy() || NET.busy() {
        let mut wait = DISKS.pause(Duration::from_secs(if it.seek.is_empty() && !NET.busy() { 2 } else { 1 }));
        for _ in 0..64 {
            let (from, message) = match os::receive_any(&mut buffer, wait) {
                Err(_) => break,
                Ok(got) => got,
            };
            wait = Duration::ZERO;
            if news.hears(&it.settings, from, &message) {
                it.choose();
                continue;
            }
            match message {
                Message::Event(event) if from == it.port.id() || from == view.id() => {
                    if let Some(input) = Input::of(event) {
                        it.input(input);
                    }
                }
                Message::Event(event) if from == it.choice.id() => it.chosen(event),
                // В буфер обмена положили другое (может быть, другая программа) или его очистили.
                Message::Event(_) if from == clips.id() => {
                    let files = os::clipboard::files();
                    if files.is_some() || !it.alone {
                        (it.kept, it.alone) = (files, false);
                    }
                    it.dirty = true;
                }
                // Служба буфера перезапустилась: подписываемся заново, а буфер у неё теперь пуст.
                Message::Gone(_) if from == clips.id() => {
                    let _ = shared.as_ref().map(|shared| shared.again(&clips));
                    it.kept = None;
                    it.dirty = true;
                }
                Message::Event(_) if from == shelves.id() => it.stale = true,
                // Библиотека перезапустилась: подпишемся заново.
                Message::Gone(_) if from == shelves.id() => (library, it.stale) = (None, true),
                // Служба screen перезапустилась: окна больше нет.
                Message::Gone(_) if from == view.id() => it.finished = true,
                Message::Request(request, path) if from == calls.id() => {
                    let path = core::str::from_utf8(path).ok().filter(|path| path.is_empty() || path.starts_with('/')).map(String::from);
                    let _ = match path {
                        _ if request.code() != APP_OPEN && request.code() != APP_SHOW => request.refuse(Error::NO_OPERATION),
                        None => request.refuse(Error::BAD_VALUE),
                        Some(path) => match it.show(&path, request.code() == APP_SHOW) {
                            Ok(()) => request.reply(0, [0; 4], &[]),
                            Err(error) => request.refuse(error),
                        },
                    };
                }
                _ => {}
            }
        }
        for done in DISKS.take() {
            it.done(done);
        }
        NET.take().into_iter().for_each(|work::Fetched(result)| it.fetched(result));
        if library.is_none() && it.window != 0 && it.panels.iter().any(Panel::shelf) {
            library = Library::open().and_then(|library| library.watch(&shelves).map(|()| library)).ok();
        }
        it.tick();
        it.render();
    }
    Ok(())
}

impl Explorer {
    // ---- Окно ----

    /// Нас просят открыть папку; пустой путь — просто показаться.
    /// `inside` — открыть не его, а папку, где он лежит, и встать на него.
    fn show(&mut self, path: &str, inside: bool) -> Result {
        self.learn_zone();
        if self.window == 0 {
            self.open()?;
            DISKS.give(Job::Volumes);
            if !self.panels[1].known {
                self.panels[1].go("/");
            }
            if path.is_empty() && !self.panels[0].known {
                self.panels[0].go("/");
            }
        } else {
            self.screen.raise(self.window)?;
        }
        self.finished = false; // прежнее дело ещё заканчивалось, а окно уже понадобилось снова
        if !path.is_empty() {
            let path = if path.len() > 1 { path.trim_end_matches('/') } else { path };
            let panel = &mut self.panels[self.active];
            if inside && path.len() > 1 { panel.reveal(path) } else { panel.go(path) }
        }
        self.dirty = true;
        Ok(())
    }
    /// Какому окну сейчас хватит места.
    fn wanted_size(&self) -> Result<(i32, i32)> {
        let room = self.screen.room()?;
        Ok(((room.w - SCREEN_FRAME_WIDTH as i32 - 16).min(1120), (room.h - SCREEN_FRAME_HEIGHT as i32 - 8).min(600)))
    }
    fn open(&mut self) -> Result {
        self.size = self.wanted_size()?;
        self.window = self.screen.window_with(self.size.0, self.size.1, &format!("app_files\t{}", self.words.say("files")), SCREEN_MENUS, &self.port)?;
        self.drawn.clear();
        self.fit();
        Ok(())
    }
    /// Сколько строк теперь помещается.
    fn fit(&mut self) {
        for number in 0..2 {
            let rows = (self.list(number).h / ROW).max(1) as usize;
            self.panels[number].rows = rows;
            self.panels[number].follow();
        }
    }
    /// На сколько наш час отстоит от Гринвича: время файлов диски хранят по Гринвичу. Спрашиваем всякий раз, когда показываем папку, а не один раз
    /// при запуске: служба запускается вместе с ОС, когда часы ещё не выставлены, а летом и зимой пояс разный.
    fn learn_zone(&mut self) {
        if let Some(now) = Clock::open().ok().and_then(|clock| clock.now())
            && now.zone != self.zone
        {
            (self.zone, self.dirty) = (now.zone, true);
        }
    }
    fn choose(&mut self) {
        self.learn_zone();
        self.look = self.screen.look();
        self.words.choose(&self.settings);
        if self.window != 0 {
            let _ = self.screen.title(self.window, self.words.say("files")); // язык мог смениться
        }
        let yes = |key: &str| self.settings.get(key).is_ok_and(|value| value == "yes");
        let (two, hidden, system) = (yes("explorer.two"), yes("explorer.hidden"), yes("explorer.system"));
        self.hints = !self.settings.get("shell.hints").is_ok_and(|value| value == "no");
        if two != self.two {
            (self.two, self.active) = (two, 0);
            self.fit();
        }
        let other = [(&work::HIDDEN, hidden), (&work::SYSTEM, system)].map(|(shown, now)| shown.swap(now, Ordering::AcqRel) != now);
        if other.contains(&true) {
            self.panels.iter_mut().filter(|panel| panel.known).for_each(|panel| panel.refresh());
        }
        self.drawn.clear();
        self.dirty = true;
    }
    fn tick(&mut self) {
        let now = os::clock_us();
        if self.window != 0
            && self.dialog.is_none()
            && let Some((key, more)) = self.unsaid.take()
        {
            self.dialog = Some(Dialog::Message(key, more));
            self.dirty = true;
        }
        if !self.seek.is_empty() && now > self.seek_until {
            self.seek.clear();
            self.dirty = true;
        }
        if self.window != 0 && now >= self.looked + 2_000_000 {
            self.looked = now;
            DISKS.give(Job::Volumes);
        }
        // Пока библиотека читает подписи песен, она меняется каждую секунду: перечитываем реже. Найденное и отмеченное не трогаем.
        if self.stale && self.window != 0 && now >= self.listed + 3_000_000 {
            (self.stale, self.listed) = (false, now);
            let shelves = self.panels.iter_mut().filter(|panel| panel.shelf() && panel.known && !panel.loading && panel.found.is_none());
            shelves.for_each(|panel| panel.again(None));
        }
    }

    /// Отправить на экран то, что изменилось.
    fn render(&mut self) {
        if !self.dirty || self.window == 0 {
            return;
        }
        self.dirty = false;
        let fresh = self.picture(&|part| self.hot(part));
        let shape = |all: &[Drawn]| all.iter().map(|drawn| drawn.part).collect::<Vec<_>>();
        // Сменилась подложка или сам набор частей — рисуем всё.
        let base =
            |all: &[Drawn]| all.iter().filter(|drawn| matches!(drawn.part, Part::Base | Part::Shade)).map(|drawn| drawn.steps.0.clone()).collect::<Vec<_>>();
        // Тень вопроса прозрачная: изменилось что-нибудь под ней — тоже рисуем всё, иначе она ляжет второй раз и станет гуще.
        let under = || self.dialog.is_some() && fresh.iter().zip(&self.drawn).any(|(new, old)| new.part != Part::Dialog && new.steps != old.steps);
        let whole = shape(&fresh) != shape(&self.drawn) || base(&fresh) != base(&self.drawn) || under();
        let mut steps = Steps::new();
        for (number, drawn) in fresh.iter().enumerate() {
            if whole || drawn.steps != self.drawn[number].steps {
                steps.add(&drawn.steps);
            }
        }
        if self.screen.draw(self.window, &steps).is_err() {
            self.changed(); // экран пропал
            return;
        }
        self.drawn = fresh;
        // Подсказка у кнопки без слов и у имени, которое не поместилось: рисует её оболочка, мы только называем, о чём она.
        // Говорим лишь тогда, когда указатель перешёл на другое место.
        let hint = self.zone().filter(|_| self.hints).and_then(|(_, act)| self.hint_of(&act));
        if hint != self.hinted {
            let (text, keys) = hint.clone().unwrap_or_default();
            let _ = Shell::open().and_then(|shell| shell.hint(self.window, &text, keys));
            self.hinted = hint;
        }
        let hand = self.zone().is_some_and(|(_, act)| !matches!(act, Act::Row(..) | Act::Bar(_)));
        if hand != self.hand && self.screen.pointer(self.window, if hand { SCREEN_HAND } else { SCREEN_ARROW }).is_ok() {
            self.hand = hand;
        }
    }
    fn hot(&self, part: Part) -> Option<usize> {
        let (x, y) = self.over?;
        if self.dialog.is_some() && part != Part::Dialog {
            return None; // вопрос закрывает собой всё
        }
        self.drawn.iter().find(|drawn| drawn.part == part)?.zones.iter().rposition(|zone| zone.at.has(x, y))
    }
    /// Что написать в подсказке у этого места окна: слова и клавиши. `None` — подсказка не нужна.
    fn hint_of(&self, act: &Act) -> Option<(String, &'static str)> {
        let say = |key| String::from(self.words.say(key));
        match act {
            Act::Back(_) => Some((say("hint.back"), "Alt+←")),
            Act::Up(_) => Some((say("hint.up"), "Backspace")),
            // Длинное имя в списке обрезано — в подсказке оно целиком.
            Act::Row(number, place) => {
                let item = self.panels[*number].items.get(*place)?;
                let title = item.title(&self.words);
                (self.screen.width(BODY, &title) > self.name_room(*number, item.volume)).then_some((title, ""))
            }
            _ => None,
        }
    }
    /// Что сейчас под указателем.
    fn zone(&self) -> Option<(Part, Act)> {
        self.drawn.iter().rev().find_map(|drawn| self.hot(drawn.part).map(|zone| (drawn.part, drawn.zones[zone].act.clone())))
    }

    /// Экран стал другим: прежнего окна больше нет.
    fn changed(&mut self) {
        let state = self.screen.state().ok().filter(|state| state.ready);
        if state == self.state {
            if self.window == 0 || self.wanted_size().is_ok_and(|size| size == self.size) {
                return;
            }
            let _ = self.screen.close_to_reopen(self.window); // панели стали другими: окно откроется снова, по новому месту
        }
        self.state = state;
        if self.window != 0 && state.is_some() {
            self.window = 0;
            self.hand = false;
            self.dirty = self.open().is_ok();
        }
    }

    // ---- Мышь и клавиши ----

    fn input(&mut self, input: Input) {
        match input {
            Input::Changed => {
                self.changed();
                self.choose();
            }
            Input::Close(_) => self.close(),
            Input::Left(_) => {
                self.over = None;
                self.dirty = true;
            }
            Input::Mouse(mouse) => self.mouse(mouse),
            Input::Key(key) => {
                (self.ctrl, self.shift) = (key.ctrl, key.shift);
                if key.down {
                    self.key(key);
                }
            }
            Input::Items(_, at) => self.menu(at),
            Input::Language => self.dirty = true, // поле ввода пишет язык справа
            Input::Focus(_, true) => (0..=usize::from(self.two)).for_each(|number| self.panels[number].check()),
            _ => {}
        }
    }
    fn close(&mut self) {
        STOP.store(true, Ordering::Release);
        for panel in 0..2 {
            work::FIND[panel].fetch_add(1, Ordering::AcqRel); // и поиск тоже
        }
        let _ = self.screen.close(self.window);
        (self.window, self.finished) = (0, true);
    }
    fn mouse(&mut self, mouse: Mouse) {
        self.over = Some((mouse.x, mouse.y));
        self.dirty = true;
        let zone = self.zone();
        if let Some(number) = self.dragged {
            self.drag(number, mouse.y);
            if mouse.down & 1 == 0 {
                self.dragged = None;
            }
            return;
        }
        if mouse.lines != 0 && self.dialog.is_none() {
            let number = self.panel_at(mouse.x);
            self.panels[number].scroll(-mouse.lines as isize);
        }
        if mouse.pressed(1) {
            match zone.clone() {
                Some((_, Act::Row(number, place))) => self.row(number, place, mouse.twice),
                Some((_, Act::Bar(number))) => {
                    self.dragged = Some(number);
                    self.drag(number, mouse.y);
                }
                Some((_, Act::Line)) => self.put(mouse.x),
                other => self.held = other,
            }
        }
        if mouse.released(1) {
            let held = self.held.take();
            if let Some((_, act)) = zone.filter(|zone| held.as_ref() == Some(zone)) {
                self.act(act);
            }
        }
    }
    /// Нажали на поле ввода: курсор — к ближайшей букве.
    fn put(&mut self, x: i32) {
        let Some(at) = self.drawn.iter().flat_map(|drawn| &drawn.zones).find(|zone| zone.act == Act::Line).map(|zone| zone.at) else { return };
        if let Some(line) = self.dialog.as_mut().and_then(Dialog::line) {
            line.put(line.field(at, true).place(&self.screen, x));
        }
    }
    fn drag(&mut self, number: usize, y: i32) {
        let list = self.list(number);
        let panel = &self.panels[number];
        let Some(thumb) = self.thumb(panel) else { return };
        let (whole, last) = ((list.h - 4 - thumb.h).max(1), panel.last_top() as i32);
        self.panels[number].top = (((y - list.y - 2 - thumb.h / 2) * last + whole / 2) / whole).clamp(0, last) as usize;
    }
    /// Над какой панелью точка окна. При двух панелях левая половина окна — вторая панель (1), правая — основная (0).
    fn panel_at(&self, x: i32) -> usize {
        usize::from(self.two && x < self.size.0 / 2)
    }
    /// Нажали на строку: с Ctrl — отметить, с Shift — отметить всё до неё, дважды подряд — открыть.
    fn row(&mut self, number: usize, place: usize, twice: bool) {
        self.active = number;
        let twice = twice && self.click == Some((number, place));
        self.click = Some((number, place));
        let panel = &mut self.panels[number];
        match (self.ctrl, self.shift) {
            (true, _) => panel.mark(place),
            (_, true) => panel.mark_range(place),
            _ if !panel.marks.get(place).copied().unwrap_or(false) => panel.unmark(),
            _ => {}
        }
        panel.cursor = place;
        if twice && !self.ctrl && !self.shift {
            self.act(Act::Do(Op::Open));
        }
    }

    fn key(&mut self, key: Key) {
        // Shift посреди имени («OS31») не должен сбрасывать уже набранное.
        if key.helper() {
            return;
        }
        self.dirty = true;
        if let Some(dialog) = &mut self.dialog {
            let (buttons, usual) = buttons(dialog);
            let typing =
                matches!(dialog, Dialog::Name { .. } | Dialog::Unpack { .. } | Dialog::Pack { .. } | Dialog::Get { .. } | Dialog::Mask(_) | Dialog::Find(_));
            let (now, last) = (self.pick.or(usual), buttons.len() - 1);
            match key.code {
                // Клавишу ещё держат с прошлого раза: на вопрос, который только что появился, это не ответ.
                INPUT_KEY_ENTER | INPUT_KEY_PAD_ENTER if key.again => {}
                INPUT_KEY_ENTER | INPUT_KEY_PAD_ENTER => {
                    if let Some((_, act)) = now.and_then(|now| buttons.into_iter().nth(now)) {
                        self.act(act);
                    }
                }
                INPUT_KEY_SPACE if !typing => {
                    if let Some((_, act)) = self.pick.filter(|_| !key.again).and_then(|now| buttons.into_iter().nth(now)) {
                        self.act(act);
                    }
                }
                INPUT_KEY_TAB if !key.alt => {
                    let step = if key.shift { last } else { 1 };
                    self.pick = Some(now.map_or(0, |now| (now + step) % (last + 1)));
                }
                INPUT_KEY_LEFT if !typing => self.pick = Some(now.unwrap_or(0).saturating_sub(1)),
                INPUT_KEY_RIGHT if !typing => self.pick = Some(now.map_or(0, |now| (now + 1).min(last))),
                INPUT_KEY_ESC => self.act(Act::No),
                _ => match dialog {
                    Dialog::Name { line, trouble, .. }
                    | Dialog::Unpack { line, trouble, .. }
                    | Dialog::Pack { line, trouble, .. }
                    | Dialog::Get { line, trouble, .. } => {
                        if line.key(&key) {
                            *trouble = None;
                        }
                    }
                    Dialog::Mask(line) | Dialog::Find(line) => drop(line.key(&key)),
                    _ => {}
                },
            }
            return;
        }
        if key.code == INPUT_KEY_BACKSPACE && self.seek.pop().is_some() {
            return;
        }
        if key.sign.is_none() || key.ctrl || key.alt {
            self.seek.clear(); // набор имени кончился: дальше — другое дело
        }
        let page = self.panels[self.active].rows as isize - 1;
        let panel = &mut self.panels[self.active];
        let f = |number: u32| INPUT_KEY_F1 + number - 1;
        // Буква, а не место на клавиатуре: в немецкой и французской раскладках они в других местах.
        let letter = key.sign.map(|sign| sign.to_ascii_lowercase());
        let op = match key.code {
            INPUT_KEY_UP => return panel.step(-1),
            INPUT_KEY_DOWN => return panel.step(1),
            INPUT_KEY_PAGE_UP => return panel.step(-page),
            INPUT_KEY_PAGE_DOWN => return panel.step(page),
            INPUT_KEY_HOME => return panel.step(isize::MIN),
            INPUT_KEY_END => return panel.step(isize::MAX),
            INPUT_KEY_LEFT if key.alt => return panel.back(),
            INPUT_KEY_INSERT => {
                panel.mark(panel.cursor);
                return panel.step(1);
            }
            // Сначала снять отметки, а если их нет — из найденного обратно в папку, где искали.
            INPUT_KEY_ESC if panel.found.is_some() && panel.marked().next().is_none() => return panel.again(None),
            INPUT_KEY_ESC => return panel.unmark(),
            INPUT_KEY_ENTER | INPUT_KEY_PAD_ENTER if key.ctrl => Op::Reveal,
            INPUT_KEY_ENTER | INPUT_KEY_PAD_ENTER => Op::Open,
            INPUT_KEY_BACKSPACE => Op::Up,
            INPUT_KEY_TAB => Op::Other,
            INPUT_KEY_DELETE => Op::Delete,
            code if code == f(2) => Op::Rename,
            // F3 — «Открыть», то же, что Enter: привычная клавиша коммандера (решение пользователя 27.12.2026).
            code if code == f(3) => Op::Open,
            // Alt+F9 — как в коммандерах.
            code if code == f(9) && key.alt => Op::UnpackTo,
            code if code == f(5) && key.alt => Op::Pack,
            code if code == f(5) => {
                if !self.two {
                    Op::Refresh
                } else if key.shift {
                    Op::LinkOver
                } else {
                    Op::CopyOver
                }
            }
            code if code == f(6) => Op::MoveOver,
            // Alt+F7 — «Найти», как привыкли в коммандерах; Ctrl+F — как в проводниках. Работают оба.
            code if code == f(7) && key.alt => Op::Find,
            code if code == f(7) => Op::New,
            code if code == f(8) => Op::Delete,
            code if code == f(9) => Op::Wall,
            _ if key.ctrl && letter == Some('c') => Op::Copy,
            _ if key.ctrl && letter == Some('x') => Op::Cut,
            _ if key.ctrl && key.shift && letter == Some('v') => Op::PasteLink,
            _ if key.ctrl && letter == Some('v') => Op::Paste,
            _ if key.ctrl && letter == Some('f') => Op::Find,
            _ if key.ctrl && letter == Some('a') => Op::All,
            _ if key.ctrl && letter == Some('r') => Op::Refresh,
            _ => {
                if let Some(sign) = key.sign.filter(|_| !key.ctrl && !key.alt) {
                    self.type_name(sign);
                }
                return;
            }
        };
        // Список прокрутили колесом, и того, на чём стоит курсор, не видно. Делать с невидимым ничего нельзя: сначала показываем его.
        let about = !matches!(op, Op::Paste | Op::PasteLink | Op::New | Op::Get) && !free(op);
        if about && !panel.in_sight() && panel.marked().next().is_none() {
            return panel.follow();
        }
        self.act(Act::Do(op));
    }
    /// Человек набирает имя: встаём на первое, что так начинается. Пробел сам по себе — отметить.
    fn type_name(&mut self, sign: char) {
        let panel = &mut self.panels[self.active];
        if sign == ' ' && self.seek.is_empty() {
            panel.mark(panel.cursor);
            return panel.step(1);
        }
        self.seek.push(sign);
        self.seek_until = os::clock_us() + 1_500_000;
        if !panel.seek(&self.seek, &self.words) {
            self.seek.pop();
        }
    }

    // ---- Действия ----

    /// Что можно сделать сейчас в этой панели.
    fn possible(&self) -> Vec<Op> {
        let (panel, other) = (&self.panels[self.active], &self.panels[1 - self.active]);
        let some = !panel.chosen().is_empty();
        let single = self.single().is_some();
        let mut all = Vec::new();
        let mut add = |op, when: bool| {
            if when {
                all.push(op)
            }
        };
        add(Op::Open, single);
        add(Op::Reveal, single && (panel.found.is_some() || panel.real_things() || self.single().is_some_and(|item| item.info.link)));
        add(Op::With, self.single().is_some_and(|item| !item.info.folder && !item.volume && !item.runs()));
        let packed = |item: &&places::Item| !item.info.folder && self.archives.iter().any(|tail| os::names::extension(&item.name).eq_ignore_ascii_case(tail));
        add(Op::Unpack, some && !panel.read_only && panel.chosen().iter().all(packed));
        add(Op::UnpackTo, panel.archive.is_some() || !panel.read_only && self.single().as_ref().is_some_and(packed));
        // Архив в архив не кладут: меньше он от этого не станет.
        add(Op::Pack, some && !panel.read_only && !panel.chosen().iter().all(packed));
        // Столу, «Пуску» и библиотеке нужно то, что останется на месте: из архива это сначала достают.
        let real = panel.archive.is_none();
        add(Op::Desktop, real && self.folder_here().is_some());
        add(Op::Wall, real && self.picture_here().is_some());
        add(Op::Shelf, real && self.program_here().is_some());
        add(Op::Check, real && self.program_here().is_some_and(|item| item.path.to_ascii_lowercase().ends_with(".app")));
        add(
            Op::Category,
            real && !panel.root() && self.single().is_some_and(|item| !item.volume && (item.runs() || item.info.folder && !places::on_shelf(&item.path))),
        );
        if !panel.root() {
            add(Op::Rename, single && !panel.read_only);
            add(Op::Copy, some);
            add(Op::Cut, some && !panel.read_only);
            add(Op::Paste, self.kept.is_some() && !panel.read_only);
            // Ярлык — на то, что скопировано, а не вырезано: вырезанное с прежнего места уедет.
            add(Op::PasteLink, self.kept.as_ref().is_some_and(|(_, cut)| !cut) && !panel.read_only);
            add(Op::CopyOver, some && self.two && !other.read_only);
            add(Op::LinkOver, some && self.two && !other.read_only);
            add(Op::MoveOver, some && self.two && !other.read_only && !panel.read_only);
            add(Op::Get, !panel.read_only);
            add(Op::New, !panel.read_only);
            add(Op::Delete, some && (!panel.read_only || panel.real_things()));
        }
        all
    }
    /// Единственное выбранное, если это папка или диск, но не приложение.
    fn folder_here(&self) -> Option<&places::Item> {
        self.single().filter(|item| item.info.folder && item.app().is_none())
    }
    fn picture_here(&self) -> Option<&places::Item> {
        self.single().filter(|item| item.picture())
    }
    fn program_here(&self) -> Option<&places::Item> {
        self.single().filter(|item| item.runs())
    }
    fn single(&self) -> Option<&places::Item> {
        let chosen = self.panels[self.active].chosen();
        if chosen.len() == 1 { chosen.first().copied() } else { None }
    }

    fn act(&mut self, act: Act) {
        self.dirty = true;
        match act {
            Act::Do(op) => self.operate(op),
            Act::Back(number) => {
                self.active = number;
                self.panels[number].back();
            }
            Act::Up(number) => {
                self.active = number;
                self.panels[number].up();
            }
            Act::Go(number, path) => {
                self.active = number;
                self.panels[number].go(&path);
            }
            Act::Again(number) => {
                self.active = number;
                self.panels[number].refresh();
            }
            Act::Line => {}
            Act::Sort(number, column) => self.panels[number].sort_by(column),
            Act::Row(..) | Act::Bar(_) => {}
            Act::Yes | Act::Skip | Act::No => self.answer(act),
            Act::Theme | Act::Genre => self.list_of(act),
            Act::All => {
                if let Some(Dialog::Category(chosen)) = &mut self.dialog {
                    chosen.all = !chosen.all;
                    self.dirty = true;
                }
            }
        }
    }
    fn operate(&mut self, op: Op) {
        // То, чего сейчас нельзя, клавиша не делает; подсказок и пунктов меню о нём и так нет.
        // «Вставить» смотрит в общий буфер обмена ещё раз: туда могла положить и другая программа, а весть об этом — не дойти.
        if matches!(op, Op::Paste | Op::PasteLink)
            && let Some(files) = os::clipboard::files()
        {
            self.kept = Some(files);
        }
        // В буфере не файлы, а ссылка: «Вставить» — это скачать то, на что она ведёт.
        let op = if op == Op::Paste && self.kept.is_none() && link().is_some() { Op::Get } else { op };
        if !free(op) && !self.possible().contains(&op) {
            return;
        }
        let panel = &mut self.panels[self.active];
        match op {
            Op::Open => {
                let item = panel.chosen()[0].clone();
                if item.info.folder && item.app().is_none() {
                    panel.go(&item.path);
                } else if let Err(error) = Shell::open().and_then(|shell| shell.show(&item.path)) {
                    self.dialog = Some(Dialog::Message(work::why(error), item.name));
                }
            }
            Op::With => {
                let item = panel.chosen()[0].clone();
                if let Err(error) = Shell::open().and_then(|shell| shell.with(&item.path)) {
                    self.dialog = Some(Dialog::Message(work::why(error), item.name));
                }
            }
            Op::Up => panel.up(),
            Op::Find => {
                // Искать можно в папке; у списка дисков имён файлов нет. В поле — то, что искали в прошлый раз.
                if !panel.root() {
                    let before = panel.found.as_ref().map_or("", |found| found.query.as_str());
                    self.dialog = Some(Dialog::Find(Line::offered(before, before.len())));
                }
            }
            Op::Reveal => {
                if let Some(item) = panel.chosen().first() {
                    let path = item.path.clone();
                    if item.info.link || panel.shelf() {
                        panel.locate(path);
                    } else {
                        panel.reveal(&path);
                    }
                }
            }
            Op::Other => self.active = if self.two { 1 - self.active } else { 0 },
            Op::Two => {
                // Остаётся та панель, с которой работали. Единственная — всегда правая: показываем в ней то, что было в левой.
                if self.two && self.active == 1 {
                    let [main, left] = &mut self.panels;
                    let (path, under) = (main.path.clone(), left.items.get(left.cursor).map(|item| item.name.clone()));
                    match left.found.as_ref().map(|found| found.query.clone()) {
                        Some(query) => {
                            main.path.clone_from(&left.path);
                            main.find(&query);
                        }
                        None => main.stand(left.path.clone(), under),
                    }
                    left.go(&path);
                }
                self.two ^= true;
                self.active = 0;
                self.fit();
                if let Err(error) = self.settings.set("explorer.two", if self.two { "yes" } else { "no" }) {
                    os::warn!("cannot save explorer.two: {error}");
                }
            }
            Op::Refresh => panel.refresh(),
            Op::All => panel.mark_all(),
            Op::Unmark => panel.unmark(),
            Op::Marks => self.marks_menu(),
            Op::Mask => {
                // Подсказываем маску по файлу под курсором: стоим на «Море.jpg» — предложим `*.jpg`.
                let tail = panel.items.get(panel.cursor).filter(|item| !item.info.folder).and_then(|item| item.name.rsplit_once('.')).map(|(_, tail)| tail);
                let mask = tail.map_or(String::from("*"), |tail| format!("*.{tail}"));
                self.dialog = Some(Dialog::Mask(Line::offered(&mask, mask.len())));
            }
            Op::Rename => {
                let item = panel.chosen()[0];
                self.dialog = Some(Dialog::Name {
                    old: Some(item.path.clone()),
                    line: Line::offered(&item.name, if item.info.folder { item.name.len() } else { stem(&item.name).len() }),
                    trouble: None,
                });
            }
            Op::Get => {
                let (folder, link) = (panel.path.clone(), link().unwrap_or_default());
                let line = Line::offered(&link, link.len());
                self.dialog = Some(Dialog::Get { folder, line, trouble: None });
            }
            Op::Leave => work::leave(),
            Op::New => {
                let name = self.words.say("new.name");
                self.dialog = Some(Dialog::Name { old: None, line: Line::offered(name, name.len()), trouble: None });
            }
            Op::Copy | Op::Cut => {
                // В общий буфер обмена: скопированное переживёт закрытие окна и доступно другим программам. Службы нет — помним сами.
                let (paths, cut) = (panel.paths(), op == Op::Cut);
                self.alone = os::clipboard::put_files(&paths, cut).is_err();
                if self.alone {
                    let _ = os::clipboard::clear(); // такой длинный список туда не поместился. Прежний убираем: «Вставить» взяло бы его
                }
                self.kept = Some((paths, cut));
                panel.unmark();
            }
            Op::Paste => {
                let to = panel.path.clone();
                if let Some((from, moving)) = self.kept.clone() {
                    self.dialog = Some(Dialog::Start(Copy { from, to, moving, replace: None, link: false, unpack: false }));
                }
            }
            Op::PasteLink => {
                let to = panel.path.clone();
                if let Some((from, _)) = self.kept.clone() {
                    self.dialog = Some(Dialog::Start(Copy { from, to, moving: false, replace: None, link: true, unpack: false }));
                }
            }
            Op::CopyOver | Op::MoveOver | Op::LinkOver => {
                let from = panel.paths();
                let to = self.panels[1 - self.active].path.clone();
                self.dialog = Some(Dialog::Start(Copy { from, to, moving: op == Op::MoveOver, replace: None, link: op == Op::LinkOver, unpack: false }));
            }
            Op::Unpack => {
                let (from, to) = (panel.paths(), panel.path.clone());
                self.dialog = Some(Dialog::Start(Copy { from, to, moving: false, replace: None, link: false, unpack: true }));
            }
            Op::Pack => {
                let panel = &self.panels[self.active];
                let from = panel.paths();
                let stem = |name: &str| name.rsplit_once('.').map_or(name, |(stem, _)| if stem.is_empty() { name } else { stem }).into();
                let name: String = match panel.chosen()[..] {
                    [one] if one.info.folder => one.name.clone(),
                    [one] => stem(&one.name),
                    _ => self.shown_name(&panel.path),
                };
                // Такой архив здесь уже есть — предлагаем свободное имя: «Фото (2)».
                let free = (1..).map(|number| if number == 1 { name.clone() } else { format!("{name} ({number})") });
                let name = free.into_iter().find(|name| !panel.has(&format!("{name}.zip"))).unwrap_or(name);
                self.dialog = Some(Dialog::Pack { from, line: Line::offered(&name, stem(&name).len()), trouble: None });
            }
            Op::UnpackTo => {
                // Стоим в самом архиве — речь о нём, а не о том, на чём курсор.
                let archive = panel.archive.clone().or_else(|| panel.paths().pop());
                if let Some(archive) = archive {
                    let name = name_of(&archive);
                    let name = folder_name(name);
                    self.dialog = Some(Dialog::Unpack { line: Line::offered(name, name.len()), archive, trouble: None });
                }
            }
            Op::Delete => self.dialog = Some(Dialog::Delete(panel.paths())),
            // Дальше разговор ведёт оболочка: группы программ знает она.
            Op::Shelf | Op::Check => {
                if let Some(path) = self.program_here().map(|item| real(&item.path))
                    && let Err(error) = Shell::open().and_then(|shell| if op == Op::Check { shell.check(&path) } else { shell.add(&path) })
                {
                    self.dialog = Some(Dialog::Message(work::why(error), String::from(name_of(&path))));
                }
            }
            Op::Category => {
                if let Some((path, name)) = self.single().map(|item| (item.path.clone(), item.title(&self.words))) {
                    DISKS.give(Job::Category(path, name));
                }
            }
            Op::Desktop | Op::Wall => {
                let (key, item) = if op == Op::Wall { ("shell.wallpaper", self.picture_here()) } else { ("shell.folder", self.folder_here()) };
                if let Some(path) = item.map(|item| real(&item.path))
                    && let Err(error) = self.settings.set(key, &path)
                {
                    let shown = self.shown_path(&path);
                    self.dialog = Some(Dialog::Message(work::why(error), shown));
                }
            }
        }
    }
    fn start(&mut self, copy: Copy) {
        let what = match (copy.unpack, copy.moving) {
            (true, _) => "unpacking",
            (_, true) => "moving",
            _ => "copying",
        };
        self.dialog = Some(Dialog::Busy { what, name: String::new(), done: 0, total: 0 });
        STOP.store(false, Ordering::Release); // здесь, а не когда до дела дойдёт очередь: «Отмену» могли нажать раньше
        DISKS.give(Job::Copy(copy));
    }
    /// Ответ на вопрос.
    fn answer(&mut self, act: Act) {
        let Some(dialog) = self.dialog.take() else { return };
        self.pick = None;
        match (dialog, act) {
            (Dialog::Busy { what, name, done, total }, _) => {
                STOP.store(true, Ordering::Release); // закроется, когда дело и вправду остановится
                self.dialog = Some(Dialog::Busy { what, name, done, total });
            }
            (Dialog::Name { old, line, .. }, Act::Yes) => {
                let name = line.text.trim();
                if !can_be(name) {
                    self.dialog = Some(Dialog::Name { old, line, trouble: Some("error.name") });
                    return;
                }
                let folder = old.as_deref().map_or(self.panels[self.active].path.as_str(), parent);
                let path = format!("{folder}/{name}");
                match old {
                    Some(old) if old == path => {}
                    Some(old) => DISKS.give(Job::Rename(old, path)),
                    None => DISKS.give(Job::Folder(path)),
                }
            }
            (Dialog::Unpack { archive, line, .. }, Act::Yes) => {
                let name = line.text.trim();
                if !can_be(name) {
                    self.dialog = Some(Dialog::Unpack { archive, line, trouble: Some("error.name") });
                    return;
                }
                let to = format!("{}/{name}", parent(&archive));
                self.start(Copy { from: vec![archive], to, moving: false, replace: None, link: false, unpack: true });
            }
            (Dialog::Pack { from, line, .. }, Act::Yes) => {
                let (panel, name) = (&self.panels[self.active], line.text.trim());
                let file = if os::names::extension(name).eq_ignore_ascii_case("zip") { name.into() } else { format!("{name}.zip") };
                let trouble = if !can_be(name) { Some("error.name") } else { panel.has(&file).then_some("error.exists") };
                if trouble.is_some() {
                    self.dialog = Some(Dialog::Pack { from, line, trouble });
                    return;
                }
                let to = format!("{}/{file}", panel.path);
                self.dialog = Some(Dialog::Busy { what: "packing", name: String::new(), done: 0, total: 0 });
                STOP.store(false, Ordering::Release);
                DISKS.give(Job::Pack(from, to));
            }
            (Dialog::Get { folder, line, .. }, Act::Yes) => match address(&line.text) {
                Some(link) => {
                    self.stood = self.under();
                    work::get(link, &folder);
                }
                None => self.dialog = Some(Dialog::Get { folder, line, trouble: Some("error.link") }),
            },
            (Dialog::Delete(paths), Act::Yes) => {
                self.dialog = Some(Dialog::Busy { what: "deleting", name: String::new(), done: 0, total: 0 });
                STOP.store(false, Ordering::Release);
                DISKS.give(Job::Delete(paths));
            }
            (Dialog::Category(chosen), Act::Yes) => DISKS.give(Job::Sort(chosen)),
            (Dialog::Mask(line), Act::Yes) => self.panels[self.active].mark_mask(&line.text),
            (Dialog::Find(line), Act::Yes) => self.panels[self.active].find(&line.text),
            (Dialog::Start(copy), Act::Yes) => {
                self.moving = copy.moving && self.kept.as_ref().is_some_and(|(from, cut)| *cut && *from == copy.from);
                self.start(copy);
            }
            (Dialog::Exists(copy, ..), act @ (Act::Yes | Act::Skip)) => self.start(Copy { replace: Some(act == Act::Yes), ..copy }),
            // Передумали: вырезанное остаётся вырезанным.
            (Dialog::Exists(..), _) => {
                self.moving = false;
                work::forget();
            }
            _ => {}
        }
    }

    // ---- Меню ----

    /// Запоминаем том вместе с пунктом: пока меню открыто, список дисков может измениться.
    fn check_disk(&self, menu: &mut Menu<Pick>, path: &str) {
        if self.volumes.iter().any(|v| {
            path.strip_prefix('/') == Some(v.name.as_str()) && !v.shelf && v.state == FILES_VOLUME_READY && matches!(v.system, FILES_FAT32 | FILES_EXFAT)
        }) {
            menu.add(Pick::CheckDisk(path.into()), "search", self.words.say("check.disk"), "");
        }
    }

    /// Меню правой кнопки и клавиши Menu. Оно одно на всю панель и идёт от общего к частному (решение пользователя 27.12.2026).
    /// Сверху — папка или диск, где мы стоим: под тем же именем, что в строке пути («Карта Evo»), со своим значком, и то, что
    /// делают с самой папкой: обновить, новая папка, вставить, отметить. Ниже — раздел файла: его имя, его значок и всё, что с ним
    /// сейчас можно сделать. Нажали на строку — курсор встаёт на неё; нажали мимо имён — раздел о том, на чём курсор уже стоит
    /// (или об отмеченном).
    fn menu(&mut self, at: Option<(i32, i32)>) {
        if self.dialog.is_some() {
            return;
        }
        self.over = at.or(self.over);
        match self.zone() {
            // Диск в боковой панели или в строке пути. Файл под курсором в самой панели к нему может не относиться.
            Some((_, Act::Go(number, path))) if at.is_some() && path != "/" && parent(&path) == "/" => {
                let mut menu = Menu::new(icon_name(places::disk_icon(&path)), &self.shown_path(&path));
                menu.add(Pick::Go(number, path.clone()), "folder", self.words.say("open"), "");
                self.check_disk(&mut menu, &path);
                if let Ok(shown) = menu.show(self.window, at, (0, 0), &self.choice) {
                    self.offered = shown;
                }
                return;
            }
            Some((_, Act::Row(number, place))) if at.is_some() => {
                self.active = number;
                let panel = &mut self.panels[number];
                if panel.marks.get(place) != Some(&true) {
                    panel.unmark();
                    panel.cursor = place;
                }
            }
            _ => {
                if let Some((x, _)) = at {
                    self.active = self.panel_at(x);
                }
            }
        }
        let words = &self.words;
        let panel = &self.panels[self.active];
        let can = self.possible();
        // Раздел папки. `None` в списке — не пункт, а заголовок раздела файла.
        let mut ops: Vec<Option<Op>> = vec![Some(Op::Refresh)];
        if !panel.root() {
            ops.push(Some(Op::Find));
        }
        // Две панели — коммандер: «Копировать» и «Переместить» кладут в другую панель (F5, F6), буфера обмена в меню нет. Одна
        // панель — проводник: «Копировать», «Вырезать», «Вставить сюда» (Ctrl+C, Ctrl+X, Ctrl+V). Сами клавиши работают в обоих
        // видах; разница только в том, что предлагает меню (решение пользователя 27.12.2026).
        let shown = |op: &Op| !(self.two && matches!(op, Op::Copy | Op::Cut | Op::Paste | Op::PasteLink));
        // «Распаковать в папку…» — о самом архиве, когда мы в нём стоим, и о файле под курсором, когда не в нём.
        let whole = |op: &Op| matches!(op, Op::New | Op::Paste | Op::PasteLink | Op::Get) || *op == Op::UnpackTo && panel.archive.is_some();
        ops.extend([Op::New, Op::Paste, Op::PasteLink, Op::Get, Op::UnpackTo].into_iter().filter(|op| whole(op) && can.contains(op) && shown(op)).map(Some));
        if NET.busy() {
            ops.push(Some(Op::Leave));
        }
        if !panel.root() && !panel.items.is_empty() {
            ops.push(Some(Op::Marks));
        }
        // Раздел файла: всё остальное, что сейчас можно, в том же порядке, что и везде.
        let file: Vec<Op> = can.iter().copied().filter(|op| !whole(op) && shown(op)).collect();
        let chosen = panel.chosen();
        let (file_icon, file_title) = match chosen.as_slice() {
            [one] => (icon_name(one.icon()), one.title(words)),
            _ => ("tick", view::title_of(&chosen, words)),
        };
        if !file.is_empty() {
            ops.push(None);
            ops.extend(file.into_iter().map(Some));
        }
        let mut menu: Menu<Pick> = Menu::new("", "");
        for op in &ops {
            let Some(op) = op else {
                menu.head(file_icon, &file_title);
                continue;
            };
            // Клавиши, которыми то же делается без меню: оболочка напишет их в пункте справа.
            let keys = match op {
                Op::Refresh => "Ctrl+R",
                Op::New => "F7",
                Op::Paste => "Ctrl+V",
                Op::Find if self.two => "Alt+F7",
                Op::Find => "Ctrl+F",
                Op::Reveal => "Ctrl+Enter",
                Op::PasteLink => "Ctrl+Shift+V",
                Op::LinkOver => "Shift+F5",
                Op::Open => "Enter, F3",
                Op::Wall => "F9",
                Op::Rename => "F2",
                Op::Copy => "Ctrl+C",
                Op::Cut => "Ctrl+X",
                Op::CopyOver => "F5",
                Op::MoveOver => "F6",
                Op::UnpackTo => "Alt+F9",
                Op::Pack => "Alt+F5",
                Op::Delete => "Del, F8",
                _ => "",
            };
            let (icon, key) = match op {
                Op::Open if self.program_here().is_some() => ("play", "start"),
                Op::Open => ("folder", "open"),
                Op::With => ("apps", "with"),
                Op::Desktop => ("view", "desktop"),
                Op::Wall => ("picture", "wall"),
                Op::Shelf => ("apps", "shelf"),
                Op::Category => ("tune", "category"),
                Op::Check => ("tick", "check"),
                Op::Rename => ("rename", "rename"),
                Op::Copy => ("copy", "copy"),
                Op::Cut => ("move", "cut"),
                Op::Paste => ("copy", "paste"),
                Op::Find => ("search", "find"),
                Op::Reveal if !panel.shelf() && chosen.first().is_some_and(|item| item.info.link) => ("folder", "locate"),
                Op::Reveal => ("folder", "reveal"),
                Op::PasteLink => ("share", "paste.link"),
                Op::Get => ("arrive", "get"),
                Op::Leave => ("close", "get.stop"),
                Op::LinkOver => ("share", "link.over"),
                Op::CopyOver => ("copy", "copy.over"),
                Op::MoveOver => ("move", "move.over"),
                Op::Unpack => ("extract", "unpack"),
                Op::UnpackTo => ("extract", "unpack.to"),
                Op::Pack => ("archive", "pack"),
                Op::New => ("folderplus", "new"),
                Op::Delete => ("trash", "delete"),
                Op::Marks => ("tick", "marks"),
                _ => ("restart", "refresh"),
            };
            if *op == Op::Rename {
                menu.apart();
            }
            match op {
                Op::Delete => menu.danger(Pick::Op(*op), icon, words.say(key), keys),
                _ => menu.add(Pick::Op(*op), icon, words.say(key), keys),
            };
            match (*op, chosen.as_slice()) {
                (Op::Open, [item]) if item.volume => self.check_disk(&mut menu, &item.path),
                (Op::Refresh, _) => self.check_disk(&mut menu, &panel.path),
                _ => {}
            }
        }
        // Заголовок — где мы: «Диски», диск под своим именем и со своим значком или папка.
        let parts = self.path_parts(&panel.path);
        let (icon, title) = match parts.as_slice() {
            [] => ("computer", String::from(words.say("disks"))),
            [(title, path)] => (icon_name(places::disk_icon(path)), title.clone()),
            [.., (title, path)] => (if panel.archive.as_ref() == Some(path) { "archive" } else { "folder" }, title.clone()),
        };
        // Клавишей — у строки с курсором.
        let list = self.list(self.active);
        let spot = (list.x + 60, list.y + (panel.cursor.saturating_sub(panel.top) as i32 + 1) * ROW);
        menu.icon(icon).title(&title);
        if let Ok(shown) = menu.show(self.window, at, spot, &self.choice) {
            self.offered = shown;
        }
        self.dirty = true;
    }
    /// Вложенное меню «Отметить…». Оболочка ставит его на место прежнего, если ответить сразу после выбранного пункта.
    fn marks_menu(&mut self) {
        let words = &self.words;
        let mut menu = Menu::new("tick", words.say("mark.title"));
        menu.add(Pick::Op(Op::All), "tick", words.say("mark.all"), "Ctrl+A");
        menu.add(Pick::Op(Op::Unmark), "close", words.say("mark.none"), "Esc");
        menu.add(Pick::Op(Op::Mask), "filter", words.say("mark.mask"), "");
        if let Ok(shown) = menu.show(self.window, None, (0, 0), &self.choice) {
            self.offered = shown;
        }
    }
    /// Список под полем вопроса о категории.
    fn list_of(&mut self, act: Act) {
        let Some(dialog @ Dialog::Category(chosen)) = &self.dialog else { return };
        let words = &self.words;
        let mut list: Menu<Pick> = Menu::new("", "");
        if act == Act::Theme {
            for (theme, icon, _) in category::THEMES {
                list.add(Pick::Theme(theme.into()), icon, &category::theme_name(words, theme), "").now(theme == chosen.theme);
            }
        } else {
            for genre in [String::new()].into_iter().chain(chosen.genres()) {
                list.add(Pick::Genre(genre.clone()), "", &category::genre_name(words, &genre), "").now(genre == chosen.genre);
            }
        }
        let field = view::category_field(self.dialog_place(dialog), act == Act::Genre);
        if let Ok(shown) = list.under(self.window, field, &self.choice) {
            self.offered = shown;
        }
    }
    fn chosen(&mut self, event: Event) {
        let Some(pick) = self.offered.chosen(&event) else { return };
        self.dirty = true;
        match (pick, &mut self.dialog) {
            (Pick::Op(op), None) => self.act(Act::Do(op)),
            (Pick::Go(number, path), None) => self.act(Act::Go(number, path)),
            (Pick::CheckDisk(path), None) => DISKS.give(Job::CheckDisk(path)),
            (Pick::Theme(theme), Some(Dialog::Category(chosen))) if chosen.theme != theme => (chosen.theme, chosen.genre) = (theme, String::new()), // жанры у каждой категории свои
            (Pick::Genre(genre), Some(Dialog::Category(chosen))) => chosen.genre = genre,
            _ => {}
        }
    }

    // ---- Сделанное на дисках ----

    /// Загрузка кончилась. Папку, куда лёг файл, перечитываем; из чужой человека не уводим.
    /// На каком файле стоит курсор.
    fn under(&self) -> Option<String> {
        let panel = &self.panels[self.active];
        panel.items.get(panel.cursor).map(|item| item.path.clone())
    }
    fn fetched(&mut self, result: core::result::Result<String, (&'static str, String)>) {
        self.dirty = true;
        match result {
            Ok(path) => {
                // Курсор — на скачанное: в длинном списке его иначе не найти. Но если человек уже занят другим файлом — остаёмся с ним.
                let waited = self.stood == self.under() && self.panels[self.active].marked().next().is_none();
                for panel in self.panels.iter_mut().filter(|panel| panel.known && panel.found.is_none() && panel.path == parent(&path)) {
                    panel.again(waited.then(|| name_of(&path).into()));
                }
            }
            Err(("", _)) => {} // остановил сам человек
            Err(trouble) => self.unsaid = Some(trouble),
        }
    }
    fn done(&mut self, done: Done) {
        // Диски те же — перерисовывать нечего.
        self.dirty |= !matches!(&done, Done::Volumes(volumes) if places::same(volumes, &self.volumes));
        match done {
            Done::Category(known) if self.dialog.is_none() => self.dialog = Some(Dialog::Category(known)),
            Done::Category(_) => {}
            Done::Failed(key, name) => self.dialog = Some(Dialog::Message(key, name)),
            Done::Found { panel, turn, items, over, short } => self.panels[panel].found_more(turn, items, over, short),
            Done::Listed(listed) if listed.quiet => {
                if !self.panels[listed.panel].checked(&listed) {
                    return;
                }
                if listed.items.is_err() {
                    // Папки больше нет или диск не читается: спросим как обычно, вслух. Но не поверх вопроса, на который сейчас отвечают.
                    if self.dialog.is_none() {
                        self.panels[listed.panel].again(None);
                    }
                    return;
                }
                let at = |it: &Explorer| it.click.and_then(|(panel, place)| it.panels[panel].items.get(place)).map(|item| item.path.clone());
                let before = at(self);
                self.panels[listed.panel].take(listed);
                // Между двумя щелчками на то же место встал другой файл: открыть его вместо первого нельзя.
                if at(self) != before {
                    self.click = None;
                }
            }
            Done::Listed(mut listed) => {
                self.learn_zone();
                if !listed.archives.is_empty() {
                    self.archives = listed.archives.clone();
                }
                if listed.turn != self.panels[listed.panel].turn {
                    return; // человек уже ищет или ушёл дальше
                }
                if let Err((key, busy)) = &mut listed.items {
                    // Папки нет: остаёмся, где были, а если не были нигде — к дискам.
                    let message = match busy.take() {
                        Some(text) => Dialog::DiskBusy(text),
                        None => Dialog::Message(*key, self.shown_name(&listed.path)),
                    };
                    let panel = &mut self.panels[listed.panel];
                    let lost = !panel.known || listed.path == panel.path;
                    panel.take(listed);
                    if lost {
                        panel.go("/");
                    }
                    self.dialog = Some(message);
                } else {
                    self.panels[listed.panel].take(listed);
                }
            }
            Done::Volumes(volumes) => {
                if places::same(&volumes, &self.volumes) {
                    return;
                }
                let first = self.volumes.is_empty();
                let before = core::mem::replace(&mut self.volumes, volumes);
                // Карту сменили так быстро, что пустого места мы не увидели: показанные файлы — ещё от прежней.
                let find = |all: &[Volume], path: &str| all.iter().find(|volume| path[1..].split('/').next() == Some(&volume.name)).cloned();
                let other = [0, 1].map(|number| {
                    let path = &self.panels[number].path;
                    // Метку и защиту от записи можно сменить и у той же карты, а размер и файловая система у неё прежние.
                    let about = |volume: &Volume| (volume.state == FILES_VOLUME_READY).then_some((volume.system, volume.kbytes));
                    let [old, new] = [&before, &self.volumes].map(|all| find(all, path).and_then(|volume| about(&volume)));
                    old.is_some() && new.is_some() && old != new
                });
                let here =
                    |path: &str| self.volumes.iter().any(|volume| path[1..].split('/').next() == Some(&volume.name) && volume.state != FILES_VOLUME_EMPTY);
                let gone = [0, 1].map(|number| !self.panels[number].root() && !here(&self.panels[number].path));
                for ((panel, gone), other) in self.panels.iter_mut().zip(gone).zip(other) {
                    if gone || other {
                        panel.go("/"); // диск вынули
                    } else if panel.root() && !first && panel.known {
                        panel.again(None);
                    }
                }
            }
            Done::Exists(copy, same) => self.dialog = Some(Dialog::Exists(copy, same)),
            Done::Progress(now, bytes, all) => {
                if let Some(Dialog::Busy { name, done, total, .. }) = &mut self.dialog {
                    (*name, *done, *total) = (now, bytes, all);
                }
            }
            Done::Finished(result) => {
                self.dialog = None;
                // Не вышло или остановили — переехало не всё, и вставить остальное ещё можно.
                if core::mem::take(&mut self.moving) && result.is_ok() && !work::STOP.load(Ordering::Acquire) {
                    self.kept = None;
                    let _ = os::clipboard::clear();
                }
                let mut select = None;
                match result {
                    Ok(name) => select = name,
                    Err((key, name)) => self.dialog = Some(Dialog::Message(key, name)),
                }
                for number in 0..2 {
                    if self.panels[number].known && !self.panels[number].root() {
                        self.panels[number].again(if number == self.active { select.clone() } else { None });
                    }
                }
            }
        }
    }
}
