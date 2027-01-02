//! Служба screen: экран ОС — монитор 1280×720 и окна на нём (`abi/screen.h`).
//!
//! **Откуда экран.** Рисует ПЛИС Tang, если в ней работает ядро ОС. После включения в ней TS-Config: она показывает картинку Evo.
//! Программа OS.SPG вышла на связь — значит, человек выбрал ОС, а не WC, и Tang можно забирать. Служба находит её на линии LINK, просит
//! BL616 загрузить ядро ОС из слота 4, рисует стол и велит Evo отдать монитор. Без Evo на связи Tang не трогаем: на ней в это время
//! может работать другая программа.
//!
//! **Обратно.** Evo сбросили — Tang сама возвращается в TS-Config. Заново экран поднимется с новым сеансом Evo.
//!
//! **Как устроено.** Потоков пять, и ни один не ждёт другого дольше, чем нужно:
//!
//! - главный исполняет вызовы программ: они меняют стол ([`desk`]) и рисуют в картинки окон;
//! - [`show`] собирает невидимый кадр и показывает его. Сколько бы ни случилось, пока ускоритель занят, — всё уйдёт одним следующим кадром;
//! - [`hands`] принимает мышь и клавиши. Он важнее остальных и двигает указатель сам: указатель — отдельная плоскость, кадра она не ждёт;
//! - [`care`] следит за настройками и часами: тема, размер картинки, погашенный экран;
//! - [`keep`] поднимает экран и следит, что он жив.
//!
//! Замков четыре. `link` — линия к Tang: он занят, пока идут команды (миллисекунды) или грузится ядро (секунды). `board` — стол: он нужен
//! и мыши, поэтому пока команды идут по линии, стол уже свободен ([`send`]). `status` — состояние словами, его отвечают сразу. `parcel` — новое ядро
//! для Tang, пока его присылают.
//!
//! | файл | что в нём |
//! |---|---|
//! | `link` | провод к Tang и ядро ОС в ней |
//! | `flash` | её микросхема flash: прочитать и записать слот 4 |
//! | `renew` | новое ядро ОС: принять, записать, попробовать |
//! | `commands` | слова команд ускорителя |
//! | `steps` | шаги рисования и буквы → команды |
//! | `desk` | окна, листы, указатель, два кадра |
//! | `record` | запись окна: по ней оно рисуется без своей картинки в Tang |
//! | `mice` | движение мышей → точки экрана |
//! | `fonts`, `shapes` | созданы `tools/fonts.py` и `tools/icons.py` |
#![no_std]

mod commands;
mod desk;
mod flash;
#[rustfmt::skip]
mod fonts;
mod link;
mod mailbox;
mod mice;
mod record;
mod rect;
mod renew;
#[rustfmt::skip]
mod shapes;
mod steps;

use core::{
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use desk::{Desk, Pointer};
use link::{Done, Link, Timer};
use mice::{Habits, Mice};
use os::{
    Bell, Error, Event, FOREVER, Message, Mutex, MutexGuard, Port, Request, Result, Watchers,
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
/// Не чаще этого, мкс, поток мыши сам двигает указатель: быстрее 250 раз в секунду монитор всё равно не покажет.
const GLIDE: u64 = 4000;

/// Стол и вид картинки.
struct Board {
    desk: Desk,
    /// Кадров в секунду; размер картинки, %.
    hz: u32,
    size: u32,
}
impl Board {
    fn set_mode(&self, link: &Link) {
        if !link.mode(self.hz, self.size) {
            warn!("the size and the rate of the picture are not set");
        }
    }
}
/// В Tang ядро ОС: пустой стол.
fn begin(link: &mut Link) -> Done {
    link.start()?;
    let mut board = SHARED.board.lock();
    board.set_mode(link);
    let size = board.size;
    board.desk.begin(size);
    send(link, board);
    link.broken().map_or(Ok(()), Err)
}
/// Отправить в Tang команды, которые накопил стол. Стол отдаём сразу, как только забрали их: пока они идут по линии, мыши он нужен, и
/// ждать конца большой картинки указатель не должен. Порядок команд при этом цел: линия всё это время наша. Ответ — цел ли экран.
fn send(link: &mut Link, mut board: MutexGuard<Board>) -> bool {
    core::mem::swap(&mut board.desk.commands.0, &mut link.words);
    let video = board.desk.playing_video();
    drop(board);
    SHARED.feeding.store(true, Ordering::Relaxed);
    link.feed(video);
    SHARED.feeding.store(false, Ordering::Relaxed);
    link.broken().is_none()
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
/// Общее у четырёх потоков. Кому нужны и линия, и стол, берёт сначала линию.
struct Shared {
    link: Mutex<Link>,
    /// По линии сейчас идут команды: это может быть долго.
    feeding: AtomicBool,
    board: Mutex<Board>,
    habits: Mutex<Habits>,
    /// Когда человек в последний раз что-то делал, мс.
    active: Mutex<u64>,
    status: Mutex<Status>,
    /// Новое ядро ОС, которое присылают.
    parcel: Mutex<renew::Parcel>,
    /// Образцы слота, из которого загрузилось ядро ОС.
    slot: Mutex<Option<flash::Samples>>,
    watchers: Mutex<Watchers>,
    /// У Evo новый сеанс или экран пропал — потоку keep.
    news: Bell,
    /// Стол изменился — потоку show.
    touched: Bell,
}
static SHARED: Shared = Shared {
    link: Mutex::new(Link::new()),
    feeding: AtomicBool::new(false),
    board: Mutex::new(Board { desk: Desk::new(), hz: 60, size: 100 }),
    habits: Mutex::new(Habits { speed: 5, accel: true, reverse: false, lines: 3, left_hand: false }),
    active: Mutex::new(0),
    status: Mutex::new(Status { state: SCREEN_SEARCHING, text: String::new(), raised: 0, size: (0, 0), light: false }),
    parcel: Mutex::new(renew::Parcel::new()),
    slot: Mutex::new(None),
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
        let Err(why) = SHARED.link.lock().find() else { return Ok(()) };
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
        let link = SHARED.link.lock();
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
        let link = &mut *SHARED.link.lock();
        let mut start = || -> Result<(), String> {
            if core == TANG_CORE_TS {
                renew::look(link);
                link.boot()?;
                link.find()?;
            }
            Ok(begin(link)?)
        };
        if let Err(why) = start() {
            link.leave();
            return Err(Trouble::Refused(format!("the OS screen is not started: {why}")));
        }
        if !monitor_to_tang(evo, true, session) {
            link.leave();
            if evo.session().number != session {
                return Ok(()); // Evo сбросили: придёт новый сеанс, с ним и начнём
            }
            return Err(Trouble::Missing(0, "Evo did not hand the monitor over to Tang".into())); // попробуем ещё раз
        }
    }
    tell_ready(None);
    Ok(())
}
/// Экран работает. Живой ли он? Встал только ускоритель — начать с чистого стола. Ошибка — экрана больше нет, и почему.
fn check() -> Result<(), String> {
    {
        let link = &mut *SHARED.link.lock();
        let broken = link.broken();
        if broken.is_none() && link.healthy() {
            return Ok(());
        }
        let again = if link.runs(TANG_CORE_OS) {
            warn!("{}: the screen starts again", broken.unwrap_or("the accelerator stopped"));
            begin(link)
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
    let mut trial: Option<renew::Trial> = None; // новое ядро записано, но экрана ещё не показало
    loop {
        let heard = SHARED.news.count();
        let session = evo.session().number;
        if SHARED.parcel.lock().came() {
            trial = renew::take(&evo, session, trial);
            (done, missing) = (0, None); // экран поднимаем заново
        }
        if session == 0 {
            (done, missing) = (0, None);
            trial.iter_mut().for_each(renew::Trial::later);
            tell(SCREEN_SEARCHING, "");
            SHARED.news.wait(heard, FOREVER);
        } else if session != done || missing.is_some() {
            let first = session != done;
            done = session;
            if !first && missing.is_some_and(|core| core != 0 && SHARED.link.lock().version() == core) {
                SHARED.news.wait(heard, CHECK); // чужое ядро всё ещё там
                continue;
            }
            missing = None;
            let raised = raise(&evo, session, first);
            if ready() {
                trial.take().map(renew::Trial::works);
            }
            match raised {
                Ok(()) => up = Timer::start(),
                Err(Trouble::Refused(line)) => match trial.take() {
                    Some(trial) => {
                        tell(SCREEN_SEARCHING, &line);
                        trial.back();
                        done = 0;
                    }
                    None => tell(SCREEN_ABSENT, &line),
                },
                Err(Trouble::Missing(core, line)) => {
                    trial.iter_mut().for_each(renew::Trial::lost);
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
    let mut drawn = false;
    loop {
        // Кадр сменится в гашении; до тех пор следующий не начинаем. Больше двух кадров это не длится, а встал ускоритель — заметит keep.
        // Спрашиваем ускоритель не сразу за кадром, а когда есть что рисовать дальше: столбики в «Музыке» меняются 25 раз в секунду, и к
        // новой перемене прошлый кадр давно показан. Раньше его ждали, спрашивая тысячу раз в секунду, и всё это время занимали процессор.
        let timer = Timer::start();
        while drawn && !timer.passed(100) {
            {
                let link = SHARED.link.lock();
                if link.broken().is_some() || link.idle() {
                    break;
                }
            }
            os::sleep(Duration::from_millis(1));
        }
        let heard = SHARED.touched.count();
        drawn = ready() && {
            let link = &mut *SHARED.link.lock();
            link.broken().is_none() && {
                let mut board = SHARED.board.lock();
                let drawn = board.desk.paint();
                if !send(link, board) {
                    SHARED.news.ring(); // поднимет экран заново поток keep
                }
                drawn
            }
        };
        SHARED.touched.wait(heard, FOREVER);
    }
}

// ---- Настройки ----

/// Что главный поток помнит из настроек; остальное — у стола и у линии.
struct Taste {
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
        let link = &mut *SHARED.link.lock();
        let mut board = SHARED.board.lock();
        let ready = ready(); // экран ещё поднимут — возьмут новые
        board.desk.habits(pointer, number("screen.doubleclick", 150..=1000, 500), ready);
        board.desk.apart = word("screen.language") == "window";
        SHARED.touched.ring();
        let was = (board.hz, board.size);
        (board.hz, board.size) = (hz, size);
        if ready && was != (hz, size) {
            board.set_mode(link);
        }
        ready && was.1 != size && {
            board.desk.begin(size); // стол другого размера — новый
            let sent = send(link, board);
            if !sent {
                SHARED.news.ring();
            }
            sent
        }
    };
    if resized {
        tell_ready(None);
    }
    *SHARED.habits.lock() = Habits {
        speed: number("screen.mouse", 1..=9, 5) as i32,
        accel: word("screen.mouse.accel") != "no",
        reverse: word("screen.wheel") == "reverse",
        lines: number("screen.wheel.lines", 1..=20, 3) as i32,
        left_hand: word("screen.buttons") == "left",
    };
    Taste {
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

/// Мышь и клавиши — отдельный поток, важнее рисования: указатель идёт за рукой, даже когда окна рисуются долго.
fn hands(devices: Devices, port: Port) {
    let (mut mice, mut last) = (Mice::default(), 0);
    listen(&devices, &port);
    loop {
        change_language(&devices);
        // Окно не успело забрать события: скоро предложим их снова, даже если человек больше ничего не нажмёт.
        let late = SHARED.board.lock().desk.deliver();
        let Ok(message) = port.receive(&mut [], Duration::from_millis(if late { 10 } else { 1000 })) else { continue };
        match message {
            Message::Event(event) => {
                let habits = *SHARED.habits.lock();
                if hand(&event, &mut mice, &devices, &habits) {
                    *SHARED.active.lock() = os::clock_us() / 1000;
                }
                // Указатель — отдельная плоскость ядра Tang, кадра она не ждёт. Линия занята — его подвинет поток show.
                let now = os::clock_us();
                if matches!(event.code, INPUT_EV_MOUSE | INPUT_EV_PLACE) && now >= last + GLIDE && ready() && !SHARED.feeding.load(Ordering::Relaxed) {
                    last = now;
                    let link = &mut *SHARED.link.lock();
                    if link.broken().is_none() {
                        let mut board = SHARED.board.lock();
                        board.desk.point();
                        if !send(link, board) {
                            SHARED.news.ring();
                        }
                    }
                }
                SHARED.touched.ring();
            }
            // Служба ввода перезапустилась и о нас не помнит.
            Message::Gone(_) => {
                mice.forget();
                SHARED.board.lock().desk.let_go();
                listen(&devices, &port);
            }
            Message::Request(..) => {}
        }
    }
}
/// Одно событие. `true` — это сделал человек.
fn hand(event: &Event, mice: &mut Mice, devices: &Devices, habits: &Habits) -> bool {
    let time = event.arg[3];
    let someone = matches!(event.code, INPUT_EV_MOUSE | INPUT_EV_PLACE | INPUT_EV_KEY);
    // Картинка погашена: первое движение или нажатие только зажигает её.
    let woken = someone && ready() && SHARED.board.lock().desk.wake();
    match event.code {
        INPUT_EV_MOUSE | INPUT_EV_PLACE => {
            let moved = mice.moved(devices, event, habits);
            if ready() && !woken {
                SHARED.board.lock().desk.mouse(moved, time);
            }
        }
        INPUT_EV_KEY if ready() && !woken => SHARED.board.lock().desk.key(event.arg[1], event.arg[2], time),
        INPUT_EV_LANGUAGE => {
            SHARED.board.lock().desk.language(event.arg[1]);
            tell_language(devices);
        }
        INPUT_EV_DETACHED => mice.detached(event.arg[0]),
        INPUT_EV_LOST => {
            mice.release();
            SHARED.board.lock().desk.let_go();
        }
        _ => {}
    }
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
/// Метка языка ввода и сколько языков выбрано — столу: он скажет окну, в которое печатают.
fn tell_language(devices: &Devices) {
    let Ok(mark) = devices.mark() else { return };
    let mut bytes = [0; INPUT_MARK_SIZE as usize];
    let size = mark.len().min(bytes.len());
    bytes[..size].copy_from_slice(&mark.as_bytes()[..size]);
    let [low, high] = [0, 4].map(|at| u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]));
    let chosen = devices.layouts().iter().filter(|layout| layout.place != 0).count() as u32;
    SHARED.board.lock().desk.tongue([low, high, chosen]);
}
fn listen(devices: &Devices, port: &Port) {
    tell_language(devices);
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
        SCREEN_OPEN..=SCREEN_EDGES | SCREEN_AIM | SCREEN_TITLE | SCREEN_SCROLL | SCREEN_PAN | SCREEN_PIN | SCREEN_VIDEO => {}
        _ => return Err(Error::NO_OPERATION),
    }
    let shell = request.has_right("screen.shell");
    if code >= SCREEN_SHELL && !matches!(code, SCREEN_TITLE | SCREEN_SCROLL | SCREEN_PAN | SCREEN_PIN | SCREEN_VIDEO) && !shell {
        return Err(Error::DENIED);
    }
    if request.in_size() > SCREEN_STEPS as usize && code != SCREEN_VIDEO {
        return Err(Error::TOO_BIG);
    }
    if !ready() {
        return Err(Error::ABSENT); // замка не ждём: пока грузится ядро, он занят секунды
    }
    if code == SCREEN_VIDEO && request.in_size() != 0 {
        // Пока show не выбрал загруженную половину SDRAM, следующий кадр
        // попал бы в неё же. Не держим ни LINK, ни стол в ожидании смены.
        let timer = Timer::start();
        while SHARED.board.lock().desk.video_pending(client, arg[0]) {
            if timer.passed(60) { return Err(Error::BUSY) }
            os::sleep(Duration::from_millis(1));
        }
    }
    let link = &mut *SHARED.link.lock();
    if link.broken().is_some() {
        return Err(Error::ABSENT);
    }
    let mut board = SHARED.board.lock();
    let desk = &mut board.desk;
    let (mut ret, mut line) = ([0; 4], String::new());
    // Заголовок отрезан там, где кончается место, — может быть, и посреди буквы.
    let text = || String::from(String::from_utf8_lossy(&data[..data.len().min(SCREEN_TITLE_SIZE as usize - 1)]).trim_end_matches('\u{FFFD}'));
    match code {
        SCREEN_OPEN => ret[0] = desk.open(client, request.take_sender(), arg[0], arg[1], arg[2], &text())?,
        SCREEN_TITLE => desk.title(client, arg[0], &text())?,
        SCREEN_SHEET => ret[0] = desk.sheet(client, request.take_sender(), arg[0] as i32, place(arg), arg[3])?,
        SCREEN_SHELL => desk.shell(client, request.take_sender())?,
        SCREEN_CLOSE => desk.close(client, arg[0], arg[1] == SCREEN_AGAIN)?,
        SCREEN_DRAW => {
            if !data.is_empty() || arg[1] != 0 {
                desk.draw(client, arg[0], data)?;
            }
            ret[0] = desk.video_mark(client, arg[0], arg[1] == 1 && !data.is_empty())?;
        }
        SCREEN_SCROLL => desk.scroll(client, arg[0], arg[1], arg[2], arg[3])?,
        SCREEN_PAN => ret[0] = desk.pan(client, arg, data)?,
        SCREEN_PIN => desk.pin(client, arg, data)?,
        SCREEN_VIDEO => {
            if !link.video { return Err(Error::NO_OPERATION) }
            // Пустой вызов снимает плоскость и сообщает, доступен ли UPLOAD4.
            if arg[3] == 0 && request.in_size() == 0 { ret[0] = u32::from(link.blocks); }
            let (src, bands) = if arg[3] >> 30 == 1 {
                if !link.blocks { return Err(Error::NO_OPERATION) }
                (point(arg[3] & 0x3fff_ffff), usize::MAX)
            } else if arg[3] >> 31 == 0 {
                (point(arg[3]), 0)
            } else {
                let bands = (arg[3] >> 10 & 63) as usize;
                if !(1..=60).contains(&bands) { return Err(Error::BAD_VALUE) }
                (point(arg[3] & 0x7fff_03ff), bands)
            };
            desk.video(client, arg[0], place(arg), src, bands, request.in_size(), |frame| {
                let (head, tail) = frame.split_at_mut(data.len());
                head.copy_from_slice(data);
                if !tail.is_empty() && request.fetch(data.len(), tail)? != tail.len() {
                    return Err(Error::BAD_VALUE);
                }
                Ok(())
            })?;
        }
        SCREEN_SHOW => desk.show(client, arg[0], place(arg), data)?,
        SCREEN_PLACE => desk.place(client, arg[0], point(arg[1]), arg[3] as i32)?,
        SCREEN_POINTER => desk.pointer(client, arg[0], arg[1])?,
        SCREEN_RAISE => desk.raise(client, shell, arg[0])?,
        SCREEN_ROOM => {
            let room = desk.room();
            ret = [commands::two(room.x0, room.y0), commands::two(room.width(), room.height()), 0, 0];
        }
        SCREEN_KEYS => desk.keys(client, arg[0], arg[1] & 1 != 0)?,
        SCREEN_LIST => {
            let (number, marks, place, title) = desk.list(arg[0])?;
            (ret, line) = ([number, marks, place, 0], title);
        }
        SCREEN_AIM => {
            let (x, y) = desk.pointer_at();
            ret[0] = commands::two(x, y);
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
    let sent = send(link, board);
    SHARED.touched.ring();
    if !sent {
        SHARED.news.ring();
        return Err(Error::ABSENT);
    }
    Ok((ret, line))
}

/// Подписаться на перемены: настройки, сеансы Evo, часы — если их открыли. Порт на всех один.
fn subscribe(settings: &Settings, evo: &Evo, clock: &Option<Clock>, port: &Port) {
    let _ = settings.watch("screen.", port);
    let _ = evo.watch(port);
    if let Some(clock) = clock {
        let _ = clock.watch(port);
    }
}
/// Настройки, тема по часам и погашенная картинка — тоже поток: главный занят вызовами программ.
fn care(settings: Settings, evo: Evo, mut taste: Taste, mut clock: Option<Clock>, mut port: Port) {
    // Когда в последний раз смотрели на часы, мс.
    let now = || os::clock_us() / 1000;
    let mut looked = now();
    loop {
        if taste.theme == Theme::Auto && now() >= looked + MINUTE {
            looked = now();
            choose_theme(taste.theme, &mut clock, &port);
        }
        let away = now().saturating_sub(*SHARED.active.lock());
        if taste.idle != 0 && away >= taste.idle && ready() {
            SHARED.board.lock().desk.sleep();
            SHARED.touched.ring();
        }
        // Память может кончиться при разборе страницы, когда окно давно ничего не рисовало.
        // Оставляем запас над резервом служб, чтобы программа успела получить освобождённые страницы.
        if os::memory().is_ok_and(|m| m.pages_free as usize * (m.page_size as usize) < 6 << 20) {
            SHARED.board.lock().desk.trim();
        }
        let wait = if taste.idle > away { CHECK.min(Duration::from_millis(taste.idle - away)) } else { CHECK };
        let gone = match port.receive(&mut [], wait) {
            Ok(message) => matches!(message, Message::Gone(_)),
            Err(_) => continue,
        };
        // Какая-то из служб перезапустилась и о нас не помнит. Подписываемся заново у всех, и порт для этого новый: на прежний
        // остальные прислали бы каждую перемену дважды.
        if gone && let Ok(fresh) = Port::new() {
            port = fresh;
            subscribe(&settings, &evo, &clock, &port);
        }
        SHARED.news.ring();
        taste = read_settings(&settings);
        choose_theme(taste.theme, &mut clock, &port);
    }
}

fn main() -> Result {
    let (settings, devices, evo) = (Settings::open()?, Devices::open()?, Evo::open()?);
    let (calls, changes) = (Port::serve("screen")?, Port::new()?);
    subscribe(&settings, &evo, &None, &changes);
    let (taste, mut clock) = (read_settings(&settings), None);
    choose_theme(taste.theme, &mut clock, &changes);
    SHARED.status.lock().raised = (os::clock_us() / 1000) as u32; // служба перезапустилась — номера не те, что были
    *SHARED.active.lock() = os::clock_us() / 1000;
    // У каждого потока своя связь с Evo и с устройствами ввода: одну пришлось бы делить на двоих.
    let its = Evo::open()?;
    let _keeping = os::thread::spawn(16 * 1024, 6, move || keep(its))?;
    let _showing = os::thread::spawn(16 * 1024, 6, show)?;
    let (own, port) = (Devices::open()?, Port::new()?);
    let _moving = os::thread::spawn(24 * 1024, 8, move || hands(own, port))?;
    let _caring = os::thread::spawn(16 * 1024, 6, move || care(settings, evo, taste, clock, changes))?;
    SHARED.news.ring();

    let mut buffer = vec![0; SCREEN_STEPS as usize];
    loop {
        change_language(&devices);
        match calls.receive(&mut buffer, FOREVER) {
            Ok(Message::Request(request, data)) if request.code() == SCREEN_CORE => renew::receive(request, data),
            Ok(Message::Request(request, _)) if request.code() == SCREEN_SLOT => renew::samples(request),
            Ok(Message::Request(mut request, data)) => {
                let _ = match serve(&mut request, data) {
                    Ok((ret, line)) => request.reply(0, ret, line.as_bytes()),
                    Err(why) => request.refuse(why),
                };
            }
            Ok(Message::Gone(client)) => {
                SHARED.watchers.lock().gone(client);
                if ready() {
                    SHARED.board.lock().desk.leave(client); // а новый стол и так пуст
                    SHARED.touched.ring();
                }
            }
            _ => {}
        }
    }
}
