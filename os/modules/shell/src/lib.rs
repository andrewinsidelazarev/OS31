//! Служба shell — оболочка: рабочий стол с виджетами, «Пуск», меню и вопросы пользователю.
//!
//! ЧТО ГДЕ. `garden.rs` — дерево виджетов: кто на ком стоит и где. `widgets.rs` — как виджет выглядит. `start.rs` — «Пуск» и поиск.
//! `shelf.rs` — ярлыки программ и их группы. `ask.rs` — окна о программах: первый запуск, выбор группы, поиск; ищет `hunt.rs`. `play.rs` — что в них
//! своего у игр самой Evo.
//! `popup.rs` — меню, календарь, громкость, сети, сообщения. `sides.rs` — связь со звуком, языком ввода и Bluetooth. `canvas.rs` — рисунок с местами, на которые можно нажать. `work.rs` — долгие дела в других потоках.
//! `wall.rs` — обои. `playing.rs` — виджет «Сейчас играет». Здесь — главный поток: события, что от них меняется, и листы на экране.
//!
//! КАК РИСУЕТСЯ. У каждого виджета свой лист (`SCREEN_SHEET`), и лежит он выше листа того, на ком виджет стоит. После любой перемены
//! рисунки собираются заново, но уходят только те, что получились другими: `refresh`. На экране поэтому меняется лишь нужное.
//!
//! СЛОВА — в `words/*.txt`, по файлу на язык. Готовые сады — в `gardens/*.txt`; свой сад — любой такой же файл на диске, его путь
//! записывают в настройку `shell.garden`.
//!
//! «НАСТРОЙКИ» — отдельная программа, `preferences`. «Пуск» показывает её вкладки, ищет по её строкам и открывает её на нужной: обе знают одну
//! и ту же таблицу, `common/options.rs`.
//!
//! Настройки: `shell.language` — `en`, `ru`, `it`; `shell.garden` — `windows`, `macos`, `free` или путь файла; `shell.folder` — папка,
//! которая лежит на столе, `/` — все диски; `shell.wallpaper` — картинка под ними, `PICTURE` из `abi/picture.h`; не нашлась — виден цвет темы;
//! `shell.wallpaper.fit` — `fill` или `inside`: заполнить экран или показать целиком; `shell.hide` и `shell.over` — виды виджетов через пробел:
//! какие убрать и какие поднять поверх приложения на весь экран; `shell.newapps` — `ask`, `add` или `no`: спросить, добавлять ли новое
//! приложение в «Пуск», добавить молча или не добавлять. Сама оболочка помнит ярлыки, `shell.app.N`, последние запущенные, `shell.last`,
//! свёрнутые группы, `shell.folded`, и те, что стоят на панели, `shell.pins`. И чужие: `clock.hours` — `24` или `12`; `clock.week` — первый день недели:
//! `monday`, `sunday`, `saturday`; `update.daily` — `no`: не спрашивать раз в сутки, нет ли новой версии; `update.told` — о какой уже сказали.
#![no_std]
use account::Account;
use ask::{Ask, Hunt, What, whereabouts, with};
use canvas::{Act, Canvas, Track, Zone};
use census::Census;
use core::{sync::atomic::Ordering, time::Duration};
use garden::{Garden, Kind};
use hunt::{HUNT, Step};
use os::{
    Error, Message, Port, Request, Result, Sender, Service,
    abi::*,
    alloc::{format, string::String, vec, vec::Vec},
    evorun::Evorun,
    files::Files,
    icons,
    net::Access,
    screen::*,
    settings::{News, Settings},
    time::{Clock, Date},
    ui::Line,
    words::{Language, Words},
};
use play::Loading;
use playing::Playing;
use popup::{Extra, Form, List, Networks, Popup, Row, To};
use shelf::{App, Place, Shelf};
use sides::Sides;
use spare::SPARE;
use start::View;
use verify::VERIFY;
use wall::WALL;
use widgets::{Facts, Wifi};
use work::{AIR, Again, DISKS, Done, Job, Move, Start, Wish, again};

#[path = "../../common/account.rs"]
mod account;
mod ask;
mod canvas;
mod census;
mod garden;
mod guard;
#[path = "../../common/hex.rs"]
mod hex;
mod hunt;
#[path = "../../common/interrupt.rs"]
mod interrupt;
#[path = "../../common/options.rs"]
mod options;
#[path = "../../common/places.rs"]
mod places;
mod play;
mod playing;
mod popup;
mod shelf;
mod sides;
mod spare;
mod start;
mod traffic;
#[path = "../../common/tree.rs"]
mod tree;
#[path = "../../common/trial.rs"]
mod trial;
mod verify;
mod wall;
mod widgets;
mod work;

os::program!(main);

static LANGUAGES: [Language; 3] = [
    Language {
        mark: "en",
        name: "English",
        words: concat!(include_str!("../words/en.txt"), include_str!("../../common/genres/en.txt"), include_str!("../../common/places/en.txt"), include_str!("../../common/interrupt/en.txt")),
    },
    Language {
        mark: "ru",
        name: "Русский",
        words: concat!(include_str!("../words/ru.txt"), include_str!("../../common/genres/ru.txt"), include_str!("../../common/places/ru.txt"), include_str!("../../common/interrupt/ru.txt")),
    },
    Language {
        mark: "it",
        name: "Italiano",
        words: concat!(include_str!("../words/it.txt"), include_str!("../../common/genres/it.txt"), include_str!("../../common/places/it.txt"), include_str!("../../common/interrupt/it.txt")),
    },
];
/// Слова «Настроек»: названия вкладок и строк.
static OPTIONS: [Language; 3] = [
    Language { mark: "en", name: "English", words: include_str!("../../common/options/en.txt") },
    Language { mark: "ru", name: "Русский", words: include_str!("../../common/options/ru.txt") },
    Language { mark: "it", name: "Italiano", words: include_str!("../../common/options/it.txt") },
];
const GARDENS: [(&str, &str); 3] =
    [("windows", include_str!("../gardens/windows.txt")), ("macos", include_str!("../gardens/macos.txt")), ("free", include_str!("../gardens/free.txt"))];

/// Лист на экране: чей он и что на нём сейчас нарисовано.
struct Sheet {
    number: u32,
    owner: Owner,
    at: Rect,
    steps: Steps,
    zones: Vec<Zone>,
    hand: bool,
    /// Плита, которую можно бросить ради Alt + Tab.
    light: bool,
}
#[derive(Clone, Copy, PartialEq, Debug)]
enum Owner {
    /// Подсказка у кнопки.
    Hint,
    /// Полное имя выделенного значка, когда подсказки выключены.
    Name,
    Plant(usize),
    /// Столбик значков: растение-папка и место столбика по x.
    Icons(usize, i32),
    Popup,
    /// Виджет передачи по сети и его тень: их рисует `flow`, а не `refresh`.
    Flow,
    Shade,
    /// Сообщение «программу не пустили в сеть» и его тень: рисует `note`.
    Note,
    NoteShade,
}

/// Подсказка у кнопки: что она делает и какими клавишами то же делается; где был указатель, когда встал на кнопку, и с
/// какого времени он там. Показывается не сразу (`shown`): кто просто ведёт мышь мимо, её не увидит.
struct Hint {
    /// Чья она: номер окна программы; ноль — наша собственная. Окно закрыли или свернули — подсказка уходит вместе с ним.
    window: u32,
    text: String,
    keys: String,
    at: (i32, i32),
    since: u64,
    shown: bool,
}

/// Программа, которая показывает файлы, присланные оболочкой: её имя, связь с ней, куда слать «есть файл» и сами файлы.
struct Reader {
    name: String,
    process: u32,
    client: u32,
    sender: Sender,
    files: Vec<String>,
    /// Её порт был полон, и о последних файлах она ещё не знает: скажем позже.
    late: bool,
}

impl Reader {
    fn offer(&mut self, path: &str) -> bool {
        match self.sender.post(SHELL_EV_FILE, [0; 4]) {
            Ok(()) => {}
            Err(Error::FULL) => self.late = true,
            Err(_) => return false,
        }
        self.files.push(path.into());
        true
    }
}

/// Столько ждём пунктов меню от окна, микросекунды. Плеер, начиная песню, бывает занят дольше полусекунды, и вместо меню песни открывалось меню окна.
const ANSWER: u64 = 1_500_000;
/// Чего ждём от окна, которое спросили о его пунктах меню.
struct Waiting {
    /// Где меню: место указателя, а если просили клавишей — угол окна.
    at: (i32, i32),
    window: u32,
    by_key: bool,
    /// До какого времени ждать ответа.
    until: u64,
}
/// Ядро ОС в Tang: то ли там, что пришло с этой версией ОС.
#[derive(Default)]
struct Core {
    /// Пора спросить службу обновлений.
    ask: bool,
    /// Там другое ядро, и о нём ещё не спрашивали.
    other: bool,
    /// Сколько раз ядро писали к прошлому ответу. Стало больше — писали только что, и человек ждёт, чем кончилось.
    written: Option<u32>,
    /// Чем кончилось: сказать об этом.
    told: Option<bool>,
}
/// Этаж плашек справа внизу: выше программ во весь экран, ниже меню и вопросов.
const FLOW: i32 = SCREEN_FLOOR_FULL as i32 + 500;
/// Окно, открывшее меню: ему скажем, что выбрал человек или что он передумал.
struct Chooser {
    sender: Sender,
    window: u32,
    number: u32,
}
impl Chooser {
    /// Меню закрыли, ничего не выбрав. Молчать нельзя: кнопка, под которой оно стояло, так и осталась бы «открытой».
    fn closed(chooser: Option<Chooser>) {
        if let Some(Chooser { sender, window, number }) = chooser {
            let _ = sender.post(SHELL_EV_CLOSED, [window, number, 0, 0]);
        }
    }
}
struct Shell {
    screen: Screen,
    interrupt: interrupt::Dialog<Job>,
    settings: Settings,
    clock: Option<Clock>,
    wifi: Option<Service>,
    sides: Sides,
    port: Port,
    state: Option<State>,
    look: &'static Look,
    words: Words,
    options: Words,
    /// Какой сад посажен и его текст.
    garden: String,
    text: String,
    /// Каких виджетов не видно и какие — поверх всего.
    hide: String,
    over_all: String,
    folder: String,
    /// Файл обоев; `None` — настройку ещё не читали.
    wall: Option<String>,
    inside: bool,
    facts: Facts,
    shelf: Shelf,
    sheets: Vec<Sheet>,
    edges: [i32; 4],
    popup: Option<Popup>,
    /// Место плиты и откуда она выросла.
    plate: Rect,
    from: Option<Rect>,
    /// «Пуск», из которого вызвали меню или вопрос: он виден под ними и, когда они уйдут, снова будет наверху. И где его плита.
    back: Option<(Popup, Option<Rect>)>,
    under: Rect,
    /// Над чем указатель: лист и точка на нём.
    over: Option<(u32, i32, i32)>,
    /// На чём нажали левую кнопку.
    held: Option<(Owner, Act)>,
    /// Что выбрано клавишами на плите.
    pick: Option<usize>,
    /// Последнее нажатие на значок: какой и когда.
    /// Нажатие было вторым из двойного щелчка.
    twice: bool,
    click: Option<usize>,
    /// Программа, которой нет на месте: о ней сейчас разговор. `true` — вынут её диск; вставят — запустим сами.
    lost: Option<(App, bool, String)>,
    /// Программа, о которой окно спрашивает: та ли она. Живёт, пока открыто это окно и проверка, начатая из него.
    doubted: Option<Wish>,
    /// Что запустить, если человек согласится потерять несохранённое на диске Evo. Живёт, пока открыт этот вопрос.
    unsaved: Option<Again>,
    /// Какую программу сейчас сверяют и показывают это человеку. Закрыл окно — ответ ему уже не нужен.
    verifying: Option<String>,
    /// Программы, которые сами показывают присланные им файлы (`SHELL_FILES`).
    readers: Vec<Reader>,
    pending_video: Option<(u32, String)>,
    /// О том, что нет папки для модулей форматов, уже спрашивали: второй раз за запуск не надоедаем.
    asked_folder: bool,
    /// Окно спросили о его пунктах меню, и ответа ещё нет.
    waiting: Option<Waiting>,
    /// Кому сказать, какой из его пунктов выбрали, и его окно.
    chooser: Option<Chooser>,
    /// Сколько меню и списков уже открывали окна: номер следующего.
    menus: u32,
    /// Где на экране стоит меню окна: номер окна и место.
    placed: Option<(u32, i32, i32)>,
    /// Окну только что сказали о выбранном пункте: до этого времени оно может ответить следующим меню, и то встанет на то же место.
    chain: Option<(u32, i32, i32, u64)>,
    /// Меню сейчас открывают поверх «Пуска»: пункт «Пуск» в таком меню лишний.
    in_start: bool,
    /// Показывать ли подсказки у кнопок (настройка `shell.hints`) и та, что сейчас ждёт своего времени или уже видна.
    hints: bool,
    hint: Option<Hint>,
    /// Что лежит на дисках; когда спросить снова.
    census: Census,
    recount: Option<u64>,
    /// Файл, для которого ищем программу: ждёт, пока узнаем, какие они есть.
    unopened: Option<String>,
    /// Игра Evo грузится: когда в последний раз смотрели, сколько осталось.
    launching: Option<u64>,
    dirty: bool,
    looked: u64,
    minute: u64,
    /// Когда на плитке «Сейчас играет» сменится секунда; `u64::MAX` — плитки не видно или время стоит. И лист с обложкой.
    second: u64,
    /// Лист не показался: когда попробовать снова.
    retry: u64,
    sticker: playing::Sticker,
    traffic: traffic::Traffic,
    guard: guard::Guard,
    /// Когда спросить о новой версии ОС и та, о которой пора сказать.
    daily: u64,
    offer: Option<String>,
    core: Core,
}
/// Первый раз — когда сеть, скорее всего, уже есть. Не вышло — через час.
const FIRST_CHECK: u64 = 60_000_000;
const HOUR: u64 = 3_600_000_000;

fn main() -> Result {
    let (port, air, time, view) = (Port::new()?, Port::new()?, Port::new()?, Port::new()?);
    let calls = Port::serve("shell")?;
    let settings = Settings::open()?;
    trial::undo(&settings); // «Оставить так?» осталось без ответа: Evo выключили, не увидев картинки
    let news = News::new(&settings, &["shell.", "screen.", "clock.", "explorer.system", "weather.place", "net.access."])?;
    let screen = Screen::open()?;
    // Свой порт: в порт окон и листов «служба ушла» приходит и тогда, когда закрылся один из них.
    screen.watch(&view)?;
    let (clock, wifi) = (Clock::open().ok(), Service::open("wifi").ok());
    let watch_clock = |clock: &Option<Clock>| clock.as_ref().map(|clock| clock.watch(&time));
    let watch_wifi = |wifi: &Option<Service>| wifi.as_ref().map(|wifi| wifi.watch(WIFI_WATCH, &[], &air));
    let _ = (watch_clock(&clock), watch_wifi(&wifi));
    DISKS.start(work::disks)?;
    AIR.start(work::air)?;
    WALL.start(wall::wall)?;
    HUNT.start(hunt::hunt)?;
    VERIFY.start(verify::verify)?;
    SPARE.start(spare::fetch)?;
    let mut shell = Shell {
        screen,
        interrupt: interrupt::Dialog::new()?,
        settings,
        clock,
        wifi,
        sides: Sides::default(),
        port,
        state: None,
        look: &DARK,
        words: Words::new(&LANGUAGES),
        options: Words::new(&OPTIONS),
        garden: String::new(),
        text: String::new(),
        hide: String::new(),
        over_all: String::new(),
        folder: String::new(),
        wall: None,
        inside: false,
        facts: Facts::default(),
        shelf: Shelf::default(),
        sheets: Vec::new(),
        edges: [0; 4],
        popup: None,
        plate: Rect::default(),
        from: None,
        back: None,
        under: Rect::default(),
        over: None,
        held: None,
        pick: None,
        twice: false,
        click: None,
        lost: None,
        doubted: None,
        unsaved: None,
        verifying: None,
        readers: Vec::new(),
        pending_video: None,
        asked_folder: false,
        waiting: None,
        placed: None,
        chain: None,
        in_start: false,
        hints: true,
        hint: None,
        census: Census::default(),
        recount: None,
        unopened: None,
        chooser: None,
        menus: 0,
        launching: None,
        dirty: true,
        looked: 0,
        minute: 0,
        second: u64::MAX,
        retry: u64::MAX,
        sticker: Default::default(),
        traffic: Default::default(),
        guard: Default::default(),
        daily: os::clock_us() + FIRST_CHECK,
        offer: None,
        core: Core::default(),
    };
    shell.choose();
    if shell.shelf.has_pins() {
        shell.rescan(); // кто в группах, которые стоят на панели
    }
    shell.air();
    shell.side();
    shell.raise();
    let mut buffer = vec![0; (PROGRAMS_PATH_SIZE as usize).max(12 * 1024)]; // список программы — до 64 строк
    loop {
        let mut wait = shell.interrupt.pause(shell.pause());
        // Всё, что уже пришло, — одним рисунком.
        for _ in 0..64 {
            let (from, message) = match os::receive_any(&mut buffer, wait) {
                Err(_) => break,
                Ok(got) => got,
            };
            wait = Duration::ZERO;
            if shell.interrupt.hears(&shell.screen, from, &message) {
                continue;
            }
            if news.hears(&shell.settings, from, &message) {
                shell.choose();
                shell.side();
                continue;
            }
            if shell.sides.hears(from, &message) {
                shell.side();
                continue;
            }
            if shell.traffic.hears(from, &message) {
                continue;
            }
            match message {
                Message::Event(event) if from == shell.port.id() || from == view.id() => {
                    if let Some(input) = Input::of(event) {
                        shell.input(input);
                    }
                }
                // Служба screen перезапустилась: ничего из нарисованного больше нет. Проще всего начать с начала и нам.
                Message::Gone(_) if from == view.id() => return Err(Error::RESTARTED),
                Message::Gone(_) if from == air.id() || from == time.id() => {
                    let _ = if from == air.id() { watch_wifi(&shell.wifi) } else { watch_clock(&shell.clock) };
                    shell.minute = 0;
                }
                Message::Event(_) if from == air.id() => shell.air(),
                Message::Event(_) if from == time.id() => shell.minute = 0,
                Message::Request(request, text) if from == calls.id() && request.code() == SHELL_MENU => shell.items(request, text),
                Message::Request(request, text) if from == calls.id() && request.code() == SHELL_HINT => shell.hinted(request, text),
                Message::Request(request, _) if from == calls.id() && request.code() == SHELL_TILE => shell.tile(request),
                // Программа показывает файлы, которые ей передаёт оболочка (так у «Просмотра» одно окно).
                Message::Request(mut request, _) if from == calls.id() && request.code() == SHELL_FILES => {
                    let _ = match request.take_sender() {
                        Some(sender) => {
                            shell.readers.retain(|reader| reader.client != request.client());
                            let mut reader = Reader { name: request.from().into(), process: request.process(), client: request.client(), sender, files: Vec::new(), late: false };
                            if reader.name == "video" && let Some((pid, path)) = shell.pending_video.take() && pid == reader.process {
                                reader.offer(&path);
                            }
                            shell.readers.push(reader);
                            request.reply(0, [0; 4], &[])
                        }
                        None => request.refuse(Error::BAD_VALUE),
                    };
                }
                Message::Request(request, _) if from == calls.id() && request.code() == SHELL_TAKE => {
                    let reader = shell.readers.iter_mut().find(|reader| reader.client == request.client());
                    let _ = match reader.filter(|reader| !reader.files.is_empty()).map(|reader| reader.files.remove(0)) {
                        Some(path) => request.reply(0, [0; 4], path.as_bytes()),
                        None => request.refuse(Error::NOT_FOUND),
                    };
                }
                Message::Request(request, path) if from == calls.id() && request.code() == SHELL_WALL => {
                    let path = core::str::from_utf8(path).ok().filter(|path| path.starts_with('/') && request.in_size() <= path.len());
                    let _ = match path {
                        _ if !request.has_right("files") => request.refuse(Error::DENIED),
                        None => request.refuse(Error::BAD_VALUE),
                        Some(path) => match shell.settings.set("shell.wallpaper", path) {
                            Ok(()) => request.reply(0, [0; 4], &[]),
                            Err(error) => request.refuse(error),
                        },
                    };
                }
                // Программа, показывавшая файлы, ушла: следующий файл запустит её заново. Играла музыку — её плитки больше нет.
                Message::Gone(client) if from == calls.id() => {
                    shell.readers.retain(|reader| reader.client != client);
                    shell.dirty |= shell.facts.playing.take_if(|playing| playing.client == client).is_some();
                }
                Message::Request(request, _) if from == calls.id() && request.code() == SHELL_SONG => shell.song(request),
                Message::Request(request, _) if from == calls.id() && request.code() == SHELL_COVER => shell.cover(request),
                Message::Request(request, kind) if from == calls.id() && request.code() == SHELL_FOLDER => {
                    let kind =
                        core::str::from_utf8(kind).ok().filter(|kind| (1..=16).contains(&kind.len()) && kind.bytes().all(|sign| sign.is_ascii_uppercase()));
                    let _ = match kind.map(|kind| shell.offer_folder(kind)) {
                        None => request.refuse(Error::BAD_VALUE),
                        Some(false) => request.refuse(Error::EXISTS),
                        Some(true) => request.reply(0, [0; 4], &[]),
                    };
                }
                Message::Request(request, name) if from == calls.id() && request.code() == SHELL_NEED => {
                    let _ = match core::str::from_utf8(name).map_err(|_| Error::BAD_VALUE).and_then(|name| shell.offer_spare(name)) {
                        Err(error) => request.refuse(error),
                        Ok(()) => request.reply(0, [0; 4], &[]),
                    };
                }
                Message::Request(request, path) if from == calls.id() => {
                    let path = core::str::from_utf8(path).ok().filter(|path| path.starts_with('/')).map(String::from);
                    let _ = match path {
                        _ if !matches!(request.code(), SHELL_OPEN | SHELL_ADD | SHELL_WITH | SHELL_CHECK) => request.refuse(Error::NO_OPERATION),
                        _ if !request.has_right("programs") => request.refuse(Error::DENIED),
                        None => request.refuse(Error::BAD_VALUE),
                        Some(path) if request.code() == SHELL_WITH => {
                            shell.open_with(path, 0, None);
                            request.reply(0, [0; 4], &[])
                        }
                        Some(path) if request.code() == SHELL_CHECK => {
                            shell.verify(path);
                            request.reply(0, [0; 4], &[])
                        }
                        Some(path) => {
                            DISKS.give(if request.code() == SHELL_ADD { Job::Look(path) } else { Job::Open(path, false) });
                            request.reply(0, [0; 4], &[])
                        }
                    };
                }
                _ => {}
            }
        }
        for done in DISKS.take().into_iter().chain(AIR.take()).chain(HUNT.take()).chain(VERIFY.take()).chain(SPARE.take()) {
            shell.done(done);
        }
        for done in WALL.take() {
            shell.papered(done);
        }
        match shell.interrupt.tick(&shell.screen) {
            Ok(Some(job)) => shell.resume(job),
            Ok(None) => {}
            Err(error) => shell.done(Done::Failed("error.start", format!("{error}"))),
        }
        shell.tick();
        shell.refresh();
    }
}

/// Строки меню или списка, как их прислала программа (`SHELL_MENU`). Правила здесь — для всех одни: опасный пункт отделён чертой, первой черты нет.
/// `usual` — значок пункта, у которого его нет.
fn rows_of<'a>(lines: impl Iterator<Item = &'a str>, usual: icons::Icon) -> Vec<Row> {
    let mut rows: Vec<Row> = Vec::new();
    for (number, line) in lines.take(64).enumerate() {
        let (marks, text) = line.split_once(' ').unwrap_or((line, ""));
        // После слов, через табуляцию, — клавиши пункта и вторая строка.
        let mut parts = text.split('\t');
        let (text, keys, note) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""), parts.next().unwrap_or(""));
        let name = marks.trim_start_matches(['-', '!', '=', '*']);
        let marks = &marks[..marks.len() - name.len()];
        let danger = marks.contains('!');
        let apart = marks.contains('-') || danger && !rows.last().is_none_or(|row| row.danger);
        rows.push(Row {
            apart: apart && number > 0,
            danger,
            head: marks.contains('='),
            now: marks.contains('*'),
            keys: keys.into(),
            note: note.into(),
            ..Row::new(icons::named(name).unwrap_or(usual), text, Act::Item(number as u32))
        });
    }
    rows
}

/// Диски, на которые можно писать; полки библиотеки — не диски.
fn homes() -> Vec<places::Item> {
    let volumes = Files::open().and_then(|files| files.volumes()).unwrap_or_default();
    let open = |disk: &places::Item| volumes.iter().any(|volume| disk.path[1..] == volume.name && !volume.read_only && !volume.shelf);
    places::disks(&volumes, true).into_iter().filter(open).collect()
}
impl Shell {
    // ---- Время и состояние ----

    /// Сколько можно спать: до следующей минуты, до следующего взгляда на диски, а пока идёт долгое дело — недолго.
    fn pause(&self) -> Duration {
        let hint_waits = self.hint.as_ref().is_some_and(|hint| !hint.shown); // подсказке скоро пора показаться
        if DISKS.busy() || AIR.busy() || WALL.busy() || HUNT.busy() || VERIFY.busy() || self.waiting.is_some() || hint_waits || self.recount.is_some() {
            return Duration::from_millis(30);
        }
        let now = os::clock_us();
        // Файл качают минутами: об отказе достаточно узнать через секунду.
        let spare = SPARE.busy().then_some(Duration::from_secs(1));
        let usual = Duration::from_micros((self.looked + 2_000_000).min(self.minute.max(now)).min(self.second).min(self.retry).saturating_sub(now).max(1000));
        [self.traffic.pause(), self.guard.pause(), spare].into_iter().flatten().fold(usual, Duration::min)
    }
    fn tick(&mut self) {
        self.follow();
        if core::mem::take(&mut self.shelf.failed) {
            self.trouble(vec![self.words.say("error.kept").into()]);
        }
        let now = os::clock_us();
        if self.recount.take_if(|at| now >= *at).is_some() && matches!(self.popup, Some(Popup::Start { .. })) {
            DISKS.give(Job::Census(false));
        }
        // Указатель простоял на кнопке больше полусекунды — пора показать подсказку.
        if let Some(hint) = self.hint.as_mut().filter(|hint| !hint.shown && now >= hint.since + 600_000) {
            hint.shown = true;
            self.dirty = true;
        }
        if now >= self.minute {
            let local = self.clock.as_ref().and_then(Clock::now);
            self.facts.now = local.map(|now| Date::of(now.seconds.saturating_add_signed(now.zone)));
            self.facts.clock = local.map(|now| now.seconds);
            // Времени ещё нет — спросим через секунду, иначе — когда сменится минута.
            let left = local.map_or(1_000_000, |now| u64::from(60 - now.seconds % 60) * 1_000_000 - u64::from(now.microseconds));
            self.minute = now + left.max(20_000);
            self.dirty = true;
        }
        self.dirty |= now >= self.second;
        if now >= self.retry {
            (self.retry, self.dirty) = (u64::MAX, true);
        }
        let news = self.traffic.blocks().is_some_and(|blocks| {
            self.guard.learn(blocks, &self.settings);
            true
        });
        let gone = self.guard.tick(self.above(Owner::Note));
        // Сообщение стоит над виджетом передачи: вырос он — сдвинулось и оно.
        if (self.traffic.tick() | news | gone) && !self.dirty {
            self.flow();
            self.note();
        }
        let arrow = self.traffic.arrow();
        self.dirty |= core::mem::replace(&mut self.facts.arrow, arrow) != arrow;
        // Окно плеера вернули или закрыли — раскрытой плитке показывать нечего.
        if matches!(self.popup, Some(Popup::Playing { .. })) && self.facts.song().is_none() {
            self.shut();
        }
        if let Some(silent) = self.waiting.take_if(|waiting| now >= waiting.until) {
            self.menu_at(silent.at.0, silent.at.1, silent.window); // окно молчит — обычное меню
        }
        if now >= self.looked + 2_000_000 {
            self.looked = now;
            if matches!(self.popup, Some(Popup::Networks(_))) {
                AIR.give(Job::Shares);
            }
            DISKS.give(Job::Desktop(self.folder.clone(), false));
            for reader in self.readers.iter_mut().filter(|reader| reader.late) {
                reader.late = reader.sender.post(SHELL_EV_FILE, [0; 4]) == Err(Error::FULL);
            }
            if self.core.ask {
                self.core.ask = false;
                AIR.give(Job::Core(UPDATE_TANG_SHOW));
            }
            if self.lost.as_ref().is_some_and(|(_, waits, _)| *waits) {
                self.rescan(); // не вставили ли диск, которого ждём
            }
            self.air();
            if self.traffic.alone() {
                self.traffic.meet();
            }
            if self.sides.alone() {
                self.side();
            }
        }
        if now >= self.daily {
            self.daily = now + HOUR;
            if self.settings.get("update.daily").map_or(true, |daily| daily != "no") {
                AIR.give(Job::Update);
            }
        }
        // О новой версии говорим, когда человек ничем не занят: ни окна впереди, ни плиты.
        if self.popup.is_none()
            && !self.facts.windows.iter().any(|window| window.front)
            && let Some(version) = self.offer.take()
        {
            self.keep("update.told", Some(&version));
            let lines = vec![format!("{} {version}.", self.words.say("update.text"))];
            let buttons = vec![("update.show", Act::Option("update")), ("no", Act::Close)];
            self.open(Popup::Message { icon: &icons::UPDATE, title: self.words.say("update.title").into(), lines, buttons, ready: false }, None);
        }
        self.about_core();
    }
    /// Ядро в Tang: чем кончилась запись — говорим сразу, как вернулся экран; предлагаем новое, когда человек ничем не занят.
    fn about_core(&mut self) {
        if self.state.is_none() || self.popup.is_some() {
            return;
        }
        let idle = !self.facts.windows.iter().any(|window| window.front);
        let (icon, title, lines, buttons): (_, _, &[&str], _) = if let Some(good) = self.core.told.take() {
            let (icon, title, line) = if good { (&icons::UPDATE, "core.done", "core.done?") } else { (&icons::WARNING, "core.failed", "core.failed?") };
            (icon, title, &[line], vec![("ok", Act::Close)])
        } else if idle && core::mem::take(&mut self.core.other) {
            (&icons::UPDATE, "core.title", &["core.text", "core.dark", "core.later"], vec![("yes", Act::Core(true)), ("no", Act::Core(false))])
        } else {
            return;
        };
        let ready = buttons.len() == 1; // под клавишей Enter — только «Понятно»
        let lines = lines.iter().map(|line| self.words.say(line).into()).collect();
        self.open(Popup::Message { icon, title: self.words.say(title).into(), lines, buttons, ready }, None);
    }
    fn air(&mut self) {
        let Some(wifi) = &self.wifi else { return };
        let mut name = [0; WIFI_NAME_SIZE as usize];
        let Ok(answer) = wifi.call(os::Call::new(WIFI_STATE).receive(&mut name).timeout(Duration::from_secs(1))) else { return };
        let end = name.iter().position(|&byte| byte == 0).unwrap_or(name.len());
        let fresh = Wifi { state: answer.ret[0], signal: answer.ret[2] as i32, name: String::from_utf8_lossy(&name[..end]).into_owned() };
        self.dirty |= fresh != self.facts.wifi;
        self.facts.wifi = fresh;
    }
    /// Язык ввода, звук, Bluetooth.
    fn side(&mut self) {
        let fresh = self.sides.look();
        self.dirty |= fresh != self.facts.side;
        self.facts.side = fresh;
        // Место для погоды: пока прогноза нет, виджет берёт имя из настройки.
        let place = self.value("weather.place", "");
        self.dirty |= place != self.facts.place;
        self.facts.place = place;
    }
    /// Громче или тише. Прибавили — значит, хотят услышать.
    fn volume(&mut self, value: i32) {
        let Some(sound) = &mut self.facts.side.sound else { return };
        let value = value.clamp(0, 100);
        let louder = sound.muted && value > sound.volume;
        if (value != sound.volume || louder) && self.sides.volume(Some(value), louder.then_some(false)) {
            (sound.volume, sound.muted) = (value, sound.muted && !louder);
            self.dirty = true;
        }
    }
    fn turn(&mut self, step: i32) {
        if let Some(sound) = &self.facts.side.sound {
            self.volume(sound.volume + 5 * step);
        }
    }
    /// Сменилась ли тема.
    fn repaint(&mut self) {
        let look = self.screen.look();
        if !core::ptr::eq(look, self.look) {
            self.look = look;
            self.dirty = true;
            self.paper(false, false);
        }
    }
    /// Настройка; нет её или она пуста — `otherwise`.
    fn value(&self, key: &str, otherwise: &str) -> String {
        self.settings.get(key).ok().filter(|value| !value.is_empty()).unwrap_or_else(|| otherwise.into())
    }
    /// Прочитать настройки.
    fn choose(&mut self) {
        self.look = self.screen.look();
        let chosen = self.words.choose(&self.settings);
        self.options.choose(&self.settings);
        let (garden, folder) = (self.value("shell.garden", "windows"), self.value("shell.folder", "/"));
        if garden != self.garden {
            self.plant(&garden);
            self.garden = garden;
        }
        let lists = (self.value("shell.hide", ""), self.value("shell.over", ""));
        if lists != (self.hide.clone(), self.over_all.clone()) {
            (self.hide, self.over_all) = lists;
            self.drop_sheets(false); // номера растений и этажи теперь другие
        }
        self.facts.twelve = self.value("clock.hours", "24") == "12";
        self.facts.first = match self.value("clock.week", "monday").as_str() {
            "sunday" => 6,
            "saturday" => 5,
            _ => 0,
        };
        self.inside = self.value("shell.wallpaper.fit", "fill") == "inside";
        self.hints = self.value("shell.hints", "yes") != "no";
        if !self.hints {
            self.hover(0, None, (0, 0));
        }
        let system = self.value("explorer.system", "no") == "yes";
        if work::SYSTEM.swap(system, Ordering::AcqRel) != system || folder != self.folder {
            self.folder = folder;
            self.facts.icons.clear();
            self.facts.chosen = None;
            DISKS.give(Job::Desktop(self.folder.clone(), true));
        }
        self.guard.settle(&self.settings);
        self.shelf.load(&self.settings);
        self.facts.groups = self.shelf.pins();
        let wall = self.settings.get("shell.wallpaper").unwrap_or_default();
        let loud = self.wall.as_ref().is_some_and(|before| *before != wall);
        self.wall = Some(wall);
        self.paper(loud, loud);
        if !chosen {
            self.open(Popup::Language, None);
        } else if matches!(self.popup, Some(Popup::Language)) {
            self.shut();
        }
        self.dirty = true;
    }
    /// Посадить другой сад.
    fn plant(&mut self, name: &str) {
        let ready = GARDENS.iter().find(|(ready, _)| *ready == name).map(|(_, text)| String::from(*text));
        let own = || Files::open().and_then(|files| files.read_most(name, 64 * 1024)).ok().and_then(|bytes| String::from_utf8(bytes).ok());
        let text = ready.or_else(own).unwrap_or_else(|| {
            os::warn!("cannot read the desktop layout {name}: using the usual one");
            GARDENS[0].1.into()
        });
        Garden::read(&text, "", "", |line| os::warn!("desktop layout: not a widget: {line}"));
        self.text = text;
        self.drop_sheets(false);
    }

    // ---- Экран ----

    /// Экран появился, пропал или поднят заново.
    fn raise(&mut self) {
        let state = self.screen.state().ok().filter(|state| state.ready);
        if state == self.state {
            return;
        }
        self.interrupt.cancel(&self.screen);
        self.state = state;
        self.sheets.clear(); // прежних листов уже нет
        self.sticker.lost();
        self.edges = [-1; 4]; // таких не бывает: назовём и нулевые
        self.over = None;
        self.held = None;
        if state.is_some() {
            self.core.ask = true; // экран подняли — ядро в Tang могло смениться
            if let Err(error) = self.screen.shell(&self.port) {
                os::error!("cannot become the shell: {error}");
                self.state = None;
            }
            self.facts.windows = self.screen.windows();
            self.paper(false, false);
        }
        self.dirty = true;
    }
    /// Обои — такие, как в настройках. `again` — попробовать прочитать файл ещё раз, `loud` — о неудаче сказать.
    fn paper(&self, again: bool, loud: bool) {
        let (Some(state), Some(path)) = (self.state, &self.wall) else { return };
        WALL.give(wall::Job {
            path: path.clone(),
            size: (state.width, state.height),
            inside: self.inside,
            under: self.look.bg,
            raised: state.raised,
            again,
            loud,
        });
    }
    fn papered(&mut self, done: wall::Done) {
        self.dirty |= self.facts.wall != done.here;
        self.facts.wall = done.here;
        if let Some((error, path, loud)) = done.trouble {
            os::warn!("cannot read the wallpaper {path}: {error}");
            // Картинку открыть нечем: модулей форматов нет вовсе, потому что для них нет папки. Об этом спрашиваем один раз.
            if error == Error::ABSENT && !self.asked_folder {
                self.asked_folder = true;
                self.offer_folder("FORMATS");
            } else if loud {
                let lines = vec![self.words.say("error.picture").into(), path.rsplit('/').next().unwrap_or("").into()];
                self.trouble(lines);
            }
        }
    }
    fn drop_sheets(&mut self, popup: bool) {
        let screen = &self.screen;
        self.sheets.retain(|sheet| {
            let go = (sheet.owner == Owner::Popup) == popup;
            if go {
                let _ = screen.close(sheet.number);
            }
            !go
        });
        self.over = None;
        self.dirty = true;
    }
    fn hot(&self, owner: Owner) -> Option<usize> {
        let sheet = self.sheets.iter().find(|sheet| sheet.owner == owner)?;
        let (number, x, y) = self.over?;
        if number != sheet.number {
            return None;
        }
        sheet.zones.iter().rposition(|zone| zone.at.has(x, y))
    }

    /// Привести экран в согласие со всем, что изменилось.
    fn refresh(&mut self) {
        let Some(state) = self.state.filter(|_| self.dirty) else { return };
        self.dirty = false;
        let text = core::mem::take(&mut self.text);
        let garden = Garden::read(&text, &self.hide, &self.over_all, |_| ());
        let plan = garden.arrange(state.width, state.height, &|plant| widgets::size(&self.screen, &self.words, &garden.0[plant], &self.facts));
        if plan.edges != self.edges && self.screen.edges(plan.edges).is_ok() {
            self.edges = plan.edges;
        }
        let busy: Vec<Rect> =
            (0..garden.0.len()).filter(|&plant| garden.0[plant].kind != Kind::Folder).map(|plant| plan.at[plant]).filter(|at| at.w > 0 && at.h > 0).collect();
        // Подсказки выключены — длинное имя единственного выделенного значка показываем целиком (решение пользователя
        // 27.12.2026). С подсказками оно и так видно, если задержать на значке указатель.
        self.facts.weather_open = matches!(self.popup, Some(Popup::Weather));
        self.facts.playing_open = matches!(self.popup, Some(Popup::Playing { .. }));
        self.facts.held = self.held.as_ref().map(|(_, act)| act.clone());
        let mut tile = None; // где плитка «Сейчас играет»: чей это лист, этаж и угол — на неё ляжет обложка
        let long = |number: &usize| self.facts.icons.get(*number).and_then(|item| widgets::long_name(&self.screen, &self.words, item));
        let wide = self.facts.chosen.filter(|_| !self.hints).and_then(|number| long(&number).map(|name| (number, name)));
        self.facts.wide = wide.as_ref().map(|(number, _)| *number);
        let mut wide_at = None; // где стоит этот значок и на каком этаже
        let mut alive = Vec::new();
        for (number, plant) in garden.0.iter().enumerate() {
            let at = plan.at[number];
            match plant.kind {
                Kind::Stretch | Kind::Gap => {}
                Kind::Folder => {
                    let cells = widgets::cells(at, plant.get("side") == "right", &busy, self.facts.icons.len());
                    let mut from = 0;
                    while from < cells.len() {
                        let x = cells[from].x;
                        let column: Vec<(usize, Rect)> = cells.iter().copied().enumerate().skip(from).take_while(|(_, cell)| cell.x == x).collect();
                        from += column.len();
                        if let Some((_, cell)) = column.iter().find(|(icon, _)| Some(*icon) == self.facts.wide) {
                            wide_at = Some((*cell, plant.floor));
                        }
                        let owner = Owner::Icons(number, x);
                        let sheet = Rect::new(x, at.y, column[0].1.w, at.h);
                        let mut canvas = Canvas::new(&self.screen, self.look, &self.words, self.hot(owner));
                        widgets::draw_icons(&mut canvas, &self.facts, &column, (sheet.x, sheet.y));
                        let (steps, zones) = (canvas.steps, canvas.zones);
                        alive.push(owner);
                        self.show(owner, plant.floor, sheet, steps, zones);
                    }
                }
                _ if at.w <= 0 || at.h <= 0 => {}
                _ => {
                    let owner = Owner::Plant(number);
                    let mut canvas = Canvas::new(&self.screen, self.look, &self.words, self.hot(owner));
                    widgets::draw(&mut canvas, plant, &self.facts, at);
                    let (steps, zones) = (canvas.steps, canvas.zones);
                    alive.push(owner);
                    self.show(owner, plant.floor, at, steps, zones);
                    if plant.kind == Kind::Playing && widgets::big(plant) {
                        tile = Some((owner, plant.floor, (at.x, at.y)));
                    }
                }
            }
        }
        self.text = text;
        if let Some(popup) = self.popup.take() {
            let extra = |from| Extra { shelf: &self.shelf, census: &self.census, options: &self.options, from, size: (state.width, state.height) };
            let mut canvas = Canvas::new(&self.screen, self.look, &self.words, self.pick);
            // Плита, которая лежит ниже, только видна: нажать на неё нельзя.
            if let Some((low, from)) = &self.back {
                let mut under = Canvas::new(&self.screen, self.look, &self.words, None);
                self.under = low.draw(&mut under, &self.facts, &extra(*from));
                canvas.steps = under.steps;
            }
            self.plate = popup.draw(&mut canvas, &self.facts, &extra(self.from));
            let (steps, zones, floor) = (canvas.steps, canvas.zones, popup.floor());
            if matches!(popup, Popup::Playing { .. }) {
                tile = Some((Owner::Popup, floor, (self.plate.x, self.plate.y)));
            }
            self.popup = Some(popup);
            alive.push(Owner::Popup);
            self.show(Owner::Popup, floor, Rect::new(0, 0, state.width, state.height), steps, zones);
        }
        if let (Some((_, name)), Some((cell, floor))) = (&wide, wide_at) {
            let mut canvas = Canvas::new(&self.screen, self.look, &self.words, None);
            let place = popup::wide_name(&mut canvas, name, cell, (state.width, state.height));
            let (steps, zones) = (canvas.steps, canvas.zones);
            alive.push(Owner::Name);
            self.show(Owner::Name, floor + 1, place, steps, zones);
        }
        // Подсказка у кнопки — свой маленький лист поверх всего остального.
        if let Some((text, keys, at)) = self.hint.as_ref().filter(|hint| hint.shown).map(|hint| (hint.text.clone(), hint.keys.clone(), hint.at)) {
            let mut canvas = Canvas::new(&self.screen, self.look, &self.words, None);
            let place = popup::hint(&mut canvas, &text, &keys, at, (state.width, state.height));
            let (steps, zones) = (canvas.steps, canvas.zones);
            alive.push(Owner::Hint);
            self.show(Owner::Hint, SCREEN_FLOOR_ASK as i32 + 100, place, steps, zones);
        }
        alive.extend([Owner::Flow, Owner::Shade, Owner::Note, Owner::NoteShade]);
        self.flow();
        self.note();
        let screen = &self.screen;
        self.sheets.retain(|sheet| {
            let stays = alive.contains(&sheet.owner);
            if !stays {
                let _ = screen.close(sheet.number);
            }
            stays
        });
        let under = tile.and_then(|(owner, floor, corner)| Some((self.sheets.iter().find(|sheet| sheet.owner == owner)?.number, floor, corner)));
        self.sticker.follow(&self.screen, self.look, self.facts.song(), under);
        let next = under.and_then(|_| self.facts.song()?.next_second());
        self.second = next.map_or(u64::MAX, |left| os::clock_us() + left);
    }
    /// Стоит ли указатель на листе этого хозяина.
    fn above(&self, owner: Owner) -> bool {
        self.sheets.iter().any(|sheet| sheet.owner == owner && self.over.is_some_and(|(number, ..)| number == sheet.number))
    }
    /// Плашки справа внизу стоят в этом углу: у панели, а если программа во весь экран закрыла и её, — у самого края.
    fn corner(&self, state: &State) -> (i32, i32) {
        let full = self.facts.windows.iter().rev().find(|window| !window.hidden).is_some_and(|window| window.at == (0, 0));
        let [_, _, right, bottom] = if full { [0; 4] } else { self.edges.map(|edge| edge.max(0)) };
        (state.width - right, state.height - bottom)
    }
    /// Убрать листы плашки.
    fn close(&mut self, plate: Owner, shade: Owner) {
        let screen = &self.screen;
        self.sheets.retain(|sheet| {
            let ours = sheet.owner == plate || sheet.owner == shade;
            if ours {
                let _ = screen.close(sheet.number);
            }
            !ours
        });
    }
    /// Тень плашки. На панель она не ложится: плашка заметно выше обоев. `corner` — угол, у которого плашка стоит.
    fn shade(&mut self, owner: Owner, floor: i32, at: Rect, corner: (i32, i32)) {
        let mut canvas = Canvas::new(&self.screen, self.look, &self.words, None);
        traffic::Traffic::shade(&mut canvas, (at.w, at.h));
        let (steps, by) = (canvas.steps, traffic::SHADE);
        let low = (at.bottom() + by + 8).min(corner.1);
        self.show(owner, floor, Rect::new(at.x - by, at.y - by, (corner.0 - at.x + by).min(at.w + 2 * by), low - at.y + by), steps, Vec::new());
    }
    /// Виджет передачи по сети: выше программ во весь экран, но ниже меню и вопросов. Рисуется и без остального стола.
    fn flow(&mut self) {
        let Some(state) = self.state else { return };
        if !self.traffic.shown() {
            return self.close(Owner::Flow, Owner::Shade);
        }
        let corner = self.corner(&state);
        let at = self.traffic.place(corner.0, corner.1);
        self.shade(Owner::Shade, FLOW, at, corner);
        let mut canvas = Canvas::new(&self.screen, self.look, &self.words, self.hot(Owner::Flow));
        self.traffic.draw(&mut canvas, (at.w, at.h), &|client| self.called(client));
        let (steps, zones) = (canvas.steps, canvas.zones);
        self.show(Owner::Flow, FLOW + 1, at, steps, zones);
    }
    /// Сообщение «программу не пустили в сеть»: над виджетом передачи, если он есть. Ничего у человека не отнимает — ни окна, ни клавиш.
    fn note(&mut self) {
        let Some(state) = self.state else { return };
        let Some(client) = self.guard.client() else { return self.close(Owner::Note, Owner::NoteShade) };
        let icon = self.shelf.called(client).map_or_else(|| options::service_icon(client), App::icon);
        let name = self.called(client);
        let corner = self.corner(&state);
        let at = guard::Guard::place(corner.0, if self.traffic.shown() { self.traffic.place(corner.0, corner.1).y } else { corner.1 });
        // Тень — под обеими плашками: на соседнюю она не ложится.
        self.shade(Owner::NoteShade, FLOW - 1, at, corner);
        let mut canvas = Canvas::new(&self.screen, self.look, &self.words, self.hot(Owner::Note));
        self.guard.draw(&mut canvas, icon, &name);
        let (steps, zones) = (canvas.steps, canvas.zones);
        self.show(Owner::Note, FLOW + 2, at, steps, zones);
    }
    /// Как человек зовёт программу или службу с этим именем модуля.
    fn called(&self, client: &str) -> String {
        match client {
            "smb" | "ftp" => client.to_uppercase(),
            "update" => self.words.say("flow.update").into(),
            _ => match self.shelf.called(client) {
                Some(app) => app.title(&self.words),
                None => self.options.maybe(&format!("service.{client}")).unwrap_or(client).into(),
            },
        }
    }
    /// Нарисовать лист, если он изменился; нет его — завести.
    fn show(&mut self, owner: Owner, floor: i32, at: Rect, steps: Steps, zones: Vec<Zone>) {
        let light = self.popup.as_ref().is_some_and(Popup::light);
        let place = match self.sheets.iter().position(|sheet| sheet.owner == owner) {
            Some(place) => {
                // На том же листе открылась другая плита: вопрос вместо меню.
                let sheet = &mut self.sheets[place];
                if owner == Owner::Popup && core::mem::replace(&mut sheet.light, light) != light {
                    let _ = self.screen.keys(sheet.number, light);
                }
                place
            }
            None => {
                let new = if owner == Owner::Shade { self.screen.veil(floor, at) } else { self.screen.sheet(floor, at, &self.port) };
                let Ok(number) = new else { return self.raise_later() };
                if owner == Owner::Popup {
                    // Клавиши — раньше, чем лист станет виден: иначе нажатое сразу ушло бы прежнему окну.
                    let _ = self.screen.keys(number, light);
                }
                self.sheets.push(Sheet { number, owner, at, steps: Steps::new(), zones: Vec::new(), hand: false, light });
                self.sheets.len() - 1
            }
        };
        let sheet = &mut self.sheets[place];
        if sheet.at != at || sheet.steps != steps {
            if self.screen.show(sheet.number, at, &steps).is_err() {
                // На экране остался прежний рисунок — значит, и нажимать можно только то, что на нём есть.
                self.retry = os::clock_us() + 500_000;
                return;
            }
            sheet.at = at;
            sheet.steps = steps;
        }
        sheet.zones = zones;
        // Рука — там, где можно нажать.
        let hand = self.over.is_some_and(|(number, x, y)| number == sheet.number && sheet.zones.iter().any(|zone| zone.at.has(x, y)));
        if hand != sheet.hand && self.screen.pointer(sheet.number, if hand { SCREEN_HAND } else { SCREEN_ARROW }).is_ok() {
            sheet.hand = hand;
        }
    }
    /// Экран пропал посреди рисования: о новом скажет `SCREEN_CHANGED`.
    fn raise_later(&mut self) {
        self.dirty = true;
        self.raise();
    }

    // ---- Мышь и клавиши ----

    fn input(&mut self, input: Input) {
        match input {
            Input::Changed => {
                self.raise();
                self.repaint();
            }
            Input::Windows => {
                self.facts.windows = self.screen.windows();
                self.dirty = true;
                // Программа, которую закрыли клавишами, убрать свою подсказку уже не может: указатель стоял, где стоял, и без нас она
                // осталась бы лежать поверх чужого окна.
                let seen = |number: u32| self.facts.windows.iter().any(|window| window.number == number && !window.hidden);
                if self.hint.as_ref().is_some_and(|hint| hint.window != 0 && !seen(hint.window)) {
                    self.hover(0, None, (0, 0));
                }
                self.paper(false, false); // окно закрылось — обоям могло хватить места
            }
            Input::Start => self.act(Act::Start, None),
            Input::Menu { at, window, asked: true, by_key } => self.waiting = Some(Waiting { at, window, by_key, until: os::clock_us() + ANSWER }),
            Input::Menu { at, window, .. } => self.menu_at(at.0, at.1, window),
            Input::Left(number) => {
                self.hover(0, None, (0, 0));
                if self.over.is_some_and(|(over, ..)| over == number) {
                    self.over = None;
                    self.dirty = true;
                }
            }
            Input::Mouse(mouse) => self.mouse(mouse),
            // Крестик окна рисует служба экрана, а подсказку к нему — мы.
            Input::Hint(x, y, window, what) => {
                let close = (what == SCREEN_HINT_CLOSE).then(|| (String::from(self.words.say("menu.close")), String::from("Alt+F4")));
                self.hover(window, close, (x, y));
            }
            Input::Key(key) if key.down => self.key(key),
            Input::Language => self.dirty = true, // поле ввода пишет язык справа
            _ => {}
        }
    }
    fn mouse(&mut self, mouse: Mouse) {
        let Some(sheet) = self.sheets.iter().find(|sheet| sheet.number == mouse.number) else { return };
        let owner = sheet.owner;
        let place = sheet.zones.iter().rposition(|zone| zone.at.has(mouse.x, mouse.y));
        let act = place.map(|place| sheet.zones[place].act.clone());
        let global = (sheet.at.x + mouse.x, sheet.at.y + mouse.y);
        let before = self.hot(owner);
        // Крестик виджета передачи виден, только пока указатель на виджете.
        self.dirty |= owner == Owner::Flow && self.over.is_none_or(|(number, ..)| number != mouse.number);
        self.over = Some((mouse.number, mouse.x, mouse.y));
        // Подсказка: указатель стоит на кнопке — назвать её; нажали кнопку мыши или ушли — убрать.
        let pressed = mouse.pressed(1) || mouse.pressed(2) || mouse.released(1) || mouse.released(2);
        let hint = act.as_ref().filter(|_| !pressed).and_then(|act| self.hint_of(act, owner));
        self.hover(0, hint, global);
        if matches!(owner, Owner::Hint | Owner::Name) {
            return;
        }
        if self.song_mouse(&mouse, owner, act.as_ref()) {
            return;
        }
        if owner == Owner::Popup {
            // На плитке «Сейчас играет» выбранное клавишами показывает своя рамка, а подсвечено только то, над чем указатель.
            let leaves = matches!(self.popup, Some(Popup::Playing { .. }));
            if (place.is_some() || leaves) && place != self.pick {
                self.pick = place;
                self.dirty = true;
            }
            if mouse.wheel != 0 {
                self.scroll(-mouse.wheel);
            }
            // Мимо плиты: закрыть. Первый запуск ждёт ответа.
            if (mouse.pressed(1) || mouse.pressed(2)) && !self.plate.has(mouse.x, mouse.y) && !matches!(self.popup, Some(Popup::Language | Popup::Loading(_))) {
                return if self.back.is_some() && self.under.has(mouse.x, mouse.y) { self.leave() } else { self.shut() };
            }
        } else if before != place || self.sheets.iter().any(|sheet| sheet.owner == owner && sheet.hand != place.is_some()) {
            self.dirty = true;
        }
        if mouse.wheel != 0 && owner != Owner::Popup && act == Some(Act::Sound) {
            self.turn(mouse.wheel);
        }
        // Ползунок ведут, не отпуская кнопку: он идёт сразу за указателем.
        if let Some(Act::Volume(value)) = act
            && (mouse.pressed(1) || matches!(self.held, Some((Owner::Popup, Act::Volume(before))) if before != value))
        {
            self.held = Some((owner, Act::Volume(value)));
            return self.volume(value);
        }
        if mouse.pressed(1) {
            self.twice = mouse.twice;
            self.held = act.clone().map(|act| (owner, act));
            if owner != Owner::Popup && self.facts.chosen.is_some() && !matches!(act, Some(Act::Icon(_))) {
                self.facts.chosen = None;
                self.dirty = true;
            }
        }
        if mouse.released(1) {
            let held = self.held.take();
            if let Some(act) = act.clone().filter(|act| held == Some((owner, act.clone()))) {
                // Плита вырастет из того места виджета, на которое нажали.
                let spot = |sheet: &Sheet| place.map(|place| sheet.zones[place].at.moved(sheet.at.x, sheet.at.y));
                let from = self.sheets.iter().find(|sheet| sheet.owner == owner && owner != Owner::Popup).and_then(spot);
                match act {
                    Act::Icon(number) => self.icon(number),
                    act => self.act(act, from),
                }
            }
        }
        if mouse.released(2)
            && (owner != Owner::Popup || matches!(self.popup, Some(Popup::Start { .. } | Popup::Playing { .. })) && self.plate.has(mouse.x, mouse.y))
        {
            // Между кнопками плитки — тоже плитка: меню то же самое.
            let act = act.or_else(|| self.on_song(owner).then_some(Act::Playing));
            self.context(global, act, owner);
        }
    }
    // ---- Сейчас играет ----

    /// Программа рассказала, что играет.
    fn song(&mut self, mut request: Request) {
        let mut song = shell_song::default();
        let whole = request.fetch(0, os::bytes_of_mut(core::slice::from_mut(&mut song))) == Ok(size_of::<shell_song>());
        let (window, client, sender) = (request.arg()[0], request.client(), request.take_sender());
        if !whole || song.volume > 100 {
            let _ = request.refuse(Error::BAD_VALUE);
            return;
        }
        let answer = match &mut self.facts.playing {
            Some(playing) if playing.client == client => {
                if playing.renew(window, sender, song) {
                    self.facts.seek = None; // тащили ручку прежней песни: у новой это место ничего не значит
                }
                Ok(())
            }
            // Одной программе рассказать нечего, а играет другая: её плитка остаётся.
            Some(_) if u32::from(song.state) == SHELL_SONG_NONE => Ok(()),
            _ => match sender {
                Some(sender) => {
                    self.facts.playing = Some(Playing::new(window, client, sender, song));
                    Ok(())
                }
                None => Err(Error::BAD_VALUE),
            },
        };
        self.dirty = true;
        let _ = match answer {
            Ok(()) => request.reply(0, [0; 4], &[]),
            Err(error) => request.refuse(error),
        };
    }
    fn cover(&mut self, request: Request) {
        let client = request.client();
        let done = match &mut self.facts.playing {
            Some(playing) if playing.client == client => playing::pixels(&request).map(|pixels| playing.set_cover(pixels)),
            _ => Err(Error::NOT_FOUND),
        };
        self.dirty = true;
        let _ = match done {
            Ok(()) => request.reply(0, [0; 4], &[]),
            Err(error) => request.refuse(error),
        };
    }
    /// Этот лист — плитка или клетка «Сейчас играет».
    fn on_song(&self, owner: Owner) -> bool {
        match owner {
            Owner::Popup => matches!(self.popup, Some(Popup::Playing { .. })),
            _ => self.sheets.iter().any(|sheet| sheet.owner == owner && sheet.zones.iter().any(|zone| matches!(zone.act, Act::Playing | Act::Track(_)))),
        }
    }
    /// Колесо над плиткой крутит громкость программы, ручку времени тащат. `true` — с этим движением мыши больше делать нечего.
    fn song_mouse(&mut self, mouse: &Mouse, owner: Owner, act: Option<&Act>) -> bool {
        if !self.on_song(owner) {
            return false;
        }
        let Some(playing) = self.facts.playing.as_mut() else { return false };
        if mouse.wheel != 0 && (owner != Owner::Popup || self.plate.has(mouse.x, mouse.y)) {
            playing.louder(playing::LOUDER * mouse.wheel);
        }
        self.dirty |= mouse.changed & 1 != 0; // нажатая кнопка выглядит иначе
        const RAIL: Act = Act::Track(Track::Rail);
        let starts = mouse.pressed(1) && act == Some(&RAIL);
        if starts {
            self.held = Some((owner, RAIL));
        } else if self.held.as_ref() != Some(&(owner, RAIL)) {
            return false;
        }
        // Тащат: полоса — в той же зоне, даже если указатель уже ушёл в сторону. Захват сняли (Esc, другая песня) — ждём отпускания.
        let zone = self.sheets.iter().find(|sheet| sheet.owner == owner).and_then(|sheet| sheet.zones.iter().find(|zone| zone.act == RAIL)).map(|zone| zone.at);
        if let Some(zone) = zone.filter(|_| starts || self.facts.seek.is_some()) {
            self.facts.seek = Some((mouse.x - zone.x - (zone.w - playing::TRAVEL) / 2).clamp(0, playing::TRAVEL));
        }
        if mouse.released(1) {
            self.held = None;
            if let Some(place) = self.facts.seek.take() {
                playing.seek(playing.time_at(place));
            }
        }
        self.dirty = true;
        true
    }
    /// Нажали кнопку плитки.
    fn song_do(&mut self, track: Track) {
        let Some(playing) = self.facts.playing.as_mut() else { return };
        match track {
            Track::Window => {
                let _ = self.screen.raise(playing.window);
            }
            Track::Rail => {}
            Track::Prev | Track::Next => playing.skip(track == Track::Prev),
            Track::Main => playing.toggle(),
        }
        self.dirty = true;
    }
    /// Клавиши раскрытой плитки.
    fn song_key(&mut self, key: Key) {
        let places = self.facts.song().map(Playing::places).unwrap_or_default();
        let (Some(Popup::Playing { focus }), Some(playing)) = (&mut self.popup, self.facts.playing.as_mut()) else { return };
        self.dirty = true;
        // Выбранного места больше нет — рамка на главной кнопке, а пока недоступна и она, — на возврате к окну.
        let usual = if places.contains(&Track::Main) { Track::Main } else { Track::Window };
        let now = focus.filter(|track| places.contains(track));
        match key.code {
            INPUT_KEY_ESC if self.facts.seek.take().is_some() => {}
            INPUT_KEY_ESC => self.leave(),
            INPUT_KEY_TAB => {
                let at = now.and_then(|now| places.iter().position(|place| *place == now));
                let step = if key.shift { places.len() - 1 } else { 1 };
                *focus = at.map_or(Some(usual), |at| Some(places[(at + step) % places.len()]));
            }
            INPUT_KEY_LEFT | INPUT_KEY_RIGHT => {
                let at = playing.at();
                playing.seek(if key.code == INPUT_KEY_LEFT { at.saturating_sub(playing::LEAP) } else { at.saturating_add(playing::LEAP) });
            }
            INPUT_KEY_UP => playing.louder(playing::LOUDER),
            INPUT_KEY_DOWN => playing.louder(-playing::LOUDER),
            // Клавишу ещё держат с прошлого раза: на одно нажатие — одно дело.
            _ if key.again => {}
            INPUT_KEY_ENTER | INPUT_KEY_PAD_ENTER => {
                let track = now.unwrap_or(usual);
                self.act(Act::Track(track), None);
            }
            INPUT_KEY_SPACE => playing.toggle(),
            INPUT_KEY_PAGE_UP | INPUT_KEY_PAGE_DOWN => playing.skip(key.code == INPUT_KEY_PAGE_UP),
            INPUT_KEY_MENU => self.context((self.plate.x + self.plate.w / 2, self.plate.y + self.plate.h / 2), Some(Act::Playing), Owner::Popup),
            _ => {}
        }
    }
    // ---- Подсказки у кнопок ----

    /// Указатель встал на кнопку (`what` — её слова и клавиши) или ушёл с неё (`None`). Та же кнопка, что и была, — ничего не
    /// меняется, и время стояния не начинается заново. Подсказки выключены в настройках — их нет вовсе.
    fn hover(&mut self, window: u32, what: Option<(String, String)>, at: (i32, i32)) {
        let what = what.filter(|_| self.hints);
        let same = match (&self.hint, &what) {
            (Some(hint), Some((text, keys))) => hint.window == window && hint.text == *text && hint.keys == *keys,
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.dirty |= self.hint.as_ref().is_some_and(|hint| hint.shown);
            self.hint = what.map(|(text, keys)| Hint { window, text, keys, at, since: os::clock_us(), shown: false });
        }
    }
    /// Что написать у этого места: слова и клавиши. `None` — подсказка не нужна: у кнопки и так есть слова.
    fn hint_of(&self, act: &Act, owner: Owner) -> Option<(String, String)> {
        let say = |key| String::from(self.words.say(key));
        let side = &self.facts.side;
        let lock = |on: bool| self.words.say(if on { "lock.on" } else { "lock.off" });
        // На плитах («Пуск», меню, анкеты) у всего есть слова; без слов там только «глаз» у пароля.
        if let (Owner::Popup, Act::Play(path), Some(Popup::Start { .. })) = (owner, act, &self.popup) {
            let size = self.state.map_or((0, 0), |state| (state.width, state.height));
            let extra = Extra { shelf: &self.shelf, census: &self.census, options: &self.options, from: None, size };
            return start::about(&self.words, &extra, path).map(|text| (text, String::new()));
        }
        if owner == Owner::Popup && !matches!(act, Act::Peek | Act::Track(_)) {
            return None;
        }
        let (text, keys) = match act {
            Act::Start => (say("start"), "Win"),
            Act::Traffic(hide) => (say(self.traffic.turn(*hide)), ""),
            Act::Unguard => (say("guard.hide"), ""),
            Act::Files(_) => (say("files"), ""),
            Act::Console => (say("console"), ""),
            Act::Commander => (String::from("Wild Commander"), ""),
            Act::Music => (say("music"), ""),
            Act::NextLanguage => (format!("{}: {}", say("input"), side.typing), ""),
            Act::Sound => match &side.sound {
                Some(sound) if sound.muted || sound.volume == 0 => (say("sound.mute"), ""),
                Some(sound) => (format!("{}: {} %", say("sound"), sound.volume), ""),
                None => return None,
            },
            Act::Option("bluetooth") => (format!("Bluetooth: {}", lock(side.air.is_some())), ""),
            Act::Networks => match self.facts.wifi.state {
                WIFI_JOINED => (format!("Wi-Fi: {}", self.facts.wifi.name), ""),
                WIFI_OFF => (format!("Wi-Fi: {}", lock(false)), ""),
                _ => (String::from("Wi-Fi"), ""),
            },
            Act::Calendar => (self.facts.now.as_ref().map_or(String::new(), |now| widgets::date(&self.words, "date.long", now)), ""),
            // Погода: место, температура и небо словами — на панели виден только значок с числом.
            Act::Weather => match side.weather.and_then(|weather| weather.report) {
                Some(report) => {
                    let sky = say(&format!("sky.{}", report.sky)).to_lowercase();
                    (format!("{}: {}, {sky}", os::weather::text(&report.place), os::weather::degrees(report.temperature.into())), "")
                }
                None => (say("weather"), ""),
            },
            Act::Playing => (self.facts.song()?.whole(), ""),
            Act::Track(track) => match track {
                // Подписи не поместились — подсказка покажет их целиком.
                Track::Window => match self.facts.song()? {
                    song if song.cut(&self.screen) => (song.whole(), ""),
                    _ => (say("playing.back"), "Enter"),
                },
                Track::Rail => (say("playing.seek"), "← →"),
                Track::Prev => (say("playing.prev"), "PgUp"),
                Track::Main => (say(self.facts.song()?.does()), self.words.say("key.space")),
                Track::Next => (say("playing.next"), "PgDn"),
            },
            Act::Group(group) => (shelf::title(&self.words, group), ""),
            Act::Window(number) => (self.facts.windows.iter().find(|window| window.number == *number)?.title.clone(), ""),
            // Значок на столе: длинное имя там обрезано — в подсказке оно целиком.
            Act::Icon(number) => (widgets::long_name(&self.screen, &self.words, self.facts.icons.get(*number)?)?, ""),
            Act::Peek => (say("hint.peek"), ""),
            _ => return None,
        };
        (!text.is_empty()).then(|| (text, String::from(keys)))
    }
    /// Программа назвала кнопку своего окна, на которой стоит указатель, или сказала, что он ушёл (пустые слова).
    fn hinted(&mut self, request: Request, text: &[u8]) {
        let text = core::str::from_utf8(text).unwrap_or("");
        let what = (!text.is_empty()).then(|| text.split_once('\t').unwrap_or((text, ""))).map(|(text, keys)| (String::from(text), String::from(keys)));
        let at = self.screen.aim().unwrap_or((0, 0));
        self.hover(request.arg()[0], what, at);
        let _ = request.reply(0, [0; 4], &[]);
    }

    /// Меню того, над чем нажали правую кнопку. «Пуск» остаётся виден под своим.
    fn context(&mut self, at: (i32, i32), act: Option<Act>, owner: Owner) {
        let under = self.popup.take().map(|popup| (popup, self.from));
        // Вызов «Пуска» есть в любом меню, кроме меню самого «Пуска»: там он уже открыт — единственное такое место в системе
        // (решение пользователя 27.12.2026).
        self.in_start = matches!(under, Some((Popup::Start { .. }, _)));
        self.widget_menu(at, act, owner);
        self.in_start = false;
        self.back = under;
    }
    /// Одно нажатие выбирает значок, второе подряд — открывает.
    fn icon(&mut self, number: usize) {
        let twice = self.twice && self.click == Some(number);
        self.click = Some(number);
        self.facts.chosen = Some(number);
        self.dirty = true;
        if twice && let Some(item) = self.facts.icons.get(number) {
            DISKS.give(Job::Open(item.path.clone(), false));
        }
    }
    fn key(&mut self, key: Key) {
        self.hover(0, None, (0, 0)); // человек взялся за клавиатуру: подсказка у кнопки мыши больше не нужна
        if key.code == INPUT_KEY_TAB && key.alt {
            // Экран уже повёл к другой задаче: плите пора закрыться. Приходит это только той, которую можно бросить; вопрос ждёт ответа.
            if self.popup.as_ref().is_some_and(Popup::light) {
                self.shut();
            }
            return;
        }
        if matches!(key.code, INPUT_KEY_ENTER | INPUT_KEY_PAD_ENTER | INPUT_KEY_LEFT | INPUT_KEY_RIGHT | INPUT_KEY_UP | INPUT_KEY_DOWN | INPUT_KEY_TAB) {
            self.refresh(); // буквы могли прийти только что: Enter относится к тому, что найдено по ним
        }
        // Alt+F4 закрывает то, что сверху: «Пуск», плашку, вопрос — как Esc. Окно под ними она не трогает: его сейчас не видно.
        if key.alt && key.code == INPUT_KEY_F1 + 3 && !matches!(self.popup, None | Some(Popup::Language)) {
            if !key.again {
                self.leave();
            }
            return;
        }
        if matches!(self.popup, Some(Popup::Playing { .. })) {
            return self.song_key(key);
        }
        let Some(popup) = &mut self.popup else { return };
        let first = matches!(popup, Popup::Language);
        self.dirty = true;
        if popup.edited(&key) {
            self.pick = None;
            return;
        }
        if let Popup::Ask(ask) = popup
            && ask.tunes()
            && let Some(choice) = play::key(ask.app.choice, key.code).filter(|_| !key.ctrl && !key.alt)
        {
            ask.app.choice = choice;
            return;
        }
        match key.code {
            INPUT_KEY_ESC if first => {}
            INPUT_KEY_ESC => match popup {
                Popup::Start { query, .. } if !query.is_empty() => {
                    query.clear();
                    self.pick = None;
                }
                Popup::Networks(networks) if networks.asked.is_some() && !networks.joining => {
                    networks.asked = None;
                    self.pick = None;
                }
                Popup::Ask(Ask { typing: Some(_), what, .. }) if *what != What::Rename => self.act(Act::Untype, None),
                _ => self.leave(),
            },
            // Клавишу ещё держат с прошлого раза: на вопрос, который только что появился, она не отвечает.
            INPUT_KEY_ENTER | INPUT_KEY_PAD_ENTER | INPUT_KEY_SPACE if key.again && !matches!(popup, Popup::Start { .. } | Popup::Networks(_)) => {}
            INPUT_KEY_MENU if matches!(popup, Popup::Start { .. }) => {
                let sheet = self.sheets.iter().find(|sheet| sheet.owner == Owner::Popup);
                if let Some(zone) = self.pick.and_then(|pick| sheet?.zones.get(pick)) {
                    let (at, act) = ((zone.at.x + zone.at.w / 2, zone.at.y + zone.at.h / 2), zone.act.clone());
                    self.context(at, Some(act), Owner::Popup);
                }
            }
            INPUT_KEY_SPACE
                if matches!(popup, Popup::Ask(_) | Popup::Message { .. } | Popup::Hunt(_) | Popup::Loading(_) | Popup::Menu { .. } | Popup::List(_)) =>
            {
                let tick = matches!(popup, Popup::Ask(Ask { offer: true, .. })).then_some(Act::Tick);
                if let Some(act) = self.picked().or(tick) {
                    self.act(act, None);
                }
            }
            INPUT_KEY_BACKSPACE => {
                if popup.erased() {
                    self.pick = None;
                }
            }
            INPUT_KEY_ENTER | INPUT_KEY_PAD_ENTER => {
                let typing = matches!(popup, Popup::Networks(Networks { asked: Some(_), .. }));
                let usual = if typing { None } else { Some(0).filter(|_| matches!(popup, Popup::Start { query, .. } if !query.is_empty())) };
                let act = match self.pick.or(usual) {
                    Some(_) if self.pick.is_some() => self.picked(),
                    // Не нашлось ничего — первым оказался бы переход к программам: Enter его не просил.
                    Some(first) => self.zone(first).filter(|act| !matches!(act, Act::Applications)),
                    None if typing => match popup {
                        Popup::Networks(Networks { asked: Some(form), .. }) if form.now == 0 => Some(Act::Field(1)),
                        _ => Some(Act::Join),
                    },
                    None => match popup {
                        Popup::Message { buttons, ready, .. } if *ready || buttons.len() == 1 => Some(buttons[0].1.clone()),
                        Popup::Ask(ask) => Some(ask.usual()),
                        _ => None,
                    },
                };
                // Группу или доступ только что выбрали мышью, указатель ещё на них: Enter не выбирает то же самое снова, а отвечает на вопрос.
                let act = match (act, &self.popup) {
                    (Some(Act::Pick(group)), Some(Popup::Ask(ask))) if group == ask.group => Some(ask.usual()),
                    (Some(Act::Access(access)), Some(Popup::Ask(ask))) if Some(access) == ask.access => Some(ask.usual()),
                    (act, _) => act,
                };
                if let Some(act) = act {
                    self.act(act, None);
                }
            }
            INPUT_KEY_LEFT | INPUT_KEY_RIGHT | INPUT_KEY_UP | INPUT_KEY_DOWN | INPUT_KEY_TAB => match popup {
                Popup::Sound if key.code != INPUT_KEY_TAB => self.turn(if matches!(key.code, INPUT_KEY_RIGHT | INPUT_KEY_UP) { 1 } else { -1 }),
                // В анкете эти клавиши ходят по строкам.
                Popup::Networks(Networks { asked: Some(form), .. }) if form.first() == 0 => form.now ^= 1,
                _ => self.step(key),
            },
            // Ctrl+V — вставить текст из общего буфера обмена в строку поиска или в поле анкеты, как будто его набрали.
            _ if key.ctrl && !key.alt && key.sign.is_some_and(|sign| sign.eq_ignore_ascii_case(&'v')) => {
                let text = os::clipboard::text().unwrap_or_default();
                let mut any = false;
                for sign in text.trim_end().chars().map(|sign| if sign.is_control() { ' ' } else { sign }) {
                    any |= popup.typed(sign);
                }
                if any {
                    self.pick = None;
                }
            }
            _ => {
                if let Some(sign) = key.sign.filter(|_| !key.ctrl && !key.alt)
                    && popup.typed(sign)
                {
                    self.pick = None;
                }
            }
        }
    }
    /// Что сделает это место плиты и то из них, которое выбрано.
    fn zone(&self, number: usize) -> Option<Act> {
        self.sheets.iter().find(|sheet| sheet.owner == Owner::Popup)?.zones.get(number).map(|zone| zone.act.clone())
    }
    fn picked(&self) -> Option<Act> {
        self.zone(self.pick?)
    }
    /// Перейти к ближайшему месту в сторону стрелки; Tab — к следующему по порядку.
    fn step(&mut self, key: Key) {
        let Some(sheet) = self.sheets.iter().find(|sheet| sheet.owner == Owner::Popup) else { return };
        let count = sheet.zones.len();
        if count == 0 {
            return;
        }
        let Some(now) = self.pick.filter(|&pick| pick < count) else {
            // В «Пуске» с набранным словом первая строка и так выбрана: Enter откроет её. Дальше — вторая.
            self.pick = Some(0);
            return;
        };
        if key.code == INPUT_KEY_TAB {
            self.pick = Some(if key.shift { (now + count - 1) % count } else { (now + 1) % count });
            return;
        }
        let middle = |at: &Rect| (at.x + at.w / 2, at.y + at.h / 2);
        let (x, y) = middle(&sheet.zones[now].at);
        let far = |zone: &Zone| {
            let (to_x, to_y) = middle(&zone.at);
            let (ahead, aside) = match key.code {
                INPUT_KEY_LEFT => (x - to_x, to_y - y),
                INPUT_KEY_RIGHT => (to_x - x, to_y - y),
                INPUT_KEY_UP => (y - to_y, to_x - x),
                _ => (to_y - y, to_x - x),
            };
            (ahead > 4).then_some(ahead + 3 * aside.abs())
        };
        let next = sheet.zones.iter().enumerate().filter_map(|(place, zone)| Some((far(zone)?, place))).min();
        if let Some((_, place)) = next {
            self.pick = Some(place);
        } else if matches!(key.code, INPUT_KEY_UP | INPUT_KEY_DOWN) {
            self.scroll(if key.code == INPUT_KEY_DOWN { 1 } else { -1 });
        }
    }
    /// Прокрутить «Пуск», список сетей или находок: вниз — положительное число рядов.
    fn scroll(&mut self, rows: i32) {
        if let Some(Popup::Networks(networks)) = &mut self.popup {
            networks.top = networks.top.saturating_add_signed(rows as isize).min(networks.list.len().saturating_sub(popup::NETWORKS));
            self.dirty = true;
            return;
        }
        if let Some(Popup::Hunt(hunt)) = &mut self.popup {
            hunt.top = hunt.top.saturating_add_signed(rows as isize).min(hunt.hits.len().saturating_sub(ask::HITS));
            self.dirty = true;
            return;
        }
        let size = self.state.map_or((0, 0), |state| (state.width, state.height));
        if let Some(Popup::List(list)) = &mut self.popup {
            list.top = list.top.saturating_add_signed(rows as isize).min(list.hidden(size));
            self.dirty = true;
            return;
        }
        if let Some(Popup::Start { view, query, top }) = &mut self.popup {
            let extra = Extra { shelf: &self.shelf, census: &self.census, options: &self.options, from: None, size };
            let last = start::hidden(&self.words, &self.facts, &extra, query, *view);
            *top = top.saturating_add_signed(rows as isize).min(last);
            self.dirty = true;
        }
    }

    // ---- Действия ----

    fn open(&mut self, popup: Popup, from: Option<Rect>) {
        if self.popup.as_ref().is_some_and(|before| before.floor() != popup.floor()) {
            self.drop_sheets(true);
        }
        self.popup = Some(popup);
        self.verifying = None;
        self.from = from;
        self.pick = None;
        self.dirty = true;
    }
    /// Закрыть всё.
    fn shut(&mut self) {
        self.quit();
        self.popup = None;
        self.verifying = None;
        self.pick = None;
        self.back = None;
        self.drop_sheets(true);
        let _ = self.screen.keys(0, false);
    }
    /// Закрыть верхнюю плиту: если под ней «Пуск», он снова наверху.
    fn leave(&mut self) {
        match self.back.take() {
            Some((popup, from)) => {
                self.quit();
                self.open(popup, from);
            }
            None => self.shut(),
        }
    }
    /// Разговор окончен: чего ждала верхняя плита, больше не ждём.
    fn quit(&mut self) {
        self.lost = None;
        Chooser::closed(self.chooser.take());
        if matches!(self.popup, Some(Popup::Hunt(_))) {
            hunt::stop();
        }
    }
    /// Что-то не вышло: сказать об этом.
    /// Системной папки `SYSTEM31/<kind>` нет ни на одном диске: спросить, создать ли её. `false` — папка есть, спрашивать не о чем.
    /// Молча на диски ОС ничего не пишет (решение пользователя 27.12.2026).
    fn offer_folder(&mut self, kind: &str) -> bool {
        if Files::open().is_ok_and(|files| !files.system_folders(kind).is_empty()) {
            return false;
        }
        let about = match kind {
            "FORMATS" => "folder.formats",
            "FONTS" => "folder.fonts",
            "CACHE" => "folder.cache",
            "SOUNDFONTS" => "folder.soundfonts",
            _ => "folder.other",
        };
        let title = with(&self.words, "folder.title", &format!("SYSTEM31/{kind}"));
        let buttons = vec![("folder.make", Act::Where(kind.into())), ("cancel", Act::Close)];
        self.open(Popup::Message { icon: &icons::FOLDER, title, lines: vec![self.words.say(about).into()], buttons, ready: true }, None);
        true
    }
    /// На каком диске создать системную папку. Диск один — создаём сразу; несколько — человек выбирает; диск ОС — первым.
    fn folder_where(&mut self, kind: &str) {
        let mut disks = homes();
        disks.sort_by_key(|disk| disk.path != "/sys");
        let path = |disk: &str| format!("{disk}/SYSTEM31/{kind}");
        match disks.as_slice() {
            [] => self.done(Done::Failed("error.folder", format!("SYSTEM31/{kind}"))),
            [only] => DISKS.give(Job::Folder(path(&only.path))),
            many => self.choose_disk("folder.where", many, |disk| Act::Make(path(disk))),
        }
    }
    /// Меню посреди экрана: на какой из дисков.
    fn choose_disk(&mut self, title: &str, disks: &[places::Item], act: impl Fn(&str) -> Act) {
        let rows = disks.iter().map(|disk| Row::new(disk.icon(), &disk.title(&self.words), act(&disk.path))).collect();
        let middle = self.state.map_or((200, 150), |state| (state.width / 2 - 140, state.height / 4));
        let title = self.words.say(title).into();
        self.open(Popup::Menu { title, icon: &icons::FOLDER, rows, x: middle.0, y: middle.1 }, None);
    }
    /// Программе не хватает файла, который ОС с собой не возит, но знает, где он лежит: спросить, скачать ли.
    fn offer_spare(&mut self, name: &str) -> os::Result {
        let known = spare::known(name).ok_or(Error::NOT_FOUND)?;
        if known.here(&Files::open()?) {
            return Err(Error::EXISTS);
        }
        if SPARE.busy() {
            return Err(Error::BUSY);
        }
        let title = with(&self.words, "spare.title", known.name);
        let buttons = vec![("spare.get", Act::Spare(known.name, String::new())), ("cancel", Act::Close)];
        self.open(Popup::Message { icon: &icons::ARRIVE, title, lines: vec![self.words.say(known.about).into()], buttons, ready: true }, None);
        Ok(())
    }
    /// Человек согласился. Папка для таких файлов уже есть — кладём в неё; нет — спрашиваем, на каком диске её завести. Диск самой ОС — последним:
    /// место на нём пригодится ей самой.
    fn bring(&mut self, name: &str, folder: String) {
        let Some((known, files)) = spare::known(name).zip(Files::open().ok()).filter(|_| !SPARE.busy()) else { return };
        if let Some(folder) = Some(folder).filter(|folder| !folder.is_empty()).or_else(|| known.home(&files)) {
            return SPARE.give((known, folder));
        }
        let mut disks = homes();
        disks.retain(|disk| known.fits(&files, &disk.path));
        disks.sort_by_key(|disk| disk.path == "/sys");
        let path = |disk: &str| format!("{disk}/SYSTEM31/{}", known.folder);
        match disks.as_slice() {
            [] => self.trouble(vec![self.words.say("spare.space").into()]),
            [only] => SPARE.give((known, path(&only.path))),
            many => self.choose_disk("spare.where", many, |disk| Act::Spare(known.name, path(disk))),
        }
    }
    /// Открыть файл программой для таких файлов: `name` — как она называет себя («viewer», «music»). Она уже работает — файл попадёт в
    /// её же окно; нет — запускаем её с этим файлом. Нет её на дисках — спрашиваем, чем открыть, как для любого незнакомого файла.
    fn view(&mut self, path: String, name: &str, app: Option<String>) {
        if self.readers.iter_mut().any(|reader| reader.name == name && reader.offer(&path)) {
            return;
        }
        match app {
            Some(app) => DISKS.give(Job::With(app, path)),
            None if path.is_empty() => self.done(Done::Failed("error.lost", self.words.say(name).into())),
            None => self.done(Done::With(path)),
        }
    }
    fn trouble(&mut self, lines: Vec<String>) {
        self.warning(self.words.say("error.title").into(), lines);
    }
    fn warning(&mut self, title: String, lines: Vec<String>) {
        self.open(Popup::Message { icon: &icons::WARNING, title, lines, buttons: vec![("ok", Act::Close)], ready: true }, None);
    }
    /// Где стоит кнопка «Пуск»: из неё он и растёт.
    fn start_button(&self) -> Option<Rect> {
        self.sheets.iter().find(|sheet| matches!(sheet.owner, Owner::Plant(_)) && sheet.zones.iter().any(|zone| zone.act == Act::Start)).map(|sheet| sheet.at)
    }
    fn act(&mut self, act: Act, from: Option<Rect>) {
        // Плита своё дело сделала — уходит. Остаются те, где человек, скорее всего, нажмёт ещё раз.
        let menu = matches!(self.popup, Some(Popup::Menu { .. } | Popup::List(_)));
        let stays = !menu
            && matches!(
                act,
                Act::Applications
                    | Act::Settings
                    | Act::Opened
                    | Act::Library
                    | Act::Set(..)
                    | Act::Month(_)
                    | Act::Switch(_)
                    | Act::Network(_)
                    | Act::Join
                    | Act::Share(..)
                    | Act::Field(_)
                    | Act::Peek
                    | Act::Networks
                    | Act::Start
                    | Act::Calendar
                    | Act::AskWeather
                    | Act::Track(Track::Rail | Track::Prev | Track::Main | Track::Next)
                    | Act::Volume(_)
                    | Act::Mute(_)
                    | Act::Fold(_)
                    | Act::Tick
                    | Act::Pick(_)
                    | Act::Access(_)
                    | Act::NewGroup
                    | Act::Named
                    | Act::Untype
                    | Act::Launch
                    | Act::Choose(_)
                    | Act::Keep
                    | Act::Take(_)
            )
            // Крестик у окна в списке открытых: «Пуск» остаётся — вдруг закрыть надо несколько.
            || matches!((&self.popup, &act), (Some(Popup::Start { .. }), Act::Shut(_)));
        let place = self.from.filter(|_| matches!(self.popup, Some(Popup::Networks(_))));
        let (mut chooser, mut back, mut lost, mut doubted, mut unsaved) = (None, None, None, None, None);
        if !stays && self.popup.is_some() {
            (chooser, back, lost, doubted) = (self.chooser.take(), self.back.take(), self.lost.take(), self.doubted.take());
            unsaved = self.unsaved.take();
            // После этого человек, скорее всего, захочет посмотреть, что вышло, или сделать ещё что-нибудь в том же «Пуске».
            let returns = matches!(act, Act::Close | Act::Fold(_) | Act::Pin(_) | Act::Away(_) | Act::Forget(_) | Act::Disband(_));
            match back.take_if(|_| returns) {
                Some((popup, from)) => self.open(popup, from),
                None if back.is_some() && matches!(act, Act::Regroup(_) | Act::Rename(_)) => {} // вопрос встанет поверх «Пуска»
                None => self.shut(),
            }
        }
        if !matches!(act, Act::Item(_)) {
            Chooser::closed(chooser.take());
        }
        match act {
            Act::Close | Act::Icon(_) => {}
            Act::Item(number) => {
                if let Some(Chooser { sender, window, .. }) = chooser {
                    let _ = sender.post(SHELL_EV_CHOICE, [window, number, 0, 0]);
                    // Пункт мог быть дверью во вложенное меню: полсекунды ждём от окна продолжения.
                    let until = os::clock_us() + 500_000;
                    self.chain = self.placed.take().filter(|(asked, ..)| *asked == window).map(|(asked, x, y)| (asked, x, y, until));
                }
            }
            Act::Start if matches!(self.popup, Some(Popup::Start { .. })) => self.shut(),
            Act::Start if matches!(self.popup, Some(Popup::Language | Popup::Loading(_))) => {}
            Act::Start => {
                self.rescan();
                DISKS.give(Job::Census(false));
                self.open(Popup::Start { view: View::Programs, query: String::new(), top: 0 }, self.start_button());
            }
            Act::Applications => self.open(Popup::Start { view: View::Programs, query: String::new(), top: 0 }, self.start_button()),
            Act::Settings => self.open(Popup::Start { view: View::Settings, query: String::new(), top: 0 }, self.start_button()),
            Act::Library => {
                DISKS.give(Job::Census(true));
                self.open(Popup::Start { view: View::Library, query: String::new(), top: 0 }, self.start_button());
            }
            Act::Opened => self.open(Popup::Start { view: View::Windows, query: String::new(), top: 0 }, self.start_button()),
            Act::Option(what) => DISKS.give(Job::Show("app.settings", what.into())),
            Act::NextLanguage => self.sides.next_language(),
            Act::Speak(number) => self.sides.set_language(number),
            Act::Sound => {
                self.side();
                self.open(Popup::Sound, from);
            }
            Act::Volume(value) => self.volume(value),
            Act::Mute(mute) => {
                if self.sides.volume(None, Some(mute))
                    && let Some(sound) = &mut self.facts.side.sound
                {
                    sound.muted = mute;
                }
                self.dirty = true;
            }
            Act::Files(path) => DISKS.give(Job::Show("app.files", path)),
            Act::Reveal(path) => DISKS.give(Job::Reveal(path)),
            Act::Locate(path) => DISKS.give(Job::Locate(path)),
            Act::Console => DISKS.give(Job::Show("app.console", String::new())),
            Act::Commander => {
                let (title, lines) = (self.words.say("wc.title").into(), vec![self.words.say("wc.text").into()]);
                let buttons = vec![("yes", Act::GiveEvo), ("no", Act::Close)];
                self.open(Popup::Message { icon: &icons::GAME, title, lines, buttons, ready: false }, None);
            }
            Act::Music => DISKS.give(Job::Music),
            Act::GiveEvo => self.resume(Job::Commander(false)),
            Act::Anyway => match unsaved {
                Some(Again::Commander) => self.resume(Job::Commander(true)),
                Some(Again::Game(start)) => self.run(Start { unsaved: true, ..start }),
                None => {}
            },
            Act::Core(true) => self.resume(Job::Core(UPDATE_TANG_WRITE)),
            Act::Core(false) => AIR.give(Job::Core(UPDATE_TANG_KEEP)),
            Act::Open(path) => DISKS.give(Job::Open(path, false)),
            Act::Play(path) => DISKS.give(Job::Open(path, true)),
            Act::With(app, file) => DISKS.give(Job::With(app, file)),
            Act::Others(file, from, at) => self.open_with(file, from, Some(at)),
            Act::Tune(path) => DISKS.give(Job::Tune(path)),
            Act::Verify(path) => {
                self.doubted = doubted.filter(|wish| wish.app.path == path);
                self.verify(path);
            }
            Act::Trust => {
                if let Some(wish) = doubted {
                    self.launch(Wish { doubt: None, sure: true, ..wish });
                }
            }
            Act::Choose(choice) => {
                if let Some(Popup::Ask(ask)) = &mut self.popup {
                    ask.app.choice = choice;
                    self.dirty = true;
                }
            }
            Act::Keep => {
                let popup = self.popup.take();
                self.shut();
                if let Some(Popup::Ask(ask)) = popup {
                    let group = self.shelf.group(&ask.app.path);
                    self.shelf.put(&self.settings, &ask.app, &group);
                }
            }
            Act::Window(number) => {
                let front = self.facts.windows.iter().any(|window| window.number == number && window.front);
                let _ = if front { self.screen.hide(number) } else { self.screen.raise(number) };
            }
            Act::Raise(number) => {
                let _ = self.screen.raise(number);
            }
            Act::Hide(number) => {
                let _ = self.screen.hide(number);
            }
            Act::Shut(number) => {
                let _ = self.screen.shut(number);
            }
            Act::Refresh => DISKS.give(Job::Desktop(self.folder.clone(), true)),
            Act::Weather => {
                self.side();
                // Откуда плита растёт: из виджета погоды, даже если её открыли из меню или клавишами.
                let own = |sheet: &Sheet| sheet.zones.iter().find(|zone| zone.act == Act::Weather).map(|zone| zone.at.moved(sheet.at.x, sheet.at.y));
                let from = from.or_else(|| self.sheets.iter().find_map(own));
                // Плитка на обоях (высотой 68) стоит в одной колонке с часами и группой значков. Плите нужно место левее всей
                // колонки, поэтому вместо самой плитки называем полосу от самого левого края колонки.
                let from = from.map(|tile| {
                    let column = self
                        .sheets
                        .iter()
                        .filter(|sheet| matches!(sheet.owner, Owner::Plant(_)) && tile.h == 68 && (sheet.at.right() - tile.right()).abs() <= 1);
                    let left = column.map(|sheet| sheet.at.x).min().unwrap_or(tile.x).min(tile.x);
                    Rect::new(left, tile.y, tile.right() - left, tile.h)
                });
                self.open(Popup::Weather, from);
            }
            Act::AskWeather => self.sides.refresh_weather(),
            Act::Traffic(hide) => {
                self.traffic.hide(hide);
                self.dirty = true;
            }
            Act::Permit => {
                if let Err(error) = self.guard.allow(&self.settings) {
                    return self.trouble(vec![format!("{} ({error})", self.options.say("error.setting"))]);
                }
                self.guard.settle(&self.settings); // не дожидаясь, пока об этом скажет служба настроек
                self.dirty = true;
            }
            Act::Unguard => {
                self.guard.hide();
                self.dirty = true;
            }
            Act::Access(access) => {
                if let Some(Popup::Ask(ask)) = &mut self.popup {
                    ask.access = Some(access);
                    self.dirty = true;
                }
            }
            Act::Track(track) => self.song_do(track),
            Act::Playing => {
                let Some(song) = self.facts.song() else { return };
                // Из меню плитку открывают и клавишами: рамка сразу на главной кнопке. Мышью по клетке — без рамки.
                let main = if song.places().contains(&Track::Main) { Track::Main } else { Track::Window };
                let focus = from.is_none().then_some(main);
                let zone = |sheet: &Sheet| match sheet.owner {
                    Owner::Plant(_) if sheet.zones.iter().any(|zone| matches!(zone.act, Act::Playing | Act::Track(_))) => Some(sheet.at),
                    _ => None,
                };
                let from = from.or_else(|| self.sheets.iter().find_map(zone));
                self.open(Popup::Playing { focus }, from);
            }
            Act::Calendar => {
                let (year, month) = popup::month_of(&self.facts);
                self.open(Popup::Calendar { year, month }, from);
            }
            Act::Month(step) => {
                if let Some(Popup::Calendar { year, month }) = &mut self.popup {
                    let all = (*year * 12 + *month - 1).saturating_add_signed(step).clamp(1970 * 12, 2100 * 12);
                    (*year, *month) = (all / 12, all % 12 + 1);
                    self.dirty = true;
                }
            }
            Act::Networks => {
                let from =
                    from.or(place).or_else(|| self.sheets.iter().find(|sheet| sheet.zones.iter().any(|zone| zone.act == Act::Networks)).map(|sheet| sheet.at));
                // Вернулись из анкеты — список сетей ещё свежий.
                let list = if let Some(Popup::Networks(networks)) = &mut self.popup { core::mem::take(&mut networks.list) } else { Vec::new() };
                self.open(Popup::Networks(Networks { scanning: true, list, ..Networks::default() }), from);
                AIR.give(Job::Shares);
                AIR.give(Job::Scan);
            }
            Act::Switch(on) => {
                self.facts.wifi.state = if on { WIFI_SEARCHING } else { WIFI_OFF };
                AIR.give(Job::Switch(on));
                if let Some(Popup::Networks(networks)) = &mut self.popup {
                    *networks = Networks { scanning: on, ..Networks::default() };
                    if on {
                        AIR.give(Job::Scan);
                    }
                }
                self.dirty = true;
            }
            Act::Network(place) => {
                let Some(Popup::Networks(networks)) = &mut self.popup else { return };
                let Some(network) = networks.list.get(place) else { return };
                if network.flags as u32 & WIFI_CURRENT == 0 {
                    networks.asked = Some(Form { to: To::Network(popup::network_name(network).into()), fields: Default::default(), now: 1, seen: false });
                    networks.why = 0;
                    if network.security == 0 {
                        self.act(Act::Join, None);
                    }
                }
                self.pick = None;
                self.dirty = true;
            }
            Act::Join => {
                let Some(Popup::Networks(networks)) = &mut self.popup else { return };
                let joining = networks.joining;
                let Some(form) = networks.asked.as_ref().filter(|_| !joining) else { return };
                match &form.to {
                    To::Network(name) => {
                        AIR.give(Job::Join(name.clone(), form.fields[1].clone()));
                        networks.joining = true;
                        networks.why = 0;
                    }
                    To::Share(place) if form.full() => {
                        let place = *place;
                        let [user, password] = form.fields.clone();
                        self.share(place, Some((&user, &password)));
                        self.act(Act::Networks, None);
                    }
                    To::Share(_) => {}
                }
                self.pick = None;
                self.dirty = true;
            }
            Act::Share(place, on) => {
                let account = Account(&self.settings, widgets::SHARES[place].0);
                if on && !account.known() {
                    if let Some(Popup::Networks(networks)) = &mut self.popup {
                        // Имя — прежнее, а его не было — то же, что у соседней службы.
                        let user = |place: usize| self.settings.get(&format!("{}.user", widgets::SHARES[place].0)).ok().filter(|user| !user.is_empty());
                        let user = user(place).or_else(|| user(1 - place)).unwrap_or_default();
                        networks.asked = Some(Form { to: To::Share(place), now: usize::from(!user.is_empty()), fields: [user, String::new()], seen: false });
                        networks.why = 0;
                    }
                } else if on {
                    self.share(place, None);
                } else {
                    match account.close() {
                        Ok(()) => self.facts.shares[place].state = SHARE_OFF,
                        Err(error) => os::error!("cannot close {}: {error}", widgets::SHARES[place].0),
                    }
                }
                AIR.give(Job::Shares);
                self.pick = None;
                self.dirty = true;
            }
            Act::Peek => {
                if let Some(Popup::Networks(Networks { asked: Some(form), .. })) = &mut self.popup {
                    form.seen ^= true;
                    self.dirty = true;
                }
            }
            Act::Field(number) => {
                if let Some(Popup::Networks(Networks { asked: Some(form), .. })) = &mut self.popup {
                    form.now = number;
                    self.dirty = true;
                }
            }
            Act::Set(key, value) => {
                // Первый запуск: язык ввода — тот же, а рядом английский, без него не набрать ни адреса, ни имени файла.
                if key == "shell.language" && self.settings.get("input.languages").is_err() {
                    let layouts = match value.as_str() {
                        "en" => "en".into(),
                        "ru" => "en ru".into(),
                        own => format!("{own} en"),
                    };
                    self.keep("input.languages", Some(&layouts));
                }
                self.keep(key, Some(&value));
                self.choose();
            }
            Act::Tick => {
                if let Some(Popup::Ask(ask)) = &mut self.popup {
                    ask.add ^= true;
                    self.dirty = true;
                }
            }
            Act::NewGroup | Act::Untype => {
                if let Some(Popup::Ask(ask)) = &mut self.popup {
                    ask.typing = (act == Act::NewGroup).then(|| Line::new(""));
                    self.pick = None;
                    self.dirty = true;
                }
            }
            Act::Named => {
                let Some(Popup::Ask(ask)) = &self.popup else { return };
                let Some(line) = &ask.typing else { return };
                let mut groups = self.shelf.groups();
                groups.retain(|group| ask.what != What::Rename || *group != ask.group);
                let Some(name) = shelf::named(&self.words, &groups, &line.text) else { return };
                if ask.what == What::Rename {
                    self.shelf.rename(&self.settings, &ask.group, Some(&name));
                    self.shelved();
                    self.leave();
                } else {
                    self.act(Act::Pick(name), None);
                }
            }
            Act::Pick(group) => {
                let Some(Popup::Ask(ask)) = &mut self.popup else { return };
                (ask.group, ask.typing) = (group, None);
                self.dirty = true;
                if ask.what == What::Group {
                    self.shelf.put(&self.settings, &ask.app, &ask.group);
                    self.shelved();
                    self.leave();
                }
            }
            Act::Launch => {
                let popup = self.popup.take();
                self.shut();
                let Some(Popup::Ask(ask)) = popup else { return };
                if ask.what == What::Add {
                    self.shelf.put(&self.settings, &ask.app, &ask.group);
                    return self.shelved();
                }
                // Дискету помним и тогда, когда в «Пуск» её не кладут: чтобы в другой раз предложить тот же выбор.
                let new = ask.offer || ask.app.disk() && self.shelf.app(&ask.app.path).is_none();
                let refused = new.then(|| shelf::AWAY.into());
                let (allow, group) = (ask.sure || !ask.rights.is_empty(), if ask.add { Some(ask.group) } else { refused });
                self.run(Start { app: ask.app, allow, access: ask.access, group, open: ask.open, unsaved: false });
            }
            Act::Shelve(path) => DISKS.give(Job::Look(path)),
            Act::Regroup(path) => {
                let Some(app) = self.shelf.app(&path).cloned() else { return self.shut() };
                self.group_of(app);
                self.back = back;
            }
            Act::Rename(group) => {
                let typing = Some(Line::new(&shelf::title(&self.words, &group)));
                self.open(Popup::Ask(Ask { what: What::Rename, group, typing, ..Ask::default() }), None);
                self.back = back;
            }
            Act::Away(path) => {
                self.shelf.hide(&self.settings, &path);
                self.shelved();
            }
            Act::Forget(path) => {
                self.shelf.forget(&self.settings, &path);
                self.shelved();
            }
            Act::Where(kind) => self.folder_where(&kind),
            Act::Make(path) => DISKS.give(Job::Folder(path)),
            Act::Spare(name, folder) => self.bring(name, folder),
            Act::Fold(group) => {
                self.shelf.fold(&self.settings, &group);
                self.shelved();
                self.scroll(0);
            }
            Act::Pin(group) => {
                self.shelf.pin(&self.settings, &group);
                self.shelved();
            }
            Act::Disband(group) => {
                self.shelf.rename(&self.settings, &group, None);
                self.shelved();
            }
            Act::Group(group) => self.group_menu(group, from),
            Act::Hunt(path) => {
                let open = lost.as_ref().filter(|(app, ..)| app.path == path).map_or_else(String::new, |(.., open)| open.clone());
                let Some(app) = self.shelf.app(&path).cloned().or(lost.map(|(app, ..)| app)) else { return };
                let number = hunt::start(app.clone());
                self.open(Popup::Hunt(Hunt { number, app, open, now: Some(String::new()), hits: Vec::new(), top: 0 }), None);
            }
            Act::Take(path) => {
                let Some(Popup::Hunt(hunt)) = &self.popup else { return };
                let step = Move { from: hunt.app.path.clone(), to: path, open: hunt.open.clone() };
                self.shut();
                DISKS.give(Job::Records(step));
            }
            Act::Carry(step) => DISKS.give(Job::Carry(step)),
            Act::Leave(step) => self.moved(step),
        }
    }

    // ---- Программы «Пуска» ----

    /// Посмотреть, какие программы есть на дисках и на месте ли те, у кого есть ярлык.
    fn rescan(&self) {
        let mut paths = self.shelf.paths();
        paths.extend(self.lost.iter().map(|(app, ..)| app.path.clone()));
        DISKS.give(Job::Apps(paths));
    }
    /// Ярлыки изменились.
    fn shelved(&mut self) {
        self.facts.groups = self.shelf.pins();
        self.dirty = true;
    }
    /// Программа нашлась на новом месте, и о её записях уже решено: ярлык — туда же, и запускаем.
    fn moved(&mut self, step: Move) {
        self.shelf.moved(&self.settings, &step.from, &step.to);
        self.shelved();
        DISKS.give(again(step.to, step.open));
    }
    /// Окно, в котором выбирают группу для той, что уже в «Пуске».
    fn group_of(&mut self, app: App) {
        let group = self.shelf.group(&app.path);
        self.open(Popup::Ask(Ask { what: What::Group, app, group, ..Ask::default() }), None);
    }
    /// Список программ группы, которая стоит на панели.
    fn group_menu(&mut self, group: String, from: Option<Rect>) {
        /// Столько помещается на экране; остальные — в «Пуске».
        const MOST: usize = 14;
        let tiles = self.shelf.tiles();
        let inside: Vec<_> = tiles.iter().filter(|tile| tile.group == group).collect();
        let row = |tile: &&shelf::Tile| {
            let note = match tile.place {
                Place::Here => String::new(),
                Place::NoDisk => format!("  ·  {}", self.words.say("note.disk")),
                Place::Gone => format!("  ·  {}", self.words.say("note.gone")),
            };
            Row::new(tile.app.icon(), &format!("{}{note}", self.shelf.name(&self.words, tile.app)), Act::Play(tile.app.path.clone()))
        };
        let mut rows: Vec<Row> = inside.iter().take(MOST).map(row).collect();
        if inside.len() > MOST {
            rows.push(Row { apart: true, ..Row::new(&icons::APPS, self.words.say("menu.all"), Act::Applications) });
        }
        let title = shelf::title(&self.words, &group);
        self.open(Popup::Menu { title, icon: os::passport::theme_icon(&group), rows, x: 0, y: 0 }, from);
    }
    /// Программу хотят запустить. Знакомую и с правами — сразу, иначе сначала вопрос: один на всё.
    fn launch(&mut self, mut wish: Wish) {
        if let Some(before) = self.shelf.twin(&wish.app).filter(|_| !wish.checked) {
            return DISKS.give(Job::Check(wish, before));
        }
        if let Some(known) = self.shelf.app(&wish.app.path) {
            wish.app.choice = known.choice;
        }
        if let Some(doubt) = &wish.doubt {
            let (title, lines) = doubt.text(&self.words, &wish.app.title(&self.words));
            let check = doubt.checks().then(|| ("check.do", Act::Verify(wish.app.path.clone())));
            let buttons = check.into_iter().chain([("doubt.start", Act::Trust), ("cancel", Act::Close)]).collect();
            // Enter здесь ничего не выбирает: согласиться по привычке было бы слишком легко.
            self.open(Popup::Message { icon: &icons::WARNING, title, lines, buttons, ready: false }, None);
            self.doubted = Some(wish);
            return;
        }
        let Wish { app, rights, lost, direct, open, sure, .. } = wish;
        let choose = app.disk() && !direct;
        let mode = self.value("shell.newapps", "ask");
        let new = !self.shelf.knows(&app) && mode != "no" && !shelf::system(&app.path);
        let offer = new && mode != "add";
        // Файл игры о себе молчит, но человек мог уже сказать, что это: тогда и в «Пуске» ей место там же.
        let said = self.census.of(&app.path).map(|known| known.theme.as_str()).filter(|theme| *theme != shelf::OTHER);
        let group = String::from(said.unwrap_or(app.theme()));
        if rights.is_empty() && !offer && !choose {
            return self.run(Start { app, allow: sure, access: None, group: new.then_some(group), open, unsaved: false });
        }
        let what = match () {
            _ if offer => What::First,
            _ if choose => What::Disk,
            _ => What::Rights,
        };
        let access = match rights.split_whitespace().any(|right| right == "net").then(|| Access::of(&self.settings, &app.program)).transpose() {
            Ok(access) => access,
            // Показать здесь «можно всё» было бы неправдой: правило есть, мы его только не прочли.
            Err(error) => return self.trouble(vec![self.words.say("error.rule").into(), format!("{} ({error})", app.name())]),
        };
        self.open(Popup::Ask(Ask { what, app, rights, access, lost, offer, add: new, group, typing: None, sure, open }), None);
    }
    /// «Проверить»: пока служба скачивает и сверяет, об этом говорит окно. Закрыть его можно, программе это не мешает.
    fn verify(&mut self, path: String) {
        let name = self.name_of(&path);
        let buttons = vec![("cancel", Act::Close)];
        self.open(
            Popup::Message {
                icon: &icons::SEARCH,
                title: with(&self.words, "check.now.title", &name),
                lines: vec![self.words.say("check.now").into()],
                buttons,
                ready: true,
            },
            None,
        );
        self.verifying = Some(path.clone());
        VERIFY.give(path);
    }
    fn verified(&mut self, path: String, end: Result<verify::Verdict, verify::Trouble>) {
        if self.verifying.as_ref() != Some(&path) {
            return; // окно уже закрыли
        }
        let (icon, title, lines) = verify::answer(&self.words, &self.name_of(&path), &end);
        // Спрашивали перед запуском — запустить можно прямо отсюда.
        let same = end.is_ok_and(|verdict| verdict.same());
        let buttons = match &self.doubted {
            Some(wish) if wish.app.path == path => vec![(if same { "first.start" } else { "doubt.start" }, Act::Trust), ("cancel", Act::Close)],
            _ => vec![("ok", Act::Close)],
        };
        let ready = same || buttons.len() == 1;
        self.open(Popup::Message { icon, title, lines, buttons, ready }, None);
    }
    /// Имя программы для человека; «Пуск» её не знает — имя папки.
    fn name_of(&self, path: &str) -> String {
        let app = self.shelf.app(path).cloned().unwrap_or_else(|| App { path: path.into(), ..App::default() });
        self.shelf.name(&self.words, &app)
    }
    /// Повтор проходит все прежние проверки в рабочем потоке.
    fn resume(&mut self, job: Job) {
        if self.interrupt.active(&self.screen) {
            return;
        }
        match job {
            Job::Start(start) => self.run(start),
            Job::Core(_) => AIR.give(job),
            _ => DISKS.give(job),
        }
    }
    /// Запустить. Игра Evo грузится не сразу: пока это видно и можно передумать.
    fn run(&mut self, start: Start) {
        if start.app.evo() != 0 && self.interrupt.active(&self.screen) {
            return;
        }
        if start.app.program == "video" && self.readers.iter_mut().any(|r| r.name == "video" && r.offer(&start.open)) {
            return;
        }
        self.guard.started(&start.app.program);
        if start.app.evo() != 0 {
            self.open(Popup::Loading(Loading { app: start.app.clone(), done: 0, total: 0 }), None);
            self.launching = Some(0);
        }
        DISKS.give(Job::Start(start));
    }
    /// «Открыть с помощью»: программы «Пуска». Выбранная запустится и получит путь файла параметром запуска. Игры Evo файлов не
    /// открывают, а программу, которой сейчас нет на месте, предлагать незачем. Программ нет вовсе — так и говорим.
    fn open_with(&mut self, file: String, from: usize, at: Option<(i32, i32)>) {
        // Какие программы есть, узнают, когда открывают «Пуск». Его могли ещё не открывать: сперва посмотрим на диски.
        if !self.shelf.scanned {
            self.unopened = Some(file);
            return self.rescan();
        }
        /// Столько строк помещается на экране.
        const MOST: usize = 14;
        let name = file.rsplit('/').next().unwrap_or("");
        let tiles = self.shelf.tiles();
        let able = tiles.iter().filter(|tile| tile.app.evo() == 0 && tile.place == Place::Here);
        let row = |tile: &shelf::Tile| Row::new(tile.app.icon(), &self.shelf.name(&self.words, tile.app), Act::With(tile.app.path.clone(), file.clone()));
        let mut rows: Vec<Row> = able.skip(from).map(row).collect();
        if rows.is_empty() {
            return self.done(Done::Failed("error.program", name.into()));
        }
        // Просили из меню окна — встаём на место того меню; иначе — посередине экрана.
        let now = os::clock_us();
        let placed = self.chain.take_if(|(.., until)| now < *until).map(|(_, x, y, _)| (x, y));
        let middle = self.state.map_or((200, 150), |state| (state.width / 2 - 140, state.height / 4));
        let (x, y) = at.or(placed).unwrap_or(middle);
        // Не поместились все — последняя строка ведёт к остальным.
        if rows.len() > MOST {
            rows.truncate(MOST - 1);
            rows.push(Row::new(&icons::APPS, self.words.say("with.more"), Act::Others(file.clone(), from + MOST - 1, (x, y))));
        }
        let title = self.words.say("with.title").into();
        self.open(Popup::Menu { title, icon: icon_of(name, false), rows, x, y }, None);
    }
    /// Как идёт загрузка игры. Окно закрыли — загрузку бросить; просим, пока она не кончится: в очереди она могла ещё и не начаться.
    fn follow(&mut self) {
        let now = os::clock_us();
        // Передумал — просим остановиться сразу: последние доли секунды загрузки иначе успели бы кончиться запуском.
        let pause = if matches!(self.popup, Some(Popup::Loading(_))) { 200_000 } else { 20_000 };
        if self.launching.is_none_or(|looked| now < looked + pause) {
            return;
        }
        self.launching = Some(now);
        let Ok(evo) = Evorun::open() else { return };
        let Some(Popup::Loading(loading)) = &mut self.popup else {
            let _ = evo.stop();
            return;
        };
        if let Ok(Some((done, total))) = evo.state()
            && (done, total) != (loading.done, loading.total)
        {
            (loading.done, loading.total) = (done, total);
            self.dirty = true;
        }
    }
    /// Программы нет: диск вынут или на нём её больше нет.
    fn absent(&mut self, app: App, place: Place, open: String) {
        let words = &self.words;
        let path = app.path.clone();
        let (icon, key, line) = if place == Place::NoDisk {
            let disk = places::disk_title(words, &format!("/{}", path[1..].split('/').next().unwrap_or("")), "");
            (&icons::SD, "lost.disk", with(words, "lost.insert", &disk))
        } else {
            (&icons::SEARCH, "lost.title", format!("{} {}", words.say("lost.was"), whereabouts(words, &path)))
        };
        let title = with(words, key, &self.shelf.name(words, &app));
        let forget = (place == Place::Gone).then(|| ("lost.forget", Act::Forget(path.clone())));
        let buttons = [("lost.find", Act::Hunt(path))].into_iter().chain(forget).chain([("cancel", Act::Close)]).collect();
        self.open(Popup::Message { icon, title, lines: vec![line], buttons, ready: true }, None);
        self.lost = Some((app, place == Place::NoDisk, open));
        self.rescan();
    }

    /// Записать настройку или убрать её.
    fn keep(&self, key: &str, value: Option<&str>) {
        let done = match value {
            Some(value) => self.settings.set(key, value),
            None => self.settings.remove(key).or_else(|error| if error == Error::NOT_FOUND { Ok(()) } else { Err(error) }),
        };
        if let Err(error) = done {
            os::error!("cannot save {key}: {error}");
        }
    }
    /// Открыть доступ к файлам: с новыми именем и паролем или с прежними.
    fn share(&mut self, place: usize, account: Option<(&str, &str)>) {
        let own = Account(&self.settings, widgets::SHARES[place].0);
        match account.map_or_else(|| own.open(), |(user, password)| own.set(user, password)) {
            Ok(()) => self.facts.shares[place].state = SHARE_WAITS,
            Err(error) => os::error!("cannot open {}: {error}", widgets::SHARES[place].0),
        }
    }

    // ---- Меню ----

    /// Окно открывает список под своим полем или обновляет строки открытого. Можно это только тому окну, которое впереди: чужое поверх него не влезет.
    /// `more` — только обновить: закрытый список снова не открывается.
    fn list(&mut self, mut request: Request, text: &[u8], window: u32, (spot, field): (u32, u32), more: bool) {
        let half = |word: u32| (i32::from(word as i16), (word as i32) >> 16);
        let place = self.screen.windows().into_iter().find(|one| one.number == window && one.front && !one.hidden).map(|one| one.at);
        if more && !matches!(&self.popup, Some(Popup::List(list)) if list.window == window) {
            let _ = request.refuse(Error::NOT_FOUND);
            return;
        }
        let ours = match &self.popup {
            None => true,
            Some(Popup::List(list)) => list.window == window,
            Some(_) => false,
        };
        let Some(corner) = place.filter(|_| ours) else {
            let _ = request.refuse(Error::BUSY);
            return;
        };
        let (Some(sender), Ok(text)) = (request.take_sender(), core::str::from_utf8(text)) else {
            let _ = request.refuse(Error::BAD_VALUE);
            return;
        };
        let mut lines = text.lines();
        let first = lines.next().unwrap_or("");
        let title = first.split_once('\t').map_or(first, |(_, title)| title).into();
        let ((x, y), (w, h)) = (half(spot), half(field));
        let mut list = List { window, title, rows: rows_of(lines, popup::NONE), field: Rect::new(corner.0 + x, corner.1 + y, w, h), top: 0 };
        let again = more && matches!(self.popup, Some(Popup::List(_)));
        if again && let Some(Popup::List(old)) = &mut self.popup {
            // Тот же список, строки другие: ни место, ни выбранная строка под рукой не скачут.
            (list.top, list.field) = (old.top, old.field);
            *old = list;
            self.dirty = true;
        } else {
            let size = self.state.map_or((0, 0), |state| (state.width, state.height));
            let aim = list.aim(size);
            self.open(Popup::List(list), None);
            self.pick = aim;
        }
        let number = self.asked_by(sender, window, again);
        let _ = request.reply(0, [number, 0, 0, 0], &[]);
    }
    /// В окне нажали на плитку, такую же, как на рабочем столе. Делаем то же, что по нажатию на свою, только у плитки окна. Решает всё равно человек:
    /// окну отсюда не узнать, что он выбрал, и не выбрать за него.
    fn tile(&mut self, request: Request) {
        let half = |word: u32| (i32::from(word as i16), (word as i32) >> 16);
        let [window, spot, what, field] = request.arg();
        let act = match what & !SHELL_TILE_MENU {
            SHELL_TILE_LANGUAGE => Act::NextLanguage,
            SHELL_TILE_SOUND => Act::Sound,
            SHELL_TILE_NETWORK => Act::Networks,
            _ => {
                let _ = request.refuse(Error::BAD_VALUE);
                return;
            }
        };
        // Меню просили правой кнопкой — тогда место уже известно, и обычное меню окна больше не нужно.
        let asked = self.waiting.take_if(|waiting| waiting.window == window);
        let place = self.screen.windows().into_iter().find(|one| one.number == window && one.front && !one.hidden).map(|one| one.at);
        let Some(corner) = place.filter(|_| self.popup.is_none()) else {
            let _ = request.refuse(Error::BUSY);
            return;
        };
        let ((x, y), (w, h)) = (half(spot), half(field));
        let from = Rect::new(corner.0 + x, corner.1 + y, w, h);
        if what & SHELL_TILE_MENU != 0 {
            let at = asked.filter(|asked| !asked.by_key).map_or((from.x, from.bottom()), |asked| asked.at);
            self.context(at, Some(act), Owner::Popup);
        } else {
            self.act(act, Some(from));
        }
        let _ = request.reply(0, [0; 4], &[]);
    }
    /// Окно прислало свои пункты.
    fn items(&mut self, mut request: Request, text: &[u8]) {
        let [window, spot, how, field] = request.arg();
        if how & SHELL_MENU_LIST != 0 {
            return self.list(request, text, window, (spot, field), how & SHELL_MENU_MORE != 0);
        }
        let now = os::clock_us();
        // Обычный случай: меню просили правой кнопкой или клавишей, и окно отвечает на вопрос экрана.
        // Клавишей — на месте, которое назвало окно, считая от его угла; мышью — у самого указателя, что бы окно ни назвало.
        let asked = self.waiting.take_if(|waiting| waiting.window == window).map(|waiting| match (waiting.at, waiting.by_key) {
            ((x, y), true) => (x + i32::from(spot as i16), y + ((spot as i32) >> 16)),
            (at, false) => at,
        });
        let primary = asked.is_some();
        // Продолжение: окну только что сказали, какой его пункт выбран, и оно отвечает следующим меню — на то же место.
        let next = self.chain.take_if(|(asked, _, _, until)| *asked == window && now < *until).map(|(_, x, y, _)| (x, y));
        let Some(at) = asked.or(next) else {
            let _ = request.refuse(Error::TIMEOUT);
            return;
        };
        let (Some(sender), Ok(text)) = (request.take_sender(), core::str::from_utf8(text)) else {
            let _ = request.refuse(Error::BAD_VALUE);
            return self.menu_at(at.0, at.1, window);
        };
        let mut lines = text.lines();
        // Перед заголовком окно может назвать его значок: имя значка, табуляция, слова. Не назвало — значок самого окна.
        let eye: icons::Icon = self.facts.windows.iter().find(|one| one.number == window).map_or(&icons::VIEW, |one| widgets::window_icon(one));
        let first = lines.next().unwrap_or("");
        let (icon, title) = match first.split_once('\t') {
            Some((name, title)) => (icons::named(name).unwrap_or(eye), title),
            None => (eye, first),
        };
        let mut rows = rows_of(lines, icons::MORE);
        // К пунктам самого окна добавляются общие для любого окна — «Свернуть» и «Закрыть», как в меню консоли (решение
        // пользователя 27.12.2026). Во вложенном меню (продолжении) они лишние.
        if primary {
            let mut usual = self.window_rows(window);
            if let Some(first) = usual.first_mut() {
                first.apart = !rows.is_empty();
            }
            rows.extend(usual);
        }
        self.menu(at, icon, title.into(), rows);
        self.placed = Some((window, at.0, at.1));
        let number = self.asked_by(sender, window, false);
        let _ = request.reply(0, [number, 0, 0, 0], &[]);
    }
    /// Кому сказать, что выбрал человек. `again` — у того же списка сменились строки. Ответ: номер меню.
    fn asked_by(&mut self, sender: Sender, window: u32, again: bool) -> u32 {
        let before = self.chooser.take();
        let number = match &before {
            Some(before) if again => before.number,
            _ => {
                self.menus = self.menus.wrapping_add(1);
                Chooser::closed(before);
                self.menus
            }
        };
        self.chooser = Some(Chooser { sender, window, number });
        number
    }
    fn menu(&mut self, at: (i32, i32), icon: icons::Icon, title: String, mut rows: Vec<Row>) {
        // Вызов «Пуска» есть в любом меню — кроме того, что открыто поверх самого «Пуска».
        if !self.in_start {
            let below = rows.last().is_some_and(|row| row.act != Act::Opened); // список открытых и «Пуск» — одна группа
            rows.push(Row { apart: below, keys: "Win".into(), ..Row::new(&icons::MENU, self.words.say("start"), Act::Start) });
        }
        self.open(Popup::Menu { title, icon, rows, x: at.0, y: at.1 }, None);
    }
    fn menu_at(&mut self, x: i32, y: i32, window: u32) {
        if let Some(window) = self.facts.windows.iter().find(|w| w.number == window) {
            // В заголовке — значок самого окна, а не общий «глаз».
            let (title, icon) = (window.title.clone(), widgets::window_icon(window));
            let rows = self.window_rows(window.number);
            return self.menu((x, y), icon, title, rows);
        }
        let say = |key| self.words.say(key);
        let mut rows = vec![
            Row::new(&icons::FOLDER, say("menu.files"), Act::Files(self.folder.clone())),
            Row::new(&icons::RESTART, say("menu.refresh"), Act::Refresh),
            Row::new(&icons::TUNE, say("menu.desk.set"), Act::Option("desk")),
        ];
        rows.extend(self.opened_row());
        self.menu((x, y), &icons::VIEW, say("menu.desk").into(), rows);
    }
    /// Свёрнутых окон на столе не видно: из меню стола и кнопки «Пуск» к ним можно вернуться (решение пользователя 28.12.2026).
    fn opened_row(&self) -> Option<Row> {
        self.facts.windows.iter().any(|window| window.hidden).then(|| {
            let text = format!("{} ({})", self.words.say("menu.opened"), self.facts.windows.len());
            Row { apart: true, ..Row::new(&icons::WINDOW, &text, Act::Opened) }
        })
    }
    fn window_rows(&self, number: u32) -> Vec<Row> {
        let say = |key| self.words.say(key);
        let hidden = self.facts.windows.iter().any(|window| window.number == number && (window.hidden || !window.front));
        let mut rows = Vec::new();
        if hidden {
            rows.push(Row::new(&icons::VIEW, say("menu.show"), Act::Raise(number)));
        }
        // Свёрнутый плеер: его кнопки доступны и с клавиатуры.
        if self.facts.song().is_some_and(|song| song.window == number) && !self.facts.playing_open {
            rows.push(Row::new(&icons::APP_MUSIC, say("playing"), Act::Playing));
        }
        if self.facts.windows.iter().any(|window| window.number == number && !window.hidden) {
            rows.push(Row { keys: "Win+↓".into(), ..Row::new(&icons::MINIMIZE, say("menu.hide"), Act::Hide(number)) });
        }
        // Справа — клавиши, которыми то же делается без меню: так их запоминают (решение пользователя 27.12.2026).
        rows.push(Row { danger: true, keys: "Alt+F4".into(), ..Row::new(&icons::CLOSE, say("menu.close"), Act::Shut(number)) });
        rows
    }
    /// Меню виджета, над которым нажали правую кнопку.
    fn widget_menu(&mut self, at: (i32, i32), act: Option<Act>, owner: Owner) {
        let say = |key| self.words.say(key);
        match act {
            Some(Act::Window(number)) => self.menu_at(at.0, at.1, number),
            Some(Act::Playing | Act::Track(_)) => self.menu_at(at.0, at.1, self.facts.song().map_or(0, |song| song.window)),
            Some(Act::Calendar) => {
                let title = self.facts.now.as_ref().map_or(String::new(), |now| widgets::date(&self.words, "date.middle", now));
                self.menu(at, &icons::INFO, title, vec![Row::new(&icons::CALENDAR, say("menu.calendar"), Act::Calendar), self.tab("time")]);
            }
            Some(Act::NextLanguage) => {
                let now = self.facts.side.language.to_lowercase();
                let row = |one: os::input::Layout| Row::new(if one.mark == now { &icons::TICK } else { &icons::KEYBOARD }, &one.name, Act::Speak(one.number));
                let mut rows: Vec<Row> = self.sides.languages().into_iter().map(row).collect();
                rows.push(Row { apart: true, ..self.tab("language") });
                self.menu(at, &icons::KEYBOARD, say("input").into(), rows);
            }
            // Виджет передачи: над ним самим и над его стрелкой на панели.
            _ if owner == Owner::Flow || matches!(act, Some(Act::Traffic(_))) => {
                let shown = self.traffic.shown();
                let icon = if shown { &icons::MINIMIZE } else { &icons::VIEW };
                let turn = Row::new(icon, say(self.traffic.turn(shown)), Act::Traffic(shown));
                self.menu(at, &icons::NETWORK, say("flow.title").into(), vec![turn, Row::new(&icons::NETWORK, say("net"), Act::Networks)]);
            }
            _ if owner == Owner::Note => {
                let Some(name) = self.guard.client().map(|client| self.called(client)) else { return };
                let mut rows = vec![Row::new(&icons::TICK, say("guard.allow"), Act::Permit), Row::new(&icons::MINIMIZE, say("guard.hide"), Act::Unguard)];
                rows.push(Row { apart: true, ..Row::new(&icons::GEAR, say("guard.rules"), Act::Option("access.apps")) });
                self.menu(at, &icons::NETWORK, name, rows);
            }
            Some(Act::Weather) => {
                let place = self.facts.side.weather.and_then(|weather| weather.report).map(|report| os::weather::text(&report.place));
                let rows = vec![
                    Row::new(&icons::PARTLY, say("weather.forecast"), Act::Weather),
                    Row::new(&icons::UPDATE, say("weather.refresh"), Act::AskWeather),
                    Row { act: Act::Option("weather.place"), ..self.tab("time") },
                ];
                self.menu(at, &icons::PARTLY, place.unwrap_or_else(|| say("weather").into()), rows);
            }
            Some(Act::Sound) => {
                let Some(sound) = &self.facts.side.sound else { return };
                let rows = vec![
                    Row::new(&icons::SOUND, say("sound"), Act::Sound),
                    Row::new(&icons::CLOSE, say(if sound.muted { "menu.loud" } else { "sound.mute" }), Act::Mute(!sound.muted)),
                    self.tab("sound"),
                ];
                self.menu(at, widgets::sound_icon(sound), sound.name.clone(), rows);
            }
            Some(Act::Option("bluetooth")) => {
                // Выключен — предлагаем включить, включён — выключить.
                let switch = if self.facts.side.air.is_none() {
                    Row::new(&icons::BLUETOOTH, say("menu.air.on"), Act::Set("bluetooth.on", "1".into()))
                } else {
                    Row::new(&icons::CLOSE, say("menu.air.off"), Act::Set("bluetooth.on", "0".into()))
                };
                let rows = vec![self.tab("bluetooth"), switch];
                self.menu(at, &icons::BLUETOOTH, "Bluetooth".into(), rows);
            }
            Some(Act::Networks) => {
                let on = self.facts.wifi.state != WIFI_OFF;
                let rows = vec![
                    Row::new(&icons::NETWORK, say("menu.net"), Act::Networks),
                    Row::new(&icons::WIFI0, say(if on { "menu.wifi.off" } else { "menu.wifi.on" }), Act::Switch(!on)),
                    self.tab("network"),
                ];
                self.menu(at, widgets::wifi_icon(&self.facts.wifi), say("net").into(), rows);
            }
            Some(Act::Start) => {
                let mut rows = vec![Row::new(&icons::GEAR, say("settings"), Act::Settings)];
                rows.extend(self.opened_row());
                self.menu(at, &icons::MENU, say("start").into(), rows);
            }
            Some(Act::Open(path) | Act::Play(path)) => {
                let (icon, title, rows) = self.shortcut_rows(path);
                self.menu(at, icon, title, rows);
            }
            Some(Act::Fold(group)) => {
                let folded = self.shelf.folded(&group);
                let (icon, key) = if folded { (&icons::DOWN, "menu.unfold") } else { (&icons::RIGHT, "menu.fold") };
                let mut rows = vec![Row::new(icon, say(key), Act::Fold(group.clone()))];
                if group != shelf::LAST && self.grows(Kind::Groups) {
                    rows.push(self.pin_row(&group));
                }
                if group.starts_with('=') {
                    rows.push(Row { apart: true, ..Row::new(&icons::RENAME, say("menu.rename"), Act::Rename(group.clone())) });
                    rows.push(Row::new(&icons::CLOSE, say("menu.disband"), Act::Disband(group.clone())));
                }
                self.menu(at, os::passport::theme_icon(&group), shelf::title(&self.words, &group), rows);
            }
            Some(Act::Group(group)) => {
                let rows = vec![Row::new(&icons::LIST, say("menu.group"), Act::Group(group.clone())), self.pin_row(&group)];
                self.menu(at, os::passport::theme_icon(&group), shelf::title(&self.words, &group), rows);
            }
            Some(Act::Icon(number)) => {
                let Some(item) = self.facts.icons.get(number) else { return };
                let (icon, title, path) = (item.icon(), item.title(&self.words), item.path.clone());
                let mut rows = vec![Row::new(icon, say(if item.runs() { "menu.start" } else { "menu.open" }), Act::Open(path.clone()))];
                // На дисках библиотеки ссылки выглядят как файлы и папки приложений.
                if item.info.link || places::on_shelf(&path) && (!item.info.folder || item.app().is_some()) {
                    rows.push(Row::new(&icons::FOLDER, say("menu.locate"), Act::Locate(path.clone())));
                }
                if item.info.folder && item.app().is_none() {
                    rows.push(Row::new(&icons::VIEW, say("menu.here"), Act::Set("shell.folder", path)));
                } else if item.picture() {
                    rows.push(Row::new(&icons::PICTURE, say("menu.wall"), Act::Set("shell.wallpaper", path)));
                } else if item.runs() {
                    rows.push(Row::new(&icons::APPS, say("menu.shelve"), Act::Shelve(path)));
                }
                self.facts.chosen = Some(number);
                self.menu(at, icon, title, rows);
            }
            Some(act @ (Act::Files(_) | Act::Console | Act::Commander | Act::Music | Act::Option(_))) => {
                let name = match act {
                    Act::Files(_) => "files",
                    Act::Console => "console",
                    Act::Commander => "wc",
                    Act::Music => "music",
                    _ => "settings",
                };
                let (icon, key, _) = widgets::program(name);
                self.menu(at, icon, say(key).into(), vec![Row::new(icon, say("menu.open"), act)]);
            }
            // Подложка: меню панели. Свободное место между значками — меню стола.
            _ if matches!(owner, Owner::Plant(_)) => {
                let rows = vec![Row::new(&icons::TUNE, say("menu.desk.set"), Act::Option("desk"))];
                self.menu(at, &icons::VIEW, say("menu.desk").into(), rows);
            }
            _ => self.menu_at(at.0, at.1, 0),
        }
    }

    /// Меню программы «Пуска» или файла, который нашёлся поиском.
    fn shortcut_rows(&self, path: String) -> (icons::Icon, String, Vec<Row>) {
        let say = |key| self.words.say(key);
        let name = path.rsplit('/').next().unwrap_or("");
        let home = Row::new(&icons::FOLDER, say("menu.where"), Act::Reveal(path.clone()));
        let Some(app) = self.shelf.app(&path) else {
            let item = self.facts.icons.iter().find(|item| item.path == path);
            let (icon, title) = item.map_or((icon_of(name, false), name.into()), |item| (item.icon(), item.title(&self.words)));
            return (icon, title, vec![Row::new(icon, say("menu.open"), Act::Open(path.clone())), home]);
        };
        let place = self.shelf.place(&path);
        let mut rows = vec![Row::new(&icons::PLAY, say("menu.start"), Act::Play(path.clone()))];
        if place == Place::Here && app.disk() {
            rows.push(Row::new(&icons::TUNE, say("menu.tune"), Act::Tune(path.clone())));
        }
        match place {
            Place::Here => rows.push(home),
            _ => rows.push(Row::new(&icons::SEARCH, say("menu.hunt"), Act::Hunt(path.clone()))),
        }
        // Есть ли с чем сверить, говорит служба programs: она одна знает, какому адресу верить. Не с чем — и пункта нет.
        if place == Place::Here && self.shelf.papers(&path).is_some_and(|papers| !papers.get("check").is_empty()) {
            rows.push(Row::new(&icons::TICK, say("check.do"), Act::Verify(path.clone())));
        }
        rows.push(Row::new(&icons::MOVE, say("menu.regroup"), Act::Regroup(path.clone())));
        let away = if place == Place::Gone { Act::Forget(path.clone()) } else { Act::Away(path.clone()) };
        rows.push(Row { apart: true, ..Row::new(&icons::CLOSE, say("menu.away"), away) });
        (app.icon(), self.shelf.name(&self.words, app), rows)
    }
    fn pin_row(&self, group: &str) -> Row {
        let pinned = self.shelf.pinned(group);
        Row::new(if pinned { &icons::CLOSE } else { &icons::DESKTOP }, self.words.say(if pinned { "menu.unpin" } else { "menu.pin" }), Act::Pin(group.into()))
    }
    /// Растёт ли в саду такой виджет: предлагать то, чего не будет видно, незачем.
    fn grows(&self, kind: Kind) -> bool {
        Garden::read(&self.text, &self.hide, "", |_| ()).0.iter().any(|plant| plant.kind == kind)
    }

    /// Пункт меню, который открывает вкладку «Настроек».
    fn tab(&self, name: &'static str) -> Row {
        let tab = &options::TABS[options::place(name).map_or(0, |(tab, _)| tab)];
        Row::new(&icons::GEAR, &format!("{}: {}", self.words.say("settings"), self.options.say(tab.title)), Act::Option(tab.name))
    }

    // ---- Сделанное другими потоками ----

    fn done(&mut self, done: Done) {
        self.dirty = true;
        match done {
            Done::Blocked(job, info) => {
                let title = match &job {
                    Job::Start(_) => {
                        // Запуск мог быть отменён, пока рабочий поток узнавал владельца диска.
                        self.launching = None;
                        if !matches!(self.popup, Some(Popup::Loading(_))) {
                            return;
                        }
                        self.shut();
                        "evo"
                    }
                    Job::Commander(_) => "wc",
                    Job::Core(_) => "core",
                    _ => "evo",
                };
                if let Err(error) = self.interrupt.show(&self.screen, self.words, title, job, info) {
                    self.done(Done::Failed("error.start", format!("{error}")));
                }
            }
            Done::Desktop(folder, items) if folder == self.folder => {
                self.facts.trouble = items.is_err();
                self.facts.icons = items.unwrap_or_default();
                self.facts.chosen = None;
                self.paper(true, false); // диски сменились: картинка могла найтись
                if self.lost.is_some() || self.shelf.has_pins() || matches!(self.popup, Some(Popup::Start { .. })) {
                    self.rescan(); // и программы тоже
                }
            }
            Done::Desktop(..) => {}
            Done::Census(census) => {
                // Диски ещё обходят: спросим снова, пока «Пуск» открыт.
                self.recount = census.looking.then(|| os::clock_us() + 700_000);
                (self.census, self.dirty) = (census, true);
            }
            Done::Apps(apps, places, papers) => {
                self.shelf.seen(apps, places, papers);
                if let Some(file) = self.unopened.take() {
                    self.open_with(file, 0, None);
                }
                self.shelved();
                // Диск, которого ждали, вставили.
                if let Some((app, _, open)) = self.lost.take_if(|(app, waits, _)| *waits && self.shelf.here(&app.path)) {
                    self.shut();
                    DISKS.give(again(app.path, open));
                }
            }
            Done::Looked(wish) => self.launch(wish),
            Done::With(file) => self.open_with(file, 0, None),
            Done::View { path, name, app } => self.view(path, name, app),
            Done::Video(pid, path) => {
                if !self.readers.iter_mut().any(|r| r.name == "video" && r.process == pid && r.offer(&path)) {
                    // Берём только последнее открытие до SHELL_FILES. Пустая команда
                    // «поднять окно» не должна отменять уже полученный путь.
                    if !path.is_empty() || self.pending_video.as_ref().is_none_or(|(old, _)| *old != pid) {
                        self.pending_video = Some((pid, path));
                    }
                }
            }
            Done::Tuned(Wish { mut app, lost, .. }) => {
                if let Some(known) = self.shelf.app(&app.path) {
                    app.choice = known.choice;
                }
                self.open(Popup::Ask(Ask { what: What::Tune, app, lost, ..Ask::default() }), None);
            }
            Done::Chosen(app) if self.shelf.shows(&app.path) => self.group_of(app),
            Done::Chosen(app) => {
                let group = app.theme().into();
                self.open(Popup::Ask(Ask { what: What::Add, app, add: true, group, ..Ask::default() }), None);
            }
            Done::Refused(trouble) => {
                if self.launching.take().is_some() && matches!(self.popup, Some(Popup::Loading(_))) {
                    self.shut();
                }
                if let Some((key, more)) = trouble {
                    self.done(Done::Failed(key, more));
                }
            }
            Done::Unsaved(again, disk) => {
                let watched = matches!(self.popup, Some(Popup::Loading(_)));
                if self.launching.take().is_some() && !watched {
                    return; // загрузку уже отменили
                }
                let lines = ["unsaved.disk", "unsaved.lost"].map(|key| with(&self.words, key, &places::disk_title(&self.words, &format!("/{disk}"), "")));
                let buttons = vec![("doubt.start", Act::Anyway), ("cancel", Act::Close)];
                let title = self.words.say("unsaved.title").into();
                self.open(Popup::Message { icon: &icons::WARNING, title, lines: lines.into(), buttons, ready: false }, None);
                self.unsaved = Some(again);
            }
            Done::Started(app, group) => {
                if self.launching.take().is_some() && matches!(self.popup, Some(Popup::Loading(_))) {
                    self.shut();
                }
                self.shelf.started(&self.settings, &app, group.as_deref());
                self.shelved();
            }
            Done::Absent(path, place, open) => match self.shelf.app(&path).cloned() {
                Some(app) if place == Place::NoDisk => self.absent(app, place, open),
                Some(app) => DISKS.give(Job::Near(app, open)),
                None => self.trouble(vec![self.words.say(if place == Place::NoDisk { "error.media" } else { "error.lost" }).into(), path]),
            },
            Done::Lost(app, open) => self.absent(app, Place::Gone, open),
            Done::Verified(path, end) => self.verified(path, end),
            Done::Moved(step) => DISKS.give(Job::Records(step)),
            Done::Records(step, false) => self.moved(step),
            Done::Records(step, true) => {
                let name = App { path: step.from.clone(), ..App::default() };
                let title = with(&self.words, "records.title", name.name());
                let lines = vec![format!("{} {}", self.words.say("lost.was"), whereabouts(&self.words, &step.from)), self.words.say("records.text").into()];
                let buttons = vec![("records.move", Act::Carry(step.clone())), ("records.leave", Act::Leave(step))];
                self.open(Popup::Message { icon: &icons::FOLDER, title, lines, buttons, ready: true }, None);
            }
            Done::Hunt(number, step) => {
                let Some(Popup::Hunt(hunt)) = self.popup.as_mut().filter(|popup| matches!(popup, Popup::Hunt(hunt) if hunt.number == number)) else { return };
                match step {
                    Step::At(folder) => hunt.now = Some(folder),
                    Step::Found(hit) => {
                        // Та же самая — выше других версий.
                        let at = if hit.same { hunt.hits.iter().take_while(|other| other.same).count() } else { hunt.hits.len() };
                        hunt.hits.insert(at, hit);
                    }
                    Step::Over => {
                        hunt.now = None;
                        let mut same = hunt.hits.iter().filter(|hit| hit.same);
                        if let (Some(only), None) = (same.next(), same.next()) {
                            let path = only.path.clone();
                            self.act(Act::Take(path), None);
                        }
                    }
                }
            }
            Done::Failed(key, more) => {
                os::warn!("{key}: {more}");
                self.trouble(vec![self.words.say(key).into(), more]);
            }
            Done::DiskBusy(message) => {
                let mut lines = message.lines();
                let title = lines.next().unwrap_or_default().into();
                self.warning(title, lines.map(String::from).collect());
            }
            Done::Shares(shares, address, host) => {
                self.facts.shares = shares;
                self.facts.address = address;
                self.facts.host = host;
            }
            Done::Update(answer) => {
                if let Some(version) = answer {
                    self.daily = os::clock_us() + 24 * HOUR;
                    let told = self.settings.get("update.told").unwrap_or_default();
                    self.offer = Some(version).filter(|version| !version.is_empty() && *version != told);
                }
            }
            // Служба занята: пробует новую версию ОС или ещё дописывает ядро. Спросим через две секунды.
            Done::Core(None) => self.core.ask = true,
            Done::Core(Some((what, written, good))) => {
                self.core.other = what == UPDATE_TANG_OTHER;
                if self.core.written.replace(written).is_some_and(|before| before != written) {
                    self.core.told = Some(good);
                }
            }
            Done::Networks(list) => {
                if let Some(Popup::Networks(networks)) = &mut self.popup {
                    networks.scanning = false;
                    networks.list = list.unwrap_or_default();
                }
            }
            Done::Joined(why) => {
                self.air();
                let Some(Popup::Networks(networks)) = &mut self.popup else { return };
                networks.joining = false;
                networks.why = why;
                if why == 0 {
                    self.act(Act::Networks, None);
                }
            }
        }
    }
}
