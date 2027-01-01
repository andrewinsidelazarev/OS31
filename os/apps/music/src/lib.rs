//! «Музыка»: плеер со своей очередью и библиотекой песен со всех дисков.
//!
//! ЧТО ГДЕ. `queue.rs` — очередь: порядок, повтор, «вперемешку». `shelf.rs` — вкладка «Библиотека». `meter.rs` — столбики спектра. `work.rs` —
//! диски и картинки в своих потоках. `view.rs` — как всё выглядит (размеры и краски дал дизайнер: `design/DESIGN.md`, «Музыка»). Здесь —
//! окно, клавиши, мышь и что в ответ на них делать.
//!
//! ФОРМАТОВ ПРОГРАММА НЕ ЗНАЕТ. Файл открывает и играет `os::music::Player`, а разбирают его модули форматов с дисков (`abi/music.h`). Появится
//! новый формат — «Музыка» сыграет его без единой правки.
//!
//! ЧТО ИГРАЕТ. Проигрывателю дают нынешнюю песню и ту, что пойдёт за ней без паузы. У каждой такой просьбы свой номер — билет: по нему видно,
//! которую из них слышно сейчас. Очередь могли за это время переставить, поэтому билет ведёт к записи очереди, а не к месту в ней.
//!
//! ОДНО ОКНО. Программу запускает оболочка и передаёт путь файла. Очередью становятся песни его папки, а играть начинает он. Следующий файл
//! оболочка присылает работающей программе (`SHELL_FILES`). Закрыли окно — музыка кончилась.
//!
//! Настройки: `music.volume` — громкость 0–100; `music.repeat` — `all`, `one`; `music.shuffle` — `yes`; `music.list` — `no`: список скрыт;
//! `music.even` — `no`: нормализатор выключен; `music.output` — имя выхода, если выбран свой, а не общий для ОС; `music.cards` — `on`: выбраны звуковые карты
//! Evo; `saa`, `midi` — такая карта стоит, хоть её и не видно.
#![no_std]
use core::time::Duration;
use keep::KEEP;
use meter::Meter;
use os::{
    Call, Event, Message, Port, Result, Service,
    abi::*,
    alloc::{
        collections::{BTreeMap, BTreeSet},
        format,
        string::String,
        sync::Arc,
        vec,
        vec::Vec,
    },
    bytes_of, clipboard,
    evo::Evo,
    icons,
    library::Library,
    menu::{Menu, Shown},
    music::{Coming, Order, Phase, Player, State as Sound},
    picture::Picture,
    playlist,
    screen::*,
    settings::{News, Settings},
    shell::{self, Shell},
    sound::{self, EvoCards, Output},
    words::{Language, Words},
};
use queue::{Fresh, Queue, Repeat};
use shelf::{SECTIONS, Shelf};
use view::{Goal, Part};
use work::{ART, Art, CARDS, Done, Drawn, FACE, FAR, Far, Job, LOOK, Look, SHELF, Seen, WORK, Want};

mod depth;
mod keep;
mod mend;
mod meter;
mod queue;
mod shelf;
mod view;
mod work;

os::program!(main);

static LANGUAGES: [Language; 3] = [
    Language { mark: "en", name: "English", words: include_str!("../words/en.txt") },
    Language { mark: "ru", name: "Русский", words: include_str!("../words/ru.txt") },
    Language { mark: "it", name: "Italiano", words: include_str!("../words/it.txt") },
];
/// Клавиши по месту на клавиатуре: какая сейчас раскладка, русская или английская, неважно.
const KEY_F: u32 = INPUT_KEY_A + 5;
const KEY_L: u32 = INPUT_KEY_A + 11;
const KEY_M: u32 = INPUT_KEY_A + 12;
const KEY_N: u32 = INPUT_KEY_A + 13;
const KEY_O: u32 = INPUT_KEY_A + 14;
const KEY_R: u32 = INPUT_KEY_A + 17;
const KEY_S: u32 = INPUT_KEY_A + 18;
const KEY_V: u32 = INPUT_KEY_A + 21;
const KEY_OPEN: u32 = 47; // [
const KEY_CLOSE: u32 = 48; // ]
/// Стрелки перематывают на столько, мс.
const LEAP: i32 = 10_000;
/// «Читаю файл» показываем, только если чтение затянулось.
const WAIT: u64 = 500_000;
/// Пока файл читается, так часто спрашиваем, сколько уже прочитано.
const ASK: u64 = 200_000;
/// Шаг столбиков спектра.
const FRAME: u64 = 40_000;
/// Полоса времени едет не чаще.
const CRAWL: u64 = 250_000;

/// На что можно нажать.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Act {
    /// Сама песня: щелчок снимает выбор со списка.
    Stage,
    /// Подпись, которая не поместилась: при наведении видна целиком.
    Text(u32),
    Retry,
    PartBack,
    PartNext,
    Seek,
    Shuffle,
    Prev,
    Play,
    Next,
    Repeat,
    /// Открыть список выходов; выбрать строку в нём.
    Output,
    Route(usize),
    Mute,
    Even,
    Volume,
    List,
    /// Вкладка: `true` — библиотека.
    Tab(bool),
    Field,
    Wipe,
    /// Открыть список разделов; выбрать раздел.
    Sections,
    Section(usize),
    Row(usize),
    RowPlay(usize),
    RowAdd(usize),
    Paper,
    Scroll,
    Mix,
    Clear,
    PlayAll,
    AddAll,
    Keys,
    /// Кнопка в пустом окне: перейти в библиотеку.
    Browse,
    /// Мимо открытого меню: закрыть его. И само меню между строк: ничего не делать.
    Away,
    Plate,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cards {
    /// Evo не на связи.
    Absent,
    Looking,
    /// Какую музыку они сыграют.
    Found(EvoCards),
}
/// Карты, которых ОС не видит: об этих в настройке `music.cards` записано, что они стоят.
const BLIND: [(&str, u32); 2] = [("saa", EVO_CARD_SAA), ("midi", EVO_CARD_MIDI)];

pub enum Popup {
    Keys,
}
/// Список, который сейчас открыт под своей кнопкой. Рисует и водит по нему оболочка (`os::menu`).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Listed {
    /// Куда играть.
    Outputs,
    /// Разделы библиотеки.
    Sections,
}
/// Что тащат мышью.
pub enum Drag {
    /// Время: на какую миллисекунду показывает ручка.
    Seek(u32),
    Volume,
    /// Бегунок прокрутки: на сколько точек ниже его верха взялись.
    Scroll(i32),
    /// Запись очереди: откуда начали и перед какой строкой она встанет.
    Row {
        id: u32,
        from: i32,
        to: Option<usize>,
    },
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mood {
    Empty,
    Loading,
    Playing,
    Paused,
    Ended,
    Broken(&'static str),
}
/// Просьба проигрывателю: номер билета, запись очереди и файл.
#[derive(Clone)]
struct Ticket {
    number: u32,
    item: u32,
}
/// Обложка нынешней песни.
#[derive(Default)]
pub struct Cover {
    /// Растёт с каждой новой: по нему окно видит, что пора перерисовать.
    pub number: u32,
    pub picture: Option<Picture>,
    /// Которую по счёту попросили последней, и для чего: песня ([`Music::face`]), сторона, краска углов.
    order: u32,
    made: (u32, i32, u32),
}

pub struct Music {
    pub screen: Screen,
    settings: Settings,
    port: Port,
    /// Сюда приходит выбранный пункт меню правой кнопки.
    menus: Port,
    menu: Shown<Do>,
    /// Какой список открыт и по каким строкам: сменились — обновим.
    pub listed: Option<Listed>,
    lines: Vec<(String, String, bool)>,
    pub look: &'static Theme,
    pub words: Words,
    pub state: Option<State>,
    pub window: u32,
    pub size: (i32, i32),

    pub player: Player,
    /// Что проигрыватель говорит сейчас.
    pub sound: Sound,
    pub queue: Queue,
    tickets: Vec<Ticket>,
    count: u32,
    /// Билет, о чьей неудаче уже позаботились.
    failed: u32,
    /// Эту песню выбрал сам человек: не сыграет — скажем об этом, а не перейдём молча к следующей.
    by_hand: bool,
    pub trouble: &'static str,
    fall: mend::Fall,
    /// О чём из недостающего уже спрашивали: ключи слов.
    offered: Vec<&'static str>,
    /// С какого времени песня открывается.
    since: u64,
    /// Файл, который играет: его запись могли и убрать из очереди.
    pub path: String,
    pub volume: u32,
    pub muted: bool,
    /// Нормализатор включён.
    even: bool,
    /// Выходы звука; имя того, что выбран для этой программы; номер, который уже назвали проигрывателю.
    pub outputs: Vec<Output>,
    pub route: Option<String>,
    routed: u32,
    /// Звуковые карты Evo. Выбраны ли они; какие из невидимых для ОС стоят — со слов человека; на какой звучит нынешняя песня. Два
    /// последних — `EVO_CARD_...`.
    pub cards: Cards,
    pub chosen: bool,
    pub trusted: u32,
    pub card: u32,

    /// Список справа открыт. В узком окне — занимает место песни.
    pub list: bool,
    /// Открыта вкладка библиотеки.
    pub browse: bool,
    pub shelf: Shelf,
    /// Первая видимая строка очереди и выбранная запись.
    pub top: usize,
    pub pick: Option<u32>,
    /// Миниатюры строк библиотеки: готовые точки или «обложки нет».
    pub thumbs: BTreeMap<String, Option<Picture>>,
    asked: BTreeSet<String>,

    pub popup: Option<Popup>,
    pub drag: Option<Drag>,
    pub over: Option<(i32, i32)>,
    pub hover: Option<Act>,
    held: Option<Act>,
    hand: bool,
    hints: bool,
    hinted: Option<(String, &'static str)>,
    /// Подписи, которые не поместились: их целиком покажет подсказка.
    pub cut: core::cell::RefCell<Vec<(Act, String)>>,

    pub cover: Cover,
    /// Пластинка для песни без обложки (светлая тема) и для какой стороны её заказали; 0 — не нужна.
    pub record: Option<os::picture::Picture>,
    record_side: i32,
    /// Фон песни: свечение вокруг обложки, готовыми точками.
    pub ground: view::Ground,
    pub meter: Meter,
    /// Когда рисовать следующий кадр спектра и когда последний раз двигали полосу времени.
    frame: u64,
    crawled: u64,
    /// Какая доля файла прочитана, пока он открывается, и когда об этом спросить снова.
    pub share: f32,
    /// Файл уже прочитан, модуль считает звук.
    pub making: bool,
    ask_at: u64,
    second: u32,
    /// Окно убрано с экрана: рисовать незачем.
    hidden: bool,
    /// Что о песне знает оболочка и с какого времени: по этому рисуется виджет на столе, пока окно свёрнуто. `None` — ещё ничего.
    told: Option<(shell_song, u64)>,
    /// Которая по счёту песня: у каждой своя обложка. Билета для этого мало — в эфире песни меняются, а билет один. `faced` — по чему
    /// видно, что песня уже другая.
    face: u32,
    faced: String,
    /// Для какой песни обложка виджета уже сделана и сама она, если её пора отдать.
    badge: u32,
    badge_ready: Option<Option<Picture>>,
    /// До этого времени смотрим на проигрыватель чаще: ему только что приказали, и ответ вот-вот будет.
    eager: u64,
    /// Какая запись очереди пойдёт следом: то, что сказано проигрывателю.
    planned: Option<u32>,
    /// За какой песней это сказано: её номер у проигрывателя.
    planned_after: u32,
    drawn: Vec<Part>,
    /// Что было сказано о песне на последнем рисунке.
    painted: Option<Mood>,
    repaint: bool,
    dirty: bool,
    finished: bool,
    /// Когда в следующий раз спросить, не вернулся ли экран.
    reopen: u64,
    save_at: Option<u64>,
    /// Что уже записано на диск, песня с прошлого раза и открываем ли мы её сейчас, чтобы поставить на паузу.
    kept: keep::Kept,
    back: Option<keep::Back>,
    resting: bool,
    /// Который по счёту выбор человека сейчас в силе.
    turn: u32,
}
type Theme = os::screen::Look;

/// Пункт меню правой кнопки: что он делает.
#[derive(Clone, Copy)]
enum Do {
    Act(Act),
    Up(u32),
    Down(u32),
    Remove(u32),
    Start(u32),
    Stop,
    Paste,
}

fn main() -> Result {
    let settings = Settings::open()?;
    let news = News::new(&settings, &["shell.language", "shell.hints"])?;
    let screen = Screen::open()?;
    let (port, view, menus) = (Port::new()?, Port::new()?, Port::new()?);
    screen.watch(&view)?;
    WORK.start(work::work)?;
    ART.start(work::art)?;
    FAR.start(work::far)?;
    SHELF.start(work::find)?;
    LOOK.start(work::look)?;
    CARDS.start(work::cards)?;
    KEEP.start(keep::write)?;
    // Оболочка будет присылать сюда следующие файлы: окно у программы одно.
    let files = Port::new()?;
    let shell = Shell::open().ok();
    let _ = shell.as_ref().map(|shell| shell.files(&files));
    // Сюда приходят нажатия на виджете «Сейчас играет», когда окно свёрнуто.
    let remote = Port::new()?;
    // Какие есть выходы звука и что нового в библиотеке, скажут их службы.
    let outputs = Port::new()?;
    let sound = sound::Sound::open()?;
    sound.watch(&outputs)?;
    // Карты Evo ищем заново в каждом её сеансе: пока она была выключена, карту могли вставить.
    let sessions = Port::new()?;
    let evo = Evo::open().ok();
    let _ = evo.as_ref().map(|evo| evo.watch(&sessions));
    let shelves = Port::new()?;
    let mut library = None;
    // Клавиши «играть», «дальше», «назад» на клавиатуре работают, даже когда впереди другое окно.
    let keys = Port::new()?;
    let input = Service::open("input").ok();
    let listen = |input: &Option<Service>| input.as_ref().is_some_and(|input| input.call(Call::new(INPUT_LISTEN).events_to(&keys)).is_ok());
    listen(&input);

    let mut words = Words::new(&LANGUAGES);
    words.choose(&settings);
    let player = Player::new(words.say("title"))?;
    let mut it = Music {
        state: screen.state().ok(),
        screen,
        port,
        menus,
        menu: Shown::default(),
        listed: None,
        lines: Vec::new(),
        look: &DARK,
        words,
        window: 0,
        size: (0, 0),
        sound: player.state(),
        player,
        queue: Queue::default(),
        tickets: Vec::new(),
        count: 0,
        failed: 0,
        by_hand: false,
        trouble: "",
        fall: Default::default(),
        offered: Vec::new(),
        since: 0,
        path: String::new(),
        volume: 100,
        muted: settings.get("music.mute").is_ok_and(|value| value == "yes"),
        even: settings.get("music.even").map_or(true, |value| value != "no"),
        outputs: Vec::new(),
        route: settings.get("music.output").ok().filter(|name| !name.is_empty()),
        routed: 0,
        cards: Cards::Absent,
        // До 28.12.2026 здесь были имена выбранных карт: «ay turbo fm», «gs». Это тоже значит, что карты выбраны.
        chosen: settings.get("music.cards").is_ok_and(|value| value.split_whitespace().any(|word| BLIND.iter().all(|card| card.0 != word))),
        trusted: settings
            .get("music.cards")
            .map_or(0, |value| BLIND.iter().filter(|card| value.split_whitespace().any(|word| card.0 == word)).map(|card| card.1).sum()),
        card: 0,
        list: settings.get("music.list").map_or(true, |value| value != "no"),
        browse: settings.get("music.tab").is_ok_and(|value| value == "library"),
        shelf: Shelf::default(),
        top: 0,
        pick: None,
        thumbs: BTreeMap::new(),
        asked: BTreeSet::new(),
        popup: None,
        drag: None,
        over: None,
        hover: None,
        held: None,
        hand: false,
        hints: true,
        hinted: None,
        cut: Default::default(),
        cover: Cover::default(),
        record: None,
        record_side: 0,
        ground: Default::default(),
        meter: Meter::default(),
        frame: 0,
        crawled: 0,
        share: 0.0,
        making: false,
        ask_at: 0,
        second: 0,
        hidden: false,
        told: None,
        badge: 0,
        face: 0,
        faced: String::new(),
        badge_ready: None,
        eager: 0,
        planned: None,
        planned_after: 0,
        drawn: Vec::new(),
        painted: None,
        repaint: true,
        dirty: true,
        finished: false,
        reopen: 0,
        save_at: None,
        kept: Default::default(),
        back: None,
        resting: false,
        turn: 0,
        settings,
    };
    it.volume = it.settings.get("music.volume").ok().and_then(|value| value.parse().ok()).unwrap_or(100).min(100);
    it.queue.repeat = match it.settings.get("music.repeat").as_deref() {
        Ok("all") => Repeat::All,
        Ok("one") => Repeat::One,
        _ => Repeat::No,
    };
    it.queue.set_shuffle(it.settings.get("music.shuffle").is_ok_and(|value| value == "yes"));
    if let Some(section) = it.settings.get("music.section").ok().and_then(|value| SECTIONS.iter().position(|section| section.word == value)) {
        it.shelf.section = section;
    }
    it.player.level(if it.muted { 0 } else { it.volume });
    it.player.even(it.even);
    it.set_outputs(sound.outputs().unwrap_or_default());
    it.evo_is(evo.as_ref().is_some_and(|evo| evo.session().number != 0));
    it.choose();
    // Файл, с которым нас запустили. Без него продолжаем то, на чём остановились в прошлый раз.
    let path = os::arguments().ok().and_then(|path| String::from_utf8(path).ok()).filter(|path| path.starts_with('/'));
    if path.is_none() {
        it.recall();
    }
    it.open_window()?;
    if let Some(path) = path {
        it.open(&path);
    }
    let mut buffer = vec![0; 1024];
    while !it.finished {
        let mut wait = CARDS.pause(LOOK.pause(SHELF.pause(FAR.pause(ART.pause(WORK.pause(it.pause()))))));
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
                Message::Event(event) if from == it.menus.id() => it.chosen(&event),
                Message::Event(event) if from == remote.id() => it.remote(&event),
                // Оболочка говорит: есть ещё файл. Забираем все, играем последний.
                Message::Event(_) if from == files.id() => {
                    let mut last = None;
                    while let Some(path) = shell.as_ref().and_then(|shell| shell.take().ok()) {
                        last = Some(path);
                    }
                    if let Some(path) = last {
                        let _ = it.screen.raise(it.window);
                        if !path.is_empty() {
                            it.open(&path); // пустой путь — «Музыку» просто выбрали в «Пуске»
                        }
                    }
                }
                Message::Event(_) if from == outputs.id() => it.set_outputs(sound.outputs().unwrap_or_default()),
                Message::Event(event) if from == sessions.id() => it.evo_is(event.arg[0] != 0),
                Message::Event(_) if from == shelves.id() => it.shelf.find(true),
                Message::Event(event) if from == keys.id() => it.far_key(&event),
                // Служба запущена заново: подписываемся ещё раз.
                Message::Gone(_) if from == files.id() => {
                    let _ = shell.as_ref().map(|shell| shell.files(&files));
                    (it.told, it.badge) = (None, 0); // новая оболочка о песне ничего не знает
                }
                Message::Gone(_) if from == outputs.id() => {
                    it.routed = 0;
                    let _ = sound.watch(&outputs);
                    it.set_outputs(sound.outputs().unwrap_or_default());
                }
                Message::Gone(_) if from == sessions.id() => {
                    let _ = evo.as_ref().map(|evo| evo.watch(&sessions));
                    it.evo_is(false); // начнётся новый сеанс — служба скажет
                }
                Message::Gone(_) if from == shelves.id() => library = None,
                Message::Gone(_) if from == keys.id() => drop(listen(&input)),
                Message::Gone(_) if from == view.id() => {
                    let _ = it.screen.watch(&view);
                    it.lost();
                }
                _ => {}
            }
        }
        // Библиотека нужна, только когда её открыли: до этого её служба диски не трогает.
        if it.browse && library.is_none() {
            library = Library::open().ok().filter(|library| library.watch(&shelves).is_ok());
            it.shelf.find(!it.shelf.fresh());
        }
        for done in WORK.take() {
            it.done(done);
        }
        for drawn in ART.take().into_iter().chain(FAR.take()) {
            it.drawn(drawn);
        }
        for found in SHELF.take() {
            it.shelf.found(found);
            it.dirty = true;
        }
        for cards in CARDS.take() {
            it.set_cards(cards.map_or(Cards::Absent, Cards::Found));
        }
        for seen in LOOK.take() {
            it.seen(seen);
        }
        it.follow();
        it.mend();
        it.resume();
        it.remember();
        it.relist();
        it.steer();
        it.tick();
        if let Some(shell) = &shell {
            it.share(shell, &remote);
        }
        it.animate();
        it.render();
    }
    it.leave();
    Ok(())
}

impl Music {
    // ---- Окно ----

    fn choose(&mut self) {
        let look = self.screen.look();
        let changed = self.words.choose(&self.settings) || look.light != self.look.light;
        if self.window != 0 {
            let _ = self.screen.title(self.window, self.words.say("title")); // язык мог смениться
        }
        if look.light != self.look.light {
            self.thumbs.clear(); // углы миниатюр закрашены цветом прежней темы
            self.asked.clear();
        }
        self.look = look;
        self.hints = self.settings.get("shell.hints").map_or(true, |value| value != "no");
        self.repaint |= changed;
        self.dirty = true;
    }
    /// Размер окна: дизайнер дал свой для каждого из трёх масштабов экрана, но не больше свободного места.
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
    fn open_window(&mut self) -> Result {
        if self.window != 0 {
            let _ = self.screen.close(self.window);
            self.window = 0;
        }
        self.size = self.wanted();
        self.window = self.screen.window_with(self.size.0, self.size.1, &format!("app_music\t{}", self.words.say("title")), SCREEN_MENUS, &self.port)?;
        self.drawn.clear();
        (self.repaint, self.dirty, self.hidden) = (true, true, false);
        Ok(())
    }
    /// Экран пропал: Evo сбросили или выключили. Песне он не нужен — играем дальше, а окно откроем, когда экран вернётся (`tick`).
    fn lost(&mut self) {
        (self.window, self.hidden) = (0, true);
        (self.popup, self.drag, self.held, self.over, self.hover) = (None, None, None, None, None);
        self.drawn.clear();
    }
    /// Список открыт и стоит рядом с песней, а не вместо неё.
    pub fn split(&self) -> bool {
        self.list && self.size.0 >= view::SPLIT
    }
    /// Окно узкое, и список занял место песни.
    pub fn covers(&self) -> bool {
        self.list && !self.split()
    }

    // ---- Что играть ----

    /// Человек открыл файл: очередью станут песни его папки, а начнёт она с него. Открыл список — очередью станет то, что в нём записано.
    fn open(&mut self, path: &str) {
        if playlist::is_list(path) {
            self.browse = false;
            let turn = self.wish();
            WORK.give(Job::List { path: path.into(), play: true, all: true, turn });
            return;
        }
        self.queue.clear();
        (self.top, self.pick) = (0, None);
        let ids = self.queue.insert(0, vec![Fresh { path: path.into(), tags: None }]);
        self.start(ids[0], true);
        self.browse = false;
        WORK.give(Job::Folder(path.into()));
    }
    fn ticket(&mut self, item: u32) -> Option<Order> {
        let path = self.queue.item(item)?.path.clone();
        self.count += 1;
        self.tickets.push(Ticket { number: self.count, item });
        if self.tickets.len() > 16 {
            self.tickets.remove(0);
        }
        Some(if playlist::is_web(&path) { Order::net(self.count, &path) } else { Order::file(self.count, &path) })
    }
    /// Человек выбрал, что играть. Число отличает этот выбор от прежних: список читают с диска, и к его приходу выбрать могли уже другое.
    fn wish(&mut self) -> u32 {
        self.turn = self.turn.wrapping_add(1).max(1);
        self.turn
    }
    /// Играть эту запись очереди вместо того, что звучит.
    fn start(&mut self, item: u32, by_hand: bool) {
        self.start_at(item, by_hand, false);
    }
    /// `paused` — открыть и поставить на паузу. Это песня с прошлого раза — с того места, где остановились.
    fn start_at(&mut self, item: u32, by_hand: bool, paused: bool) {
        let back = self.back.take().filter(|back| back.item == item);
        let Some(mut order) = self.ticket(item) else { return };
        if let Some(back) = back {
            (order.song, order.at) = (back.song, back.at);
        }
        order.paused = paused;
        if by_hand {
            self.wish();
        }
        self.queue.play(item);
        if let Some(item) = self.queue.item(item) {
            item.fault = None; // человек просит — пробуем ещё раз
            self.path = item.path.clone();
        }
        (self.by_hand, self.since, self.trouble, self.share) = (by_hand, os::clock_us(), "", 0.0);
        (self.fall, self.resting) = (Default::default(), paused);
        self.sound = Sound { phase: Phase::Opening, id: order.id, about: None, cover: None, at: order.at, card: 0 };
        self.player.open(order);
        self.plan();
        self.show_now();
        self.dirty = true;
    }
    /// Сказать проигрывателю, что пойдёт следом. Зовётся после каждой перемены в очереди.
    fn plan(&mut self) {
        self.dirty = true;
        let (next, after) = (self.queue.step(false, true), self.sound.id);
        if (next, after) == (self.planned, self.planned_after) {
            return; // следующая та же, и проигрыватель, может быть, уже открыл её
        }
        (self.planned, self.planned_after) = (next, after);
        let next = next.and_then(|item| self.ticket(item));
        self.player.next(next);
    }
    /// Песня кончилась раньше, чем проигрыватель узнал, что за ней: она короткая или папку читали долго. Продолжаем сами.
    fn catch_up(&mut self) {
        if self.sound.phase == Phase::Ended
            && let Some(next) = self.planned
        {
            self.start(next, false);
        }
    }
    /// Играющая запись должна быть видна в списке.
    fn show_now(&mut self) {
        if let Some(at) = self.queue.here().filter(|_| self.pick.is_none()) {
            self.top = view::shown(self.top, at, self.rows(false), self.queue.items.len());
        }
    }
    /// Посмотреть, что говорит проигрыватель: началась ли следующая песня, кончилась ли музыка, не случилось ли беды.
    fn follow(&mut self) {
        let state = self.player.state();
        let current = self.sound.id;
        // Приказы он исполняет в своём потоке. Пока он говорит о прежней песне, верим себе.
        if state.id < current {
            return;
        }
        let turned = state.id != current;
        if turned && let Some(item) = self.tickets.iter().find(|ticket| ticket.number == state.id).map(|ticket| ticket.item) {
            // Песня началась сама, за прежней без паузы.
            self.queue.play(item);
            self.path = self.queue.item(item).map(|item| item.path.clone()).unwrap_or_default();
            (self.by_hand, self.since) = (false, os::clock_us());
            self.fall = Default::default();
        }
        self.fall.sounded |= !turned && matches!(self.sound.phase, Phase::Playing | Phase::Paused);
        let changed = turned || state.phase != self.sound.phase || state.about.as_ref().map(Arc::as_ptr) != self.sound.about.as_ref().map(Arc::as_ptr);
        self.sound = state;
        // Пока песня открывается, на кнопке выхода стоит прежний: иначе надпись мигала бы. А не вышло — карта ничего не играет.
        if (self.sound.about.is_some() || matches!(self.sound.phase, Phase::Nothing | Phase::Failed(_))) && self.card != self.sound.card {
            self.card = self.sound.card;
            self.dirty = true;
        }
        if !changed {
            return;
        }
        self.dirty = true;
        let words = self.sound.about.as_ref().filter(|about| about.live);
        let faced = words.map_or_else(|| format!("{}", self.sound.id), |about| format!("{}\n{}\n{}\n{}", self.sound.id, about.artist, about.title, about.art));
        if self.faced != faced {
            (self.face, self.faced) = (self.face + 1, faced);
            FACE.store(self.face, core::sync::atomic::Ordering::Release);
        }
        if turned {
            self.plan();
            self.show_now();
        }
        // Подписи из самой песни вернее и новее тех, что в очереди.
        if let (Some(about), Some(now)) = (self.sound.about.clone(), self.queue.now)
            && let Some(item) = self.queue.item(now)
        {
            // У станции название своё, а песни на ней меняются: в очереди остаётся имя из списка. Нет его — то, как она назвалась сама.
            item.live = Some(about.live);
            if about.live {
                let named = item.tags.take().filter(|tags| !tags.title.is_empty());
                item.tags = Some(named.unwrap_or(queue::Tags { title: about.album.clone(), ..Default::default() }));
            } else {
                item.learn(queue::Tags { title: about.title.clone(), artist: about.artist.clone(), length: about.length / 1000, cards: Some(about.cards) });
            }
            item.fault = None;
        }
        self.catch_up();
    }
    pub fn mood(&self) -> Mood {
        match self.sound.phase {
            Phase::Nothing if self.path.is_empty() => Mood::Empty,
            Phase::Nothing => Mood::Paused, // остановили: стоим в начале песни
            // Нажали паузу, пока файл открывается: он откроется и будет ждать.
            Phase::Opening if self.resting => Mood::Paused,
            // Обычно файл открывается сразу: слова «читаю файл» только мелькнули бы.
            Phase::Opening | Phase::Failed(_) if (self.sound.phase == Phase::Opening || self.unnamed()) && os::clock_us() < self.since + WAIT => Mood::Playing,
            Phase::Opening => Mood::Loading,
            Phase::Failed(_) if self.unnamed() => Mood::Loading,
            Phase::Playing => Mood::Playing,
            Phase::Paused => Mood::Paused,
            Phase::Ended => Mood::Ended,
            Phase::Failed(_) => Mood::Broken(self.trouble),
        }
    }
    /// Большая кнопка сейчас ставит на паузу — и пока файл ещё читается, тоже: так устроено `toggle`.
    pub fn runs(&self) -> bool {
        self.mood() == Mood::Playing || self.sound.phase == Phase::Opening && !self.resting
    }
    /// Сколько прошло, мс.
    pub fn at(&self) -> u32 {
        match (&self.drag, &self.back) {
            (Some(Drag::Seek(at)), _) => *at,
            (_, Some(back)) => back.at,
            _ => self.sound.at,
        }
    }
    pub fn length(&self) -> u32 {
        self.sound.about.as_ref().map_or(0, |about| about.length)
    }
    /// Играет станция интернета, а не файл. Пока сервер не ответил, судим по адресу.
    pub fn on_air(&self) -> bool {
        match (&self.sound.about, self.player.coming()) {
            _ if !playlist::is_web(&self.path) => false,
            (Some(about), _) => about.live,
            (None, Coming::Air) if self.sound.phase == Phase::Opening => true,
            (None, Coming::File(_)) if self.sound.phase == Phase::Opening => false,
            _ => self.queue.here().map_or_else(|| playlist::is_station(&self.path), |at| self.queue.items[at].on_air()),
        }
    }
    /// Песня по ссылке: пока она не открылась, её качают.
    pub fn from_net(&self) -> bool {
        playlist::is_web(&self.path) && !self.on_air()
    }
    pub fn can_seek(&self) -> bool {
        self.sound.about.as_ref().is_some_and(|about| about.can_seek && about.length > 0) && !matches!(self.sound.phase, Phase::Failed(_) | Phase::Opening)
    }
    fn seek(&mut self, at: u32) {
        if self.can_seek() {
            self.player.seek(at);
            self.sound.at = at;
            self.dirty = true;
        }
    }
    /// Большая кнопка и пробел.
    fn toggle(&mut self) {
        match self.sound.phase {
            Phase::Playing => self.player.pause(true),
            Phase::Paused => {
                self.resting = false;
                self.player.pause(false);
            }
            // Станция отвечает не сразу, а песня по ссылке ещё скачивается: можно и передумать.
            Phase::Opening if playlist::is_web(&self.path) => self.player.pause(true),
            Phase::Opening if self.resting => {
                self.resting = false; // песня с прошлого раза ещё открывается, а её уже просят играть
                self.player.pause(false);
            }
            Phase::Opening => {
                self.resting = true;
                self.player.pause(true);
            }
            Phase::Failed(_) => self.retry(),
            // Музыка кончилась или её остановили: снова эта песня, а если очередь доиграла до конца — с её начала.
            Phase::Ended | Phase::Nothing => {
                let end = self.sound.phase == Phase::Ended && self.queue.step(false, false).is_none();
                let next = if end || self.queue.now.is_none() { self.queue.first() } else { self.queue.now };
                match next {
                    Some(item) => self.start(item, true),
                    None if self.path.is_empty() => {}
                    // Очередь очистили, а песня осталась на виду: кладём её обратно.
                    None => {
                        let ids = self.queue.insert(0, vec![Fresh { path: self.path.clone(), tags: None }]);
                        self.start(ids[0], true);
                    }
                }
            }
        }
    }
    fn retry(&mut self) {
        self.offered.clear(); // раз просят ещё раз, и о том, чего песне не хватает, спросим снова
        if let Some(now) = self.queue.now {
            self.start(now, true);
        }
    }
    fn go(&mut self, back: bool) {
        if let Some(item) = self.queue.step(back, false) {
            // Рамка выбора осталась бы на прежней строке и держала бы список там, а играющей песни в нём было бы не видно.
            self.pick = None;
            self.start(item, false);
        }
    }
    fn turn_part(&mut self, back: bool) {
        let Some((song, songs)) = self.sound.about.as_ref().map(|about| (about.song, about.songs)) else { return };
        let next = if back { song.checked_sub(1) } else { Some(song + 1).filter(|next| *next < songs) };
        if let Some(next) = next {
            self.player.turn(next);
        }
    }
    fn set_volume(&mut self, volume: u32) {
        (self.volume, self.muted) = (volume.min(100), false);
        self.player.level(self.volume);
        self.dirty = true;
        self.later();
    }
    /// Может ли нормализатор работать сейчас. Он ровняет любой звук, который играет ОС. А песню на карте Evo играют её микросхемы, и до их звука
    /// ОС не дотянуться: кнопки тогда нет.
    fn can_even(&self) -> bool {
        self.card == 0
    }
    fn mute(&mut self) {
        self.muted = !self.muted;
        self.player.level(if self.muted { 0 } else { self.volume });
        self.dirty = true;
        self.later();
    }

    // ---- Виджет «Сейчас играет» ----

    /// Рассказать оболочке о песне, пока окно свёрнуто: она нарисует виджет на столе. Секунды оболочка считает сама, поэтому говорим, только
    /// когда что-то изменилось или её счёт разошёлся с настоящим.
    fn share(&mut self, shell: &Shell, port: &Port) {
        let now = os::clock_us();
        let away = self.hidden && self.window != 0;
        let song = if away && self.mood() != Mood::Empty { self.song_card() } else { shell_song::default() };
        let same = self.told.as_ref().is_some_and(|(told, since)| {
            let passed = if u32::from(told.state) == SHELL_SONG_PLAYING { ((now - since) / 1000) as u32 } else { 0 };
            let guess = if told.length > 0 { (told.at + passed).min(told.length) } else { told.at + passed };
            bytes_of(&[shell_song { at: told.at, ..song }]) == bytes_of(core::slice::from_ref(told)) && song.at.abs_diff(guess) < 400
        });
        let nothing = self.told.is_none() && u32::from(song.state) == SHELL_SONG_NONE; // ещё ни разу не сворачивали
        if !same && !nothing {
            // Порт достаточно назвать один раз. Не вышло — оболочка запускается заново, о ней скажет порт файлов.
            let _ = shell.song(self.window, &song, self.told.is_none().then_some(port));
            self.told = Some((song, now));
        }
        // Обложка — маленькая, под виджет. Песня ещё открывается — подождём: её обложка внутри файла.
        if away && self.badge != self.face && !matches!(self.mood(), Mood::Empty) && self.sound.phase != Phase::Opening {
            self.badge = self.face;
            ART.give(Art::Badge { face: self.face, data: self.sound.cover.clone(), path: self.path.clone() });
        }
        if let Some(picture) = self.badge_ready.take() {
            let _ = shell.cover(picture.as_ref());
        }
    }
    /// Нынешняя песня записью для оболочки.
    fn song_card(&self) -> shell_song {
        let state = match self.mood() {
            Mood::Empty => SHELL_SONG_NONE,
            Mood::Playing => SHELL_SONG_PLAYING,
            Mood::Paused => SHELL_SONG_PAUSED,
            Mood::Loading => SHELL_SONG_OPENING,
            Mood::Ended => SHELL_SONG_ENDED,
            Mood::Broken(_) => SHELL_SONG_BROKEN,
        };
        let marks = [
            (self.queue.step(true, false).is_some(), SHELL_CAN_PREV),
            (self.queue.step(false, false).is_some(), SHELL_CAN_NEXT),
            (self.can_seek(), SHELL_CAN_SEEK),
            (self.on_air(), SHELL_CAN_LIVE),
        ];
        let (icon, long, short) = self.route_now();
        let output = [(icons::HEADPHONES, SHELL_OUTPUT_EARS), (icons::EVO_CARD, SHELL_OUTPUT_CARD), (icons::SOUND, SHELL_OUTPUT_SPEAKER)];
        let output = output.iter().find(|(other, _)| core::ptr::eq(*other, icon)).map_or(SHELL_OUTPUT_DAC, |(_, output)| *output);
        let (title, artist) = self.names();
        // На виджете две строки, а о станции известно три вещи: исполнителя нет — скажем хотя бы, что это за станция.
        let artist = if artist.is_empty() { self.station() } else { artist };
        shell_song {
            state: state as u8,
            can: marks.iter().filter(|(can, _)| *can).map(|(_, mark)| *mark).sum::<u32>() as u8,
            output: output as u8,
            volume: self.volume as u8,
            at: self.at(),
            length: self.known_length(),
            title: shell::field(&title),
            artist: shell::field(&artist),
            file: shell::field(playlist::called(&self.path)),
            route: shell::field(if output == SHELL_OUTPUT_CARD { &long } else { &short }),
        }
    }
    /// Человек нажал что-то на виджете.
    fn remote(&mut self, event: &Event) {
        let [_, what, value, _] = event.arg;
        if event.code != SHELL_EV_SONG {
            return;
        }
        match what {
            SHELL_DO_TOGGLE => self.toggle(),
            SHELL_DO_PREV => self.go(true),
            SHELL_DO_NEXT => self.go(false),
            SHELL_DO_SEEK => self.seek(value),
            SHELL_DO_VOLUME => self.set_volume(value),
            _ => {}
        }
        self.eager = os::clock_us() + 300_000;
    }

    // ---- Куда играть ----

    fn set_outputs(&mut self, outputs: Vec<Output>) {
        if outputs != self.outputs {
            self.outputs = outputs;
            self.dirty = true;
        }
        self.steer();
    }
    /// Сказать проигрывателю номер выхода, если он теперь другой. Карт Evo в наушниках не слышно, поэтому, когда выбраны карты, остальные песни
    /// очереди играет ЦАП, а не Bluetooth.
    fn steer(&mut self) {
        let wanted = |output: &&Output| if self.on_cards() { output.kind == AUDIO_DAC } else { self.route.as_ref() == Some(&output.name) };
        // Наушники, выбранные для музыки, могли включиться только сейчас, а номер у них каждый раз новый.
        let number = self.outputs.iter().find(wanted).filter(|output| !(self.on_cards() && output.current)).map_or(0, |output| output.number);
        if number != self.routed {
            self.routed = number;
            self.player.route(number);
        }
    }
    /// Evo появилась или пропала.
    fn evo_is(&mut self, here: bool) {
        self.set_cards(if here { Cards::Looking } else { Cards::Absent });
        if here {
            CARDS.give(());
        }
    }
    fn set_cards(&mut self, cards: Cards) {
        self.dirty |= cards != self.cards;
        self.cards = cards;
        self.tell_cards();
        if matches!(self.cards, Cards::Found(_)) {
            self.evo_is_back();
        }
    }
    /// Какую музыку играют карты: `EVO_CARD_...`.
    fn given(&self) -> u32 {
        let Cards::Found(cards) = self.cards else { return 0 };
        if self.chosen { cards.found | cards.blind & self.trusted } else { 0 }
    }
    /// Сказать проигрывателю, на каких картах можно играть. Карты те же, а Evo сбросили — сказать нужно всё равно: он вернёт песню на карту.
    fn tell_cards(&mut self) {
        self.player.cards(self.given());
    }
    /// Для какой карты написана нынешняя песня: `EVO_CARD_...`, 0 — ни для какой. Песня не открылась — об этом говорит её подпись: MIDI без
    /// банка инструментов не сыграть, а синтезатору на карте банк не нужен.
    pub fn kind(&self) -> u32 {
        let signed = || self.queue.items.iter().find(|item| self.queue.now == Some(item.id))?.tags.as_ref()?.cards;
        self.sound.about.as_ref().map(|about| about.cards).or_else(signed).unwrap_or(0)
    }
    /// Человек выбрал строку меню. Выход один: наушники, ЦАП или карты Evo. Карты берут свою музыку, а песню, которую они не умеют, играет ЦАП.
    fn set_goal(&mut self, goal: Goal) {
        let kind = self.kind();
        match goal {
            Goal::Cards => {
                self.chosen = true;
                // Под строкой было написано «SAA1099 есть? Нажмите» — это и есть ответ.
                if let Cards::Found(cards) = self.cards {
                    self.trusted |= kind & cards.blind;
                }
            }
            Goal::Output(route) => {
                // Невидимую карту послушали и ушли с неё: может быть, её и нет. В другой раз спросим снова.
                (self.chosen, self.trusted) = (false, self.trusted & !kind);
                self.set_route(route);
            }
        }
        self.tell_cards();
        // Песня не играла, а карта её сыграет: сразу и играем.
        if matches!(self.sound.phase, Phase::Failed(_)) && self.given() & kind != 0 {
            self.retry();
        }
        self.dirty = true;
        self.later();
    }
    fn set_route(&mut self, route: Option<String>) {
        self.route = route;
        self.set_outputs(self.outputs.clone());
        self.dirty = true;
        self.later();
    }

    // ---- Ответы потоков ----

    fn done(&mut self, done: Done) {
        self.dirty = true;
        match done {
            Done::Folder { path, real, songs } => {
                // Открыли уже другой файл или очередь успели изменить — папка не нужна.
                if self.queue.items.len() != 1 || self.queue.items[0].path != path {
                    return;
                }
                self.queue.items[0].path = real.clone();
                let fresh = |paths: &[String]| paths.iter().map(|path| Fresh { path: path.clone(), tags: None }).collect();
                if let Some(at) = songs.iter().position(|song| *song == real) {
                    self.queue.insert(1, fresh(&songs[at + 1..]));
                    self.queue.insert(0, fresh(&songs[..at]));
                }
                self.plan();
                self.catch_up();
                self.show_now();
            }
            Done::Songs { songs, play, all, turn } => {
                // Пока читали список, человек уже включил другое: оно важнее. Просили добавить — добавим, но играть не станем.
                let late = play && turn != self.turn;
                if songs.is_empty() || late && all {
                    return;
                }
                let play = play && !late;
                if all && play {
                    self.queue.clear(); // открыли список песен в «Файлах»: очередью становится он
                    self.top = 0;
                }
                // Новые песни всегда встают в конец — и добавленные, и те, что просили играть сейчас: порядок, который сложил человек, не меняется.
                // Просят играть то, что и так лежит в конце очереди, — второй раз не кладём.
                let ids = match self.queue.tail(&songs) {
                    Some(ids) if play => ids,
                    _ => self.queue.insert(self.queue.items.len(), songs),
                };
                if play {
                    self.pick = None;
                    let first = if self.queue.shuffle { self.queue.any(&ids) } else { ids[0] };
                    self.start(first, true);
                    // В узком окне список закрывает песню: вернуть её.
                    if self.covers() {
                        self.list = false;
                    }
                } else {
                    self.plan();
                }
            }
        }
    }
    fn drawn(&mut self, drawn: Drawn) {
        self.dirty = true;
        match drawn {
            Drawn::Badge { face, picture } => {
                if face == self.face {
                    if picture.is_none() {
                        self.look_far(Want::Badge);
                    }
                    self.badge_ready = Some(picture);
                }
            }
            Drawn::Record(picture) => self.record = picture.filter(|picture| picture.width == self.record_side),
            Drawn::Cover { order, picture } => {
                if order == self.cover.order {
                    if picture.is_none() {
                        let (_, side, rim) = self.cover.made;
                        self.look_far(Want::Cover { order, side, rim });
                    }
                    self.cover.picture = picture;
                    self.cover.number += 1;
                }
            }
        }
    }
    fn seen(&mut self, seen: Seen) {
        self.dirty = true;
        match seen {
            Seen::Tags { id, tags } => {
                if let Some(item) = self.queue.item(id) {
                    // Подписи не прочитались: файла нет или формат не знаком. Скажет об этом сама игра, а пока — имя файла.
                    let known = queue::Tags { cards: Some(0), ..item.tags.clone().unwrap_or_default() };
                    item.learn(tags.unwrap_or(known));
                }
            }
            Seen::Thumb { path, picture } => {
                if self.thumbs.len() > 300 {
                    self.thumbs.clear();
                    self.asked.clear();
                }
                self.thumbs.insert(path, picture);
            }
            Seen::Why { id, key, ready, back, cards } => self.found_why(id, key, ready, back, cards),
        }
    }
    /// Попросить подписи и миниатюры для строк, которые видны. По одной порции: пока человек листает, прежние уже могли уехать.
    fn ask(&mut self) {
        if LOOK.busy() || !self.list {
            return;
        }
        let rows = self.rows(self.browse);
        if !self.browse {
            for item in self.queue.items.iter().skip(self.top).take(rows).filter(|item| item.unread()) {
                LOOK.give(Look::Tags { id: item.id, path: item.path.clone() });
            }
            return;
        }
        if matches!(self.shelf.what(), LIBRARY_FOLDERS | LIBRARY_TYPES) || self.shelf.playlists() {
            return; // у них — свой значок
        }
        for at in self.shelf.top..(self.shelf.top + rows).min(self.shelf.count()) {
            let Some(row) = self.shelf.row(at) else { break };
            if self.asked.insert(row.path.clone()) {
                LOOK.give(Look::Thumb { path: row.path, side: view::THUMB, paper: self.look.panel });
            }
        }
    }
    /// Обложка под нынешнюю песню, размер окна и тему.
    fn dress(&mut self) {
        let (side, rim) = (self.layout().art, view::paint(self.look).corner);
        // Светлая тема: у песни без обложки — пластинка из готовых точек. Нужна она одна на размер окна.
        let want = if self.look.light { side } else { 0 };
        if self.record_side != want {
            self.record_side = want;
            self.record = None;
            if want > 0 {
                ART.give(Art::Record { side, corner: rim });
            }
        }
        let made = (self.face, side, rim);
        if self.cover.made == made || self.sound.about.is_none() && !matches!(self.sound.phase, Phase::Failed(_) | Phase::Nothing) {
            return;
        }
        self.cover.made = made;
        self.cover.order += 1;
        if self.sound.about.is_some() {
            ART.give(Art::Cover { order: self.cover.order, data: self.sound.cover.clone(), path: self.path.clone(), side, rim });
        } else {
            self.cover.picture = None;
            self.cover.number += 1;
        }
        self.dirty = true;
    }
    /// Своей обложки у песни нет: поискать в сети — по адресу от станции или по исполнителю и названию.
    fn look_far(&self, want: Want) {
        let Some(about) = self.sound.about.as_deref() else { return };
        let mut names = Some((about.artist.clone(), about.title.clone())).filter(|(artist, title)| !artist.is_empty() && !title.is_empty());
        // Исполнителя в файле нет — может быть, всё сказано в его имени. У музыки микросхем и трекеров обложек не бывает.
        if names.is_none() && !playlist::is_web(&self.path) {
            names = os::names::of_song(&self.path);
        }
        if about.channels > 0 && (names.is_some() || !about.art.is_empty()) {
            FAR.give(Far { face: self.face, art: about.art.clone(), names, want });
        }
    }

    // ---- Действия ----

    /// Строка библиотеки: играть её песни или добавить их в очередь.
    fn take(&mut self, at: usize, play: bool) {
        let Some(row) = self.shelf.row(at) else { return };
        if self.shelf.playlists() {
            let turn = if play { self.wish() } else { 0 };
            WORK.give(Job::List { path: row.path, play, all: false, turn });
        } else if self.shelf.what() == LIBRARY_ITEMS {
            let turn = if play { self.wish() } else { 0 };
            self.done(Done::Songs { songs: vec![work::fresh(&row)], play, all: false, turn });
        } else {
            let turn = if play { self.wish() } else { 0 };
            WORK.give(Job::Songs { wishes: vec![self.shelf.inside(&row)], play, all: false, turn });
        }
    }
    /// Весь результат поиска, включая строки за краем.
    fn take_all(&mut self, play: bool) {
        let count = self.shelf.count();
        let wishes = match self.shelf.what() {
            LIBRARY_ITEMS => vec![self.shelf.wish()],
            _ => {
                let mut rows: Vec<_> = (0..count).map_while(|at| self.shelf.row(at)).collect();
                rows.sort_by_key(|row| row.kind == LIBRARY_PLAYLISTS); // сначала сами песни, за ними — чего нет среди них, но есть в списках
                rows.iter().map(|row| self.shelf.inside(row)).collect()
            }
        };
        if count > 0 {
            let turn = if play { self.wish() } else { 0 };
            WORK.give(Job::Songs { wishes, play, all: false, turn });
        }
    }
    fn act(&mut self, act: Act) {
        self.dirty = true;
        match act {
            Act::Stage => self.pick = None,
            Act::Text(_) | Act::Paper | Act::Plate | Act::Seek | Act::Volume | Act::Scroll => {}
            Act::Retry => self.retry(),
            Act::PartBack => self.turn_part(true),
            Act::PartNext => self.turn_part(false),
            Act::Shuffle => {
                self.queue.set_shuffle(!self.queue.shuffle);
                self.plan();
                self.later();
            }
            Act::Repeat => {
                self.queue.repeat = match self.queue.repeat {
                    Repeat::No => Repeat::All,
                    Repeat::All => Repeat::One,
                    Repeat::One => Repeat::No,
                };
                self.plan();
                self.later();
            }
            Act::Even if self.can_even() => {
                self.even = !self.even;
                self.player.even(self.even);
                self.later();
            }
            Act::Even => {}
            Act::Prev => self.go(true),
            Act::Next => self.go(false),
            Act::Play => self.toggle(),
            Act::Output => {
                self.listed = Some(Listed::Outputs);
                self.list_of(false);
            }
            Act::Route(at) => {
                if let Some(route) = self.routes().into_iter().nth(at) {
                    let cards = route.goal == Goal::Cards;
                    self.set_goal(route.goal);
                    // Нынешнюю песню карты не сыграют. Список открываем снова: под пунктом теперь написано почему.
                    if cards && self.given() & self.kind() == 0 {
                        self.listed = Some(Listed::Outputs);
                        self.list_of(false);
                    }
                }
            }
            Act::Mute => self.mute(),
            Act::List => {
                self.list = !self.list;
                (self.shelf.typing, self.pick, self.shelf.pick) = (false, None, None);
                self.show_now();
                self.later();
            }
            Act::Tab(browse) => {
                self.list = true;
                self.browse = browse;
                self.shelf.typing = false;
                self.show_now();
                self.later();
            }
            Act::Browse => self.act(Act::Tab(true)),
            Act::Field => self.shelf.typing = true,
            Act::Wipe => {
                self.shelf.search = Default::default();
                self.shelf.typing = true;
                self.shelf.find(false);
            }
            Act::Sections => {
                self.listed = Some(Listed::Sections);
                self.list_of(false);
            }
            Act::Section(at) => {
                self.shelf.section = at;
                self.shelf.find(false);
                self.later();
            }
            Act::Row(at) if self.browse => self.take(at, true),
            Act::Row(at) => {
                if let Some(id) = self.queue.items.get(at).map(|item| item.id) {
                    self.start(id, true);
                    if self.covers() {
                        self.list = false; // в узком окне список закрывает песню: вернуть её
                    }
                }
            }
            Act::RowPlay(at) => self.take(at, true),
            Act::RowAdd(at) => self.take(at, false),
            Act::Mix => {
                self.queue.mix();
                self.top = 0;
                self.plan();
            }
            Act::Clear => {
                self.wish(); // и то, что ещё читается, играть уже не просят
                self.queue.clear();
                (self.top, self.pick) = (0, None);
                self.plan();
            }
            Act::PlayAll => self.take_all(true),
            Act::AddAll => self.take_all(false),
            Act::Keys => self.popup = Some(Popup::Keys),
            Act::Away => self.popup = None,
        }
    }
    fn remove(&mut self, id: u32) {
        let Some(at) = self.queue.find(id) else { return };
        self.queue.remove(id);
        if self.pick == Some(id) {
            // Рамка — на следующей строке: так убирают несколько подряд.
            self.pick = self.queue.items.get(at).or(self.queue.items.last()).map(|item| item.id);
        }
        self.plan();
    }
    fn shift(&mut self, id: u32, up: bool) {
        let Some(at) = self.queue.find(id) else { return };
        if !(up && at == 0) {
            self.queue.shift(id, if up { at - 1 } else { at + 2 });
            self.top = view::shown(self.top, if up { at - 1 } else { (at + 1).min(self.queue.items.len() - 1) }, self.rows(false), self.queue.items.len());
            self.plan();
        }
    }
    fn paste(&mut self) {
        if let Some((paths, _)) = clipboard::files() {
            WORK.give(Job::Paste(paths));
        } else if let Some(text) = clipboard::text() {
            self.done(Done::Songs { songs: work::stations(&text), play: false, all: false, turn: 0 });
        }
    }

    // ---- Меню правой кнопки: рисует его оболочка ----

    fn items(&mut self, at: Option<(i32, i32)>) {
        self.popup = None;
        self.dirty = true;
        let row = match at {
            Some((x, y)) => match self.under(x, y) {
                Some(Act::Row(at) | Act::RowPlay(at) | Act::RowAdd(at)) => Some(at),
                _ => None,
            },
            None if self.browse => self.shelf.pick,
            None => self.pick.and_then(|id| self.queue.find(id)),
        }
        .filter(|_| self.list);
        let words = self.words;
        let mut list: Menu<Do> = Menu::new("music_app", "");
        let mut add = |what: Do, icon: &'static str, key: &str, keys: &str, apart: bool| {
            if apart {
                list.apart();
            }
            list.add(what, icon, words.say(key), keys);
        };
        let title: String;
        if let Some(at) = row.filter(|_| self.browse) {
            self.shelf.pick = Some(at);
            title = self.shelf.row(at).map(|row| row.title).unwrap_or_default();
            add(Do::Act(Act::RowPlay(at)), "play", "do.play", "Enter", false);
            add(Do::Act(Act::RowAdd(at)), "list", "add", "", false);
        } else if let Some(item) = row.and_then(|at| self.queue.items.get(at)) {
            let (id, last) = (item.id, self.queue.items.last().map(|item| item.id));
            title = item.title().into();
            add(Do::Start(id), "play", "do.play", "Enter", false);
            if row != Some(0) {
                add(Do::Up(id), "up", "do.up", "Ctrl+↑", false);
            }
            if last != Some(id) {
                add(Do::Down(id), "down", "do.down", "Ctrl+↓", false);
            }
            list.danger(Do::Remove(id), "trash", words.say("do.remove"), "Delete");
            self.pick = Some(id);
        } else {
            title = words.say("title").into();
            match self.mood() {
                Mood::Empty | Mood::Loading => {}
                Mood::Playing => add(Do::Act(Act::Play), "pause", "do.pause", words.say("key.space"), false),
                _ => add(Do::Act(Act::Play), "play", "do.play", words.say("key.space"), false),
            }
            if !matches!(self.sound.phase, Phase::Nothing) {
                add(Do::Stop, "close", "do.stop", "", false);
            }
            if self.queue.step(false, false).is_some() {
                add(Do::Act(Act::Next), "next", "do.next", "PgDn", false);
            }
            if self.queue.step(true, false).is_some() {
                add(Do::Act(Act::Prev), "prev", "do.prev", "PgUp", false);
            }
            add(Do::Act(Act::List), "list", if self.list { "do.hide" } else { "do.list" }, "L", true);
            add(Do::Act(Act::Output), "sound", "output", "O", false);
            if clipboard::files().is_some() || clipboard::text().is_some_and(|text| !work::stations(&text).is_empty()) {
                add(Do::Paste, "copy", "do.paste", "Ctrl+V", false);
            }
            add(Do::Act(Act::Keys), "keyboard", "do.keys", "F1", false);
        }
        list.title(&title);
        self.menu = list.show(self.window, at, (self.size.0 / 3, self.size.1 / 3), &self.menus).unwrap_or_default();
        self.listed = None;
    }
    /// Открыть список под его кнопкой; `more` — обновить строки открытого.
    fn list_of(&mut self, more: bool) {
        let Some(listed) = self.listed else { return };
        let mut list: Menu<Do> = Menu::new("", if listed == Listed::Outputs { self.words.say("output") } else { "" });
        if listed == Listed::Outputs {
            self.lines.clear();
            for (at, route) in self.routes().into_iter().enumerate() {
                list.add(Do::Act(Act::Route(at)), route.icon, &route.label, "").note(&route.note).now(route.chosen);
                self.lines.push((route.label, route.note, route.chosen));
            }
        } else {
            for (at, section) in SECTIONS.iter().enumerate() {
                list.add(Do::Act(Act::Section(at)), "", self.words.say(section.word), "").now(at == self.shelf.section);
            }
        }
        let shown = if more { list.refresh(self.window, &self.menus) } else { list.under(self.window, self.button_of(listed), &self.menus) };
        match shown {
            Ok(shown) => self.menu = shown,
            Err(_) if more => {}          // список уже закрыли: чем это кончилось, скажет событие
            Err(_) => self.listed = None, // окно не впереди: список открывать негде
        }
        self.dirty = true;
    }
    /// Пока открыт список выходов, наушники могли включиться, а карты — найтись.
    fn relist(&mut self) {
        if self.listed == Some(Listed::Outputs) {
            let now = self.routes();
            let same = now.len() == self.lines.len()
                && now.iter().zip(&self.lines).all(|(route, (label, note, chosen))| (&route.label, &route.note, route.chosen) == (label, note, *chosen));
            if !same {
                self.list_of(true);
            }
        }
    }
    fn chosen(&mut self, event: &Event) {
        if self.menu.closed(event) {
            self.dirty |= self.listed.take().is_some();
        }
        let Some(what) = self.menu.chosen(event) else { return };
        self.dirty = true;
        match what {
            Do::Act(act) => self.act(act),
            Do::Up(id) => self.shift(id, true),
            Do::Down(id) => self.shift(id, false),
            Do::Remove(id) => self.remove(id),
            Do::Start(id) => self.start(id, true),
            Do::Stop => self.player.stop(),
            Do::Paste => self.paste(),
        }
    }

    // ---- Мышь ----

    fn input(&mut self, input: Input) {
        match input {
            Input::Close(_) => self.finished = true,
            Input::Changed => {
                // Экран стал другим (масштаб, тема) или поднят заново: окно открываем снова под новый размер.
                let state = self.screen.state().ok().filter(|state| state.ready);
                if state != self.state {
                    self.state = state;
                    if state.is_some() {
                        let _ = self.open_window();
                    }
                }
                self.choose();
            }
            Input::Left(_) => (self.over, self.dirty) = (None, true),
            Input::Mouse(mouse) => self.mouse(mouse),
            Input::Key(key) if key.down => self.key(key),
            Input::Items(_, at) => self.items(at),
            Input::Language => self.dirty = true, // поле ввода пишет язык справа
            Input::Shown(_, shown) => (self.hidden, self.dirty) = (!shown, self.dirty || shown), // пока окна не видно, спектр не рисуем
            _ => {}
        }
    }
    /// Что лежит в этой точке окна.
    fn under(&self, x: i32, y: i32) -> Option<Act> {
        self.drawn.iter().rev().find_map(|part| part.zones.iter().rev().find(|zone| zone.at.has(x, y)).map(|zone| zone.act))
    }
    fn mouse(&mut self, mouse: Mouse) {
        self.over = Some((mouse.x, mouse.y));
        let act = self.under(mouse.x, mouse.y);
        if act != self.hover {
            (self.hover, self.dirty) = (act, true);
        }
        if self.drag.is_some() {
            self.dirty = true;
            return self.dragging(mouse);
        }
        if mouse.lines != 0 {
            self.wheel(act, &mouse);
        }
        if mouse.pressed(1) {
            self.dirty = true;
            self.held = act;
            if act != Some(Act::Field) && act != Some(Act::Wipe) {
                self.shelf.typing = false;
            }
            match act {
                Some(Act::Field) => {
                    let at = self.drawn.iter().flat_map(|part| &part.zones).find(|zone| zone.act == Act::Field).map(|zone| zone.at);
                    if let Some(at) = at {
                        let place = view::search_field(at, &self.shelf).place(&self.screen, mouse.x);
                        self.shelf.search.put(place);
                    }
                }
                Some(Act::Row(at)) => {
                    if self.browse {
                        self.shelf.pick = Some(at);
                    } else if let Some(id) = self.queue.items.get(at).map(|item| item.id) {
                        self.pick = Some(id);
                        self.drag = Some(Drag::Row { id, from: mouse.y, to: None });
                    }
                    if mouse.twice {
                        (self.held, self.drag) = (None, None);
                        self.act(Act::Row(at));
                    }
                }
                Some(Act::Seek) if self.can_seek() => {
                    self.drag = Some(Drag::Seek(0));
                    self.dragging(mouse);
                }
                Some(Act::Volume) => {
                    self.drag = Some(Drag::Volume);
                    self.dragging(mouse);
                }
                Some(Act::Scroll) => match self.grip() {
                    Some(grip) if grip.has(mouse.x, mouse.y) => self.drag = Some(Drag::Scroll(mouse.y - grip.y)),
                    Some(grip) => {
                        let page = self.rows(self.browse) as isize;
                        self.scroll(if mouse.y < grip.y { -page } else { page });
                    }
                    None => {}
                },
                _ => {}
            }
        }
        if mouse.released(1)
            && let Some(act) = self.held.take().filter(|held| act == Some(*held) && !matches!(held, Act::Row(_)))
        {
            self.act(act);
        }
    }
    fn dragging(&mut self, mouse: Mouse) {
        let end = mouse.down & 1 == 0;
        match self.drag.take() {
            Some(Drag::Seek(_)) => {
                let at = (self.along(Act::Seek, mouse.x) * self.length() as f32) as u32;
                if end { self.seek(at) } else { self.drag = Some(Drag::Seek(at)) }
            }
            Some(Drag::Volume) => {
                self.set_volume((self.along(Act::Volume, mouse.x) * 100.0 + 0.5) as u32);
                self.drag = (!end).then_some(Drag::Volume);
            }
            Some(Drag::Scroll(grab)) => {
                if let Some(top) = self.dragged(mouse.y - grab) {
                    self.set_top(top);
                }
                self.drag = (!end).then_some(Drag::Scroll(grab));
            }
            Some(Drag::Row { id, from, to }) => {
                if end {
                    if let Some(to) = to {
                        self.queue.shift(id, to);
                        self.plan();
                    }
                    return;
                }
                // Рука дрогнула на пару точек — это ещё щелчок, а не перенос.
                let to = if to.is_some() || (mouse.y - from).abs() > 6 { Some(self.gap_at(mouse.y)) } else { None };
                self.drag = Some(Drag::Row { id, from, to });
            }
            None => {}
        }
        if end {
            self.held = None;
        }
    }
    fn wheel(&mut self, act: Option<Act>, mouse: &Mouse) {
        match act {
            Some(Act::Volume | Act::Mute) => {
                let volume = self.volume as i32 + mouse.wheel * 5;
                self.set_volume(volume.clamp(0, 100) as u32);
            }
            Some(Act::Plate) => {}
            Some(Act::Row(_) | Act::RowPlay(_) | Act::RowAdd(_) | Act::Paper | Act::Scroll) => self.scroll(-mouse.lines as isize),
            _ => {}
        }
    }
    /// Сколько строк в открытом списке.
    pub fn total(&self) -> usize {
        if self.browse { self.shelf.count() } else { self.queue.items.len() }
    }
    fn set_top(&mut self, top: usize) {
        let top = top.min(self.total().saturating_sub(self.rows(self.browse)));
        if self.browse {
            self.shelf.top = top
        } else {
            self.top = top
        }
        self.dirty = true;
    }
    fn scroll(&mut self, rows: isize) {
        let top = if self.browse { self.shelf.top } else { self.top };
        self.set_top(top.saturating_add_signed(rows));
    }

    // ---- Клавиши ----

    /// Клавиши музыки на клавиатуре: их слышим из любого окна.
    fn far_key(&mut self, event: &Event) {
        let [_, key, ..] = event.arg;
        if event.code != INPUT_EV_KEY || key & INPUT_PRESSED == 0 || key & INPUT_REPEATED != 0 {
            return;
        }
        match key & INPUT_KEY_CODE {
            INPUT_KEY_PLAY => self.toggle(),
            INPUT_KEY_STOP => self.player.stop(),
            INPUT_KEY_PREVIOUS => self.go(true),
            INPUT_KEY_NEXT => self.go(false),
            _ => {}
        }
        self.eager = os::clock_us() + 300_000;
    }
    fn key(&mut self, key: Key) {
        self.dirty = true;
        if self.popup.is_some() {
            if matches!(key.code, INPUT_KEY_ENTER | INPUT_KEY_PAD_ENTER | INPUT_KEY_SPACE | INPUT_KEY_ESC | INPUT_KEY_F1) {
                self.popup = None;
            }
            return;
        }
        if key.ctrl {
            match (key.code, self.pick.filter(|_| self.list && !self.browse)) {
                (KEY_F, _) => {
                    self.act(Act::Tab(true));
                    self.shelf.typing = true;
                }
                (INPUT_KEY_UP, Some(id)) => self.shift(id, true),
                (INPUT_KEY_DOWN, Some(id)) => self.shift(id, false),
                (KEY_V, _) if !self.shelf.typing => self.paste(),
                _ if self.shelf.typing => drop(self.typed(&key)),
                _ => {}
            }
            return;
        }
        if self.shelf.typing {
            match key.code {
                INPUT_KEY_ESC => {
                    if self.shelf.search.text.is_empty() {
                        self.shelf.typing = false;
                    } else {
                        self.act(Act::Wipe);
                    }
                    return;
                }
                // Из поля — в найденное.
                INPUT_KEY_ENTER | INPUT_KEY_PAD_ENTER | INPUT_KEY_DOWN => {
                    self.shelf.typing = false;
                    return self.walk(0);
                }
                INPUT_KEY_TAB | INPUT_KEY_F1 | INPUT_KEY_UP | INPUT_KEY_PAGE_UP | INPUT_KEY_PAGE_DOWN => {}
                _ => {
                    self.typed(&key);
                    return;
                }
            }
        }
        // Стрелки вверх и вниз — громкость, а если выбрана строка списка — ход по нему.
        let walking = self.list && (self.browse || self.pick.is_some() || self.covers());
        match key.code {
            INPUT_KEY_SPACE if !key.again => self.toggle(),
            INPUT_KEY_LEFT | INPUT_KEY_RIGHT => {
                let step = if key.code == INPUT_KEY_LEFT { -LEAP } else { LEAP };
                self.seek(self.at().saturating_add_signed(step).min(self.length()));
            }
            INPUT_KEY_PAGE_UP => self.go(true),
            INPUT_KEY_PAGE_DOWN => self.go(false),
            KEY_OPEN => self.turn_part(true),
            KEY_CLOSE => self.turn_part(false),
            INPUT_KEY_UP if walking => self.walk(-1),
            INPUT_KEY_DOWN if walking => self.walk(1),
            INPUT_KEY_UP => self.set_volume(self.volume + 5),
            INPUT_KEY_DOWN => self.set_volume(self.volume.saturating_sub(5)),
            INPUT_KEY_HOME if walking => self.walk(isize::MIN / 2),
            INPUT_KEY_END if walking => self.walk(isize::MAX / 2),
            INPUT_KEY_ENTER | INPUT_KEY_PAD_ENTER if !key.again => {
                let row = if self.browse { self.shelf.pick } else { self.pick.and_then(|id| self.queue.find(id)) };
                match row.filter(|_| self.list) {
                    Some(at) => self.act(Act::Row(at)),
                    None if self.sound.phase == Phase::Nothing && self.queue.items.is_empty() => self.act(Act::Browse),
                    // Открыта библиотека, а строка ещё не выбрана: сперва встаём на неё, а не включаем прежнюю песню.
                    None if self.list && self.browse && self.total() > 0 => self.walk(0),
                    None => self.toggle(),
                }
            }
            INPUT_KEY_DELETE => {
                if let Some(id) = self.pick.filter(|_| self.list && !self.browse) {
                    self.remove(id);
                }
            }
            INPUT_KEY_TAB => {
                self.act(Act::Tab(self.list && !self.browse));
                self.walk(0);
            }
            KEY_M => self.mute(),
            KEY_N => self.act(Act::Even),
            KEY_R => self.act(Act::Repeat),
            KEY_S => self.act(Act::Shuffle),
            KEY_L => self.act(Act::List),
            KEY_O => self.act(Act::Output),
            INPUT_KEY_F1 => self.act(Act::Keys),
            // Esc закрывает по одному: выбор строки, поиск, список в узком окне, само окно.
            INPUT_KEY_ESC if self.list && !self.browse && self.pick.is_some() => self.pick = None,
            INPUT_KEY_ESC if self.list && self.browse && !self.shelf.search.text.is_empty() => {
                self.act(Act::Wipe);
                self.shelf.typing = false;
            }
            INPUT_KEY_ESC if self.list => self.act(Act::List),
            INPUT_KEY_ESC => self.finished = true,
            _ => {}
        }
    }
    fn typed(&mut self, key: &Key) -> bool {
        let before = self.shelf.search.text.clone();
        let ours = self.shelf.search.key(key);
        if self.shelf.search.text != before {
            self.shelf.find(false);
        }
        ours
    }
    /// Ход по строкам списка. 0 — просто выбрать какую-нибудь: играющую или первую видимую.
    fn walk(&mut self, step: isize) {
        let total = self.total();
        if total == 0 {
            return;
        }
        let now = if self.browse { self.shelf.pick } else { self.pick.and_then(|id| self.queue.find(id)) };
        let start = || if self.browse { self.shelf.top } else { self.queue.here().unwrap_or(self.top) };
        let at = now.map_or_else(start, |now| now.saturating_add_signed(step)).min(total - 1);
        let top = view::shown(if self.browse { self.shelf.top } else { self.top }, at, self.rows(self.browse), total);
        if self.browse {
            self.shelf.pick = Some(at);
        } else {
            self.pick = self.queue.items.get(at).map(|item| item.id);
        }
        self.set_top(top);
    }
    // ---- Время ----

    /// Сколько ждать событий: пока идёт спектр — до следующего кадра.
    fn pause(&self) -> Duration {
        let now = os::clock_us();
        if self.finished || self.dirty && self.window != 0 {
            return Duration::ZERO;
        }
        let waits = match self.sound.phase {
            _ if now < self.eager => 20_000,
            _ if self.moves() => self.frame.saturating_sub(now),
            Phase::Playing => CRAWL,
            Phase::Opening => 30_000,
            _ => 500_000,
        };
        let waits = waits.min(self.mend_at().saturating_sub(now));
        Duration::from_micros(waits.min(self.save_at.map_or(u64::MAX, |at| at.saturating_sub(now))).max(1000))
    }
    /// Столбики сейчас движутся и видны. Песня встала или кончилась — они ещё опадают.
    fn moves(&self) -> bool {
        let seen = !self.hidden && !self.covers() && matches!(self.mood(), Mood::Playing | Mood::Paused | Mood::Ended);
        seen && (self.sound.phase == Phase::Playing || !self.meter.quiet())
    }
    fn tick(&mut self) {
        let now = os::clock_us();
        if self.save_at.is_some_and(|at| now >= at) {
            self.save(false);
        }
        if self.window == 0 && now >= self.reopen {
            self.reopen = now + 1_000_000;
            self.state = self.screen.state().ok().filter(|state| state.ready);
            if self.state.is_some() {
                let _ = self.open_window();
            }
        }
        if self.sound.phase != Phase::Opening {
            (self.share, self.making) = (0.0, false);
        } else if self.painted != Some(self.mood()) {
            self.dirty = true; // чтение затянулось: пора сказать об этом
        } else if self.mood() == Mood::Loading && !self.hidden && !self.on_air() && now >= self.ask_at {
            self.ask_at = now + ASK;
            // Доля не убывает: модуль мог открыть ещё один файл, и целое стало больше.
            let (share, making) = match self.player.coming() {
                Coming::File(share) if self.from_net() => (share, false),
                _ => os::music::share(&self.path).unwrap_or((0.0, false)),
            };
            let share = share.max(self.share);
            self.dirty |= share != self.share || making != self.making;
            (self.share, self.making) = (share, making);
        }
        let second = self.at() / 1000;
        if second != self.second || self.sound.phase == Phase::Playing && now >= self.crawled + CRAWL && self.length() > 0 {
            (self.second, self.crawled) = (second, now);
            self.dirty |= !self.hidden;
        }
        self.dress();
        self.ask();
    }
}
