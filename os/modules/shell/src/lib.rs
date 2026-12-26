//! Служба shell — оболочка: рабочий стол с виджетами, «Пуск», меню и вопросы пользователю.
//!
//! ЧТО ГДЕ. `garden.rs` — дерево виджетов: кто на ком стоит и где. `widgets.rs` — как виджет выглядит. `start.rs` — «Пуск» и поиск.
//! `shelf.rs` — ярлыки программ и их группы. `ask.rs` — окна о программах: первый запуск, выбор группы, поиск; ищет `hunt.rs`. `play.rs` — что в них
//! своего у игр самой Evo.
//! `popup.rs` — меню, календарь, громкость, сети, сообщения. `sides.rs` — связь со звуком, языком ввода и Bluetooth. `canvas.rs` — рисунок с местами, на которые можно нажать. `work.rs` — долгие дела в других потоках.
//! `wall.rs` — обои. Здесь — главный поток: события, что от них меняется, и листы на экране.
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
use ask::{Ask, Hunt, What, whereabouts, with};
use canvas::{Act, Canvas, Zone};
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
    screen::*,
    settings::{News, Settings},
    time::{Clock, Date},
    ui::Line,
    words::{Language, Words},
};
use play::Loading;
use popup::{Extra, Form, Networks, Popup, Row, To};
use shelf::{App, Place, Shelf};
use sides::Sides;
use start::View;
use wall::WALL;
use widgets::{Facts, Wifi};
use work::{AIR, DISKS, Done, Job, Wish};

mod ask;
mod canvas;
mod garden;
#[path = "../../common/hex.rs"]
mod hex;
mod hunt;
#[path = "../../common/options.rs"]
mod options;
#[path = "../../common/places.rs"]
mod places;
mod play;
mod popup;
mod shelf;
mod sides;
mod start;
#[path = "../../common/tree.rs"]
mod tree;
mod wall;
mod widgets;
mod work;

os::program!(main);

static LANGUAGES: [Language; 3] = [
    Language { mark: "en", name: "English", words: include_str!("../words/en.txt") },
    Language { mark: "ru", name: "Русский", words: include_str!("../words/ru.txt") },
    Language { mark: "it", name: "Italiano", words: include_str!("../words/it.txt") },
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
}
#[derive(Clone, Copy, PartialEq, Debug)]
enum Owner {
    Plant(usize),
    /// Столбик значков: растение-папка и место столбика по x.
    Icons(usize, i32),
    Popup,
}

struct Shell {
    screen: Screen,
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
    lost: Option<(App, bool)>,
    /// Окно спросили о его пунктах меню: где нажали, номер окна и до какого времени ждать.
    waiting: Option<(i32, i32, u32, u64)>,
    /// Кому сказать, какой из его пунктов выбрали, и его окно.
    chooser: Option<(Sender, u32)>,
    /// Игра Evo грузится: когда в последний раз смотрели, сколько осталось.
    launching: Option<u64>,
    dirty: bool,
    looked: u64,
    minute: u64,
    /// Когда спросить о новой версии ОС и та, о которой пора сказать.
    daily: u64,
    offer: Option<String>,
}
/// Первый раз — когда сеть, скорее всего, уже есть. Не вышло — через час.
const FIRST_CHECK: u64 = 60_000_000;
const HOUR: u64 = 3_600_000_000;

fn main() -> Result {
    let (port, air, time, view) = (Port::new()?, Port::new()?, Port::new()?, Port::new()?);
    let calls = Port::serve("shell")?;
    let settings = Settings::open()?;
    let news = News::new(&settings, &["shell.", "screen.", "clock.", "explorer.system"])?;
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
    let mut shell = Shell {
        screen,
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
        waiting: None,
        chooser: None,
        launching: None,
        dirty: true,
        looked: 0,
        minute: 0,
        daily: os::clock_us() + FIRST_CHECK,
        offer: None,
    };
    shell.choose();
    if shell.shelf.has_pins() {
        shell.rescan(); // кто в группах, которые стоят на панели
    }
    shell.air();
    shell.side();
    shell.raise();
    let mut buffer = vec![0; PROGRAMS_PATH_SIZE as usize];
    loop {
        let mut wait = shell.pause();
        // Всё, что уже пришло, — одним рисунком.
        for _ in 0..64 {
            let (from, message) = match os::receive_any(&mut buffer, wait) {
                Err(_) => break,
                Ok(got) => got,
            };
            wait = Duration::ZERO;
            if news.hears(&shell.settings, from, &message) {
                shell.choose();
                continue;
            }
            if shell.sides.hears(from, &message) {
                shell.side();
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
                Message::Request(request, path) if from == calls.id() => {
                    let path = core::str::from_utf8(path).ok().filter(|path| path.starts_with('/')).map(String::from);
                    let _ = match path {
                        _ if !matches!(request.code(), SHELL_OPEN | SHELL_ADD) => request.refuse(Error::NO_OPERATION),
                        _ if !request.has_right("programs") => request.refuse(Error::DENIED),
                        None => request.refuse(Error::BAD_VALUE),
                        Some(path) => {
                            DISKS.give(if request.code() == SHELL_ADD { Job::Look(path) } else { Job::Open(path, false) });
                            request.reply(0, [0; 4], &[])
                        }
                    };
                }
                _ => {}
            }
        }
        for done in DISKS.take().into_iter().chain(AIR.take()).chain(HUNT.take()) {
            shell.done(done);
        }
        for done in WALL.take() {
            shell.papered(done);
        }
        shell.tick();
        shell.refresh();
    }
}

impl Shell {
    // ---- Время и состояние ----

    /// Сколько можно спать: до следующей минуты, до следующего взгляда на диски, а пока идёт долгое дело — недолго.
    fn pause(&self) -> Duration {
        if DISKS.busy() || AIR.busy() || WALL.busy() || HUNT.busy() || self.waiting.is_some() {
            return Duration::from_millis(30);
        }
        let now = os::clock_us();
        Duration::from_micros((self.looked + 2_000_000).min(self.minute.max(now)).saturating_sub(now).max(1000))
    }
    fn tick(&mut self) {
        self.follow();
        let now = os::clock_us();
        if now >= self.minute {
            let local = self.clock.as_ref().and_then(Clock::now);
            self.facts.now = local.map(|now| Date::of(now.seconds.saturating_add_signed(now.zone)));
            // Времени ещё нет — спросим через секунду, иначе — когда сменится минута.
            let left = local.map_or(1_000_000, |now| u64::from(60 - now.seconds % 60) * 1_000_000 - u64::from(now.microseconds));
            self.minute = now + left.max(20_000);
            self.dirty = true;
        }
        if let Some((x, y, window, _)) = self.waiting.take_if(|(.., until)| now >= *until) {
            self.menu_at(x, y, window); // окно молчит — обычное меню
        }
        if now >= self.looked + 2_000_000 {
            self.looked = now;
            if matches!(self.popup, Some(Popup::Networks(_))) {
                AIR.give(Job::Shares);
            }
            DISKS.give(Job::Desktop(self.folder.clone(), false));
            if self.lost.as_ref().is_some_and(|(_, waits)| *waits) {
                self.rescan(); // не вставили ли диск, которого ждём
            }
            self.air();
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
    }
    /// Громче или тише. Прибавили — значит, хотят услышать.
    fn volume(&mut self, value: i32) {
        let Some(sound) = &mut self.facts.side.sound else { return };
        let value = value.clamp(0, 100);
        let louder = sound.muted && value > sound.volume;
        if value != sound.volume || louder {
            self.sides.volume(Some(value), louder.then_some(false));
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
        let system = self.value("explorer.system", "no") == "yes";
        if work::SYSTEM.swap(system, Ordering::AcqRel) != system || folder != self.folder {
            self.folder = folder;
            self.facts.icons.clear();
            self.facts.chosen = None;
            DISKS.give(Job::Desktop(self.folder.clone(), true));
        }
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
        let own = || Files::open().and_then(|files| files.read(name)).ok().and_then(|bytes| String::from_utf8(bytes).ok());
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
        self.state = state;
        self.sheets.clear(); // прежних листов уже нет
        self.edges = [-1; 4]; // таких не бывает: назовём и нулевые
        self.over = None;
        self.held = None;
        if state.is_some() {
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
            if loud {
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
                }
            }
        }
        self.text = text;
        if let Some(popup) = self.popup.take() {
            let extra = |from| Extra { shelf: &self.shelf, options: &self.options, from, size: (state.width, state.height) };
            let mut canvas = Canvas::new(&self.screen, self.look, &self.words, self.pick);
            // Плита, которая лежит ниже, только видна: нажать на неё нельзя.
            if let Some((low, from)) = &self.back {
                let mut under = Canvas::new(&self.screen, self.look, &self.words, None);
                self.under = low.draw(&mut under, &self.facts, &extra(*from));
                canvas.steps = under.steps;
            }
            self.plate = popup.draw(&mut canvas, &self.facts, &extra(self.from));
            let (steps, zones, floor) = (canvas.steps, canvas.zones, popup.floor());
            self.popup = Some(popup);
            alive.push(Owner::Popup);
            let fresh = !self.sheets.iter().any(|sheet| sheet.owner == Owner::Popup);
            self.show(Owner::Popup, floor, Rect::new(0, 0, state.width, state.height), steps, zones);
            if fresh && let Some(sheet) = self.sheets.iter().find(|sheet| sheet.owner == Owner::Popup) {
                let _ = self.screen.keys(sheet.number);
            }
        }
        let screen = &self.screen;
        self.sheets.retain(|sheet| {
            let stays = alive.contains(&sheet.owner);
            if !stays {
                let _ = screen.close(sheet.number);
            }
            stays
        });
    }
    /// Нарисовать лист, если он изменился; нет его — завести.
    fn show(&mut self, owner: Owner, floor: i32, at: Rect, steps: Steps, zones: Vec<Zone>) {
        let place = match self.sheets.iter().position(|sheet| sheet.owner == owner) {
            Some(place) => place,
            None => {
                let Ok(number) = self.screen.sheet(floor, at, &self.port) else { return self.raise_later() };
                self.sheets.push(Sheet { number, owner, at, steps: Steps::new(), zones: Vec::new(), hand: false });
                self.sheets.len() - 1
            }
        };
        let sheet = &mut self.sheets[place];
        if (sheet.at != at || sheet.steps != steps) && self.screen.show(sheet.number, at, &steps).is_ok() {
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
                self.paper(false, false); // окно закрылось — обоям могло хватить места
            }
            Input::Start => self.act(Act::Start, None),
            Input::Menu(x, y, window, true) => self.waiting = Some((x, y, window, os::clock_us() + 500_000)),
            Input::Menu(x, y, window, false) => self.menu_at(x, y, window),
            Input::Left(number) => {
                if self.over.is_some_and(|(over, ..)| over == number) {
                    self.over = None;
                    self.dirty = true;
                }
            }
            Input::Mouse(mouse) => self.mouse(mouse),
            Input::Key(key) if key.down => self.key(key),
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
        self.over = Some((mouse.number, mouse.x, mouse.y));
        if owner == Owner::Popup {
            if place.is_some() && place != self.pick {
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
        if mouse.released(2) && (owner != Owner::Popup || matches!(self.popup, Some(Popup::Start { .. })) && self.plate.has(mouse.x, mouse.y)) {
            self.context(global, act, owner);
        }
    }
    /// Меню того, над чем нажали правую кнопку. «Пуск» остаётся виден под своим.
    fn context(&mut self, at: (i32, i32), act: Option<Act>, owner: Owner) {
        let under = self.popup.take().map(|popup| (popup, self.from));
        self.widget_menu(at, act, owner);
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
        if matches!(key.code, INPUT_KEY_ENTER | INPUT_KEY_PAD_ENTER | INPUT_KEY_LEFT | INPUT_KEY_RIGHT | INPUT_KEY_UP | INPUT_KEY_DOWN | INPUT_KEY_TAB) {
            self.refresh(); // буквы могли прийти только что: Enter относится к тому, что найдено по ним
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
            INPUT_KEY_SPACE if matches!(popup, Popup::Ask(_) | Popup::Message { .. } | Popup::Hunt(_) | Popup::Loading(_) | Popup::Menu { .. }) => {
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
        if let Some(Popup::Start { view, query, top }) = &mut self.popup {
            let last = start::hidden(&self.words, &self.options, &self.facts, &self.shelf, size, query, *view);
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
        self.from = from;
        self.pick = None;
        self.dirty = true;
    }
    /// Закрыть всё.
    fn shut(&mut self) {
        self.quit();
        self.popup = None;
        self.pick = None;
        self.back = None;
        self.drop_sheets(true);
        let _ = self.screen.keys(0);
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
        (self.lost, self.chooser) = (None, None);
        if matches!(self.popup, Some(Popup::Hunt(_))) {
            hunt::stop();
        }
    }
    /// Что-то не вышло: сказать об этом.
    fn trouble(&mut self, lines: Vec<String>) {
        let title = self.words.say("error.title").into();
        self.open(Popup::Message { icon: &icons::WARNING, title, lines, buttons: vec![("ok", Act::Close)], ready: true }, None);
    }
    /// Где стоит кнопка «Пуск»: из неё он и растёт.
    fn start_button(&self) -> Option<Rect> {
        self.sheets.iter().find(|sheet| matches!(sheet.owner, Owner::Plant(_)) && sheet.zones.iter().any(|zone| zone.act == Act::Start)).map(|sheet| sheet.at)
    }
    fn act(&mut self, act: Act, from: Option<Rect>) {
        // Плита своё дело сделала — уходит. Остаются те, где человек, скорее всего, нажмёт ещё раз.
        let menu = matches!(self.popup, Some(Popup::Menu { .. }));
        let stays = !menu
            && matches!(
                act,
                Act::Applications
                    | Act::Settings
                    | Act::Opened
                    | Act::Set(..)
                    | Act::Month(_)
                    | Act::Switch(_)
                    | Act::Network(_)
                    | Act::Join
                    | Act::Share(..)
                    | Act::Field(_)
                    | Act::Networks
                    | Act::Start
                    | Act::Calendar
                    | Act::Volume(_)
                    | Act::Mute(_)
                    | Act::Fold(_)
                    | Act::Tick
                    | Act::Pick(_)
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
        let (mut chooser, mut back, mut lost) = (None, None, None);
        if !stays && self.popup.is_some() {
            (chooser, back, lost) = (self.chooser.take(), self.back.take(), self.lost.take());
            // После этого человек, скорее всего, захочет посмотреть, что вышло, или сделать ещё что-нибудь в том же «Пуске».
            let returns = matches!(act, Act::Close | Act::Fold(_) | Act::Pin(_) | Act::Away(_) | Act::Forget(_) | Act::Disband(_));
            match back.take_if(|_| returns) {
                Some((popup, from)) => self.open(popup, from),
                None if back.is_some() && matches!(act, Act::Regroup(_) | Act::Rename(_)) => {} // вопрос встанет поверх «Пуска»
                None => self.shut(),
            }
        }
        match act {
            Act::Close | Act::Icon(_) => {}
            Act::Item(number) => {
                if let Some((sender, window)) = chooser {
                    let _ = sender.post(SHELL_EV_CHOICE, [window, number, 0, 0]);
                }
            }
            Act::Start if matches!(self.popup, Some(Popup::Start { .. })) => self.shut(),
            Act::Start if matches!(self.popup, Some(Popup::Language | Popup::Loading(_))) => {}
            Act::Start => {
                self.rescan();
                self.open(Popup::Start { view: View::Programs, query: String::new(), top: 0 }, self.start_button());
            }
            Act::Applications => self.open(Popup::Start { view: View::Programs, query: String::new(), top: 0 }, self.start_button()),
            Act::Settings => self.open(Popup::Start { view: View::Settings, query: String::new(), top: 0 }, self.start_button()),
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
                self.sides.volume(None, Some(mute));
                if let Some(sound) = &mut self.facts.side.sound {
                    sound.muted = mute;
                }
                self.dirty = true;
            }
            Act::Files(path) => DISKS.give(Job::Show("app.files", path)),
            Act::Console => DISKS.give(Job::Show("app.console", String::new())),
            Act::Commander => {
                let (title, lines) = (self.words.say("wc.title").into(), vec![self.words.say("wc.text").into()]);
                let buttons = vec![("yes", Act::GiveEvo), ("no", Act::Close)];
                self.open(Popup::Message { icon: &icons::GAME, title, lines, buttons, ready: false }, None);
            }
            Act::GiveEvo => DISKS.give(Job::Commander),
            Act::Open(path) => DISKS.give(Job::Open(path, false)),
            Act::Play(path) => DISKS.give(Job::Open(path, true)),
            Act::Tune(path) => DISKS.give(Job::Tune(path)),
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
                    networks.asked = Some(Form { to: To::Network(popup::network_name(network).into()), fields: Default::default(), now: 1 });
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
                let name = widgets::SHARES[place].0;
                if on && self.settings.get(&format!("{name}.user")).map_or(true, |user| user.is_empty()) {
                    if let Some(Popup::Networks(networks)) = &mut self.popup {
                        // Имя — то же, что у соседней службы, если оно уже есть.
                        let user = self.settings.get(&format!("{}.user", widgets::SHARES[1 - place].0)).unwrap_or_default();
                        networks.asked = Some(Form { to: To::Share(place), now: usize::from(!user.is_empty()), fields: [user, String::new()] });
                        networks.why = 0;
                    }
                } else if on {
                    self.share(place, None);
                } else {
                    self.keep(&format!("{name}.open"), Some("no"));
                    self.facts.shares[place].state = SHARE_OFF;
                }
                AIR.give(Job::Shares);
                self.pick = None;
                self.dirty = true;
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
                self.run(ask.app, !ask.rights.is_empty(), if ask.add { Some(ask.group) } else { refused });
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
                let Some(app) = self.shelf.app(&path).cloned().or(lost.map(|(app, _)| app)) else { return };
                let number = hunt::start(app.clone());
                self.open(Popup::Hunt(Hunt { number, app, now: Some(String::new()), hits: Vec::new(), top: 0 }), None);
            }
            Act::Take(path) => {
                let Some(Popup::Hunt(hunt)) = &self.popup else { return };
                let before = hunt.app.path.clone();
                self.shut();
                self.moved(before, path);
            }
            Act::Carry(from, to) => DISKS.give(Job::Carry(from, to)),
            Act::Leave(path) => DISKS.give(Job::Open(path, true)),
        }
    }

    // ---- Программы «Пуска» ----

    /// Посмотреть, какие программы есть на дисках и на месте ли те, у кого есть ярлык.
    fn rescan(&self) {
        let mut paths = self.shelf.paths();
        paths.extend(self.lost.iter().map(|(app, _)| app.path.clone()));
        DISKS.give(Job::Apps(paths));
    }
    /// Ярлыки изменились.
    fn shelved(&mut self) {
        self.facts.groups = self.shelf.pins();
        self.dirty = true;
    }
    /// Программа нашлась на новом месте. Запускаем её, но сначала — её записи.
    fn moved(&mut self, from: String, to: String) {
        self.shelf.moved(&self.settings, &from, &to);
        self.shelved();
        DISKS.give(Job::Records(from, to));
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
            Row::new(tile.app.icon(), &format!("{}{note}", tile.app.name()), Act::Play(tile.app.path.clone()))
        };
        let mut rows: Vec<Row> = inside.iter().take(MOST).map(row).collect();
        if inside.len() > MOST {
            rows.push(Row { apart: true, ..Row::new(&icons::APPS, self.words.say("menu.all"), Act::Applications) });
        }
        let title = shelf::title(&self.words, &group);
        self.open(Popup::Menu { title, icon: shelf::icon(&group), rows, x: 0, y: 0 }, from);
    }
    /// Программу хотят запустить. Знакомую и с правами — сразу, иначе сначала вопрос: один на всё.
    fn launch(&mut self, mut wish: Wish) {
        if let Some(before) = self.shelf.twin(&wish.app).filter(|_| !wish.checked) {
            return DISKS.give(Job::Check(wish, before));
        }
        if let Some(known) = self.shelf.app(&wish.app.path) {
            wish.app.choice = known.choice;
        }
        let Wish { app, rights, lost, direct, .. } = wish;
        let choose = app.disk() && !direct;
        let mode = self.value("shell.newapps", "ask");
        let new = !self.shelf.knows(&app) && mode != "no";
        let offer = new && mode != "add";
        let group = String::from(app.theme());
        if rights.is_empty() && !offer && !choose {
            return self.run(app, false, new.then_some(group));
        }
        let what = match () {
            _ if offer => What::First,
            _ if choose => What::Disk,
            _ => What::Rights,
        };
        self.open(Popup::Ask(Ask { what, app, rights, lost, offer, add: new, group, typing: None }), None);
    }
    /// Запустить. Игра Evo грузится не сразу: пока это видно и можно передумать.
    fn run(&mut self, app: App, allow: bool, group: Option<String>) {
        if app.evo() != 0 {
            self.open(Popup::Loading(Loading { app: app.clone(), done: 0, total: 0 }), None);
            self.launching = Some(0);
        }
        DISKS.give(Job::Start(app, allow, group));
    }
    /// Как идёт загрузка игры. Окно закрыли — загрузку бросить; просим, пока она не кончится: в очереди она могла ещё и не начаться.
    fn follow(&mut self) {
        let now = os::clock_us();
        if self.launching.is_none_or(|looked| now < looked + 200_000) {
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
    fn absent(&mut self, app: App, place: Place) {
        let words = &self.words;
        let path = app.path.clone();
        let (icon, key, line) = if place == Place::NoDisk {
            let disk = places::disk_title(words, &format!("/{}", path[1..].split('/').next().unwrap_or("")), "");
            (&icons::SD, "lost.disk", with(words, "lost.insert", &disk))
        } else {
            (&icons::SEARCH, "lost.title", format!("{} {}", words.say("lost.was"), whereabouts(words, &path)))
        };
        let title = with(words, key, app.name());
        let forget = (place == Place::Gone).then(|| ("lost.forget", Act::Forget(path.clone())));
        let buttons = [("lost.find", Act::Hunt(path))].into_iter().chain(forget).chain([("cancel", Act::Close)]).collect();
        self.open(Popup::Message { icon, title, lines: vec![line], buttons, ready: true }, None);
        self.lost = Some((app, place == Place::NoDisk));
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
        let name = widgets::SHARES[place].0;
        if let Some((user, password)) = account {
            // Прежний пароль — первым долой: иначе был бы миг, когда новое имя подходит к нему.
            self.keep(&format!("{name}.password"), None);
            self.keep(&format!("{name}.user"), Some(user));
            if let Err(error) = self.settings.set_secret(&format!("{name}.password"), password) {
                os::error!("cannot save the password of {name}: {error}");
            }
        }
        self.keep(&format!("{name}.open"), None);
        self.facts.shares[place].state = SHARE_WAITS;
    }

    // ---- Меню ----

    /// Окно прислало свои пункты.
    fn items(&mut self, mut request: Request, text: &[u8]) {
        let [window, spot, ..] = request.arg();
        let Some((x, y, ..)) = self.waiting.take_if(|(_, _, asked, _)| *asked == window) else {
            let _ = request.refuse(Error::TIMEOUT);
            return;
        };
        let (Some(sender), Ok(text)) = (request.take_sender(), core::str::from_utf8(text)) else {
            let _ = request.refuse(Error::BAD_VALUE);
            return self.menu_at(x, y, window);
        };
        let mut lines = text.lines();
        let title = lines.next().unwrap_or("").into();
        let row = |(number, line): (usize, &str)| {
            let (marks, text) = line.split_once(' ').unwrap_or((line, ""));
            let name = marks.trim_start_matches(['-', '!']);
            let marks = &marks[..marks.len() - name.len()];
            let icon = icons::named(name).unwrap_or(&icons::MORE);
            Row { apart: marks.contains('-') && number > 0, danger: marks.contains('!'), ..Row::new(icon, text, Act::Item(number as u32)) }
        };
        let rows = lines.take(16).enumerate().map(row).collect();
        self.menu((x + i32::from(spot as i16), y + ((spot as i32) >> 16)), &icons::VIEW, title, rows);
        self.chooser = Some((sender, window));
        let _ = request.reply(0, [0; 4], &[]);
    }
    fn menu(&mut self, at: (i32, i32), icon: icons::Icon, title: String, mut rows: Vec<Row>) {
        // Вызов «Пуска» есть в любом меню.
        rows.push(Row { apart: !rows.is_empty(), ..Row::new(&icons::MENU, self.words.say("start"), Act::Start) });
        self.open(Popup::Menu { title, icon, rows, x: at.0, y: at.1 }, None);
    }
    fn menu_at(&mut self, x: i32, y: i32, window: u32) {
        if let Some(window) = self.facts.windows.iter().find(|w| w.number == window) {
            let title = window.title.clone();
            let rows = self.window_rows(window.number);
            return self.menu((x, y), &icons::VIEW, title, rows);
        }
        let say = |key| self.words.say(key);
        let rows = vec![
            Row::new(&icons::FOLDER, say("menu.files"), Act::Files(self.folder.clone())),
            Row::new(&icons::RESTART, say("menu.refresh"), Act::Refresh),
            Row::new(&icons::TUNE, say("menu.desk.set"), Act::Option("desk")),
        ];
        self.menu((x, y), &icons::VIEW, say("menu.desk").into(), rows);
    }
    fn window_rows(&self, number: u32) -> Vec<Row> {
        let say = |key| self.words.say(key);
        let hidden = self.facts.windows.iter().any(|window| window.number == number && (window.hidden || !window.front));
        let mut rows = Vec::new();
        if hidden {
            rows.push(Row::new(&icons::VIEW, say("menu.show"), Act::Raise(number)));
        }
        if self.facts.windows.iter().any(|window| window.number == number && !window.hidden) {
            rows.push(Row::new(&icons::DOWN, say("menu.hide"), Act::Hide(number)));
        }
        rows.push(Row { danger: true, ..Row::new(&icons::CLOSE, say("menu.close"), Act::Shut(number)) });
        rows
    }
    /// Меню виджета, над которым нажали правую кнопку.
    fn widget_menu(&mut self, at: (i32, i32), act: Option<Act>, owner: Owner) {
        let say = |key| self.words.say(key);
        match act {
            Some(Act::Window(number)) => self.menu_at(at.0, at.1, number),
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
                let rows = vec![self.tab("bluetooth"), Row::new(&icons::CLOSE, say("menu.air.off"), Act::Set("bluetooth.on", "0".into()))];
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
                let rows = vec![Row::new(&icons::GEAR, say("settings"), Act::Settings)];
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
                self.menu(at, shelf::icon(&group), shelf::title(&self.words, &group), rows);
            }
            Some(Act::Group(group)) => {
                let rows = vec![Row::new(&icons::LIST, say("menu.group"), Act::Group(group.clone())), self.pin_row(&group)];
                self.menu(at, shelf::icon(&group), shelf::title(&self.words, &group), rows);
            }
            Some(Act::Icon(number)) => {
                let Some(item) = self.facts.icons.get(number) else { return };
                let (icon, title, path) = (item.icon(), item.title(&self.words), item.path.clone());
                let mut rows = vec![Row::new(icon, say(if item.runs() { "menu.start" } else { "menu.open" }), Act::Open(path.clone()))];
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
            Some(act @ (Act::Files(_) | Act::Console | Act::Commander | Act::Option(_))) => {
                let name = match act {
                    Act::Files(_) => "files",
                    Act::Console => "console",
                    Act::Commander => "wc",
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
        let (folder, name) = path.rsplit_once('/').unwrap_or(("", &path));
        let home = Row::new(&icons::FOLDER, say("menu.where"), Act::Files(if folder.is_empty() { "/".into() } else { folder.into() }));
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
        rows.push(Row::new(&icons::MOVE, say("menu.regroup"), Act::Regroup(path.clone())));
        let away = if place == Place::Gone { Act::Forget(path.clone()) } else { Act::Away(path.clone()) };
        rows.push(Row { apart: true, ..Row::new(&icons::CLOSE, say("menu.away"), away) });
        (app.icon(), app.name().into(), rows)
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
            Done::Apps(apps, places) => {
                self.shelf.seen(apps, places);
                self.shelved();
                // Диск, которого ждали, вставили.
                if let Some((app, _)) = self.lost.take_if(|(app, waits)| *waits && self.shelf.here(&app.path)) {
                    self.shut();
                    DISKS.give(Job::Open(app.path, true));
                }
            }
            Done::Looked(wish) => self.launch(wish),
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
            Done::Started(app, group) => {
                if self.launching.take().is_some() && matches!(self.popup, Some(Popup::Loading(_))) {
                    self.shut();
                }
                self.shelf.started(&self.settings, &app, group.as_deref());
                self.shelved();
            }
            Done::Absent(path, place) => match self.shelf.app(&path).cloned() {
                Some(app) if place == Place::NoDisk => self.absent(app, place),
                Some(app) => DISKS.give(Job::Near(app)),
                None => self.trouble(vec![self.words.say(if place == Place::NoDisk { "error.media" } else { "error.lost" }).into(), path]),
            },
            Done::Lost(app) => self.absent(app, Place::Gone),
            Done::Moved(from, to) => self.moved(from, to),
            Done::Records(_, path, false) => DISKS.give(Job::Open(path, true)),
            Done::Records(from, to, true) => {
                let name = App { path: from.clone(), ..App::default() };
                let title = with(&self.words, "records.title", name.name());
                let lines = vec![format!("{} {}", self.words.say("lost.was"), whereabouts(&self.words, &from)), self.words.say("records.text").into()];
                let buttons = vec![("records.move", Act::Carry(from, to.clone())), ("records.leave", Act::Leave(to))];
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
