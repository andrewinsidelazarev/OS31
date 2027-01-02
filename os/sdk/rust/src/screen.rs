//! Экран ОС: окна, листы, мышь и рисование — служба `screen` (`abi/screen.h`). В описании модуля нужно `needs screen 1.1`.
//!
//! Рисунок — список шагов ([`Steps`]): заливка, прямоугольник с круглыми углами, текст, контур, значок. Цвета берут из темы ([`Look`]):
//! тогда программа выглядит, как вся ОС, и меняется вместе с ней.
use crate::{Call, Event, Port, Result, Service, abi::*, icons::Icon};
use alloc::{collections::BTreeMap, format, string::String, vec::Vec};
use core::{
    cell::RefCell,
    ops::{Deref, DerefMut},
};

// ---- Место ----

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}
impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rect { x, y, w, h }
    }
    pub fn right(&self) -> i32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> i32 {
        self.y + self.h
    }
    pub fn has(&self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }
    pub fn touches(&self, other: &Rect) -> bool {
        self.x < other.right() && other.x < self.right() && self.y < other.bottom() && other.y < self.bottom()
    }
    /// Меньше на столько с каждой стороны.
    pub fn inside(&self, by: i32) -> Rect {
        Rect::new(self.x + by, self.y + by, self.w - 2 * by, self.h - 2 * by)
    }
    pub fn moved(&self, dx: i32, dy: i32) -> Rect {
        Rect::new(self.x + dx, self.y + dy, self.w, self.h)
    }
    /// Общая часть двух мест. Нет её — `None`.
    pub fn cut(&self, by: &Rect) -> Option<Rect> {
        let (x, y) = (self.x.max(by.x), self.y.max(by.y));
        let common = Rect::new(x, y, self.right().min(by.right()) - x, self.bottom().min(by.bottom()) - y);
        (common.w > 0 && common.h > 0).then_some(common)
    }
    /// Что останется от места, если закрыть `by`: полосы сверху и снизу во всю ширину, куски слева и справа. Пустых среди них нет.
    pub fn around(&self, by: &Rect) -> impl Iterator<Item = Rect> + use<> {
        let hole = self.cut(by).unwrap_or(Rect::new(self.x, self.y, 0, 0));
        [
            Rect::new(self.x, self.y, self.w, hole.y - self.y),
            Rect::new(self.x, hole.y, hole.x - self.x, hole.h),
            Rect::new(hole.right(), hole.y, self.right() - hole.right(), hole.h),
            Rect::new(self.x, hole.bottom(), self.w, self.bottom() - hole.bottom()),
        ]
        .into_iter()
        .filter(|piece| piece.w > 0 && piece.h > 0)
    }
}

// ---- Тема ----

/// Цвета 0xRRGGBB. Имена — из дизайна коммандера (`Commander/ui_design`).
pub struct Look {
    pub light: bool,
    /// Фон стола, панели и её заголовка.
    pub bg: u32,
    pub panel: u32,
    pub head: u32,
    /// Меню и «Пуск»; выделенное на них; поле ввода; место под указателем.
    pub pop: u32,
    pub lift: u32,
    pub field: u32,
    pub hover: u32,
    pub line: u32,
    pub edge: u32,
    /// Текст: главный, обычный, второстепенный, слабый.
    pub ink: u32,
    pub soft: u32,
    pub dim: u32,
    pub muted: u32,
    /// Выбранное и текст на нём.
    pub accent: u32,
    pub deep: u32,
    pub green: u32,
    pub yellow: u32,
    pub red: u32,
    pub blue: u32,
    pub shadow: u32,
}
pub static DARK: Look = Look {
    light: false,
    bg: 0x10121B,
    panel: 0x1A1E2B,
    head: 0x202536,
    pop: 0x272E42,
    lift: 0x394158,
    field: 0x151A29,
    hover: 0x30374B,
    line: 0x32394C,
    edge: 0x515B76,
    ink: 0xF3F5FF,
    soft: 0xC4CDE1,
    dim: 0xA2AEC6,
    muted: 0x78859F,
    accent: 0xB5ACFF,
    deep: 0x201B40,
    green: 0x61E4BC,
    yellow: 0xFFC769,
    red: 0xFF898B,
    blue: 0x80C4FF,
    shadow: 0x060712,
};
pub static LIGHT: Look = Look {
    light: true,
    bg: 0xE6EAF4,
    panel: 0xFFFFFF,
    head: 0xF6F7FC,
    pop: 0xFFFFFF,
    lift: 0xE4E6F4,
    field: 0xF4F6FB,
    hover: 0xE4E8F6,
    line: 0xD7DCE9,
    edge: 0xADB6CF,
    ink: 0x181E34,
    soft: 0x384863,
    dim: 0x54647C,
    muted: 0x6E7C96,
    accent: 0x5544C5,
    deep: 0xFFFFFF,
    green: 0x007964,
    yellow: 0xAC6007,
    red: 0xB73047,
    blue: 0x226ABE,
    shadow: 0x313A69,
};

// ---- Рисунок ----

/// Шрифты ОС. Число — высота букв.
pub const MONO: u32 = SCREEN_MONO;
pub const SMALL: u32 = SCREEN_SANS_SMALL;
pub const BODY: u32 = SCREEN_SANS_BODY;
pub const LABEL: u32 = SCREEN_SANS;
pub const TITLE: u32 = SCREEN_SANS_TITLE;

const SOLID: u32 = 0xFF00_0000;

/// Шаги рисования. Координаты — от угла окна или листа.
#[derive(Default, Clone, PartialEq, Eq)]
pub struct Steps(pub Vec<u8>);
impl Steps {
    pub fn new() -> Steps {
        Steps::default()
    }
    pub fn clear(&mut self) {
        self.0.clear();
    }
    fn short(&mut self, values: &[i32]) {
        for &value in values {
            self.0.extend_from_slice(&(value as i16).to_le_bytes());
        }
    }
    fn step(&mut self, kind: u32, size: usize, at: Rect) {
        self.short(&[size as i32, kind as i32, at.x, at.y, at.w.max(0), at.h.max(0)]);
    }
    fn color(&mut self, color: u32) {
        self.0.extend_from_slice(&color.to_le_bytes());
    }
    pub fn fill(&mut self, at: Rect, color: u32) {
        self.step(SCREEN_FILL, size_of::<screen_fill>(), at);
        self.color(color);
    }
    /// Прямоугольник с круглыми углами: `argb` — с непрозрачностью, `line` — толщина рамки, 0 — залит, `blur` — мягкий край.
    pub fn shape(&mut self, at: Rect, argb: u32, radius: i32, line: i32, blur: i32) {
        self.step(SCREEN_BOX, size_of::<screen_box>(), at);
        self.color(argb);
        self.short(&[radius, line, blur, 0]);
    }
    pub fn round(&mut self, at: Rect, color: u32, radius: i32) {
        self.shape(at, SOLID | color, radius, 0, 0);
    }
    pub fn border(&mut self, at: Rect, color: u32, radius: i32) {
        self.shape(at, SOLID | color, radius, 1, 0);
    }
    /// Текст. `y` — верх строки.
    pub fn text(&mut self, font: u32, x: i32, y: i32, text: &str, color: u32) {
        let bytes = text.len().min(1024);
        if bytes == 0 {
            return;
        }
        let padded = bytes.next_multiple_of(4);
        self.short(&[(size_of::<screen_text>() + padded) as i32, SCREEN_TEXT as i32, x, y, font as i32, bytes as i32]);
        self.color(color);
        self.0.extend_from_slice(&text.as_bytes()[..bytes]);
        self.0.resize(self.0.len() + padded - bytes, 0);
    }
    /// Значок в квадрате `size`. `tint` — свой цвет для тех частей, которые можно перекрасить.
    pub fn icon(&mut self, icon: Icon, x: i32, y: i32, size: i32, look: &Look, tint: Option<u32>) {
        for part in icon {
            let own = part.colors[usize::from(look.light)];
            let color = tint.filter(|_| part.tint).map_or(own, |color| SOLID | color);
            let bytes = size_of::<screen_path>() + (part.numbers.len() * 2).next_multiple_of(4);
            self.short(&[bytes as i32, SCREEN_PATH as i32, x, y, part.numbers.len() as i32, i32::from(part.holes)]);
            self.color(color);
            // Числа контура — в 1/64 клетки сетки 24×24, шагу нужны 1/16 точки. Номера ходов не масштабируются.
            let mut at = 0;
            while at < part.numbers.len() {
                let op = part.numbers[at];
                let count = match op as u32 {
                    SCREEN_BEZIER => 6,
                    SCREEN_CURVE => 4,
                    _ => 2,
                };
                self.short(&[i32::from(op)]);
                for &number in &part.numbers[at + 1..=at + count] {
                    self.short(&[(i32::from(number) * size + 48).div_euclid(96)]);
                }
                at += count + 1;
            }
            if part.numbers.len() % 2 == 1 {
                self.short(&[0]);
            }
        }
    }
    /// Дальше рисовать только внутри этого места; `None` — снова везде. Только для окон и листов с картинкой; на готовые точки не действует.
    pub fn clip(&mut self, to: Option<Rect>) {
        self.step(SCREEN_CLIP, size_of::<screen_clip>(), to.unwrap_or_default());
    }
    /// Готовые точки RGB565, строка за строкой, каждая дополнена до четырёх байтов. Только для окон и листов с картинкой.
    pub fn pixels(&mut self, at: Rect, pixels: &[u8]) {
        self.step(SCREEN_PIXELS, size_of::<screen_pixels>() + pixels.len(), at);
        self.0.extend_from_slice(pixels);
    }
    /// То же, но строки берутся по одной: каждая дополняется до четырёх байтов здесь.
    pub fn rows<'p>(&mut self, at: Rect, rows: impl Iterator<Item = &'p [u8]>) {
        let line = (at.w.max(0) as usize * 2).next_multiple_of(4);
        let size = size_of::<screen_pixels>() + line * at.h.max(0) as usize;
        self.0.reserve(size);
        let end = self.0.len() + size;
        self.step(SCREEN_PIXELS, size, at);
        for row in rows {
            self.0.extend_from_slice(row);
            self.0.resize(self.0.len().next_multiple_of(4), 0);
        }
        debug_assert_eq!(self.0.len(), end);
    }
    /// То же, но строки считаются на месте: `make` дописывает точки строки, `at.w` штук. Так большую картинку незачем держать в памяти целиком.
    pub fn make_rows(&mut self, at: Rect, mut make: impl FnMut(i32, &mut Vec<u8>)) {
        let line = (at.w.max(0) as usize * 2).next_multiple_of(4);
        let size = size_of::<screen_pixels>() + line * at.h.max(0) as usize;
        self.0.reserve(size);
        let end = self.0.len() + size;
        self.step(SCREEN_PIXELS, size, at);
        for row in 0..at.h {
            make(row, &mut self.0);
            self.0.resize(self.0.len().next_multiple_of(4), 0);
        }
        debug_assert_eq!(self.0.len(), end);
    }
    /// Сколько байтов займут точки такого места: см. `rows`.
    pub fn dots(at: Rect) -> usize {
        size_of::<screen_pixels>() + (at.w.max(0) as usize * 2).next_multiple_of(4) * at.h.max(0) as usize
    }
    pub fn size(&self) -> usize {
        self.0.len()
    }
    /// Готовые шаги другого рисунка.
    pub fn add(&mut self, other: &Steps) {
        self.0.extend_from_slice(&other.0);
    }
}

/// Рисунок, который уходит на экран частями, пока его рисуют. Точки фона во всё окно — это больше мегабайта, и копить их вместе
/// ради одного вызова незачем: на экран они всё равно попадают кусками. Память нужна только под один кусок.
pub struct Paper<'s> {
    screen: &'s Screen,
    window: u32,
    steps: Steps,
    done: Result,
}
impl<'s> Paper<'s> {
    pub fn new(screen: &'s Screen, window: u32) -> Paper<'s> {
        Paper { screen, window, steps: Steps::new(), done: Ok(()) }
    }
    /// Дальше пойдут `size` байтов рисунка, и появиться на экране они должны вместе. Экран показывает окно после каждого
    /// вызова: уйди фон в одном, а то, что на нём, — в другом, человек увидел бы между ними пустое место, и рисунок мигал бы.
    /// Поэтому накопленное отправляем раньше, если вместе с этой частью оно в один вызов не поместится.
    pub fn room(&mut self, size: usize) {
        if self.steps.0.len() + size > SCREEN_STEPS as usize {
            self.send();
        }
    }
    fn send(&mut self) {
        if self.done.is_ok() && !self.steps.0.is_empty() {
            self.done = self.screen.draw(self.window, &self.steps);
        }
        self.steps.clear();
    }
    /// Отправить остаток. Отказ — экран пропал.
    pub fn finish(mut self) -> Result {
        self.send();
        self.done
    }
    /// Отметить последний пакет изображения. Несколько пакетов и перерисовки панели не завышают FPS.
    pub fn finish_frame(self) -> Result {
        self.done?;
        if self.steps.0.is_empty() {
            return Ok(());
        }
        self.screen.service.call(Call::new(SCREEN_DRAW).args([self.window, 1, 0, 0]).send(&self.steps.0)).map(drop)
    }
}
impl Deref for Paper<'_> {
    type Target = Steps;
    fn deref(&self) -> &Steps {
        &self.steps
    }
}
impl DerefMut for Paper<'_> {
    fn deref_mut(&mut self) -> &mut Steps {
        &mut self.steps
    }
}

// ---- Служба ----

/// Что с экраном: см. `SCREEN_STATE`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct State {
    pub ready: bool,
    /// Tang нет или она не отвечает. Ни то ни другое — экран ещё поднимается.
    pub absent: bool,
    pub width: i32,
    pub height: i32,
    /// Который раз экран поднят: сменилось — прежних окон больше нет.
    pub raised: u32,
}
/// Окно из списка для оболочки.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Window {
    pub number: u32,
    pub front: bool,
    pub hidden: bool,
    /// Где на экране его внутренность, без рамки.
    pub at: (i32, i32),
    pub title: String,
    /// Имя значка, которое назвало само окно: `os::icons::named`. Пусто — не назвало.
    pub icon: String,
}

pub struct Screen {
    service: Service,
    /// Ширина уже встречавшихся слов: спрашивать о них каждый раз незачем.
    widths: RefCell<BTreeMap<(u32, String), i32>>,
}
fn two(x: i32, y: i32) -> u32 {
    (y as u32) << 16 | (x as u32 & 0xFFFF)
}
impl Screen {
    pub fn open() -> Result<Screen> {
        Ok(Screen { service: Service::open("screen")?, widths: RefCell::default() })
    }
    fn ask(&self, code: u32, args: [u32; 4]) -> Result<[u32; 4]> {
        self.service.call(Call::new(code).args(args)).map(|answer| answer.ret)
    }

    /// Скопировать строки внутри своего полноэкранного окна (screen 1.9).
    /// Если служба отказала, программа перерисовывает их сама.
    pub fn scroll(&self, number: u32, from: u32, to: u32, lines: u32) -> Result {
        self.ask(SCREEN_SCROLL, [number, from, to, lines]).map(drop)
    }
    /// Лента полноэкранного окна (screen 1.10). Без номера — начать, без кадров —
    /// подготовить строки, с кадрами — сместить начало развёртки в гашении.
    pub fn pan(&self, number: u32, strip: u32, y: u32, frames: u32, pixels: &[u16]) -> Result<u32> {
        // SAFETY: читаем только представление инициализированных RGB565 до возврата из call.
        let data = unsafe { core::slice::from_raw_parts(pixels.as_ptr().cast::<u8>(), core::mem::size_of_val(pixels)) };
        Ok(self.service.call(Call::new(SCREEN_PAN).args([number, strip, y, frames]).send(data))?.ret[0])
    }
    /// Экранные координаты неподвижного слоя. Пиксели предумножены на альфу.
    pub fn pin(&self, number: u32, strip: u32, area: Rect, pixels: &[u32]) -> Result {
        let args = [number, strip, two(area.x, area.y), two(area.w, area.h)];
        // SAFETY: весь срез инициализирован и живёт до конца синхронного вызова.
        let bytes = unsafe { core::slice::from_raw_parts(pixels.as_ptr().cast::<u8>(), core::mem::size_of_val(pixels)) };
        self.service.call(Call::new(SCREEN_PIN).args(args).send(bytes)).map(drop)
    }
    /// Кадр RGB565 без увеличения на стороне приложения. Вызов с None снимает видеоплоскость.
    pub fn video(&self, number: u32, frame: Option<(Rect, (i32, i32), &[u8])>) -> Result {
        let Some((at, (width, height), pixels)) = frame else {
            return self.ask(SCREEN_VIDEO, [number, 0, 0, 0]).map(drop);
        };
        let args = [number, two(at.x, at.y), two(at.w, at.h), two(width, height)];
        self.service.call(Call::new(SCREEN_VIDEO).args(args).send(pixels)).map(drop)
    }
    /// Снимает видеоплоскость окна и возвращает true, если экран принимает блоки 4×4.
    pub fn begin_video(&self, number: u32) -> Result<bool> {
        Ok(self.ask(SCREEN_VIDEO, [number, 0, 0, 0])?[0] == 1)
    }
    /// Кадр из jpeg.hw в блоках 4×4 (режим 4). Ширина кратна 4, rows — число видимых строк сверху.
    /// Из data берутся полные полосы по 4 строки. Экран обрежет последнюю полосу до видимой части.
    pub fn video_blocks(&self, number: u32, at: Rect, width: i32, rows: i32, data: &[u8]) -> Result {
        let n = (width as usize / 2).checked_mul((rows as usize).next_multiple_of(4)).ok_or(crate::Error::BAD_VALUE)?;
        let args = [number, two(at.x, at.y), two(at.w, at.h), two(width, rows) | 0x4000_0000];
        let frame = data.get(..n).ok_or(crate::Error::BAD_VALUE)?;
        self.service.call(Call::new(SCREEN_VIDEO).args(args).send(frame)).map(drop)
    }
    /// Полный кадр из jpeg.hw в плитках 16×8 (режим 3). Нижние строки могут быть закрыты панелью.
    pub fn video_tiles(&self, number: u32, at: Rect, width: i32, rows: i32, height: i32, data: &[u8]) -> Result {
        let size = two(width, rows) | 0x8000_0000 | ((height as u32 / 8) << 10);
        let args = [number, two(at.x, at.y), two(at.w, at.h), size];
        self.service.call(Call::new(SCREEN_VIDEO).args(args).send(data)).map(drop)
    }
    pub fn state(&self) -> Result<State> {
        self.told().map(|told| told.0)
    }
    /// И одна строка по-английски: что происходит сейчас или чем кончилось.
    pub fn told(&self) -> Result<(State, String)> {
        let mut line = [0; 96];
        let answer = self.service.call(Call::new(SCREEN_STATE).receive(&mut line))?;
        let ret = answer.ret;
        let state = State { ready: ret[0] == SCREEN_READY, absent: ret[0] == SCREEN_ABSENT, width: ret[1] as i32, height: ret[2] as i32, raised: ret[3] };
        Ok((state, String::from_utf8_lossy(&line[..answer.size]).into_owned()))
    }
    /// В порт придёт `SCREEN_CHANGED`, когда экран появится, пропадёт, станет другого размера или сменится тема.
    pub fn watch(&self, port: &Port) -> Result {
        self.service.watch(SCREEN_WATCH, &[], port)
    }
    /// Цвета темы. Сменится она — придёт `Input::Changed`.
    pub fn look(&self) -> &'static Look {
        if self.ask(SCREEN_LOOK, [0; 4]).is_ok_and(|ret| ret[0] == 1) { &LIGHT } else { &DARK }
    }
    /// Ширина знака (0 — у каждого своя) и высота строки.
    pub fn font(&self, font: u32) -> Result<(i32, i32)> {
        self.ask(SCREEN_FONT, [font, 0, 0, 0]).map(|ret| (ret[0] as i32, ret[1] as i32))
    }
    /// Высота строки шрифта.
    pub fn line(&self, font: u32) -> i32 {
        self.font(font).map_or(20, |size| size.1)
    }
    /// Ширина текста.
    pub fn width(&self, font: u32, text: &str) -> i32 {
        if text.is_empty() {
            return 0;
        }
        let mut known = self.widths.borrow_mut();
        let key = (font, String::from(text));
        if let Some(&width) = known.get(&key) {
            return width;
        }
        let Ok(answer) = self.service.call(Call::new(SCREEN_FONT).args([font, 0, 0, 0]).send(text.as_bytes())) else { return 0 };
        if known.len() > 600 {
            known.clear();
        }
        known.insert(key, answer.ret[2] as i32);
        answer.ret[2] as i32
    }
    /// Текст, который поместится в эту ширину: длинный кончается многоточием.
    pub fn fit(&self, font: u32, text: &str, width: i32) -> String {
        if self.width(font, text) <= width {
            return String::from(text);
        }
        let ends: Vec<usize> = text.char_indices().map(|(at, _)| at).collect();
        let (mut low, mut high) = (0, ends.len());
        while low + 1 < high {
            let middle = (low + high) / 2;
            if self.width(font, &(String::from(text[..ends[middle]].trim_end()) + "…")) <= width { low = middle } else { high = middle }
        }
        String::from(text[..ends.get(low).copied().unwrap_or(0)].trim_end()) + "…"
    }
    /// Имя файла, которое помещается в `width`: сокращаем середину — расширение и последние цифры важнее («…0042.xm»).
    pub fn fit_file(&self, font: u32, whole: &str, width: i32) -> String {
        if self.width(font, whole) <= width {
            return whole.into();
        }
        let Some((stem, tail)) = whole.rsplit_once('.').filter(|(stem, tail)| !stem.is_empty() && tail.chars().count() <= 8) else {
            return self.fit(font, whole, width);
        };
        let digits = stem.len() - stem.trim_end_matches(|sign: char| sign.is_ascii_digit()).len();
        self.fit_ends(font, stem, &[format!("{}.{tail}", &stem[stem.len() - digits..]), format!(".{tail}")], width)
            .unwrap_or_else(|| self.fit(font, whole, width))
    }
    /// Адрес сервера, который помещается в `width`. Чей он, говорит конец — «example.org», поэтому сокращаем то, что перед ним.
    pub fn fit_host(&self, font: u32, whole: &str, width: i32) -> String {
        if self.width(font, whole) <= width {
            return whole.into();
        }
        let owner = whole.rmatch_indices('.').nth(1).map(|(at, _)| at).filter(|at| *at > 0);
        owner.and_then(|at| self.fit_ends(font, &whole[..at], &[whole[at..].into()], width)).unwrap_or_else(|| self.fit(font, whole, width))
    }
    /// Начало с многоточием и первый из концов, рядом с которым от начала хоть что-то останется.
    fn fit_ends(&self, font: u32, start: &str, ends: &[String], width: i32) -> Option<String> {
        let fits = |end: &&String| width - self.width(font, end) >= self.width(font, "Wi…");
        ends.iter().find(fits).map(|end| self.fit(font, start, width - self.width(font, end)) + end)
    }

    // ---- Окна ----

    /// Перед заголовком можно назвать значок окна для панели задач: `"folder\tФайлы"`. Имена — в `os::icons::named`.
    pub fn window(&self, width: i32, height: i32, title: &str, port: &Port) -> Result<u32> {
        self.window_with(width, height, title, 0, port)
    }
    /// Окно со своими пунктами в меню правой кнопки: `SCREEN_MENUS`.
    pub fn window_with(&self, width: i32, height: i32, title: &str, how: u32, port: &Port) -> Result<u32> {
        let call = Call::new(SCREEN_OPEN).args([width as u32, height as u32, how, 0]).send(title.as_bytes()).events_to(port);
        self.service.call(call).map(|answer| answer.ret[0])
    }
    /// Окно на весь экран, без рамки.
    /// Программа на весь экран со своими пунктами в меню правой кнопки: `SCREEN_FULL` и `SCREEN_MENUS`.
    pub fn full_with_menus(&self, title: &str, port: &Port) -> Result<u32> {
        let call = Call::new(SCREEN_OPEN).args([0, 0, SCREEN_FULL | SCREEN_MENUS, 0]).send(title.as_bytes()).events_to(port);
        Ok(self.service.call(call)?.ret[0])
    }
    pub fn full(&self, title: &str, port: &Port) -> Result<u32> {
        let call = Call::new(SCREEN_OPEN).args([0, 0, SCREEN_FULL, 0]).send(title.as_bytes()).events_to(port);
        self.service.call(call).map(|answer| answer.ret[0])
    }
    /// Новый заголовок у своего окна: на рамке, на панели задач и по Alt + Tab. Значок не назван — остаётся прежний.
    pub fn title(&self, number: u32, title: &str) -> Result {
        self.service.call(Call::new(SCREEN_TITLE).args([number, 0, 0, 0]).send(title.as_bytes())).map(drop)
    }
    pub fn close(&self, number: u32) -> Result {
        self.ask(SCREEN_CLOSE, [number, 0, 0, 0]).map(drop)
    }
    /// Закрыть своё окно, чтобы тут же открыть вместо него другое — иного размера. Оно встанет на то же место среди остальных, а свёрнутое
    /// останется свёрнутым.
    pub fn close_to_reopen(&self, number: u32) -> Result {
        self.ask(SCREEN_CLOSE, [number, SCREEN_AGAIN, 0, 0]).map(drop)
    }
    /// Нарисовать в окне. Длинный рисунок уходит по частям, и каждая появляется целиком.
    pub fn draw(&self, number: u32, steps: &Steps) -> Result {
        let mut rest = steps.0.as_slice();
        while !rest.is_empty() {
            let mut end = 0;
            while end < rest.len() {
                let size = usize::from(u16::from_le_bytes([rest[end], rest[end + 1]]));
                if end + size > SCREEN_STEPS as usize {
                    break;
                }
                end += size;
            }
            self.service.call(Call::new(SCREEN_DRAW).args([number, 0, 0, 0]).send(&rest[..end]))?;
            rest = &rest[end..];
        }
        Ok(())
    }
    pub fn pointer(&self, number: u32, shape: u32) -> Result {
        self.ask(SCREEN_POINTER, [number, shape, 0, 0]).map(drop)
    }
    pub fn shown_frames(&self, number: u32) -> Result<u32> {
        Ok(self.service.call(Call::new(SCREEN_DRAW).args([number, 0, 0, 0]))?.ret[0])
    }
    pub fn raise(&self, number: u32) -> Result {
        self.ask(SCREEN_RAISE, [number, 0, 0, 0]).map(drop)
    }
    /// Оболочке: где сейчас указатель на экране. Рядом с ним она ставит подсказку у кнопки.
    pub fn aim(&self) -> Result<(i32, i32)> {
        let place = self.service.call(Call::new(SCREEN_AIM))?.ret[0];
        Ok((i32::from(place as i16), (place as i32) >> 16))
    }
    /// Место для окон: без панелей оболочки.
    pub fn room(&self) -> Result<Rect> {
        let ret = self.ask(SCREEN_ROOM, [0; 4])?;
        let half = |word: u32| (i32::from(word as i16), (word as i32) >> 16);
        let ((x, y), (w, h)) = (half(ret[0]), half(ret[1]));
        Ok(Rect { x, y, w, h })
    }

    // ---- Для оболочки ----

    pub fn shell(&self, port: &Port) -> Result {
        self.service.watch(SCREEN_SHELL, &[], port)
    }
    pub fn sheet(&self, floor: i32, at: Rect, port: &Port) -> Result<u32> {
        let call = Call::new(SCREEN_SHEET).args([floor as u32, two(at.x, at.y), two(at.w, at.h), 0]);
        self.service.call(call.events_to(port)).map(|answer| answer.ret[0])
    }
    /// Лист из шагов, сквозь который мышь проходит к тому, что под ним: тень, например.
    pub fn veil(&self, floor: i32, at: Rect) -> Result<u32> {
        self.ask(SCREEN_SHEET, [floor as u32, two(at.x, at.y), two(at.w, at.h), 0]).map(|ret| ret[0])
    }
    /// Лист с картинкой, мышь его не замечает. `spare` — не хватит памяти окну, и лист закроется сам: `SCREEN_SPARE`.
    pub fn picture(&self, floor: i32, at: Rect, spare: bool) -> Result<u32> {
        self.ask(SCREEN_SHEET, [floor as u32, two(at.x, at.y), two(at.w, at.h), if spare { SCREEN_SPARE } else { SCREEN_PICTURE }]).map(|ret| ret[0])
    }
    /// Передвинуть лист с картинкой. `BAD_VALUE` — его уже нет.
    pub fn place(&self, number: u32, x: i32, y: i32, floor: i32) -> Result {
        self.ask(SCREEN_PLACE, [number, two(x, y), 0, floor as u32]).map(drop)
    }
    pub fn show(&self, number: u32, at: Rect, steps: &Steps) -> Result {
        self.service.call(Call::new(SCREEN_SHOW).args([number, two(at.x, at.y), two(at.w, at.h), 0]).send(&steps.0)).map(drop)
    }
    /// Клавиши — этому листу; 0 — снова окнам. `light` — лист можно бросить: Alt + Tab уведёт к другой задаче, а листу придёт эта клавиша,
    /// чтобы он закрылся.
    pub fn keys(&self, number: u32, light: bool) -> Result {
        self.ask(SCREEN_KEYS, [number, light.into(), 0, 0]).map(drop)
    }
    /// Все окна снизу вверх.
    pub fn windows(&self) -> Vec<Window> {
        let mut found = Vec::new();
        let mut title = [0; SCREEN_TITLE_SIZE as usize];
        while let Ok(answer) = self.service.call(Call::new(SCREEN_LIST).args([found.len() as u32, 0, 0, 0]).receive(&mut title)) {
            let marks = answer.ret[1];
            let at = (i32::from(answer.ret[2] as i16), (answer.ret[2] as i32) >> 16);
            let named = String::from_utf8_lossy(&title[..answer.size]);
            let (icon, title) = named.split_once('\t').unwrap_or(("", &named));
            let (icon, title) = (icon.into(), title.into());
            found.push(Window { number: answer.ret[0], front: marks & SCREEN_FRONT != 0, hidden: marks & SCREEN_HIDDEN != 0, at, title, icon });
        }
        found
    }
    pub fn hide(&self, number: u32) -> Result {
        self.ask(SCREEN_HIDE, [number, 0, 0, 0]).map(drop)
    }
    pub fn shut(&self, number: u32) -> Result {
        self.ask(SCREEN_SHUT, [number, 0, 0, 0]).map(drop)
    }
    /// Сколько точек у краёв занято: слева, сверху, справа, снизу.
    pub fn edges(&self, edges: [i32; 4]) -> Result {
        self.ask(SCREEN_EDGES, edges.map(|edge| edge as u32)).map(drop)
    }
}

// ---- События ----

/// Мышь над окном или листом.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Mouse {
    pub number: u32,
    pub x: i32,
    pub y: i32,
    /// Кнопки, нажатые сейчас, и те, что сменились этим событием: 1 — левая, 2 — правая, 4 — средняя.
    pub down: u32,
    pub changed: u32,
    /// Это нажатие левой кнопки — второе из двойного щелчка.
    pub twice: bool,
    /// Колесо: щелчки и на сколько строк прокрутить. Больше нуля — от себя, то есть вверх.
    pub wheel: i32,
    pub lines: i32,
    pub time: u32,
}
impl Mouse {
    pub fn pressed(&self, button: u32) -> bool {
        self.changed & self.down & button != 0
    }
    pub fn released(&self, button: u32) -> bool {
        self.changed & !self.down & button != 0
    }
}
/// Клавиша. `code` — место на клавиатуре (`INPUT_KEY_...`), `sign` — буква с учётом языка и Shift.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Key {
    pub number: u32,
    pub code: u32,
    pub down: bool,
    /// Автоповтор: клавишу держат.
    pub again: bool,
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    /// Клавиша Windows.
    pub gui: bool,
    pub sign: Option<char>,
}
impl Key {
    /// Из чисел события: клавиша с признаками и знак. Так их присылают и `screen`, и `input`.
    pub fn of(number: u32, key: u32, sign: u32) -> Key {
        let has = |mark: u32| key & mark != 0;
        Key {
            number,
            code: key & INPUT_KEY_CODE,
            down: has(INPUT_PRESSED),
            again: has(INPUT_REPEATED),
            shift: has(INPUT_SHIFT),
            ctrl: has(INPUT_CTRL),
            alt: has(INPUT_ALT),
            gui: has(INPUT_GUI),
            sign: char::from_u32(sign).filter(|sign| *sign >= ' ' && *sign != '\u{7F}'),
        }
    }
    /// Помощница: сама по себе ничего не печатает и не приказывает. Это Shift, Ctrl, Alt, Windows, Caps Lock, Num Lock и Scroll Lock. Их
    /// нажимают ради следующей клавиши, поэтому набранное и выбранное они не сбрасывают.
    pub fn helper(&self) -> bool {
        matches!(self.code, INPUT_KEY_LEFT_CTRL..=INPUT_KEY_RIGHT_GUI | INPUT_KEY_CAPS | INPUT_KEY_NUM_LOCK | INPUT_KEY_SCROLL)
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Input {
    Mouse(Mouse),
    Left(u32),
    Key(Key),
    Focus(u32, bool),
    /// Окно убрали с экрана (`false`) или вернули.
    Shown(u32, bool),
    Close(u32),
    /// Окну со своими пунктами меню: человек его просит. Где в окне; `None` — клавишей. Ответить — `Shell::menu`.
    Items(u32, Option<(i32, i32)>),
    /// Оболочке: клавиша Windows; меню на пустом месте или над окном; окна переменились.
    Start,
    /// Меню: где на экране (по клавише — угол окна); окно или 0; спросили ли само окно о его пунктах; просили ли клавишей.
    Menu {
        at: (i32, i32),
        window: u32,
        asked: bool,
        by_key: bool,
    },
    Windows,
    /// Оболочке: указатель встал на кнопку рамки окна или ушёл с неё. Где указатель на экране; окно; какая кнопка
    /// (`SCREEN_HINT_CLOSE`), 0 — ушёл.
    Hint(i32, i32, u32, u32),
    /// Экран появился, пропал или стал другим.
    Changed,
    /// Язык ввода стал другим или клавиши достались нам: каким языком печатают, знает `typing`. Программе с полем ввода
    /// остаётся нарисовать окно заново.
    Language,
}

/// Язык ввода, о котором служба экрана сказала последним: метка и сколько языков выбрано.
static TYPING: crate::Mutex<([u8; INPUT_MARK_SIZE as usize], u32)> = crate::Mutex::new(([0; INPUT_MARK_SIZE as usize], 0));

/// Каким языком сейчас печатают: `RU`. `None` — язык один, и писать о нём нечего.
pub fn typing() -> Option<String> {
    let (mark, count) = *TYPING.lock();
    let mark = String::from_utf8_lossy(&mark).trim_end_matches('\0').to_uppercase();
    (count > 1 && !mark.is_empty()).then_some(mark)
}

impl Input {
    /// Событие службы `screen`.
    pub fn of(event: Event) -> Option<Input> {
        let [number, a, b, c] = event.arg;
        let half = |word: u32| (i32::from(word as i16), (word as i32) >> 16);
        Some(match event.code {
            SCREEN_CHANGED => Input::Changed,
            SCREEN_EV_MOUSE => {
                let (x, y) = half(a);
                let signed = |at: u32| i32::from((b >> at) as u8 as i8);
                let (twice, changed) = (b & SCREEN_DOUBLE != 0, b >> 8 & 0x7F);
                Input::Mouse(Mouse { number, x, y, down: b & 0xFF, changed, twice, wheel: signed(16), lines: signed(24), time: c })
            }
            SCREEN_EV_LEFT => Input::Left(number),
            SCREEN_EV_KEY => Input::Key(Key::of(number, a, b)),
            SCREEN_EV_FOCUS => Input::Focus(number, a != 0),
            SCREEN_EV_SHOWN => Input::Shown(number, a != 0),
            SCREEN_EV_CLOSE => Input::Close(number),
            SCREEN_EV_START => Input::Start,
            SCREEN_EV_MENU => Input::Menu { at: half(number), window: a, asked: b & 1 != 0, by_key: b & 2 != 0 },
            SCREEN_EV_ITEMS => Input::Items(number, (a != u32::MAX).then(|| half(a))),
            SCREEN_EV_WINDOWS => Input::Windows,
            SCREEN_EV_LANGUAGE => {
                let mut mark = [0; INPUT_MARK_SIZE as usize];
                mark[..4].copy_from_slice(&a.to_le_bytes());
                mark[4..].copy_from_slice(&b.to_le_bytes());
                *TYPING.lock() = (mark, c);
                Input::Language
            }
            SCREEN_EV_HINT => {
                let (x, y) = half(number);
                Input::Hint(x, y, a, b)
            }
            _ => return None,
        })
    }
}

// ---- Значки файлов ----

/// Значок по имени файла.
/// Сколько места значок этого размера занимает по ширине на самом деле: где он начинается и где кончается внутри своего квадрата. У узкой
/// паузы и широкого предупреждения поля разные, а отступ слева должен быть один.
pub fn reach_of(icon: Icon, size: i32) -> (i32, i32) {
    let (mut low, mut high) = (i32::MAX, 0);
    for part in icon {
        let mut at = 0;
        while at < part.numbers.len() {
            let count = match part.numbers[at] as u32 {
                SCREEN_BEZIER => 6,
                SCREEN_CURVE => 4,
                _ => 2,
            };
            for x in part.numbers[at + 1..=at + count].iter().step_by(2) {
                (low, high) = (low.min(i32::from(*x)), high.max(i32::from(*x)));
            }
            at += count + 1;
        }
    }
    // Контур — в 1/64 клетки сетки 24×24.
    const GRID: i32 = 24 * 64;
    (low.min(high) * size / GRID, (high * size + GRID - 1) / GRID)
}
pub fn icon_of(name: &str, folder: bool) -> Icon {
    use crate::icons::*;
    if folder {
        return &FOLDER;
    }
    let tail = name.rsplit_once('.').map_or("", |(_, tail)| tail).to_ascii_lowercase();
    match tail.as_str() {
        "spg" | "sna" | "z80" => &GAME,
        "tap" | "tzx" => &TAPE,
        "trd" | "scl" | "fdi" | "udi" | "td0" => &FLOPPY,
        "elf" | "bin" | "rom" => &CODE,
        "txt" | "ini" | "md" | "log" | "nfo" | "me" => &TEXT,
        "jpg" | "jpeg" | "png" | "webp" | "bmp" | "gif" | "svg" | "scr" => &PICTURE,
        "avi" | "mp4" | "mkv" | "mjpg" | "mjpeg" | "tgv" | "v31" | "mpg" => &MOVIE,
        // Расширения из всех `formats/*/format.txt`, где `kind sound`, и списки песен.
        "aac" | "adts" | "aif" | "aifc" | "aiff" | "as0" | "asc" | "ay" | "cop" | "dro" | "flac" | "fls" | "ftc" | "fxm" | "gtr" | "imf" | "it" | "kar"
        | "m3u" | "m3u8" | "m4a" | "m4b" | "m4r" | "mfm" | "mid" | "midi" | "mod" | "mp3" | "mtc" | "mwm" | "oga" | "ogg" | "pls" | "psc" | "psg" | "psid"
        | "psm" | "pt1" | "pt2" | "pt3" | "rcp" | "rmi" | "s3m" | "s98" | "saa" | "sid" | "sqt" | "st3" | "stc" | "stp" | "tfc" | "tfd" | "tfe" | "ts"
        | "vgm" | "vgz" | "vtx" | "wav" | "wave" | "wlf" | "xm" | "ym" => &MUSIC,
        "zip" | "rar" | "7z" | "gz" | "tgz" | "taz" | "lha" | "lzh" | "tar" => &ARCHIVE,
        "iso" | "img" => &DISC,
        code if code.starts_with('$') => &CODE,
        _ => &FILE,
    }
}
