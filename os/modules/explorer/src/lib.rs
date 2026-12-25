//! «Файлы»: одна панель — проводник, две — коммандер.
//!
//! ЧТО ГДЕ. `panel.rs` — папка, курсор, отметки. `view.rs` — как всё выглядит. `work.rs` — чтение, копирование и удаление в своём потоке.
//! `places.rs` — значки и имена дисков, общие с рабочим столом. Здесь — окно, мышь, клавиши и меню.
//!
//! КОГДА РАБОТАЕТ. Запускается, когда кто-нибудь просит открыть папку (интерфейс `app.files`), и заканчивается вместе с окном: память
//! возвращается ОС.
//!
//! Файлы и приложения открывает не она: двойное нажатие уходит оболочке (`SHELL_OPEN`). Меню правой кнопки тоже рисует оболочка,
//! отсюда — только пункты.
//!
//! Настройки: `explorer.two` — `yes`: панелей две; `explorer.hidden` — `yes`: показывать и спрятанное; `explorer.system` —
//! `yes`: показывать диск самой ОС.
#![no_std]
use core::sync::atomic::Ordering;
use core::time::Duration;
use os::{
    Error, Event, Message, Port, Result,
    abi::*,
    alloc::{format, string::String, vec, vec::Vec},
    files::Volume,
    screen::*,
    settings::{News, Settings},
    shell::{self, Item, Shell},
    time::Clock,
    ui::Line,
    words::{Language, Words},
};
use panel::{Column, Panel};
use view::{Drawn, Part, ROW};
use work::{Copy, DISKS, Done, Job, STOP, name_of, parent};

mod panel;
#[path = "../../common/places.rs"]
mod places;
#[path = "../../common/tree.rs"]
mod tree;
mod view;
mod work;

os::program!(main);

static LANGUAGES: [Language; 3] = [
    Language { mark: "en", name: "English", words: include_str!("../words/en.txt") },
    Language { mark: "ru", name: "Русский", words: include_str!("../words/ru.txt") },
    Language { mark: "it", name: "Italiano", words: include_str!("../words/it.txt") },
];

/// Что можно сделать с файлами: клавишей, нажатием на подсказку внизу или из меню.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Op {
    Open,
    Up,
    Other,
    Two,
    Refresh,
    Rename,
    Copy,
    Cut,
    Paste,
    CopyOver,
    MoveOver,
    New,
    Delete,
    All,
    /// Показывать эту папку на рабочем столе; эту картинку — под ним.
    Desktop,
    Wall,
    /// Добавить приложение в «Пуск».
    Shelf,
}
#[derive(Clone, PartialEq, Debug)]
pub enum Act {
    Do(Op),
    Back(usize),
    Up(usize),
    Go(usize, String),
    Row(usize, usize),
    Sort(usize, Column),
    Bar(usize),
    /// Кнопки вопроса.
    Yes,
    Skip,
    No,
}
pub enum Dialog {
    /// Новое имя: `old` — чему, `None` — новой папке.
    Name {
        old: Option<String>,
        line: Line,
        trouble: Option<&'static str>,
    },
    Delete(Vec<String>),
    Exists(Copy, usize),
    Busy {
        what: &'static str,
        name: String,
        done: u64,
        total: u64,
    },
    Message(&'static str, String),
}

pub struct Explorer {
    screen: Screen,
    settings: Settings,
    port: Port,
    /// Сюда оболочка пришлёт, какой пункт меню выбрали.
    choice: Port,
    look: &'static Look,
    words: Words,
    /// На сколько секунд местное время впереди Гринвича.
    zone: i32,
    state: Option<State>,
    /// Номер окна; 0 — его нет.
    window: u32,
    size: (i32, i32),
    two: bool,
    active: usize,
    panels: [Panel; 2],
    volumes: Vec<Volume>,
    dialog: Option<Dialog>,
    /// Что скопировано или вырезано и ждёт «Вставить».
    kept: Option<(Vec<String>, bool)>,
    /// Пункты меню, которые сейчас на экране.
    offered: Vec<Op>,
    drawn: Vec<Drawn>,
    over: Option<(i32, i32)>,
    held: Option<(Part, Act)>,
    hand: bool,
    /// Полосу прокрутки какой панели тащат.
    dragged: Option<usize>,
    click: Option<(usize, usize)>,
    /// Начало имени, которое человек набирает, и до какого времени ждать следующую букву.
    seek: String,
    seek_until: u64,
    ctrl: bool,
    shift: bool,
    dirty: bool,
    looked: u64,
    finished: bool,
}

fn main() -> Result {
    let calls = Port::serve("app.files")?;
    let settings = Settings::open()?;
    let news = News::new(&settings, &["shell.language", "explorer."])?;
    let screen = Screen::open()?;
    let port = Port::new()?;
    // Свой порт: в порт окна «служба ушла» приходит и тогда, когда закрылось само окно.
    let view = Port::new()?;
    screen.watch(&view)?;
    DISKS.start(work::work)?;
    let mut it = Explorer {
        two: false,
        zone: Clock::open().ok().and_then(|clock| clock.now()).map_or(0, |now| now.zone),
        state: screen.state().ok(),
        screen,
        settings,
        port,
        choice: Port::new()?,
        look: &DARK,
        words: Words::new(&LANGUAGES),
        window: 0,
        size: (0, 0),
        active: 0,
        panels: [Panel::new(0), Panel::new(1)],
        volumes: Vec::new(),
        dialog: None,
        kept: None,
        offered: Vec::new(),
        drawn: Vec::new(),
        over: None,
        held: None,
        hand: false,
        dragged: None,
        click: None,
        seek: String::new(),
        seek_until: 0,
        ctrl: false,
        shift: false,
        dirty: true,
        looked: 0,
        finished: false,
    };
    it.choose();
    let mut buffer = vec![0; 1024];
    while !it.finished {
        let mut wait = DISKS.pause(Duration::from_secs(if it.seek.is_empty() { 2 } else { 1 }));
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
                Message::Event(event) if from == it.choice.id() => it.chosen(event),
                // Служба screen перезапустилась: окна больше нет.
                Message::Gone(_) if from == view.id() => it.finished = true,
                Message::Request(request, path) if from == calls.id() => {
                    let path = core::str::from_utf8(path).ok().filter(|path| path.is_empty() || path.starts_with('/')).map(String::from);
                    let _ = match path {
                        _ if request.code() != APP_OPEN => request.refuse(Error::NO_OPERATION),
                        None => request.refuse(Error::BAD_VALUE),
                        Some(path) => match it.show(&path) {
                            Ok(()) => request.reply(0, [0; 4], &[]),
                            Err(error) => request.refuse(error),
                        },
                    };
                }
                _ => {}
            }
        }
        for done in DISKS.take() {
            it.done(done);
        }
        it.tick();
        it.render();
    }
    Ok(())
}

impl Explorer {
    // ---- Окно ----

    /// Нас просят открыть папку; пустой путь — просто показаться.
    fn show(&mut self, path: &str) -> Result {
        if self.window == 0 {
            self.open()?;
            DISKS.give(Job::Volumes);
            if !self.panels[1].known {
                self.panels[1].go("/");
            }
            if path.is_empty() && !self.panels[0].known {
                self.panels[0].go("/");
            }
        } else {
            self.screen.raise(self.window)?;
        }
        if !path.is_empty() {
            let path = if path.len() > 1 { path.trim_end_matches('/') } else { path };
            self.panels[self.active].go(path);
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
        self.window = self.screen.window_with(self.size.0, self.size.1, self.words.say("files"), SCREEN_MENUS, &self.port)?;
        self.drawn.clear();
        self.fit();
        Ok(())
    }
    /// Сколько строк теперь помещается.
    fn fit(&mut self) {
        for number in 0..2 {
            let rows = (self.list(number).h / ROW).max(1) as usize;
            self.panels[number].rows = rows;
            self.panels[number].follow();
        }
    }
    fn choose(&mut self) {
        self.look = self.screen.look();
        self.words.choose(&self.settings);
        let yes = |key: &str| self.settings.get(key).is_ok_and(|value| value == "yes");
        let (two, hidden, system) = (yes("explorer.two"), yes("explorer.hidden"), yes("explorer.system"));
        if two != self.two {
            (self.two, self.active) = (two, 0);
            self.fit();
        }
        let other = [(&work::HIDDEN, hidden), (&work::SYSTEM, system)].map(|(shown, now)| shown.swap(now, Ordering::AcqRel) != now);
        if other.contains(&true) {
            self.panels.iter_mut().filter(|panel| panel.known).for_each(|panel| panel.again(None));
        }
        self.drawn.clear();
        self.dirty = true;
    }
    fn tick(&mut self) {
        let now = os::clock_us();
        if !self.seek.is_empty() && now > self.seek_until {
            self.seek.clear();
            self.dirty = true;
        }
        if self.window != 0 && now >= self.looked + 2_000_000 {
            self.looked = now;
            DISKS.give(Job::Volumes);
        }
    }

    /// Отправить на экран то, что изменилось.
    fn render(&mut self) {
        if !self.dirty || self.window == 0 {
            return;
        }
        self.dirty = false;
        let fresh = self.picture(&|part| self.hot(part));
        let shape = |all: &[Drawn]| all.iter().map(|drawn| drawn.part).collect::<Vec<_>>();
        // Сменилась подложка или сам набор частей — рисуем всё.
        let base =
            |all: &[Drawn]| all.iter().filter(|drawn| matches!(drawn.part, Part::Base | Part::Shade)).map(|drawn| drawn.steps.0.clone()).collect::<Vec<_>>();
        let whole = shape(&fresh) != shape(&self.drawn) || base(&fresh) != base(&self.drawn);
        let asked = self.dialog.is_some();
        let mut steps = Steps::new();
        for (number, drawn) in fresh.iter().enumerate() {
            if whole || drawn.steps != self.drawn[number].steps {
                steps.add(&drawn.steps);
            }
        }
        // Под вопросом что-то изменилось — сам вопрос нужно положить сверху заново.
        if asked && !whole && fresh.iter().zip(&self.drawn).any(|(new, old)| !matches!(new.part, Part::Dialog | Part::Shade) && new.steps != old.steps) {
            fresh.iter().filter(|drawn| matches!(drawn.part, Part::Shade | Part::Dialog)).for_each(|drawn| steps.add(&drawn.steps));
        }
        if self.screen.draw(self.window, &steps).is_err() {
            self.changed(); // экран пропал
            return;
        }
        self.drawn = fresh;
        let hand = self.zone().is_some_and(|(_, act)| !matches!(act, Act::Row(..) | Act::Bar(_)));
        if hand != self.hand && self.screen.pointer(self.window, if hand { SCREEN_HAND } else { SCREEN_ARROW }).is_ok() {
            self.hand = hand;
        }
    }
    fn hot(&self, part: Part) -> Option<usize> {
        let (x, y) = self.over?;
        if self.dialog.is_some() && part != Part::Dialog {
            return None; // вопрос закрывает собой всё
        }
        self.drawn.iter().find(|drawn| drawn.part == part)?.zones.iter().rposition(|zone| zone.at.has(x, y))
    }
    /// Что сейчас под указателем.
    fn zone(&self) -> Option<(Part, Act)> {
        self.drawn.iter().rev().find_map(|drawn| self.hot(drawn.part).map(|zone| (drawn.part, drawn.zones[zone].act.clone())))
    }

    /// Экран стал другим: прежнего окна больше нет.
    fn changed(&mut self) {
        let state = self.screen.state().ok().filter(|state| state.ready);
        if state == self.state {
            if self.window == 0 || self.wanted_size().is_ok_and(|size| size == self.size) {
                return;
            }
            let _ = self.screen.close(self.window); // панели стали другими: окно откроется снова, по новому месту
        }
        self.state = state;
        if self.window != 0 && state.is_some() {
            self.window = 0;
            self.hand = false;
            self.dirty = self.open().is_ok();
        }
    }

    // ---- Мышь и клавиши ----

    fn input(&mut self, input: Input) {
        match input {
            Input::Changed => {
                self.changed();
                self.choose();
            }
            Input::Close(_) => self.close(),
            Input::Left(_) => {
                self.over = None;
                self.dirty = true;
            }
            Input::Mouse(mouse) => self.mouse(mouse),
            Input::Key(key) => {
                (self.ctrl, self.shift) = (key.ctrl, key.shift);
                if key.down {
                    self.key(key);
                }
            }
            Input::Items(_, at) => self.menu(at),
            _ => {}
        }
    }
    fn close(&mut self) {
        STOP.store(true, Ordering::Release);
        let _ = self.screen.close(self.window);
        self.finished = true;
    }
    fn mouse(&mut self, mouse: Mouse) {
        self.over = Some((mouse.x, mouse.y));
        self.dirty = true;
        let zone = self.zone();
        if let Some(number) = self.dragged {
            self.drag(number, mouse.y);
            if mouse.down & 1 == 0 {
                self.dragged = None;
            }
            return;
        }
        if mouse.lines != 0 && self.dialog.is_none() {
            let number = usize::from(self.two && mouse.x >= self.size.0 / 2);
            self.panels[number].scroll(-mouse.lines as isize);
        }
        if mouse.pressed(1) {
            match zone.clone() {
                Some((_, Act::Row(number, place))) => self.row(number, place, mouse.twice),
                Some((_, Act::Bar(number))) => {
                    self.dragged = Some(number);
                    self.drag(number, mouse.y);
                }
                other => self.held = other,
            }
        }
        if mouse.released(1) {
            let held = self.held.take();
            if let Some((_, act)) = zone.filter(|zone| held.as_ref() == Some(zone)) {
                self.act(act);
            }
        }
    }
    fn drag(&mut self, number: usize, y: i32) {
        let list = self.list(number);
        let panel = &self.panels[number];
        let Some(thumb) = self.thumb(panel) else { return };
        let (whole, last) = ((list.h - 4 - thumb.h).max(1), panel.last_top() as i32);
        self.panels[number].top = (((y - list.y - 2 - thumb.h / 2) * last + whole / 2) / whole).clamp(0, last) as usize;
    }
    /// Нажали на строку: с Ctrl — отметить, с Shift — отметить всё до неё, дважды подряд — открыть.
    fn row(&mut self, number: usize, place: usize, twice: bool) {
        self.active = number;
        let twice = twice && self.click == Some((number, place));
        self.click = Some((number, place));
        let panel = &mut self.panels[number];
        match (self.ctrl, self.shift) {
            (true, _) => panel.mark(place),
            (_, true) => panel.mark_range(place),
            _ if !panel.marks.get(place).copied().unwrap_or(false) => panel.unmark(),
            _ => {}
        }
        panel.cursor = place;
        if twice && !self.ctrl && !self.shift {
            self.act(Act::Do(Op::Open));
        }
    }

    fn key(&mut self, key: Key) {
        self.dirty = true;
        if let Some(dialog) = &mut self.dialog {
            match key.code {
                INPUT_KEY_ENTER | INPUT_KEY_PAD_ENTER => {
                    let act = if matches!(dialog, Dialog::Busy { .. }) { return } else { Act::Yes };
                    self.act(act);
                }
                INPUT_KEY_ESC => self.act(Act::No),
                _ => {
                    if let Dialog::Name { line, trouble, .. } = dialog
                        && line.key(&key)
                    {
                        *trouble = None;
                    }
                }
            }
            return;
        }
        if key.code == INPUT_KEY_BACKSPACE && self.seek.pop().is_some() {
            return;
        }
        if key.sign.is_none() || key.ctrl || key.alt {
            self.seek.clear(); // набор имени кончился: дальше — другое дело
        }
        let page = self.panels[self.active].rows as isize - 1;
        let panel = &mut self.panels[self.active];
        let f = |number: u32| INPUT_KEY_F1 + number - 1;
        // Буква, а не место на клавиатуре: в немецкой и французской раскладках они в других местах.
        let letter = key.sign.map(|sign| sign.to_ascii_lowercase());
        let op = match key.code {
            INPUT_KEY_UP => return panel.step(-1),
            INPUT_KEY_DOWN => return panel.step(1),
            INPUT_KEY_PAGE_UP => return panel.step(-page),
            INPUT_KEY_PAGE_DOWN => return panel.step(page),
            INPUT_KEY_HOME => return panel.step(isize::MIN),
            INPUT_KEY_END => return panel.step(isize::MAX),
            INPUT_KEY_LEFT if key.alt => return panel.back(),
            INPUT_KEY_INSERT => {
                panel.mark(panel.cursor);
                return panel.step(1);
            }
            INPUT_KEY_ESC => return panel.unmark(),
            INPUT_KEY_ENTER | INPUT_KEY_PAD_ENTER => Op::Open,
            INPUT_KEY_BACKSPACE => Op::Up,
            INPUT_KEY_TAB => Op::Other,
            INPUT_KEY_DELETE => Op::Delete,
            code if code == f(2) => Op::Rename,
            code if code == f(5) => {
                if self.two {
                    Op::CopyOver
                } else {
                    Op::Refresh
                }
            }
            code if code == f(6) => Op::MoveOver,
            code if code == f(7) => Op::New,
            code if code == f(8) => Op::Delete,
            code if code == f(9) => Op::Wall,
            _ if key.ctrl && letter == Some('c') => Op::Copy,
            _ if key.ctrl && letter == Some('x') => Op::Cut,
            _ if key.ctrl && letter == Some('v') => Op::Paste,
            _ if key.ctrl && letter == Some('a') => Op::All,
            _ if key.ctrl && letter == Some('r') => Op::Refresh,
            _ => {
                if let Some(sign) = key.sign.filter(|_| !key.ctrl && !key.alt) {
                    self.type_name(sign);
                }
                return;
            }
        };
        self.act(Act::Do(op));
    }
    /// Человек набирает имя: встаём на первое, что так начинается. Пробел сам по себе — отметить.
    fn type_name(&mut self, sign: char) {
        let panel = &mut self.panels[self.active];
        if sign == ' ' && self.seek.is_empty() {
            panel.mark(panel.cursor);
            return panel.step(1);
        }
        self.seek.push(sign);
        self.seek_until = os::clock_us() + 1_500_000;
        if !panel.seek(&self.seek) {
            self.seek.pop();
        }
    }

    // ---- Действия ----

    /// Что можно сделать сейчас в этой панели.
    fn possible(&self) -> Vec<Op> {
        let (panel, other) = (&self.panels[self.active], &self.panels[1 - self.active]);
        let some = !panel.chosen().is_empty();
        let single = self.single().is_some();
        let mut all = Vec::new();
        let mut add = |op, when: bool| {
            if when {
                all.push(op)
            }
        };
        add(Op::Open, single);
        add(Op::Desktop, self.folder_here().is_some());
        add(Op::Wall, self.picture_here().is_some());
        add(Op::Shelf, self.program_here().is_some());
        if !panel.root() {
            add(Op::Rename, single && !panel.read_only);
            add(Op::Copy, some);
            add(Op::Cut, some && !panel.read_only);
            add(Op::Paste, self.kept.is_some() && !panel.read_only);
            add(Op::CopyOver, some && self.two && !other.read_only);
            add(Op::MoveOver, some && self.two && !other.read_only && !panel.read_only);
            add(Op::New, !panel.read_only);
            add(Op::Delete, some && !panel.read_only);
        }
        all
    }
    /// Единственное выбранное, если это папка или диск, но не приложение.
    fn folder_here(&self) -> Option<&places::Item> {
        self.single().filter(|item| item.info.folder && item.app().is_none())
    }
    fn picture_here(&self) -> Option<&places::Item> {
        self.single().filter(|item| item.picture())
    }
    fn program_here(&self) -> Option<&places::Item> {
        self.single().filter(|item| item.runs())
    }
    fn single(&self) -> Option<&places::Item> {
        let chosen = self.panels[self.active].chosen();
        if chosen.len() == 1 { chosen.first().copied() } else { None }
    }

    fn act(&mut self, act: Act) {
        self.dirty = true;
        match act {
            Act::Do(op) => self.operate(op),
            Act::Back(number) => {
                self.active = number;
                self.panels[number].back();
            }
            Act::Up(number) => {
                self.active = number;
                self.panels[number].up();
            }
            Act::Go(number, path) => {
                self.active = number;
                self.panels[number].go(&path);
            }
            Act::Sort(number, column) => self.panels[number].sort_by(column),
            Act::Row(..) | Act::Bar(_) => {}
            Act::Yes | Act::Skip | Act::No => self.answer(act),
        }
    }
    fn operate(&mut self, op: Op) {
        // То, чего сейчас нельзя, клавиша не делает; подсказок и пунктов меню о нём и так нет.
        let free = matches!(op, Op::Up | Op::Other | Op::Two | Op::Refresh | Op::All);
        if !free && !self.possible().contains(&op) {
            return;
        }
        let panel = &mut self.panels[self.active];
        match op {
            Op::Open => {
                let item = panel.chosen()[0].clone();
                if item.info.folder && item.app().is_none() {
                    panel.go(&item.path);
                } else if let Err(error) = Shell::open().and_then(|shell| shell.show(&item.path)) {
                    self.dialog = Some(Dialog::Message(work::why(error), item.name));
                }
            }
            Op::Up => panel.up(),
            Op::Other => self.active = if self.two { 1 - self.active } else { 0 },
            Op::Two => {
                self.two ^= true;
                self.active = 0;
                self.fit();
                if let Err(error) = self.settings.set("explorer.two", if self.two { "yes" } else { "no" }) {
                    os::warn!("cannot save explorer.two: {error}");
                }
            }
            Op::Refresh => panel.again(None),
            Op::All => panel.mark_all(),
            Op::Rename => {
                let item = panel.chosen()[0];
                self.dialog = Some(Dialog::Name { old: Some(item.path.clone()), line: Line::new(&item.name), trouble: None });
            }
            Op::New => self.dialog = Some(Dialog::Name { old: None, line: Line::new(self.words.say("new.name")), trouble: None }),
            Op::Copy | Op::Cut => {
                self.kept = Some((panel.paths(), op == Op::Cut));
                panel.unmark();
            }
            Op::Paste => {
                let to = panel.path.clone();
                if let Some((from, moving)) = self.kept.clone() {
                    self.start(Copy { from, to, moving, replace: None });
                    if moving {
                        self.kept = None;
                    }
                }
            }
            Op::CopyOver | Op::MoveOver => {
                let from = panel.paths();
                let to = self.panels[1 - self.active].path.clone();
                self.start(Copy { from, to, moving: op == Op::MoveOver, replace: None });
            }
            Op::Delete => self.dialog = Some(Dialog::Delete(panel.paths())),
            // Дальше разговор ведёт оболочка: группы программ знает она.
            Op::Shelf => {
                if let Some(path) = self.program_here().map(|item| item.path.clone())
                    && let Err(error) = Shell::open().and_then(|shell| shell.add(&path))
                {
                    self.dialog = Some(Dialog::Message(work::why(error), String::from(name_of(&path))));
                }
            }
            Op::Desktop | Op::Wall => {
                let (key, item) = if op == Op::Wall { ("shell.wallpaper", self.picture_here()) } else { ("shell.folder", self.folder_here()) };
                if let Some(path) = item.map(|item| item.path.clone())
                    && let Err(error) = self.settings.set(key, &path)
                {
                    self.dialog = Some(Dialog::Message(work::why(error), path));
                }
            }
        }
    }
    fn start(&mut self, copy: Copy) {
        let what = if copy.moving { "moving" } else { "copying" };
        self.dialog = Some(Dialog::Busy { what, name: String::new(), done: 0, total: 0 });
        DISKS.give(Job::Copy(copy));
    }
    /// Ответ на вопрос.
    fn answer(&mut self, act: Act) {
        let Some(dialog) = self.dialog.take() else { return };
        match (dialog, act) {
            (Dialog::Busy { what, name, done, total }, _) => {
                STOP.store(true, Ordering::Release); // закроется, когда дело и вправду остановится
                self.dialog = Some(Dialog::Busy { what, name, done, total });
            }
            (Dialog::Name { old, line, .. }, Act::Yes) => {
                let name = line.text.trim();
                let trouble = if name.is_empty() || name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|']) || name == "." || name == ".." {
                    Some("error.name")
                } else {
                    None
                };
                if trouble.is_some() {
                    self.dialog = Some(Dialog::Name { old, line, trouble });
                    return;
                }
                let folder = old.as_deref().map_or(self.panels[self.active].path.as_str(), parent);
                let path = format!("{folder}/{name}");
                match old {
                    Some(old) if old == path => {}
                    Some(old) => DISKS.give(Job::Rename(old, path)),
                    None => DISKS.give(Job::Folder(path)),
                }
            }
            (Dialog::Delete(paths), Act::Yes) => {
                self.dialog = Some(Dialog::Busy { what: "deleting", name: String::new(), done: 0, total: 0 });
                DISKS.give(Job::Delete(paths));
            }
            (Dialog::Exists(copy, _), act @ (Act::Yes | Act::Skip)) => self.start(Copy { replace: Some(act == Act::Yes), ..copy }),
            _ => {}
        }
    }

    // ---- Меню ----

    fn menu(&mut self, at: Option<(i32, i32)>) {
        if self.dialog.is_some() {
            return;
        }
        self.over = at.or(self.over);
        let mut empty = false; // нажали мимо имён: пункты — о самой папке
        match self.zone() {
            Some((_, Act::Row(number, place))) if at.is_some() => {
                self.active = number;
                let panel = &mut self.panels[number];
                if panel.marks.get(place) != Some(&true) {
                    panel.unmark();
                    panel.cursor = place;
                }
            }
            _ if at.is_some() => {
                self.active = usize::from(self.two && at.is_some_and(|(x, _)| x >= self.size.0 / 2));
                empty = true;
            }
            _ => {}
        }
        let words = &self.words;
        let own = |op: &Op| matches!(op, Op::Paste | Op::New);
        let mut ops: Vec<Op> = self.possible().into_iter().filter(|op| !empty || own(op)).collect();
        if !self.panels[self.active].root() {
            ops.push(Op::All);
        }
        ops.push(Op::Refresh);
        let item = |op: &Op| {
            let (icon, key) = match op {
                Op::Open if self.program_here().is_some() => ("play", "start"),
                Op::Open => ("folder", "open"),
                Op::Desktop => ("view", "desktop"),
                Op::Wall => ("picture", "wall"),
                Op::Shelf => ("apps", "shelf"),
                Op::Rename => ("rename", "rename"),
                Op::Copy => ("copy", "copy"),
                Op::Cut => ("move", "cut"),
                Op::Paste => ("copy", "paste"),
                Op::CopyOver => ("copy", "copy.over"),
                Op::MoveOver => ("move", "move.over"),
                Op::New => ("folderplus", "new"),
                Op::Delete => ("trash", "delete"),
                Op::All => ("tick", "all"),
                _ => ("restart", "refresh"),
            };
            Item { apart: matches!(op, Op::Rename | Op::New | Op::Delete | Op::All), danger: *op == Op::Delete, ..Item::new(icon, words.say(key)) }
        };
        let items: Vec<Item> = ops.iter().map(item).collect();
        let panel = &self.panels[self.active];
        let title = if empty { String::from(name_of(&panel.path)) } else { view::title_of(&panel.chosen(), words) };
        let title = if title.is_empty() { String::from(words.say("files")) } else { title };
        // Клавишей — у строки с курсором.
        let list = self.list(self.active);
        let spot = if at.is_some() { (0, 0) } else { (list.x + 60, list.y + (panel.cursor.saturating_sub(panel.top) as i32 + 1) * ROW) };
        if Shell::open().and_then(|shell| shell.menu(self.window, spot, &title, &items, &self.choice)).is_ok() {
            self.offered = ops;
        }
        self.dirty = true;
    }
    fn chosen(&mut self, event: Event) {
        if let Some(&op) = shell::chosen(&event).and_then(|number| self.offered.get(number)) {
            self.act(Act::Do(op));
        }
    }

    // ---- Сделанное на дисках ----

    fn done(&mut self, done: Done) {
        // Диски те же — перерисовывать нечего.
        self.dirty |= !matches!(&done, Done::Volumes(volumes) if places::same(volumes, &self.volumes));
        match done {
            Done::Listed(listed) => {
                let panel = &mut self.panels[listed.panel];
                if let Err(error) = &listed.items {
                    // Папки нет: остаёмся, где были, а если не были нигде — к дискам.
                    let (key, name) = (work::why(*error), String::from(name_of(&listed.path)));
                    let lost = !panel.known || listed.path == panel.path;
                    panel.take(listed);
                    if lost {
                        panel.go("/");
                    }
                    self.dialog = Some(Dialog::Message(key, name));
                } else {
                    panel.take(listed);
                }
            }
            Done::Volumes(volumes) => {
                if places::same(&volumes, &self.volumes) {
                    return;
                }
                let first = self.volumes.is_empty();
                self.volumes = volumes;
                let here =
                    |path: &str| self.volumes.iter().any(|volume| path[1..].split('/').next() == Some(&volume.name) && volume.state != FILES_VOLUME_EMPTY);
                let gone = [0, 1].map(|number| !self.panels[number].root() && !here(&self.panels[number].path));
                for (panel, gone) in self.panels.iter_mut().zip(gone) {
                    if gone {
                        panel.go("/"); // диск вынули
                    } else if panel.root() && !first && panel.known {
                        panel.again(None);
                    }
                }
            }
            Done::Exists(copy, count) => self.dialog = Some(Dialog::Exists(copy, count)),
            Done::Progress(now, bytes, all) => {
                if let Some(Dialog::Busy { name, done, total, .. }) = &mut self.dialog {
                    (*name, *done, *total) = (now, bytes, all);
                }
            }
            Done::Finished(result) => {
                self.dialog = None;
                let mut select = None;
                match result {
                    Ok(name) => select = name,
                    Err((key, name)) => self.dialog = Some(Dialog::Message(key, name)),
                }
                for number in 0..2 {
                    if self.panels[number].known && !self.panels[number].root() {
                        self.panels[number].again(if number == self.active { select.clone() } else { None });
                    }
                }
            }
        }
    }
}
