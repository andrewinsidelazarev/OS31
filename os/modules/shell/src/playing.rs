//! «Сейчас играет»: песня свёрнутой программы на столе — обложка, название, полоса времени и три кнопки.
//!
//! КТО ЧТО ЗНАЕТ. Песню и очередь знает программа. Она присылает оболочке запись `shell_song` (`abi/shell.h`), когда в ней что-то изменилось, а
//! секунды между записями оболочка отсчитывает сама. Нажали кнопку — программе уходит событие, и что с ним делать, решает она.
//!
//! ТРИ ВИДА ОДНОГО И ТОГО ЖЕ. На обоях — вся плитка сразу. На панели и на верхней полосе места мало, там клетка с нотой, а плитка раскрывается из
//! неё поверх окон. Содержимое плитки рисует одна функция, `draw`: разные только место и подложка.
//!
//! ОБЛОЖКА — готовые точки, а листы виджетов хранят только шаги рисования. Поэтому она лежит на своём маленьком листе с картинкой поверх плитки и
//! переезжает вместе с ней (`Sticker`). Точки передаются экрану один раз на песню, а не каждую секунду.
//!
//! Размеры и краски — дизайн Codex: `design/DESIGN.md`, «Now playing», и `design/export/os_playing.h`.
use crate::{
    canvas::{Act, Canvas, Track},
    wall,
    widgets::Facts,
};
use os::{
    Error, Result, Sender,
    abi::*,
    alloc::{format, string::String, vec, vec::Vec},
    icons::{self, Icon},
    picture::Picture,
    screen::*,
    weather::text,
};

/// Плитка.
pub const SIZE: (i32, i32) = (368, 208);
/// Поле у края, сторона обложки, левый край подписей.
const PAD: i32 = 16;
const COVER: i32 = SHELL_COVER_SIDE as i32;
const META: i32 = 120;
/// Верх плитки: нажатие возвращает окно программы. Зона мыши у полосы времени.
const RESTORE: Rect = Rect::new(12, 12, 344, 96);
const RAIL: Rect = Rect::new(PAD, 108, SIZE.0 - 2 * PAD, 36);
const RAIL_Y: i32 = 126;
/// Диаметр ручки; её середина ходит от `GRIP / 2` до `GRIP / 2 + TRAVEL` внутри зоны.
const GRIP: i32 = 18;
pub const TRAVEL: i32 = RAIL.w - GRIP;
/// Середина кнопок и времени.
const CONTROL_Y: i32 = 168;
const TIME: i32 = 74;
/// Шаг клавиш ← и →, мс, и шаг громкости.
pub const LEAP: u32 = 10_000;
pub const LOUDER: i32 = 5;

/// Краски, которых нет в теме ОС.
struct Paint {
    live: u32,
    wait: u32,
    error: u32,
    /// Кнопка пуска, полоса и этикетка пластинки; знак на кнопке.
    signal: u32,
    play: u32,
    rim: u32,
    sleeve: u32,
    disc: u32,
    groove: u32,
}
static NIGHT: Paint = Paint {
    live: 0x5CE2C6,
    wait: 0xFFC465,
    error: 0xFF9095,
    signal: 0x5CE2C6,
    play: 0x101B20,
    rim: 0x050C13,
    sleeve: 0x102230,
    disc: 0x172F40,
    groove: 0x305365,
};
static DAY: Paint = Paint {
    live: 0x00523E,
    wait: 0x723900,
    error: 0x8B102A,
    signal: 0x007964,
    play: 0xFFFFFF,
    rim: 0xD7DCE9,
    sleeve: 0xE9F1F5,
    disc: 0xD4E6EB,
    groove: 0xA0C2CC,
};
fn paint(look: &Look) -> &'static Paint {
    if look.light { &DAY } else { &NIGHT }
}

/// Программа, которая играет, и её песня.
pub struct Playing {
    /// Окно программы: пока оно на экране, виджета нет.
    pub window: u32,
    pub client: u32,
    sender: Sender,
    song: shell_song,
    /// Когда песня была на `song.at`: дальше время считаем сами.
    since: u64,
    /// Обложка точками RGB565 и её номер: сменился — лист рисуем заново.
    cover: Vec<u8>,
    number: u32,
}
impl Playing {
    pub fn new(window: u32, client: u32, sender: Sender, song: shell_song) -> Playing {
        Playing { window, client, sender, song, since: os::clock_us(), cover: Vec::new(), number: 0 }
    }
    /// Программа прислала новую запись. Ответ — песня уже другая.
    pub fn renew(&mut self, window: u32, sender: Option<Sender>, song: shell_song) -> bool {
        let other = song.title != self.song.title || song.file != self.song.file || song.length != self.song.length;
        self.window = window;
        if let Some(sender) = sender {
            self.sender = sender;
        }
        (self.song, self.since) = (song, os::clock_us());
        other
    }
    /// Пусто — обложки у песни нет.
    pub fn set_cover(&mut self, pixels: Vec<u8>) {
        self.cover = pixels;
        self.number += 1;
    }
    pub fn state(&self) -> u32 {
        self.song.state.into()
    }
    fn can(&self, what: u32) -> bool {
        u32::from(self.song.can) & what != 0
    }
    /// На какой миллисекунде песня сейчас.
    pub fn at(&self) -> u32 {
        let passed = if self.state() == SHELL_SONG_PLAYING { (os::clock_us().saturating_sub(self.since) / 1000) as u32 } else { 0 };
        let at = self.song.at.saturating_add(passed);
        if self.song.length > 0 { at.min(self.song.length) } else { at }
    }
    /// Через сколько микросекунд сменится секунда. `None` — время стоит.
    pub fn next_second(&self) -> Option<u64> {
        let runs = self.state() == SHELL_SONG_PLAYING && (self.song.length == 0 || self.at() < self.song.length);
        runs.then(|| u64::from(1000 - self.at() % 1000) * 1000)
    }
    /// Время песни в этом месте полосы.
    pub fn time_at(&self, place: i32) -> u32 {
        ((place as u64 * u64::from(self.song.length) + TRAVEL as u64 / 2) / TRAVEL as u64) as u32
    }
    /// Перейти туда, `false` — нельзя. Не дожидаясь программы, показываем новое место: иначе ручка прыгнула бы назад.
    pub fn seek(&mut self, at: u32) -> bool {
        let able = self.seeks();
        if able {
            let at = at.min(self.song.length);
            (self.song.at, self.since) = (at, os::clock_us());
            self.tell(SHELL_DO_SEEK, at);
        }
        able
    }
    /// Громкость программы: крутят колесо быстрее, чем она отвечает, поэтому новое число помним сразу.
    pub fn louder(&mut self, by: i32) {
        self.song.volume = (i32::from(self.song.volume) + by).clamp(0, 100) as u8;
        self.tell(SHELL_DO_VOLUME, self.song.volume.into());
    }
    /// Главная кнопка: пауза, дальше, ещё раз или с начала. Что именно, программа знает сама.
    pub fn toggle(&mut self) {
        let at = self.at();
        let next = match self.state() {
            SHELL_SONG_PLAYING => SHELL_SONG_PAUSED,
            SHELL_SONG_PAUSED => SHELL_SONG_PLAYING,
            SHELL_SONG_OPENING => return,
            state => state,
        };
        (self.song.state, self.song.at, self.since) = (next as u8, at, os::clock_us());
        self.tell(SHELL_DO_TOGGLE, 0);
    }
    /// Соседняя песня очереди.
    pub fn skip(&mut self, back: bool) {
        if self.can(if back { SHELL_CAN_PREV } else { SHELL_CAN_NEXT }) {
            self.tell(if back { SHELL_DO_PREV } else { SHELL_DO_NEXT }, 0);
        }
    }
    /// Программы уже нет — о ней скажет `Message::Gone`, поэтому отказ здесь не важен.
    fn tell(&self, what: u32, value: u32) {
        let _ = self.sender.post(SHELL_EV_SONG, [self.window, what, value, 0]);
    }
    /// Полоса времени видна: длина известна, и песня уже открылась.
    fn rail(&self) -> bool {
        self.song.length > 0 && !matches!(self.state(), SHELL_SONG_OPENING | SHELL_SONG_BROKEN)
    }
    fn seeks(&self) -> bool {
        self.rail() && self.can(SHELL_CAN_SEEK) && self.state() != SHELL_SONG_ENDED
    }
    /// Всё, на что можно нажать, по порядку клавиши Tab.
    pub fn places(&self) -> Vec<Track> {
        let able = |track: &Track| match track {
            Track::Window => true,
            Track::Rail => self.seeks(),
            Track::Prev => self.can(SHELL_CAN_PREV),
            Track::Main => self.state() != SHELL_SONG_OPENING,
            Track::Next => self.can(SHELL_CAN_NEXT),
        };
        [Track::Window, Track::Rail, Track::Prev, Track::Main, Track::Next].into_iter().filter(able).collect()
    }
    /// Название: из подписей песни, а если его там нет — имя файла. Второе число — это имя файла.
    fn title(&self) -> (String, bool) {
        let title = text(&self.song.title);
        if title.is_empty() { (text(&self.song.file), true) } else { (title, false) }
    }
    /// «Море после шести — Тихая орбита»: для подсказки.
    pub fn whole(&self) -> String {
        let (title, artist) = (self.title().0, text(&self.song.artist));
        if artist.is_empty() { title } else { format!("{title} — {artist}") }
    }
    /// Поместились ли обе строки на плитке.
    pub fn cut(&self, screen: &Screen) -> bool {
        let room = SIZE.0 - PAD - META;
        screen.width(TITLE, &self.title().0) > room || screen.width(LABEL, &text(&self.song.artist)) > room
    }
    fn view(&self) -> View {
        match self.state() {
            SHELL_SONG_PLAYING => {
                View { word: "playing.on", short: "playing.on", icon: icons::BARS, ink: Ink::Live, main: icons::PAUSE, does: "playing.pause" }
            }
            SHELL_SONG_PAUSED => {
                View { word: "playing.paused", short: "playing.paused", icon: icons::PAUSE, ink: Ink::Wait, main: icons::PLAY, does: "playing.play" }
            }
            SHELL_SONG_OPENING => {
                View { word: "playing.opening", short: "playing.wait", icon: icons::CLOCK, ink: Ink::Wait, main: icons::PLAY, does: "playing.play" }
            }
            SHELL_SONG_ENDED => {
                View { word: "playing.ended", short: "playing.end", icon: icons::TICK, ink: Ink::Text, main: icons::PLAY, does: "playing.first" }
            }
            _ => View { word: "playing.broken", short: "playing.error", icon: icons::WARNING, ink: Ink::Error, main: icons::RESTART, does: "playing.again" },
        }
    }
    /// Что сделает главная кнопка: ключ слов.
    pub fn does(&self) -> &'static str {
        self.view().does
    }
}
#[derive(Clone, Copy)]
enum Ink {
    Live,
    Wait,
    Error,
    Text,
}
impl Ink {
    fn color(self, look: &Look) -> u32 {
        let paint = paint(look);
        match self {
            Ink::Live => paint.live,
            Ink::Wait => paint.wait,
            Ink::Error => paint.error,
            Ink::Text => look.soft,
        }
    }
}
/// Состояние песни словами и знаками: на плитке, на панели и на главной кнопке.
struct View {
    word: &'static str,
    short: &'static str,
    icon: Icon,
    ink: Ink,
    main: Icon,
    does: &'static str,
}

// ---- Клетка на панели ----

/// Размер, радиус, значок. Ширина постоянна: сменилось состояние — соседи остаются на местах.
fn cell(small: bool) -> (i32, i32, i32, i32) {
    if small { (64, 28, 7, 18) } else { (116, 40, 8, 24) }
}
pub fn cell_size(small: bool) -> (i32, i32) {
    let (w, h, ..) = cell(small);
    (w, h)
}
pub fn draw_cell(c: &mut Canvas, facts: &Facts, small: bool) {
    let Some(playing) = facts.song() else { return };
    let (w, h, radius, icon) = cell(small);
    let (look, view, whole) = (c.look, playing.view(), Rect::new(0, 0, w, h));
    let hot = c.zone(whole, Act::Playing);
    if facts.playing_open {
        c.steps.round(whole, look.lift, radius);
        c.steps.round(Rect::new((w - 24) / 2, h - 2 - 2, 24, 2), look.accent, 1);
    } else if hot && facts.held == Some(Act::Playing) {
        c.steps.round(whole, look.lift, radius);
        frame(c, whole, look.soft, radius, 2);
    } else if hot {
        c.steps.round(whole, look.hover, radius);
    }
    // Слово — только на широкой клетке и если помещается; иначе вместо него знак.
    const GAP: i32 = 8;
    let word = c.say(view.short);
    let room = w - 2 * 8 - icon - GAP;
    let wide = c.screen.width(LABEL, word);
    let label = !small && wide <= room;
    let second = if label { wide } else { 18 };
    let x = (w - icon - GAP - second) / 2;
    c.icon(icons::sized(&icons::APP_MUSIC, icon), x, (h - icon) / 2, icon, None);
    let (x, ink) = (x + icon + GAP, view.ink.color(look));
    if label {
        put(c, LABEL, x, h / 2, word, ink);
    } else {
        c.icon(view.icon, x, (h - second) / 2, second, Some(ink));
    }
}

// ---- Плитка ----

/// Текст, середина строки которого — на `cy`.
fn put(c: &mut Canvas, font: u32, x: i32, cy: i32, text: &str, color: u32) {
    let top = cy - c.screen.line(font) / 2;
    c.steps.text(font, x, top, text, color);
}
/// Рамка внутри места.
fn frame(c: &mut Canvas, at: Rect, color: u32, radius: i32, line: i32) {
    c.steps.shape(at, 0xFF << 24 | color, radius, line, 0);
}
fn clock(ms: u32) -> String {
    let (hours, minutes, seconds) = (ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60);
    if hours > 0 { format!("{hours}:{minutes:02}:{seconds:02}") } else { format!("{minutes}:{seconds:02}") }
}

/// Вся плитка от точки `origin`. `focus` — место, выбранное клавишами.
pub fn draw(c: &mut Canvas, facts: &Facts, origin: (i32, i32), focus: Option<Track>) {
    let Some(playing) = facts.song() else { return };
    let tile = Tile { playing, x: origin.0, y: origin.1, focus, held: &facts.held, seek: facts.seek };
    tile.head(c);
    tile.time(c);
    tile.control(c, Track::Prev);
    tile.control(c, Track::Main);
    tile.control(c, Track::Next);
}
struct Tile<'a> {
    playing: &'a Playing,
    x: i32,
    y: i32,
    focus: Option<Track>,
    held: &'a Option<Act>,
    seek: Option<i32>,
}
#[derive(Clone, Copy, PartialEq)]
enum Touch {
    None,
    Hover,
    Press,
}
impl Tile<'_> {
    fn at(&self, at: Rect) -> Rect {
        at.moved(self.x, self.y)
    }
    /// Место, на которое можно нажать, и что с ним сейчас.
    fn touch(&self, c: &mut Canvas, at: Rect, track: Track) -> Touch {
        match c.zone(self.at(at), Act::Track(track)) {
            true if *self.held == Some(Act::Track(track)) => Touch::Press,
            true if self.held.is_none() => Touch::Hover,
            _ => Touch::None,
        }
    }
    /// Рамка выбранного клавишами: снаружи, с зазором.
    fn focus(&self, c: &mut Canvas, at: Rect, radius: i32, track: Track) {
        if self.focus == Some(track) {
            frame(c, self.at(at).inside(-4), c.look.accent, radius + 4, 2);
        }
    }
    /// Обложка, состояние, выход, название и исполнитель. Всё это место возвращает окно.
    fn head(&self, c: &mut Canvas) {
        let (look, paint, song) = (c.look, paint(c.look), &self.playing.song);
        self.focus(c, RESTORE, 8, Track::Window);
        match self.touch(c, RESTORE, Track::Window) {
            Touch::Hover => frame(c, self.at(RESTORE), look.soft, 8, 1),
            Touch::Press => frame(c, self.at(RESTORE), look.accent, 8, 2),
            Touch::None => {}
        }
        c.steps.round(self.at(Rect::new(PAD - 2, PAD - 2, COVER + 4, COVER + 4)), paint.rim, 6);
        if self.playing.cover.is_empty() {
            self.disc(c);
        }
        let (left, right) = (self.x + META, self.x + SIZE.0 - PAD);
        let (view, y) = (self.playing.view(), self.y + 27);
        let ink = view.ink.color(look);
        c.icon(view.icon, left, y - 10, 20, Some(ink));
        let word = c.say(view.word);
        put(c, BODY, left + 26, y, word, ink);
        // Справа — куда играет. Имя не помещается — короткое слово, не помещается и оно — один значок.
        let (icon, short): (Icon, _) = match u32::from(song.output) {
            SHELL_OUTPUT_EARS => (icons::HEADPHONES, "playing.ears"),
            SHELL_OUTPUT_CARD => (icons::EVO_CARD, "playing.evo"),
            SHELL_OUTPUT_SPEAKER => (icons::SOUND, "playing.speaker"),
            _ => (icons::DAC, "playing.dac"),
        };
        let room = right - (left + 26 + c.screen.width(BODY, word) + 12) - 20 - 6;
        let names = [text(&song.route), c.say(short).into()];
        let name = names.iter().find(|name| !name.is_empty() && c.screen.width(BODY, name) <= room);
        let end = name.map_or(right, |name| {
            let x = right - c.screen.width(BODY, name);
            put(c, BODY, x, y, name, look.soft);
            x - 6
        });
        c.icon(icon, end - 20, y - 10, 20, Some(look.soft));
        let (title, file) = self.playing.title();
        let artist = text(&song.artist);
        let fit = if file { Screen::fit_file } else { Screen::fit };
        let title = fit(c.screen, TITLE, &title, right - left);
        put(c, TITLE, left, self.y + if artist.is_empty() { 74 } else { 60 }, &title, look.ink);
        if !artist.is_empty() {
            let artist = c.screen.fit(LABEL, &artist, right - left);
            put(c, LABEL, left, self.y + 91, &artist, paint.live);
        }
    }
    /// Пластинка вместо обложки: круги — это квадраты, скруглённые до конца.
    fn disc(&self, c: &mut Canvas) {
        let paint = paint(c.look);
        c.steps.round(self.at(Rect::new(PAD, PAD, COVER, COVER)), paint.sleeve, 6);
        let (x, y) = (self.x + PAD + COVER / 2, self.y + PAD + COVER / 2);
        let circle = |radius: i32| Rect::new(x - radius, y - radius, 2 * radius, 2 * radius);
        c.steps.round(circle(36), paint.disc, 36);
        for ring in 0..=5 {
            c.steps.border(circle(36 - 4 * ring), paint.groove, 36 - 4 * ring);
        }
        c.steps.round(circle(10), paint.signal, 10);
        c.steps.round(circle(3), paint.disc, 3);
    }
    /// Прошедшее время, длина и полоса между обложкой и кнопками.
    fn time(&self, c: &mut Canvas) {
        let (look, paint, song) = (c.look, paint(c.look), &self.playing.song);
        let rule = self.at(Rect::new(PAD, RAIL_Y, SIZE.0 - 2 * PAD, 1));
        if matches!(self.playing.state(), SHELL_SONG_OPENING | SHELL_SONG_BROKEN) {
            c.steps.fill(rule, look.edge);
            return;
        }
        let total = song.length;
        let ended = self.playing.state() == SHELL_SONG_ENDED && total > 0;
        let now = if ended { total } else { self.seek.map_or_else(|| self.playing.at(), |place| self.playing.time_at(place)) };
        let left = clock(now);
        let right = if total > 0 { clock(total) } else { String::from(if self.playing.can(SHELL_CAN_LIVE) { c.say("playing.live") } else { "—" }) };
        // Час и больше — числа длиннее: оба одинаково мельче, чтобы не налезли на кнопки.
        let fits = |font: &u32| c.screen.width(*font, &left).max(if total > 0 { c.screen.width(*font, &right) } else { 0 }) <= TIME;
        let font = [LABEL, BODY].into_iter().find(fits).unwrap_or(SMALL);
        let y = self.y + CONTROL_Y;
        put(c, font, self.x + PAD, y, &left, look.ink);
        let font = if total > 0 { font } else { LABEL };
        let x = self.x + SIZE.0 - PAD - c.screen.width(font, &right);
        put(c, font, x, y, &right, look.soft);
        if total == 0 {
            c.steps.fill(rule, look.edge);
            return;
        }
        if self.focus == Some(Track::Rail) {
            frame(c, self.at(Rect::new(PAD - 4, RAIL_Y - 16, RAIL.w + 8, 32)), look.accent, 9, 2);
        }
        let touch = if self.playing.seeks() { Some(self.touch(c, RAIL, Track::Rail)) } else { None };
        // Середина ручки: доля прошедшего от всей длины, с округлением. Произведение — в 64 битах: у часовой записи 32 мало.
        let place = self.seek.unwrap_or(((u64::from(now.min(total)) * TRAVEL as u64 + u64::from(total) / 2) / u64::from(total)) as i32);
        let track = self.at(Rect::new(RAIL.x + GRIP / 2, RAIL_Y - 3, TRAVEL, 6));
        c.steps.round(track, look.edge, 3);
        // В самом начале закрашивать нечего, но шаг остаётся: экран сравнивает рисунки по порядку шагов, и так меняется только полоса.
        if place > 0 {
            c.steps.round(Rect { w: place, ..track }, paint.signal, place.min(6) / 2);
        } else {
            c.steps.round(Rect::new(track.x + 3, track.y + 3, 1, 1), look.edge, 0);
        }
        let Some(touch) = touch else { return };
        let dot = |c: &mut Canvas, size: i32, color: u32| {
            c.steps.round(Rect::new(track.x + place - size / 2, self.y + RAIL_Y - size / 2, size, size), color, size / 2);
        };
        let pressed = self.seek.is_some();
        if touch == Touch::Hover && !pressed {
            dot(c, 24, look.hover);
        }
        dot(c, GRIP, paint.signal);
        if pressed {
            dot(c, 8, paint.play);
        }
    }
    fn control(&self, c: &mut Canvas, track: Track) {
        let (look, paint) = (c.look, paint(c.look));
        let main = track == Track::Main;
        let (icon, x) = match track {
            Track::Prev => (icons::PREV, SIZE.0 / 2 - 64),
            Track::Next => (icons::NEXT, SIZE.0 / 2 + 64),
            _ => (self.playing.view().main, SIZE.0 / 2),
        };
        let (w, h, radius, size) = if main { (64, 48, 12, 28) } else { (44, 40, 9, 24) };
        let place = Rect::new(x - w / 2, CONTROL_Y - h / 2, w, h);
        let at = self.at(place);
        let able = self.playing.places().contains(&track);
        let touch = if able { self.touch(c, place, track) } else { Touch::None };
        let (body, ink) = match (able, main, touch) {
            (false, ..) => (look.field, look.muted),
            (_, true, Touch::Press) => (look.field, paint.signal),
            (_, true, _) => (paint.signal, paint.play),
            (_, _, Touch::Press) => (look.accent, look.deep),
            (_, _, Touch::Hover) => (look.hover, look.ink),
            _ => (look.lift, look.ink),
        };
        c.steps.round(at, body, radius);
        match (main, touch) {
            (true, Touch::Press) => frame(c, at, paint.signal, radius, 2),
            (true, Touch::Hover) => frame(c, at.inside(3), ink, radius - 3, 2),
            (false, Touch::Hover) => frame(c, at, look.edge, radius, 1),
            _ => {}
        }
        c.icon(icon, at.x + (w - size) / 2, at.y + (h - size) / 2, size, Some(ink));
        if able {
            self.focus(c, place, radius, track);
        }
    }
}

/// Где встать раскрытой плитке: `from` — клетка на панели или сама плитка на обоях.
pub fn beside(from: Option<Rect>, size: (i32, i32)) -> Rect {
    let (w, h) = SIZE;
    let (x, y) = match from {
        None => ((size.0 - w) / 2, (size.1 - h) / 2),
        Some(tile) if (tile.w, tile.h) == SIZE => (tile.x, tile.y),
        // Клетка стоит в панели с полями: 6 у нижней, 3 у верхней полосы. Между панелью и плиткой — ещё 6.
        Some(cell) if cell.y > size.1 / 2 => (cell.right() - w, cell.y - 6 - 6 - h),
        Some(cell) => (cell.right() - w, cell.bottom() + 3 + 6),
    };
    Rect::new(x.clamp(8, (size.0 - w - 8).max(8)), y.clamp(8, (size.1 - h - 8).max(8)), w, h)
}

// ---- Обложка ----

/// Лист с обложкой: где он и для чего сделан.
#[derive(Default)]
pub struct Sticker {
    number: Option<u32>,
    /// Лист плитки под ней, номер обложки, тема.
    made: (u32, u32, bool),
    at: (i32, i32),
}
impl Sticker {
    /// Экран поднят заново: прежнего листа уже нет.
    pub fn lost(&mut self) {
        self.number = None;
    }
    /// Привести лист в согласие с плиткой. `under` — номер её листа, этаж и угол плитки; `None` — плитки нет.
    pub fn follow(&mut self, screen: &Screen, look: &Look, playing: Option<&Playing>, under: Option<(u32, i32, (i32, i32))>) {
        let wanted = playing.filter(|playing| !playing.cover.is_empty()).zip(under);
        let made = wanted.map(|(playing, (sheet, ..))| (sheet, playing.number, look.light));
        let at = wanted.map(|(_, (.., corner))| (corner.0 + PAD, corner.1 + PAD));
        if self.number.is_some() && (made != Some(self.made) || at != Some(self.at)) {
            let _ = self.number.take().map(|number| screen.close(number));
        }
        let (Some((playing, (_, floor, _))), Some(made), Some(at), None) = (wanted, made, at, self.number) else { return };
        (self.made, self.at) = (made, at);
        self.number = stick(screen, look, playing, floor, at).inspect_err(|error| os::warn!("cannot show the cover of the song: {error}")).ok();
    }
}
/// Новый лист встаёт на своём этаже выше всех прежних, а значит — над плиткой.
fn stick(screen: &Screen, look: &Look, playing: &Playing, floor: i32, at: (i32, i32)) -> Result<u32> {
    let mut picture = Picture { width: COVER, height: COVER, pixels: playing.cover.clone(), clear: false, torn: false, source: (COVER, COVER) };
    picture.round(6, paint(look).rim);
    let number = screen.picture(floor, Rect::new(at.0, at.1, COVER, COVER), false)?;
    let shown = wall::upload(screen, number, &picture);
    if shown.is_err() {
        let _ = screen.close(number); // лист без картинки не нужен
    }
    shown.map(|()| number)
}
/// Точки обложки из просьбы программы: все сразу или ни одной.
pub fn pixels(request: &os::Request) -> Result<Vec<u8>> {
    const WHOLE: usize = (SHELL_COVER_SIDE * SHELL_COVER_SIDE * 2) as usize;
    match request.in_size() {
        0 => Ok(Vec::new()),
        WHOLE => {
            let mut pixels = vec![0; WHOLE];
            if request.fetch(0, &mut pixels)? == WHOLE { Ok(pixels) } else { Err(Error::BAD_VALUE) }
        }
        _ => Err(Error::BAD_VALUE),
    }
}
