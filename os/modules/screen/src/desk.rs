//! Стол ОС: память Tang, окна и листы по этажам, мышь и клавиши над ними. Команды ускорителя складывает в [`Desk::commands`], а
//! отправляет их тот, кто столом владеет. Договор — `abi/screen.h`.
//!
//! **Слои.** Всё, что лежит на столе, — слой: окно со своей картинкой в памяти Tang, лист с картинкой или лист, который помнится
//! рисунком. Они стоят в `layers` снизу вверх: сначала по этажу, на этаже — кто открыт или поднят позже. Окна — на нулевом. Помнить
//! слой можно только по номеру: место его в списке меняется.
//!
//! **Два кадра.** Рисуем всегда в тот, которого не видно, и показываем его целиком в кадровом гашении: ничего не мигает и не рвётся. Что
//! изменилось, устарело в обоих кадрах, поэтому у каждого свой список `stale`. Перерисовываются только эти места, и каждое — начиная с
//! самого верхнего слоя, который закрывает его полностью: то, что под ним, рисовать незачем.
//!
//! **Указатель** — отдельная плоскость ядра поверх кадра: чтобы его подвинуть, перерисовывать ничего не надо.
use crate::{
    commands::{ARGB8888, Commands, RGB565, two},
    fonts::FONTS,
    mice::Move,
    rect::{Rect, Stale},
    shapes,
    steps::{self, Drawing, FONT_WORDS, FONTS_AT},
};
use os::{
    Error, Result, Sender,
    abi::*,
    alloc::{string::String, vec::Vec},
    icons,
};

// ---- Память Tang: 8 МБ, слова по 32 бита ----

const FRAME: (i32, i32) = (1280, 720);
const FRAME_WORDS: u32 = (FRAME.0 * FRAME.1 / 2) as u32;
/// Указатели мыши лежат сразу за двумя кадрами, за ними — буквы, дальше — картинки окон.
pub const POINTERS_AT: u32 = 2 * FRAME_WORDS;
pub const POINTER_WORDS: u32 = (POINTER_SIDE * POINTER_SIDE) as u32;
const POINTER_SIDE: i32 = 48;
const PICTURES_AT: u32 = FONTS_AT + FONT_WORDS;
const TOTAL: u32 = 8 * 1024 * 1024 / 4;

// Номера поверхностей: 0 и 1 — кадры, 2 — буквы (steps.rs).
const TABLE: u32 = 3;
const POINTERS: u32 = 4;
const PICTURES: core::ops::RangeInclusive<u32> = 16..=63;

// ---- Вид: цвета дизайна коммандера (Commander/ui_design/export/cmd_theme.h) ----

struct Look {
    wall: u32,
    body: u32,
    shadow: u32,
    /// Заголовок, край и надпись у окна впереди и у остальных.
    bar: [u32; 2],
    edge: [u32; 2],
    ink: [u32; 2],
    /// Крестик под указателем: его место и он сам.
    hot: u32,
    hot_ink: u32,
}
static DARK: Look = Look {
    wall: 0x10121B,
    body: 0xFF1A1E2B,
    shadow: 0x90060712,
    bar: [0xFF272E42, 0xFF202536],
    edge: [0xFF515B76, 0xFF32394C],
    ink: [0xFFF3F5FF, 0xFFA2AEC6],
    hot: 0xFFFF898B,
    hot_ink: 0xFF221323,
};
static LIGHT: Look = Look {
    wall: 0xE6EAF4,
    body: 0xFFFFFFFF,
    shadow: 0x50313A69,
    bar: [0xFFE4E6F4, 0xFFF6F7FC],
    edge: [0xFFADB6CF, 0xFFD7DCE9],
    ink: [0xFF181E34, 0xFF54647C],
    hot: 0xFFB73047,
    hot_ink: 0xFFFFFFFF,
};
const BORDER: i32 = SCREEN_FRAME_WIDTH as i32 / 2;
const BAR: i32 = SCREEN_FRAME_HEIGHT as i32 - BORDER;
const RADIUS: i32 = 12;
const SHADOW: i32 = 40;
const SHADOW_DOWN: i32 = 8;
const CROSS: i32 = 24;
const TITLE_FONT: usize = SCREEN_SANS_BODY as usize;
/// Какой точкой указатель показывает, если он нарисован в квадрате ARROW × ARROW.
const TIPS: [(i32, i32); 3] = [(4, 2), (9, 2), (12, 12)];
const ARROW: i32 = 24;
/// Второй щелчок двойного — не дальше стольких точек от первого.
const NEAR: i32 = 6;

/// Указатель, какой выбрал человек.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Pointer {
    /// Цвет внутри и по краю.
    pub colors: [u32; 2],
    /// Во сколько раз больше обычного, в половинах: 2, 3, 4.
    pub scale: i32,
}
impl Pointer {
    pub const WHITE: [u32; 2] = [0xFFFFFFFF, 0xFF0A0C17];
    pub const BLACK: [u32; 2] = [0xFF0A0C17, 0xFFFFFFFF];
    pub const COLOR: [u32; 2] = [0xFFB5ACFF, 0xFF201B40];
    fn side(&self) -> i32 {
        ARROW * self.scale / 2
    }
}

// ---- Слои ----

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// `menus` — у окна свои пункты меню.
    Window {
        menus: bool,
    },
    /// Окно на весь экран, без рамки.
    Full,
    Sheet,
    /// Лист с картинкой; `spare` — уступит свою память окну.
    Picture {
        spare: bool,
    },
}
/// Картинка в памяти Tang.
struct Canvas {
    surface: u32,
    memory: u32,
    words: u32,
}
struct Layer {
    /// Растёт с каждым слоем: старым номером чужого не закрыть.
    number: u32,
    client: u32,
    kind: Kind,
    floor: i32,
    /// У окна — без рамки.
    at: Rect,
    port: Option<Sender>,
    canvas: Option<Canvas>,
    /// Рисунок листа; у окна — его рамка.
    drawing: Drawing,
    title: String,
    hidden: bool,
    /// Указатель на крестике.
    hot: bool,
    /// Каким быть указателю над слоем.
    pointer: usize,
    /// На каком языке в нём печатали.
    language: Option<u32>,
}
impl Layer {
    fn window(&self) -> bool {
        matches!(self.kind, Kind::Window { .. } | Kind::Full)
    }
    fn framed(&self) -> bool {
        matches!(self.kind, Kind::Window { .. })
    }
    /// Мышь его не замечает.
    fn deaf(&self) -> bool {
        !self.window() && self.port.is_none()
    }
    /// Окно вместе с рамкой.
    fn whole(&self) -> Rect {
        self.at.wider(BORDER, BAR, BORDER, BORDER)
    }
    /// Место вместе с рамкой и тенью.
    fn outside(&self) -> Rect {
        if self.framed() { self.whole().wider(SHADOW, SHADOW, SHADOW, SHADOW + SHADOW_DOWN) } else { self.at }
    }
    fn cross(&self) -> Rect {
        let whole = self.whole();
        Rect::sized(whole.x1 - 6 - CROSS, whole.y0 + 4, CROSS, CROSS)
    }
    fn post(&self, code: u32, a: u32, b: u32, c: u32) {
        if let Some(port) = &self.port {
            let _ = port.post(code, [self.number, a, b, c]);
        }
    }
    /// Рамка окна — заново. `ahead` — окно впереди.
    fn frame(&mut self, look: &Look, ahead: bool) {
        let (whole, cross, state) = (self.whole(), self.cross(), usize::from(!ahead));
        let edge = whole.wider(1, 1, 1, 1);
        let bar = Rect { y1: whole.y0 + BAR, ..whole };
        let mut drawing = Drawing::default();
        drawing.part(self.outside(), |to| {
            to.paint(look.shadow);
            to.round(&whole.moved(0, SHADOW_DOWN), [RADIUS; 4], 0, 2 * SHADOW - 12);
        });
        drawing.part(edge, |to| {
            to.paint(look.body);
            to.round(&whole, [RADIUS; 4], 0, 0);
        });
        drawing.part(bar, |to| {
            to.paint(look.bar[state]);
            to.round(&bar.wider(0, 0, 0, -2), [0, 0, RADIUS, RADIUS], 0, 0);
        });
        drawing.part(edge, |to| {
            to.paint(look.edge[state]);
            to.round(&whole, [RADIUS; 4], 1, 0);
        });
        // Заголовок — сколько поместится до крестика.
        let (font, left) = (&FONTS[TITLE_FONT], whole.x0 + 14);
        let top = whole.y0 + (BAR - 2 - font.line) / 2;
        let mut title = self.title.as_str();
        while !title.is_empty() && steps::width(font, title) > cross.x0 - 8 - left {
            title = title.char_indices().next_back().map_or("", |(last, _)| &title[..last]);
        }
        if !title.is_empty() {
            drawing.part(Rect::new(left - 2, top, cross.x0, top + font.line), |to| steps::text(to, TITLE_FONT, left, top, title, look.ink[state]));
        }
        drawing.part(cross, |to| {
            if self.hot {
                to.paint(look.hot);
                to.round(&cross, [7; 4], 0, 0);
            }
            let ink = if self.hot { look.hot_ink } else { look.ink[1] };
            steps::icon(to, icons::CLOSE, cross.x0 + 4, cross.y0 + 4, CROSS - 8, Some(ink));
        });
        self.drawing = drawing;
    }
}

/// Куда попал указатель.
#[derive(Clone, Copy, PartialEq)]
enum Zone {
    Nothing,
    Inside,
    Title,
    Cross,
}

pub struct Desk {
    /// Команды, которых в Tang ещё нет.
    pub commands: Commands,
    screen: Rect,
    /// Место для окон, без панелей оболочки.
    room: Rect,
    /// Сколько точек у краёв занято панелями: слева, сверху, справа, снизу. Переживают смену размера экрана: окна открываются раньше, чем
    /// оболочка успеет назвать новые.
    edges: [i32; 4],
    layers: Vec<Layer>,
    last: u32,
    light: bool,

    /// Что устарело в каждом из двух кадров.
    stale: [Stale; 2],
    /// Которого сейчас не видно.
    back: usize,
    changed: bool,

    /// Указатель: где он и каков. Пока мышь не двигали, его нет.
    x: i32,
    y: i32,
    shape: usize,
    seen: bool,
    moved: bool,
    buttons: u32,
    pointer: Pointer,
    /// Двойной щелчок: сколько на него мс; где, над чем и когда щёлкнули в прошлый раз.
    double: u32,
    click: Option<(u32, i32, i32, u32)>,
    /// У каждого окна свой язык. `wish` — на какой пора переключить: `Some(None)` — на первый по порядку.
    pub apart: bool,
    pub wish: Option<Option<u32>>,
    /// Картинка погашена: никого нет.
    asleep: bool,
    /// Слои по номерам: над чем указатель; над чем нажали кнопку; какое окно тащат; на чьём крестике нажали.
    over: Option<u32>,
    held: Option<u32>,
    dragged: Option<u32>,
    crossed: Option<u32>,
    /// За какое место тащат.
    grip: (i32, i32),
    /// Окно впереди; лист, который попросил клавиши себе.
    front: Option<u32>,
    typed: Option<u32>,

    /// Клавиша Windows нажата, и больше ничего.
    alone: bool,
    /// Слои сменились, указатель этого ещё не знает.
    restless: bool,
    /// Оболочка: номер связи и порт. `calling` — позвана, но клавиши себе ещё не попросила.
    shell: Option<(u32, Sender)>,
    calling: bool,
}

/// Номер окна или листа негодный.
const WRONG: Error = Error::BAD_VALUE;

impl Desk {
    pub const fn new() -> Desk {
        Desk {
            commands: Commands(Vec::new()),
            screen: Rect::new(0, 0, 0, 0),
            room: Rect::new(0, 0, 0, 0),
            edges: [0; 4],
            layers: Vec::new(),
            last: 0,
            light: false,
            stale: [Stale::new(), Stale::new()],
            back: 1,
            changed: false,
            x: 0,
            y: 0,
            shape: 0,
            seen: false,
            moved: false,
            buttons: 0,
            pointer: Pointer { colors: Pointer::WHITE, scale: 2 },
            double: 500,
            click: None,
            apart: false,
            wish: None,
            asleep: false,
            over: None,
            held: None,
            dragged: None,
            crossed: None,
            grip: (0, 0),
            front: None,
            typed: None,
            alone: false,
            restless: false,
            shell: None,
            calling: false,
        }
    }

    // ---- Начало ----

    /// Память Tang чиста, прежнего стола больше нет: шрифты и пустой стол. `percent` — рабочая область, 100, 95 или 90 % кадра:
    /// остальное ядро закрывает чёрными полями, и точка 0, 0 стола — её левый верхний угол.
    pub fn begin(&mut self, percent: u32) {
        let Desk { light, last, x, y, seen, shape, buttons, pointer, double, apart, edges, .. } = *self;
        *self = Desk { light, last, seen, shape, buttons, pointer, double, apart, edges, ..Desk::new() };
        let part = |whole: i32| whole * percent as i32 / 100;
        self.screen = Rect::new(0, 0, part(FRAME.0), part(FRAME.1));
        self.make_room();
        (self.x, self.y) = (x.min(self.screen.x1 - 1), y.min(self.screen.y1 - 1));

        let to = &mut self.commands;
        to.defaults();
        steps::load_fonts(to, TABLE);
        for i in 0..3 {
            to.surface(POINTERS + i, POINTERS_AT + i * POINTER_WORDS, ARGB8888, POINTER_SIDE as u32, (POINTER_SIDE, POINTER_SIDE));
        }
        for i in 0..2 {
            to.surface(i, i * FRAME_WORDS, RGB565, FRAME.0 as u32 / 2, (self.screen.x1, self.screen.y1));
        }
        self.draw_pointers();
        self.spoil(self.screen);
        self.paint();
    }
    /// Нарисовать указатели в памяти Tang.
    fn draw_pointers(&mut self) {
        let Pointer { colors: [inside, edge], .. } = self.pointer;
        for (i, shape) in (0..).zip([shapes::POINTER, shapes::HAND, shapes::BUSY]) {
            self.commands.target(POINTERS + i);
            self.commands.clear(&Rect::new(0, 0, POINTER_SIDE, POINTER_SIDE), 0);
            // Контуры нарисованы белым с тёмным краем: эти два цвета и меняем, остальное у часов — своё.
            let color = |usual| {
                if usual == Pointer::WHITE[0] {
                    inside
                } else if usual == Pointer::WHITE[1] {
                    edge
                } else {
                    usual
                }
            };
            steps::icon_with(&mut self.commands, shape, 0, 0, self.pointer.side(), color);
        }
        self.moved = true;
    }
    /// Человек выбрал другой указатель или другую скорость двойного щелчка. `ready` — в Tang ядро ОС: можно рисовать.
    pub fn habits(&mut self, pointer: Pointer, double: u32, ready: bool) {
        self.double = double;
        if self.pointer != pointer {
            self.pointer = pointer;
            if ready {
                self.draw_pointers();
            }
        }
    }
    /// Размер экрана.
    pub fn size(&self) -> (i32, i32) {
        (self.screen.x1, self.screen.y1)
    }
    fn look(&self) -> &'static Look {
        if self.light { &LIGHT } else { &DARK }
    }
    /// Тема: светлая или тёмная.
    pub fn light(&mut self, on: bool) {
        if self.light != on {
            self.light = on;
            (0..self.layers.len()).for_each(|i| self.frame(i));
            self.spoil(self.screen);
        }
    }

    // ---- Слои ----

    fn index(&self, number: u32) -> Option<usize> {
        self.layers.iter().position(|layer| layer.number == number)
    }
    fn layer(&self, number: Option<u32>) -> Option<&Layer> {
        self.layers.iter().find(|layer| Some(layer.number) == number)
    }
    /// Место в списке: слой этого клиента.
    fn his(&self, client: u32, number: u32) -> Result<usize> {
        self.index(number).filter(|&i| self.layers[i].client == client).ok_or(WRONG)
    }
    fn window(&self, number: u32) -> Result<usize> {
        self.index(number).filter(|&i| self.layers[i].window()).ok_or(WRONG)
    }
    fn windows(&self) -> impl DoubleEndedIterator<Item = &Layer> {
        self.layers.iter().filter(|layer| layer.window())
    }
    fn frame(&mut self, i: usize) {
        let (look, front) = (self.look(), self.front);
        let layer = &mut self.layers[i];
        if layer.framed() {
            layer.frame(look, front == Some(layer.number));
        }
    }

    /// Первое место в памяти, которое не задевает ни одной картинки; `over_spare` — кроме тех, что уступят.
    fn free_memory(&self, words: u32, over_spare: bool) -> Result<u32> {
        let mut at = PICTURES_AT;
        let busy = |layer: &&Layer| !(over_spare && layer.kind == Kind::Picture { spare: true });
        while let Some(canvas) = self.layers.iter().filter(busy).filter_map(|layer| layer.canvas.as_ref()).find(|canvas| canvas.touches(at, words)) {
            at = canvas.memory + canvas.words;
        }
        if at + words <= TOTAL { Ok(at) } else { Err(Error::NO_MEMORY) }
    }
    fn canvas(&mut self, at: &Rect, window: bool) -> Result<Canvas> {
        let stride = (at.width() as u32).next_multiple_of(16) / 2; // слов в строке, кратно восьми
        let words = stride * at.height() as u32;
        let memory = match self.free_memory(words, false) {
            // Места нет. Уступит ли его кто-нибудь? Закрываем только тех, кто и вправду мешает.
            Err(_) if window => {
                let memory = self.free_memory(words, true)?;
                let spare = |layer: &Layer| layer.canvas.as_ref().is_some_and(|canvas| canvas.touches(memory, words));
                while let Some(i) = self.layers.iter().position(spare) {
                    self.remove(i);
                }
                memory
            }
            other => other?,
        };
        let taken = |surface: &u32| self.layers.iter().any(|layer| layer.canvas.as_ref().is_some_and(|canvas| canvas.surface == *surface));
        let surface = PICTURES.into_iter().find(|surface| !taken(surface)).ok_or(Error::FULL)?;
        self.commands.surface(surface, memory, RGB565, stride, (at.width(), at.height()));
        self.commands.target(surface);
        self.commands.clear(&Rect::sized(0, 0, at.width(), at.height()), 0);
        Ok(Canvas { surface, memory, words })
    }
    fn make(&mut self, kind: Kind, client: u32, floor: i32, at: Rect, port: Option<Sender>, title: &str) -> Result<u32> {
        let window = matches!(kind, Kind::Window { .. } | Kind::Full);
        let same = self.layers.iter().filter(|layer| layer.window() == window).count();
        if same >= if window { SCREEN_WINDOWS } else { SCREEN_SHEETS } as usize {
            return Err(Error::FULL);
        }
        let canvas = if kind == Kind::Sheet { None } else { Some(self.canvas(&at, window)?) };
        self.last += 1;
        self.put(Layer {
            number: self.last,
            client,
            kind,
            floor,
            at,
            port,
            canvas,
            drawing: Drawing::default(),
            title: title.into(),
            hidden: false,
            hot: false,
            pointer: SCREEN_ARROW as usize,
            language: None,
        });
        Ok(self.last)
    }
    /// Поставить по этажу, выше остальных на нём.
    fn put(&mut self, layer: Layer) {
        let i = self.layers.partition_point(|other| other.floor <= layer.floor);
        self.layers.insert(i, layer);
        self.restless = true;
    }
    fn remove(&mut self, i: usize) {
        let layer = self.layers.remove(i);
        self.restless = true;
        if !layer.hidden {
            self.spoil(layer.outside());
        }
        for held in [&mut self.over, &mut self.held, &mut self.dragged, &mut self.crossed, &mut self.front, &mut self.typed] {
            held.take_if(|number| *number == layer.number);
        }
        if layer.window() {
            self.settle();
        }
    }

    // ---- Вызовы ----

    /// Открыть окно. Возвращает его номер.
    pub fn open(&mut self, client: u32, port: Option<Sender>, width: u32, height: u32, how: u32, title: &str) -> Result<u32> {
        if how & SCREEN_FULL != 0 {
            let number = self.make(Kind::Full, client, SCREEN_FLOOR_FULL as i32, self.screen, port, title)?;
            self.settle();
            self.spoil(self.screen);
            return Ok(number);
        }
        let (most_wide, most_high) = (self.screen.x1 - 2 * BORDER, self.screen.y1 - BAR - BORDER);
        if width == 0 || height == 0 || width > most_wide as u32 || height > most_high as u32 {
            return Err(WRONG);
        }
        // Посередине свободного места, каждое следующее — чуть правее и ниже: видно и прежние. Не помещается там — лишь бы на экране.
        let (wide, high, room) = (width as i32, height as i32, self.room);
        let step = 28 * self.windows().filter(|window| window.framed() && !window.hidden).count() as i32;
        let fit = |at: i32, least: i32, most: i32| at.min(most).max(least);
        let x = fit((room.x0 + room.x1 - wide) / 2 + step, BORDER, self.screen.x1 - BORDER - wide);
        let (top, bottom) = if high + BAR + BORDER <= room.height() { (room.y0, room.y1) } else { (0, self.screen.y1) };
        let y = fit((room.y0 + room.y1 - high + BAR - BORDER) / 2 + step, top + BAR, bottom - BORDER - high);
        let kind = Kind::Window { menus: how & SCREEN_MENUS != 0 };
        let number = self.make(kind, client, 0, Rect::sized(x, y, wide, high), port, title)?;
        self.lift(number);
        self.settle();
        self.spoil_layer(number);
        Ok(number)
    }
    pub fn sheet(&mut self, client: u32, port: Option<Sender>, floor: i32, at: Rect, how: u32) -> Result<u32> {
        if at.empty() || at.width() > 2040 || at.height() > 2040 {
            return Err(WRONG);
        }
        let spare = how & SCREEN_SPARE != 0;
        let kind = if spare || how & SCREEN_PICTURE != 0 { Kind::Picture { spare } } else { Kind::Sheet };
        let number = self.make(kind, client, floor, at, port, "")?;
        if kind != Kind::Sheet {
            self.spoil(at);
        }
        Ok(number)
    }
    pub fn close(&mut self, client: u32, number: u32) -> Result {
        let i = self.his(client, number)?;
        self.remove(i);
        Ok(())
    }
    /// Клиент ушёл.
    pub fn leave(&mut self, client: u32) {
        while let Some(i) = self.layers.iter().rposition(|layer| layer.client == client) {
            self.remove(i);
        }
        if self.shell.take_if(|shell| shell.0 == client).is_some() {
            (self.calling, self.edges, self.room) = (false, [0; 4], self.screen);
        }
    }
    pub fn shell(&mut self, client: u32, port: Option<Sender>) -> Result {
        let port = port.ok_or(WRONG)?;
        if self.shell.as_ref().is_some_and(|shell| shell.0 != client) {
            return Err(Error::BUSY);
        }
        self.shell = Some((client, port));
        Ok(())
    }
    pub fn draw(&mut self, client: u32, number: u32, steps: &[u8]) -> Result {
        let i = self.his(client, number)?;
        let layer = &self.layers[i];
        let (at, hidden) = (layer.at, layer.hidden);
        let inside = Rect::sized(0, 0, at.width(), at.height());
        let surface = layer.canvas.as_ref().ok_or(WRONG)?.surface;
        let steps = steps::read(steps, Some((at.width(), at.height())))?;
        self.commands.target(surface);
        let mut changed = Stale::new();
        for step in &steps {
            changed.add(step.draw(&mut self.commands, 0, 0).cut(&inside));
        }
        if !hidden {
            changed.take().iter().for_each(|part| self.spoil(part.moved(at.x0, at.y0)));
        }
        Ok(())
    }
    /// Новый рисунок листа. На экране меняется только то, чем он отличается от прежнего.
    pub fn show(&mut self, client: u32, number: u32, at: Rect, steps: &[u8]) -> Result {
        let i = self.his(client, number)?;
        if self.layers[i].kind != Kind::Sheet || at.empty() {
            return Err(WRONG);
        }
        let fresh = Drawing::build(&steps::read(steps, None)?, at.x0, at.y0)?;
        let layer = &mut self.layers[i];
        let was = core::mem::replace(&mut layer.at, at);
        let old = core::mem::replace(&mut layer.drawing, fresh);
        if was == at {
            old.differs(&self.layers[i].drawing).iter().for_each(|part| self.spoil(part.cut(&at)));
        } else {
            let fresh: Vec<Rect> = self.layers[i].drawing.places().collect();
            old.places().for_each(|part| self.spoil(part.cut(&was)));
            fresh.iter().for_each(|part| self.spoil(part.cut(&at)));
        }
        Ok(())
    }
    pub fn place(&mut self, client: u32, number: u32, (x, y): (i32, i32), floor: i32) -> Result {
        let i = self.his(client, number)?;
        let layer = &self.layers[i];
        let stays = (x, y) == (layer.at.x0, layer.at.y0);
        // Рисунок привязан к месту: лист с ним двигает SCREEN_SHOW.
        if layer.window() || layer.kind == Kind::Sheet && !stays {
            return Err(WRONG);
        }
        if !stays || floor != layer.floor {
            let (was, now) = (layer.at, Rect::sized(x, y, layer.at.width(), layer.at.height()));
            self.layers[i].at = now;
            if floor != self.layers[i].floor {
                let layer = Layer { floor, ..self.layers.remove(i) };
                self.put(layer);
            }
            self.spoil(was);
            self.spoil(now);
        }
        Ok(())
    }
    pub fn pointer(&mut self, client: u32, number: u32, shape: u32) -> Result {
        let i = self.his(client, number)?;
        if shape > SCREEN_BUSY {
            return Err(WRONG);
        }
        self.layers[i].pointer = shape as usize;
        self.aim(0);
        Ok(())
    }
    /// Клавиши — этому листу, пока он открыт; 0 — снова окнам.
    pub fn keys(&mut self, client: u32, number: u32) -> Result {
        self.calling = false;
        if number != 0 {
            self.typed = Some(self.layers[self.his(client, number)?].number);
        } else if self.layer(self.typed).is_some_and(|layer| layer.client == client) {
            self.typed = None;
        }
        Ok(())
    }
    pub fn room(&self) -> Rect {
        self.room
    }
    /// Сколько точек у краёв занято панелями: слева, сверху, справа, снизу. Ответ: стало ли места для окон больше или меньше.
    pub fn edges(&mut self, by: [u32; 4]) -> Result<bool> {
        let [left, top, right, bottom] = by.map(|v| v.min(1000) as i32);
        if left + right > 400 || top + bottom > 300 {
            return Err(WRONG);
        }
        let was = self.room;
        self.edges = [left, top, right, bottom];
        self.make_room();
        Ok(self.room != was)
    }
    fn make_room(&mut self) {
        let [left, top, right, bottom] = self.edges;
        self.room = self.screen.wider(-left, -top, -right, -bottom);
    }

    // ---- Окна ----

    /// Окно — выше остальных. Есть приложение на весь экран — поверх него.
    fn lift(&mut self, number: u32) {
        let Some(i) = self.index(number) else { return };
        let mut layer = self.layers.remove(i);
        let full = layer.kind == Kind::Full || self.full();
        layer.floor = if full { SCREEN_FLOOR_FULL as i32 } else { 0 };
        self.put(layer);
    }
    /// Видно ли приложение на весь экран.
    fn full(&self) -> bool {
        self.layers.iter().any(|layer| layer.kind == Kind::Full && !layer.hidden)
    }
    /// Окна переменились: кто впереди, рамки, событие оболочке.
    fn settle(&mut self) {
        if !self.full() && self.windows().any(|window| window.framed() && window.floor != 0) {
            // Приложения на весь экран больше не видно — окна, которые поднялись над ним, возвращаются на свой этаж, в прежнем порядке.
            for i in 0..self.layers.len() {
                let layer = &mut self.layers[i];
                if layer.framed() && layer.floor != 0 {
                    layer.floor = 0;
                    if !layer.hidden {
                        let place = layer.outside();
                        self.spoil(place);
                    }
                }
            }
            self.layers.sort_by_key(|layer| layer.floor);
            self.restless = true;
        }
        let ahead = self.windows().rfind(|window| !window.hidden).map(|window| window.number);
        let was = core::mem::replace(&mut self.front, ahead);
        if self.apart && was != ahead && ahead.is_some() {
            self.wish = Some(self.layer(ahead).and_then(|window| window.language));
        }
        for (number, focus) in [(was.filter(|_| was != ahead), 0), (ahead, 1)] {
            let Some(i) = number.and_then(|number| self.index(number)) else { continue };
            self.frame(i);
            if was != ahead {
                if !self.layers[i].hidden {
                    self.spoil(self.layers[i].outside());
                }
                self.layers[i].post(SCREEN_EV_FOCUS, focus, 0, 0);
            }
        }
        self.tell_shell(SCREEN_EV_WINDOWS, [0; 3]);
    }
    /// Окно наверх, и клавиши — ему. `any` — можно и чужое.
    pub fn raise(&mut self, client: u32, any: bool, number: u32) -> Result {
        let i = self.window(number)?;
        if !any && self.layers[i].client != client {
            return Err(WRONG);
        }
        if self.front != Some(number) {
            self.layers[i].hidden = false;
            self.lift(number);
            self.spoil_layer(number);
            self.settle();
        }
        Ok(())
    }
    pub fn hide(&mut self, number: u32) -> Result {
        let i = self.window(number)?;
        if !self.layers[i].hidden {
            self.spoil_layer(number);
            self.layers[i].hidden = true;
            self.settle();
        }
        Ok(())
    }
    /// Попросить окно закрыться.
    pub fn shut(&mut self, number: u32) -> Result {
        let i = self.window(number)?;
        if self.layers[i].port.is_some() {
            self.layers[i].post(SCREEN_EV_CLOSE, 0, 0, 0); // решает хозяин: может быть, есть что сохранить
        } else {
            self.remove(i); // событий он не слушает: закрываем сами
        }
        Ok(())
    }
    /// Окно под этим номером по счёту, снизу вверх: его номер, признаки, заголовок.
    pub fn list(&self, index: u32) -> Result<(u32, u32, &str)> {
        let window = self.windows().nth(index as usize).ok_or(Error::NOT_FOUND)?;
        let front = if self.front == Some(window.number) { SCREEN_FRONT } else { 0 };
        Ok((window.number, front | if window.hidden { SCREEN_HIDDEN } else { 0 }, &window.title))
    }

    // ---- События ----

    fn tell_shell(&mut self, code: u32, [a, b, c]: [u32; 3]) {
        if let Some((_, port)) = &self.shell {
            self.calling |= code != SCREEN_EV_WINDOWS; // «Пуск» или меню
            let _ = port.post(code, [a, b, c, 0]);
        }
    }
    /// Меню просят над окном: `place` — где на экране, `spot` — где в самом окне, `inside` — внутри рамки.
    fn ask_menu(&mut self, number: u32, place: u32, spot: u32, inside: bool, time: u32) {
        let asked = inside && self.layer(Some(number)).is_some_and(|layer| layer.kind == Kind::Window { menus: true });
        self.tell_shell(SCREEN_EV_MENU, [place, number, u32::from(asked)]);
        if let (true, Some(layer)) = (asked, self.layer(Some(number))) {
            layer.post(SCREEN_EV_ITEMS, spot, time, 0);
        }
    }
    /// Кто под указателем и какое место слоя.
    fn hit(&self) -> (Option<&Layer>, Zone) {
        let (x, y) = (self.x, self.y);
        for layer in self.layers.iter().rev().filter(|layer| !layer.hidden && !layer.deaf()) {
            if layer.at.has(x, y) {
                return (Some(layer), Zone::Inside);
            }
            if layer.framed() && layer.whole().has(x, y) {
                return (Some(layer), if layer.cross().has(x, y) { Zone::Cross } else { Zone::Title }); // рамка по бокам и снизу — тоже ручка
            }
        }
        (None, Zone::Nothing)
    }
    /// Кто теперь под указателем и как указатель выглядит.
    fn aim(&mut self, time: u32) {
        let (under, zone) = match self.held {
            Some(held) => (Some(held), Zone::Inside),
            None => {
                let (layer, zone) = self.hit();
                (layer.map(|layer| layer.number), zone)
            }
        };
        for i in 0..self.layers.len() {
            let layer = &mut self.layers[i];
            let number = Some(layer.number);
            let hot = number == under && zone == Zone::Cross && (self.crossed.is_none() || self.crossed == number);
            if layer.framed() && layer.hot != hot {
                layer.hot = hot;
                let cross = layer.cross();
                self.frame(i);
                self.spoil(cross);
            }
        }
        let inside = under.filter(|_| zone == Zone::Inside);
        if self.over != inside
            && let Some(left) = self.layer(self.over)
        {
            left.post(SCREEN_EV_LEFT, 0, 0, time);
        }
        self.over = inside;
        let shape = match self.layer(inside) {
            _ if self.dragged.is_some() => SCREEN_ARROW as usize,
            Some(layer) => layer.pointer,
            None if zone == Zone::Cross => SCREEN_HAND as usize,
            None => SCREEN_ARROW as usize,
        };
        self.moved |= shape != self.shape;
        self.shape = shape;
    }

    /// Язык сменили: окно впереди его запомнит.
    pub fn language(&mut self, language: u32) {
        if let Some(i) = self.front.and_then(|number| self.index(number)) {
            self.layers[i].language = Some(language);
        }
    }

    // ---- Погасить, пока никого нет ----

    /// Погасить картинку. Идёт приложение на весь экран — нельзя: может быть, это кино.
    pub fn sleep(&mut self) {
        if !self.asleep && !self.full() {
            self.asleep = true;
            self.commands.no_pointer();
            self.spoil(self.screen);
        }
    }
    /// Кто-то пришёл. `true` — картинка была погашена.
    pub fn wake(&mut self) -> bool {
        let was = core::mem::take(&mut self.asleep);
        if was {
            self.spoil(self.screen);
            self.moved = true;
        }
        was
    }

    /// Мышь: сдвиг уже в точках экрана. Кнопки — все, что нажаты сейчас, на всех мышах вместе.
    pub fn mouse(&mut self, Move { by: (dx, dy), wheel, lines, buttons }: Move, time: u32) {
        let (width, height) = self.size();
        if width == 0 {
            return;
        }
        if !self.seen {
            (self.seen, self.moved) = (true, true);
            (self.x, self.y) = (width / 2, height / 2);
        }
        let was = (self.x, self.y);
        (self.x, self.y) = ((self.x + dx).clamp(0, width - 1), (self.y + dy).clamp(0, height - 1));
        let moved = was != (self.x, self.y);
        self.moved |= moved;
        let (left, right) = (1, 2);
        let changed = (buttons ^ self.buttons) & 0x7F;
        let pressed = changed & buttons;
        self.buttons = buttons;
        if let Some(number) = self.dragged {
            self.drag(number);
            if buttons & left == 0 {
                self.dragged = None;
            }
            self.aim(time);
            return;
        }

        let (under, zone) = match self.held {
            Some(held) => (Some(held), Zone::Inside),
            None => {
                let (layer, zone) = self.hit();
                (layer.map(|layer| layer.number), zone)
            }
        };
        let place = two(self.x, self.y);
        let (at, framed) = self.layer(under).map_or_default(|layer| (layer.at, layer.framed()));
        let grip = (self.x - at.x0, self.y - at.y0);
        let spot = two(grip.0, grip.1);
        let mut double = 0;
        if pressed & left != 0 {
            let again = |(number, x, y, at): (u32, i32, i32, u32)| {
                Some(number) == under && (x - self.x).abs().max((y - self.y).abs()) <= NEAR && time.wrapping_sub(at) <= self.double
            };
            // Третий щелчок подряд — снова первый.
            let twice = self.click.take().is_some_and(again);
            double = if twice { SCREEN_DOUBLE } else { 0 };
            self.click = under.filter(|_| !twice).map(|number| (number, self.x, self.y, time));
        }
        if pressed != 0 && self.held.is_none() {
            if let Some(number) = under {
                let _ = self.raise(0, true, number); // лист не поднимается: его место назначила оболочка
                if framed && pressed & right != 0 {
                    self.ask_menu(number, place, spot, zone == Zone::Inside, time);
                } else if zone == Zone::Inside {
                    self.held = under;
                } else if pressed & left != 0 && zone == Zone::Cross {
                    self.crossed = under;
                } else if pressed & left != 0 {
                    (self.dragged, self.grip) = (under, grip);
                }
            } else if pressed & right != 0 {
                self.tell_shell(SCREEN_EV_MENU, [place, 0, 0]);
            }
        }
        self.aim(time);
        if zone == Zone::Inside
            && (moved || changed != 0 || wheel != 0)
            && !(framed && changed & right != 0)
            && let Some(layer) = self.layer(under)
        {
            let turned = (wheel as u32 & 0xFF) << 16 | (lines as u32) << 24;
            layer.post(SCREEN_EV_MOUSE, spot, buttons & 0xFF | changed << 8 | double | turned, time);
        }
        if buttons & 0xFF == 0 {
            if self.held.take().is_some() {
                self.aim(time);
            }
            if let Some(number) = self.crossed.take() {
                self.aim(time);
                if self.layer(Some(number)).is_some_and(|layer| layer.hot) {
                    let _ = self.shut(number);
                }
            }
        }
    }
    fn drag(&mut self, number: u32) {
        let Some(i) = self.index(number) else { return };
        let (at, (width, height)) = (self.layers[i].at, self.size());
        // За край можно увести почти всё окно, но не заголовок: за него его вернут.
        let x = (self.x - self.grip.0).max(80 - at.width()).min(width - 80);
        let y = (self.y - self.grip.1).max(self.room.y0 + BAR).min(height - 8);
        if (x, y) != (at.x0, at.y0) {
            self.spoil_layer(number);
            self.layers[i].at = Rect::sized(x, y, at.width(), at.height());
            self.frame(i);
            self.spoil_layer(number);
        }
    }

    pub fn key(&mut self, key: u32, sign: u32, time: u32) {
        let (code, down) = (key & INPUT_KEY_CODE, key & INPUT_PRESSED != 0);
        let (fresh, alt) = (down && key & INPUT_REPEATED == 0, key & INPUT_ALT != 0);
        // Клавиша Windows сама по себе — «Пуск»; вместе с другой — сочетание. Поэтому решаем, когда её отпустили.
        if matches!(code, INPUT_KEY_LEFT_GUI | INPUT_KEY_RIGHT_GUI) {
            self.alone |= fresh;
            if !down && core::mem::take(&mut self.alone) {
                self.tell_shell(SCREEN_EV_START, [0; 3]);
            }
            return;
        }
        self.alone &= !down;
        const F4: u32 = INPUT_KEY_F1 + 3;
        match code {
            INPUT_KEY_ESC if key & INPUT_CTRL != 0 => {
                if fresh {
                    self.tell_shell(SCREEN_EV_START, [0; 3]);
                }
            }
            F4 if alt && self.typed.is_none() => {
                if let (true, Some(front)) = (fresh, self.front) {
                    let _ = self.shut(front);
                }
            }
            INPUT_KEY_TAB if alt && self.typed.is_none() => {
                // Нижнее окно — наверх.
                let lowest = self.windows().next().map(|window| window.number);
                if let (true, Some(lowest)) = (down, lowest) {
                    let _ = self.raise(0, true, lowest);
                }
            }
            INPUT_KEY_MENU if self.typed.is_none() => {
                let front = self.layer(self.front).map(|layer| (layer.number, layer.framed(), two(layer.at.x0, layer.at.y0)));
                match front {
                    _ if !fresh => {}
                    Some((number, true, corner)) => self.ask_menu(number, corner, u32::MAX, true, time),
                    other => self.tell_shell(SCREEN_EV_MENU, [two(self.screen.x1 / 2, self.screen.y1 / 2), other.map_or(0, |front| front.0), 0]),
                }
            }
            _ => match &self.shell {
                // Оболочку уже позвали, но её лист ещё не готов: напечатанное ей и достанется.
                Some((_, port)) if self.calling && self.typed.is_none() => drop(port.post(SCREEN_EV_KEY, [0, key, sign, time])),
                _ => {
                    if let Some(layer) = self.layer(self.typed.or(self.front)) {
                        layer.post(SCREEN_EV_KEY, key, sign, time);
                    }
                }
            },
        }
    }

    // ---- Экран ----

    /// Это место устарело.
    fn spoil(&mut self, part: Rect) {
        let part = part.cut(&self.screen);
        if !part.empty() {
            self.stale.iter_mut().for_each(|stale| stale.add(part));
            self.changed = true;
        }
    }
    fn spoil_layer(&mut self, number: u32) {
        if let Some(i) = self.index(number) {
            self.spoil(self.layers[i].outside());
        }
    }
    fn show_pointer(&mut self) {
        let (side, tip) = (self.pointer.side(), TIPS[self.shape]);
        let (left, top) = (self.x - tip.0 * side / ARROW, self.y - tip.1 * side / ARROW);
        let seen = Rect::sized(left, top, side, side).cut(&self.screen);
        let start = POINTERS_AT + self.shape as u32 * POINTER_WORDS + ((seen.y0 - top) * POINTER_SIDE + seen.x0 - left) as u32;
        self.commands.pointer(&seen, start, POINTER_SIDE as u32);
    }
    /// Привести монитор в согласие со столом. `true` — команды есть: следующий раз — когда ускоритель их исполнит.
    pub fn paint(&mut self) -> bool {
        if core::mem::take(&mut self.restless) && self.seen {
            self.aim(0); // под стоящим указателем теперь может быть другое
        }
        let (changed, moved) = (core::mem::take(&mut self.changed), core::mem::take(&mut self.moved));
        if changed {
            self.commands.target(self.back as u32);
            let (layers, wall) = if self.asleep { (&[][..], 0) } else { (&self.layers[..], self.look().wall) };
            for part in self.stale[self.back].take() {
                compose(&mut self.commands, layers, &part, layers.len(), wall);
            }
            self.commands.flip(self.back as u32); // ускоритель ждёт гашения: дальше он уже рисует в тот кадр, который погас
            self.back ^= 1;
        }
        if moved && self.seen && !self.asleep {
            self.show_pointer();
        }
        changed || moved
    }
}

impl Canvas {
    fn touches(&self, at: u32, words: u32) -> bool {
        at < self.memory + self.words && self.memory < at + words
    }
}

/// Кусок невидимого кадра — заново. Место делится: где его закрывает картинка окна — рисуем с неё, остальное до четырёх полос вокруг —
/// тем же порядком от слоя ниже. `below` — сколько нижних слоёв ещё не рассмотрено.
fn compose(to: &mut Commands, layers: &[Layer], part: &Rect, below: usize, wall: u32) {
    if part.empty() {
        return;
    }
    let solid = |layer: &Layer| !layer.hidden && layer.canvas.is_some() && !layer.at.cut(part).empty();
    let Some(i) = layers[..below].iter().rposition(solid) else {
        to.clip(part);
        to.fill(part, wall);
        return draw(to, layers, part, 0, false);
    };
    let here = layers[i].at.cut(part);
    to.clip(&here);
    draw(to, layers, &here, i, true);
    let row = Rect { y0: here.y0, y1: here.y1, ..*part };
    for rest in [Rect { y1: here.y0, ..*part }, Rect { y0: here.y1, ..*part }, Rect { x1: here.x0, ..row }, Rect { x0: here.x1, ..row }] {
        compose(to, layers, &rest, i, wall);
    }
}
/// Слои от `from` вверх. `covered` — нижний из них закрывает всё место целиком.
fn draw(to: &mut Commands, layers: &[Layer], part: &Rect, from: usize, covered: bool) {
    for (i, layer) in layers.iter().enumerate().skip(from) {
        if layer.hidden || layer.outside().cut(part).empty() {
            continue;
        }
        if !(covered && i == from) {
            layer.drawing.draw(to, &if layer.kind == Kind::Sheet { part.cut(&layer.at) } else { *part });
        }
        if let (Some(canvas), false) = (&layer.canvas, layer.at.cut(part).empty()) {
            to.copy(canvas.surface, &layer.at);
        }
    }
}
