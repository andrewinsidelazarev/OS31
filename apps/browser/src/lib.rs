//! TSafari: браузер OS31.
//!
//! ЧТО ГДЕ. Страницу понимает движок — библиотеки `js` (язык JavaScript) и `web` (HTML, CSS, раскладка, рисование); об ОС они не знают. Здесь —
//! программа вокруг него: `engine.rs` — поток, в котором живёт страница; `glass.rs` — всё, что попадает на экран; `bar.rs` — глобус, кнопки и
//! строка адреса; `skin.rs` — их цвета; `net.rs` и `inflate.rs` — сеть; `cache.rs` — кэш на диске; `photos.rs` — картинки; `saving.rs` и
//! `card.rs` — скачивание; `disk.rs` и `book.rs` — шрифты, печенье, закладки; `pages.rs` — свои страницы; `menu.rs` и `keys.rs` — меню и клавиши.
//!
//! Здесь, в главном потоке, — окно, мышь, клавиши и время. Он никогда не ждёт страницу.
#![no_std]
use bar::{Bar, Button, Wish};
use card::Card;
use core::time::Duration;
use engine::{Aim, Face, Order};
use glass::Glass;
use menu::Do;
use os::{
    Message, Mutex, Port, Result,
    abi::*,
    alloc::{format, string::String, sync::Arc, vec, vec::Vec},
    clipboard,
    menu::{Menu, Shown},
    screen::*,
    settings::{News, Settings},
    shell::Shell,
    time::Clock,
    words::{Language, Words},
};
use skin::Skin;
use web::css::{color, sheet};

mod bar;
mod book;
mod cache;
mod card;
mod disk;
mod engine;
mod glass;
mod inflate;
mod keys;
mod menu;
mod net;
mod pages;
mod photos;
mod saving;
mod skin;
mod snapshot;

os::program!(main);

static LANGUAGES: [Language; 3] = [
    Language { mark: "en", name: "English", words: include_str!("../words/en.txt") },
    Language { mark: "ru", name: "Русский", words: include_str!("../words/ru.txt") },
    Language { mark: "it", name: "Italiano", words: include_str!("../words/it.txt") },
];
/// Номера плашек стекла.
const LIST: u32 = 1;
const FILE: u32 = 3;
const TIP: u32 = 4;
const NOTE: u32 = 5;
/// Столько ждём, пока страница ответит, что под мышью, прежде чем показать меню без этого, мкс.
const MENU_WAIT: u64 = 200_000;
/// Столько — на кнопке, прежде чем появится подсказка.
const TIP_WAIT: u64 = 500_000;
/// Столько видно короткое сообщение.
const NOTE_STAYS: u64 = 8_000_000;
/// Не чаще этого меняем заголовок окна, мкс: у иных страниц вместо названия бегущая строка, а на каждую перемену панель задач рисуется заново.
const TITLE_STAYS: u64 = 1_000_000;
/// Событие «памяти не хватает другой программе». Остальные номера — у службы экрана и у часов, они намного меньше.
const LEND: u32 = 0x4C45_4E44;

struct App {
    glass: Arc<Mutex<Glass>>,
    settings: Settings,
    port: Port,
    /// Сюда оболочка присылает, какой пункт меню или списка выбрали.
    menus: Port,
    offered: Shown<Do>,
    words: Words,
    look: &'static Look,
    skin: &'static Skin,
    window: u32,
    size: (i32, i32),
    full: bool,
    /// Что написано в заголовке окна и с какого времени.
    title: (String, u64),
    bar: Bar,
    face: Face,
    /// Где мышь и какие кнопки на ней нажаты.
    mouse: (i32, i32),
    buttons: i32,
    /// Нажатие начато на странице: пока кнопку не отпустят, мышь — её.
    held: bool,
    aim: Aim,
    /// Просят меню страницы: где и когда попросили. Показываем, когда страница ответит, что в этом месте.
    asked: Option<((i32, i32), u64)>,
    /// Подсказка, которую сейчас показывает оболочка.
    hint: String,
    /// На какой кнопке стоит указатель, с какого времени и видна ли уже подсказка.
    tip: (Option<Button>, u64),
    tip_shown: bool,
    card: Card,
    /// Программы страницы остановились, а человек ещё не знает; и с какого времени висит сообщение об этом.
    stopped: bool,
    /// Сообщение внизу слева: с какого времени оно видно и где. `note_hot` — указатель на его крестике.
    note: Option<(u64, Rect)>,
    note_hot: bool,
    touched: u64,
    /// Нажат один левый Alt, и больше ничего с тех пор не трогали.
    alt: bool,
    finished: bool,
}

fn main() -> Result {
    let settings = Settings::open()?;
    disk::open_profile(&settings);
    let news = News::new(&settings, &["shell.language"])?;
    let screen = Screen::open()?;
    let (port, view, menus) = (Port::new()?, Port::new()?, Port::new()?);
    screen.watch(&view)?;
    // Большому сайту нужно почти всё, что есть на плате, зато лишнее браузер отдаст, как только попросят.
    if let Err(why) = view.lend(LEND) {
        os::warn!("less memory than usual: {why}");
    }
    let clock = Clock::open().ok();
    if let Some(clock) = &clock {
        engine::set_time(clock);
        let _ = clock.watch(&view);
    }
    let look = screen.look();
    let mut app = App {
        glass: Arc::new(Mutex::new(Glass::new(screen))),
        settings,
        port,
        menus,
        offered: Shown::default(),
        words: Words::new(&LANGUAGES),
        look,
        skin: skin::skin(look.light),
        window: 0,
        size: (0, 0),
        full: true,
        title: (String::new(), 0),
        bar: Bar::default(),
        face: Face::default(),
        mouse: (-1, -1),
        buttons: 0,
        held: false,
        aim: Aim::default(),
        asked: None,
        hint: String::new(),
        tip: (None, 0),
        tip_shown: false,
        card: Card::default(),
        stopped: false,
        note: None,
        note_hot: false,
        touched: 0,
        alt: false,
        finished: false,
    };
    app.words.choose(&app.settings);
    book::load();
    photos::start()?;
    cache::start();
    let first = os::arguments().ok().and_then(|text| String::from_utf8(text).ok()).filter(|text| !text.trim().is_empty());
    let first = first.unwrap_or_else(pages::home);
    let mut page = None;
    let mut buffer = vec![0; 1024];
    while !app.finished {
        if app.window == 0 && app.glass.lock().screen.state().is_ok_and(|state| state.ready) {
            app.open_window()?;
        }
        // Окно сначала, страница потом: человек сразу видит, что программа запустилась.
        if page.is_none() && app.window != 0 {
            page = Some(engine::start(app.glass.clone(), engine::Start { view: app.view(), words: app.words, first: first.clone() })?);
        }
        app.tick();
        let mut wait = Duration::from_millis(app.pause());
        for _ in 0..64 {
            let Ok((from, message)) = os::receive_any(&mut buffer, wait) else { break };
            wait = Duration::ZERO;
            if news.hears(&app.settings, from, &message) {
                let previous = app.words.mark();
                app.words.choose(&app.settings);
                engine::order(Order::Speak(app.words));
                app.stain();
                if previous != app.words.mark() && let Some((since, _)) = app.note {
                    // Меняется и ширина плашки. Не продлеваем срок показа и не открываем закрытую.
                    app.note_hot = false;
                    app.draw_note(since);
                }
                continue;
            }
            match message {
                Message::Event(event) if from == view.id() && event.code == CLOCK_CHANGED && clock.is_some() && event.code != SCREEN_CHANGED => {
                    clock.iter().for_each(engine::set_time);
                }
                Message::Event(event) if from == view.id() && event.code == LEND => engine::lend(event.arg[0] as usize),
                Message::Event(event) if from == app.port.id() || from == view.id() => {
                    if let Some(input) = Input::of(event) {
                        app.input(input);
                    }
                }
                Message::Event(event) if from == app.menus.id() => {
                    if let Some(what) = app.offered.chosen(&event) {
                        app.act(what);
                    }
                }
                Message::Gone(_) if from == view.id() => app.finished = true,
                _ => {}
            }
        }
    }
    engine::order(Order::Bye);
    net::stop();
    cache::stop();
    drop(page); // дождаться, пока страница запишет печенье
    Ok(())
}

impl App {
    // ---- Окно ----

    fn view(&self) -> sheet::View {
        let solid = |color: u32| color::rgba((color >> 16) as u8, (color >> 8) as u8, color as u8, 255);
        let bar = sheet::Bar { track: solid(self.skin.scroll_track), thumb: solid(self.skin.scroll_thumb), drag: solid(self.skin.scroll_drag) };
        sheet::View { width: self.size.0 as f32, height: self.size.1 as f32, dark: !self.look.light, bar }
    }
    fn stain(&mut self) {
        self.bar.stain();
        self.card.stain();
    }
    fn open_window(&mut self) -> Result {
        let mut glass = self.glass.lock();
        let name = self.name();
        let title = format!("globe\t{name}");
        self.title = (name, os::clock_us());
        let state = glass.screen.state()?;
        let size = if self.full {
            (state.width, state.height)
        } else {
            let room = glass.screen.room()?;
            (room.w - SCREEN_FRAME_WIDTH as i32, room.h - SCREEN_FRAME_HEIGHT as i32)
        };
        // Меню правой кнопки нужно и на весь экран, а рисует его только оболочка.
        let (full, port) = (self.full, &self.port);
        let open = |glass: &Glass| if full { glass.screen.full_with_menus(&title, port) } else { glass.screen.window_with(size.0, size.1, &title, SCREEN_MENUS, port) };
        // Сначала новое окно, потом закрыть прежнее: иначе клавиша, нажатая между ними, досталась бы кому-то другому. Но если на оба
        // памяти экрана не хватает, прежнее уходит первым.
        let old = core::mem::replace(&mut self.window, 0);
        let mut new = open(&glass);
        if old != 0 {
            let _ = glass.screen.close(old);
            if new.is_err() {
                new = open(&glass);
            }
        }
        (self.window, self.size) = (new?, size);
        let ground = self.skin.paper;
        glass.window(self.window, self.size, ground);
        let mut steps = Steps::new();
        steps.fill(Rect::new(0, 0, self.size.0, self.size.1), ground);
        glass.draw(&steps);
        drop(glass);
        self.bar.size(self.size.0);
        self.card.size(self.size.1);
        (self.tip_shown, self.note) = (false, None);
        engine::order(Order::Size(self.view()));
        engine::order(Order::Paint(Rect::new(0, 0, self.size.0, self.size.1)));
        Ok(())
    }
    /// Сколько ждать событий, мс: пока что-то едет — недолго.
    fn pause(&self) -> u64 {
        let now = os::clock_us();
        if self.bar.moves(now) {
            16
        } else if now - self.touched < 700_000 {
            30
        } else if self.face.loading || self.card.runs() {
            100
        } else {
            250
        }
    }

    /// Заголовок окна: на панели задач и по Alt + Tab человек ищет страницу по её названию.
    fn name(&self) -> String {
        const LONGEST: usize = SCREEN_TITLE_SIZE as usize - 16;
        let mut name = self.face.title.split_whitespace().collect::<Vec<_>>().join(" ");
        if name.is_empty() {
            return self.words.say("title").into();
        }
        if name.len() > LONGEST {
            name.truncate(name.floor_char_boundary(LONGEST));
            name.push('…');
        }
        name
    }
    fn show_title(&mut self, now: u64) {
        if now - self.title.1 < TITLE_STAYS {
            return;
        }
        let name = self.name();
        if name != self.title.0 {
            let _ = self.glass.lock().screen.title(self.window, &name);
            self.title = (name, now);
        }
    }

    // ---- Время ----

    fn tick(&mut self) {
        if self.window == 0 {
            return;
        }
        let now = os::clock_us();
        let face = engine::face();
        if face != self.face {
            self.stopped |= face.stopped && !self.face.stopped;
            self.face = face;
            self.bar.stain();
        }
        if self.bar.tick(&self.face, now) {
            let mut glass = self.glass.lock();
            let cover = self.bar.cover(&glass.screen, self.skin, &self.words, &self.face, now);
            glass.cover(cover);
        }
        let list = {
            let glass = self.glass.lock();
            self.bar.list(&glass.screen, self.skin)
        };
        if let Some(list) = list {
            self.plate(LIST, list);
        }
        if engine::asks_address() && !self.bar.typing() {
            self.bar.open(&self.face.address, now);
        }
        self.show_title(now);
        self.aim = engine::aim();
        self.show_note(now);
        if let Some((at, since)) = self.asked
            && (self.aim.at == at || now - since > MENU_WAIT)
        {
            // Страница занята и молчит — меню всё равно нужно: хотя бы чтобы её остановить. Ссылку прежнего места в него не кладём.
            self.asked = None;
            let nothing = Aim::default();
            let menu = menu::page(&self.words, &self.face, if self.aim.at == at { &self.aim } else { &nothing }, self.full);
            self.offer(menu, None, Some(at));
        }
        self.show_card(now);
        self.show_hint(now);
        if let Some(choice) = engine::choice() {
            let mut menu = Menu::new("", "");
            for (number, (text, can, chosen)) in choice.options.iter().enumerate().filter(|(_, option)| option.1) {
                let _ = can;
                menu.add(Do::Choose(choice.list, number as i32), "", text, "").now(*chosen);
            }
            self.offer(menu, Some(choice.at), None);
        }
    }
    fn plate(&self, number: u32, new: Option<(Rect, Steps)>) {
        let free = self.glass.lock().plate(number, new);
        if let Some(at) = free {
            engine::order(Order::Paint(at));
        }
    }
    /// Скачивание: плашка внизу слева. Если видно сообщение, рисуем выше него.
    fn show_card(&mut self, now: u64) {
        let news = {
            let glass = self.glass.lock();
            self.card.tick(&glass.screen, self.skin, &self.words, self.note.is_some(), now)
        };
        if let Some(card) = news {
            self.plate(FILE, card);
        }
    }
    /// Короткое сообщение внизу слева: программы страницы пришлось остановить.
    fn show_note(&mut self, now: u64) {
        if self.note.is_some_and(|(since, _)| now - since > NOTE_STAYS && !self.note_hot || !self.face.stopped) {
            self.shut_note();
        }
        if core::mem::take(&mut self.stopped) {
            self.note_hot = false;
            self.draw_note(now);
        }
    }
    fn shut_note(&mut self) {
        (self.note, self.note_hot) = (None, false);
        self.plate(NOTE, None);
    }
    /// Над сообщением ли указатель. Крестик под ним светится, как у плашки скачивания.
    fn on_note(&mut self, x: i32, y: i32) -> bool {
        let Some((since, at)) = self.note else { return false };
        let over = at.has(x, y);
        let hot = over && x >= at.x + at.w - 40;
        if hot != self.note_hot {
            self.note_hot = hot;
            self.draw_note(since);
        }
        over
    }
    fn draw_note(&mut self, since: u64) {
        let skin = self.skin;
        let glass = self.glass.lock();
        let text = glass.screen.fit(LABEL, self.words.say(if self.face.snapshot { "snapshot" } else if self.face.reading { "reading" } else { "stopped" }), self.size.0 - 108);
        let at = Rect::new(8, self.size.1 - 48, glass.screen.width(LABEL, &text) + 48 + 44, 40);
        let mut steps = Steps::new();
        bar::framed(&mut steps, at, 6, skin.navy, skin.plate_border.then_some(skin.edge));
        glass::stamp(&mut steps, bar::WARNING, at.x + 12, at.y + 8, skin.error, skin.navy);
        steps.text(LABEL, at.x + 48, at.y + (at.h - glass.screen.line(LABEL)) / 2, &text, skin.ui_text);
        let around = if self.note_hot { skin.hover } else { skin.navy };
        if self.note_hot {
            bar::framed(&mut steps, Rect::new(at.x + at.w - 36, at.y + 4, 32, 32), 16, around, skin.state_border.then_some(skin.mint));
        }
        glass::stamp(&mut steps, card::CLOSE, at.x + at.w - 32, at.y + 8, if self.note_hot { skin.mint } else { skin.ui_muted }, around);
        drop(glass);
        self.note = Some((since, at));
        self.plate(NOTE, Some((at, steps)));
    }
    /// Подсказки. У кнопок панели — своя плашка: что кнопка делает и какими клавишами; у страницы — то, что её автор написал в `title`,
    /// и показывает это оболочка, как у всех программ.
    fn show_hint(&mut self, now: u64) {
        // Пока набирают адрес, рассказываем только о кнопках самой строки, а под списком подсказок места нет вовсе.
        let own = |button: &Button| !self.bar.typing() || matches!(button, Button::Go | Button::Settings);
        let hot = self.bar.hot().filter(|button| own(button) && !self.bar.has_list() && self.buttons == 0);
        if hot != self.tip.0 {
            if core::mem::take(&mut self.tip_shown) {
                self.plate(TIP, None);
            }
            self.tip = (hot, now);
        }
        if let Some(button) = hot.filter(|_| !self.tip_shown && now - self.tip.1 > TIP_WAIT) {
            self.tip_shown = true;
            let glass = self.glass.lock();
            let plate = self.bar.tip(&glass.screen, self.skin, &self.words, button, now);
            drop(glass);
            self.plate(TIP, Some(plate));
        }
        let text = if self.bar.hot().is_some() { String::new() } else { self.aim.hint.clone().unwrap_or_default() };
        if text != self.hint {
            self.hint = text;
            if let Ok(shell) = Shell::open() {
                let _ = shell.hint(self.window, &self.hint, "");
            }
        }
    }

    // ---- События ----

    fn input(&mut self, input: Input) {
        self.touched = os::clock_us();
        match input {
            Input::Mouse(mouse) if mouse.number == self.window => {
                self.alt &= mouse.down == 0 && mouse.wheel == 0;
                self.mouse(mouse);
            }
            // Перешли к другому окну: Alt был от Alt + Tab.
            Input::Focus(number, ours) => {
                self.alt = false;
                if number == self.window {
                    engine::front(ours);
                }
            }
            Input::Left(number) if number == self.window => {
                self.bar.leave(os::clock_us());
                self.card.point(-1, -1);
                self.on_note(-1, -1);
                engine::order(Order::Leave);
            }
            // Окно у программы одно. Клавиша могла прийти ещё прежнему, если его только что сменили, — но нажали-то её для браузера.
            Input::Key(key) => self.key(key),
            Input::Items(number, at) if number == self.window => {
                let at = at.unwrap_or((self.size.0 / 3, self.size.1 / 3));
                engine::order(Order::Point { x: at.0 as f32, y: at.1 as f32, buttons: 0, bits: 0 });
                self.asked = Some((at, os::clock_us()));
            }
            Input::Close(number) if number == self.window => self.finished = true,
            Input::Language => self.bar.stain(),
            Input::Changed => self.changed(),
            _ => {}
        }
    }
    /// Экран стал другим: сменилась тема или Tang подняли заново — тогда окна больше нет.
    fn changed(&mut self) {
        let (look, state) = {
            let glass = self.glass.lock();
            (glass.screen.look(), glass.screen.state())
        };
        let dark = look.light != self.look.light;
        self.look = look;
        self.skin = skin::skin(look.light);
        let Ok(state) = state else { return };
        if !state.ready || self.full && self.size != (state.width, state.height) {
            self.window = 0;
            self.glass.lock().window = 0;
        } else if dark {
            self.stain();
            engine::order(Order::Size(self.view()));
        }
    }
    fn mouse(&mut self, mouse: Mouse) {
        let now = os::clock_us();
        let (x, y) = (mouse.x, mouse.y);
        let (fx, fy) = (x as f32, y as f32);
        self.mouse = (x, y);
        let buttons = (mouse.down & 7) as i32;
        if mouse.wheel != 0 {
            let lines = if mouse.lines != 0 { mouse.lines } else { mouse.wheel * 3 };
            engine::order(Order::Wheel { x: fx, y: fy, dx: 0.0, dy: -40.0 * lines as f32, bits: 0 });
        }
        if mouse.changed & 1 != 0 && !self.held {
            let (wish, over) = {
                let glass = self.glass.lock();
                self.bar.press(&glass.screen, mouse.down & 1 != 0, x, y, &self.face, now)
            };
            match wish {
                Some(Wish::Go(text)) => engine::order(Order::Go(text)),
                Some(Wish::Press(button)) => self.press(button),
                None => {}
            }
            let over_note = self.on_note(x, y);
            if over_note && self.note_hot && mouse.down & 1 != 0 {
                self.shut_note();
            }
            if over || over_note || self.on_card(x, y, mouse.down & 1 != 0) {
                self.buttons = buttons;
                return;
            }
        }
        // Левая и средняя кнопки — странице; правой ведает оболочка: она спросит меню сама.
        let mut sent = false;
        for (bit, button) in [(1, 0), (4, 1)] {
            if mouse.changed & bit != 0 {
                let down = mouse.down & bit != 0;
                self.held = down;
                engine::order(Order::Press { down, x: fx, y: fy, button, buttons, bits: 0 });
                sent = true;
            }
        }
        self.buttons = buttons;
        if !sent && mouse.wheel == 0 {
            let drags = self.bar.drag(&self.glass.lock().screen, x);
            let note = self.on_note(x, y) && !self.held;
            if self.held || !drags && !note && !self.bar.point(x, y, now) && !self.card.point(x, y) {
                engine::order(Order::Point { x: fx, y: fy, buttons, bits: 0 });
            } else {
                engine::order(Order::Leave);
                let hand = self.bar.hot().is_some() || self.note_hot || self.card.point(x, y);
                self.glass.lock().pointer(if hand && !drags { SCREEN_HAND } else { SCREEN_ARROW });
            }
        }
    }
    /// Нажали на плашку скачивания: крестик отменяет, а скачанный файл показываем в «Файлах».
    fn on_card(&mut self, x: i32, y: i32, down: bool) -> bool {
        if !self.card.point(x, y) {
            return false;
        }
        if down && let Some(folder) = self.card.press() && let Ok(shell) = Shell::open() {
            let _ = shell.show(&folder);
        }
        true
    }
    fn press(&mut self, button: Button) {
        engine::order(match button {
            Button::Back => Order::Travel(-1),
            Button::Forward => Order::Travel(1),
            Button::Stop => Order::Stop,
            Button::Reload => Order::Reload,
            Button::Globe | Button::Go | Button::Settings => return,
        });
    }
    fn key(&mut self, key: Key) {
        const F5: u32 = INPUT_KEY_F1 + 4;
        const F6: u32 = INPUT_KEY_F1 + 5;
        const F8: u32 = INPUT_KEY_F1 + 7;
        const F11: u32 = INPUT_KEY_F1 + 10;
        let now = os::clock_us();
        // Alt сам по себе — строка адреса: выезжает, а по второму разу уезжает. Вместе с другой клавишей он часть сочетания (Alt + ←, Alt + Tab,
        // Shift + Alt для языка), поэтому решаем, когда его отпустили: нажали и отпустили, ничего больше не тронув.
        let alone = core::mem::take(&mut self.alt);
        if key.code == INPUT_KEY_LEFT_ALT {
            if key.down {
                self.alt = if key.again { alone } else { !(key.ctrl || key.shift || key.gui) };
            } else if alone {
                self.act(Do::Address);
            }
        }
        // Буква с Ctrl — по знаку: при русской раскладке служба ввода даёт командам латинский.
        let letter = key.sign.filter(|_| key.ctrl && !key.alt).map(|sign| sign.to_ascii_lowercase());
        let act = match (key.code, letter) {
            (INPUT_KEY_F1, _) => Some(Do::Help),
            (F5, _) | (_, Some('r')) => Some(Do::Reload),
            (F6 | INPUT_KEY_SEARCH, _) | (_, Some('l' | 'k')) => Some(Do::Address),
            (F8, _) if self.face.languages.is_some() => Some(Do::Languages(true)),
            (F11, _) => Some(Do::Full),
            (INPUT_KEY_LEFT, _) if key.alt => Some(Do::Back),
            (INPUT_KEY_RIGHT, _) if key.alt => Some(Do::Forward),
            (INPUT_KEY_HOME, _) if key.alt => Some(Do::Home),
            (INPUT_KEY_BACK, _) => Some(Do::Back),
            (INPUT_KEY_FORWARD, _) => Some(Do::Forward),
            (INPUT_KEY_HOME_PAGE, _) => Some(Do::Home),
            (_, Some('d')) => Some(Do::Mark),
            (_, Some('h')) => Some(Do::Past),
            (_, Some('o')) if key.shift => Some(Do::Marks),
            (INPUT_KEY_ESC, _) if self.face.loading && !self.bar.typing() => Some(Do::Stop),
            _ => None,
        };
        if let Some(act) = act {
            if key.down && !key.again {
                self.act(act);
            }
            return;
        }
        if self.bar.typing() {
            if key.down && let Some(Wish::Go(text)) = self.bar.key(&key, now) {
                engine::order(Order::Go(text));
            }
            return;
        }
        if let Some((name, code, number)) = keys::named(&key) {
            engine::order(Order::Key { down: key.down, name, code, number, bits: keys::bits(&key), again: key.again });
        }
    }
    fn offer(&mut self, menu: Menu<Do>, under: Option<Rect>, at: Option<(i32, i32)>) {
        if menu.is_empty() {
            return;
        }
        let shown = match under {
            Some(field) => menu.under(self.window, field, &self.menus),
            None => menu.show(self.window, at, (self.size.0 / 3, self.size.1 / 3), &self.menus),
        };
        if let Ok(shown) = shown {
            self.offered = shown;
        }
    }
    fn act(&mut self, what: Do) {
        let go = |address: &str| engine::order(Order::Go(address.into()));
        match what {
            Do::Go(address) => go(&address),
            Do::Copy(text) => {
                let _ = clipboard::put_text(&text);
            }
            Do::Save(address) => engine::order(Order::Save(address)),
            Do::Back => self.press(Button::Back),
            Do::Forward => self.press(Button::Forward),
            Do::Stop => self.press(Button::Stop),
            Do::Reload => self.press(Button::Reload),
            Do::Address => {
                let now = os::clock_us();
                if self.bar.typing() { self.bar.shut(now) } else { self.bar.open(&self.face.address, now) }
            }
            Do::Translation(code, address) => engine::order(Order::Translation(code, address)),
            Do::Languages(by_key) => {
                let Some(entries) = &self.face.languages else { return };
                let mut menu = Menu::new("globe", self.words.say("menu.languages"));
                // Сначала версия на языке OS31, остальные в порядке, заданном сайтом.
                let preferred = |code: &str| code.split('-').next() == Some(self.words.mark());
                let order = entries.iter().filter(|(code, _)| preferred(code))
                    .chain(entries.iter().filter(|(code, _)| !preferred(code)));
                for (code, address) in order {
                    let name = match code.as_str() {
                        "ru" => "Русский", "en" => "English", "it" => "Italiano", "es" => "Español",
                        "de" => "Deutsch", "fr" => "Français", "uk" => "Українська", "pl" => "Polski",
                        _ => code.as_str(),
                    };
                    let label = format!("{name}  ·  {address}");
                    menu.add(Do::Translation(code.clone(), address.clone()), "", &label, "").now(*address == self.face.address);
                }
                // Оболочка принимает продолжение меню только после правого щелчка.
                // С F8 открываем самостоятельный список под глобусом.
                let anchor = by_key.then(|| Rect::new(12, 12, 432.min(self.size.0 - 24), 40));
                self.offer(menu, anchor, None);
            }
            Do::Mark => {
                if self.face.address.starts_with("http") {
                    book::turn(&self.face.address, &self.face.title);
                }
            }
            Do::Home => go(&pages::home()),
            Do::Marks => go("about:bookmarks"),
            Do::Past => go("about:history"),
            Do::Settings => go("about:settings"),
            Do::Help => go("about:help"),
            Do::Full => {
                self.full = !self.full;
                if let Err(why) = self.open_window() {
                    os::warn!("no window: {:?}", why);
                    self.window = 0;
                }
            }
            Do::Choose(list, option) => engine::order(Order::Choose(list, option)),
        }
    }
}
