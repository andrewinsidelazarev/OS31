//! Окно для действий, которые прервут работу ОС. Дело остаётся у заказчика и повторяется
//! штатным путём. Снимок для окна не заменяет блокировку в службе перед самим действием.
use core::time::Duration;
use os::{
    Error, Message, Port, PortId, Result,
    abi::*,
    alloc::format,
    files::Files,
    icons,
    screen::{BODY, Input, LABEL, Rect, SMALL, Screen, Steps},
    words::Words,
    worker::Worker,
};

pub fn check() -> Result<Option<files_guard>> {
    Files::open()?.guard_info()
}

// У отказа BUSY есть и другие причины: например, служба уже выполняет другой запрос.
pub fn conflict(error: Error) -> Option<files_guard> {
    if error == Error::BUSY { check().ok().flatten() } else { None }
}

type Report = (u32, Result<Option<files_guard>>);
static POLL: Worker<(u32, Option<u32>), Report> = Worker::new();

fn inspect((serial, stop): (u32, Option<u32>), tell: &dyn Fn(Report)) {
    let ask = || {
        let files = Files::open()?;
        if let Some(cookie) = stop {
            match files.guard_stop(cookie) {
                // Пока нажимали кнопку, проверка могла закончиться сама.
                Ok(()) | Err(Error::NOT_FOUND | Error::CHANGED) => {}
                Err(error) => return Err(error),
            }
        }
        files.guard_info()
    };
    tell((serial, ask()));
}

const WIDTH: i32 = 548;
const HEIGHT: i32 = 218;

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Ask,
    Wait,
    Stopping,
}

#[derive(Clone, Copy, PartialEq)]
enum Button {
    Wait,
    Stop,
    Cancel,
}

struct Prompt {
    window: u32,
    port: Port,
    words: Words,
    info: Option<files_guard>,
    mode: Mode,
    focus: Button,
    held: Option<Button>,
    next: u64,
    dirty: bool,
}

/// Одно отложенное действие на клиента. Заменять его без согласия пользователя нельзя.
pub struct Dialog<J> {
    pending: Option<(Prompt, J)>,
    serial: u32,
}

impl<J> Dialog<J> {
    pub fn new() -> Result<Self> {
        POLL.start(inspect)?;
        Ok(Self { pending: None, serial: 0 })
    }

    pub fn active(&self, screen: &Screen) -> bool {
        if let Some((prompt, _)) = &self.pending {
            let _ = screen.raise(prompt.window);
            return true;
        }
        false
    }

    pub fn show(&mut self, screen: &Screen, words: Words, title: &str, job: J, info: files_guard) -> Result {
        if self.active(screen) {
            return Ok(());
        }
        let port = Port::new()?;
        let window = screen.window(WIDTH, HEIGHT, words.say(&format!("interrupt.{title}")), &port)?;
        let prompt = Prompt {
            window, port, words, info: Some(info), mode: Mode::Ask, focus: Button::Cancel,
            held: None, next: os::clock_us() + 700_000, dirty: true,
        };
        self.serial = self.serial.wrapping_add(1);
        self.pending = Some((prompt, job));
        Ok(())
    }

    pub fn cancel(&mut self, screen: &Screen) {
        if let Some((prompt, _)) = self.pending.take() {
            let _ = screen.close(prompt.window);
        }
    }

    pub fn pause(&self, wait: Duration) -> Duration {
        let Some((prompt, _)) = &self.pending else { return wait };
        if POLL.busy() { return POLL.pause(wait); }
        wait.min(Duration::from_micros(prompt.next.saturating_sub(os::clock_us())))
    }

    pub fn hears(&mut self, screen: &Screen, from: PortId, message: &Message) -> bool {
        let Some((prompt, _)) = &mut self.pending else { return false };
        if from != prompt.port.id() {
            return false;
        }
        let answer = match message {
            Message::Event(event) => Input::of(*event).and_then(|input| prompt.input(input)),
            Message::Gone(_) => Some(Button::Cancel),
            _ => None,
        };
        match answer {
            Some(Button::Cancel) => self.cancel(screen),
            Some(button) => {
                let stop = if button == Button::Stop { prompt.can_stop() } else { None };
                prompt.mode = if stop.is_some() { Mode::Stopping } else { Mode::Wait };
                prompt.reset();
                // Ни ответ прежнего окна, ни опрос до нажатия кнопки уже не дают разрешения.
                self.serial = self.serial.wrapping_add(1);
                POLL.give((self.serial, stop));
            }
            None => {}
        }
        true
    }

    pub fn tick(&mut self, screen: &Screen) -> Result<Option<J>> {
        for (serial, answer) in POLL.take() {
            let Some((prompt, _)) = &mut self.pending else { continue };
            if self.serial != serial {
                continue;
            }
            match answer {
                Err(error) => {
                    self.cancel(screen);
                    return Err(error);
                }
                Ok(None) if prompt.mode != Mode::Ask => {
                    let (old, job) = self.pending.take().unwrap();
                    screen.close(old.window)?;
                    return Ok(Some(job));
                }
                Ok(now) => prompt.update(now),
            }
        }
        if let Some((prompt, _)) = &mut self.pending {
            if prompt.dirty {
                if let Err(error) = prompt.draw(screen) {
                    self.cancel(screen);
                    return Err(error);
                }
                prompt.dirty = false;
            }
            if !POLL.busy() && os::clock_us() >= prompt.next {
                POLL.give((self.serial, None));
            }
        }
        Ok(None)
    }
}

impl Prompt {
    fn reset(&mut self) {
        self.focus = Button::Cancel;
        self.held = None;
        self.dirty = true;
    }
    fn update(&mut self, now: Option<files_guard>) {
        let identity = |item: files_guard| (item.process, item.operation, item.cookie);
        if self.info.map(identity) != now.map(identity) {
            // Согласие на остановку относится только к показанному заданию.
            if self.mode == Mode::Stopping {
                self.mode = Mode::Ask;
            }
            self.reset();
        }
        if self.info.map(|item| item.can_stop) != now.map(|item| item.can_stop) {
            self.reset();
        }
        let details = |item: files_guard| (item.count, item.permille, item.volume);
        self.dirty |= self.info.map(details) != now.map(details);
        self.info = now;
        self.next = os::clock_us() + 700_000;
    }
    fn can_stop(&self) -> Option<u32> {
        self.info.filter(|info| info.can_stop != 0 && !matches!(info.operation, FILES_BUSY_FORMAT | FILES_BUSY_WRITE)).map(|info| info.cookie)
    }
    fn buttons(&self) -> impl Iterator<Item = (Button, Rect)> {
        let show = [self.mode == Mode::Ask, self.mode != Mode::Stopping && self.can_stop().is_some(), true];
        [Button::Wait, Button::Stop, Button::Cancel].into_iter().zip(show).enumerate().filter_map(|(i, (button, shown))| {
            shown.then_some((button, Rect::new(22 + i as i32 * 172, HEIGHT - 58, 160, 36)))
        })
    }
    fn input(&mut self, input: Input) -> Option<Button> {
        match input {
            Input::Close(_) => return Some(Button::Cancel),
            Input::Focus(_, false) | Input::Left(_) => self.held = None,
            Input::Key(key) if key.down && !key.again => match key.code {
                INPUT_KEY_ESC => return Some(Button::Cancel),
                INPUT_KEY_ENTER | INPUT_KEY_PAD_ENTER | INPUT_KEY_SPACE => return Some(self.focus),
                INPUT_KEY_LEFT | INPUT_KEY_RIGHT | INPUT_KEY_TAB => {
                    let back = key.code == INPUT_KEY_LEFT || (key.code == INPUT_KEY_TAB && key.shift);
                    let count = self.buttons().count();
                    let now = self.buttons().position(|(button, _)| button == self.focus).unwrap_or(0);
                    let next = if back { now + count - 1 } else { now + 1 };
                    let focused = self.buttons().nth(next % count).unwrap().0;
                    self.focus = focused;
                    self.dirty = true;
                }
                _ => {}
            },
            Input::Mouse(mouse) if mouse.pressed(1) || mouse.released(1) => {
                let hit = self.buttons().find(|(_, at)| at.has(mouse.x, mouse.y)).map(|(button, _)| button);
                if mouse.pressed(1) {
                    self.held = hit;
                    self.focus = hit.unwrap_or(Button::Cancel);
                    self.dirty = true;
                } else if self.held.take() == hit {
                    return hit;
                }
            }
            _ => {}
        }
        None
    }
    fn draw(&self, screen: &Screen) -> Result {
        let words = &self.words;
        let look = screen.look();
        let mut steps = Steps::new();
        steps.fill(Rect::new(0, 0, WIDTH, HEIGHT), look.panel);
        let state = match self.mode {
            Mode::Ask if self.info.is_none() => "interrupt.free",
            Mode::Ask => "interrupt.busy",
            Mode::Wait => "interrupt.later",
            Mode::Stopping => "interrupt.stopping",
        };
        let title = words.say(state);
        steps.icon(if self.info.is_some() { &icons::WARNING } else { &icons::TICK }, 21, 17, 26, look, None);
        steps.text(LABEL, 58, 20, title, look.ink);
        if let Some(info) = self.info {
            let mut description = info.description(words.mark());
            if info.count > 1 {
                description.push_str(&format!("    {} {}", words.say("interrupt.count"), info.count));
            }
            for (i, line) in description.lines().take(2).enumerate() {
                steps.text(BODY, 22, 57 + 26 * i as i32, &screen.fit(BODY, line, WIDTH - 44), look.ink);
            }
            let hint = if self.mode != Mode::Ask { "interrupt.auto" } else if self.can_stop().is_some() { "interrupt.ask" } else { "interrupt.safe" };
            steps.text(SMALL, 22, 121, words.say(hint), look.soft);
        }
        for (button, at) in self.buttons() {
            let label = words.say(match button {
                Button::Wait => if self.info.is_none() { "interrupt.resume" } else { "interrupt.wait" },
                Button::Stop => "interrupt.stop",
                Button::Cancel => "interrupt.cancel",
            });
            let (fill, ink) = match button {
                Button::Wait => (look.accent, look.deep),
                Button::Stop => (look.field, look.red),
                Button::Cancel => (look.field, look.ink),
            };
            if self.focus == button {
                steps.border(at.inside(-3), look.accent, 10);
            }
            steps.round(at, fill, 8);
            steps.text(BODY, at.x + (at.w - screen.width(BODY, label)) / 2, at.y + 8, label, ink);
        }
        screen.draw(self.window, &steps)
    }
}
