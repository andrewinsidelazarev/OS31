//! «Тексты»: текстовый процессор для OS31.
//!
//! ЧТО ГДЕ. `engine` — ядро: шрифты, документ, раскладка, рисование листа; об ОС оно не знает. `sheet.rs` — лист в окне:
//! масштаб, прокрутка, перерисовка кусками. `grid.rs` — простой текст, у которого листа нет. `bar.rs` — столбец команд, `corner.rs` — плитки в углу: страница, время, погода,
//! язык, звук и Wi-Fi; `around.rs` спрашивает о них службы ОС. `disk.rs` — шрифты и файлы.
//! `chooser.rs` — окна «Открыть» и «Сохранить как», `ask.rs` — вопросы, `over.rs` — из чего они сделаны. `pull.rs` — списки
//! шрифтов и размеров, `fetch.rs` — скачивание шрифтов, `plate.rs` — плашка о нём, `notice.rs` — о том, чего из документа не взяли.
//! `photos.rs` — картинки документа, `menu.rs` — меню правой кнопки.
//! Здесь — окно, клавиши, мышь и что в ответ на них происходит.
//!
//! ГЛАВНЫЙ ВИД — на весь экран (решение пользователя 30.12.2026); F11 возвращает в окно.
//!
//! ПЕРЕРИСОВКА. Каждое действие помечает испорченные места (`dirt`), а рисуются они один раз, когда все пришедшие события
//! разобраны. Набрали букву — испорчена одна строка; строк в абзаце стало больше — всё от него до низа экрана.
//!
//! Настройки: `texts.theme` — `light`, `dark` или `os` (как во всей ОС); `texts.folder` — где открывали и сохраняли;
//! `texts.zoom` — масштаб листа; `texts.cell`, `texts.tab`, `texts.wrap`, `texts.mono`, `texts.numbers` — вид простого текста.
#![no_std]
use core::time::Duration;
use engine::{
    catalog::{Catalog, Offer},
    doc::{self, Align, CharStyle, Chosen, Doc, ParaStyle, Piece, Pos},
    flow::Flow,
    fonts::Book,
    num::{floor, round},
    paint::Cache,
    plain::{self, Encoding, Ends},
    rich::Lost,
    walk,
};
use os::{
    Message, Port, Result,
    abi::*,
    alloc::{boxed::Box, format, string::String, vec, vec::Vec},
    clipboard,
    files::Files,
    menu::{Menu, Shown},
    screen::*,
    settings::{News, Settings},
    shell::{Shell, Tile},
    time::{Clock, Date},
    ui::Canvas,
    words::{Language, Words},
};
use ask::{About, Agreed, Ask, Choice};
use bar::{Act, Bar, Face, Facts, State};
use chooser::{Answer, Chooser};
use around::Around;
use corner::{Button, Corner, Sky};
use disk::{Format, Like};
use fetch::Loads;
use grid::{Grid, Taste};
use menu::Do;
use notice::Notice;
use over::{Env, Slow};
use parts::Split;
use photos::Photos;
use places::DISKS;
use plate::{Missing, Plate};
use pull::{Pull, Shelf, Which};
use sheet::{Colors, DAY, Fit, NIGHT, Scene, Sheet, ZOOMS};

mod around;
mod ask;
mod bar;
mod chooser;
mod corner;
mod disk;
mod fetch;
mod grid;
mod help;
#[allow(dead_code)] // значки кнопок, которые ещё не работают
mod icons;
mod menu;
mod notice;
mod over;
mod parts;
mod photos;
mod places;
mod plate;
mod pull;
mod sheet;

os::program!(main);

static LANGUAGES: [Language; 3] = [
    Language { mark: "en", name: "English", words: include_str!("../words/en.txt") },
    Language { mark: "ru", name: "Русский", words: include_str!("../words/ru.txt") },
    Language { mark: "it", name: "Italiano", words: include_str!("../words/it.txt") },
];
const F10: u32 = INPUT_KEY_F1 + 9;
const F11: u32 = INPUT_KEY_F1 + 10;
/// Половина мигания курсора, мкс.
const BLINK: u64 = 530_000;
/// Столько видно сообщение в углу, мкс.
const NOTE: u64 = 3_000_000;
/// Запас готовых букв, байтов.
const GLYPHS: usize = 384 << 10;
/// Настройка: шрифты, которые предложили скачать, а человек отказался.
const REFUSED: &str = "texts.fonts.skip";
/// Настройка: масштаб, который выбрал человек, — `sheet`, `text` или проценты. Нет её — обычный, между столбцами.
const ZOOM: &str = "texts.zoom";
/// Столбец, который лежит поверх текста, виден после открытия документа столько, мкс: успеть прочесть имя файла.
const GREET: u64 = 2_400_000;

/// Что сделать, когда с несохранённым документом решат.
enum After {
    Nothing,
    Close,
    New,
    /// Открыть этот файл в этой кодировке.
    Read(String, Option<Encoding>),
}

struct Texts {
    screen: Screen,
    settings: Settings,
    port: Port,
    /// Сюда оболочка присылает, какой пункт меню или списка выбрали; `offered` — что каждый пункт делает.
    menus: Port,
    offered: Shown<Do>,
    files: &'static Files,
    words: Words,
    look: &'static Look,
    colors: &'static Colors,
    window: u32,
    full: bool,
    book: Book,
    cache: Cache,
    doc: Doc,
    flow: Flow,
    sheet: Sheet,
    path: String,
    /// Как был записан файл: вид, кодировка, концы строк. Таким же он и сохранится.
    like: Like,
    /// Чего программа из этого файла не взяла: пропадёт, если сохранить на то же место.
    lost: Lost,
    /// Каким документ (`Doc::state`) лежит на диске: сравнив с нынешним, видно, есть ли что сохранять.
    saved: u64,
    /// Какими в файле на диске стоят концы строк: их меняют, не трогая букв, и это тоже надо сохранить.
    ends: Option<Ends>,
    /// Простой текст: размер знаков, перенос, номера строк — и бегунок дорожки внизу, который ведёт мышь.
    taste: Taste,
    thumb: bool,
    /// Что человек согласился потерять, сохраняя этот документ.
    agreed: Agreed,
    /// Окна поверх листа. Вопрос лежит и над окном выбора файла: «Файл уже есть. Заменить?»
    chooser: Option<Chooser>,
    ask: Option<Ask>,
    after: After,
    /// Список, выпавший из столбца: шрифты или размеры.
    pull: Option<Pull>,
    /// Какие шрифты можно скачать, что качается сейчас и плашка об этом.
    catalog: Catalog,
    loads: Loads,
    plate: Plate,
    notice: Notice,
    /// «Все клавиши»: поверх листа и поверх любого другого окна.
    help: Option<help::Help>,
    photos: Photos,
    /// Мышь ведёт границу столбца.
    split: Option<Split>,
    /// Набор примечаний, который сейчас показан подсказкой.
    told: u16,
    /// Указатель стоит у границы столбца: он стал рукой.
    grip: bool,
    /// Где курсор стоял в самом тексте, пока он в колонтитуле: туда вернёт Esc.
    text_at: Pos,
    /// Где на экране рамка с квадратиками вокруг надписи с курсором или колонтитул с курсором.
    framed: Option<Rect>,
    /// Надпись, выбранная целиком — щелчком по краю: её тянут за квадратики, а Delete её удаляет. Номер вложения.
    whole: Option<usize>,
    /// Окно только что появилось: лист под ним надо затемнить.
    fresh: bool,
    /// До этого времени не слушаем второй щелчок подряд на том же месте: по кнопке уже убранного окна он попал бы в текст и выделил слово.
    deaf: u64,
    /// Курсор и другой конец выделения. Совпали — ничего не выделено.
    at: Pos,
    anchor: Pos,
    /// Каким стилем набирать дальше, если его выбрали, ничего не выделив (Ctrl+B перед словом).
    style: Option<u16>,
    /// Куда по горизонтали стремится курсор, пока ходят вверх и вниз: через короткую строку он возвращается обратно.
    goal: Option<f32>,
    /// Прошлым действием была буква того же слова: следующая войдёт в тот же шаг отмены.
    typing: bool,
    /// Мышь ведёт выделение; сколько раз подряд щёлкнули и когда.
    dragging: bool,
    clicks: (u32, u32),
    mouse: (i32, i32),
    /// Фрагмент, который мы сами положили в буфер обмена: там он без оформления, а у нас — целиком.
    own: Option<(String, Piece)>,
    bar: Bar,
    /// Столбец был закреплён, пока не лёг поверх текста: освободится место рядом — закрепится снова.
    pinned: bool,
    /// Держат ли Ctrl и Shift: колесо с ними меняет масштаб и двигает лист вбок.
    mods: (bool, bool),
    /// С какого времени указатель стоит у левого края (пора показать столбец) и с какого — ушёл с него (пора спрятать).
    edge: Option<u64>,
    left_bar: Option<u64>,
    /// С какого времени указатель стоит на одной кнопке: через 0,4 с появится подсказка.
    hovering: u64,
    /// Кнопка, на которой нажали мышь: сработает, если на ней же и отпустят.
    held: Option<Act>,
    /// До какого времени видна первая подсказка; `met` — человек уже сам вызывал столбец, и она не нужна.
    first: Option<u64>,
    met: bool,
    clock: Option<Clock>,
    around: Around,
    /// Кнопка нижнего ряда плиток: над какой указатель и на какой нажали.
    hot: Option<Button>,
    pressed: Option<Button>,
    info: Corner,
    /// Сколько слов в документе и при каком числе правок их считали.
    counted: (usize, u64),
    lit: bool,
    blink: u64,
    note: Option<(String, u64)>,
    /// Где плашка сообщения стоит на экране.
    noted: Option<Rect>,
    dirt: Vec<Rect>,
    finished: bool,
}

fn main() -> Result {
    let settings = Settings::open()?;
    let news = News::new(&settings, &["shell.language", "texts."])?;
    let screen = Screen::open()?;
    let (port, view, menus) = (Port::new()?, Port::new()?, Port::new()?);
    screen.watch(&view)?;
    // Файлы открыты, пока работает программа: шрифты читаются из них по одной букве. Поэтому служба живёт до конца.
    let files: &'static Files = Box::leak(Box::new(Files::open()?));
    let mut it = Texts {
        look: screen.look(),
        screen,
        settings,
        port,
        menus,
        offered: Shown::default(),
        files,
        words: Words::new(&LANGUAGES),
        colors: &DAY,
        window: 0,
        full: true,
        book: Book::new(),
        cache: Cache::new(GLYPHS),
        doc: Doc::new(),
        flow: Flow::new(),
        sheet: Sheet { fit: Fit::Between, zoom: 100.0, scroll: 0, side: 0, size: (0, 0), grid: None },
        path: String::new(),
        like: Like::NEW,
        lost: Lost::default(),
        saved: 0,
        ends: None,
        taste: Taste::default(),
        thumb: false,
        agreed: Agreed::default(),
        chooser: None,
        ask: None,
        after: After::Nothing,
        pull: None,
        catalog: Catalog::default(),
        loads: Loads::default(),
        plate: Plate::default(),
        notice: Notice::default(),
        help: None,
        photos: Photos::default(),
        split: None,
        told: 0,
        grip: false,
        text_at: Pos::default(),
        framed: None,
        whole: None,
        fresh: false,
        deaf: 0,
        at: Pos::default(),
        anchor: Pos::default(),
        style: None,
        goal: None,
        typing: false,
        dragging: false,
        clicks: (0, 0),
        mouse: (0, 0),
        own: None,
        bar: Bar::new(),
        pinned: false,
        mods: (false, false),
        edge: None,
        left_bar: None,
        hovering: 0,
        held: None,
        first: None,
        met: false,
        clock: Clock::open().ok(),
        around: Around::new()?,
        hot: None,
        pressed: None,
        info: Corner::default(),
        counted: (0, u64::MAX),
        lit: true,
        blink: 0,
        note: None,
        noted: None,
        dirt: Vec::new(),
        finished: false,
    };
    it.sheet.fit = match it.settings.get(ZOOM).as_deref() {
        Ok("sheet") => Fit::Sheet,
        Ok("text") => Fit::Text,
        Ok(text) => text.parse().ok().filter(|zoom| ZOOMS.contains(zoom)).map_or(Fit::Between, Fit::Percent),
        _ => Fit::Between,
    };
    it.taste = Taste::load(&it.settings);
    it.choose();
    DISKS.start(places::work)?;
    let first = os::arguments().ok().and_then(|path| String::from_utf8(path).ok()).filter(|path| path.starts_with('/'));
    let mut buffer = vec![0; 1024];
    let mut ready = false;
    while !it.finished {
        // Окно сначала, шрифты потом: человек сразу видит, что программа запустилась и чем занята.
        if it.window == 0 && it.screen.state().is_ok_and(|state| state.ready) {
            it.open_window()?;
        }
        if !ready && it.window != 0 {
            it.message("fonts.reading");
            it.book = disk::fonts(it.files);
            it.catalog = disk::catalog(it.files);
            it.stain_all();
            if let Some(path) = first.as_deref().filter(|_| !it.book.is_empty()) {
                it.open(path, None);
            }
            it.lay_out();
            ready = true;
        }
        it.render();
        let hurry = it.chooser.as_ref().is_some_and(Chooser::waits)
            || it.ask.as_ref().is_some_and(Ask::waits)
            || it.help.as_ref().is_some_and(help::Help::waits)
            || it.pull.as_ref().is_some_and(Pull::waits)
            || it.plate.waits() || it.loads.busy() || it.notice.waits() || it.photos.waits()
            || it.dragging || it.thumb
            || it.edge.is_some() || it.left_bar.is_some() || (it.bar.hover.is_some() && it.bar.tip.is_none());
        let mut wait = DISKS.pause(Duration::from_millis(if hurry { 60 } else { 250 }));
        for _ in 0..64 {
            let Ok((from, message)) = os::receive_any(&mut buffer, wait) else { break };
            wait = Duration::ZERO;
            if news.hears(&it.settings, from, &message) {
                it.choose();
                continue;
            }
            if it.around.hears(from, &message) {
                continue;
            }
            match message {
                Message::Event(event) if from == it.port.id() || from == view.id() => {
                    if let Some(input) = Input::of(event) {
                        it.input(input);
                    }
                }
                Message::Event(event) if from == it.menus.id() => {
                    if let Some(what) = it.offered.chosen(&event) {
                        it.picked(what);
                    }
                }
                Message::Gone(_) if from == view.id() => it.finished = true,
                _ => {}
            }
        }
        it.tick();
    }
    it.loads.stop();
    Ok(())
}

impl Texts {
    // ---- Окно ----

    /// Язык и тема: программа может быть светлой, когда вся ОС тёмная, и наоборот.
    fn choose(&mut self) {
        self.words.choose(&self.settings);
        if self.window != 0 {
            let _ = self.screen.title(self.window, self.words.say("title")); // язык мог смениться
        }
        self.look = match self.settings.get("texts.theme").as_deref() {
            Ok("light") => &LIGHT,
            Ok("dark") => &DARK,
            _ => self.screen.look(),
        };
        let paper = self.colors.paper;
        self.colors = if self.look.light { &DAY } else { &NIGHT };
        if self.colors.paper != paper {
            self.photos.forget(); // сквозь прозрачное в картинке видна бумага, а она теперь другая
        }
        self.met = self.settings.get("texts.met").is_ok_and(|value| value == "yes");
        self.bar.forget();
        self.stain_all();
    }
    fn open_window(&mut self) -> Result {
        if self.window != 0 {
            let _ = self.screen.close(self.window);
        }
        let title = format!("app_texts\t{}", self.words.say("title"));
        let state = self.screen.state()?;
        if self.full {
            // Меню правой кнопки нужно и на весь экран, а рисует его только оболочка.
            self.window = self.screen.full_with_menus(&title, &self.port)?;
            self.sheet.size = (state.width, state.height);
        } else {
            let room = self.screen.room()?;
            self.sheet.size = (room.w - SCREEN_FRAME_WIDTH as i32, room.h - SCREEN_FRAME_HEIGHT as i32);
            self.window = self.screen.window_with(self.sheet.size.0, self.sheet.size.1, &title, SCREEN_MENUS, &self.port)?;
        }
        (self.noted, self.plate.area, self.notice.area, self.pull) = (None, None, None, None);
        self.bar.high = self.sheet.size.1;
        self.bar.forget();
        self.settle();
        self.stain_all();
        Ok(())
    }
    /// Экран, бумага или масштаб стали другими: посчитать лист заново.
    fn settle(&mut self) {
        if self.plain() {
            return self.regrid();
        }
        self.sheet.settle(&self.doc.page);
        self.adapt();
    }
    /// Открыт простой текст: вместо листа — сетка знаков (`grid.rs`).
    fn plain(&self) -> bool {
        self.doc.mesh.is_some()
    }
    /// Простой текст: окно, столбец команд или размер знаков стали другими. Строка, на которую смотрят, остаётся на месте.
    fn regrid(&mut self) {
        let firm = self.firm();
        self.lay_out();
        self.hold(firm);
        self.adapt();
        self.stain_all();
    }
    /// Сетка под нынешние окно, столбец и число строк. Ширина под строки изменилась — их раскладку пересчитает `lay_out`.
    fn fit_grid(&mut self) {
        let edge = if self.bar.state == State::Pinned { bar::WIDE } else { 0 };
        let grid = Grid::new(self.sheet.size, edge, &self.taste, self.doc.paras.len(), self.sheet.grid.map_or(0, |grid| grid.wide));
        if self.sheet.grid != Some(grid) || self.doc.mesh != Some(self.taste.mesh) {
            self.sheet.grid = Some(grid);
            self.doc.lay_plain(self.taste.mesh, (grid.to - grid.from) as u32);
            self.stain_all();
        }
    }
    /// Сменить то, как показан простой текст, и запомнить это: следующий файл откроется так же.
    fn tune(&mut self, change: impl FnOnce(&mut Taste)) {
        let was = self.taste;
        change(&mut self.taste);
        self.taste.keep(&was, &self.settings);
        (self.sheet.side, self.goal) = (0, None);
        self.regrid();
        self.look_at_caret();
    }
    /// Размер знаков, точек. Говорим его вслух: клавишами его меняют, не видя столбца.
    fn cell(&mut self, cell: u32) {
        if cell != self.taste.mesh.cell {
            self.tune(|taste| taste.mesh.cell = cell);
            self.say(format!("{}: {cell}", self.words.say("head.cell")));
        }
    }
    /// Место, которое должно остаться на той же высоте окна, что бы ни стало с раскладкой: строка с курсором, а если её не
    /// видно — верхняя на экране.
    fn firm(&mut self) -> Option<(Pos, f32)> {
        if self.flow.laid.is_empty() {
            return None;
        }
        let seen = self.caret().is_some_and(|caret| caret.y >= 0 && caret.bottom() <= self.sheet.size.1);
        let place = if seen { self.at } else { self.hit(self.sheet.text(&self.doc.page) as i32, self.sheet.grid.map_or(0, |grid| grid.top)) };
        Some((place, self.y_of(place)))
    }
    fn y_of(&self, place: Pos) -> f32 {
        self.sheet.y(self.flow.caret(&self.doc, &self.book, place).1)
    }
    fn hold(&mut self, firm: Option<(Pos, f32)>) {
        let Some((place, was)) = firm else { return };
        let to = self.sheet.whole(self.sheet.scroll + round(self.y_of(place) - was));
        self.sheet.scroll = to.clamp(0, self.sheet.deepest(self.flow.height()));
        self.goal = None;
    }
    /// Где теперь столбец команд: рядом с текстом — или на нём, и тогда он полупрозрачный и не закрепляется.
    fn adapt(&mut self) {
        let plain = self.plain();
        // Простой текст от закреплённого столбца отодвигается, а незакреплённый ложится на строки.
        let (over, inked) = match plain {
            true => (self.bar.state != State::Pinned, true),
            false => (self.sheet.covered(&self.doc.page), self.sheet.paper(&self.doc.page).0 < self.bar.corner().right()),
        };
        if (over, inked, plain) == (self.bar.over, self.bar.inked, self.bar.plain) {
            return;
        }
        let moved = over != self.bar.over;
        (self.bar.over, self.bar.inked, self.bar.plain) = (over, inked, plain);
        self.bar.forget();
        self.stain(Rect::new(0, 0, bar::SPAN, self.sheet.size.1));
        if moved && over {
            self.pinned = self.bar.state == State::Pinned;
            if self.pinned {
                self.show_bar(State::Shown);
            }
            if self.bar.state == State::Shown && self.bar.focus.is_none() && self.mouse.0 >= bar::WIDE {
                self.left_bar = Some(os::clock_us());
            }
        } else if moved && core::mem::take(&mut self.pinned) {
            self.show_bar(State::Pinned);
        }
    }
    /// Одно слово посреди пустого окна: пока показывать больше нечего.
    fn message(&mut self, key: &str) {
        let mut steps = Steps::new();
        let (w, h) = self.sheet.size;
        steps.fill(Rect::new(0, 0, w, h), self.colors.desk);
        let text = self.words.say(key);
        steps.text(LABEL, (w - self.screen.width(LABEL, text)) / 2, h / 2 - 11, text, self.look.dim);
        let _ = self.screen.draw(self.window, &steps);
    }
    fn say(&mut self, text: String) {
        self.note = Some((text, os::clock_us() + NOTE));
        self.stain_note();
    }
    fn tell(&mut self, key: &str) {
        self.say(self.words.say(key).into());
    }

    // ---- Файл ----

    fn changed(&self) -> bool {
        self.doc.state != self.saved || self.ends.is_some_and(|ends| ends != self.like.ends)
    }
    /// Открыть файл на месте нынешнего документа. Не вышло — прежний документ остаётся.
    fn open(&mut self, path: &str, encoding: Option<Encoding>) {
        let mut slow = Slow::new(self.env(), self.window, "opening");
        let opened = disk::open(self.files, path, encoding, &mut |done, whole| slow.tell(done, whole));
        if slow.percent.is_some() {
            self.repaint();
        }
        match opened {
            Ok(disk::Opened { mut doc, like, lost }) => {
                // Тот же файл прочитали заново — в другой кодировке: остаёмся на той же строке.
                let line = self.at.para.min(doc.paras.len() - 1);
                let again = path == self.path;
                if matches!(like.format, Format::Text(_)) {
                    doc.mesh = Some(self.taste.mesh); // простой текст — сеткой, а не листом
                }
                self.fresh_doc(doc);
                (self.like, self.lost, self.path) = (like, lost, path.into());
                self.ends = self.plain().then_some(like.ends);
                if again && self.plain() {
                    self.go(Pos { para: line, at: 0 }, false);
                }
                self.remember();
                // Говорим, чего в документе не видно, и предлагаем шрифты, которых ему не хватает.
                let hidden = lost.without(Lost::QUIET);
                self.notice.set(hidden.any().then(|| self.words.say("notice.lost").replacen('%', &self.lost_words(hidden), 1)));
                self.miss_fonts();
            }
            Err(why) => match &mut self.chooser {
                Some(chooser) => (chooser.trouble, chooser.dirty) = (Some(why), true),
                None => self.say(format!("{}: {}", disk::name(path), self.words.say(why))),
            },
        }
    }
    /// Поверх всего лежала плашка о долгом деле: вернуть то, что было под ней.
    fn repaint(&mut self) {
        if let Some(chooser) = &mut self.chooser {
            chooser.dirty = true;
        }
        if let Some(ask) = &mut self.ask {
            ask.dirty = true;
        }
        self.stain_all();
    }
    /// Чего программа не взяла из документа — через запятую.
    fn lost_words(&self, lost: Lost) -> String {
        Lost::ALL.iter().filter(|(one, _)| lost.has(*one)).map(|(_, key)| self.words.say(key)).collect::<Vec<_>>().join(", ")
    }
    /// Предложить скачать шрифты документа, которых здесь нет. О каждом спрашиваем один раз: отказались — больше не напоминаем, он
    /// всё равно остаётся в списке шрифтов.
    fn miss_fonts(&mut self) {
        let refused = self.settings.get(REFUSED).unwrap_or_default();
        let rich = !matches!(self.like.format, Format::Text(_));
        let missing = self.doc.used_fonts().into_iter().filter(|name| rich && !self.book.has(name) && !refused.split(';').any(|one| one == name)).filter_map(|name| {
            let offer = self.catalog.find(&name).filter(|offer| self.loads.of(&offer.family).is_none())?.clone();
            let instead = self.book.face(self.book.pick(&name, false, false).face).family.clone();
            Some(Missing { same: self.book.same_width(&name), offer, instead })
        });
        let missing = missing.collect();
        self.plate.suggest(missing);
    }
    /// «Не надо»: ни этот шрифт, ни остальные из этого документа.
    fn refuse_fonts(&mut self) {
        let mut refused = self.settings.get(REFUSED).unwrap_or_default();
        for name in self.plate.suggested() {
            refused = if refused.is_empty() { name } else { format!("{refused};{name}") };
        }
        // Настройка не бесконечна: самые давние отказы забываются.
        while refused.len() > 1000 {
            refused = refused.split_once(';').map_or(String::new(), |(_, rest)| rest.into());
        }
        let _ = self.settings.set(REFUSED, &refused);
        self.plate.suggest(Vec::new());
    }
    /// На экране — другой документ.
    fn fresh_doc(&mut self, doc: Doc) {
        (self.doc, self.flow, self.path, self.saved, self.ends) = (doc, Flow::new(), String::new(), 0, None);
        self.saved = self.doc.state;
        (self.at, self.anchor, self.sheet.scroll, self.agreed, self.lost) = (Pos::default(), Pos::default(), 0, Agreed::default(), Lost::default());
        self.counted.1 = u64::MAX; // правки у каждого документа считаются с нуля: без этого осталось бы число слов прежнего
        self.photos.forget();
        self.notice.set(None);
        self.plate.suggest(Vec::new());
        self.shut();
        // Другой документ начинается так же, как первый: столбец команд и имя файла на виду, пока не начали печатать.
        if !self.bar.visible() {
            self.bar.state = State::Shown;
            self.bar.forget();
        }
        (self.typing, self.style, self.goal, self.sheet.side, self.sheet.grid, self.thumb) = (false, None, None, 0, None, false);
        if self.plain() && core::mem::take(&mut self.pinned) {
            self.bar.state = State::Pinned; // поверх крупного листа столбец закрепить нельзя, а рядом с сеткой — можно
        }
        self.settle();
        if self.bar.over && self.bar.state == State::Shown {
            self.left_bar = Some(os::clock_us() + GREET); // начало документа под столбцом: показали имя — и убрали
        }
        self.lay_out();
        self.stain_all();
    }
    /// Запомнить папку: следующее окно выбора откроется в ней. Настройки лежат во flash платы, поэтому пишем, только когда
    /// папка другая.
    fn remember(&mut self) {
        let folder = folder(&self.path);
        if self.settings.get("texts.folder").as_deref() != Ok(folder) {
            let _ = self.settings.set("texts.folder", folder);
        }
    }
    /// Ctrl+S: в тот же файл, а у нового документа — спросить, в какой.
    fn save(&mut self) {
        if self.path.is_empty() {
            return self.choose_file(true, None);
        }
        self.write(self.path.clone(), self.like.format, self.agreed);
    }
    /// Записать документ. `agreed` — что человек уже согласился потерять: об остальном спрашиваем до записи.
    fn write(&mut self, path: String, format: Format, agreed: Agreed) {
        if path == self.path && self.lost.any() && !agreed.old {
            let text = self.words.say("ask.old").replacen('%', &self.lost_words(self.lost), 1);
            let row = vec![("ask.old.other", Choice::Other), ("ask.old.yes", Choice::Lose), ("cancel", Choice::Cancel)];
            return self.question(Ask::new(About::Old(path, format, agreed), os::icons::WARNING, "ask.old.title", text, row));
        }
        let mut poor = false;
        // Простой текст сохраняют документом: собираем его уже на листе. Не запишется — вернём, как было.
        let mesh = if matches!(format, Format::Text(_)) { None } else { self.doc.leave_mesh() };
        let bytes = if let Format::Text(encoding) = format {
            if self.doc.dressed() && !agreed.dress {
                let lost = self.doc.loses().into_iter().map(|key| self.words.say(key)).collect::<Vec<_>>().join(", ");
                let text = self.words.say("ask.dress").replacen('%', &lost, 1);
                let row = vec![("ask.dress.other", Choice::Other), ("ask.dress.yes", Choice::Lose), ("cancel", Choice::Cancel)];
                return self.question(Ask::new(About::Dress(path, format, agreed), os::icons::WARNING, "ask.dress.title", text, row));
            }
            let text = self.doc.to_plain();
            if os::fits(text.len() * 2).is_err() {
                return self.not_written("memory");
            }
            // Метка в начале файла — часть того, как он был записан: в другой кодировке её не нужно.
            let mark = self.like.mark && format == self.like.format;
            let (bytes, lost) = plain::encode(&text, encoding, mark, self.like.ends);
            if lost > 0 && !agreed.letters {
                let name = chooser::codec_name(&self.env(), Some(encoding));
                let text = self.words.say("ask.loss").replace("{codec}", name).replace("{count}", &format!("{lost}"));
                let row = vec![("ask.utf8", Choice::Utf8), ("ask.lose", Choice::Lose), ("cancel", Choice::Cancel)];
                return self.question(Ask::new(About::Loss(path, format, agreed), os::icons::WARNING, "ask.loss.title", text, row));
            }
            self.like.mark = mark;
            poor = lost > 0;
            bytes
        } else {
            match disk::rich(&self.doc, format) {
                Some(bytes) => bytes,
                None => {
                    self.stay_plain(mesh);
                    return self.not_written("memory");
                }
            }
        };
        let mut slow = Slow::new(self.env(), self.window, "saving");
        let done = disk::save(self.files, &path, &bytes, &mut |done, whole| slow.tell(done, whole));
        if slow.percent.is_some() {
            self.repaint();
        }
        if let Err(why) = done {
            self.stay_plain(mesh);
            return self.not_written(places::reason(why));
        }
        if mesh.is_some() {
            (self.sheet.side, self.thumb, self.ends) = (0, false, None);
            self.settle();
            self.lay_out();
            self.sheet.scroll = 0;
            self.stain_all();
        }
        if self.plain() {
            self.ends = Some(self.like.ends);
        }
        (self.like.format, self.path) = (format, path);
        // Теперь в файле ровно то, что на экране: терять из него больше нечего.
        (self.saved, self.agreed, self.lost) = (self.doc.state, agreed, Lost::default());
        self.notice.set(None);
        self.remember();
        self.shut();
        // Что в файл не попало — говорим: молча не теряется ничего.
        let bare = matches!(format, Format::Text(_)) && self.doc.dressed();
        self.tell(if poor { "saved.lost" } else if bare { "saved.plain" } else if mesh.is_some() { "saved.sheet" } else { "saved" });
        if mesh.is_some() {
            self.look_at_caret();
        }
        self.go_on();
    }
    /// Документ из простого текста не записался: на экране остаётся простой текст.
    fn stay_plain(&mut self, mesh: Option<engine::mesh::Mesh>) {
        if let Some(mesh) = mesh {
            self.doc.back_to_mesh(mesh);
            if let Some(grid) = self.sheet.grid {
                self.doc.lay_plain(mesh, (grid.to - grid.from) as u32);
            }
        }
    }
    /// Выбрали другую кодировку. Значить это может две вещи: файл прочитан не в той — и вместо букв каша — или читается он
    /// верно, но записать его надо в другой. По самому выбору этого не узнать, поэтому спрашиваем. Когда в тексте одни
    /// латинские буквы и цифры, разницы нет: они во всех кодировках одинаковы.
    fn codec(&mut self, codec: Encoding) {
        let Format::Text(now) = self.like.format else { return };
        let wide = |one| matches!(one, Encoding::Utf16Le | Encoding::Utf16Be);
        if codec == now {
            return;
        }
        if !self.like.mark && !wide(now) && !wide(codec) && (0..self.doc.paras.len()).all(|para| self.doc.text(para).is_ascii()) {
            self.like.format = Format::Text(codec);
            return;
        }
        let name = chooser::codec_name(&self.env(), Some(codec));
        let row = vec![("codec.read", Choice::Read), ("codec.write", Choice::Write), ("cancel", Choice::Cancel)];
        let text = self.words.say("codec.ask").replacen('%', name, 1);
        self.question(Ask::new(About::Codec(codec), os::icons::ENCODING, "codec.title", text, row));
    }
    /// Концы строк видны только в файле: сменятся они, когда его сохранят.
    fn line_ends(&mut self, ends: Ends) {
        if ends != self.like.ends {
            self.like.ends = ends;
            self.tell(if self.changed() { "ends.later" } else { "ends.same" });
        }
    }
    /// Записать не вышло: говорим почему и сразу даём выбрать другое место. Документ остаётся изменённым.
    fn not_written(&mut self, why: &'static str) {
        self.ask = None;
        match self.chooser.as_mut().filter(|chooser| chooser.saving) {
            Some(chooser) => (chooser.trouble, chooser.dirty) = (Some(why), true),
            None => self.choose_file(true, Some(why)),
        }
    }
    /// Сделать это, но сначала спросить о несохранённом.
    fn want(&mut self, after: After) {
        self.after = after;
        if !self.changed() {
            return self.go_on();
        }
        let name = if self.path.is_empty() { self.words.say("new") } else { disk::name(&self.path) };
        let text = self.words.say("ask.changes").replacen('%', name, 1);
        let row = vec![("tip.save", Choice::Save), ("ask.drop", Choice::Drop), ("cancel", Choice::Cancel)];
        self.question(Ask::new(About::Changes, os::icons::FLOPPY, "ask.changes.title", text, row));
    }
    fn go_on(&mut self) {
        match core::mem::replace(&mut self.after, After::Nothing) {
            After::Nothing => {}
            After::Close => self.finished = true,
            After::New => {
                self.like = Like::NEW;
                self.fresh_doc(Doc::new());
            }
            After::Read(path, encoding) => self.open(&path, encoding),
        }
    }

    // ---- Окна поверх листа ----

    fn over(&self) -> bool {
        self.chooser.is_some() || self.ask.is_some() || self.help.is_some()
    }
    /// F1. Окно файлов или вопрос, если они открыты, ждут под ним, как были.
    fn all_keys(&mut self) {
        if self.book.is_empty() || self.help.is_some() {
            return;
        }
        if self.over() {
            self.stain_all();
            self.fresh = true;
        } else {
            self.above();
        }
        let ready = |act| self.face(act) != Face::Off("later");
        self.help = Some(help::Help::new(self.plain(), ready));
    }
    fn no_keys(&mut self) {
        self.help = None;
        self.stain_all();
        self.fresh = self.over();
        if !self.fresh {
            self.awake();
        }
    }
    fn env(&self) -> Env<'_> {
        Env { screen: &self.screen, look: self.look, words: &self.words, files: self.files, size: self.sheet.size }
    }
    /// Окно «Открыть» или «Сохранить как». `trouble` — почему его пришлось открыть.
    fn choose_file(&mut self, saving: bool, trouble: Option<&'static str>) {
        if self.book.is_empty() {
            return;
        }
        // Открываем там, где лежит этот документ, а у нового — где работали в прошлый раз.
        let place = if self.path.is_empty() { self.settings.get("texts.folder").unwrap_or_default() } else { folder(&self.path).into() };
        let name = match (saving, self.path.is_empty()) {
            (false, _) => String::new(),
            (true, false) => disk::name(&self.path).into(),
            (true, true) => self.first_words(),
        };
        // Новый документ предлагаем сохранить так, чтобы ничего не пропало: с оформлением — как DOCX, без него — простым текстом.
        let format = if self.path.is_empty() && self.doc.dressed() { Format::Docx } else { self.like.format };
        let name = if saving && self.path.is_empty() { format!("{name}.{}", format.tail()) } else { name };
        let mut chooser = Chooser::new(place, &name, saving.then_some(format));
        chooser.zone = self.clock.as_ref().and_then(Clock::now).map_or(0, |now| now.zone);
        chooser.trouble = trouble;
        self.above();
        (self.chooser, self.ask) = (Some(chooser), None);
    }
    /// Имя новому документу — его первая строка, как в других редакторах; пустому — «Новый документ».
    fn first_words(&self) -> String {
        let line = (0..self.doc.paras.len()).map(|para| self.doc.text(para).trim()).find(|line| !line.is_empty()).unwrap_or("");
        let mut name = String::new();
        for word in line.split_whitespace() {
            // Знаки, которых не бывает в именах файлов, пропускаем.
            let word: String = word.chars().filter(|sign| !sign.is_control() && *sign != doc::OBJECT && !"/\\:*?\"<>|".contains(*sign)).collect();
            if name.chars().count() + word.chars().count() > 40 {
                break;
            }
            if !name.is_empty() && !word.is_empty() {
                name.push(' ');
            }
            name.push_str(&word);
        }
        let name = name.trim_matches(|sign: char| sign == '.' || sign == ' ');
        if name.is_empty() { self.words.say("new").into() } else { name.into() }
    }
    fn question(&mut self, ask: Ask) {
        // Над окном выбора файла вопрос просто ложится сверху, а на листе — открывается сам.
        if self.chooser.is_none() {
            self.above();
        }
        self.ask = Some(ask);
    }
    /// Поверх листа появляется окно: всё, что на листе ждало мыши, убираем.
    fn above(&mut self) {
        if self.over() {
            self.stain_all(); // одно окно сменяет другое: под прежним снова нужен лист
        }
        self.pull_up();
        (self.edge, self.left_bar, self.held, self.dragging, self.first) = (None, None, None, false, None);
        (self.bar.hover, self.bar.focus, self.bar.tip) = (None, None, None);
        self.fresh = true;
    }
    /// Убрать окна.
    fn shut(&mut self) {
        if self.over() {
            (self.chooser, self.ask, self.help, self.fresh) = (None, None, None, false);
            self.deaf = os::clock_us() + 400_000;
            self.stain_all();
        }
    }
    /// «Отмена»: вопрос над окном выбора закрывается один, остальное — целиком, и ничего больше не делаем.
    fn cancel(&mut self) {
        if self.help.is_some() {
            return self.no_keys();
        }
        let asked = self.ask.take();
        match &mut self.chooser {
            Some(chooser) if asked.is_some() => {
                chooser.dirty = true;
                // Передумали закрывать — забыто. А «не заменять» — это лишь «выберу другое имя»: закроем, когда сохранится.
                if asked.is_some_and(|ask| ask.about == About::Changes) {
                    self.after = After::Nothing;
                }
            }
            _ => {
                (self.chooser, self.after, self.fresh) = (None, After::Nothing, false);
                self.stain_all();
                self.awake();
            }
        }
    }
    fn key_over(&mut self, key: &Key) {
        if let Some(help) = &mut self.help {
            if help.key(key) {
                self.no_keys();
            }
            return;
        }
        if key.code == INPUT_KEY_F1 {
            return self.all_keys();
        }
        let env = Env { screen: &self.screen, look: self.look, words: &self.words, files: self.files, size: self.sheet.size };
        if let Some(ask) = &mut self.ask {
            if let Some(choice) = ask.key(key) {
                self.chosen(choice);
            }
        } else if let Some(chooser) = &mut self.chooser {
            let answer = chooser.key(&env, key);
            self.answered(answer);
        }
    }
    fn point_over(&mut self, mouse: &Mouse) {
        if let Some(help) = &mut self.help {
            if help.mouse(mouse) {
                self.no_keys();
            }
            return;
        }
        let env = Env { screen: &self.screen, look: self.look, words: &self.words, files: self.files, size: self.sheet.size };
        if let Some(ask) = &mut self.ask {
            if let Some(choice) = ask.mouse(mouse) {
                self.chosen(choice);
            }
        } else if let Some(chooser) = &mut self.chooser {
            let answer = chooser.mouse(&env, mouse);
            self.answered(answer);
        }
    }
    /// Что выбрали в окне файлов.
    fn answered(&mut self, answer: Answer) {
        match answer {
            Answer::Nothing => {}
            Answer::Cancel => self.cancel(),
            Answer::Read(path, encoding) => self.want(After::Read(path, encoding)),
            // Свой же файл заменять можно без вопроса: это обычное сохранение.
            Answer::Write(path, format, there) if there && path != self.path => {
                let text = self.words.say("ask.replace").replacen('%', disk::name(&path), 1);
                let row = vec![("ask.replace.yes", Choice::Replace), ("cancel", Choice::Cancel)];
                self.question(Ask::new(About::Replace(path, format), os::icons::WARNING, "ask.replace.title", text, row));
            }
            Answer::Write(path, format, _) => self.write(path, format, Agreed::default()),
            Answer::List(list, field) => self.offered = list.under(self.window, field, &self.menus).unwrap_or_default(),
            Answer::Folder(parent) => {
                let row = vec![("ask.make", Choice::Make), ("cancel", Choice::Cancel)];
                self.question(Ask::new(About::Folder(parent), os::icons::FOLDERPLUS, "tip.folder", String::new(), row).with_line());
            }
        }
    }
    /// Что ответили на вопрос.
    fn chosen(&mut self, choice: Choice) {
        let Some(ask) = &mut self.ask else { return };
        let about = ask.about.clone();
        if let (Choice::Make, About::Folder(parent)) = (choice, &about) {
            let name: String = ask.line.as_ref().map_or("", |line| line.text.trim()).into();
            if name.is_empty() || name.chars().any(|sign| sign.is_control() || "/\\:*?\"<>|".contains(sign)) {
                (ask.trouble, ask.dirty) = (Some(if name.is_empty() { "folder.name" } else { "name.bad" }), true);
                return;
            }
            DISKS.give(places::Job::Make(format!("{parent}/{name}")));
        }
        if choice == Choice::Cancel {
            return self.cancel();
        }
        let line: String = ask.line.as_ref().map_or("", |line| line.text.as_str()).into();
        // Вопрос закрыт. Под ним либо окно выбора — перерисуется само, либо лист.
        self.ask = None;
        match &mut self.chooser {
            Some(chooser) => chooser.dirty = true,
            None => {
                self.fresh = false;
                self.stain_all();
            }
        }
        match (choice, about) {
            (Choice::Save, _) => self.save(),
            (Choice::Drop, _) => self.go_on(),
            (Choice::Replace, About::Replace(path, format)) => self.write(path, format, Agreed::default()),
            (Choice::Lose, About::Loss(path, format, agreed)) => self.write(path, format, Agreed { letters: true, ..agreed }),
            (Choice::Lose, About::Dress(path, format, agreed)) => self.write(path, format, Agreed { dress: true, ..agreed }),
            (Choice::Lose, About::Old(path, format, agreed)) => self.write(path, format, Agreed { old: true, ..agreed }),
            (Choice::Utf8, About::Loss(path, _, agreed)) => self.write(path, Format::Text(Encoding::Utf8), agreed),
            (Choice::Other, about) => {
                if self.chooser.is_none() {
                    self.choose_file(true, None);
                }
                if let (About::Dress(..), Some(chooser)) = (about, &mut self.chooser) {
                    chooser.as_document();
                }
            }
            (Choice::Read, About::Codec(codec)) => self.want(After::Read(self.path.clone(), Some(codec))),
            (Choice::Write, About::Codec(codec)) => self.write(self.path.clone(), Format::Text(codec), self.agreed),
            (Choice::Make, About::Remark(number)) => self.remark(number, &line),
            (Choice::Fetch, About::Font(family, true)) => self.fetch(&family),
            (Choice::Fetch, About::Font(family, false)) => self.load_font(&family),
            _ => {}
        }
    }
    /// `true` — поверх листа есть окно.
    fn tick_over(&mut self) -> bool {
        let env = Env { screen: &self.screen, look: self.look, words: &self.words, files: self.files, size: self.sheet.size };
        for done in DISKS.take() {
            if let Some(chooser) = &mut self.chooser {
                chooser.take(&env, done);
            }
        }
        if let Some(help) = &mut self.help {
            help.tick();
        } else if let Some(ask) = &mut self.ask {
            ask.tick();
        } else if let Some(chooser) = &mut self.chooser {
            chooser.tick();
        }
        self.over()
    }
    fn render_over(&mut self) {
        let dirty = self.fresh || self.chooser.as_ref().is_some_and(|chooser| chooser.dirty) || self.ask.as_ref().is_some_and(|ask| ask.dirty);
        // Под списком клавиш остальные окна не меняются: их рисуют вместе с ним один раз.
        let dirty = self.fresh || self.help.as_ref().map_or(dirty, |help| help.dirty);
        if self.window == 0 || !dirty {
            return;
        }
        let fresh = core::mem::take(&mut self.fresh);
        let size = self.sheet.size;
        let env = Env { screen: &self.screen, look: self.look, words: &self.words, files: self.files, size };
        let mut c = Canvas::new(&self.screen, self.look, &self.words, None);
        if fresh {
            c.steps.shape(Rect::new(0, 0, size.0, size.1), 102 << 24 | self.look.shadow, 0, 0, 0);
        }
        let under = fresh || self.help.is_none();
        if let Some(chooser) = self.chooser.as_mut().filter(|_| under) {
            chooser.draw(&env, &mut c, fresh);
        }
        if let Some(ask) = self.ask.as_mut().filter(|_| under) {
            // Над окном выбора вопрос рисуется каждый раз целиком: под его тенью только что переписанное окно.
            ask.draw(&env, &mut c, fresh || self.chooser.is_some());
        }
        if let Some(help) = &mut self.help {
            help.draw(&env, &mut c, fresh);
        }
        let mut paper = Paper::new(&self.screen, self.window);
        paper.room(c.steps.size());
        paper.add(&c.steps);
        if paper.finish().is_err() {
            self.window = 0;
        }
    }

    // ---- Шрифты и размеры ----

    /// Открыть список у своей кнопки столбца.
    fn pull_down(&mut self, which: Which) {
        if self.book.is_empty() {
            return;
        }
        self.pull_from(which, None);
    }
    /// То же, но список может вырасти и из плашки в углу: `card` — её место.
    fn pull_from(&mut self, which: Which, card: Option<Rect>) {
        // Вызвали клавишами, а столбец спрятан — показываем: видно, откуда список и что в нём выбрано сейчас.
        if card.is_none() && !self.bar.visible() {
            self.show_bar(State::Shown);
        }
        if card.is_some() {
            // Список вырастает как раз туда, где стоят сообщение и подсказка к плашке: они закрыли бы его строки.
            self.note = None;
            self.stain_note();
            self.hot = None;
            self.hint();
        }
        let style = self.doc.chars.get(self.current());
        let pull = match which {
            Which::Font => {
                let now = self.doc.fonts.get(usize::from(style.font)).map_or("", String::as_str);
                Pull::fonts(self.bar.place(Act::Font), now, &self.doc.used_fonts(), &self.book, &self.catalog)
            }
            Which::Size => Pull::sizes(self.bar.place(Act::Size), style.size),
            Which::Table => Pull::table(self.bar.place(Act::Table)),
            Which::Zoom => Pull::zooms(self.bar.place(Act::Zoom), self.sheet.fit),
            _ => {
                let act = match which {
                    Which::Cell => Act::Zoom,
                    Which::Face => Act::Font,
                    Which::Tabs => Act::Tabs,
                    Which::Codec => Act::Codec,
                    _ => Act::Ends,
                };
                let (lines, stands) = self.lines_of(which);
                Pull::lines(which, card.unwrap_or_else(|| self.bar.place(act)), lines, stands, card.is_some())
            }
        };
        (self.edge, self.left_bar, self.held, self.dragging) = (None, None, None, false);
        (self.bar.hover, self.bar.tip) = (None, None);
        self.pull = Some(pull);
        self.awake(); // курсор горит всё время, пока список открыт
    }
    /// Кодировки списка. UTF-16 в нём нет, пока в ней не записан сам файл: выбирать её незачем, ни ZX, ни DOS её не читают.
    fn codecs(&self) -> Vec<Encoding> {
        let usual = [Encoding::Utf8, Encoding::Cp1251, Encoding::Cp866, Encoding::Koi8r];
        let own = match self.like.format {
            Format::Text(now) => Some(now).filter(|now| !usual.contains(now)),
            _ => None,
        };
        usual.into_iter().chain(own).collect()
    }
    /// Концы строк списка: старый Mac — только если такой файл и открыт.
    fn all_ends(&self) -> Vec<Ends> {
        [Ends::CrLf, Ends::Lf].into_iter().chain((self.ends == Some(Ends::Cr)).then_some(Ends::Cr)).collect()
    }
    /// Строки короткого списка простого текста и та из них, что стоит сейчас.
    fn lines_of(&self, which: Which) -> (Vec<(String, &'static str)>, Option<usize>) {
        let mesh = self.taste.mesh;
        let numbers = |all: &[u32], now: u32| (all.iter().map(|one| (format!("{one}"), "")).collect(), all.iter().position(|one| *one == now));
        match which {
            Which::Cell => numbers(&engine::mesh::CELLS.map(|(cell, _)| cell), mesh.cell),
            Which::Tabs => numbers(&engine::mesh::TABS, mesh.tab),
            Which::Face => {
                let faces = [true, false].map(|mono| engine::mesh::Mesh { mono, ..mesh }.family());
                (faces.map(|name| (name.into(), "")).into(), Some(usize::from(!mesh.mono)))
            }
            Which::Codec => {
                let all = self.codecs();
                let now = all.iter().position(|one| self.like.format == Format::Text(*one));
                (all.iter().map(|one| (chooser::codec_name(&self.env(), Some(*one)).into(), "")).collect(), now)
            }
            _ => {
                let all = self.all_ends();
                let now = all.iter().position(|one| *one == self.like.ends);
                (all.iter().map(|one| { let (name, whose) = ends_name(*one); (name.into(), whose) }).collect(), now)
            }
        }
    }
    /// Выбрали строку такого списка.
    fn line_chosen(&mut self, which: Which, row: usize) {
        match which {
            Which::Cell => self.cell(engine::mesh::CELLS[row].0),
            Which::Tabs => self.tune(|taste| taste.mesh.tab = engine::mesh::TABS[row]),
            Which::Face => self.tune(|taste| taste.mesh.mono = row == 0),
            Which::Codec => self.codec(self.codecs()[row]),
            Which::Ends => self.line_ends(self.all_ends()[row]),
            _ => {}
        }
    }
    /// Убрать список. Под ним был лист, а под его тенью — столбец.
    fn pull_up(&mut self) {
        let Some(pull) = self.pull.take() else { return };
        self.stain(pull.reach_of(self.sheet.size));
        self.bar.forget();
        self.deaf = os::clock_us() + 400_000;
        self.awake();
        // Столбец не закреплён, и указатель не на нём — пусть уйдёт, как уходит всегда.
        if self.bar.state == State::Shown && self.bar.focus.is_none() && self.mouse.0 >= bar::WIDE {
            self.left_bar = Some(os::clock_us());
        }
    }
    fn key_pull(&mut self, key: Key) {
        let Some(pull) = &mut self.pull else { return };
        // Ctrl+C и Ctrl+V в поле размера — о числе, а всякая другая команда закрывает список и делает своё.
        let sign = key.sign.map(|sign| sign.to_ascii_lowercase());
        let own = pull.which == Which::Size && matches!(sign, Some('c' | 'v' | 'x'));
        if key.ctrl && !own || matches!(key.code, F10 | F11) {
            let same = key.shift && sign == Some(match pull.which { Which::Font | Which::Face => 'f', Which::Size => 'p', _ => '\0' });
            self.pull_up();
            if !same && key.code != F10 {
                self.key(key);
            }
            return;
        }
        let answer = pull.key(&key, &self.loads);
        self.pulled(answer);
    }
    fn point_pull(&mut self, mouse: &Mouse) {
        self.mouse = (mouse.x, mouse.y);
        let env = Env { screen: &self.screen, look: self.look, words: &self.words, files: self.files, size: self.sheet.size };
        let Some(pull) = &mut self.pull else { return };
        match pull.mouse(&env, mouse) {
            Some(answer) => self.pulled(answer),
            None => self.pull_up(),
        }
    }
    /// Что выбрали в списке.
    fn pulled(&mut self, answer: pull::Answer) {
        match answer {
            pull::Answer::Nothing => {}
            // Выбор остался в столбце, если пришли оттуда клавишами: можно идти стрелками дальше.
            pull::Answer::Cancel => self.pull_up(),
            pull::Answer::Stop(family) => {
                self.loads.drop(&family);
                self.plate.dirty = true;
            }
            pull::Answer::Font(family) => {
                self.bar.focus = None;
                self.pull_up();
                self.font(&family);
            }
            pull::Answer::Size(size) => {
                self.bar.focus = None;
                self.pull_up();
                self.dress(|look| CharStyle { size, ..look });
            }
            pull::Answer::Table(rows, columns) => {
                self.bar.focus = None;
                self.pull_up();
                self.add_table(rows, columns);
            }
            pull::Answer::Line(row) => {
                let which = self.pull.as_ref().map(|pull| pull.which);
                self.bar.focus = None;
                self.pull_up();
                if let Some(which) = which {
                    self.line_chosen(which, row);
                }
            }
            pull::Answer::Zoom(fit) => {
                self.bar.focus = None;
                self.pull_up();
                self.zoom(fit);
            }
            pull::Answer::Offer(family) => {
                self.bar.focus = None;
                self.pull_up();
                let Some(offer) = self.catalog.find(&family) else { return };
                // Чужой шрифт качается только с согласия; а если он уже качается, согласие было.
                if offer.ask.is_empty() || self.loads.of(&offer.family).is_some_and(|load| load.trouble.is_none()) {
                    return self.fetch(&family);
                }
                let offer = offer.clone();
                self.ask_licence(&offer, true);
            }
        }
    }
    /// Шрифт чужой: согласен ли человек с его лицензией. `wear` — им же потом и писать.
    fn ask_licence(&mut self, offer: &Offer, wear: bool) {
        let text = self.words.say("fonts.ask").replacen('%', &offer.owner, 1);
        let row = vec![("fonts.agree", Choice::Fetch), ("cancel", Choice::Cancel)];
        let ask = Ask::new(About::Font(offer.family.clone(), wear), &icons::DOWNLOAD, "fonts.ask.title", text, row);
        self.question(ask.with_link(&offer.family, "fonts.licence", &offer.ask));
    }
    /// Писать этим шрифтом. Нет его — буквы видны заменой, а имя в документе — то, которое выбрали.
    fn font(&mut self, family: &str) {
        let font = self.doc.font(family);
        self.dress(|look| CharStyle { font, ..look });
    }
    /// Писать этим шрифтом и скачать его.
    fn fetch(&mut self, family: &str) {
        self.font(family);
        self.load_font(family);
    }
    fn load_font(&mut self, family: &str) {
        self.plate.answered(family);
        if let Some(offer) = self.catalog.find(family) {
            self.loads.begin(offer.clone());
        }
        self.plate.dirty = true;
    }
    /// Каким шрифтом на самом деле нарисован каждый шрифт документа.
    fn shown_by(&self) -> Vec<String> {
        self.doc.fonts.iter().map(|name| self.book.face(self.book.pick(name, false, false).face).family.clone()).collect()
    }
    /// Шрифт скачался: открыть его файлы и разложить документ заново, если он в нём есть. Место на экране сохраняется.
    fn arrived(&mut self, family: String, files: Vec<String>) {
        let before = self.shown_by();
        let mut trouble = None;
        for path in files {
            match disk::font(self.files, &mut self.book, path) {
                Ok(()) => {}
                Err(disk::Error::Memory) => trouble = Some("memory"),
                Err(disk::Error::Bad(_)) => trouble = Some("fonts.bad"),
            }
        }
        match trouble {
            Some(why) => self.tell(why),
            None if family.is_empty() => {}
            None => {
                self.plate.answered(&family);
                self.plate.ready(family);
            }
        }
        if self.shown_by() != before {
            let firm = self.firm();
            self.doc.stale();
            self.lay_out();
            self.hold(firm);
            self.stain_all();
        }
        if let Some(pull) = self.pull.as_mut().filter(|pull| pull.which == Which::Font) {
            let old = pull.reach_of(self.sheet.size);
            pull.fill(&self.doc.used_fonts(), &self.book, &self.catalog);
            let new = pull.reach_of(self.sheet.size);
            self.stain(old);
            self.stain(new);
        }
    }
    /// Что нового со скачиванием.
    fn tick_fonts(&mut self) {
        for place in self.photos.take() {
            self.stain(place);
        }
        self.notice.tick();
        let (moved, ready) = self.loads.take();
        if moved {
            self.plate.dirty = true;
            if let Some(pull) = &mut self.pull {
                pull.dirty = true;
            }
        }
        for (family, files) in ready {
            self.arrived(family, files);
        }
        self.plate.tick();
        if let Some(pull) = &mut self.pull {
            pull.tick();
        }
    }

    // ---- Испорченные места ----

    fn stain(&mut self, place: Rect) {
        self.dirt.push(place);
    }
    fn stain_all(&mut self) {
        self.dirt.clear();
        self.stain(Rect::new(0, 0, self.sheet.size.0, self.sheet.size.1));
    }
    /// Лист от одной высоты окна до другой.
    fn stain_rows(&mut self, from: f32, to: f32) {
        let (left, wide) = self.sheet.paper(&self.doc.page);
        let (top, bottom) = (floor(from) as i32 - 2, floor(to) as i32 + 3);
        self.stain(Rect::new(left, top, wide, bottom - top));
    }
    /// Строки документа между двумя местами — вместе с теми, на которых эти места стоят.
    fn stain_between(&mut self, a: Pos, b: Pos) {
        let (from, to) = (a.min(b), a.max(b));
        let (_, top, _) = self.flow.caret(&self.doc, &self.book, from);
        let (_, low, high) = self.flow.caret(&self.doc, &self.book, to);
        self.stain_rows(self.sheet.y(top), self.sheet.y(low + high));
    }
    /// Абзацы целиком, вместе с ячейками, в которых они стоят.
    fn stain_paras(&mut self, first: usize, last: usize) {
        let (from, to) = self.flow.reach(&self.doc, first, last);
        self.stain_rows(self.sheet.y(from), self.sheet.y(to));
    }
    fn stain_note(&mut self) {
        if let Some(place) = self.noted {
            self.stain(place);
        }
    }
    /// Место курсора. В простом тексте подсвечена вся его строка, а в полосе слева — номер.
    fn stain_caret(&mut self) {
        let Some(caret) = self.caret() else { return };
        let Some(grid) = self.sheet.grid else { return self.stain(caret) };
        let row = Rect::new(grid.edge, caret.y, self.sheet.size.0 - grid.edge, grid.line);
        self.stain(row);
        if grid.numbers {
            let y = floor(self.sheet.y(self.flow.line_top(self.at.para, 0))) as i32;
            self.stain(Rect { y, w: grid.from - grid.edge, ..row });
        }
    }

    // ---- Курсор и выделение ----

    fn selection(&self) -> Option<(Pos, Pos)> {
        (self.at != self.anchor).then(|| (self.at.min(self.anchor), self.at.max(self.anchor)))
    }
    /// Прямоугольник курсора в окне.
    fn caret(&self) -> Option<Rect> {
        if self.flow.laid.is_empty() {
            return None;
        }
        let (x, top, high) = self.flow.caret(&self.doc, &self.book, self.at);
        let scale = self.sheet.scale();
        let y = floor(self.sheet.y(top)) as i32;
        // Между буквами документа курсор стоит посередине, а у клетки простого текста — по её левому краю.
        let back = if self.plain() { 0 } else { 1 };
        Some(Rect::new(round(self.sheet.text(&self.doc.page) + x * scale) - back, y, 2, round(high * scale)))
    }
    /// Поставить курсор. `select` — тянуть за ним выделение (держат Shift или кнопку мыши).
    fn go(&mut self, to: Pos, select: bool) {
        self.whole = None;
        self.stain_caret();
        let anchor = if select { self.anchor } else { to };
        let (was, now) = (self.doc.chosen(self.at.min(self.anchor), self.at.max(self.anchor)), self.doc.chosen(to.min(anchor), to.max(anchor)));
        if let (Chosen::Text(..), Chosen::Text(..)) = (&was, &now)
            && self.doc.paras[self.at.para].home == self.doc.paras[to.para].home
        {
            if let Some((from, till)) = self.selection() {
                // Выделение меняется только между прежним и новым курсором; снимается — целиком.
                if select { self.stain_between(self.at, to) } else { self.stain_between(from, till) }
            } else if select && to != self.at {
                self.stain_between(self.at, to);
            }
        } else if was != now {
            // Выделены ячейки — или выделение перешагнуло край таблицы: меняется всё, что было выделено, и всё, что стало.
            for (one, other) in [(self.at, self.anchor), (to, anchor)] {
                if one != other {
                    self.stain_paras(one.para.min(other.para), one.para.max(other.para));
                }
            }
        }
        (self.at, self.anchor) = (to, anchor);
        (self.typing, self.style) = (false, None);
        self.awake();
    }
    /// Курсор только что двигали: он горит, а мигание начинается заново.
    fn awake(&mut self) {
        (self.lit, self.blink) = (true, os::clock_us() + BLINK);
        if self.root() == 0 {
            self.text_at = self.at;
        }
        self.stain_caret();
        self.look_at_caret();
    }
    /// Прокрутить так, чтобы курсор был виден.
    fn look_at_caret(&mut self) {
        let Some(caret) = self.caret() else { return };
        let high = self.sheet.size.1;
        if let Some(grid) = self.sheet.grid {
            let low = grid.top + grid.rows * grid.line;
            if caret.y < grid.top {
                self.scroll(self.sheet.scroll + caret.y - high / 4);
            } else if caret.y >= low {
                self.scroll(self.sheet.scroll + caret.bottom() - high * 3 / 4);
            }
            let quarter = (grid.to - grid.from) / 4;
            if caret.x < grid.from {
                self.slide(self.sheet.side + caret.x - grid.from - quarter);
            } else if caret.x > grid.to {
                self.slide(self.sheet.side + caret.x - grid.to + quarter);
            }
            return;
        }
        if caret.y < 4 {
            self.scroll(self.sheet.scroll + caret.y - high / 4);
        } else if caret.bottom() > high - 4 {
            // Не по строчке, а сразу на четверть окна: прокрутка перерисовывает весь лист, и делать её на каждой новой
            // строке набора — расточительно.
            self.scroll(self.sheet.scroll + caret.bottom() - high * 3 / 4);
        }
        // Лист шире окна: курсор ушёл за боковой край — туда же сдвигается и лист.
        let wide = self.sheet.size.0;
        if caret.x < 4 {
            self.slide(self.sheet.side + caret.x - wide / 4);
        } else if caret.right() > wide - 4 {
            self.slide(self.sheet.side + caret.right() - wide * 3 / 4);
        }
    }
    /// Сдвинуть вбок лист, который шире окна.
    fn slide(&mut self, to: i32) {
        let was = self.sheet.side;
        self.sheet.slide(to, &self.doc.page);
        if self.sheet.side != was {
            self.adapt();
            self.stain_all();
        }
    }
    fn scroll(&mut self, to: i32) {
        let to = self.sheet.whole(to).clamp(0, self.sheet.deepest(self.flow.height()));
        if to != self.sheet.scroll {
            self.sheet.scroll = to;
            self.stain_all();
        }
    }
    fn zoom(&mut self, fit: Fit) {
        if fit == self.sheet.fit {
            return;
        }
        // Место, на которое смотрят, остаётся на той же высоте окна. Начало документа остаётся началом.
        let (middle, start) = (self.sheet.tape(self.sheet.size.1 / 2), self.sheet.scroll == 0);
        (self.sheet.fit, self.sheet.side) = (fit, 0);
        self.settle();
        let y = floor(self.sheet.y(middle)) as i32;
        let to = if start { 0 } else { self.sheet.scroll + y - self.sheet.size.1 / 2 };
        self.sheet.scroll = to.clamp(0, self.sheet.deepest(self.flow.height()));
        self.stain_all();
        let percent = round(self.sheet.zoom);
        let (name, value) = match fit {
            Fit::Between => ("zoom.between", None),
            Fit::Sheet => ("zoom.sheet", Some("sheet".into())),
            Fit::Text => ("zoom.text", Some("text".into())),
            Fit::Percent(zoom) => ("", Some(format!("{zoom}"))),
        };
        self.say(if name.is_empty() { format!("{percent} %") } else { format!("{}: {percent} %", self.words.say(name)) });
        // В следующий раз документ откроется в том же масштабе: кому буквы мелки сегодня, тому они мелки и завтра.
        let _ = match value {
            Some(value) => self.settings.set(ZOOM, &value),
            None => self.settings.remove(ZOOM),
        };
    }
    /// Соседний масштаб крупнее (`up`) или мельче. Ступени — круглые числа и три правила, каждое на своём месте среди них.
    fn step_zoom(&self, up: bool) -> Option<Fit> {
        let far = |fit: &Fit| (self.sheet.zoom_of(*fit, &self.doc.page) - self.sheet.zoom) * if up { 1.0 } else { -1.0 };
        let all = [Fit::Between, Fit::Sheet, Fit::Text].into_iter().chain(ZOOMS.map(Fit::Percent));
        all.filter(|fit| far(fit) > 0.5).min_by(|one, other| far(one).total_cmp(&far(other)))
    }
    /// Место на строку выше или ниже (на `by` точек), на той же вертикали.
    fn beside(&mut self, by: i32) -> Pos {
        let (x, top, high) = self.flow.caret(&self.doc, &self.book, self.at);
        let goal = *self.goal.get_or_insert(x);
        let scale = self.sheet.scale();
        let (first, last) = self.doc.story(self.at.para);
        let ends = [Pos { para: first, at: 0 }, self.doc.end_of(self.at.para)];
        // На строку — внутри своего текста: из таблицы выйти можно, а в колонтитул стрелка не уводит.
        if by.abs() == 1 {
            return self.flow.beside(&self.doc, &self.book, self.at, goal, by > 0).unwrap_or(ends[usize::from(by > 0)]);
        }
        let y = top + high / 2.0 + by as f32 / scale;
        let from = self.flow.line_top(first, 0);
        let to = self.flow.line_top(last, 0) + self.flow.laid[last].tall();
        if y < from || y >= to { ends[usize::from(y >= to)] } else { self.flow.hit_near(&self.doc, &self.book, self.at.para, goal, y) }
    }

    // ---- Правка ----

    /// Разложить документ заново там, где он изменился, и пометить испорченное.
    fn lay_out(&mut self) {
        if self.book.is_empty() {
            return;
        }
        if self.plain() {
            self.fit_grid();
        }
        let Some(change) = self.flow.sync(&mut self.doc, &self.book) else { return };
        // Остальное стоит, где стояло.
        let to = if change.to == f32::MAX { self.sheet.size.1 as f32 } else { self.sheet.y(change.to) };
        self.stain_rows(self.sheet.y(change.from), to.min(self.sheet.size.1 as f32));
        // Без переноса самая длинная строка могла стать длиннее окна — или перестать: внизу появится или уйдёт дорожка.
        if let Some(grid) = self.sheet.grid.filter(|_| !self.taste.mesh.wrap) {
            let wide = round(self.flow.widest() * self.sheet.scale()) + grid.cell;
            let new = Grid::new(self.sheet.size, grid.edge, &self.taste, self.doc.paras.len(), wide);
            if new != grid {
                self.sheet.grid = Some(new);
                self.sheet.slide(self.sheet.side, &self.doc.page);
                if (new.top, new.rows) != (grid.top, grid.rows) {
                    self.stain_all();
                } else if let Some(foot) = new.foot(self.sheet.size.1) {
                    self.stain(foot);
                }
            }
        }
    }
    /// После правки: курсор — сюда, выделения нет.
    fn after(&mut self, at: Pos) {
        self.lay_out();
        (self.at, self.anchor, self.goal) = (at, at, None);
        // Набранное в надписи всегда видно: перестало помещаться — она растёт.
        if self.root() != 0 && self.doc.let_grow(self.root()) {
            self.lay_out();
        }
        self.awake();
    }
    /// Перед правкой: курсор и выделение стоят на прежних строках — эти места надо перерисовать.
    fn before(&mut self) {
        self.stain_caret();
        if let Some((from, to)) = self.selection() {
            let within = self.doc.paras[from.para].home == self.doc.paras[to.para].home;
            if within { self.stain_between(from, to) } else { self.stain_paras(from.para, to.para) }
        }
    }
    fn drop_selection(&mut self) -> bool {
        let Some((from, to)) = self.selection() else { return false };
        self.at = self.doc.remove(from, to);
        self.anchor = self.at;
        true
    }
    fn insert(&mut self, text: &str, join: bool) {
        self.before();
        let style = self.style;
        let replaced = self.drop_selection();
        let style = style.unwrap_or_else(|| self.doc.style_at(self.at));
        let at = self.doc.insert(self.at, text, style, join && !replaced);
        self.after(at);
        self.style = Some(style).filter(|_| join);
    }
    fn letter(&mut self, sign: char) {
        // Новое слово — новый шаг отмены: Ctrl+Z убирает по слову.
        let ended = self.doc.text(self.at.para)[..self.at.at].ends_with(char::is_whitespace);
        let join = self.typing && !(ended && !sign.is_whitespace());
        self.insert(sign.encode_utf8(&mut [0; 4]), join);
        self.typing = true;
    }
    /// Стереть от курсора до `to`, а если что-то выделено — выделенное.
    fn erase(&mut self, to: Pos) {
        self.before();
        if !self.drop_selection() {
            let (from, till) = (self.at.min(to), self.at.max(to));
            // Граница ячейки, сноски, колонтитула не стирается: Backspace в их начале просто ничего не делает.
            if self.doc.paras[from.para].home == self.doc.paras[till.para].home {
                self.at = self.doc.remove(from, till);
            }
        }
        self.typing = false;
        self.after(self.at);
    }
    fn undo(&mut self, back: bool) {
        self.before();
        match if back { self.doc.undo() } else { self.doc.redo() } {
            Some(at) => {
                self.typing = false;
                // Отменённая правка могла поставить курсор в абзац, которого уже нет.
                let para = at.para.min(self.doc.paras.len() - 1);
                let at = at.at.min(self.doc.text(para).len());
                self.after(Pos { para, at });
            }
            None => self.tell(if back { "undo.none" } else { "redo.none" }),
        }
    }
    /// Жирный, курсив, подчёркнутый: есть у всего выделенного — снять, иначе — поставить.
    fn mark(&mut self, mark: u8) {
        // Верхний и нижний индексы сразу не бывают: один снимает другой.
        let other = match mark {
            doc::SUPER => doc::SUB,
            doc::SUB => doc::SUPER,
            _ => 0,
        };
        let whole = match self.selection() {
            Some((from, to)) => self.doc.copy(from, to).parts.iter().flat_map(|part| &part.runs).all(|run| self.doc.chars.get(run.style).marks & mark != 0), // пустые ячейки не в счёт
            None => self.doc.chars.get(self.current()).marks & mark != 0,
        };
        self.dress(|look| CharStyle { marks: if whole { look.marks & !mark } else { (look.marks | mark) & !other }, ..look });
    }
    /// Сменить оформление выделенного, а если не выделено ничего — того, что наберут дальше.
    fn dress(&mut self, change: impl Fn(CharStyle) -> CharStyle) {
        let Some((from, to)) = self.selection() else {
            let now = self.doc.chars.get(self.current());
            self.style = Some(self.doc.chars.id(change(now)));
            return;
        };
        self.doc.restyle(from, to, change);
        self.lay_out();
        self.stain_paras(from.para, to.para);
        self.typing = false;
    }
    fn reshape(&mut self, change: impl Fn(ParaStyle) -> ParaStyle) {
        self.before();
        let (from, to) = self.selection().unwrap_or((self.at, self.at));
        let parts = self.doc.parts(from, to).into_iter().map(|(from, to)| (from.para, to.para)).collect();
        self.doc.reshape_all(parts, change);
        self.lay_out();
        self.typing = false;
        self.awake();
    }
    fn align(&mut self, align: Align) {
        self.reshape(|shape| ParaStyle { align, ..shape });
    }

    // ---- Буфер обмена ----

    fn copy(&mut self, cut: bool) {
        let Some((from, to)) = self.selection() else { return };
        let piece = self.doc.copy(from, to);
        let plain = piece.plain().replace([doc::OBJECT, doc::ANCHOR], "");
        if clipboard::put_text(&plain).is_err() {
            return self.tell("memory");
        }
        // Из простого текста берём одни буквы: вставленные в документ, они станут такими, как слова вокруг.
        self.own = (!self.plain()).then_some((plain, piece));
        if cut {
            self.erase(from);
        }
    }
    fn paste(&mut self) {
        let Some(text) = clipboard::text() else { return self.tell("paste.none") };
        // В буфере всё ещё то, что положили мы сами, — вставляем с оформлением.
        if let Some((_, piece)) = self.own.as_ref().filter(|(plain, _)| *plain == text && self.doc.mesh.is_none()) {
            let piece = piece.clone();
            self.before();
            self.drop_selection();
            let at = self.doc.paste(self.at, piece);
            return self.after(at);
        }
        self.insert(&text.replace("\r\n", "\n").replace('\r', "\n"), false);
    }

    // ---- Столбец команд ----

    /// Показать или спрятать столбец.
    fn show_bar(&mut self, state: State) {
        if state == self.bar.state {
            return;
        }
        let (was, now) = (self.bar.visible(), state != State::Hidden);
        self.bar.state = state;
        (self.edge, self.left_bar) = (None, None);
        if was && !now {
            // Под столбцом был стол, а при крупном масштабе — и край листа: возвращаем.
            (self.bar.tip, self.bar.focus) = (None, None);
            self.stain(Rect::new(0, 0, bar::SPAN, self.sheet.size.1));
            if !self.met {
                self.first = Some(os::clock_us() + 4_600_000);
            }
        }
        if !was && now && self.first.take().is_some() {
            self.stain(bar::FIRST);
        }
        self.bar.forget();
        // Столбец закрепили или открепили — простому тексту досталось другое место.
        if self.sheet.grid.is_some_and(|grid| (grid.edge > 0) != (state == State::Pinned)) {
            self.regrid();
        }
    }
    /// Человек вызвал столбец сам: подсказывать, где он, больше не нужно.
    fn call_bar(&mut self, state: State) {
        self.show_bar(state);
        if !self.met {
            self.met = true;
            let _ = self.settings.set("texts.met", "yes");
        }
    }
    fn act(&mut self, act: Act) {
        match act {
            // Закреплённый поверх текста столбец закрыл бы начало каждой строки: здесь он только показывается.
            Act::Pin if self.bar.loose() && self.bar.visible() => self.tell("pin.over"),
            Act::Pin if self.bar.loose() => self.call_bar(State::Shown),
            Act::Pin => self.call_bar(if self.bar.state == State::Pinned { State::Shown } else { State::Pinned }),
            Act::Close => self.want(After::Close),
            Act::New => self.want(After::New),
            Act::Open => self.choose_file(false, None),
            Act::Save => self.save(),
            Act::SaveAs => self.choose_file(true, None),
            Act::Undo => self.undo(true),
            Act::Redo => self.undo(false),
            Act::Bold => self.mark(doc::BOLD),
            Act::Italic => self.mark(doc::ITALIC),
            Act::Underline => self.mark(doc::UNDERLINE),
            Act::Strike => self.mark(doc::STRIKE),
            Act::Super => self.mark(doc::SUPER),
            Act::Sub => self.mark(doc::SUB),
            Act::Clear => self.dress(|look| CharStyle { font: look.font, size: look.size, link: look.link, ..CharStyle::PLAIN }),
            Act::Left => self.align(Align::Left),
            Act::Center => self.align(Align::Center),
            Act::Right => self.align(Align::Right),
            Act::Justify => self.align(Align::Justify),
            Act::Outdent => self.reshape(|shape| ParaStyle { left: (shape.left - 720).max(0), ..shape }),
            Act::Indent => self.reshape(|shape| ParaStyle { left: (shape.left + 720).min(7200), ..shape }),
            Act::Break => {
                self.insert("\n", false);
                let para = self.at.para;
                self.doc.reshape(para, para, |shape| ParaStyle { page_before: true, ..shape });
                self.lay_out();
                self.awake();
            }
            Act::Smaller | Act::Bigger if self.plain() => {
                if let Some(cell) = self.taste.step(act == Act::Bigger) {
                    self.cell(cell);
                }
            }
            Act::Smaller | Act::Bigger => {
                if let Some(fit) = self.step_zoom(act == Act::Bigger) {
                    self.zoom(fit);
                }
            }
            Act::Zoom => self.pull_down(if self.plain() { Which::Cell } else { Which::Zoom }),
            Act::Wrap => {
                self.tune(|taste| taste.mesh.wrap = !taste.mesh.wrap);
                self.tell(if self.taste.mesh.wrap { "wrap.on" } else { "wrap.off" });
            }
            Act::Lines => self.tune(|taste| taste.numbers = !taste.numbers),
            Act::Tabs => self.pull_down(Which::Tabs),
            Act::Codec => self.pull_down(Which::Codec),
            Act::Ends => self.pull_down(Which::Ends),
            Act::Theme => {
                let _ = self.settings.set("texts.theme", if self.look.light { "dark" } else { "light" });
            }
            Act::Window => {
                self.full = !self.full;
                let _ = self.open_window();
                self.look_at_caret();
            }
            Act::Font => self.pull_down(if self.plain() { Which::Face } else { Which::Font }),
            Act::Size => self.pull_down(Which::Size),
            Act::Table => self.pull_down(Which::Table),
            Act::Keys => self.all_keys(),
            _ => self.tell("later"),
        }
    }
    /// Нажать кнопку столбца клавишей: не работает — сказать почему.
    fn press(&mut self, act: Act) {
        match self.face(act) {
            Face::Off(why) => self.tell(why),
            _ => self.act(act),
        }
    }
    /// Вид кнопки: работает, включена или почему выключена.
    fn face(&self, act: Act) -> Face {
        let look = self.doc.chars.get(self.current());
        let align = self.doc.shapes.get(self.doc.paras[self.at.para].shape).align;
        let on = |yes: bool| if yes { Face::On } else { Face::Plain };
        let open = |which: Which| if self.pull.as_ref().is_some_and(|pull| pull.which == which) { Face::Open } else { Face::Plain };
        if self.plain() {
            return match act {
                Act::Undo if !self.doc.can_undo() => Face::Off("undo.none"),
                Act::Redo if !self.doc.can_redo() => Face::Off("redo.none"),
                Act::Smaller if self.taste.step(false).is_none() => Face::Off("zoom.least"),
                Act::Bigger if self.taste.step(true).is_none() => Face::Off("zoom.most"),
                Act::Zoom => open(Which::Cell),
                Act::Font => open(Which::Face),
                Act::Tabs => open(Which::Tabs),
                Act::Codec => open(Which::Codec),
                Act::Ends => open(Which::Ends),
                Act::Wrap => on(self.taste.mesh.wrap),
                Act::Lines => on(self.taste.numbers),
                Act::Find => Face::Off("later"),
                _ if bar::acts(true).chain([Act::Pin, Act::Close]).any(|one| one == act) => Face::Plain,
                // Всё остальное — оформление и вставка.
                _ => Face::Off("plain.none"),
            };
        }
        match act {
            Act::Undo if !self.doc.can_undo() => Face::Off("undo.none"),
            Act::Redo if !self.doc.can_redo() => Face::Off("redo.none"),
            Act::Bold => on(look.marks & doc::BOLD != 0),
            Act::Italic => on(look.marks & doc::ITALIC != 0),
            Act::Underline => on(look.marks & doc::UNDERLINE != 0),
            Act::Strike => on(look.marks & doc::STRIKE != 0),
            Act::Super => on(look.marks & doc::SUPER != 0),
            Act::Sub => on(look.marks & doc::SUB != 0),
            Act::Left => on(align == Align::Left),
            Act::Center => on(align == Align::Center),
            Act::Right => on(align == Align::Right),
            Act::Justify => on(align == Align::Justify),
            Act::Font if self.pull.as_ref().is_some_and(|pull| pull.which == Which::Font) => Face::Open,
            Act::Size if self.pull.as_ref().is_some_and(|pull| pull.which == Which::Size) => Face::Open,
            Act::Table if self.pull.as_ref().is_some_and(|pull| pull.which == Which::Table) => Face::Open,
            Act::Zoom if self.pull.as_ref().is_some_and(|pull| pull.which == Which::Zoom) => Face::Open,
            Act::Smaller if self.step_zoom(false).is_none() => Face::Off("zoom.least"),
            Act::Bigger if self.step_zoom(true).is_none() => Face::Off("zoom.most"),
            // С новой страницы начинается текст, а не ячейка, сноска или колонтитул.
            Act::Break if self.doc.paras[self.at.para].home != 0 => Face::Off("break.here"),
            Act::Style => Face::Off("later"),
            Act::Page | Act::Find | Act::Ink | Act::Marker | Act::Para | Act::Bullets | Act::Numbers | Act::Spacing => Face::Off("later"),
            Act::Picture | Act::Link | Act::Sign | Act::Gaps | Act::Ruler | Act::Marks => Face::Off("later"),
            _ => Face::Plain,
        }
    }
    /// Каким оформлением написано место курсора — или начало выделенного.
    fn current(&self) -> u16 {
        match self.selection() {
            Some((from, _)) if from.at < self.doc.text(from.para).len() => self.doc.style_at(Pos { at: walk::next(self.doc.text(from.para), from.at), ..from }),
            _ => self.style.unwrap_or_else(|| self.doc.style_at(self.at)),
        }
    }
    /// Мышь над столбцом: подсветка, подсказка, нажатие. `true` — мышь занята столбцом, документу она не достаётся.
    fn over_bar(&mut self, mouse: &Mouse) -> bool {
        let now = os::clock_us();
        let under = self.bar.under(mouse.x, mouse.y).filter(|_| !self.dragging);
        if under != self.bar.hover {
            (self.bar.hover, self.hovering, self.bar.tip) = (under, now, None);
        }
        let inside = self.bar.visible() && mouse.x < bar::WIDE;
        self.edge = if !self.bar.visible() && mouse.x < 4 && !self.dragging { self.edge.or(Some(now)) } else { None };
        self.left_bar = if self.bar.state == State::Shown && !inside && self.bar.focus.is_none() { self.left_bar.or(Some(now)) } else { None };
        if mouse.pressed(1) && (inside || under.is_some()) {
            (self.held, self.bar.tip, self.bar.focus) = (under, None, None);
            return true;
        }
        if mouse.released(1)
            && let Some(act) = self.held.take()
        {
            if under == Some(act) {
                match self.face(act) {
                    Face::Off(why) if act != Act::Pin && act != Act::Close => self.tell(why),
                    _ => self.act(act),
                }
            }
            return true;
        }
        (inside || under.is_some()) && !self.dragging
    }
    /// Мышь над плитками в углу. `true` — нажатие досталось им: курсор в документе остаётся, где стоял.
    fn over_corner(&mut self, mouse: &Mouse) -> bool {
        let inside = !self.dragging && !self.info.away && self.info.place(self.sheet.size).has(mouse.x, mouse.y);
        let place = self.info.under(self.sheet.size, mouse.x, mouse.y).filter(|_| inside);
        let under = place.map(|(button, _)| button);
        if under != self.hot {
            self.hot = under;
            self.hint();
        }
        if mouse.pressed(1) {
            self.pressed = under;
        } else if mouse.released(1)
            && let Some(button) = self.pressed.take()
            && under == Some(button)
        {
            match button {
                Button::Codec => self.pull_from(Which::Codec, Some(self.info.place(self.sheet.size))),
                Button::Ends => self.pull_from(Which::Ends, Some(self.info.place(self.sheet.size))),
                _ => self.tile(place, false),
            }
        }
        inside && mouse.lines == 0
    }
    /// Нажали на кнопку плиток: дальше всё делает оболочка — так же, как у себя на рабочем столе. `menu` — правой кнопкой.
    fn tile(&self, place: Option<(Button, Rect)>, menu: bool) {
        let Some((button, at)) = place else { return };
        let tile = match button {
            Button::Language => Tile::Language,
            Button::Sound => Tile::Sound,
            Button::Wifi => Tile::Network,
            Button::Codec | Button::Ends => return,
        };
        // Отказ значит, что окно не впереди или уже открыта другая панель: делать нечего.
        let _ = Shell::open().and_then(|shell| shell.tile(self.window, at, tile, menu));
    }
    /// Подсказка к кнопке под указателем: рисует её оболочка, у всех программ одинаково.
    fn hint(&self) {
        let (sound, wifi) = (self.around.sound, self.around.wifi.as_ref());
        let (text, keys) = match self.hot {
            None => (String::new(), String::new()),
            Some(Button::Codec) => (self.words.say("tip.codec.open").into(), "Alt+E".into()),
            Some(Button::Ends) => (self.words.say("tip.ends").into(), "Alt+L".into()),
            Some(Button::Language) => (self.words.say("tip.language").into(), self.switch_keys()),
            Some(Button::Sound) => match sound {
                Some(sound) if !sound.silent() => (self.words.say("tip.sound").replace('%', &format!("{} %", sound.volume)), String::new()),
                _ => (self.words.say("tip.mute").into(), String::new()),
            },
            Some(Button::Wifi) => match wifi {
                Some(wifi) if wifi.state == WIFI_JOINED => (format!("Wi-Fi: {}", wifi.name), String::new()),
                Some(wifi) if wifi.state == WIFI_OFF => (self.words.say("tip.wifi.off").into(), String::new()),
                _ => (self.words.say("tip.wifi.none").into(), String::new()),
            },
        };
        let _ = Shell::open().and_then(|shell| shell.hint(self.window, &text, &keys));
    }
    /// Какими клавишами переключают язык: человек выбирает их в «Настройках», обычно это Ctrl+Shift.
    fn switch_keys(&self) -> String {
        let chord = self.settings.get("input.switch").unwrap_or_else(|_| "ctrl-shift".into());
        let key = |part: &str| match part {
            "gui" => String::from("Win"),
            part => part.chars().take(1).flat_map(char::to_uppercase).chain(part.chars().skip(1)).collect(),
        };
        chord.split('-').map(key).collect::<Vec<String>>().join("+")
    }
    /// Клавиши, пока выбор стоит в столбце. `true` — клавиша была для него.
    fn key_bar(&mut self, key: &Key) -> bool {
        let Some(now) = self.bar.focus else { return false };
        let step = match key.code {
            INPUT_KEY_LEFT => (-1, 0),
            INPUT_KEY_RIGHT => (1, 0),
            INPUT_KEY_UP => (0, -1),
            INPUT_KEY_DOWN => (0, 1),
            INPUT_KEY_ENTER | INPUT_KEY_PAD_ENTER => {
                match self.face(now) {
                    Face::Off(why) => self.tell(why),
                    _ => self.act(now),
                }
                return true;
            }
            INPUT_KEY_SPACE => {
                self.act(Act::Pin);
                return true;
            }
            INPUT_KEY_ESC => {
                (self.bar.focus, self.bar.tip) = (None, None);
                if self.bar.state == State::Shown {
                    self.show_bar(State::Hidden);
                }
                return true;
            }
            _ => return false,
        };
        let to = self.bar.beside(Some(now), step.0, step.1).or(Some(now));
        (self.bar.focus, self.bar.tip) = (to, to);
        true
    }

    // ---- Клавиши и мышь ----

    fn input(&mut self, input: Input) {
        match input {
            Input::Key(Key { code: INPUT_KEY_LEFT_CTRL | INPUT_KEY_RIGHT_CTRL, down, .. }) => self.mods.0 = down,
            Input::Key(Key { code: INPUT_KEY_LEFT_SHIFT | INPUT_KEY_RIGHT_SHIFT, down, .. }) => self.mods.1 = down,
            Input::Key(key) => self.mods = (key.ctrl, key.shift),
            Input::Focus(..) => self.mods = (false, false), // клавишу могли отпустить уже в другом окне
            _ => {}
        }
        match input {
            Input::Key(key) if key.down && self.over() => self.key_over(&key),
            Input::Mouse(mouse) if self.over() => self.point_over(&mouse),
            Input::Key(key) if key.down && self.pull.is_some() => self.key_pull(key),
            Input::Mouse(mouse) if self.pull.is_some() => self.point_pull(&mouse),
            Input::Mouse(mouse) if mouse.pressed(1) && mouse.twice && os::clock_us() < self.deaf => {}
            Input::Key(key) if key.down => self.key(key),
            Input::Mouse(mouse) => self.pointer(mouse),
            // Поверх листа уже открыт вопрос или выбор файла: сначала он, документ закрывают следующим разом.
            Input::Close(_) if self.over() => self.cancel(),
            Input::Close(_) => self.want(After::Close),
            Input::Items(_, at) => self.items(at),
            Input::Language => {
                // В поле имени видно, каким языком печатают.
                if let Some(chooser) = &mut self.chooser {
                    chooser.dirty = true;
                }
                if let Some(ask) = &mut self.ask {
                    ask.dirty = true;
                }
                if let Some(pull) = &mut self.pull {
                    pull.dirty = true;
                }
            }
            Input::Changed => {
                // Экран поднят заново или сменилась тема: окно могло пропасть вместе с ним.
                if self.screen.state().is_ok_and(|state| state.ready) && self.screen.pointer(self.window, SCREEN_ARROW).is_err() {
                    let _ = self.open_window();
                }
                self.choose();
            }
            _ => {}
        }
    }
    fn key(&mut self, key: Key) {
        match key.code {
            F11 => return self.act(Act::Window),
            INPUT_KEY_F1 => return self.all_keys(),
            F10 => {
                // F10 ставит выбор в столбец, ещё раз — возвращает в текст.
                if self.bar.focus.is_some() {
                    (self.bar.focus, self.bar.tip) = (None, None);
                } else {
                    if !self.bar.visible() {
                        self.call_bar(State::Shown);
                    }
                    let first = self.bar.beside(None, 0, 0);
                    (self.bar.focus, self.bar.tip) = (first, first);
                }
                return;
            }
            _ => {}
        }
        if self.book.is_empty() || key.gui {
            return;
        }
        if self.key_bar(&key) {
            return;
        }
        if key.ctrl && !key.alt {
            return self.command(key);
        }
        if key.alt && !key.ctrl && !key.shift {
            // Alt и буква — кнопка столбца, у которой они написаны в подсказке.
            let letter = key.code.checked_sub(INPUT_KEY_A).filter(|number| *number < 26).map(|number| (b'A' + number as u8) as char);
            if let Some(act) = letter.and_then(|letter| bar::by_letter(self.plain(), letter)) {
                match self.face(act) {
                    Face::Off(why) => self.tell(why),
                    _ => self.act(act),
                }
            }
            return;
        }
        if self.whole_frame() {
            self.whole = None;
            match key.code {
                INPUT_KEY_DELETE | INPUT_KEY_BACKSPACE => return self.deed(parts::Deed::DropFrame),
                INPUT_KEY_ESC => return,
                _ => {}
            }
        }
        // Печатают в документ — столбец, если он не закреплён, уступает место тексту.
        if key.sign.is_some() && !key.alt && self.bar.state == State::Shown {
            self.show_bar(State::Hidden);
        }
        let Pos { para, at } = self.at;
        let len = self.doc.text(para).len();
        // В простом тексте страница — всё, что видно, кроме одной строки: по ней глаз находит, где он был.
        let page = self.sheet.grid.map_or(self.sheet.size.1 * 7 / 8, |grid| (grid.rows - 1).max(1) * grid.line);
        let moved = match key.code {
            INPUT_KEY_LEFT if !key.shift && self.selection().is_some() => self.selection().map(|(from, _)| from),
            INPUT_KEY_RIGHT if !key.shift && self.selection().is_some() => self.selection().map(|(_, to)| to),
            INPUT_KEY_LEFT => Some(self.left()),
            INPUT_KEY_RIGHT => Some(self.right()),
            INPUT_KEY_UP | INPUT_KEY_DOWN | INPUT_KEY_PAGE_UP | INPUT_KEY_PAGE_DOWN => {
                let goal = self.goal;
                let to = match key.code {
                    INPUT_KEY_UP => self.beside(-1),
                    INPUT_KEY_DOWN => self.beside(1),
                    INPUT_KEY_PAGE_UP => self.beside(-page),
                    _ => self.beside(page),
                };
                let goal = goal.or(self.goal);
                self.go(to, key.shift);
                self.goal = goal;
                return;
            }
            INPUT_KEY_HOME | INPUT_KEY_END => {
                let rows = &self.flow.laid[para].lines;
                let line = rows.iter().rposition(|row| row.from as usize <= at).unwrap_or(0);
                let last = line + 1 == rows.len();
                // Конец перенесённой строки — перед пробелом, на котором она порвана.
                let end = if last { len } else { walk::back(self.doc.text(para), rows[line].to as usize) };
                Some(Pos { para, at: if key.code == INPUT_KEY_HOME { rows[line].from as usize } else { end } })
            }
            _ => None,
        };
        if let Some(to) = moved {
            self.goal = None;
            return self.go(to, key.shift);
        }
        match key.code {
            INPUT_KEY_ENTER | INPUT_KEY_PAD_ENTER => {
                // Перед таблицей, с которой документ начинается, встать негде — кроме как так.
                match self.selection().is_none().then(|| self.doc.open_above(self.at)).flatten() {
                    Some(at) => self.after(at),
                    None => self.insert(if key.shift && !self.plain() { "\u{000B}" } else { "\n" }, false),
                }
            }
            INPUT_KEY_TAB if self.next_cell(!key.shift) => {}
            INPUT_KEY_TAB => self.insert("\t", false),
            INPUT_KEY_BACKSPACE => self.erase(self.left()),
            INPUT_KEY_DELETE => self.erase(self.right()),
            INPUT_KEY_ESC if self.notice.shown() => self.notice.set(None),
            // Выделения нет, а курсор в сноске, колонтитуле или надписи — назад, в текст.
            INPUT_KEY_ESC if self.selection().is_none() && self.spot_kind() != parts::Spot::Text => self.deed(parts::Deed::Back),
            INPUT_KEY_ESC => self.go(self.at, false),
            _ => {
                if let Some(sign) = key.sign.filter(|_| !key.alt) {
                    self.letter(sign);
                }
            }
        }
        // Перевод строки, стирание, табуляция — не буквы слова: следующая буква начнёт новый шаг отмены.
        if key.sign.is_none() || matches!(key.code, INPUT_KEY_ENTER | INPUT_KEY_TAB) {
            self.typing = false;
        }
    }
    /// Буква слева от курсора; в начале абзаца — конец предыдущего.
    fn left(&self) -> Pos {
        let Pos { para, at } = self.at;
        // За край своего текста — из сноски в другую сноску, из колонтитула в текст — стрелка не уводит.
        match at {
            0 if para == self.doc.story(para).0 => self.at,
            0 => Pos { para: para - 1, at: self.doc.text(para - 1).len() },
            _ => Pos { para, at: walk::back(self.doc.text(para), at) },
        }
    }
    fn right(&self) -> Pos {
        let Pos { para, at } = self.at;
        let text = self.doc.text(para);
        if at < text.len() { Pos { para, at: walk::next(text, at) } } else if para < self.doc.story(para).1 { Pos { para: para + 1, at: 0 } } else { self.at }
    }
    /// Слово левее и правее: через границу абзаца — как обычная стрелка.
    fn word(&self, right: bool) -> Pos {
        let Pos { para, at } = self.at;
        let text = self.doc.text(para);
        match right {
            true if at < text.len() => Pos { para, at: walk::next_word(text, at) },
            true => self.right(),
            false if at > 0 => Pos { para, at: walk::back_word(text, at) },
            false => self.left(),
        }
    }
    fn command(&mut self, key: Key) {
        let moved = match key.code {
            INPUT_KEY_LEFT => Some(self.word(false)),
            INPUT_KEY_RIGHT => Some(self.word(true)),
            INPUT_KEY_HOME => Some(self.whole().0),
            INPUT_KEY_END => Some(self.whole().1),
            _ => None,
        };
        if let Some(to) = moved {
            self.goal = None;
            return self.go(to, key.shift);
        }
        match key.code {
            INPUT_KEY_BACKSPACE => return self.erase(self.word(false)),
            INPUT_KEY_DELETE => return self.erase(self.word(true)),
            INPUT_KEY_ENTER => {
                return match self.face(Act::Break) {
                    Face::Off(why) => self.tell(why),
                    _ => self.act(Act::Break),
                };
            }
            // Tab в таблице ходит по ячейкам, а сама табуляция ставится так.
            INPUT_KEY_TAB => return self.insert("\t", false),
            _ => {}
        }
        match key.sign.map(|sign| sign.to_ascii_lowercase()) {
            Some('a') if !key.shift => {
                self.stain_all();
                (self.anchor, self.at) = self.whole();
            }
            Some('c') if !key.shift => self.copy(false),
            Some('x') if !key.shift => self.copy(true),
            Some('v') => self.paste(),
            Some('z') => self.undo(!key.shift),
            Some('y') => self.undo(false),
            Some('s') if key.shift => self.act(Act::SaveAs),
            Some('s') => self.save(),
            Some('o') if !key.shift => self.act(Act::Open),
            Some('b') => self.press(Act::Bold),
            Some('i') => self.press(Act::Italic),
            Some('u') => self.press(Act::Underline),
            Some('l') => self.press(Act::Left),
            Some('e') => self.press(Act::Center),
            Some('r') => self.press(Act::Right),
            Some('j') => self.press(Act::Justify),
            Some('x') if key.shift => self.press(Act::Strike),
            Some('f') if key.shift => self.press(Act::Font),
            Some('p') if key.shift => self.press(Act::Size),
            Some('m') if !key.shift => self.press(Act::Clear),
            Some('.') => self.press(Act::Super),
            Some(',') => self.press(Act::Sub),
            Some('[') => self.press(Act::Outdent),
            Some(']') => self.press(Act::Indent),
            Some('n') => self.act(Act::New),
            Some('0') if self.plain() => self.cell(Taste::default().mesh.cell),
            Some('0') => self.zoom(Fit::Between),
            // «+» стоит на одной клавише с «=»: нажали с Shift или без него — человек хотел одного и того же.
            Some('=' | '+') => self.press(Act::Bigger),
            Some('-' | '_') => self.press(Act::Smaller),
            _ => {}
        }
    }
    /// Начало и конец того текста, в котором курсор: документа, сноски, колонтитула, надписи.
    fn whole(&self) -> (Pos, Pos) {
        (Pos { para: self.doc.story(self.at.para).0, at: 0 }, self.doc.end_of(self.at.para))
    }
    /// Точка окна — в твипах от начала колонки текста и ленты.
    fn spot(&self, x: i32, y: i32) -> (f32, f32) {
        ((x as f32 - self.sheet.text(&self.doc.page)) / self.sheet.scale(), self.sheet.tape(y))
    }
    /// В какое место документа попала точка окна.
    fn hit(&mut self, x: i32, y: i32) -> Pos {
        let (x, y) = self.spot(x, y);
        // Колонтитул виден на многих страницах: правим его на той, где щёлкнули.
        self.flow.page = self.flow.page_at(y);
        self.flow.hit(&self.doc, &self.book, x, y)
    }
    fn pointer(&mut self, mouse: Mouse) {
        if self.book.is_empty() {
            return;
        }
        self.mouse = (mouse.x, mouse.y);
        let aside = self.over_corner(&mouse);
        if !self.dragging
            && let Some(act) = self.plate.mouse(&mouse, &self.loads)
        {
            match act {
                Some(plate::Act::Stop(family)) => self.loads.drop(&family),
                Some(plate::Act::Again(family)) => {
                    if let Some(offer) = self.loads.of(&family).map(|load| load.offer.clone()) {
                        self.loads.begin(offer);
                    }
                }
                Some(plate::Act::Take(offer)) if offer.ask.is_empty() => self.load_font(&offer.family),
                Some(plate::Act::Take(offer)) => {
                    self.plate.answered(&offer.family);
                    self.ask_licence(&offer, false);
                }
                Some(plate::Act::Leave) => self.refuse_fonts(),
                None => return,
            }
            self.plate.dirty = true;
            return;
        }
        if !self.dragging
            && let Some(clear) = self.notice.mouse(&mouse)
        {
            if clear {
                self.notice.set(None);
            }
            return;
        }
        if self.over_track(&mouse) || self.over_bar(&mouse) || aside || self.over_edge(&mouse) {
            return;
        }
        self.over_talk(&mouse);
        if mouse.lines != 0 {
            // Листают — значит, читают: столбец с текста уходит сразу.
            if self.bar.over && self.bar.state == State::Shown && self.bar.focus.is_none() {
                self.show_bar(State::Hidden);
            }
            match self.mods {
                (true, _) => self.press(if mouse.lines > 0 { Act::Bigger } else { Act::Smaller }),
                (_, true) => self.slide(self.sheet.side - mouse.lines * self.sheet.grid.map_or(20, |grid| 2 * grid.cell)),
                _ => self.scroll(self.sheet.scroll - mouse.lines * self.sheet.grid.map_or(20, |grid| grid.line)),
            }
        }
        if mouse.pressed(1) {
            let to = self.hit(mouse.x, mouse.y);
            // Второй щелчок выделяет слово, третий — весь абзац.
            let count = if mouse.twice { 2 } else if self.clicks.0 == 2 && mouse.time.wrapping_sub(self.clicks.1) < 500 { 3 } else { 1 };
            self.clicks = (count, mouse.time);
            self.goal = None;
            if count == 1 {
                self.go(to, false);
                self.dragging = true;
                return;
            }
            let text = self.doc.text(to.para);
            let (from, end) = if count == 2 { walk::word_at(text, to.at) } else { (0, text.len()) };
            self.go(Pos { para: to.para, at: from }, false);
            self.go(Pos { para: to.para, at: end }, true);
        } else if mouse.released(1) {
            self.dragging = false;
        } else if self.dragging && mouse.down & 1 != 0 {
            self.drag();
        }
    }

    /// Дорожка под строками, которые длиннее окна. `true` — мышь занята ею.
    fn over_track(&mut self, mouse: &Mouse) -> bool {
        let Some(grid) = self.sheet.grid else { return false };
        let foot = grid.foot(self.sheet.size.1).filter(|_| !self.dragging);
        let inside = foot.is_some_and(|foot| foot.has(mouse.x, mouse.y)) && !(self.bar.visible() && mouse.x < bar::WIDE);
        if mouse.pressed(1) && inside {
            self.thumb = true;
        }
        if self.thumb {
            if mouse.down & 1 == 0 { self.thumb = false } else { self.slide(grid.side_at(mouse.x)) }
            return true;
        }
        inside && mouse.lines == 0
    }

    // ---- Меню правой кнопки ----

    /// Человек просит меню: правой кнопкой, правым Alt — тогда `at` — место указателя — или клавишей меню.
    fn items(&mut self, at: Option<(i32, i32)>) {
        if self.pull.is_some() {
            self.pull_up(); // открытый список закрывается, как от щелчка мимо
        }
        self.dragging = false;
        if self.over() || self.flow.laid.is_empty() {
            // Лист закрыт вопросом: своих пунктов нет, но ответить надо сразу — иначе меню появилось бы через полсекунды.
            self.offer(Menu::new("text", self.words.say("title")), at, (0, 0));
            return;
        }
        if let Some((x, y)) = at {
            (self.bar.hover, self.bar.tip, self.held) = (None, None, None);
            let place = self.info.under(self.sheet.size, x, y);
            if place.is_some() {
                return self.tile(place, true); // у языка, громкости и сети меню своё, системное
            }
            let aside = self.bar.visible() && x < bar::WIDE || self.bar.under(x, y).is_some() || self.info.place(self.sheet.size).has(x, y);
            let to = self.hit(x, y);
            // Показали на выделенное — действия с ним. Показали мимо — курсор идёт туда, как от левой кнопки.
            if !aside && self.selection().is_none_or(|(from, till)| to < from || to > till) {
                self.goal = None;
                self.go(to, false);
            }
        } else if self.bar.focus.is_some() {
            (self.bar.focus, self.bar.tip) = (None, None);
        }
        let now = self.now();
        let name = if self.path.is_empty() { self.words.say("new") } else { disk::name(&self.path) };
        let menu = menu::first(&self.words, name, &now);
        // Клавишей — под курсором, мышью — у указателя: это решит оболочка.
        let place = self.caret().map_or((self.sheet.size.0 / 2, self.sheet.size.1 / 2), |caret| (caret.x, caret.bottom().clamp(0, self.sheet.size.1 - 1)));
        self.offer(menu, at, place);
    }
    /// Отдать меню оболочке. Не вышло (меню уже не ждут) — и выбирать нечего.
    fn offer(&mut self, menu: Menu<Do>, at: Option<(i32, i32)>, place: (i32, i32)) {
        self.offered = menu.show(self.window, at, place, &self.menus).unwrap_or_default();
    }
    /// Что сейчас есть и что можно: от этого зависят пункты.
    fn now(&self) -> menu::Now {
        let text = self.doc.text(self.at.para);
        let (from, till) = walk::word_at(text, self.at.at);
        menu::Now {
            plain: self.plain(),
            changed: self.changed(),
            undo: self.doc.can_undo(),
            redo: self.doc.can_redo(),
            chosen: self.selection().map(|_| self.chosen_words()),
            paste: clipboard::text().is_some_and(|text| !text.is_empty()),
            filled: self.doc.end() != Pos::default(),
            cell: self.in_cell(),
            spot: self.spot_kind(),
            remarks: self.remarks_here(),
            word: from < till && text[from..till].chars().any(char::is_alphanumeric),
            para: !text.is_empty(),
            on: bar::acts(self.plain()).filter(|act| self.face(*act) == Face::On).collect(),
        }
    }
    /// Пункт выбрали.
    fn picked(&mut self, what: Do) {
        if self.over() {
            // Над листом окно файлов: выбрать могли только в его списках.
            if let (None, Some(chooser)) = (&self.ask, &mut self.chooser) {
                chooser.set(what);
            }
            return;
        }
        let Pos { para, at } = self.at;
        let long = self.doc.text(para).len();
        match what {
            Do::Act(act) => self.act(act),
            Do::Cut => self.copy(true),
            Do::Copy => self.copy(false),
            Do::Paste => self.paste(),
            Do::Delete => {
                if let Some((from, _)) = self.selection() {
                    self.erase(from);
                }
            }
            Do::Word => {
                let (from, till) = walk::word_at(self.doc.text(para), at);
                self.choose_part(Pos { para, at: from }, Pos { para, at: till });
            }
            Do::Para => self.choose_part(Pos { para, at: 0 }, Pos { para, at: long }),
            Do::All => {
                let (from, till) = self.whole();
                self.choose_part(from, till);
            }
            Do::Deed(deed) => self.deed(deed),
            Do::None => self.go(self.at, false),
            // Второе меню надо отдать сразу: оболочка ждёт его полсекунды и ставит на место первого.
            Do::More(sub) => {
                let now = self.now();
                let menu = menu::second(&self.words, sub, &now);
                self.offer(menu, None, (0, 0));
            }
            Do::Kind(_) | Do::Codec(_) => {} // окна файлов уже нет
        }
    }
    fn choose_part(&mut self, from: Pos, till: Pos) {
        self.goal = None;
        self.go(from, false);
        self.go(till, true);
    }
    fn drag(&mut self) {
        // Выделение не выходит из того текста, где началось: сноска и абзац над ней вместе не выделяются.
        let (x, y) = self.spot(self.mouse.0, self.mouse.1.clamp(0, self.sheet.size.1 - 1));
        let to = self.flow.hit_near(&self.doc, &self.book, self.anchor.para, x, y);
        if to != self.at {
            self.go(to, true);
        }
    }

    // ---- Время и рисование ----

    fn tick(&mut self) {
        let now = os::clock_us();
        if self.tick_over() {
            return; // лист затемнён и ждёт: на нём не мигает и не едет ничего
        }
        self.tick_fonts();
        // Выделение тянут за край окна: документ едет сам.
        if self.dragging {
            let (y, high) = (self.mouse.1, self.sheet.size.1);
            let by = if y <= 2 { -40 } else if y >= high - 3 { 40 } else { 0 };
            if by != 0 {
                self.scroll(self.sheet.scroll + by);
                self.drag();
            }
            // И вбок — если строка длиннее окна.
            let (x, wide) = (self.mouse.0, self.sheet.size.0);
            let by = if x <= 2 { -40 } else if x >= wide - 3 { 40 } else { 0 };
            let page = &self.doc.page;
            if by != 0 && round(page.width.saturating_sub(page.left + page.right) as f32 * self.sheet.scale()) > wide {
                self.slide(self.sheet.side + by);
                self.drag();
            }
        }
        // Столбец: указатель постоял у края — показать; ушёл и не вернулся — спрятать.
        if self.edge.is_some_and(|since| now >= since + 120_000) {
            self.call_bar(State::Shown);
        }
        if self.left_bar.is_some_and(|since| now >= since + 600_000) {
            self.show_bar(State::Hidden);
        }
        if self.bar.tip.is_none() && self.held.is_none() && self.bar.hover.is_some() && self.bar.visible() && now >= self.hovering + 400_000 {
            self.bar.tip = self.bar.hover;
        }
        if self.first.is_some_and(|until| now >= until) {
            self.first = None;
            self.stain(bar::FIRST);
        }
        self.look_around();
        // Пока открыт список, печатать некуда: курсор в тексте просто горит.
        if now >= self.blink && self.pull.is_none() {
            (self.lit, self.blink) = (!self.lit, now + BLINK);
            if let Some(caret) = self.caret() {
                self.stain(caret);
            }
        }
        if self.note.as_ref().is_some_and(|(_, until)| now >= *until) {
            self.note = None;
            self.stain_note();
        }
    }
    /// Сколько слов выделено; `None` — не выделено ничего.
    fn chosen_count(&self) -> Option<usize> {
        let (from, to) = self.selection()?;
        let count = |(from, to): (Pos, Pos)| -> usize {
            let part = |para: usize| {
                let text = self.doc.text(para);
                walk::words(&text[if para == from.para { from.at } else { 0 }..if para == to.para { to.at } else { text.len() }])
            };
            (from.para..=to.para).map(part).sum()
        };
        Some(self.doc.parts(from, to).into_iter().map(count).sum())
    }
    /// «Выделено 3 слова».
    fn chosen_words(&self) -> String {
        match self.chosen_count().unwrap_or(0) {
            0 => self.words.say("chosen").into(), // одни пробелы или знаки
            count => format!("{} {}", self.words.say("chosen"), self.count(count)),
        }
    }
    /// «1 слово», «3 слова», «12 слов»: по-русски у числа три вида слова, в других наших языках — два.
    fn count(&self, count: usize) -> String {
        let key = match (count % 10, count % 100) {
            _ if self.words.say("plural") != "3" => if count == 1 { "word.one" } else { "word.many" },
            (_, 11..=14) => "word.many",
            (1, _) => "word.one",
            (2..=4, _) => "word.few",
            _ => "word.many",
        };
        format!("{} {}", grouped(count, self.words.say("thousands")), self.words.say(key))
    }
    /// Сведения для плиток в углу: страница, слова, часы, погода, язык, звук и сеть.
    fn look_around(&mut self) {
        if self.flow.laid.is_empty() {
            return;
        }
        let words = if self.plain() {
            Default::default() // слов в плашке простого текста нет: считать их незачем
        } else if let Some(count) = self.chosen_count() {
            [self.chosen_words(), if count == 0 { self.words.say("chosen").into() } else { self.count(count) }]
        } else {
            if self.counted.1 != self.doc.changes {
                self.counted = (self.flow.words(&self.doc), self.doc.changes);
            }
            let all = if self.counted.0 == 0 { self.words.say("blank").into() } else { self.count(self.counted.0) };
            [all.clone(), all]
        };
        let (page, pages) = self.page();
        self.around.look();
        let now = self.clock.as_ref().and_then(Clock::now);
        let weather = now.as_ref().and_then(|now| self.around.weather(now.seconds)).map(|it| Sky {
            kind: (it.sky, it.day != 0),
            degrees: os::weather::degrees(it.temperature.into()),
            place: os::weather::text(&it.place),
        });
        let (clock, date) = now.map_or_else(Default::default, |now| {
            let date = Date::of(now.seconds.wrapping_add_signed(now.zone));
            (format!("{:02}:{:02}", date.hour, date.minute), ["date.long", "date"].map(|key| self.day(key, &date)))
        });
        let place = format!("{} {} {}", grouped(page, self.words.say("thousands")), self.words.say("of"), grouped(pages, self.words.say("thousands")));
        let (left, wide) = self.sheet.paper(&self.doc.page);
        // У простого текста страниц нет: вместо них — строка и столбец, где стоит курсор, оба с единицы.
        let file = self.file_facts();
        let page = if file.is_some() {
            let column = self.doc.text(self.at.para)[..self.at.at].chars().count() + 1;
            let spot = |key: &str| self.words.say(key).replace("{line}", &format!("{}", self.at.para + 1)).replace("{column}", &format!("{column}"));
            ["spot.long", "spot"].map(spot)
        } else {
            ["page.long", "page"].map(|key| format!("{} {place}", self.words.say(key)))
        };
        // Место, где пишут, не закрывает ничто: пока курсор под круглой кнопкой или под плитками, их нет.
        let caret = self.caret();
        let under = |place: Rect| caret.is_some_and(|caret| caret.touches(&place));
        self.bar.away = self.bar.inked && under(self.bar.corner());
        let small = file.is_some() || left + wide + 1 > Corner::left(self.sheet.size);
        let low = Corner { small: true, file, ..Corner::default() }.place(self.sheet.size);
        let info = Corner {
            page,
            words,
            clock,
            date,
            weather,
            language: typing().unwrap_or_default(),
            sound: self.around.sound,
            wifi: self.around.wifi.clone(),
            hot: self.hot,
            part: self.part(),
            small,
            away: small && under(low),
            file,
        };
        if info != self.info {
            // Плитки меняют высоту вместе с масштабом листа: перерисовать надо и то место, где они были.
            self.stain(self.info.place(self.sheet.size));
            let told = (self.info.sound, self.info.wifi.take()) != (info.sound, info.wifi.clone());
            self.info = info;
            self.stain(self.info.place(self.sheet.size));
            if told && self.hot.is_some() {
                self.hint(); // громкость или сеть сменились прямо под указателем
            }
        }
    }
    /// Кодировка и концы строк простого текста. У документа их нет.
    fn file_facts(&self) -> Option<[&'static str; 2]> {
        match self.like.format {
            Format::Text(codec) if self.plain() => Some([chooser::codec_name(&self.env(), Some(codec)), ends_name(self.like.ends).0]),
            _ => None,
        }
    }
    /// Какая доля текста осталась до курсора, в тысячных.
    fn part(&self) -> i32 {
        if self.at.para >= self.doc.body() {
            return (self.flow.page_of(self.at) * 1000 / self.flow.pages()) as i32; // в сноске или колонтитуле — по странице
        }
        let before = (0..self.at.para).map(|para| self.doc.text(para).len() + 1).sum::<usize>() + self.at.at;
        let whole = before - self.at.at + (self.at.para..self.doc.body()).map(|para| self.doc.text(para).len() + 1).sum::<usize>() - 1;
        (before as u64 * 1000 / whole.max(1) as u64) as i32
    }
    /// «ср, 30 декабря»: порядок слов у каждого языка свой.
    fn day(&self, key: &str, date: &Date) -> String {
        let nth = |key: &str, at: usize| self.words.say(key).split(' ').nth(at).unwrap_or("");
        self.words.say(key).replace("{day}", &format!("{}", date.day)).replace("{year}", &format!("{}", date.year)).replace("{month}", nth("months", date.month as usize - 1))
    }
    fn render(&mut self) {
        if self.over() && !self.fresh && !self.dirt.is_empty() {
            // Лист под окном перерисовывается (сменилась тема) — значит, и затемнять его заново, весь.
            self.stain_all();
            self.fresh = true;
        }
        if !self.over() || !self.dirt.is_empty() {
            self.render_sheet();
        }
        if self.over() {
            self.render_over();
        }
    }
    fn render_sheet(&mut self) {
        if self.window == 0 {
            return;
        }
        if self.book.is_empty() {
            if !self.dirt.is_empty() {
                self.dirt.clear();
                self.no_fonts();
            }
            return;
        }
        let size = self.sheet.size;
        let framed = self.framed_place();
        if framed != self.framed {
            // Курсор вошёл в надпись или вышел из неё, или сама она стала другой: рамку с квадратиками — заново.
            [self.framed, framed].into_iter().flatten().for_each(|place| self.stain(place));
            self.framed = framed;
        }
        let mut dirt = core::mem::take(&mut self.dirt);
        let style = self.doc.chars.get(self.current());
        let faces = bar::acts(self.plain()).map(|act| (act, self.face(act))).collect();
        let facts = Facts {
            name: if self.path.is_empty() { self.words.say("new") } else { disk::name(&self.path) },
            changed: self.changed(),
            style: self.words.say("style.normal"),
            font: self.doc.mesh.map_or_else(|| self.doc.fonts.get(usize::from(style.font)).map_or("", |font| font.as_str()), |mesh| mesh.family()),
            size: format!("{}{}", style.size / 2, if style.size % 2 == 0 { "" } else { ",5" }),
            zoom: round(self.sheet.zoom) as u32,
            ink: if style.color == doc::AUTO { self.colors.ink } else { style.color },
            marker: if style.back == doc::AUTO { 0xFFE33D } else { style.back },
            faces,
            cell: self.taste.mesh.cell,
            tab: self.taste.mesh.tab,
            codec: self.file_facts().map_or("", |file| file[0]),
            ends: self.file_facts().map_or("", |file| file[1]),
            full: self.full,
        };
        // Сквозь столбец виден лист: где в столбце что-то переменилось, там сначала нужны точки листа.
        let sheer = self.bar.sheer();
        if sheer {
            dirt.extend(self.bar.changed(&self.screen, self.look, &self.words, &facts));
        }
        // Поверх листа и стола лежат плашки и список. У каждой — что она занимает теперь и что занимала раньше.
        let env = Env { screen: &self.screen, look: self.look, words: &self.words, files: self.files, size };
        let info = self.info.place(size);
        let badge = self.plate.place(&env, &self.loads, info).map(Plate::around);
        let note = self.note.as_ref().map(|(text, _)| {
            let wide = self.screen.width(BODY, text) + 28;
            Rect::new(size.0 - wide - 9, badge.map_or(info.y - 8, |badge| badge.y) - 36, wide, 36)
        });
        let some = |places: [Option<Rect>; 2]| places.into_iter().flatten().collect::<Vec<Rect>>();
        let mut layers = [
            (some([self.first.map(|_| bar::FIRST), None]), false),
            (vec![info], false),
            (some([self.plate.area, badge]), self.plate.dirty),
            (some([self.noted, note]), self.noted != note),
            (some([self.notice.area, self.notice.around(&env)]), self.notice.dirty),
            (some([self.pull.as_ref().map(|pull| pull.reach_of(size)), None]), false),
        ];
        layers.iter().filter(|(_, redo)| *redo).for_each(|(places, _)| dirt.extend(places));
        // Тронули место под плашкой — рисуем и лист под ней, и её целиком; а это может задеть соседнюю.
        while let Some((places, redo)) = layers.iter_mut().find(|(places, redo)| !redo && places.iter().any(|place| dirt.iter().any(|one| one.touches(place)))) {
            *redo = true;
            dirt.extend(places.iter());
        }
        let [hint, told, badged, _, noticed, pulled] = layers.map(|(_, redo)| redo);
        if pulled {
            // Тень списка лежит и на столбце: рисуем их заново вместе. Полупрозрачный и так рисуется заново везде, где рисуется лист.
            if !sheer {
                self.bar.forget();
            }
            if let Some(pull) = &mut self.pull {
                pull.forget();
            }
        }
        // Под плотным столбцом лист не рисуем.
        if sheer {
        } else if self.bar.visible() {
            let column = Rect::new(0, 0, bar::WIDE, size.1);
            dirt = dirt.iter().flat_map(|place| place.around(&column).collect::<Vec<_>>()).collect();
        } else if dirt.iter().any(|place| place.touches(&self.bar.corner())) {
            dirt.push(self.bar.corner());
            self.bar.forget(); // на месте круглой кнопки снова стол: её — заново
        }
        let dirt = sheet::tidy(dirt);
        let (caret, select) = (self.caret().filter(|_| self.lit && !self.whole_frame()), self.selection());
        let (marks, live) = (self.marks(), self.live_head());
        let row = self.caret().map(|caret| caret.y);
        self.photos.begin(&dirt);
        let mut scene = Scene {
            doc: &self.doc,
            flow: &self.flow,
            book: &self.book,
            cache: &mut self.cache,
            photos: &self.photos,
            screen: &self.screen,
            look: self.look,
            blind: self.words.say("photo.blind"),
            sheet: self.sheet,
            colors: self.colors,
            select,
            caret,
            live,
            marks,
        };
        let mut paper = Paper::new(&self.screen, self.window);
        for (number, place) in dirt.iter().enumerate() {
            // Место целиком внутри другого, уже нарисованного, рисовать второй раз незачем.
            if !dirt[..number].iter().any(|before| before.cut(place) == Some(*place)) {
                if self.sheet.grid.is_some() { grid::paint(&mut scene, &mut paper, *place, row, self.at.para) } else { sheet::paint(&mut scene, &mut paper, *place) }
            }
        }
        if told && !self.info.away {
            self.info.draw(&self.screen, &mut paper, self.look, size);
        }
        if hint {
            bar::first(&self.screen, &mut paper, self.look, &self.words);
        }
        if noticed {
            self.notice.draw(&env, &mut paper);
        }
        if badged {
            self.plate.draw(&env, &mut paper, &self.loads, info);
        }
        if let (Some(place), Some((text, _))) = (note, &self.note) {
            paper.round(place, self.look.pop, 9);
            paper.border(place, self.look.edge, 9);
            paper.text(BODY, place.x + 14, place.y + 8, text, self.look.ink);
        }
        self.noted = note;
        if sheer {
            self.bar.lay(&mut paper, self.look, &dirt);
        } else {
            self.bar.draw(&self.screen, &mut paper, self.look, &self.words, &facts);
        }
        if let Some(pull) = self.pull.as_mut().filter(|pull| pull.dirty) {
            pull.draw(&env, &mut paper, &mut Shelf { book: &self.book, cache: &mut self.cache, loads: &self.loads, catalog: &self.catalog });
        }
        if paper.finish().is_err() {
            self.window = 0; // экран пропал: окно откроется заново, когда он вернётся
        }
        self.photos.next(&self.doc, self.colors.paper);
    }
    /// Без шрифтов писать нечем: говорим, куда их положить.
    fn no_fonts(&mut self) {
        let mut steps = Steps::new();
        let (w, h) = self.sheet.size;
        steps.fill(Rect::new(0, 0, w, h), self.colors.desk);
        for (font, y, key, color) in [(TITLE, -34, "fonts.none", self.look.ink), (LABEL, 8, "fonts.where", self.look.soft)] {
            let text = self.words.say(key);
            steps.text(font, (w - self.screen.width(font, text)) / 2, h / 2 + y, text, color);
        }
        let _ = self.screen.draw(self.window, &steps);
    }
    /// На какой странице курсор и сколько их всего.
    fn page(&self) -> (usize, usize) {
        (self.flow.page_of(self.at) + 1, self.flow.pages())
    }
}
/// Концы строк: как их зовут и где такие приняты.
fn ends_name(ends: Ends) -> (&'static str, &'static str) {
    match ends {
        Ends::CrLf => ("CRLF", "Windows, DOS"),
        Ends::Lf => ("LF", "Unix"),
        Ends::Cr => ("CR", "Mac OS 9"),
    }
}
/// Число по тысячам: «2 486», «2,486», «2.486». Пробел в словаре записан чертой: сам он в конце строки не виден.
fn grouped(number: usize, mark: &str) -> String {
    let digits = format!("{number}");
    let mut out = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at) % 3 == 0 && digits.len() > 3 {
            out.push_str(if mark == "_" { " " } else { mark });
        }
        out.push(digit);
    }
    out
}
/// Папка файла: `/evo/Письма/a.txt` → `/evo/Письма`.
fn folder(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(folder, _)| folder)
}
