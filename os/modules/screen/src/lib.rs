//! Служба screen: экран ОС — монитор 1280×720 и окна на нём (`abi/screen.h`).
//!
//! **Откуда экран.** Рисует ПЛИС Tang, если в ней работает ядро ОС. После включения в ней TS-Config: она показывает картинку Evo.
//! Программа OS.SPG вышла на связь — значит, человек выбрал ОС, а не WC, и Tang можно забирать. Служба находит её на линии LINK, просит
//! BL616 загрузить ядро ОС из слота 4, рисует стол и велит Evo отдать монитор. Без Evo на связи Tang не трогаем: на ней в это время
//! может работать другая программа.
//!
//! **Обратно.** Evo сбросили — Tang сама возвращается в TS-Config. Заново экран поднимется с новым сеансом Evo.
//!
//! **Как устроено.** Поток [`keep`] поднимает экран и следит, что он жив. Главный поток исполняет вызовы, принимает мышь и клавиши: они
//! меняют стол ([`desk`]), а на монитор ничего не выводят. Выводит поток [`show`]: собирает невидимый кадр, показывает его и ждёт, пока
//! ускоритель закончит. Сколько бы за это время ни случилось — букв, движений мыши, — всё уйдёт одним следующим кадром, поэтому указатель
//! не отстаёт от руки. Замков два: `board` — линия и стол, он занят, пока идёт загрузка ядра (секунды) или рисование (миллисекунды);
//! `status` — состояние словами, его отвечают сразу.
//!
//! | файл | что в нём |
//! |---|---|
//! | `link` | провод к Tang и ядро ОС в ней |
//! | `commands` | слова команд ускорителя |
//! | `steps` | шаги рисования и буквы → команды |
//! | `desk` | окна, листы, указатель, два кадра |
//! | `mice` | движение мышей → точки экрана |
//! | `fonts`, `shapes` | созданы `tools/fonts.py` и `tools/icons.py` |
#![no_std]

mod commands;
mod desk;
#[rustfmt::skip]
mod fonts;
mod link;
mod mice;
mod rect;
#[rustfmt::skip]
mod shapes;
mod steps;

use core::time::Duration;
use desk::{Desk, Pointer};
use link::{Done, Link, Timer};
use mice::{Habits, Mice};
use os::{
    Bell, Error, Event, FOREVER, Message, Mutex, Port, Request, Result, Watchers,
    abi::*,
    alloc::{borrow::ToOwned, format, string::String, vec},
    evo::Evo,
    input::Devices,
    settings::Settings,
    time::{Clock, Date},
    warn,
};
use rect::Rect;

os::program!(main);

/// Столько ищем Tang, прежде чем сказать, что её нет, мс. Искать после этого не перестаём.
const PATIENCE: u64 = 3000;
/// Так часто смотрим, жив ли экран, а если его нет — не нашлась ли Tang.
const CHECK: Duration = Duration::from_secs(1);
/// Проработал столько, мс, — упавший экран стоит поднять снова. Падает сразу — картинка только мигала бы.
const LASTED: u64 = 10_000;
/// Не реже этого, мс, смотрим, не пора ли сменить тему по времени суток.
const MINUTE: u64 = 60_000;
/// Сколько слов места держим под команды постоянно: больше бывает нужно только в начале, под буквы.
const SPARE_WORDS: usize = 16 * 1024;

/// Линия и стол.
struct Board {
    link: Link,
    desk: Desk,
    /// Кадров в секунду; размер картинки, %.
    hz: u32,
    size: u32,
}
impl Board {
    /// Отправить в Tang команды, которые накопил стол.
    fn flush(&mut self) {
        let words = &mut self.desk.commands.0;
        self.link.feed(words);
        words.clear();
        words.shrink_to(SPARE_WORDS);
    }
    fn set_mode(&self) {
        if !self.link.mode(self.hz, self.size) {
            warn!("the size and the rate of the picture are not set");
        }
    }
    /// В Tang ядро ОС: пустой стол.
    fn begin(&mut self) -> Done {
        self.link.start()?;
        self.set_mode();
        self.desk.begin(self.size);
        self.flush();
        self.link.broken().map_or(Ok(()), Err)
    }
}

struct Status {
    state: u32,
    text: String,
    /// Который раз поднят экран и какого он размера.
    raised: u32,
    size: (i32, i32),
    /// Тема светлая.
    light: bool,
}
/// Общее у трёх потоков.
struct Shared {
    board: Mutex<Board>,
    status: Mutex<Status>,
    watchers: Mutex<Watchers>,
    /// У Evo новый сеанс или экран пропал — потоку keep.
    news: Bell,
    /// Стол изменился — потоку show.
    touched: Bell,
}
static SHARED: Shared = Shared {
    board: Mutex::new(Board { link: Link::new(), desk: Desk::new(), hz: 60, size: 100 }),
    status: Mutex::new(Status { state: SCREEN_SEARCHING, text: String::new(), raised: 0, size: (0, 0), light: false }),
    watchers: Mutex::new(Watchers::new()),
    news: Bell::new(),
    touched: Bell::new(),
};

fn announce(state: u32, line: &str) {
    match (state, line) {
        (_, "") => {}
        (SCREEN_ABSENT, _) => warn!("{line}"),
        _ => os::info!("{line}"),
    }
    SHARED.watchers.lock().tell(SCREEN_CHANGED, [state, 0, 0, 0]);
    SHARED.touched.ring();
}
/// Экрана нет: ещё нет или совсем.
fn tell(state: u32, line: &str) {
    {
        let mut status = SHARED.status.lock();
        if (status.state, status.text.as_str()) == (state, line) {
            return;
        }
        (status.state, status.text) = (state, line.to_owned());
    }
    announce(state, line);
}
/// Экран поднят: прежних окон на нём нет.
fn tell_ready(line: Option<&str>) {
    let (size, hz) = {
        let board = SHARED.board.lock();
        (board.desk.size(), board.hz)
    };
    let line = line.map_or_else(|| format!("screen {}x{}, {hz} Hz", size.0, size.1), String::from);
    {
        let mut status = SHARED.status.lock();
        let raised = status.raised.wrapping_add(1);
        *status = Status { state: SCREEN_READY, text: line.clone(), raised, size, ..*status };
    }
    announce(SCREEN_READY, &line);
}
fn ready() -> bool {
    SHARED.status.lock().state == SCREEN_READY
}

// ---- Поднять экран ----

fn monitor_to_tang(evo: &Evo, on: bool, session: u32) -> bool {
    evo.order(EVO_ORDER_SCREEN, session, &[u8::from(on)], &mut []).is_ok()
}
/// Почему экрана нет.
enum Trouble {
    /// Tang молчит, или в ней чужое ядро (его версия; молчит — 0). Это проходит и само: ПЛИС загрузится, программа вернёт прежнее ядро.
    Missing(u32, String),
    /// Tang на месте, но экран не поднять. Начнём заново с новым сеансом Evo.
    Refused(String),
}
/// В начале сеанса (`first`) ПЛИС может ещё грузиться: ищем не один раз. Потом — по одной попытке и молча.
fn find_tang(first: bool) -> Result<(), Trouble> {
    if first {
        tell(SCREEN_SEARCHING, "looking for Tang");
    }
    let timer = Timer::start();
    loop {
        let Err(why) = SHARED.board.lock().link.find() else { return Ok(()) };
        if !first || timer.passed(PATIENCE) {
            return Err(Trouble::Missing(0, format!("Tang is not found: {why}")));
        }
        os::sleep(Duration::from_millis(250));
    }
}
/// Поднять экран для этого сеанса Evo. Не вышло — почему. Evo за это время сбросили — на ней теперь может быть WC: Tang ей нужнее,
/// начнём сначала, когда ОС выйдет на связь снова.
fn raise(evo: &Evo, session: u32, first: bool) -> Result<(), Trouble> {
    find_tang(first)?;
    let (version, khz) = {
        let link = &SHARED.board.lock().link;
        (link.version(), link.khz())
    };
    let core = version >> 24;
    if core != TANG_CORE_TS && core != TANG_CORE_OS {
        return Err(Trouble::Missing(version, format!("Tang found, but another core is running ({version:08X})")));
    }
    tell(SCREEN_SEARCHING, &format!("Tang found, {}.{} MHz; loading the OS core", khz / 1000, khz / 100 % 10));
    if evo.session().number != session {
        return Ok(());
    }
    {
        let board = &mut *SHARED.board.lock();
        let mut start = || -> Result<(), String> {
            if core == TANG_CORE_TS {
                board.link.boot()?;
                board.link.find()?;
            }
            Ok(board.begin()?)
        };
        if let Err(why) = start() {
            board.link.leave();
            return Err(Trouble::Refused(format!("the OS screen is not started: {why}")));
        }
        if !monitor_to_tang(evo, true, session) {
            board.link.leave();
            return Ok(());
        }
    }
    tell_ready(None);
    Ok(())
}
/// Экран работает. Живой ли он? Встал только ускоритель — начать с чистого стола. Ошибка — экрана больше нет, и почему.
fn check() -> Result<(), String> {
    {
        let board = &mut *SHARED.board.lock();
        let broken = board.link.broken();
        if broken.is_none() && board.link.healthy() {
            return Ok(());
        }
        let again = if board.link.runs(TANG_CORE_OS) {
            warn!("{}: the screen starts again", broken.unwrap_or("the accelerator stopped"));
            board.begin()
        } else {
            Err("Tang left the OS core")
        };
        again.map_err(|why| format!("the OS screen stopped: {why}"))?;
    }
    tell_ready(Some("screen restarted"));
    Ok(())
}
fn keep(evo: Evo) {
    let mut done = 0; // сеанс Evo, с которым начали
    let mut missing = None; // в нём ищем Tang: какая версия чужого ядра в ней была, 0 — молчала
    let mut up = Timer::start(); // когда поднят экран
    loop {
        let heard = SHARED.news.count();
        let session = evo.session().number;
        if session == 0 {
            missing = None;
            tell(SCREEN_SEARCHING, "");
            SHARED.news.wait(heard, FOREVER);
        } else if session != done || missing.is_some() {
            let first = session != done;
            done = session;
            if !first && missing.is_some_and(|core| core != 0 && SHARED.board.lock().link.version() == core) {
                SHARED.news.wait(heard, CHECK); // чужое ядро всё ещё там
                continue;
            }
            missing = None;
            match raise(&evo, session, first) {
                Ok(()) => up = Timer::start(),
                Err(Trouble::Refused(line)) => tell(SCREEN_ABSENT, &line),
                Err(Trouble::Missing(core, line)) => {
                    missing = Some(core);
                    if first {
                        tell(SCREEN_ABSENT, &line);
                    }
                    SHARED.news.wait(heard, CHECK);
                }
            }
        } else if !ready() {
            SHARED.news.wait(heard, FOREVER);
        } else if let Err(line) = check() {
            // Обычно это сброс Evo, и скоро придёт новый сеанс. А если Evo на месте, вернуть ей монитор и поднять экран снова.
            if monitor_to_tang(&evo, false, session) {
                tell(SCREEN_ABSENT, &line);
                missing = up.passed(LASTED).then_some(0);
            } else {
                tell(SCREEN_SEARCHING, "");
            }
        } else {
            SHARED.news.wait(heard, CHECK);
        }
    }
}

// ---- Показывать ----

fn show() {
    loop {
        let heard = SHARED.touched.count();
        let drawn = ready() && {
            let board = &mut *SHARED.board.lock();
            board.link.broken().is_none() && {
                let drawn = board.desk.paint();
                board.flush();
                if board.link.broken().is_some() {
                    SHARED.news.ring(); // поднимет экран заново поток keep
                }
                drawn
            }
        };
        if !drawn {
            SHARED.touched.wait(heard, FOREVER);
            continue;
        }
        // Кадр сменится в гашении; до тех пор следующий не начинаем. Больше двух кадров это не длится, а встал ускоритель — заметит keep.
        let timer = Timer::start();
        while !timer.passed(100) {
            os::sleep(Duration::from_millis(1));
            let link = &SHARED.board.lock().link;
            if link.broken().is_some() || link.idle() {
                break;
            }
        }
    }
}

// ---- Настройки ----

/// Что главный поток помнит из настроек; остальное — у стола и у линии.
struct Taste {
    habits: Habits,
    theme: Theme,
    /// Столько мс никого нет — картинка гаснет; 0 — никогда.
    idle: u64,
}
#[derive(Clone, Copy, PartialEq)]
enum Theme {
    Dark,
    Light,
    /// Днём светлая.
    Auto,
}
/// Часы, в которые тема `auto` светлая.
const DAY: core::ops::Range<u32> = 7..20;

fn read_settings(settings: &Settings) -> Taste {
    let word = |key: &str| settings.get(key).unwrap_or_default();
    let number =
        |key: &str, among: core::ops::RangeInclusive<u32>, otherwise: u32| word(key).parse().ok().filter(|value| among.contains(value)).unwrap_or(otherwise);
    let hz = if word("screen.hz") == "50" { 50 } else { 60 };
    let size = Some(number("screen.size", 90..=100, 100)).filter(|size| size % 5 == 0).unwrap_or(100);
    let pointer = Pointer {
        colors: match word("screen.pointer").as_str() {
            "black" => Pointer::BLACK,
            "color" => Pointer::COLOR,
            _ => Pointer::WHITE,
        },
        scale: number("screen.pointer.size", 1..=3, 1) as i32 + 1,
    };
    let resized = {
        let board = &mut *SHARED.board.lock();
        let ready = ready(); // экран ещё поднимут — возьмут новые
        board.desk.habits(pointer, number("screen.doubleclick", 150..=1000, 500), ready);
        board.desk.apart = word("screen.language") == "window";
        SHARED.touched.ring();
        let was = (board.hz, board.size);
        (board.hz, board.size) = (hz, size);
        if ready && was != (hz, size) {
            board.set_mode();
        }
        ready && was.1 != size && {
            board.desk.begin(size); // стол другого размера — новый
            board.flush();
            if board.link.broken().is_some() {
                SHARED.news.ring();
            }
            board.link.broken().is_none()
        }
    };
    if resized {
        tell_ready(None);
    }
    Taste {
        habits: Habits {
            speed: number("screen.mouse", 1..=9, 5) as i32,
            accel: word("screen.mouse.accel") != "no",
            reverse: word("screen.wheel") == "reverse",
            lines: number("screen.wheel.lines", 1..=20, 3) as i32,
            left_hand: word("screen.buttons") == "left",
        },
        theme: match word("screen.theme").as_str() {
            "light" => Theme::Light,
            "auto" => Theme::Auto,
            _ => Theme::Dark,
        },
        idle: u64::from(number("screen.idle", 0..=86400, 0)) * 1000,
    }
}
/// Светлая тема или тёмная.
fn set_light(on: bool) {
    let was = core::mem::replace(&mut SHARED.status.lock().light, on);
    if was != on {
        SHARED.board.lock().desk.light(on);
        let state = SHARED.status.lock().state;
        announce(state, "");
    }
}
/// Тема, какой ей сейчас быть. Времени ОС не знает — тёмная. Часы открываем, только когда они нужны.
fn choose_theme(theme: Theme, clock: &mut Option<Clock>, ticks: &Port) {
    if clock.is_none() && theme == Theme::Auto {
        *clock = Clock::open().ok();
        if let Some(clock) = clock {
            let _ = clock.watch(ticks);
        }
    }
    let hour = || clock.as_ref()?.now().map(|now| Date::of(now.seconds.wrapping_add_signed(now.zone)).hour);
    set_light(match theme {
        Theme::Dark => false,
        Theme::Light => true,
        Theme::Auto => hour().is_some_and(|hour| DAY.contains(&hour)),
    });
}

// ---- Мышь и клавиши ----

/// Мышь или клавиатура. `true` — это сделал человек.
fn hand(event: &Event, mice: &mut Mice, devices: &Devices, habits: &Habits) -> bool {
    let time = event.arg[3];
    let someone = matches!(event.code, INPUT_EV_MOUSE | INPUT_EV_KEY);
    // Картинка погашена: первое движение или нажатие только зажигает её.
    let woken = someone && ready() && SHARED.board.lock().desk.wake();
    match event.code {
        INPUT_EV_MOUSE => {
            let moved = mice.moved(devices, event, habits);
            if ready() && !woken {
                SHARED.board.lock().desk.mouse(moved, time);
            }
        }
        INPUT_EV_KEY if ready() && !woken => SHARED.board.lock().desk.key(event.arg[1], event.arg[2], time),
        INPUT_EV_LANGUAGE => SHARED.board.lock().desk.language(event.arg[1]),
        INPUT_EV_DETACHED => mice.detached(event.arg[0]),
        INPUT_EV_LOST => mice.release(),
        _ => {}
    }
    SHARED.touched.ring();
    someone
}
/// Впереди другое окно, а язык у каждого свой: вернуть тот, на котором в нём печатали. В новом — первый по порядку.
fn change_language(devices: &Devices) {
    let Some(wish) = SHARED.board.lock().desk.wish.take() else { return };
    let first = || devices.layouts().iter().find(|layout| layout.place == 1).map(|layout| layout.number);
    if let Some(language) = wish.or_else(first) {
        let _ = devices.set_language(language);
    }
}
fn listen(devices: &Devices, port: &Port) {
    if let Err(why) = devices.listen(port) {
        os::error!("the mouse and the keyboard are not available: {why}");
    }
}

// ---- Вызовы ----

/// Место и размер из чисел вызова.
fn place([_, at, size, _]: [u32; 4]) -> Rect {
    let (x, y) = point(at);
    Rect::sized(x, y, size as i32 & 0xFFFF, (size >> 16) as i32)
}
fn point(at: u32) -> (i32, i32) {
    (i32::from(at as u16 as i16), i32::from((at >> 16) as u16 as i16))
}

/// Ответ: четыре числа и строка.
type Reply = ([u32; 4], String);

fn serve(request: &mut Request, data: &[u8]) -> Result<Reply> {
    let (code, client, arg) = (request.code(), request.client(), request.arg());
    let none = String::new;
    match code {
        SCREEN_STATE => {
            let status = SHARED.status.lock();
            return Ok(([status.state, status.size.0 as u32, status.size.1 as u32, status.raised], status.text.clone()));
        }
        SCREEN_WATCH => return SHARED.watchers.lock().add(request).map(|()| ([0; 4], none())),
        SCREEN_FONT => {
            let font = fonts::FONTS.get(arg[0] as usize).ok_or(Error::BAD_VALUE)?;
            let width = steps::width(font, &String::from_utf8_lossy(data));
            return Ok(([font.glyph as u32, font.line as u32, width as u32, 0], none()));
        }
        SCREEN_LOOK => return Ok(([u32::from(SHARED.status.lock().light), 0, 0, 0], none())),
        SCREEN_OPEN..=SCREEN_EDGES => {}
        _ => return Err(Error::NO_OPERATION),
    }
    let shell = request.has_right("screen.shell");
    if code >= SCREEN_SHELL && !shell {
        return Err(Error::DENIED);
    }
    if request.in_size() > SCREEN_STEPS as usize {
        return Err(Error::TOO_BIG);
    }
    if !ready() {
        return Err(Error::ABSENT); // замка не ждём: пока грузится ядро, он занят секунды
    }
    let board = &mut *SHARED.board.lock();
    if board.link.broken().is_some() {
        return Err(Error::ABSENT);
    }
    let desk = &mut board.desk;
    let (mut ret, mut line) = ([0; 4], String::new());
    match code {
        SCREEN_OPEN => {
            let title = String::from_utf8_lossy(&data[..data.len().min(SCREEN_TITLE_SIZE as usize - 1)]);
            ret[0] = desk.open(client, request.take_sender(), arg[0], arg[1], arg[2], title.trim_end_matches('\u{FFFD}'))?;
        }
        SCREEN_SHEET => ret[0] = desk.sheet(client, request.take_sender(), arg[0] as i32, place(arg), arg[3])?,
        SCREEN_SHELL => desk.shell(client, request.take_sender())?,
        SCREEN_CLOSE => desk.close(client, arg[0])?,
        SCREEN_DRAW => desk.draw(client, arg[0], data)?,
        SCREEN_SHOW => desk.show(client, arg[0], place(arg), data)?,
        SCREEN_PLACE => desk.place(client, arg[0], point(arg[1]), arg[3] as i32)?,
        SCREEN_POINTER => desk.pointer(client, arg[0], arg[1])?,
        SCREEN_RAISE => desk.raise(client, shell, arg[0])?,
        SCREEN_ROOM => {
            let room = desk.room();
            ret = [commands::two(room.x0, room.y0), commands::two(room.width(), room.height()), 0, 0];
        }
        SCREEN_KEYS => desk.keys(client, arg[0])?,
        SCREEN_LIST => {
            let (number, marks, title) = desk.list(arg[0])?;
            (ret, line) = ([number, marks, 0, 0], title.to_owned());
        }
        SCREEN_HIDE => desk.hide(arg[0])?,
        SCREEN_SHUT => desk.shut(arg[0])?,
        SCREEN_EDGES => {
            if desk.edges(arg)? {
                SHARED.watchers.lock().tell(SCREEN_CHANGED, [SCREEN_READY, 0, 0, 0]); // пусть окна посмотрят, помещаются ли они
            }
        }
        _ => return Err(Error::NO_OPERATION),
    }
    board.flush();
    SHARED.touched.ring();
    if board.link.broken().is_some() {
        SHARED.news.ring();
        return Err(Error::ABSENT);
    }
    Ok((ret, line))
}

fn main() -> Result {
    let (settings, devices, evo) = (Settings::open()?, Devices::open()?, Evo::open()?);
    let (calls, sessions, changes, hands, ticks) = (Port::serve("screen")?, Port::new()?, Port::new()?, Port::new()?, Port::new()?);
    let _ = settings.watch("screen.", &changes);
    let (mut taste, mut clock) = (read_settings(&settings), None);
    choose_theme(taste.theme, &mut clock, &ticks);
    SHARED.status.lock().raised = (os::clock_us() / 1000) as u32; // служба перезапустилась — номера не те, что были
    // У потока своя связь с Evo: одну пришлось бы делить на двоих.
    let its = Evo::open()?;
    let _keeping = os::thread::spawn(16 * 1024, 6, move || keep(its))?;
    let _showing = os::thread::spawn(16 * 1024, 6, show)?;
    listen(&devices, &hands);
    let _ = evo.watch(&sessions);
    SHARED.news.ring();

    let (mut mice, mut buffer) = (Mice::default(), vec![0; SCREEN_STEPS as usize]);
    // Когда человек что-то делал и когда в последний раз смотрели на часы, мс.
    let now = || os::clock_us() / 1000;
    let (mut active, mut looked) = (now(), now());
    loop {
        change_language(&devices);
        if taste.theme == Theme::Auto && now() >= looked + MINUTE {
            looked = now();
            choose_theme(taste.theme, &mut clock, &ticks);
        }
        let away = now() - active;
        if taste.idle != 0 && away >= taste.idle && ready() {
            SHARED.board.lock().desk.sleep();
            SHARED.touched.ring();
        }
        let wait = match (taste.idle, taste.theme) {
            (0, Theme::Dark | Theme::Light) => FOREVER,
            (idle, _) if idle > away => Duration::from_millis(MINUTE.min(idle - away)),
            _ => Duration::from_millis(MINUTE),
        };
        let Ok((port, message)) = os::receive_any(&mut buffer, wait) else { continue };
        let gone = matches!(message, Message::Gone(_)); // служба перезапустилась и о нас не помнит
        if port == hands.id() {
            if let Message::Event(event) = message {
                if hand(&event, &mut mice, &devices, &taste.habits) {
                    active = now();
                }
            } else if gone {
                mice.forget();
                listen(&devices, &hands);
            }
        } else if port == sessions.id() {
            if gone {
                let _ = evo.watch(&sessions);
            }
            SHARED.news.ring();
        } else if port == changes.id() {
            if gone {
                let _ = settings.watch("screen.", &changes);
            }
            taste = read_settings(&settings);
            choose_theme(taste.theme, &mut clock, &ticks);
        } else if port == ticks.id() {
            if let (true, Some(clock)) = (gone, &clock) {
                let _ = clock.watch(&ticks);
            }
            choose_theme(taste.theme, &mut clock, &ticks);
        } else if port == calls.id() {
            match message {
                Message::Request(mut request, data) => {
                    let _ = match serve(&mut request, data) {
                        Ok((ret, line)) => request.reply(0, ret, line.as_bytes()),
                        Err(why) => request.refuse(why),
                    };
                }
                Message::Gone(client) => {
                    SHARED.watchers.lock().gone(client);
                    if ready() {
                        SHARED.board.lock().desk.leave(client); // а новый стол и так пуст
                        SHARED.touched.ring();
                    }
                }
                Message::Event(_) => {}
            }
        }
    }
}
