//! Служба terminal: консоль ОС на экране и с клавиатуры. Даёт `serial.screen` (`abi/serial.h`), и для службы `console` это ещё одна
//! линия, такая же, как кабель USB и домашняя сеть.
//!
//! **Где консоль.** В окне на экране ОС (служба `screen`). Открывает его человек из оболочки: она зовёт `app.console`. Крестик окно
//! закрывает, но консоль под ним живёт дальше, и вызванная снова покажет всё, что было. Нет в ОС оболочки — окно открывается само. Пока ОС
//! ищет Tang и поднимает этот экран, монитором владеет Evo: на её текстовом экране — только строки о том, что происходит. Экрана ОС не
//! вышло — консоль открывается прямо там.
//!
//! **Как устроено.** Буквы держит [`Sheet`]. Поток [`draw`] приводит экран в согласие с ним: собирает шаги рисования и ждёт, пока их
//! исполнят. Успеет за это время напечататься много — уйдёт одним приказом. Главный поток отвечает консоли, принимает клавиши и новости об
//! экране и об Evo. Page Up и Page Down листают то, что уехало вверх; об этом говорит нижняя строка окна.
//!
//! **Язык.** Всё, что печатает консоль, — по-английски, но зовут её на языке системы: заголовок окна тот же, что и подпись её плитки в «Пуске».
//!
//! **Клавиши.** В окне их присылает служба `screen` — только тогда, когда окно впереди. На экране Evo окон нет, и клавиши идут прямо от
//! службы `input`. Клавиатура — любая, какая есть у ОС: Evo, а если подключена, то и беспроводная.
#![no_std]
mod sheet;

use core::time::Duration;
use os::{
    Bell, Error, FOREVER, Message, Mutex, Port, Request, Result, Service,
    abi::*,
    alloc::{boxed::Box, collections::VecDeque, format, string::String, vec, vec::Vec},
    evo::Evo,
    input,
    menu::{Menu, Shown},
    screen::{self, Input, Key, Screen, Steps},
    settings::{News, Settings},
};
use sheet::{BRIGHT, COLUMNS, Sheet, WHITE, YELLOW};

os::program!(main);

/// Приказ TEXT знает OS.SPG с версии 0.2.
const FIRST_WITH_TEXT: u32 = 0x0002;
/// Выше окно не нужно, хотя бы экран и позволял.
const MOST_LINES: i32 = 31;
/// Столько шагов Evo принимает за раз.
const EVO_ROOM: usize = 1000;
/// Столько набранных букв ждут, пока консоль их прочтёт.
const TYPED: usize = 256;

/// Где лист виден. Сменился номер — экран уже другой, и прежней картинки на нём нет.
#[derive(Clone, Copy, PartialEq)]
enum View {
    Nowhere,
    /// Экран Evo в этом её сеансе.
    Text(u32),
    /// Экран ОС, поднятый который-то раз, и сколько точек по высоте оставили окнам панели.
    Window(u32, i32),
}

struct State {
    sheet: Sheet,
    /// Как консоль зовётся на языке системы.
    name: &'static str,
    view: View,
    /// Окно консоли открыто или вот-вот откроется.
    wanted: bool,
    /// Его просят поднять наверх.
    asked: bool,
    /// Консоль открыта: её видно, и клавиши — ей.
    typing: bool,
    /// Последняя строка о том, как поднимается экран.
    told: String,
    /// Что набрали, а консоль ещё не прочла.
    typed: VecDeque<u8>,
    /// Чья линия: номер связи.
    owner: Option<u32>,
    /// Вызов `SERIAL_READ`, который ждёт.
    reader: Option<Request>,
}
/// Общее у двух потоков.
struct Shared {
    state: Mutex<State>,
    /// На листе новое.
    changed: Bell,
    /// Сюда приходит то, что случилось с окном.
    window: Port,
}

impl State {
    fn print(&mut self, colour: u8, text: &str) {
        self.sheet.colour(colour);
        self.sheet.write(text.as_bytes());
        self.sheet.colour(WHITE);
    }
    fn type_in(&mut self, bytes: &[u8]) {
        let room = TYPED - self.typed.len();
        self.typed.extend(bytes.iter().take(room));
        self.hand_over();
    }
    /// Отдать набранное тому, кто ждёт.
    fn hand_over(&mut self) {
        if self.typed.is_empty() {
            return;
        }
        if let Some(reader) = self.reader.take() {
            let size = self.typed.len().min(reader.out_size());
            let part: Vec<u8> = self.typed.drain(..size).collect();
            let _ = reader.reply(0, [0; 4], &part);
        }
    }
    /// Вставить текст из буфера обмена так, будто его набрали. Переводы строк и табуляции — пробелами: вставленное не должно
    /// исполниться само, пока человек не нажал Enter.
    fn paste(&mut self) {
        let text = os::clipboard::text().unwrap_or_default();
        let plain: String = text.trim_end().chars().map(|sign| if sign.is_control() { ' ' } else { sign }).collect();
        self.type_in(plain.as_bytes());
    }
    fn pressed(&mut self, key: Key) {
        if !key.down || !self.typing {
            return; // печатать вслепую незачем
        }
        match key.code {
            INPUT_KEY_PAGE_UP => self.sheet.page(1),
            INPUT_KEY_PAGE_DOWN => self.sheet.page(-1),
            // Выделения в терминале нет. Копируем видимый экран, не посылая команду в консоль.
            INPUT_KEY_INSERT if key.shift && !key.ctrl => self.paste(),
            INPUT_KEY_INSERT if key.ctrl => drop(os::clipboard::put_text(&self.sheet.text())),
            _ if key.ctrl && !key.alt && !key.gui && (key.code == 6 || matches!(key.sign, Some('c' | 'C'))) => {
                let _ = os::clipboard::put_text(&self.sheet.text());
            }
            _ if key.ctrl && !key.alt && !key.gui && matches!(key.sign, Some('v' | 'V')) => self.paste(),
            _ => {
                let mut letter = [0; 4];
                let bytes: &[u8] = match (key.code, key.sign) {
                    _ if key.alt || key.gui => &[],
                    // Остальные управляющие сочетания, например Ctrl+A и Ctrl+E.
                    (_, Some(sign @ ('a'..='z' | 'A'..='Z'))) if key.ctrl => {
                        letter[0] = sign as u8 & 0x1F;
                        &letter[..1]
                    }
                    _ if key.ctrl => &[],
                    (INPUT_KEY_ENTER | INPUT_KEY_PAD_ENTER, _) => b"\r",
                    (INPUT_KEY_ESC, _) => b"\x1b",
                    (INPUT_KEY_BACKSPACE, _) => b"\x08",
                    (INPUT_KEY_TAB, _) => b"\t",
                    (INPUT_KEY_F1, _) => b"\x1B[11~",
                    (INPUT_KEY_UP, _) => b"\x1B[A",
                    (INPUT_KEY_DOWN, _) => b"\x1B[B",
                    // Курсор по строке: влево, вправо, в начало, в конец; Delete стирает букву под курсором.
                    (INPUT_KEY_RIGHT, _) => b"\x1B[C",
                    (INPUT_KEY_LEFT, _) => b"\x1B[D",
                    (INPUT_KEY_HOME, _) => b"\x1B[H",
                    (INPUT_KEY_END, _) => b"\x1B[F",
                    (INPUT_KEY_DELETE, _) => b"\x1B[3~",
                    (_, Some(sign)) => sign.encode_utf8(&mut letter).as_bytes(),
                    _ => &[],
                };
                self.type_in(bytes);
            }
        }
    }
    /// Вызов консоли.
    fn serve(&mut self, request: Request, data: &[u8]) -> Result {
        if self.owner.is_some_and(|owner| owner != request.client()) {
            return request.refuse(Error::DENIED);
        }
        match request.code() {
            SERIAL_READ => {
                self.owner = Some(request.client());
                self.reader = Some(request); // ответ — потом
                self.hand_over();
                Ok(())
            }
            SERIAL_WRITE => {
                self.owner = Some(request.client());
                if request.in_size() > data.len() {
                    return request.refuse(Error::TOO_BIG);
                }
                if self.typing {
                    self.sheet.write(data);
                }
                request.reply(0, [0; 4], &[])
            }
            _ => request.refuse(Error::NO_OPERATION),
        }
    }
}

// ---- Экран ----

/// Как зовётся консоль: теми же словами, что и её плитка (`console` в `modules/shell/words`).
fn name(settings: &Settings) -> &'static str {
    if settings.get("shell.language").is_ok_and(|language| language == "ru") { "Консоль" } else { "Console" }
}
fn title(name: &str) -> String {
    format!("app_console\t{name}")
}

/// Окно консоли: номер, имя в заголовке, размер буквы.
struct Window {
    number: u32,
    name: &'static str,
    glyph: i32,
    line: i32,
}
fn open_window(screen: &Screen, port: &Port, name: &'static str) -> Result<(Window, i32)> {
    let (glyph, line) = screen.font(screen::MONO)?;
    let lines = ((screen.room()?.h - SCREEN_FRAME_HEIGHT as i32) / line).min(MOST_LINES);
    let number = screen.window_with(COLUMNS as i32 * glyph, lines * line, &title(name), SCREEN_MENUS, port)?;
    Ok((Window { number, name, glyph, line }, lines))
}

fn draw(shared: &Shared, evo: &Evo, screen: Option<&Screen>) {
    let mut done = View::Nowhere; // для какого экрана открыто окно
    let mut window: Option<Window> = None;
    loop {
        let heard = shared.changed.count();
        let (mut steps, mut order) = (Steps::new(), Vec::new());
        let (now, open, raise, name) = {
            let mut state = shared.state.lock();
            let (now, open) = (state.view, state.wanted);
            match (now, &window) {
                (View::Text(_), _) => order = state.sheet.draw(EVO_ROOM),
                (View::Window(..), Some(window)) if open && now == done => state.sheet.paint(&mut steps, SCREEN_STEPS as usize, window.glyph, window.line),
                _ => {}
            }
            (now, open, core::mem::take(&mut state.asked), state.name)
        };
        let shown = match (now, screen) {
            (View::Text(session), _) if !order.is_empty() => evo.order(EVO_ORDER_TEXT, session, &order, &mut []).is_ok(),
            (View::Window(..), Some(screen)) if !open || now != done => {
                // Закрыли крестиком, ещё не звали или экран подняли заново.
                if let Some(old) = window.take() {
                    let _ = if open { screen.close_to_reopen(old.number) } else { screen.close(old.number) };
                }
                done = View::Nowhere;
                match open.then(|| open_window(screen, &shared.window, name)) {
                    None => shared.changed.wait(heard, FOREVER),
                    Some(Ok((fresh, lines))) => {
                        (window, done) = (Some(fresh), now);
                        shared.state.lock().sheet.fit(lines as u32 - 1); // последняя строка окна — подсказка
                    }
                    Some(Err(_)) => again(shared, now),
                }
                continue;
            }
            (View::Window(..), Some(screen)) if let Some(window) = &mut window => {
                if window.name != name {
                    window.name = name; // сменили язык системы
                    let _ = screen.title(window.number, &title(name));
                }
                if raise {
                    let _ = screen.raise(window.number);
                }
                if steps.0.is_empty() {
                    shared.changed.wait(heard, FOREVER);
                    continue;
                }
                screen.draw(window.number, &steps).is_ok()
            }
            _ => {
                shared.changed.wait(heard, FOREVER);
                continue;
            }
        };
        if !shown {
            done = View::Nowhere;
            again(shared, now);
        }
    }
}
/// Не дошло: экран пропал или занят. О новом скажет событие; остался прежний — нарисовать всё снова.
fn again(shared: &Shared, was: View) {
    let mut state = shared.state.lock();
    if state.view == was {
        state.sheet.forget();
    }
    drop(state);
    os::sleep(Duration::from_millis(300));
}

// ---- Что показывать ----

fn look(shared: &Shared, evo: &Evo, screen: Option<&Screen>) {
    let session = evo.session();
    let told = screen.and_then(|screen| screen.told().ok());
    let absent = screen.is_none() || told.as_ref().is_some_and(|told| told.0.absent);
    let line = told.as_ref().map_or("", |told| &told.1);
    let ready = told.as_ref().filter(|told| told.0.ready);
    let fresh = match ready {
        Some(told) => View::Window(told.0.raised, screen.and_then(|screen| screen.room().ok()).map_or(0, |room| room.h)),
        None if session.number != 0 && session.version >= FIRST_WITH_TEXT => View::Text(session.number),
        None => View::Nowhere,
    };
    let state = &mut *shared.state.lock();
    if let (View::Window(..), View::Window(..)) = (fresh, state.view) {
        state.view = fresh; // экран ОС подняли заново: лист тот же, draw() откроет новое окно
    }
    if fresh != state.view {
        if state.typing {
            state.type_in(b"\x15"); // сбросить недописанную строку, сохранив уже запущенную операцию
        }
        (state.view, state.typing) = (fresh, false);
        state.told.clear();
        state.sheet.reset(matches!(fresh, View::Window(..)));
        if let View::Text(_) = fresh {
            state.print(WHITE | BRIGHT, &format!("{OS_TITLE}\n"));
            state.print(WHITE, "ESP32-S31 found\n");
        }
    }
    let text = matches!(fresh, View::Text(_));
    if text && !line.is_empty() && line != state.told {
        state.told = line.into();
        state.print(if absent { YELLOW | BRIGHT } else { WHITE }, &format!("{line}\n"));
    }
    if !state.typing && fresh != View::Nowhere && (absent || ready.is_some()) {
        state.typing = true;
        state.print(WHITE | BRIGHT, &format!("{OS_TITLE}\n"));
        state.print(WHITE, "Press F1 to see what you can do here.\n");
        if text {
            state.print(WHITE, "Page Up, Page Down: earlier lines.\n"); // в окне об этом говорит нижняя строка
        }
        state.sheet.cursor(true);
        state.type_in(b"\r"); // пустая строка: в ответ консоль покажет приглашение
    }
    shared.changed.ring();
}

/// Пункты меню правой кнопки.
#[derive(Clone, Copy)]
enum Do {
    Copy,
    Paste,
}

fn main() -> Result {
    let (keyboard, evo) = (input::Devices::open()?, Evo::open()?);
    let (line, calls) = (Port::serve("serial.screen")?, Port::serve("app.console")?);
    let (keys, news, screen_news) = (Port::new()?, Port::new()?, Port::new()?);
    let screen = Screen::open().ok();
    let alone = Service::open("shell").is_err(); // оболочки нет — звать консоль некому
    let settings = Settings::open().ok();
    let language = settings.as_ref().and_then(|settings| News::new(settings, &["shell.language"]).ok());
    let state = State {
        sheet: Sheet::new(),
        name: settings.as_ref().map_or("Console", name),
        view: View::Nowhere,
        wanted: alone,
        asked: false,
        typing: false,
        told: String::new(),
        typed: VecDeque::new(),
        owner: None,
        reader: None,
    };
    let shared: &'static Shared = Box::leak(Box::new(Shared { state: Mutex::new(state), changed: Bell::new(), window: Port::new()? }));
    // У потока свои связи со службами: одну пришлось бы делить на двоих.
    let (its_evo, its_screen) = (Evo::open()?, Screen::open().ok());
    let _drawing = os::thread::spawn(8 * 1024, 5, move || draw(shared, &its_evo, its_screen.as_ref()))?;

    let watch_screen = || screen.as_ref().map(|screen| screen.watch(&screen_news));
    let _ = evo.watch(&news);
    let _ = watch_screen();
    // Раньше, чем на экране появится приглашение: иначе первые буквы пропадут.
    let heard = keyboard.listen(&keys);
    if let Err(why) = heard {
        os::error!("the keyboard is not available: {why}");
    }
    look(shared, &evo, screen.as_ref());
    shared.state.lock().sheet.language(&keyboard.mark().unwrap_or_default());
    // Что выбрали в меню правой кнопки, скажет оболочка.
    let (choice, mut shown) = (Port::new()?, Shown::default());
    let mut buffer = vec![0; SERIAL_BLOCK as usize];
    loop {
        let Ok((port, message)) = os::receive_any(&mut buffer, FOREVER) else { continue };
        if let (Some(settings), Some(language)) = (&settings, &language)
            && language.hears(settings, port, &message)
        {
            shared.state.lock().name = name(settings);
            shared.changed.ring();
        } else if port == news.id() || port == screen_news.id() {
            if let Message::Gone(_) = message {
                // Служба перезапустилась и о нас не помнит.
                let _ = if port == news.id() { evo.watch(&news) } else { watch_screen().unwrap_or(Ok(())) };
            }
            look(shared, &evo, screen.as_ref());
        } else if port == keys.id() {
            match message {
                // Служба input перезапустилась — попроситься снова. Если нам отказали с самого начала, просить нечего.
                Message::Gone(_) if heard.is_ok() => drop(keyboard.listen(&keys)),
                Message::Event(event) => {
                    let mut state = shared.state.lock();
                    if event.code == INPUT_EV_LANGUAGE {
                        // Язык ввода сменили: его показывает нижняя строка окна консоли.
                        state.sheet.language(&keyboard.mark().unwrap_or_default());
                        shared.changed.ring();
                    } else if let (Some(key), false) = (input::key(event), matches!(state.view, View::Window(..))) {
                        state.pressed(key);
                        shared.changed.ring();
                    }
                }
                _ => {}
            }
        } else if port == choice.id() {
            let Message::Event(event) = message else { continue };
            let mut state = shared.state.lock();
            match shown.chosen(&event) {
                Some(Do::Copy) => drop(os::clipboard::put_text(&state.sheet.text())),
                Some(Do::Paste) => state.paste(),
                None => continue,
            }
            drop(state);
            shared.changed.ring();
        } else if port == shared.window.id() {
            let Message::Event(event) = message else { continue };
            match Input::of(event) {
                Some(Input::Key(key)) => shared.state.lock().pressed(key),
                Some(Input::Close(_)) => shared.state.lock().wanted = false,
                Some(Input::Mouse(mouse)) if mouse.lines != 0 => shared.state.lock().sheet.scroll(mouse.lines),
                Some(Input::Items(number, at)) => {
                    // Меню правой кнопки: то же, что и клавишами. Пишет консоль по-английски, но меню — часть ОС: ниже в нём стоят
                    // «Свернуть» и «Закрыть» оболочки, поэтому и эти строки — на языке системы.
                    let (copy, paste) = match settings.as_ref().and_then(|settings| settings.get("shell.language").ok()).as_deref() {
                        Some("ru") => ("Скопировать экран", "Вставить"),
                        Some("it") => ("Copia lo schermo", "Incolla"),
                        _ => ("Copy the screen", "Paste"),
                    };
                    let mut menu = Menu::new("app_console", shared.state.lock().name);
                    menu.add(Do::Copy, "copy", copy, "Ctrl+C");
                    if os::clipboard::text().is_some() {
                        menu.add(Do::Paste, "list", paste, "Ctrl+V");
                    }
                    shown = menu.show(number, at, (80, 60), &choice).unwrap_or_default();
                }
                _ => continue,
            }
            shared.changed.ring();
        } else if port == calls.id() {
            // Оболочка просит показать консоль.
            let Message::Request(request, _) = message else { continue };
            let mut state = shared.state.lock();
            let _ = match (request.code(), state.view) {
                (APP_OPEN, View::Window(..)) => {
                    (state.wanted, state.asked) = (true, true);
                    shared.changed.ring();
                    request.reply(0, [0; 4], &[])
                }
                (APP_OPEN, _) => request.refuse(Error::ABSENT),
                _ => request.refuse(Error::NO_OPERATION),
            };
        } else if port == line.id() {
            match message {
                Message::Request(request, data) => {
                    let _ = shared.state.lock().serve(request, data);
                    shared.changed.ring();
                }
                Message::Gone(client) => {
                    let mut state = shared.state.lock();
                    if state.owner == Some(client) {
                        (state.owner, state.reader) = (None, None);
                    }
                }
                Message::Event(_) => {}
            }
        }
    }
}
