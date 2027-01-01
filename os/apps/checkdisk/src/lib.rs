//! CheckDisk. Запуск из «Файлов» лишь выбирает раздел, проверку начинает человек.
#![no_std]

mod format;
mod view;
mod work;

use core::time::Duration;
use os::{
    Error, Message, Port, Result,
    abi::*,
    alloc::{boxed::Box, format, string::String, vec::Vec},
    files::{Volume, audit_report, smart_report},
    screen::*,
    settings::{News, Settings},
    ui::{Line, Zone},
    words::{Language, Words},
};
use work::{Done, Job, WORK};

os::program!(main);

static LANGUAGES: [Language; 3] = [
    Language { mark: "en", name: "English", words: include_str!("../words/en.txt") },
    Language { mark: "ru", name: "Русский", words: include_str!("../words/ru.txt") },
    Language { mark: "it", name: "Italiano", words: include_str!("../words/it.txt") },
];

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Quick,
    Full,
    Repair,
}
impl Mode {
    const ALL: [Mode; 3] = [Mode::Quick, Mode::Full, Mode::Repair];
    fn key(self) -> &'static str {
        match self {
            Self::Quick => "quick",
            Self::Full => "full",
            Self::Repair => "repair",
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Loading,
    Setup,
    Smart,
    Reading,
    Surface,
    Format,
    Preparing,
    Erase,
    Formatting,
    Confirm,
    Running,
    Stopping,
    Report,
    Save,
    Saving,
}
impl Page {
    const TABS: [Self; 4] = [Self::Setup, Self::Smart, Self::Surface, Self::Format];
    fn setup(self) -> bool {
        Self::TABS.contains(&self)
    }
    fn physical(self) -> bool {
        matches!(self, Self::Smart | Self::Surface)
    }
    fn title(self) -> &'static str {
        match self {
            Self::Format => "format",
            Self::Surface => "surface",
            Self::Smart => "smart",
            _ => "check",
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Act {
    Tab(Page),
    Disk(usize),
    Refresh,
    Choose(Mode),
    Sample(bool),
    Start,
    System(u32),
    Label,
    Prepare,
    Name,
    Erase,
    Repair,
    Back,
    Stop,
    SaveAs,
    Field,
    Save,
    Scroll(i32),
}

struct App {
    screen: Screen,
    state: Option<State>,
    window: u32,
    look: &'static Look,
    words: Words,
    page: Page,
    tab: Page,
    disks: Vec<Volume>,
    name: String,
    mode: Mode,
    sample: bool,
    format: format::Draft,
    data: files_audit,
    smart: Option<Box<block_smart>>,
    report: String,
    columns: Option<String>,
    rows: Vec<String>,
    top: usize,
    path: Line,
    saved: bool,
    error: Option<Error>,
    busy: Option<files_busy>,
    zones: Vec<Zone<Act>>,
    focus: Option<Act>,
    over: Option<Act>,
    pressed: Option<Act>,
    dirty: bool,
    closing: bool,
}

fn main() -> Result {
    let settings = Settings::open()?;
    let news = News::new(&settings, &["shell.language"])?;
    let screen = Screen::open()?;
    let port = Port::new()?;
    let view = Port::new()?;
    screen.watch(&view)?;
    WORK.start(work::work)?;
    let name = os::arguments()
        .ok()
        .and_then(|path| String::from_utf8(path).ok())
        .and_then(|path| path.strip_prefix('/')?.split('/').next().map(String::from))
        .unwrap_or_default();
    let mut app = App {
        window: screen.window(view::W, view::H, "app_tools\tCheckDisk", &port)?,
        state: screen.state().ok(),
        look: screen.look(),
        screen,
        words: Words::new(&LANGUAGES),
        page: Page::Loading,
        tab: Page::Setup,
        disks: Vec::new(),
        name,
        mode: Mode::Quick,
        sample: false,
        format: format::Draft::default(),
        data: files_audit::default(),
        smart: None,
        report: String::new(),
        columns: None,
        rows: Vec::new(),
        top: 0,
        path: Line::default(),
        saved: false,
        error: None,
        busy: None,
        zones: Vec::new(),
        focus: None,
        over: None,
        pressed: None,
        dirty: true,
        closing: false,
    };
    app.words.choose(&settings);
    WORK.give(Job::List);
    let mut buffer = [0; 1024];
    while !app.closing || WORK.busy() {
        let mut wait = WORK.pause(if app.dirty { Duration::ZERO } else { Duration::from_secs(1) });
        for _ in 0..64 {
            let Ok((from, message)) = os::receive_any(&mut buffer, wait) else { break };
            wait = Duration::ZERO;
            if news.hears(&settings, from, &message) {
                app.words.choose(&settings);
                app.translate();
                app.dirty = true;
                continue;
            }
            match message {
                Message::Event(event) if from == port.id() || from == view.id() => {
                    if let Some(input) = Input::of(event) {
                        app.input(input, &port);
                    }
                }
                Message::Gone(_) if from == view.id() => app.close(),
                _ => {}
            }
        }
        for done in WORK.take() {
            app.done(done);
        }
        app.tick_ticket();
        if app.dirty {
            app.dirty = false;
            if app.state.is_some() && app.draw().is_err() {
                app.close();
            }
        }
    }
    Ok(())
}

impl App {
    fn visible(&self) -> &[Volume] {
        if self.tab.physical() { &self.disks } else { &self.disks[..self.disks.partition_point(|disk| matches!(disk.system, FILES_FAT32 | FILES_EXFAT))] }
    }
    fn selected(&self) -> Option<usize> {
        self.visible().iter().position(|disk| disk.name == self.name)
    }
    fn disk(&self) -> Option<&Volume> {
        self.selected().map(|pos| &self.disks[pos])
    }
    fn change(&mut self, page: Page) {
        if self.page == Page::Erase {
            self.format.ticket = None;
            self.format.name = Line::default();
        }
        self.page = page;
        if page.setup() {
            self.tab = page;
            self.smart = None;
        }
        // Места нажатий и фокус от предыдущей страницы здесь уже недействительны.
        self.zones.clear();
        self.focus = match page {
            Page::Confirm => Some(Act::Back),
            Page::Erase => Some(Act::Name),
            Page::Save => Some(Act::Field),
            _ => None,
        };
        self.over = None;
        self.pressed = None;
        self.error = None;
        self.busy = None;
        self.dirty = true;
    }
    fn close(&mut self) {
        self.closing = true;
        if self.page == Page::Running {
            self.act(Act::Stop);
        }
    }
    fn done(&mut self, done: Done) {
        self.dirty = true;
        match done {
            Done::Listed(result) => {
                self.change(self.tab);
                self.disks.clear();
                match result {
                    Ok(disks) => {
                        self.disks = disks;
                        if self.name.is_empty()
                            && let Some(first) = self.visible().first()
                        {
                            self.name = first.name.clone();
                        }
                        if self.disk().is_none_or(|d| d.read_only) && self.mode == Mode::Repair {
                            self.mode = Mode::Quick;
                        }
                        self.reset_format();
                    }
                    Err(error) => self.error = Some(error),
                }
            }
            Done::Prepared(Ok(ticket)) => {
                self.format.ticket = Some(ticket);
                self.change(Page::Erase);
            }
            Done::Prepared(Err(error)) => {
                self.change(Page::Format);
                self.error = Some(error);
            }
            Done::Refreshed(result) => {
                // После создания ФС меняются метка и тип тома. Сам отчёт оставляем открытым.
                self.disks = result.unwrap_or_default();
                if self.page.setup() {
                    self.reset_format();
                }
            }
            Done::Progress(data) => {
                self.data = data;
                if data.done != 0 {
                    self.show_report();
                }
            }
            Done::Smart(data) => {
                self.smart = Some(data);
                self.show_report();
            }
            Done::Busy(owner) => {
                self.change(self.tab);
                self.error = Some(Error::BUSY);
                self.busy = Some(owner);
            }
            Done::Failed(error) => {
                self.change(self.tab);
                self.error = Some(error);
            }
            Done::Saved(Ok(())) => {
                self.change(Page::Report);
                self.saved = true;
            }
            Done::Saved(Err(error)) => {
                self.change(Page::Save);
                self.error = Some(error);
            }
        }
    }
    fn show_report(&mut self) {
        self.top = 0;
        self.saved = false;
        self.change(Page::Report);
        self.translate();
    }
    fn translate(&mut self) {
        if !matches!(self.page, Page::Report | Page::Save | Page::Saving) {
            return;
        }
        let path = format!("/{}", self.name);
        self.report = if let Some(data) = self.smart.as_ref() {
            smart_report(&path, data, self.words.mark())
        } else {
            audit_report(&path, &self.data, self.words.mark())
        };
        self.columns = None;
        self.rows.clear();
        // У SMART заголовок и статус закреплены сверху. Шапка таблицы остаётся видна
        // и у последнего атрибута. Сам текст для сохранения остаётся неизменным.
        for line in self.report.lines().skip(if self.smart.is_some() { 2 } else { 0 }) {
            if self.smart.is_some() && line.starts_with("ID  ") {
                self.columns = Some(String::from(line));
                continue;
            }
            view::wrap(&self.screen, line, &mut self.rows);
        }
        self.scroll(0);
    }
    fn lines(&self) -> usize {
        view::LINES - usize::from(self.columns.is_some())
    }
    fn scroll(&mut self, delta: i32) {
        self.top = self.top.saturating_add_signed(delta as isize).min(self.rows.len().saturating_sub(self.lines()));
        self.dirty = true;
    }
    fn act(&mut self, act: Act) {
        use Act::*;
        self.dirty = true;
        match (self.page, act) {
            (page, Tab(tab)) if page.setup() && tab.setup() && page != tab => {
                self.mode = Mode::Quick;
                self.sample = false;
                self.change(tab);
                if self.name.is_empty()
                    && let Some(first) = self.visible().first()
                {
                    self.name = first.name.clone();
                }
                self.reset_format();
            }
            (Page::Format, System(system)) => {
                self.format.system = system;
                self.error = None;
                self.focus = None;
            }
            (Page::Format, Label) => self.focus = Some(Label),
            (Page::Format, Prepare) => self.prepare(),
            (Page::Erase, Name) => self.focus = Some(Name),
            (Page::Erase, Back) => self.change(Page::Format),
            (Page::Erase, Erase) => self.erase(),
            (page, Refresh) if page.setup() => {
                self.change(Page::Loading);
                WORK.give(Job::List);
            }
            (page, Disk(pos)) if page.setup() && pos < self.visible().len() => {
                self.name = self.disks[pos].name.clone();
                self.reset_format();
                self.mode = Mode::Quick;
                self.error = None;
                self.focus = None;
            }
            (Page::Setup, Choose(mode)) if self.disk().is_some_and(|d| mode != Mode::Repair || !d.read_only) => {
                self.mode = mode;
                self.error = None;
                self.focus = None;
            }
            (Page::Surface, Sample(sample)) if self.disk().is_some() => {
                self.sample = sample;
                self.error = None;
                self.focus = None;
            }
            (Page::Setup, Start) if self.mode == Mode::Repair => {
                if self.disk().is_some_and(|d| !d.read_only) {
                    self.change(Page::Confirm);
                }
            }
            (Page::Smart, Start) if self.disk().is_some() => {
                self.change(Page::Reading);
                WORK.give(Job::Smart(format!("/{}", self.name)));
            }
            (Page::Surface, Start) if self.disk().is_some() => {
                let flags = FILES_AUDIT_SURFACE | if self.sample { FILES_AUDIT_SAMPLE } else { 0 };
                self.data = files_audit { phase: 5, flags, ..files_audit::default() };
                self.change(Page::Running);
                work::start(Job::Surface(format!("/{}", self.name), self.sample));
            }
            (Page::Setup, Start) | (Page::Confirm, Repair) => {
                if let Some(disk) = self.disk().cloned() {
                    self.data = files_audit::default();
                    self.change(Page::Running);
                    work::start(Job::Check(disk, self.mode));
                }
            }
            (Page::Confirm | Page::Report, Back) => {
                self.mode = Mode::Quick;
                self.change(if self.tab.physical() { self.tab } else { Page::Setup });
            }
            (Page::Running, Stop) => {
                work::cancel();
                self.change(Page::Stopping);
            }
            (Page::Report, Scroll(delta)) => self.scroll(delta),
            (Page::Report, SaveAs) => {
                // По умолчанию предлагаем другой том. Путь можно изменить перед записью.
                let folder = self.visible().iter().find(|d| d.name != self.name && !d.read_only).map_or("data", |d| d.name.as_str());
                let path = format!("/{folder}/CheckDisk-{}-{}.txt", self.name, os::clock_us() / 1000);
                self.path = Line::offered(&path, path.len());
                self.change(Page::Save);
            }
            (Page::Save, Field) => self.focus = Some(Field),
            (Page::Save, Back) => self.change(Page::Report),
            (Page::Save, Save) => {
                self.change(Page::Saving);
                WORK.give(Job::Save(self.path.text.clone(), self.report.clone()));
            }
            _ => {}
        }
    }
    fn input(&mut self, input: Input, port: &Port) {
        if self.closing {
            return;
        }
        match input {
            Input::Close(_) if self.page != Page::Formatting => self.close(),
            Input::Changed => {
                let state = self.screen.state().ok().filter(|s| s.ready);
                if state != self.state && state.is_some() {
                    let _ = self.screen.close_to_reopen(self.window);
                    match self.screen.window(view::W, view::H, "app_tools\tCheckDisk", port) {
                        Ok(window) => self.window = window,
                        Err(_) => self.close(),
                    }
                }
                self.state = state;
                self.look = self.screen.look();
                self.dirty = true;
            }
            Input::Key(k) if k.down && k.number == self.window => self.key(k),
            Input::Mouse(m) if m.number == self.window => {
                let over = self.zones.iter().find(|z| z.at.has(m.x, m.y)).map(|z| z.act);
                self.dirty |= self.over != over;
                if matches!(self.page, Page::Confirm | Page::Erase) && over == Some(Act::Back) && self.focus != Some(Act::Name) {
                    self.focus = Some(Act::Back);
                }
                self.over = over;
                if m.lines != 0 {
                    match self.page {
                        Page::Report => self.scroll(-m.lines),
                        page if page.setup() && m.x < view::SIDE => self.move_disk(-m.lines.signum()),
                        _ => {}
                    }
                }
                if m.pressed(1) {
                    self.pressed = over;
                    let field = match over {
                        Some(Act::Field) => Some((&mut self.path, view::FIELD)),
                        Some(Act::Name) => Some((&mut self.format.name, view::NAME)),
                        Some(Act::Label) => Some((&mut self.format.label, view::LABEL_FIELD)),
                        _ => None,
                    };
                    if let Some((line, rect)) = field {
                        let at = line.field(rect, self.focus == over).place(&self.screen, m.x);
                        line.put(at);
                        self.dirty = true;
                    }
                } else if m.released(1)
                    && let Some(act) = self.pressed.take()
                    && Some(act) == over
                {
                    self.act(act);
                }
            }
            Input::Left(_) | Input::Focus(_, false) => {
                self.pressed = None;
                self.over = None;
                if self.page == Page::Confirm || (self.page == Page::Erase && self.focus == Some(Act::Erase)) {
                    self.focus = Some(Act::Back);
                }
                self.dirty = true;
            }
            _ => {}
        }
    }
    fn move_disk(&mut self, delta: i32) {
        if !self.visible().is_empty() {
            let pos = self.selected().map_or(0, |i| i.saturating_add_signed(delta as isize).min(self.visible().len() - 1));
            if Some(pos) != self.selected() {
                self.act(Act::Disk(pos));
            }
        }
    }
    fn key(&mut self, k: Key) {
        use Act::*;
        let code = k.code;
        if k.again && matches!(code, INPUT_KEY_ENTER | INPUT_KEY_PAD_ENTER | INPUT_KEY_ESC | INPUT_KEY_SPACE) {
            return;
        }
        self.over = None;
        self.dirty = true;
        if self.format_key(&k) {
            return;
        }
        if self.page == Page::Save
            && self.focus == Some(Field)
            && !matches!(code, INPUT_KEY_ENTER | INPUT_KEY_PAD_ENTER | INPUT_KEY_TAB | INPUT_KEY_ESC)
            && self.path.key(&k)
        {
            self.error = None;
            return;
        }
        match code {
            INPUT_KEY_ESC => match self.page {
                Page::Setup | Page::Loading => self.close(),
                Page::Format | Page::Smart | Page::Surface => self.act(Tab(Page::Setup)),
                Page::Running => self.act(Stop),
                _ => self.act(Back),
            },
            INPUT_KEY_TAB if k.ctrl && self.page.setup() => {
                let tabs = Page::TABS;
                let pos = tabs.iter().position(|&tab| tab == self.tab).unwrap_or(0);
                self.act(Tab(tabs[(pos + if k.shift { tabs.len() - 1 } else { 1 }) % tabs.len()]));
            }
            INPUT_KEY_TAB => {
                let buttons: Vec<_> = self.zones.iter().map(|z| z.act).filter(|a| !matches!(a, Disk(_) | Choose(_) | Sample(_) | Scroll(_))).collect();
                if !buttons.is_empty() {
                    let at = buttons.iter().position(|&a| self.focus == Some(a));
                    let next = if k.shift { at.unwrap_or(0) + buttons.len() - 1 } else { at.map_or(0, |i| i + 1) };
                    self.focus = Some(buttons[next % buttons.len()]);
                }
            }
            INPUT_KEY_ENTER | INPUT_KEY_PAD_ENTER | INPUT_KEY_SPACE => match self.focus {
                Some(Field) if code != INPUT_KEY_SPACE => self.act(Save),
                Some(Label) if code != INPUT_KEY_SPACE => self.act(Prepare),
                Some(Name) if code != INPUT_KEY_SPACE => self.act(Back),
                Some(act) => self.act(act),
                None if self.page == Page::Setup || self.page.physical() => self.act(Start),
                None if self.page == Page::Format => self.act(Prepare),
                None if self.page == Page::Confirm => self.act(Back),
                _ => {}
            },
            INPUT_KEY_UP | INPUT_KEY_DOWN if self.page.setup() => self.move_disk(if code == INPUT_KEY_UP { -1 } else { 1 }),
            INPUT_KEY_LEFT | INPUT_KEY_RIGHT if self.page == Page::Surface => self.act(Sample(!self.sample)),
            INPUT_KEY_LEFT | INPUT_KEY_RIGHT if self.page == Page::Setup => {
                if let Some(disk) = self.disk() {
                    let n = if disk.read_only { 2 } else { 3 };
                    let pos = (self.mode as usize + if code == INPUT_KEY_LEFT { n - 1 } else { 1 }) % n;
                    self.act(Choose(Mode::ALL[pos]));
                }
            }
            _ if code == INPUT_KEY_F1 + 4 => self.act(Refresh),
            _ if self.page == Page::Report => match code {
                INPUT_KEY_UP => self.scroll(-1),
                INPUT_KEY_DOWN => self.scroll(1),
                INPUT_KEY_PAGE_UP => self.scroll(-(self.lines() as i32)),
                INPUT_KEY_PAGE_DOWN => self.scroll(self.lines() as i32),
                INPUT_KEY_HOME => self.scroll(i32::MIN),
                INPUT_KEY_END => self.scroll(i32::MAX),
                _ if k.ctrl && k.sign.is_some_and(|s| s.eq_ignore_ascii_case(&'s')) => self.act(SaveAs),
                _ => {}
            },
            _ => {}
        }
    }
}
