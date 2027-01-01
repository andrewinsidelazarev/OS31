//! «Просмотр»: картинки и тексты. Только смотреть, править нельзя.
//!
//! ЧТО ГДЕ. `work.rs` — чтение файла в своём потоке. `doc.rs` — текст: строки, ряды, поиск. `view.rs` — как всё выглядит
//! (размеры и краски дал дизайнер: `design/DESIGN.md`, «Просмотр»). Здесь — окно, клавиши, мышь и что в ответ на них делать.
//!
//! ФОРМАТОВ ПРОГРАММА НЕ ЗНАЕТ. Что это за файл, решает служба `formats`; картинку готовыми точками и текст в UTF-8 отдают
//! её интерфейсы `picture` и `text`, а разбирают файлы модули форматов (`abi/formats.h`). Появится новый формат — «Просмотр»
//! откроет его без единой правки.
//!
//! ОДНО ОКНО. Программу запускает оболочка и передаёт путь файла параметром запуска. Пока программа работает, следующий файл
//! оболочка присылает ей же (`SHELL_FILES`): он появляется в том же окне. Окно закрыли — программа кончается, память
//! возвращается ОС.
//!
//! Настройки: `viewer.wrap` — `no`: длинные строки не переносить; `viewer.large` — `yes`: крупные буквы.
#![no_std]
use core::time::Duration;
use doc::{Doc, Hit};
use os::{
    Error, Message, Port, Result,
    abi::*,
    alloc::{collections::BTreeMap, format, string::String, vec, vec::Vec},
    menu::{Menu, Shown},
    picture::Picture,
    screen::*,
    settings::{News, Settings},
    shell::Shell,
    ui::Line,
    words::{Language, Words},
};
use view::Drawn;
use work::{Done, Job, Stamp, WORK, name, parent};

mod doc;
mod view;
mod work;

os::program!(main);

static LANGUAGES: [Language; 3] = [
    Language { mark: "en", name: "English", words: include_str!("../words/en.txt") },
    Language { mark: "ru", name: "Русский", words: include_str!("../words/ru.txt") },
    Language { mark: "it", name: "Italiano", words: include_str!("../words/it.txt") },
];
/// Кодировки в том порядке, в каком они стоят в списке.
pub const CODES: [(u32, &str); 4] = [(TEXT_UTF8, "UTF-8"), (TEXT_CP1251, "CP1251"), (TEXT_CP866, "CP866"), (TEXT_KOI8R, "KOI8-R")];
/// Столько полоса управления видна поверх картинки на весь экран, если мышь не трогать.
const BAR_STAYS: u64 = 2_500_000;
/// «Читаем файл…» показываем, только если чтение затянулось.
const WAIT: u64 = 500_000;
/// Клавиша F11: в списке клавиш ОС названы только F1 и F12, остальные идут между ними подряд.
const F11: u32 = INPUT_KEY_F1 + 10;
const F9: u32 = INPUT_KEY_F1 + 8;

/// На что можно нажать.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Act {
    Prev,
    Next,
    Full,
    Wall,
    Wrap,
    Large,
    /// Открыть список кодировок; выбрать кодировку.
    Codes,
    Code(u32),
    Find,
    FindBack,
    FindNext,
    FindClose,
    /// Поле поиска.
    Field,
    Retry,
    /// Дорожка прокрутки текста.
    Track,
    /// Сама картинка: двойной щелчок — на весь экран.
    Picture,
}
/// Столько последних картинок остаются в памяти: вернуться к ним можно, не читая диск снова.
const KEPT: usize = 3;
/// Но держим их, пока есть место под следующую: столько наша доля памяти должна ещё позволить, байтов. Картинка во весь экран —
/// 1,8 МБ. Сколько оставить другим программам, решает ядро: в долю это уже не входит.
const SPARE: usize = 2 << 20;
pub enum Content {
    /// Файл ещё читается, показывать пока нечего.
    Nothing,
    /// Картинка, как её прочитали: не больше экрана. Под окно её уменьшает `view::ground`, когда рисует.
    Picture(Picture),
    Text(Doc),
    Empty,
    Failed(Error),
}
/// Поиск в тексте.
pub struct Find {
    pub line: Line,
    pub hits: Vec<Hit>,
    /// Какое из найденного сейчас выбрано.
    pub now: usize,
    /// Курсор стоит в поле.
    pub typing: bool,
}
/// Ширины знаков шрифта. Экран меряет текст вызовом, а раскладка большого текста спросила бы его миллионы раз: поэтому
/// ширину каждого знака спрашиваем один раз и помним.
#[derive(Default)]
pub struct Widths(BTreeMap<(u32, char), i32>);
impl Widths {
    pub fn of(&mut self, screen: &Screen, font: u32, sign: char) -> i32 {
        *self.0.entry((font, sign)).or_insert_with(|| {
            let mut room = [0; 4];
            screen.width(font, sign.encode_utf8(&mut room))
        })
    }
    pub fn text(&mut self, screen: &Screen, font: u32, text: &str) -> i32 {
        text.chars().map(|sign| self.of(screen, font, sign)).sum()
    }
}

pub struct Viewer {
    pub screen: Screen,
    settings: Settings,
    port: Port,
    pub look: &'static Look,
    pub words: Words,
    pub state: Option<State>,
    /// Номер окна; 0 — его нет.
    pub window: u32,
    pub size: (i32, i32),
    /// Окно — на весь экран.
    pub full: bool,
    pub path: String,
    /// Который раз просим файл: ответ на прежнюю просьбу не нужен.
    order: u32,
    /// В какой кодировке просили текст.
    encoding: u32,
    /// С какого времени ждём файл.
    pub loading: Option<u64>,
    /// Сколько файла уже прочитано, в процентах; второе — прочитан весь, и картинку разбирают. `None` — неизвестно: файл ещё открывают или это текст.
    pub coming: Option<(u32, bool)>,
    pub content: Content,
    /// Картинки папки, где лежит файл, по порядку: по ним листают. Имя и вес файла.
    pub folder: Vec<(String, u64)>,
    /// Недавно показанные картинки: путь и точки.
    kept: Vec<(String, Stamp, Picture)>,
    /// Вес и время файла, из которого прочитана нынешняя картинка.
    stamp: Stamp,
    pub wrap: bool,
    pub large: bool,
    /// Верхний видимый ряд текста и сдвиг вправо, когда перенос выключен.
    pub top: usize,
    pub left: i32,
    pub widths: core::cell::RefCell<Widths>,
    pub find: Option<Find>,
    /// Открыт список кодировок.
    pub codes: bool,
    /// Меню или список на экране и порт, куда оболочка скажет, что выбрали.
    menu: Shown<Act>,
    choice: Port,
    pub over: Option<(i32, i32)>,
    held: Option<Act>,
    /// Кнопка, выбранная клавишей Tab.
    pub focus: Option<Act>,
    /// Тащат бегунок прокрутки: на сколько точек ниже его верха взялись.
    drag: Option<i32>,
    hand: bool,
    hints: bool,
    hinted: Option<(&'static str, &'static str)>,
    /// До какого времени видна полоса поверх картинки на весь экран.
    pub bar_until: u64,
    bar_shown: bool,
    drawn: Vec<Drawn>,
    /// Содержимое окна надо нарисовать заново целиком: новый файл, новое окно.
    repaint: bool,
    dirty: bool,
    finished: bool,
    /// До какого времени ждать первый файл, если программу запустили без него.
    idle_until: u64,
}

fn main() -> Result {
    let settings = Settings::open()?;
    let news = News::new(&settings, &["shell.language", "shell.hints", "viewer."])?;
    let screen = Screen::open()?;
    let port = Port::new()?;
    let view = Port::new()?;
    screen.watch(&view)?;
    WORK.start(work::work)?;
    // Оболочка будет присылать сюда следующие файлы: окно у программы одно.
    let files = Port::new()?;
    let shell = Shell::open().ok();
    let subscribed = shell.as_ref().is_some_and(|shell| shell.files(&files).is_ok());
    let mut it = Viewer {
        state: screen.state().ok(),
        screen,
        settings,
        port,
        look: &DARK,
        words: Words::new(&LANGUAGES),
        window: 0,
        size: (0, 0),
        full: false,
        path: String::new(),
        order: 0,
        encoding: TEXT_AUTO,
        loading: None,
        coming: None,
        content: Content::Nothing,
        folder: Vec::new(),
        kept: Vec::new(),
        stamp: (0, 0),
        wrap: true,
        large: false,
        top: 0,
        left: 0,
        widths: Default::default(),
        find: None,
        codes: false,
        menu: Shown::default(),
        choice: Port::new()?,
        over: None,
        held: None,
        focus: None,
        drag: None,
        hand: false,
        hints: true,
        hinted: None,
        bar_until: 0,
        bar_shown: false,
        drawn: Vec::new(),
        repaint: true,
        dirty: true,
        finished: false,
        idle_until: os::clock_us() + 10_000_000,
    };
    it.choose();
    // Файл, с которым нас запустили.
    let first = os::arguments().ok().and_then(|path| String::from_utf8(path).ok()).filter(|path| path.starts_with('/'));
    match first {
        Some(path) => it.open(&path, TEXT_AUTO),
        None if !subscribed => return Ok(()), // открывать нечего и ждать неоткуда
        None => it.front(),
    }
    let mut buffer = vec![0; 1024];
    while !it.finished {
        let mut wait = WORK.pause(Duration::from_millis(if it.loading.is_some() || it.full { 200 } else { 1000 }));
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
                Message::Event(event) if from == it.choice.id() => it.chosen(&event),
                Message::Event(event) if from == it.port.id() || from == view.id() => {
                    if let Some(input) = Input::of(event) {
                        it.input(input);
                    }
                }
                // Оболочка говорит: есть ещё файл. Забираем все, показываем последний.
                Message::Event(_) if from == files.id() => {
                    let mut last = None;
                    while let Some(path) = shell.as_ref().and_then(|shell| shell.take().ok()) {
                        last = Some(path);
                    }
                    match last {
                        Some(path) if path.is_empty() => it.front(), // пустой путь — «Просмотр» просто выбрали в списке программ
                        Some(path) => it.open(&path, TEXT_AUTO),
                        None => {}
                    }
                }
                // Оболочка перезапустилась: подписываемся заново.
                Message::Gone(_) if from == files.id() => {
                    let _ = shell.as_ref().map(|shell| shell.files(&files));
                }
                Message::Gone(_) if from == view.id() => it.finished = true,
                _ => {}
            }
        }
        for done in WORK.take() {
            it.done(done);
        }
        it.tick();
        it.render();
    }
    Ok(())
}

impl Viewer {
    // ---- Окно ----

    fn choose(&mut self) {
        let look = self.screen.look();
        let changed = self.words.choose(&self.settings) || look.light != self.look.light;
        if self.window != 0 {
            let _ = self.screen.title(self.window, self.words.say("title")); // язык мог смениться
        }
        self.look = look;
        let yes = |key: &str, usual: bool| self.settings.get(key).map_or(usual, |value| value == "yes");
        let (wrap, large) = (yes("viewer.wrap", true), yes("viewer.large", false));
        self.hints = yes("shell.hints", true);
        if (wrap, large) != (self.wrap, self.large) {
            (self.wrap, self.large) = (wrap, large);
            self.relayout();
        }
        self.repaint |= changed;
        self.dirty = true;
    }
    /// Какому окну сейчас хватит места: размеры дизайнера для трёх масштабов экрана, но не больше свободного места.
    fn wanted(&self) -> (i32, i32) {
        let wide = self.state.map_or(1280, |state| state.width);
        let (width, height) = if wide >= 1280 {
            (1120, 600)
        } else if wide >= 1216 {
            (1056, 564)
        } else {
            (992, 528)
        };
        let room = self.screen.room().unwrap_or(Rect::new(0, 0, wide, 720));
        (width.min(room.w - SCREEN_FRAME_WIDTH as i32).max(view::MIN.0), height.min(room.h - SCREEN_FRAME_HEIGHT as i32).max(view::MIN.1))
    }
    /// Открыть окно заново: в рамке или на весь экран.
    fn window(&mut self) -> Result {
        if self.window != 0 {
            let _ = self.screen.close(self.window);
            self.window = 0;
        }
        let title = format!("app_viewer\t{}", self.words.say("title"));
        if self.full {
            self.window = self.screen.full_with_menus(&title, &self.port)?;
            self.size = self.state.map_or((1280, 720), |state| (state.width, state.height));
        } else {
            self.size = self.wanted();
            self.window = self.screen.window_with(self.size.0, self.size.1, &title, SCREEN_MENUS, &self.port)?;
        }
        self.drawn.clear();
        (self.repaint, self.dirty, self.bar_shown) = (true, true, false);
        self.bar_until = os::clock_us() + BAR_STAYS;
        Ok(())
    }
    /// Нынешнюю картинку — в память недавних: к ней могут вернуться.
    fn keep(&mut self) {
        if let Content::Picture(picture) = core::mem::replace(&mut self.content, Content::Nothing) {
            self.kept.retain(|(path, ..)| *path != self.path);
            self.kept.push((self.path.clone(), self.stamp, picture));
        }
        // Хранить их — удобство, а не необходимость: стало тесно — самые давние уходят.
        let tight = || os::memory().is_ok_and(|memory| ((memory.pages_free * memory.page_size) as usize) < SPARE);
        while self.kept.len() > KEPT || (!self.kept.is_empty() && tight()) {
            self.kept.remove(0);
        }
    }
    /// Попросить нынешний файл прочитать. `known` — картинка из него уже на экране: читать, только если файл с тех пор заменили.
    fn ask(&mut self, known: Option<Stamp>) {
        // Картинку просим в размер всего экрана, а не окна: тогда для полного экрана её не придётся читать второй раз.
        // Меньше — только когда отпустить уже нечего: недавние картинки уступают место первыми.
        let less = self.kept.is_empty();
        WORK.give(Job::Open { order: self.order, path: self.path.clone(), encoding: self.encoding, room: self.most(), under: self.look.bg, less, known });
    }
    /// Больше этого картинка не нужна: весь экран.
    fn most(&self) -> (i32, i32) {
        self.state.map_or((1280, 720), |state| (state.width, state.height))
    }
    /// Картинка мельче, чем могла бы быть: когда её читали, памяти было мало.
    fn less(&self) -> bool {
        let Content::Picture(picture) = &self.content else { return false };
        let ((width, height), (wide, high)) = (picture.source, self.most());
        // Одна точка — это округление.
        width.max(height) > 0 && picture.width + 1 < width.min(wide) && picture.height + 1 < height.min(high)
    }
    /// Нас выбрали в списке программ, а файла не дали: окно — с подсказкой, как сюда попадают файлы. Открыто — выйдет вперёд.
    fn front(&mut self) {
        if self.window == 0 && self.window().is_err() {
            self.finished = true; // экрана нет: показывать негде
            return;
        }
        let _ = self.screen.raise(self.window);
    }
    /// Показать файл. `encoding` — для текста: `TEXT_AUTO` — определить самим.
    pub fn open(&mut self, path: &str, encoding: u32) {
        let folder = parent(path) != parent(&self.path) || self.path.is_empty() || self.folder.is_empty();
        if path != self.path {
            self.keep();
        }
        self.path = path.into();
        if self.window == 0 && self.window().is_err() {
            self.finished = true; // экрана нет: показывать негде
            return;
        }
        let _ = self.screen.raise(self.window);
        self.order += 1;
        self.encoding = encoding;
        (self.loading, self.coming) = (Some(os::clock_us()), None);
        (self.find, self.codes, self.focus, self.top, self.left) = (None, false, None, 0, 0);
        // Недавнюю картинку показываем сразу, из памяти.
        if let Some(at) = self.kept.iter().position(|(kept, ..)| kept == path) {
            let (_, stamp, picture) = self.kept.remove(at);
            (self.content, self.stamp) = (Content::Picture(picture), stamp);
            self.loading = None;
            (self.repaint, self.dirty) = (true, true);
            self.ask(Some(stamp));
        } else {
            self.ask(None);
        }
        if folder {
            self.folder.clear();
            WORK.give(Job::Folder { order: self.order, path: path.into() });
        }
        self.dirty = true;
    }
    fn done(&mut self, done: Done) {
        let fresh = match done {
            Done::Folder { order, names } => {
                // Список просили для папки нынешнего файла? Пока он читался, могли открыть файл из другой папки.
                if order == self.order {
                    self.folder = names;
                    self.dirty = true;
                }
                return;
            }
            Done::Picture { order, .. } | Done::Text { order, .. } | Done::Failed { order, .. } if order != self.order => return, // опоздавший ответ
            // Не хватило памяти, а у нас лежат недавние картинки: отпускаем их и пробуем ещё раз.
            Done::Failed { why: Error::NO_MEMORY | Error::TOO_BIG, .. } if !self.kept.is_empty() => {
                self.kept.clear();
                return self.ask(None);
            }
            // Просили ту же картинку покрупнее, и не вышло: остаётся та, что на экране.
            Done::Failed { .. } if self.loading.is_none() && matches!(self.content, Content::Picture(_)) => return,
            Done::Picture { picture, stamp, .. } => {
                self.stamp = stamp;
                Content::Picture(picture)
            }
            Done::Text { text, .. } if text.text.is_empty() => Content::Empty,
            Done::Text { text, .. } => Content::Text(Doc::new(&text.text, text.encoding, text.more)),
            Done::Failed { why, .. } => Content::Failed(why),
        };
        self.content = fresh;
        self.loading = None;
        self.relayout();
        self.search(); // текст другой, пусть и того же файла: прежние совпадения стоят не на тех местах
        (self.repaint, self.dirty) = (true, true);
    }
    /// Разложить текст по рядам заново: сменилась ширина, буквы или перенос. То, что читали, остаётся на экране.
    fn relayout(&mut self) {
        let (font, wrap) = (self.font(), self.wrap);
        let lines = if let Content::Text(doc) = &self.content { doc.lines.len() } else { return };
        let room = self.text_area(lines);
        let Content::Text(doc) = &mut self.content else { return };
        let was = doc.rows.get(self.top).map(|row| (row.line, row.from));
        let (screen, widths) = (&self.screen, &self.widths);
        doc.layout(&mut |sign| widths.borrow_mut().of(screen, font, sign), wrap.then_some(room.w));
        self.top = was.map_or(0, |(line, from)| doc.row_of(line, from));
        if wrap {
            self.left = 0;
        }
        self.scroll(0);
        self.dirty = true;
    }
    /// Сдвинуть текст на столько рядов. Заодно не даёт уехать за край.
    fn scroll(&mut self, rows: i32) {
        let Content::Text(doc) = &self.content else { return };
        let (all, widest) = (doc.rows.len(), doc.widest);
        let last = all.saturating_sub(self.rows_fit(widest).max(1)) as i32;
        let room = self.text_area(doc.lines.len());
        self.top = (self.top as i32).saturating_add(rows).clamp(0, last) as usize;
        self.left = self.left.clamp(0, (widest - room.w).max(0));
        self.dirty = true;
    }

    // ---- Что делать ----

    /// Соседняя картинка папки: `step` — +1 или −1.
    fn turn(&mut self, step: i32) {
        let here = name(&self.path);
        let Some(at) = self.folder.iter().position(|(one, _)| one == here) else { return };
        let Some((next, _)) = at.checked_add_signed(step as isize).and_then(|at| self.folder.get(at)) else { return };
        let above = parent(&self.path);
        let path = if above == "/" { format!("/{next}") } else { format!("{above}/{next}") };
        self.open(&path, TEXT_AUTO);
    }
    /// Найти заново то, что набрано в поле, и показать ближайшее совпадение.
    fn search(&mut self) {
        let (Content::Text(doc), Some(find)) = (&self.content, &mut self.find) else { return };
        find.hits = doc.find(&find.line.text);
        let top = doc.rows.get(self.top).map_or(0, |row| row.line);
        find.now = find.hits.iter().position(|hit| hit.line >= top).unwrap_or(0);
        self.show_hit();
    }
    /// Прокрутить так, чтобы выбранное совпадение было видно.
    fn show_hit(&mut self) {
        let (Content::Text(doc), Some(find)) = (&self.content, &self.find) else { return };
        let Some(hit) = find.hits.get(find.now).copied() else { return };
        let (row, page) = (doc.row_of(hit.line, hit.from), self.rows_fit(doc.widest).max(1));
        let room = self.text_area(doc.lines.len());
        let before = self.widths.borrow_mut().text(&self.screen, self.font(), &doc.lines[hit.line][..hit.from]);
        if row < self.top || row >= self.top + page {
            self.top = row.saturating_sub(page / 3);
        }
        if !self.wrap && (before < self.left || before > self.left + room.w - 80) {
            self.left = (before - room.w / 3).max(0);
        }
        self.scroll(0);
    }
    fn step_hit(&mut self, step: i32) {
        if let Some(find) = &mut self.find
            && !find.hits.is_empty()
        {
            // После последнего — снова первое, и наоборот.
            find.now = (find.now as i32 + step).rem_euclid(find.hits.len() as i32) as usize;
            self.show_hit();
        }
    }
    fn set(&mut self, key: &str, on: bool) {
        // Настройка вернётся к нам новостью, и окно перестроится: так же, как если бы её сменили в другом месте.
        let _ = self.settings.set(key, if on { "yes" } else { "no" });
    }
    pub fn act(&mut self, act: Act) {
        self.dirty = true;
        match act {
            Act::Prev => self.turn(-1),
            Act::Next => self.turn(1),
            Act::Full | Act::Picture => {
                // Из полного экрана выйти можно всегда, а войти — с картинкой или с текстом (у текста он тоже есть: решение пользователя
                // 27.12.2026). Файл ещё читается — тоже можно: F11 нажимают сразу, не дожидаясь картинки, и нажатие не должно пропасть.
                if self.full || matches!(self.content, Content::Picture(_) | Content::Text(_) | Content::Nothing) {
                    self.full = !self.full;
                    self.focus = None;
                    // Прежнее окно к этому времени уже закрыто. Новое не открылось — открываем прежнее снова: читали же.
                    if self.window().is_err() {
                        self.full = !self.full;
                        if self.window().is_err() {
                            self.finished = true;
                            return;
                        }
                    }
                    // Файл заново не читаем. Картинка под новое окно подгоняется при рисовании, текст раскладываем под новую
                    // ширину: то, что читали, остаётся на экране; поиск и выбранная кодировка — тоже.
                    self.relayout();
                    // Только если картинку пришлось взять мельче — памяти было мало, — на весь экран просим её снова. Пока
                    // она читается, на экране остаётся эта.
                    if self.full && self.less() {
                        self.ask(None);
                    }
                }
            }
            Act::Wall => {
                let _ = Shell::open().and_then(|shell| shell.wall(&self.path));
            }
            Act::Wrap => self.set("viewer.wrap", !self.wrap),
            Act::Large => self.set("viewer.large", !self.large),
            Act::Codes => {
                let Content::Text(doc) = &self.content else { return };
                let mut list = Menu::new("", "");
                for (code, name) in CODES {
                    list.add(Act::Code(code), "", name, "").now(code == doc.encoding);
                }
                let shown = list.under(self.window, self.codes_button(), &self.choice);
                self.codes = shown.is_ok();
                self.menu = shown.unwrap_or_default();
            }
            Act::Code(code) => {
                let query = self.find.take().map(|find| find.line);
                let path = self.path.clone();
                self.open(&path, code);
                // Поиск повторится, когда придёт текст в новой кодировке.
                self.find = query.map(|line| Find { line, hits: Vec::new(), now: 0, typing: false });
            }
            Act::Find | Act::Field => {
                if !matches!(self.content, Content::Text(_)) {
                    return;
                }
                match &mut self.find {
                    Some(find) => find.typing = true,
                    None => self.find = Some(Find { line: Line::default(), hits: Vec::new(), now: 0, typing: true }),
                }
                self.focus = None;
                self.repaint = true;
                self.scroll(0);
            }
            Act::FindNext => self.step_hit(1),
            Act::FindBack => self.step_hit(-1),
            Act::FindClose => {
                self.find = None;
                self.repaint = true;
                self.scroll(0);
            }
            Act::Retry => {
                let path = self.path.clone();
                self.open(&path, TEXT_AUTO);
            }
            Act::Track => {}
        }
    }

    // ---- Клавиши и мышь ----

    /// Меню правой кнопки: что можно сделать с тем, что на экране.
    fn items(&mut self, at: Option<(i32, i32)>) {
        let say = |key| self.words.say(key);
        let mut menu = Menu::new("picture", if self.path.is_empty() { say("title") } else { name(&self.path) });
        match &self.content {
            Content::Picture(_) => {
                if let Some(place) = self.folder.iter().position(|(one, _)| one == name(&self.path)) {
                    if place > 0 {
                        menu.add(Act::Prev, "prev", say("prev"), "←");
                    }
                    if place + 1 < self.folder.len() {
                        menu.add(Act::Next, "next", say("next"), "→");
                    }
                }
                menu.apart().add(Act::Wall, "desktop", say("wall"), "F9");
            }
            Content::Text(_) => {
                menu.icon("text").add(Act::Find, "search", say("find"), "Ctrl+F");
                menu.apart().add(Act::Wrap, "list", say("wrap"), "").now(self.wrap);
                menu.add(Act::Large, "text", say("large"), "").now(self.large);
            }
            Content::Failed(_) => drop(menu.add(Act::Retry, "restart", say("retry"), "Enter")),
            _ => {}
        }
        if matches!(self.content, Content::Picture(_) | Content::Text(_)) {
            menu.apart().add(Act::Full, if self.full { "window" } else { "fullscreen" }, say(if self.full { "window" } else { "full" }), "F11");
        }
        self.menu = menu.show(self.window, at, (self.size.0 / 3, self.size.1 / 3), &self.choice).unwrap_or_default();
    }
    fn chosen(&mut self, event: &os::Event) {
        self.dirty |= core::mem::take(&mut self.codes);
        if let Some(act) = self.menu.chosen(event) {
            self.act(act);
        }
    }
    fn input(&mut self, input: Input) {
        match input {
            Input::Close(_) => self.finished = true,
            Input::Changed => {
                // Экран стал другим (масштаб, тема) или поднят заново: окно открываем снова под новый размер.
                let state = self.screen.state().ok().filter(|state| state.ready);
                if state != self.state {
                    self.state = state;
                    self.kept.clear(); // сквозь прозрачные места тех картинок виден фон прежней темы
                    if state.is_some() && self.window().is_ok() && !self.path.is_empty() {
                        if self.loading.is_none() && matches!(self.content, Content::Text(_)) {
                            // Текст уже здесь: разложить его заново, а кодировка, поиск и место, где читали, остаются.
                            self.relayout();
                            self.repaint = true;
                        } else {
                            let path = self.path.clone();
                            self.open(&path, TEXT_AUTO);
                        }
                    }
                }
                self.choose();
            }
            Input::Left(_) => {
                (self.over, self.dirty) = (None, true);
            }
            Input::Items(_, at) => self.items(at),
            Input::Mouse(mouse) => self.mouse(mouse),
            Input::Key(key) if key.down => self.key(key),
            Input::Language => self.dirty = true, // поле ввода пишет язык справа
            _ => {}
        }
    }
    /// Что сейчас под указателем.
    fn zone(&self) -> Option<Act> {
        let (x, y) = self.over?;
        self.drawn.iter().rev().find_map(|drawn| drawn.zones.iter().rev().find(|zone| zone.at.has(x, y)).map(|zone| zone.act))
    }
    fn mouse(&mut self, mouse: Mouse) {
        self.over = Some((mouse.x, mouse.y));
        self.bar_until = os::clock_us() + BAR_STAYS;
        self.dirty = true;
        let zone = self.zone();
        if mouse.wheel != 0 {
            match self.content {
                // Колесо от себя — к предыдущей картинке, на себя — к следующей.
                Content::Picture(_) | Content::Failed(_) => self.turn(if mouse.wheel > 0 { -1 } else { 1 }),
                Content::Text(_) => self.scroll(-mouse.lines),
                _ => {}
            }
        }
        if let Some(grab) = self.drag {
            if mouse.down & 1 == 0 {
                self.drag = None;
            } else if let Some(top) = self.dragged(mouse.y - grab) {
                self.top = top;
                self.scroll(0);
            }
            return;
        }
        if mouse.pressed(1) {
            self.focus = None;
            self.held = zone;
            // Щелчок мимо поля поиска — убирает из него курсор.
            if let Some(find) = &mut self.find {
                // Кнопки «Дальше» и «Назад» курсор не забирают: за ними снова нажмут Enter.
                find.typing = zone == Some(Act::Field) || find.typing && matches!(zone, Some(Act::FindNext | Act::FindBack));
            }
            match zone {
                Some(Act::Field) => {
                    let at = self.drawn.iter().flat_map(|drawn| &drawn.zones).find(|zone| zone.act == Act::Field).map(|zone| zone.at);
                    if let (Some(at), Some(find)) = (at, &mut self.find) {
                        let place = view::find_field(at, find).place(&self.screen, mouse.x);
                        find.line.put(place);
                    }
                }
                Some(Act::Track) => match self.grip() {
                    // На бегунке — тащим его; мимо — листаем на страницу.
                    Some(grip) if grip.has(mouse.x, mouse.y) => self.drag = Some(mouse.y - grip.y),
                    Some(grip) => self.page(if mouse.y < grip.y { -1 } else { 1 }),
                    None => {}
                },
                Some(Act::Picture) if mouse.twice => self.act(Act::Full),
                _ => {}
            }
        }
        if mouse.released(1)
            && let Some(act) = self.held.take().filter(|held| zone == Some(*held) && !matches!(held, Act::Track | Act::Picture))
        {
            self.act(act);
        }
    }
    fn page(&mut self, step: i32) {
        let Content::Text(doc) = &self.content else { return self.turn(step) }; // у картинок страница — это соседняя картинка
        let rows = self.rows_fit(doc.widest).max(1) as i32;
        self.scroll(step * rows);
    }
    fn key(&mut self, key: Key) {
        self.dirty = true;
        self.bar_until = os::clock_us() + BAR_STAYS;
        // Ctrl+F — поиск, откуда бы ни нажали. Буква берётся по знаку: при русской раскладке служба ввода даёт командам с Ctrl
        // латинский знак.
        if key.ctrl && key.sign.is_some_and(|sign| sign.eq_ignore_ascii_case(&'f')) {
            return self.act(Act::Find);
        }
        if let Some(find) = self.find.as_mut().filter(|find| find.typing) {
            match key.code {
                INPUT_KEY_ESC => return self.act(Act::FindClose),
                INPUT_KEY_ENTER | INPUT_KEY_PAD_ENTER => return self.step_hit(if key.shift { -1 } else { 1 }),
                INPUT_KEY_TAB | INPUT_KEY_UP | INPUT_KEY_DOWN | INPUT_KEY_PAGE_UP | INPUT_KEY_PAGE_DOWN => {}
                _ => {
                    let before = find.line.text.clone();
                    if find.line.key(&key) {
                        if find.line.text != before {
                            self.search();
                        }
                        return;
                    }
                }
            }
        }
        match key.code {
            INPUT_KEY_TAB => self.tab(if key.shift { -1 } else { 1 }),
            INPUT_KEY_ENTER | INPUT_KEY_PAD_ENTER | INPUT_KEY_SPACE if self.focus.is_some() => {
                if let Some(act) = self.focus {
                    self.act(act);
                }
            }
            INPUT_KEY_ENTER | INPUT_KEY_PAD_ENTER if matches!(self.content, Content::Failed(_)) => self.act(Act::Retry),
            // Поиск открыт, но курсор уже не в его поле: Enter всё равно листает найденное, как и сказано внизу окна.
            INPUT_KEY_ENTER | INPUT_KEY_PAD_ENTER if self.find.is_some() => self.step_hit(if key.shift { -1 } else { 1 }),
            // Esc закрывает по одному: выбор клавишами, поиск, весь экран, само окно.
            INPUT_KEY_ESC if self.focus.is_some() => self.focus = None,
            INPUT_KEY_ESC if self.find.is_some() => self.act(Act::FindClose),
            INPUT_KEY_ESC if self.full => self.act(Act::Full),
            INPUT_KEY_ESC => self.finished = true,
            F11 => self.act(Act::Full),
            // Та же клавиша, что и в «Файлах».
            F9 if matches!(self.content, Content::Picture(_)) => self.act(Act::Wall),
            INPUT_KEY_LEFT | INPUT_KEY_RIGHT => {
                let step = if key.code == INPUT_KEY_LEFT { -1 } else { 1 };
                if matches!(self.content, Content::Text(_)) {
                    self.left += step * view::SIDE_STEP;
                    self.scroll(0);
                } else {
                    self.turn(step);
                }
            }
            INPUT_KEY_UP => self.scroll(-1),
            INPUT_KEY_DOWN => self.scroll(1),
            INPUT_KEY_PAGE_UP => self.page(-1),
            INPUT_KEY_PAGE_DOWN => self.page(1),
            INPUT_KEY_HOME => self.scroll(i32::MIN / 2),
            INPUT_KEY_END => self.scroll(i32::MAX / 2),
            _ => {}
        }
    }
    /// Tab обходит кнопки по порядку чтения и возвращается к содержимому.
    fn tab(&mut self, step: i32) {
        let mut zones: Vec<_> = self
            .drawn
            .iter()
            .flat_map(|drawn| &drawn.zones)
            .filter(|zone| !matches!(zone.act, Act::Track | Act::Picture | Act::Field | Act::Code(_)))
            .collect();
        // Рисуются кнопки как удобнее, хоть справа налево, а обходим сверху вниз и слева направо. В одном ряду они бывают разной высоты,
        // поэтому ряд — по середине кнопки, с точностью до половины её высоты.
        zones.sort_by_key(|zone| ((zone.at.y + zone.at.h / 2) / 24, zone.at.x));
        let buttons: Vec<Act> = zones.iter().map(|zone| zone.act).collect();
        let now = self.focus.and_then(|focus| buttons.iter().position(|act| *act == focus));
        let next = match now {
            None if step > 0 => Some(0),
            None => buttons.len().checked_sub(1),
            Some(at) => at.checked_add_signed(step as isize).filter(|at| *at < buttons.len()),
        };
        self.focus = next.and_then(|at| buttons.get(at).copied());
        if let Some(find) = &mut self.find {
            find.typing = false;
        }
    }

    // ---- Время и рисунок ----

    fn tick(&mut self) {
        let now = os::clock_us();
        // Запустили без файла и никто его не прислал — делать нечего.
        if self.window == 0 && now > self.idle_until {
            self.finished = true;
        }
        // Чтение затянулось: пора написать об этом.
        if self.loading.is_some_and(|since| now > since + WAIT) && !matches!(self.content, Content::Nothing) {
            self.content = Content::Nothing;
            (self.repaint, self.dirty) = (true, true);
        }
        // Большой снимок с медленного диска читается минуту: показываем, сколько уже есть. Памяти не хватило, и картинку просят заново, мельче
        // (`work::picture`), — полоса назад не едет.
        if self.loading.is_some_and(|since| now > since + WAIT)
            && matches!(self.content, Content::Nothing)
            && let Some((percent, making)) = os::picture::share(&self.path)
        {
            let coming = Some((percent.max(self.coming.map_or(0, |(was, _)| was)), making));
            if coming != self.coming {
                self.coming = coming;
                (self.repaint, self.dirty) = (true, true);
            }
        }
        // Полоса поверх картинки на весь экран: пора убрать или показать.
        if self.full && self.bar_visible() != self.bar_shown {
            self.dirty = true;
        }
    }
    fn render(&mut self) {
        if !self.dirty || self.window == 0 {
            return;
        }
        self.dirty = false;
        let mut steps = Steps::new();
        let bar = self.bar_visible();
        // Полоса поверх картинки ушла: под ней надо вернуть картинку.
        if self.repaint || (self.bar_shown && !bar) {
            if self.ground(&mut steps, self.repaint).is_err() {
                self.finished = true; // экран пропал
                return;
            }
            self.drawn.clear();
        }
        (self.repaint, self.bar_shown) = (false, bar);
        let hot = |zones: &[os::ui::Zone<Act>]| self.over.and_then(|(x, y)| zones.iter().rposition(|zone| zone.at.has(x, y)));
        let fresh = self.parts(&|number: usize| self.drawn.get(number).and_then(|drawn| hot(&drawn.zones)));
        let whole = fresh.len() != self.drawn.len();
        let mut below = false; // изменилось что-то ниже — всё, что выше, кладём заново
        for (number, drawn) in fresh.iter().enumerate() {
            below |= whole || self.drawn.get(number).is_none_or(|old| old.steps != drawn.steps);
            if below {
                steps.add(&drawn.steps);
            }
        }
        if !steps.0.is_empty() && self.screen.draw(self.window, &steps).is_err() {
            self.finished = true; // экран пропал
            return;
        }
        // Места под указателем могли сдвинуться: тогда подсветка устарела — нарисуем ещё раз.
        let moved = fresh.iter().enumerate().any(|(number, drawn)| self.drawn.get(number).is_none_or(|old| old.zones.len() != drawn.zones.len()));
        self.drawn = fresh;
        self.dirty |= moved && self.over.is_some();
        // Подсказка у кнопки без слов: рисует её оболочка, мы только называем слова.
        let hint = self.zone().filter(|_| self.hints && self.focus.is_none()).and_then(|act| self.hint(act));
        if hint != self.hinted {
            let (key, keys) = hint.unwrap_or(("", ""));
            let text = if key.is_empty() { "" } else { self.words.say(key) };
            let _ = Shell::open().and_then(|shell| shell.hint(self.window, text, keys));
            self.hinted = hint;
        }
        let hand = self.zone().is_some_and(|act| !matches!(act, Act::Track | Act::Picture | Act::Field));
        if hand != self.hand && self.screen.pointer(self.window, if hand { SCREEN_HAND } else { SCREEN_ARROW }).is_ok() {
            self.hand = hand;
        }
    }
}
