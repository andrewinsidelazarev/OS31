//! «Настройки»: всё, что в ОС можно настроить, — в одном окне. Слева вкладки и поиск, справа строки выбранной вкладки.
//!
//! ЧТО ГДЕ. `tabs/` — из каких строк состоит каждая вкладка. `page.rs` — как строка выглядит. `over.rs` — плиты поверх окна: списки, анкеты,
//! вопросы. `facts.rs` — что сейчас на самом деле: устройства, сети, диски. `work.rs` — долгие дела в своих потоках. Здесь — окно, мышь
//! и клавиши.
//!
//! ПРАВИЛА. Перемена действует сразу, кнопки «Применить» нет. То, из-за чего может пропасть картинка или сеть, через 15 секунд
//! возвращается само, если человек не сказал «Оставить». У необычного значения есть «Вернуть обычное». До всего можно дойти и мышью,
//! и клавишами.
//!
//! КОГДА РАБОТАЕТ. Запускается, когда кто-нибудь просит её открыть (интерфейс `app.settings`, в просьбе — имя вкладки или строки), и
//! заканчивается вместе с окном: память возвращается ОС.
#![no_std]
use chord::Chord;
use core::cell::RefCell;
use core::time::Duration;
use facts::Facts;
use options::TABS;
use os::{
    Error, Event, Message, Port, Result, Service,
    abi::*,
    alloc::{
        format,
        string::{String, ToString},
        vec,
        vec::Vec,
    },
    icons,
    menu::{Menu, Shown},
    net::Access,
    screen::*,
    settings::{Setting, Settings},
    shell::Shell,
    ui::{self, Line},
    words::{Language, Words},
};
use over::Over;
use page::{Act, Control, Dialog, Drawing, Edit, Kind, LINE, Place, Row, Slide, Wrapped};
use trial::Change;
use work::{Done, Job, LOOK, QUICK, WORK};

#[path = "../../common/account.rs"]
mod account;
#[path = "../../common/chord.rs"]
mod chord;
mod copy;
mod facts;
#[path = "../../common/interrupt.rs"]
mod interrupt;
#[path = "../../common/options.rs"]
mod options;
mod over;
mod page;
#[allow(dead_code)]
#[path = "../../common/places.rs"]
mod places;
mod tabs;
#[path = "../../common/trial.rs"]
mod trial;
mod work;

os::program!(main);

/// Слова лежат отдельно от программы: по ним же ищет настройки «Пуск».
static LANGUAGES: [Language; 3] = [
    Language {
        mark: "en",
        name: "English",
        words: concat!(include_str!("../../common/options/en.txt"), include_str!("../../common/genres/en.txt"), include_str!("../../common/places/en.txt"), include_str!("../../common/interrupt/en.txt")),
    },
    Language {
        mark: "ru",
        name: "Русский",
        words: concat!(include_str!("../../common/options/ru.txt"), include_str!("../../common/genres/ru.txt"), include_str!("../../common/places/ru.txt"), include_str!("../../common/interrupt/ru.txt")),
    },
    Language {
        mark: "it",
        name: "Italiano",
        words: concat!(include_str!("../../common/options/it.txt"), include_str!("../../common/genres/it.txt"), include_str!("../../common/places/it.txt"), include_str!("../../common/interrupt/it.txt")),
    },
];

type Canvas<'a> = ui::Canvas<'a, Act>;

/// Часть рисунка. Меньшие лежат ниже.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Part {
    Side,
    Page,
    /// Тень под плитой и сама плита; потом то, что на ней.
    Shade,
    Plate,
}
struct Drawn {
    part: Part,
    steps: Steps,
    zones: Vec<ui::Zone<Act>>,
}
/// Ползунок, который тащат: что он меняет, где его дорожка, от скольки до скольки и каким шагом.
struct Drag {
    what: Slide,
    track: Rect,
    low: i32,
    high: i32,
    step: i32,
    value: i32,
}

/// Ширина столбца вкладок; поле вокруг карточек; откуда начинаются строки и сколько места под ними.
const SIDE: i32 = 250;
const EDGE: i32 = 22;
const HEAD: i32 = 60;
const FOOT: i32 = 20;
/// Сколько ждать «Оставить».
const KEEP: u64 = 15_000_000;

struct Preferences {
    screen: Screen,
    interrupt: interrupt::Dialog<Job>,
    settings: Settings,
    port: Port,
    /// Сюда оболочка пришлёт, какой пункт меню выбрали.
    choice: Port,
    offered: Shown<Act>,
    /// У какой программы открыт список «кого пускать в сеть».
    listed: Option<String>,
    /// Новости Bluetooth: чем кончилось сопряжение и о чём спросить. Слушаем с тех пор, как открыли его вкладку.
    air: Port,
    listening: Option<Service>,
    look: &'static Look,
    words: Words,
    facts: Facts,
    state: Option<State>,
    /// Номер окна; 0 — его нет.
    window: u32,
    size: (i32, i32),
    tab: usize,
    /// На сколько точек прокручена вкладка.
    top: i32,
    query: String,
    /// Поле поиска выбрано: по нему щёлкнули или в него печатали. Печатать можно и без этого, но человек должен видеть, что ввод начался.
    asking: bool,
    /// Строка, к которой привёл поиск: она подсвечена.
    found: Option<&'static str>,
    /// До этого времени вкладка держит на виду строку `found`: пока службы отвечают, строки прибавляются, и место её меняется.
    seeking: u64,
    edit: Option<Edit>,
    over: Option<Over>,
    /// Что показать, когда ответят «Оставить так?».
    later: Option<Over>,
    drag: Option<Drag>,
    /// За полосу прокрутки тащат.
    bar: bool,
    pointer: Option<(i32, i32)>,
    held: Option<(Part, Act)>,
    hand: bool,
    /// Подсказки у кнопок включены (настройка `shell.hints`).
    hints: bool,
    /// О какой кнопке без слов сейчас сказано оболочке: слова её подсказки.
    hinted: Option<String>,
    /// Место, выбранное клавишами: часть, номер места и что оно делает. Мышь сдвинули — его нет.
    focus: Option<(Part, usize, Act)>,
    wrapped: RefCell<Wrapped>,
    drawn: Vec<Drawn>,
    dirty: bool,
    looked: u64,
    /// Вопрос Bluetooth, на который уже ответили.
    answered: (u8, u32),
    finished: bool,
}

/// Каким по счёту стало выделенное место: то же дело — или то же место, если дело сменилось (выключатель переключили).
fn placed((_, number, act): &(Part, usize, Act), zones: &[ui::Zone<Act>]) -> Option<usize> {
    let same = |zone: &ui::Zone<Act>| zone.act == *act;
    let last = zones.len().checked_sub(1)?;
    if zones.get(*number).is_some_and(same) { Some(*number) } else { zones.iter().position(same).or(Some(last.min(*number))) }
}

fn main() -> Result {
    let calls = Port::serve("app.settings")?;
    let news = Port::new()?;
    let settings = Settings::open()?;
    trial::undo(&settings); // в прошлый раз программа кончилась раньше, чем ей ответили
    settings.watch("", &news)?;
    let screen = Screen::open()?;
    let port = Port::new()?;
    // Свой порт: в порт окна «служба ушла» приходит и тогда, когда закрылось само окно.
    let view = Port::new()?;
    screen.watch(&view)?;
    for worker in [&LOOK, &WORK, &QUICK] {
        worker.start(work::work)?;
    }
    // Язык ввода и Caps Lock показывают окна со строкой набора. О переменах служба ввода говорит сама — в этот порт.
    let typing = Port::new()?;
    let keyboard = os::input::Devices::open().ok();
    let follow = |port: &Port| keyboard.as_ref().map(|keyboard| keyboard.watch(port));
    let _ = follow(&typing);
    over::look_at_keyboard();
    let mut it = Preferences {
        state: screen.state().ok(),
        screen,
        interrupt: interrupt::Dialog::new()?,
        settings,
        port,
        choice: Port::new()?,
        offered: Shown::default(),
        listed: None,
        air: Port::new()?,
        listening: None,
        look: &DARK,
        words: Words::new(&LANGUAGES),
        facts: Facts::default(),
        window: 0,
        size: (0, 0),
        tab: 0,
        top: 0,
        query: String::new(),
        asking: false,
        found: None,
        seeking: 0,
        edit: None,
        over: None,
        later: None,
        drag: None,
        bar: false,
        pointer: None,
        held: None,
        hand: false,
        hints: true,
        hinted: None,
        focus: None,
        wrapped: RefCell::default(),
        drawn: Vec::new(),
        dirty: true,
        looked: 0,
        answered: (0, 0),
        finished: false,
    };
    it.changed_settings();
    let mut buffer = vec![0; 1024];
    while !it.finished {
        let mut wait = [&LOOK, &WORK, &QUICK].iter().fold(it.interrupt.pause(it.pause()), |wait, worker| worker.pause(wait));
        for _ in 0..64 {
            let (from, message) = match os::receive_any(&mut buffer, wait) {
                Err(_) => break,
                Ok(got) => got,
            };
            if it.interrupt.hears(&it.screen, from, &message) {
                wait = Duration::ZERO;
                continue;
            }
            match message {
                Message::Event(event) if from == it.port.id() || from == view.id() => {
                    if let Some(input) = Input::of(event) {
                        it.input(input);
                    }
                }
                Message::Event(event) if from == it.choice.id() => it.chosen(event),
                // Служба screen перезапустилась: окна больше нет.
                Message::Gone(_) if from == view.id() => {
                    it.turn_back(); // и ответить на «Оставить так?» уже негде
                    it.finished = true;
                }
                Message::Gone(_) if from == news.id() => {
                    let _ = it.settings.watch("", &news);
                    it.changed_settings();
                }
                Message::Gone(_) if from == it.air.id() => {
                    let _ = it.listening.as_ref().map(|air| air.watch(BLUETOOTH_WATCH, &[], &it.air));
                }
                Message::Event(_) if from == news.id() => it.changed_settings(),
                Message::Event(event) if from == it.air.id() => it.aired(event),
                // Сменили язык ввода или Caps Lock: открытое окно со строкой набора покажет это сразу.
                Message::Event(_) if from == typing.id() => {
                    over::look_at_keyboard();
                    it.dirty |= it.over.is_some();
                }
                Message::Gone(_) if from == typing.id() => {
                    let _ = follow(&typing);
                }
                Message::Request(request, what) if from == calls.id() => {
                    let what = core::str::from_utf8(what).map(String::from);
                    let done = match what {
                        _ if request.code() != APP_OPEN => Err(Error::NO_OPERATION),
                        Ok(what) => it.show(&what),
                        Err(_) => Err(Error::BAD_VALUE),
                    };
                    let _ = match done {
                        Ok(()) => request.reply(0, [0; 4], &[]),
                        Err(error) => request.refuse(error),
                    };
                }
                _ => {}
            }
            wait = Duration::ZERO;
        }
        if it.finished {
            it.interrupt.cancel(&it.screen);
            break;
        }
        for done in [&LOOK, &WORK, &QUICK].iter().flat_map(|worker| worker.take()) {
            it.done(done);
        }
        match it.interrupt.tick(&it.screen) {
            Ok(Some(job)) => it.give(job),
            Ok(None) => {}
            Err(error) => it.say("error.other", format!("{error}")),
        }
        it.tick();
        it.render();
    }
    Ok(())
}

impl Preferences {
    // ---- Окно ----

    /// Нас просят показаться. `what` — имя вкладки или строки; пусто — та вкладка, что была.
    fn show(&mut self, what: &str) -> Result {
        let place = if what.is_empty() { None } else { Some(options::place(what).ok_or(Error::NOT_FOUND)?) };
        if self.window == 0 {
            self.open()?;
        } else {
            self.screen.raise(self.window)?;
        }
        if let Some((tab, row)) = place {
            self.query.clear();
            self.go(tab, row);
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
        self.window = self.screen.window_with(self.size.0, self.size.1, &format!("app_settings\t{}", self.words.say("settings")), SCREEN_MENUS, &self.port)?;
        self.drawn.clear();
        self.wrapped.borrow_mut().clear();
        LOOK.give(Job::Look(self.tab, true));
        Ok(())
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
        if self.state != state {
            self.interrupt.cancel(&self.screen);
        }
        self.state = state;
        if self.window != 0 && state.is_some() {
            self.window = 0;
            self.hand = false;
            self.dirty = self.open().is_ok();
        }
    }
    /// Настройки, язык или тема стали другими.
    fn changed_settings(&mut self) {
        if let Ok(all) = self.settings.list("") {
            self.facts.settings = all;
        }
        self.slid();
        self.hints = !self.settings.get("shell.hints").is_ok_and(|value| value == "no");
        let language = self.words.now;
        self.words.choose(&self.settings);
        if self.window != 0 {
            let _ = self.screen.title(self.window, self.words.say("settings")); // язык мог смениться
        }
        let look = self.screen.look();
        if look.light != self.look.light || language != self.words.now {
            self.look = look;
            self.drawn.clear();
            self.wrapped.borrow_mut().clear();
        }
        self.dirty = true;
    }
    fn close(&mut self) {
        // Окно закрыли, не ответив: как если бы вышло время.
        self.turn_back();
        let _ = self.screen.close(self.window);
        self.finished = true;
    }
    fn pause(&self) -> Duration {
        // В окне «Место» набрали новое, а справочник об этом ещё не спрошен — просыпаться чаще: спросим, когда набирать перестанут.
        let seeking = matches!(&self.over, Some(Over::List { places: Some(places), query, .. }) if places.asked != query.trim());
        Duration::from_millis(if seeking {
            150
        } else if matches!(self.over, Some(Over::Keep { .. })) {
            250
        } else {
            2000
        })
    }
    fn tick(&mut self) {
        let now = os::clock_us();
        if let Some(Over::Keep { until, .. }) = &self.over {
            if now >= *until {
                self.turn_back();
            }
            self.dirty = true;
        }
        // Окно «Место»: набирать перестали (тишина 0,6 секунды) — спрашиваем справочник. На каждую букву не спрашиваем: ответ
        // идёт из интернета секунду-другую, и к его приходу нужно было бы уже другое.
        let language = String::from(self.facts.get("shell.language"));
        let words = self.words;
        if let Some(Over::List { places: Some(places), query, all, wait, top, cursor, .. }) = &mut self.over {
            let wanted = query.trim();
            if places.typed != wanted {
                (places.typed, places.since) = (wanted.into(), now);
            }
            if places.asked != wanted && now >= places.since + 600_000 {
                places.asked = wanted.into();
                (places.trouble, *top, *cursor, *wait) = (false, 0, 0, false);
                all.clear();
                if let Some(point) = over::point(wanted, &words) {
                    all.push(point);
                } else if wanted.chars().count() >= 2 {
                    *wait = true;
                    WORK.give(Job::Places(wanted.into(), if language.len() == 2 { language } else { "en".into() }));
                }
                self.dirty = true;
            }
        }
        if self.window != 0 && now >= self.looked + 2_000_000 && !LOOK.busy() {
            self.looked = now;
            LOOK.give(Job::Look(self.tab, false));
        }
    }

    // ---- Рисунок ----

    /// Где видны строки.
    fn view(&self) -> Rect {
        Rect::new(SIDE + EDGE, HEAD, self.size.0 - SIDE - 2 * EDGE, self.size.1 - HEAD - FOOT)
    }
    /// Строки, которые сейчас справа: выбранная вкладка или найденное.
    fn rows(&self) -> Vec<Row> {
        if self.query.trim().is_empty() {
            return tabs::page(self.tab, &self.words, &self.facts).rows;
        }
        let row = |(tab, id, title): (usize, &'static str, String)| {
            let about = self.words.say(TABS[tab].title);
            Row { icon: Some(TABS[tab].icon), ..Row::new("", Kind::Item, &title, about, Control::Whole(Act::Go(tab, id))) }
        };
        tabs::search(&self.query, &self.words, &self.facts).into_iter().map(row).collect()
    }
    /// Места строк от начала вкладки и её высота.
    fn heights(&self, rows: &[Row]) -> (Vec<Place>, i32) {
        let mut wrapped = self.wrapped.borrow_mut();
        let mut drawing = Drawing { wrapped: &mut wrapped, edit: None, found: None, open: None };
        page::layout(&self.screen, &self.words, &mut drawing, rows, self.view().w)
    }
    fn last_top(&self) -> i32 {
        (self.heights(&self.rows()).1 - self.view().h).max(0)
    }
    fn scroll(&mut self, by: i32) {
        self.seeking = 0;
        self.top = (self.top + by).clamp(0, self.last_top());
        self.dirty = true;
    }

    fn side(&self, c: &mut Canvas) {
        let look = c.look;
        c.steps.fill(Rect::new(0, 0, SIDE, self.size.1), look.panel);
        // Слева к полю окна прибавляется его рамка того же цвета, справа — черта: на вид по 15 точек с каждой стороны.
        let field = Rect::new(8, 12, SIDE - 24, 40);
        c.zone(field, Act::Search);
        let seeking = self.asking || !self.query.is_empty();
        over::search_field(c, field, &self.query, seeking && self.over.is_none());
        // В низком окне вкладки стоят теснее, но видны все.
        let top = if self.size.1 >= 600 { 64 } else { 60 };
        let pitch = ((self.size.1 - top - 10) / TABS.len() as i32).min(40);
        for (number, tab) in TABS.iter().enumerate() {
            let row = Rect::new(8, top + number as i32 * pitch + 2, SIDE - 24, pitch - 4);
            let (hot, on) = (c.zone(row, Act::Tab(number)), number == self.tab && !seeking);
            if hot || on {
                c.steps.round(row, if on { look.accent } else { look.hover }, 9);
            }
            c.icon(tab.icon, row.x + 12, row.y + (row.h - 22) / 2, 22, on.then_some(look.deep));
            c.short(LABEL, Rect::new(row.x + 46, row.y, row.w - 52, row.h), c.words.say(tab.title), if on { look.deep } else { look.soft });
        }
        c.steps.fill(Rect::new(SIDE - 1, 0, 1, self.size.1), look.line);
    }
    fn page(&self, c: &mut Canvas) {
        let (look, view, rows) = (c.look, self.view(), self.rows());
        let (tops, total) = self.heights(&rows);
        let whole = Rect::new(SIDE, 0, self.size.0 - SIDE, self.size.1);
        c.steps.fill(whole, look.bg);
        // Карточки: длинные рисуем не дальше, чем видно.
        for (start, first) in tops.iter().enumerate().filter(|(_, place)| place.first) {
            let end = tops[start..].iter().find(|place| place.last).unwrap_or(first);
            let (from, to) = (view.y + first.top - self.top, view.y + end.top + end.high - self.top);
            let (from, to) = (from.max(view.y - 40), to.min(view.bottom() + 40));
            if from < view.bottom() && to > view.y {
                page::card(c, Rect::new(view.x, from, view.w, to - from));
            }
        }
        let mut wrapped = self.wrapped.borrow_mut();
        let mut drawing = Drawing { wrapped: &mut wrapped, edit: self.edit.as_ref(), found: self.found, open: self.listed.as_deref() };
        for (row, place) in rows.iter().zip(&tops) {
            let at = Rect::new(view.x, view.y + place.top - self.top, view.w, place.high);
            // Невидимые строки тоже проходим: их места нужны клавишам, а сам рисунок — нет.
            let before = c.steps.0.len();
            page::draw(c, &mut drawing, row, at, place.first);
            if !at.touches(&view) {
                c.steps.0.truncate(before);
            }
        }
        if rows.is_empty() {
            c.center(LABEL, Rect::new(view.x, view.y, view.w, 160), c.words.say("search.none"), look.dim);
        }
        // Строки, которые видны не целиком, закрываем сверху и снизу.
        c.steps.fill(Rect::new(SIDE, 0, whole.w, HEAD), look.bg);
        c.steps.fill(Rect::new(SIDE, view.bottom(), whole.w, FOOT), look.bg);
        let (icon, title) = if self.query.is_empty() { (TABS[self.tab].icon, TABS[self.tab].title) } else { (&icons::SEARCH as icons::Icon, "search.found") };
        c.icon(icon, view.x, 16, 28, Some(look.accent));
        // Справа — какими клавишами здесь ходят и меняют.
        let keys = [("Tab", "key.next"), if self.slider().is_some() { ("← →", "key.change") } else { ("Enter", "key.press") }];
        let wide = |c: &Canvas, key: &str, text: &str| c.screen.width(SMALL, key) + c.screen.width(SMALL, c.words.say(text)) + 42;
        let mut x = view.right() + 20 - keys.iter().map(|(key, text)| wide(c, key, text)).sum::<i32>();
        c.short(TITLE, Rect::new(view.x + 40, 8, x - view.x - 56, 44), c.words.say(title), look.ink);
        for (key, text) in keys {
            x = c.key(x, 18, key, c.words.say(text));
        }
        if total > view.h {
            let track = Rect::new(self.size.0 - 13, view.y, 5, view.h);
            let hot = c.zone(Rect::new(track.x - 6, track.y, 18, track.h), Act::Bar) || self.bar;
            c.steps.round(track, look.line, 2);
            let thumb = (track.h * view.h / total).max(28);
            let top = track.y + (track.h - thumb) * self.top / (total - view.h);
            c.steps.round(Rect::new(track.x, top, track.w, thumb), if hot { look.accent } else { look.muted }, 2);
        }
    }

    /// Какое место этой части выделено: под указателем или выбранное клавишами.
    fn hot(&self, part: Part, zones: &[ui::Zone<Act>]) -> Option<usize> {
        if self.over.is_some() != (part == Part::Plate) {
            return None; // плита закрывает собой всё
        }
        if let Some(focus) = &self.focus {
            return if focus.0 == part { placed(focus, zones) } else { None };
        }
        self.under(part, zones)
    }
    /// Какое место этой части под самим указателем, что бы ни выбрали клавишами.
    fn under(&self, part: Part, zones: &[ui::Zone<Act>]) -> Option<usize> {
        if self.over.is_some() != (part == Part::Plate) {
            return None;
        }
        let (x, y) = self.pointer?;
        let view = self.view();
        if part == Part::Page && !(view.y..view.bottom()).contains(&y) {
            return None;
        }
        zones.iter().rposition(|zone| zone.at.has(x, y))
    }
    fn part(&self, part: Part, draw: &dyn Fn(&mut Canvas)) -> Drawn {
        let old = self.drawn.iter().find(|drawn| drawn.part == part);
        let mut hot = old.and_then(|drawn| self.hot(part, &drawn.zones));
        loop {
            let mut canvas = Canvas::new(&self.screen, self.look, &self.words, hot);
            draw(&mut canvas);
            // Места могли сдвинуться: тогда под указателем теперь другое.
            let now = self.hot(part, &canvas.zones);
            if now == hot {
                // Выбранное клавишами обведено: так видно, где мы.
                if let (Some(zone), true) = (hot, self.focus.is_some()) {
                    let at = canvas.zones[zone].at;
                    canvas.steps.border(at.inside(-3), canvas.look.accent, 11);
                    canvas.steps.border(at.inside(-4), canvas.look.accent, 12);
                }
                return Drawn { part, steps: canvas.steps, zones: canvas.zones };
            }
            hot = now;
        }
    }
    /// Отправить на экран то, что изменилось.
    fn render(&mut self) {
        if !self.dirty || self.window == 0 {
            return;
        }
        self.dirty = false;
        self.top = self.top.clamp(0, self.last_top());
        let mut fresh = vec![self.part(Part::Side, &|c| self.side(c)), self.part(Part::Page, &|c| self.page(c))];
        if let Some(over) = &self.over {
            let plate = over.place(&self.screen, &self.words, &mut self.wrapped.borrow_mut(), self.size);
            fresh.push(self.part(Part::Shade, &|c| {
                c.steps.shape(Rect::new(0, 0, self.size.0, self.size.1), 0x90 << 24 | c.look.shadow, 0, 0, 0);
                c.plate(plate, 16);
            }));
            fresh.push(self.part(Part::Plate, &|c| over.draw(c, &mut self.wrapped.borrow_mut(), plate, self.size)));
        }
        // Тень прозрачная: изменилось что-нибудь под ней — рисуем заново всё, иначе она ляжет второй раз.
        let same = |number: usize| self.drawn.get(number).is_some_and(|old| old.part == fresh[number].part && old.steps == fresh[number].steps);
        let under = fresh.iter().enumerate().filter(|(_, drawn)| self.over.is_some() && drawn.part != Part::Plate).any(|(number, _)| !same(number));
        let whole = under || self.drawn.len() != fresh.len();
        let mut steps = Steps::new();
        for (number, drawn) in fresh.iter().enumerate() {
            if whole || !same(number) {
                steps.add(&drawn.steps);
            }
        }
        if !steps.0.is_empty() && self.screen.draw(self.window, &steps).is_err() {
            self.changed(); // экран пропал
            return;
        }
        self.drawn = fresh;
        // На странице могло что-то появиться или уйти: выделенное теперь под другим номером.
        if let Some(focus) = &mut self.focus
            && let Some(drawn) = self.drawn.iter().find(|drawn| drawn.part == focus.0)
            && let Some(number) = placed(focus, &drawn.zones)
        {
            *focus = (focus.0, number, drawn.zones[number].act.clone());
        }
        // Подсказка у кнопки без слов (шестерёнка, стрелки порядка): рисует её оболочка, мы только называем слова. Говорим лишь
        // тогда, когда указатель перешёл на другое место. Выбранному клавишами подсказка не нужна: указатель может стоять где угодно.
        let named = |act: Act| if let Act::Named(key, _) = act { Some(String::from(self.words.say(key))) } else { None };
        let hint = self.zone().filter(|_| self.hints && self.focus.is_none()).and_then(|(_, act)| named(act));
        if hint != self.hinted {
            let _ = Shell::open().and_then(|shell| shell.hint(self.window, hint.as_deref().unwrap_or(""), ""));
            self.hinted = hint;
        }
        let hand = self
            .drawn
            .iter()
            .rev()
            .find_map(|drawn| self.under(drawn.part, &drawn.zones).map(|zone| &drawn.zones[zone].act))
            .is_some_and(|act| *act != Act::Bar);
        if hand != self.hand && self.screen.pointer(self.window, if hand { SCREEN_HAND } else { SCREEN_ARROW }).is_ok() {
            self.hand = hand;
        }
    }
    /// Что сейчас выделено.
    fn zone(&self) -> Option<(Part, Act)> {
        self.drawn.iter().rev().find_map(|drawn| self.hot(drawn.part, &drawn.zones).map(|zone| (drawn.part, drawn.zones[zone].act.clone())))
    }
    fn zones(&self, part: Part) -> &[ui::Zone<Act>] {
        self.drawn.iter().find(|drawn| drawn.part == part).map_or(&[], |drawn| &drawn.zones)
    }

    // ---- Мышь ----

    fn input(&mut self, input: Input) {
        match input {
            Input::Changed => {
                self.changed();
                self.changed_settings();
            }
            Input::Close(_) => self.close(),
            Input::Left(_) => {
                self.pointer = None;
                self.dirty = true;
            }
            Input::Mouse(mouse) => self.mouse(mouse),
            // Печатают теперь в другое окно: курсор в пустом поле обманывал бы.
            Input::Focus(_, false) => (self.asking, self.dirty) = (false, true),
            Input::Language => self.dirty = true, // поле ввода пишет язык справа
            Input::Key(key) if matches!(self.over, Some(Over::Catch { .. })) => self.catch(key),
            Input::Key(key) if key.down => self.key(key),
            Input::Items(_, at) => self.menu(at),
            _ => {}
        }
    }
    fn mouse(&mut self, mouse: Mouse) {
        if self.pointer != Some((mouse.x, mouse.y)) || mouse.changed != 0 {
            self.focus = None;
        }
        self.pointer = Some((mouse.x, mouse.y));
        self.dirty = true;
        if self.drag.is_some() {
            self.slide(mouse.x);
            if mouse.down & 1 == 0 {
                self.let_go();
            }
            return;
        }
        if self.bar {
            self.pull(mouse.y);
            self.bar = mouse.down & 1 != 0;
            return;
        }
        if mouse.lines != 0 {
            self.wheel(-mouse.lines);
        }
        let zone = self.zone();
        self.point();
        if mouse.pressed(1) {
            self.held = zone.clone();
            self.found = None;
            let act = zone.as_ref().map(|(_, act)| act.clone());
            self.asking = act == Some(Act::Search); // видно сразу, как нажали, а не когда отпустили
            if !matches!(act, Some(Act::Edit(key)) if self.edit.as_ref().is_some_and(|edit| edit.key == key)) {
                self.commit();
            }
            match act {
                Some(Act::Slide(what)) => self.hold(what, mouse.x),
                Some(Act::Bar) => {
                    (self.bar, self.seeking) = (true, 0);
                    self.pull(mouse.y);
                }
                Some(Act::Twice) => {
                    self.facts.busy.retain(|one| *one != "twice");
                    if mouse.twice {
                        self.facts.busy.push("twice");
                    }
                }
                None if self.over.as_ref().is_some_and(over::light) && !self.on_plate(mouse.x, mouse.y) => self.act(Act::No),
                _ => {}
            }
        }
        if mouse.released(1) {
            let held = self.held.take();
            if let Some((_, act)) = zone.filter(|zone| held.as_ref() == Some(zone)) {
                self.act(act);
            }
        }
    }
    fn on_plate(&self, x: i32, y: i32) -> bool {
        self.over.as_ref().is_some_and(|over| over.place(&self.screen, &self.words, &mut self.wrapped.borrow_mut(), self.size).has(x, y))
    }
    fn wheel(&mut self, lines: i32) {
        let size = self.size;
        match &mut self.over {
            None => self.scroll(lines * LINE * 2),
            Some(over) => {
                let (count, rows) = (over.matching().len(), over.rows(size));
                if let Over::List { top, .. } = over {
                    *top = top.saturating_add_signed(lines as isize).min(count.saturating_sub(rows));
                }
            }
        }
    }
    /// В списке выбрана та строка, над которой указатель.
    fn point(&mut self) {
        let Some((x, y)) = self.pointer else { return };
        let place = self.zones(Part::Plate).iter().position(|zone| zone.at.has(x, y));
        let rows = self.over.as_ref().map_or(0, |over| over.rows(self.size).min(over.matching().len()));
        if let (Some(Over::List { top, cursor, .. }), Some(place)) = (&mut self.over, place)
            && place < rows
        {
            *cursor = *top + place;
        }
    }
    /// Тащат полосу прокрутки.
    fn pull(&mut self, y: i32) {
        let (view, last) = (self.view(), self.last_top());
        let thumb = (view.h * view.h / (last + view.h)).max(28);
        self.top = ((y - view.y - thumb / 2) * last / (view.h - thumb).max(1)).clamp(0, last);
    }

    // ---- Ползунки ----

    fn hold(&mut self, what: Slide, x: i32) {
        let zone = self.zones(Part::Page).iter().find(|zone| zone.act == Act::Slide(what.clone())).map(|zone| zone.at);
        let Some(track) = zone.map(page::track_of) else { return };
        let Some((value, low, high, step)) = self.range(&what) else { return };
        self.drag = Some(Drag { what, track, low, high, step, value });
        self.slide(x);
    }
    /// Что ползунок показывает сейчас, пределы и шаг.
    fn range(&self, wanted: &Slide) -> Option<(i32, i32, i32, i32)> {
        self.rows().iter().find_map(|row| match &row.control {
            Control::Slide { what, value, low, high, step, .. } if what == wanted => Some((*value, *low, *high, *step)),
            _ => None,
        })
    }
    fn slide(&mut self, x: i32) {
        let Some(drag) = &mut self.drag else { return };
        let along = (drag.high - drag.low) * (x - drag.track.x).clamp(0, drag.track.w);
        let steps = (along + drag.step * drag.track.w / 2) / (drag.step * drag.track.w).max(1);
        let value = (drag.low + steps * drag.step).min(drag.high);
        if value != drag.value {
            drag.value = value;
            // Громкость слышно сразу. Настройка пишется на диск, поэтому — когда отпустят.
            match drag.what.clone() {
                Slide::Volume(number) => self.give(Job::Volume(number, value as u32)),
                Slide::Program(name) => self.give(Job::Program(name, value as u32)),
                Slide::Setting(_) => {}
            }
        }
        self.slid();
    }
    /// Пока ползунок держат, на экране — его значение, что бы ни говорили службы.
    fn slid(&mut self) {
        let Some(Drag { what, value, .. }) = &self.drag else { return };
        let (what, value) = (what.clone(), *value);
        self.shown(&what, value);
    }
    fn shown(&mut self, what: &Slide, value: i32) {
        match what {
            Slide::Setting(key) => self.facts.put(key, Some(&value.to_string())),
            Slide::Volume(number) => self.facts.outputs.iter_mut().filter(|one| one.number == *number).for_each(|one| one.volume = value as _),
            Slide::Program(name) => self.facts.streams.iter_mut().filter(|one| facts::word(&one.from) == *name).for_each(|one| one.program = value as _),
        }
    }
    fn let_go(&mut self) {
        if let Some(Drag { what: Slide::Setting(key), value, .. }) = self.drag.take() {
            self.set(key, Some(value.to_string()));
        }
    }
    /// Клавишами: на шаг вправо или влево.
    fn nudge(&mut self, what: Slide, by: i32) {
        let Some((value, low, high, step)) = self.range(&what) else { return };
        let value = (value + by * step).clamp(low, high);
        self.shown(&what, value);
        match what {
            Slide::Setting(key) => self.set(key, Some(value.to_string())),
            Slide::Volume(number) => self.give(Job::Volume(number, value as u32)),
            Slide::Program(name) => self.give(Job::Program(name, value as u32)),
        }
    }

    // ---- Клавиши ----

    fn key(&mut self, key: Key) {
        self.dirty = true;
        if self.over.is_some() {
            return self.key_over(key);
        }
        let back = key.shift;
        if let Some(edit) = &mut self.edit {
            match key.code {
                INPUT_KEY_ESC => self.edit = None,
                INPUT_KEY_ENTER | INPUT_KEY_PAD_ENTER => self.commit(),
                INPUT_KEY_TAB => {
                    self.commit();
                    self.next(back);
                }
                _ => drop(edit.line.key(&key)),
            }
            return;
        }
        let slider = self.slider();
        let page = self.view().h - 60;
        match key.code {
            INPUT_KEY_ESC => {
                self.query.clear();
                (self.found, self.asking) = (None, false);
            }
            INPUT_KEY_BACKSPACE => drop(self.query.pop()),
            INPUT_KEY_TAB if !key.alt => self.next(back),
            INPUT_KEY_LEFT | INPUT_KEY_RIGHT if slider.is_some() => self.nudge(slider.unwrap(), if key.code == INPUT_KEY_LEFT { -1 } else { 1 }),
            INPUT_KEY_LEFT => self.step(-1, 0),
            INPUT_KEY_RIGHT => self.step(1, 0),
            INPUT_KEY_UP => self.step(0, -1),
            INPUT_KEY_DOWN => self.step(0, 1),
            INPUT_KEY_PAGE_UP => self.scroll(-page),
            INPUT_KEY_PAGE_DOWN => self.scroll(page),
            INPUT_KEY_HOME => self.scroll(i32::MIN / 2),
            INPUT_KEY_END => self.scroll(i32::MAX / 2),
            INPUT_KEY_ENTER | INPUT_KEY_PAD_ENTER => match self.zone() {
                Some((_, act)) => self.act(act),
                // Искали и нажали Enter: первое найденное.
                None => {
                    if let Some(Row { control: Control::Whole(act), .. }) = self.rows().into_iter().next() {
                        self.act(act);
                    }
                }
            },
            _ => {
                let Some(sign) = key.sign.filter(|_| !key.ctrl && !key.alt) else { return };
                if sign == ' ' && self.query.is_empty() {
                    if let Some((_, _, act)) = self.focus.clone() {
                        self.act(act);
                    }
                } else if self.query.chars().count() < 40 {
                    self.query.push(sign);
                    (self.top, self.focus, self.asking) = (0, None, true);
                }
            }
        }
    }
    /// Ползунок, на котором стоит выделение: его двигают стрелками.
    fn slider(&self) -> Option<Slide> {
        match &self.focus {
            Some((_, _, Act::Slide(what))) => Some(what.clone()),
            _ => None,
        }
    }
    fn focus_on(&mut self, part: Part, number: usize) {
        let Some(zone) = self.zones(part).get(number) else { return };
        let (at, act) = (zone.at, zone.act.clone());
        self.focus = Some((part, number, act));
        if part == Part::Page {
            let view = self.view();
            if at.y < view.y + 14 {
                self.scroll(at.y - view.y - 14);
            } else if at.bottom() > view.bottom() - 30 {
                self.scroll(at.bottom() - view.bottom() + 30);
            }
        }
    }
    /// Tab: следующее место — по порядку, вкладки и страница по кругу.
    fn next(&mut self, back: bool) {
        let (sides, pages) = (self.zones(Part::Side).len(), self.zones(Part::Page).iter().filter(|zone| zone.act != Act::Bar).count());
        let now = match &self.focus {
            Some((Part::Side, number, _)) => *number,
            Some((_, number, _)) => sides + number,
            None => self.tab, // дальше — то, что за выбранной вкладкой
        };
        let all = sides + pages;
        let mut to = if back { (now + all - 1) % all } else { (now + 1) % all };
        if self.focus.as_ref().is_none_or(|(part, ..)| *part == Part::Side) && !back {
            to = if pages > 0 { sides } else { to };
        }
        if to < sides { self.focus_on(Part::Side, to) } else { self.focus_on(Part::Page, to - sides) }
    }
    /// Стрелки: ближайшее место в ту сторону.
    fn step(&mut self, dx: i32, dy: i32) {
        // Первая же стрелка показывает, где мы: на выбранной вкладке.
        let (part, number) = match &self.focus {
            Some((part, number, _)) => (*part, *number),
            None => {
                let part = if self.query.is_empty() { Part::Side } else { Part::Page };
                let start = self.zones(part).iter().position(|zone| part == Part::Page || zone.act == Act::Tab(self.tab));
                return if let Some(start) = start {
                    self.focus_on(part, start)
                };
            }
        };
        if part == Part::Side && dx > 0 {
            let top = self.view().y;
            if let Some(first) = self.zones(Part::Page).iter().position(|zone| zone.at.bottom() > top && zone.act != Act::Bar) {
                self.focus_on(Part::Page, first);
            }
            return;
        }
        let zones = self.zones(part);
        let Some(from) = zones.get(number).map(|zone| zone.at) else { return };
        let middle = |at: Rect| (at.x + at.w / 2, at.y + at.h / 2);
        let (x, y) = middle(from);
        let far = |at: Rect| {
            let (to_x, to_y) = middle(at);
            if dx != 0 {
                let beside = at.y < from.bottom() && from.y < at.bottom() && (to_x - x) * dx > 0;
                return beside.then(|| (to_x - x).abs());
            }
            let beyond = if dy > 0 { at.y >= from.bottom() - 6 } else { at.bottom() <= from.y + 6 };
            beyond.then(|| (to_y - y).abs() * 8 + (to_x - x).abs())
        };
        let best = zones.iter().enumerate().filter(|(_, zone)| zone.act != Act::Bar).filter_map(|(number, zone)| far(zone.at).map(|far| (far, number))).min();
        let view = self.view();
        match best {
            // До следующего места далеко, а между ними есть что читать: сначала прокрутим.
            Some((_, to)) if part == Part::Page && dy != 0 && (zones[to].at.y > view.bottom() + view.h / 2 || zones[to].at.bottom() < view.y - view.h / 2) => {
                self.scroll(dy * view.h / 2)
            }
            Some((_, to)) => {
                self.focus_on(part, to);
                if let (Part::Side, Some((_, _, Act::Tab(tab)))) = (part, &self.focus) {
                    let tab = *tab;
                    self.go(tab, None);
                }
            }
            None if part == Part::Page && dx < 0 => {
                let tab = self.zones(Part::Side).iter().position(|zone| zone.act == Act::Tab(self.tab));
                self.focus_on(Part::Side, tab.unwrap_or(0));
            }
            None if part == Part::Page && dy != 0 => self.scroll(dy * 80),
            None => {}
        }
    }
    fn key_over(&mut self, key: Key) {
        // Анкета с паролем показывает язык ввода и Caps Lock: после любой клавиши они могли стать другими.
        if matches!(&self.over, Some(Over::Form { fields, .. }) if fields.iter().any(|entry| entry.secret)) {
            over::look_at_keyboard();
            self.dirty = true;
        }
        let size = self.size;
        let rows = self.over.as_ref().map_or(1, |over| over.rows(size)) as isize;
        let count = self.over.as_ref().map_or(0, |over| over.matching().len());
        match (self.over.as_mut().unwrap(), key.code) {
            (Over::Form { wait: true, .. }, _) => {}
            (_, INPUT_KEY_ESC) => self.act(Act::No),
            (Over::List { query, top, cursor, .. }, code) => {
                let by = match code {
                    INPUT_KEY_ENTER | INPUT_KEY_PAD_ENTER => {
                        if let Some(act) = self.over.as_ref().and_then(Over::yes) {
                            self.act(act);
                        } else if let Some(Over::List { places: Some(places), .. }) = &mut self.over {
                            places.since = 0; // Enter — «я набрал»: ищем сразу
                        }
                        return;
                    }
                    INPUT_KEY_UP => -1,
                    INPUT_KEY_DOWN | INPUT_KEY_TAB => 1,
                    INPUT_KEY_PAGE_UP => -rows,
                    INPUT_KEY_PAGE_DOWN => rows,
                    INPUT_KEY_HOME => isize::MIN / 2,
                    INPUT_KEY_END => isize::MAX / 2,
                    INPUT_KEY_BACKSPACE => {
                        query.pop();
                        (*top, *cursor) = (0, 0);
                        return;
                    }
                    _ => {
                        if let Some(sign) = key.sign.filter(|_| !key.ctrl && !key.alt) {
                            query.push(sign);
                            (*top, *cursor) = (0, 0);
                        }
                        return;
                    }
                };
                *cursor = (*cursor as isize).saturating_add(by).clamp(0, count.saturating_sub(1) as isize) as usize; // не нашлось ничего — стоим на месте
                *top = (*top).clamp((*cursor + 1).saturating_sub(rows as usize), *cursor);
            }
            (Over::Form { fields, now, trouble, .. }, code) => match code {
                INPUT_KEY_ENTER | INPUT_KEY_PAD_ENTER if *now + 1 == fields.len() => self.act(Act::Yes),
                INPUT_KEY_TAB if key.shift => *now = (*now + fields.len() - 1) % fields.len(),
                INPUT_KEY_UP => *now = now.saturating_sub(1),
                INPUT_KEY_TAB => *now = (*now + 1) % fields.len(),
                INPUT_KEY_DOWN | INPUT_KEY_ENTER | INPUT_KEY_PAD_ENTER => *now = (*now + 1).min(fields.len() - 1),
                _ => {
                    if fields[*now].line.key(&key) {
                        *trouble = None;
                    }
                }
            },
            (_, INPUT_KEY_LEFT | INPUT_KEY_RIGHT | INPUT_KEY_TAB | INPUT_KEY_UP | INPUT_KEY_DOWN) => {
                let count = self.zones(Part::Plate).len().max(1);
                let now = self.focus.as_ref().map_or(0, |(_, number, _)| *number);
                self.focus_on(Part::Plate, (now + 1) % count);
            }
            (_, INPUT_KEY_ENTER | INPUT_KEY_PAD_ENTER) => {
                if let Some((_, act)) = self.zone() {
                    self.act(act);
                }
            }
            _ => {}
        }
    }

    /// Человек показывает своё сочетание клавиш. Что он нажал вместе, решаем, когда отпустит всё.
    fn catch(&mut self, key: Key) {
        self.dirty = true;
        let Some(Over::Catch { down, chord, trouble }) = &mut self.over else { return };
        let code = key.code as u8;
        if !key.down {
            down.retain(|one| *one != code);
            if !down.is_empty() || *chord == Chord::default() {
                return;
            }
            if chord.good() {
                let act = Act::Set("input.switch", Some(chord.write()));
                return self.act(act);
            }
            (*trouble, *chord) = (true, Chord::default());
            return;
        }
        if key.code == INPUT_KEY_ESC && down.is_empty() {
            return self.act(Act::No);
        }
        if down.is_empty() {
            (*chord, *trouble) = (Chord::default(), false);
        }
        if !down.contains(&code) {
            down.push(code);
        }
        // Клавишу Windows окнам не показывают: о ней говорит признак.
        let first = INPUT_KEY_LEFT_CTRL as u8;
        let held = down.iter().filter(|&&one| one >= first).fold(if key.gui { chord::GUI } else { 0 }, |held, one| held | 1 << (one - first));
        let main = down.iter().copied().find(|&one| one < first).unwrap_or(0);
        if chord.key == 0 || main != 0 {
            *chord = Chord::of(held, main);
        }
    }

    // ---- Меню правой кнопки ----

    fn menu(&mut self, at: Option<(i32, i32)>) {
        if self.over.is_some() {
            return;
        }
        let y = at.map_or(self.view().y, |(_, y)| y) - self.view().y + self.top;
        let rows = self.rows();
        let (tops, _) = self.heights(&rows);
        let right = at.is_none_or(|(x, _)| x > SIDE);
        let usual = tops.iter().rposition(|place| place.top <= y).filter(|_| right).and_then(|number| rows[number].usual.clone());
        let mut menu = Menu::new("app_settings", self.words.say("settings"));
        if let Some(act) = usual {
            menu.add(act, "restart", self.words.say("usual"), "");
        }
        menu.add(Act::Search, "search", self.words.say("search"), "");
        if let Ok(shown) = menu.show(self.window, at, (SIDE + 40, HEAD), &self.choice) {
            self.offered = shown;
        }
    }
    /// Список под кнопкой: насколько далеко пускать эту программу в сеть.
    fn list_access(&mut self, program: String) {
        let act = Act::Access(program.clone());
        let Some(field) = self.zones(Part::Page).iter().find(|zone| zone.act == act).map(|zone| zone.at) else { return };
        let now = Access::read(self.facts.get(&Access::key(&program)));
        let mut list = Menu::new("", "");
        for access in Access::ALL {
            list.add(Act::Give(program.clone(), access), "", self.words.say(access.word()), "").now(access == now);
        }
        if let Ok(shown) = list.under(self.window, field, &self.choice) {
            (self.offered, self.listed) = (shown, Some(program));
        }
    }
    fn chosen(&mut self, event: Event) {
        // Списка больше нет: из него выбрали или его просто закрыли. Весть о прежнем списке, на месте которого открыт новый, нового не касается.
        if self.offered.closed(&event) {
            self.dirty |= self.listed.take().is_some();
        }
        if let Some(act) = self.offered.chosen(&event) {
            self.act(act);
        }
    }

    // ---- Действия ----

    /// Перейти на вкладку, а на ней — к строке.
    fn go(&mut self, tab: usize, row: Option<&'static str>) {
        self.commit();
        if tab != self.tab || row.is_some() {
            self.top = 0;
        }
        if tab != self.tab {
            self.tab = tab;
            self.facts.busy.retain(|one| !["code", "journal", "modules", "certificates", "twice"].contains(one));
        }
        self.found = row;
        LOOK.give(Job::Look(tab, true));
        if tab == tabs::BLUETOOTH && self.listening.is_none() {
            let listen = |air: &Service| air.watch(BLUETOOTH_WATCH, &[], &self.air).is_ok();
            self.listening = Service::open("bluetooth").ok().filter(listen);
        }
        if tab == tabs::NETWORK && self.facts.heard.is_none() {
            self.give(Job::Scan);
        }
        self.seeking = if row.is_some() { os::clock_us() + 1_500_000 } else { 0 };
        self.reach();
        self.dirty = true;
    }
    /// Показать строку, к которой пришли.
    fn reach(&mut self) {
        let Some(row) = self.found.filter(|_| os::clock_us() < self.seeking) else { return };
        let rows = self.rows();
        if let Some(place) = rows.iter().position(|one| one.id == row) {
            self.top = (self.heights(&rows).0[place].top - 40).clamp(0, self.last_top());
        }
    }
    fn act(&mut self, act: Act) {
        self.dirty = true;
        // Кнопка без слов носит с собой слова подсказки; само дело — внутри.
        let act = match act {
            Act::Named(_, inner) => *inner,
            plain => plain,
        };
        // Выбрали в списке или ответили — плита своё сделала. Папка и поле анкеты её не закрывают.
        let stays = matches!(act, Act::Yes | Act::No | Act::Field(_) | Act::Dialog(_));
        if self.over.is_some() && !stays {
            self.turn_back(); // занялись другим, не ответив «Оставить»
            (self.over, self.focus) = (None, None);
        }
        match act {
            Act::Tab(tab) => {
                self.query.clear();
                self.asking = false;
                self.go(tab, None);
            }
            Act::Go(tab, row) => {
                self.query.clear();
                (self.focus, self.asking) = (None, false);
                self.go(tab, Some(row));
            }
            Act::Set(key, value) => self.set(key, value),
            Act::Sets(all) => self.sets(all),
            Act::Risky(key, value) => self.risk(vec![(key.into(), value)], None),
            Act::Risks(all) => self.risk(all, None),
            Act::Do(job) => self.give(job),
            Act::Access(program) => self.list_access(program),
            Act::Give(program, access) => {
                match access.give(&self.settings, &program) {
                    Ok(()) => self.facts.put(&Access::key(&program), access.value()),
                    Err(error) => self.say("error.setting", error.to_string()),
                }
                LOOK.give(Job::Look(self.tab, false));
            }
            Act::Edit(key) => {
                // Поле уже открыто — нажатие в нём ставит курсор к этой букве.
                let at = self.zones(Part::Page).iter().find(|zone| zone.act == act).map(|zone| zone.at);
                let x = self.pointer.filter(|_| self.focus.is_none()).map(|(x, _)| x);
                if let (Some(edit), Some(at), Some(x)) = (self.edit.as_mut().filter(|edit| edit.key == key), at, x) {
                    page::put(&self.screen, &mut edit.line, at, x);
                } else if self.edit.as_ref().is_none_or(|edit| edit.key != key) {
                    self.commit();
                    self.edit = Some(Edit { key, line: Line::new(self.facts.get(key)) });
                }
            }
            Act::Dialog(what) => {
                over::look_at_keyboard(); // анкета с паролем сразу покажет язык ввода и Caps Lock
                self.ask(Over::open(what, &self.words, &self.facts))
            }
            Act::Unfold(what) => {
                if self.facts.busy.contains(&what) {
                    self.facts.busy.retain(|one| *one != what);
                } else {
                    self.facts.busy.push(what);
                }
            }
            Act::Yes => self.yes(),
            Act::No => {
                self.turn_back();
                (self.over, self.focus) = (None, None);
            }
            Act::Field(number) => {
                let at = self.zones(Part::Plate).iter().find(|zone| zone.act == act).map(|zone| zone.at);
                let x = self.pointer.filter(|_| self.focus.is_none()).map(|(x, _)| x);
                if let Some(Over::Form { now, fields, .. }) = &mut self.over {
                    *now = number;
                    if let (Some(at), Some(x), Some(entry)) = (at, x, fields.get_mut(number)) {
                        entry.line.secret = entry.secret;
                        page::put(&self.screen, &mut entry.line, at, x);
                    }
                }
            }
            // Named сюда не доходит: его дело вынуто в начале.
            Act::Search => self.asking = true,
            Act::Slide(_) | Act::Twice | Act::Bar | Act::Named(..) => {}
        }
    }
    /// Показать плиту.
    fn ask(&mut self, over: Over) {
        // «Оставить так?» никто не перебивает: вместе с этим вопросом пропало бы и то, что нужно вернуть. Остальное подождёт ответа.
        if matches!(self.over, Some(Over::Keep { .. })) {
            self.later = Some(over);
            return;
        }
        if let Over::List { files: Some((purpose, path)), .. } = &over {
            WORK.give(Job::Folder(*purpose, path.clone()));
        }
        // Сразу под клавишами — безопасный ответ: на опасный вопрос — «Нет», на «Оставить?» — «Вернуть».
        let place = match &over {
            Over::Ask { danger, .. } => usize::from(*danger),
            Over::Keep { .. } => 1,
            _ => 0,
        };
        let buttons = matches!(over, Over::Ask { .. } | Over::Keep { .. } | Over::Say { .. });
        let answer = if place == 0 && matches!(over, Over::Ask { .. }) { Act::Yes } else { Act::No };
        self.focus = buttons.then_some((Part::Plate, place, answer));
        self.held = None;
        self.over = Some(over);
        self.dirty = true;
    }
    /// Кнопка «да» на плите.
    fn yes(&mut self) {
        let Some(over) = self.over.take() else { return };
        self.focus = None;
        if matches!(over, Over::Keep { .. }) {
            trial::end(&self.settings);
            return self.answered_keep();
        }
        let Over::Form { what, title, about, mut fields, now, .. } = over else { return };
        if let Dialog::Ask("air.code", ..) = what {
            let code = fields[0].line.text.trim().parse().unwrap_or(0);
            return self.give(Job::AirAnswer(true, code));
        }
        let (trouble, acts) = match over::filled(&what, &fields) {
            Ok(acts) => (None, acts),
            Err(trouble) => (Some(trouble), Vec::new()),
        };
        // Вход в сеть длится до полуминуты: анкета ждёт, чтобы при ошибке пароль не набирать заново.
        let wait = matches!(what, Dialog::Join(_) | Dialog::Hidden) && trouble.is_none();
        if wait || trouble.is_some() {
            self.over = Some(Over::Form { what: what.clone(), title, about, fields, now, trouble, wait });
        } else {
            fields.iter_mut().filter(|field| field.secret).for_each(|field| field.line.text.clear());
        }
        for act in acts {
            match act {
                Act::Do(job) => self.give(job),
                act => self.act(act),
            }
        }
    }
    fn before(&self, key: &str) -> Option<String> {
        self.facts.has(key).then(|| self.facts.get(key).into())
    }
    /// Поставить то, с чем может пропасть картинка или сеть, и спросить «Оставить так?» — на ответ 15 секунд. Прежнее сначала записывается отдельно: оно
    /// вернётся, даже если Evo сейчас выключат. Что-то не записалось — не меняется ничего. `back` — что вернуть, если кроме этих меняли и другие.
    fn risk(&mut self, new: Vec<Change>, back: Option<Vec<Change>>) {
        self.turn_back(); // прошлый такой вопрос, если на него ещё не ответили
        let back = back.unwrap_or_else(|| new.iter().map(|(key, _)| (key.clone(), self.before(key))).collect());
        let mut risky = back.clone();
        risky.retain(|(key, _)| copy::RISKY.contains(&key.as_str()));
        let done = trial::begin(&self.settings, &risky).and_then(|()| new.iter().try_for_each(|(key, value)| self.write(key, value.clone())));
        match done {
            Ok(()) => self.ask(Over::Keep { until: os::clock_us() + KEEP, back }),
            Err(error) => {
                let _ = self.put_back(back); // не вернулось — запись осталась, а сказать нужно о первой неудаче
                self.say("error.setting", error.to_string());
            }
        }
    }
    /// Не ответили или сказали «Вернуть»: всё как было.
    fn turn_back(&mut self) {
        let Some(Over::Keep { back, .. }) = &mut self.over else { return };
        let back = core::mem::take(back);
        (self.over, self.focus) = (None, None);
        match self.put_back(back) {
            Ok(()) => self.answered_keep(),
            Err(error) => self.say("error.setting", error.to_string()),
        }
    }
    /// Прежние значения — на место, все, какие получится. Не получилось — запись о них остаётся, и вернёт их следующий запуск.
    fn put_back(&mut self, back: Vec<Change>) -> Result {
        let mut done = Ok(());
        for (key, value) in back {
            done = done.and(self.write(&key, value));
        }
        if done.is_ok() {
            trial::end(&self.settings);
        }
        done
    }
    /// На «Оставить так?» ответили: теперь можно показать то, что ждало.
    fn answered_keep(&mut self) {
        self.dirty = true;
        if let Some(over) = self.later.take() {
            self.ask(over);
        }
    }
    /// Записать настройку; `None` или пусто — убрать её.
    fn set(&mut self, key: &str, value: Option<String>) {
        if let Err(error) = self.write(key, value) {
            self.say("error.setting", error.to_string());
        }
    }
    /// Несколько настроек об одном: место погоды — это и координаты, и страна, и название. Не записалась одна — возвращаем и остальные, иначе
    /// под названием одного города показывалась бы погода другого.
    fn sets(&mut self, all: Vec<(&'static str, Option<String>)>) {
        let mut back = Vec::new();
        for (key, value) in all {
            let old = match self.settings.get(key) {
                Err(Error::NOT_FOUND) => Ok(None),
                got => got.map(Some),
            };
            match old.and_then(|old| self.write(key, value).map(|()| old)) {
                Ok(old) => back.push((key, old)),
                Err(error) => {
                    for (key, old) in back.into_iter().rev() {
                        if let Err(error) = self.write(key, old) {
                            os::error!("cannot put {key} back: {error}");
                        }
                    }
                    return self.say("error.setting", error.to_string());
                }
            }
        }
    }
    fn write(&mut self, key: &str, value: Option<String>) -> Result {
        let value = value.filter(|value| !value.is_empty());
        let done = match &value {
            Some(value) if key == "net.proxy.password" => self.settings.set_secret(key, value),
            Some(value) => self.settings.set(key, value),
            None => match self.settings.remove(key) {
                Err(Error::NOT_FOUND) => Ok(()),
                done => done,
            },
        };
        if done.is_ok() {
            self.facts.put(key, value.as_deref());
        }
        LOOK.give(Job::Look(self.tab, false));
        self.dirty = true;
        done
    }
    /// Правка поля кончилась: записать.
    fn commit(&mut self) {
        let Some(Edit { key, line }) = self.edit.take() else { return };
        let secret = key == "net.proxy.password";
        let text = if secret { line.text.as_str() } else { line.text.trim() };
        // Поле, где только пробуют клавиатуру, и пустой пароль, который не трогали, — не настройки.
        if key != "try" && text != self.facts.get(key) && !(secret && text.is_empty()) {
            self.set(key, Some(text.into()));
        }
        self.dirty = true;
    }
    fn say(&mut self, key: &str, detail: String) {
        let more = self.words.maybe(&(String::from(key) + "?")).unwrap_or("");
        let about = [detail.as_str(), more].iter().filter(|part| !part.is_empty()).copied().collect::<Vec<_>>().join("\n");
        self.ask(Over::Say { title: self.words.say(key).into(), about, trouble: !key.ends_with(".done") });
    }
    fn give(&mut self, job: Job) {
        if job.interruption().is_some() && self.interrupt.active(&self.screen) {
            return;
        }
        let name = job.name();
        if !name.is_empty() {
            if self.facts.busy.contains(&name) {
                return; // это уже делается
            }
            self.facts.busy.push(name);
        }
        if job.quick() {
            QUICK.give(job)
        } else {
            WORK.give(job)
        }
        self.dirty = true;
    }
    /// Дело сделано, или пришла новость.
    fn done(&mut self, done: Done) {
        self.dirty = true;
        match done {
            Done::Blocked(job, info) => {
                if let Some(title) = job.interruption()
                    && let Err(error) = self.interrupt.show(&self.screen, self.words, title, job, info)
                {
                    self.say("error.other", format!("{error}"));
                }
            }
            Done::News(news) => {
                news(&mut self.facts);
                self.slid();
                self.reach();
                self.question();
            }
            Done::Finished(name) => {
                self.facts.busy.retain(|one| *one != name);
                LOOK.give(Job::Look(self.tab, true));
            }
            Done::Say(key, detail) => self.say(key, detail),
            Done::Cleaned(kbytes) => self.say("cache.done", [self.words.say("cache.freed"), &tabs::size(&self.words, kbytes)].join(" ")),
            Done::Folder(purpose, path, found) => {
                let words = self.words;
                if let Some(Over::List { files: Some(files), all, wait, .. }) = &mut self.over
                    && *files == (purpose, path.clone())
                {
                    *wait = false;
                    *all = over::folder(purpose, &path, found.unwrap_or_default(), &words);
                }
            }
            Done::Places(asked, found) => {
                // Пока шёл ответ, могли набрать другое: тогда этот ответ уже не нужен.
                if let Some(Over::List { places: Some(places), all, wait, .. }) = &mut self.over
                    && places.asked == asked
                {
                    *wait = false;
                    places.trouble = found.is_err();
                    *all = over::places(&found.unwrap_or_default());
                }
            }
            Done::Joined(0) => {
                if let Some(Over::Form { what: Dialog::Join(_) | Dialog::Hidden, .. }) = &self.over {
                    self.over = None;
                }
            }
            Done::Joined(why) => match &mut self.over {
                Some(Over::Form { what: Dialog::Join(_) | Dialog::Hidden, trouble, wait, .. }) => (*trouble, *wait) = (Some(over::wifi_why(why)), false),
                _ => self.say(over::wifi_why(why), String::new()),
            },
            Done::Risky(risky, back) => self.risk(risky, Some(back)),
            // Из файла: какому серверу верить с ним, говорит человек.
            Done::Met(host, certificate, about) if host.is_empty() => {
                let what = Dialog::Certificate(certificate, facts::word(&about.name), about.flags & TLS_CENTER != 0);
                self.ask(Over::open(what, &self.words, &self.facts));
            }
            Done::Met(host, certificate, about) => {
                let title = self.words.say("ask.trust").into();
                let about = [host.clone(), facts::word(&about.name), self.words.say("ask.trust?").into()].join("\n");
                self.ask(Over::Ask { title, about, yes: "yes", act: Act::Do(Job::Trust(host, certificate)), no: None, danger: true });
            }
            Done::Changed => self.changed_settings(),
        }
    }
    fn aired(&mut self, event: Event) {
        if event.code == BLUETOOTH_PAIRED && event.arg[0] != BLUETOOTH_WHY_NONE {
            self.say("air.failed", self.words.say(tabs::why(event.arg[0])).into());
        }
        LOOK.give(Job::Look(tabs::BLUETOOTH, false));
    }
    /// Устройство Bluetooth ждёт ответа: показать вопрос. На один вопрос отвечают один раз.
    fn question(&mut self) {
        let Some(air) = &self.facts.air else { return };
        let now = (air.question.question as u8, air.question.code);
        if now != self.answered && self.over.is_none() {
            let over = over::air_question(&air.question, &self.words);
            self.answered = now;
            if let Some(over) = over {
                self.ask(over);
            }
        }
    }
}

impl Facts {
    /// Показать настройку такой, какой она станет: служба подтвердит чуть позже.
    fn put(&mut self, key: &str, value: Option<&str>) {
        self.settings.retain(|one| one.key != key);
        if let Some(value) = value {
            self.settings.push(Setting { key: key.into(), value: value.into(), secret: false });
        }
    }
}
