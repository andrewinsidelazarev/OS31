//! «Видео». Оболочка открывает ролик из «Файлов» или медиатеки в одном окне.
//! Переключение на весь экран меняет только окно, воспроизведение от него не зависит.
#![no_std]
mod input;
mod prefetch;
#[path = "../../../formats/mp3/src/tables.rs"]
mod tables;
mod outputs;
mod play;
mod playlist;
mod signal;
mod tiles;
mod timing;
mod view;
// Кнопки, тени и ползунки светлой темы общие с «Музыкой».
#[allow(dead_code)]
#[path = "../../music/src/depth.rs"]
mod depth;

use core::time::Duration;
use os::{
    Error, Message, Port, Result, abi::*, alloc::{format, string::String, vec, vec::Vec},
    screen::*, settings::{News, Settings}, shell::Shell, words::{Language, Words},
};
use play::Status;

os::program!(main);

static LANGUAGES: [Language; 3] = [
    Language { mark: "en", name: "English", words: include_str!("../words/en.txt") },
    Language { mark: "ru", name: "Русский", words: include_str!("../words/ru.txt") },
    Language { mark: "it", name: "Italiano", words: include_str!("../words/it.txt") },
];

const F11: u32 = INPUT_KEY_F1 + 10;
const M: u32 = INPUT_KEY_A + 12;
const O: u32 = INPUT_KEY_A + 14;
const BAR: i32 = 104;

#[derive(Clone, Copy, PartialEq)]
enum Action {
    Toggle,
    Back,
    Forward,
    Seek,
    List,
    Output,
    Volume,
    Full,
}

struct Player {
    screen: Screen,
    port: Port,
    words: Words,
    look: &'static Look,
    window: u32,
    state: State,
    size: (i32, i32),
    full: bool,
    path: String,
    status: Status,
    picture: Option<play::Image>,
    original: Option<Vec<u8>>,
    outputs: outputs::Outputs,
    list: Option<playlist::Playlist>,
    bar_until: u64,
    visible: bool,
    plane: bool,
    can_scale: bool,
    scaled: u32,
    screen_us: u64,
    slow_screen: u64,
    previous_send: u64,
    report_at: u64,
    max_interval: u64,
    slow_at: u32,
    max_at: u32,
    long_intervals: u32,
    hover: Option<Action>,
    drag: Option<Action>,
    repaint: bool,
    controls: bool,
    rail_at: u64,
    finished: bool,
    measuring: bool,
}

fn main() -> Result {
    let settings = Settings::open()?;
    let news = News::new(&settings, &["shell.language"])?;
    let screen = Screen::open()?;
    let (port, view, files) = (Port::new()?, Port::new()?, Port::new()?);
    screen.watch(&view)?;
    let shell = Shell::open().ok();
    let outputs = outputs::Outputs::open(&settings)?;
    let _ = shell.as_ref().map(|shell| shell.files(&files));
    play::start()?;
    playlist::start()?;
    let volume = settings.get("video.volume").ok().and_then(|s| s.parse().ok()).unwrap_or(100);
    play::volume(volume, false);
    let args = os::arguments().ok().and_then(|bytes| String::from_utf8(bytes).ok()).unwrap_or_default();
    let compact = args.starts_with("--smooth ") || settings.get("video.avi.half").is_ok_and(|s| s == "1");
    play::COMPACT.store(compact, core::sync::atomic::Ordering::Relaxed);
    let args = args.strip_prefix("--smooth ").unwrap_or(&args);
    let (path, full, measuring) = match args.split_once(' ') {
        Some(("--bench-full", path)) => (path, true, true),
        Some(("--bench", path)) => (path, false, true),
        _ => (args, false, false),
    };
    let mut it = Player {
        look: screen.look(), state: screen.state()?, screen, port,
        words: Words::new(&LANGUAGES), window: 0, size: (0, 0), full, measuring,
        outputs, path: String::new(), status: play::take().0, picture: None, original: None, list: None, bar_until: 0,
        visible: true, plane: false, can_scale: true, scaled: 0, screen_us: 0, slow_screen: 0, previous_send: 0, report_at: 0, max_interval: 0, long_intervals: 0, slow_at: 0, max_at: 0,
        hover: None, drag: None, repaint: true, controls: true, rail_at: 0, finished: false,
    };
    it.words.choose(&settings);
    it.window()?;
    if path.starts_with('/') {
        it.open(path.into());
        if measuring && full {
            it.bar_until = 0;
        }
    }
    let mut buffer = vec![0; 1024];
    while !it.finished {
        it.render()?;
        let idle = it.path.is_empty() || it.status.ended || it.status.error.is_some() || it.list.is_some();
        let mut wait = Duration::from_millis(if idle { 60 } else { 2 });
        for _ in 0..48 {
            let Ok((from, message)) = os::receive_any(&mut buffer, wait) else { break };
            wait = Duration::ZERO;
            if news.hears(&settings, from, &message) {
                it.words.choose(&settings);
                let _ = it.screen.title(it.window, it.words.say("title"));
                it.repaint = true;
                continue;
            }
            match message {
                Message::Event(event) if from == it.outputs.choices.id() => it.chosen(&event, &settings),
                Message::Event(_) if from == it.outputs.changes.id() => it.outputs_changed(),
                Message::Gone(_) if from == it.outputs.changes.id() => {
                    let _ = it.outputs.connect();
                    it.outputs_changed();
                }
                Message::Event(event) if from == it.port.id() || from == view.id() => {
                    if let Some(input) = Input::of(event) {
                        it.input(input)?;
                    }
                }
                Message::Event(_) if from == files.id() => {
                    let mut last = None;
                    while let Some(path) = shell.as_ref().and_then(|s| s.take().ok()) {
                        if !path.is_empty() || last.is_none() {
                            last = Some(path);
                        }
                    }
                    if let Some(path) = last {
                        if !path.is_empty() {
                            it.open(path);
                        }
                        let _ = it.screen.raise(it.window);
                    }
                }
                Message::Gone(_) if from == files.id() => { let _ = shell.as_ref().map(|s| s.files(&files)); }
                Message::Gone(_) if from == view.id() => it.finished = true,
                _ => {}
            }
        }
    }
    play::open("", false);
    if volume != it.status.volume {
        let _ = settings.set("video.volume", &format!("{}", it.status.volume));
    }
    Ok(())
}

impl Player {
    fn window(&mut self) -> Result {
        if self.window != 0 {
            let _ = self.screen.close_to_reopen(self.window);
        }
        let title = format!("movie\t{}", self.words.say("title"));
        self.window = if self.full {
            self.size = (self.state.width, self.state.height);
            self.screen.full(&title, &self.port)?
        } else {
            let room = self.screen.room().unwrap_or(Rect::new(0, 0, self.state.width, self.state.height));
            self.size = ((room.w - SCREEN_FRAME_WIDTH as i32).min(800), (room.h - SCREEN_FRAME_HEIGHT as i32).min(450 + BAR));
            self.screen.window(self.size.0, self.size.1, &title, &self.port)?
        };
        self.outputs.menu = None;
        self.look = self.screen.look();
        self.plane = false;
        self.can_scale = true;
        play::BLOCKS.store(self.screen.begin_video(self.window).unwrap_or(false), core::sync::atomic::Ordering::Relaxed);
        self.scaled = 0;
        self.repaint = true;
        self.wake();
        Ok(())
    }
    fn wake(&mut self) {
        self.bar_until = os::clock_us() + 2_500_000;
    }
    fn open(&mut self, path: String) {
        self.dismiss(false);
        self.path = if path.starts_with("/media/") && let Ok(files) = os::files::Files::open() {
            files.from_shelf(path)
        } else {
            path
        };
        self.picture = None;
        self.original = None;
        self.repaint = true;
        self.drag = None;
        self.wake();
        play::open(&self.path, self.measuring);
        self.status = play::status();
    }
    fn jump(&mut self, frame: u32) {
        if let Some(about) = self.status.about {
            self.status.frame = frame.min(about.frames - 1);
            play::seek(self.status.frame);
        }
    }
    fn adjust(&mut self, volume: i32) {
        self.status.volume = volume.clamp(0, 100) as u32;
        self.status.mute = false;
        play::volume(self.status.volume, false);
        self.controls = true;
    }
    fn act(&mut self, action: Action, x: i32) -> Result {
        let status = self.status;
        let along = |bar: Rect, count: u32| {
            let part = (x - bar.x).clamp(0, bar.w) as u64;
            (part * u64::from(count) / bar.w as u64) as u32
        };
        match action {
            Action::List => self.browse(),
            Action::Full => {
                self.full = !self.full;
                self.drag = None;
                self.hover = None;
                self.window()?;
            }
            Action::Toggle if status.error.is_some() => self.open(self.path.clone()),
            Action::Toggle if !self.path.is_empty() => play::toggle(),
            Action::Output => self.output_menu(false),
            Action::Volume => self.adjust(along(self.slider(), 100) as i32),
            Action::Back | Action::Forward | Action::Seek => if let Some(about) = status.about {
                let step = (about.ticks * 10 / about.scale).max(1);
                self.jump(match action {
                    Action::Back => status.frame.saturating_sub(step),
                    Action::Forward => status.frame.saturating_add(step),
                    _ => along(self.timeline(), about.frames - 1),
                });
            },
            _ => {}
        }
        self.controls = true;
        Ok(())
    }
    fn input(&mut self, input: Input) -> Result {
        match input {
            Input::Close(number) if number == self.window => self.finished = true,
            Input::Changed => {
                let state = self.screen.state()?;
                if state.ready && state != self.state {
                    self.state = state;
                    self.window()?;
                }
                self.look = self.screen.look();
                self.repaint = true;
            }
            Input::Key(key) if key.down && key.number == self.window => {
                self.wake();
                match key.code {
                    F11 if !key.again => self.act(Action::Full, 0)?,
                    _ if self.list.is_some() => self.list_key(key),
                    INPUT_KEY_ENTER | INPUT_KEY_PAD_ENTER if !key.again => self.browse(),
                    INPUT_KEY_ESC if self.full => self.act(Action::Full, 0)?,
                    INPUT_KEY_ESC => self.finished = true,
                    INPUT_KEY_SPACE if !key.again => self.act(Action::Toggle, 0)?,
                    INPUT_KEY_LEFT => self.act(Action::Back, 0)?,
                    INPUT_KEY_RIGHT => self.act(Action::Forward, 0)?,
                    INPUT_KEY_HOME => self.jump(0),
                    INPUT_KEY_END => self.jump(u32::MAX),
                    INPUT_KEY_UP => self.adjust(self.status.volume as i32 + 5),
                    INPUT_KEY_DOWN => self.adjust(self.status.volume as i32 - 5),
                    M if !key.again => play::volume(self.status.volume, !self.status.mute),
                    O if !key.again && self.status.about.is_some_and(|a| a.rate != 0) => self.act(Action::Output, 0)?,
                    _ => {}
                }
            }
            Input::Left(_) => {
                self.hover = None;
                self.drag = None;
                self.controls = true;
            }
            Input::Mouse(mouse) if mouse.number == self.window => {
                self.wake();
                if self.list.is_some() {
                    return self.list_mouse(mouse);
                }
                let hit = self.hit(mouse.x, mouse.y);
                if self.hover != hit {
                    self.hover = hit;
                    self.controls = true;
                    let _ = self.screen.pointer(self.window, if hit.is_some() { SCREEN_HAND } else { SCREEN_ARROW });
                }
                if mouse.wheel != 0 {
                    self.adjust(self.status.volume as i32 + mouse.wheel * 5);
                }
                if mouse.pressed(1) {
                    self.drag = hit.filter(|action| matches!(action, Action::Seek | Action::Volume));
                    if let Some(action) = hit {
                        self.act(action, mouse.x)?;
                    } else if mouse.twice {
                        self.act(Action::Full, mouse.x)?;
                    }
                } else if let Some(action) = self.drag {
                    if mouse.released(1) {
                        self.drag = None;
                    }
                    self.act(action, mouse.x)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
}
