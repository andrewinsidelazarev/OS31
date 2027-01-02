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
//!
//! **Окно, которое тащат,** — тоже плоскость. Монитор берёт его картинку прямо из памяти Tang, и на каждый сдвиг ускорителю остаётся
//! нарисовать одну рамку с тенью и полоску, которую окно открыло. Чем больше окно, тем больше экономия, и движение успевает за каждым
//! кадром монитора. Что под плоскостью, в кадре не рисуется и числится устаревшим; отпустили окно — оно рисуется там, где стоит, и тем же
//! кадром плоскость гаснет.
use core::cell::RefCell;

use crate::{
    commands::{ARGB8888, Commands, RGB565, two},
    fonts::FONTS,
    mailbox::Mailbox,
    mice::Move,
    record::Record,
    rect::{Rect, Stale},
    shapes,
    steps::{self, Drawing, FONT_WORDS, FONTS_AT, Step},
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
// Два временных описания тех же слов, где обычно лежат кадры 0 и 1.
const STRIP: u32 = 7;
const VIEW: u32 = 8;
const PIN: u32 = 9;
const VIDEO: u32 = 10;
const NOTICE: u32 = 11;
const VIDEO_SEED: u32 = 12;
const PIN_AT: u32 = 1408 * 640;
const PICTURES: core::ops::RangeInclusive<u32> = 16..=63;

#[derive(Clone, Copy)]
struct Strip {
    window: u32,
    // Только непрерывный интервал [lo,hi) принадлежит этому окну.
    // За ним могут оставаться точки от другого приложения.
    lo: i32,
    hi: i32,
    y: i32,
    // У окна с неподвижной шапкой в ленте только документ, а в холсте
    // всегда остаются исходные строки по краям этой области.
    band: Option<Rect>,
    // Непересекающиеся окна одной ленты. Остальной холст неподвижен.
    regions: [Rect; 6],
    count: usize,
    // Собственная непрозрачная плашка окна. Под ней лента обновляется.
    badge: Option<Rect>,
    pin: Option<(Rect, u32)>,
    showing: bool,
}
impl Strip {
    fn copy_visible(&self, to: &mut Commands, row: i32, rect: &Rect) {
        if let Some(hole) = self.badge.map(|b| b.cut(rect)).filter(|r| !r.empty()) {
            for r in rect.around(&hole) {
                if !r.empty() { to.rows(STRIP, row + r.y0, &r) }
            }
        } else {
            to.rows(STRIP, row + rect.y0, rect)
        }
    }
}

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
    Full {
        menus: bool,
    },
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
    /// Слов в строке.
    stride: u32,
    words: u32,
}
/// Две картинки исходного размера. Ни одной показанной строки не меняем до FLIP.
struct Movie {
    window: u32,
    at: Rect,
    src: (i32, i32),
    buffers: Canvas,
    front: u32,
    pending: bool,
    /// Копия каждой половины в SDRAM. Следующий кадр сравнивается именно с той,
    /// которую сейчас перезапишем. Между двумя FLIP она может смениться несколько раз.
    bands: usize,
    frames: [Vec<u32>; 2],
    input: Vec<u32>,
}
struct Layer {
    /// Растёт с каждым слоем: старым номером чужого не закрыть.
    number: u32,
    client: u32,
    kind: Kind,
    floor: i32,
    /// Который это по счёту выход окна вперёд: у того, что выше, — больше.
    rank: u32,
    /// У окна — без рамки.
    at: Rect,
    port: Option<RefCell<Mailbox>>,
    canvas: Option<Canvas>,
    /// Рисунок листа; у окна — его рамка.
    drawing: Drawing,
    /// Шаги листов оболочки между окном и меню. На плоскости у них
    /// другое начало координат, а у сплошной заливки другой формат.
    notice: Option<Vec<u8>>,
    title: String,
    /// Имя значка, которым окно просит обозначать себя на панели задач. Служба его только хранит: значки рисует оболочка.
    icon: String,
    hidden: bool,
    /// Указатель на крестике.
    hot: bool,
    /// Каким быть указателю над слоем.
    pointer: usize,
    /// На каком языке в нём печатали.
    language: Option<u32>,
    /// Что в окне нарисовано: если картинки в памяти Tang у него сейчас нет, оно рисуется отсюда.
    record: Record,
    /// Рамка собрана для прежнего места: собрать заново, когда дойдёт до рисования. Мышь за один кадр двигается несколько раз.
    rough: bool,
    /// Метки конца видеокадра до одной смены экрана считаются одним показом.
    video_pending: bool,
    video_shown: u32,
}
impl Layer {
    fn window(&self) -> bool {
        matches!(self.kind, Kind::Window { .. } | Kind::Full { .. })
    }
    fn framed(&self) -> bool {
        matches!(self.kind, Kind::Window { .. })
    }
    /// Есть ли у окна свои пункты меню.
    fn menus(&self) -> bool {
        matches!(self.kind, Kind::Window { menus: true } | Kind::Full { menus: true })
    }
    /// Правая кнопка над ним — меню оболочки. У программы на весь экран — если она об этом просила: иначе кнопка её собственная.
    fn asks(&self) -> bool {
        self.framed() || self.menus()
    }
    /// Закрывает своё место целиком. Окно — и без картинки в памяти Tang: тогда оно рисуется по записи.
    fn solid(&self) -> bool {
        self.window() || self.canvas.is_some()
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
            port.borrow_mut().post(code, [self.number, a, b, c]);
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
        (self.drawing, self.rough) = (drawing, false);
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

/// Как стояло окно, когда начали выбирать задачу.
#[derive(Clone, Copy)]
struct Stood {
    number: u32,
    floor: i32,
    rank: u32,
    hidden: bool,
}
/// Кто отдаёт память Tang под новую картинку, если свободной нет.
#[derive(Clone, Copy, PartialEq)]
enum Push {
    Nobody,
    /// Окна, кроме переднего: место просят обои или обложка, а с передним окном работают.
    Behind,
    /// Любое окно, а потом и обои: место просит окно.
    All,
}
/// Окно, которого сейчас нет, но программа вот-вот откроет его снова: как оно стояло.
struct Past {
    number: u32,
    client: u32,
    full: bool,
    rank: u32,
    hidden: bool,
    /// Его убрал с экрана рабочий стол: оно вернётся, когда со стола уйдут.
    aside: bool,
    /// Где стояло окно и каким тогда было место для окон.
    at: Rect,
    room: Rect,
}
/// Сколько ждём, что программа откроет своё окно снова, мкс. Не открыла — забываем: следующее её окно будет просто новым.
const REOPENS: u64 = 10_000_000;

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
    /// Сколько раз окна выходили вперёд.
    lifts: u32,
    /// Окна, которые сейчас откроют снова, и до какого времени их ждём.
    past: Vec<Past>,
    past_until: u64,
    light: bool,

    /// Что устарело в каждом из двух кадров.
    stale: [Stale; 2],
    /// Которого сейчас не видно.
    back: usize,
    changed: bool,
    strip: Option<Strip>,
    notice: Option<Canvas>,
    movie: Option<Movie>,
    movie_lit: bool,
    generation: u32,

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
    /// Окно и вправду сдвинули, а не только нажали на заголовок. И горит ли сейчас плоскость.
    glides: bool,
    lit: bool,
    /// Окно впереди; лист, который попросил клавиши себе.
    front: Option<u32>,
    typed: Option<u32>,
    /// Этот лист можно бросить ради Alt + Tab: плита громкости или погоды, а не вопрос.
    leaves: bool,
    /// Alt + Tab: круг задач (`None` — рабочий стол), которая из них сейчас впереди и как окна стояли, когда Alt нажали. Alt отпустили —
    /// `rested`: круг прежний, а окна стоят уже по-новому.
    round: Vec<Option<u32>>,
    turn: usize,
    rested: bool,
    stood: Vec<Stood>,
    /// Окна, которые убрал с экрана рабочий стол, когда до него дошли по Alt + Tab.
    aside: Vec<u32>,
    /// Язык ввода: метка в двух словах и сколько языков выбрано (0 — ещё не спросили).
    tongue: [u32; 3],

    /// Клавиша Windows нажата, и больше ничего.
    alone: bool,
    /// Её держат: колесо мыши водит по задачам.
    win: bool,
    /// То же о правом Alt: отпустят его одного — это правая кнопка мыши.
    alone_alt: bool,
    /// Слои сменились, указатель этого ещё не знает.
    restless: bool,
    /// Оболочка: номер связи и порт. `calling` — позвана, но клавиши себе ещё не попросила.
    shell: Option<(u32, Mailbox)>,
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
            lifts: 0,
            past: Vec::new(),
            past_until: 0,
            light: false,
            stale: [Stale::new(), Stale::new()],
            back: 1,
            changed: false,
            strip: None,
            notice: None,
            movie: None,
            movie_lit: false,
            generation: 0,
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
            glides: false,
            lit: false,
            front: None,
            typed: None,
            leaves: false,
            round: Vec::new(),
            turn: 0,
            rested: false,
            stood: Vec::new(),
            aside: Vec::new(),
            tongue: [0; 3],
            alone: false,
            win: false,
            alone_alt: false,
            restless: false,
            shell: None,
            calling: false,
        }
    }

    // ---- Начало ----

    /// Память Tang чиста, прежнего стола больше нет: шрифты и пустой стол. `percent` — рабочая область, 100, 95 или 90 % кадра:
    /// остальное ядро закрывает чёрными полями, и точка 0, 0 стола — её левый верхний угол.
    ///
    /// Окна программы сейчас откроют снова, каждая в своё время. Как они стояли, помним: иначе верхним оказалось бы окно той программы,
    /// которая откликнулась последней, а свёрнутые развернулись бы.
    pub fn begin(&mut self, percent: u32) {
        self.remember(None);
        let past = core::mem::take(&mut self.past);
        let Desk { light, last, lifts, past_until, x, y, seen, shape, buttons, pointer, double, apart, edges, tongue, .. } = *self;
        *self = Desk { light, last, lifts, past, past_until, seen, shape, buttons, pointer, double, apart, edges, tongue, ..Desk::new() };
        let part = |whole: i32| whole * percent as i32 / 100;
        self.screen = Rect::new(0, 0, part(FRAME.0), part(FRAME.1));
        self.make_room();
        (self.x, self.y) = (x.min(self.screen.x1 - 1), y.min(self.screen.y1 - 1));

        let to = &mut self.commands;
        to.no_plane(); // прежний стол мог оставить окно в воздухе
        to.no_video();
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

    /// Место в памяти, которое не задевает ни одной картинки; `given` — номера слоёв, которые свою память отдают. Окна ищут его с начала
    /// памяти, а листы с картинкой (`last`) — с конца. Обои, в отличие от окна, не подвинуть: рисовать их заново долго. Лежали бы они
    /// посередине — свободное место вокруг них было бы двумя кусками, и новое большое окно их бы согнало.
    fn free_memory(&self, words: u32, given: &[u32], last: bool) -> Result<u32> {
        let mut at = if last { TOTAL - words } else { PICTURES_AT };
        let busy = |layer: &&Layer| !given.contains(&layer.number);
        let canvases = || self.layers.iter().filter(busy).filter_map(|layer| layer.canvas.as_ref())
            .chain(self.movie.iter().map(|m| &m.buffers)).chain(self.notice.iter());
        while let Some(canvas) = canvases().find(|canvas| canvas.touches(at, words)) {
            at = if last { canvas.memory.saturating_sub(words) } else { canvas.memory + canvas.words };
            if at < PICTURES_AT {
                break;
            }
        }
        if (PICTURES_AT..=TOTAL - words).contains(&at) { Ok(at) } else { Err(Error::NO_MEMORY) }
    }
    /// Память Tang под картинку слоя. `push` — кто её отдаёт, если свободной нет.
    ///
    /// КТО ОТДАЁТ. Памяти в Tang 8 МБ: два кадра экрана, буквы, обои — и на картинки окон остаётся около двух с половиной
    /// больших окон. Но окно умеет нарисовать себя и без картинки, по своей записи (`Layer::record`), поэтому картинку оно может
    /// отдать. Отдают по очереди: сначала окна, которых не видно (свёрнутые), потом те, что лежат ниже всех. Обои — картинка
    /// без записи, вернуть их может только оболочка, заново с диска; поэтому они отдают память последними, когда больше некому
    /// (решение пользователя 28.12.2026: от второго открытого окна обои пропадать не должны).
    ///
    /// Обои и сами могут попросить место у окон. Экран подняли заново — программы открывают окна сразу, а обои ещё читаются с диска; к их
    /// приходу три окна занимали всю память, и стол оставался пустым, пока одно из них не закроют.
    fn canvas(&mut self, at: &Rect, push: Push, last: bool) -> Result<Canvas> {
        let words = Self::measure(at).1;
        if push == Push::Behind {
            self.clear_behind(words)?;
        }
        if self.free_memory(words, &[], last).is_err() && self.held() + words <= TOTAL - PICTURES_AT {
            self.gather();
        }
        self.take(at, push == Push::All, last)
    }
    /// Сколько памяти занято картинками, слов.
    fn held(&self) -> u32 {
        self.layers.iter().filter_map(|layer| layer.canvas.as_ref()).map(|canvas| canvas.words).sum::<u32>()
            + self.movie.as_ref().map_or(0, |m| m.buffers.words) + self.notice.as_ref().map_or(0, |n| n.words)
    }
    /// Освободить столько слов, не трогая переднего окна. Не выйдет и так — не отдаёт никто: ошибка.
    ///
    /// Сначала считаем, потом отдаём. Искать сразу кусок подряд нельзя: переднее окно может стоять посередине памяти, и тогда места не
    /// хватает, сколько бы окон вокруг его ни отдали. Поэтому здесь важна только сумма, а в один кусок её соберёт `gather`.
    fn clear_behind(&mut self, words: u32) -> Result {
        let mut extra = (self.held() + words).saturating_sub(TOTAL - PICTURES_AT);
        let mut order: Vec<(bool, u32, u32)> = self
            .windows()
            .filter(|layer| Some(layer.number) != self.front && !layer.record.lost())
            .filter_map(|layer| layer.canvas.as_ref().map(|canvas| (!layer.hidden, layer.number, canvas.words)))
            .collect();
        order.sort_by_key(|&(seen, ..)| seen); // свёрнутые — первыми, остальные — снизу вверх, как лежат
        if order.iter().map(|&(.., size)| size).sum::<u32>() < extra {
            return Err(Error::NO_MEMORY);
        }
        for (_, number, size) in order {
            if extra == 0 {
                break;
            }
            extra = extra.saturating_sub(size);
            self.bare(number);
        }
        Ok(())
    }
    /// Окно остаётся без картинки: на экране его рисуют по записи.
    fn bare(&mut self, number: u32) {
        let Some(i) = self.index(number) else { return };
        self.layers[i].canvas = None;
        let place = self.layers[i].outside();
        self.spoil(place);
    }
    /// Сколько слов в строке картинки такого размера — кратно восьми — и сколько она займёт вся.
    fn measure(at: &Rect) -> (u32, u32) {
        let stride = (at.width() as u32).next_multiple_of(16) / 2;
        (stride, stride * at.height() as u32)
    }
    /// Сдвинуть картинки окон вплотную.
    ///
    /// Свободной памяти хватает, но она кусками: окна открывали и закрывали, экран менял размер, и дыры между картинками малы. Так
    /// 31.12.2026 пропадали обои: вместе с окном «Настроек» они помещались, но окно встало посередине. Картинку не переносят, а
    /// рисуют на новом месте по записи окна. Листы с картинкой и окна без записи остаются, где были. Каждое окно встаёт не дальше
    /// прежнего места, поэтому без картинки не останется ни одно.
    fn gather(&mut self) {
        if self.dragged.is_some() {
            return; // окно в воздухе ядро показывает прямо из его картинки
        }
        let mut moved = Vec::new();
        for layer in self.layers.iter_mut().filter(|layer| layer.window() && !layer.record.lost()) {
            if let Some(canvas) = layer.canvas.take() {
                moved.push((canvas.memory, layer.number, layer.at));
            }
        }
        moved.sort_unstable_by_key(|&(memory, ..)| memory);
        for (_, number, at) in moved {
            if let Ok(canvas) = self.take(&at, false, false) {
                self.redraw(number, &at, canvas);
            }
        }
    }
    /// Свободный кусок памяти под картинку. `push` — нет такого, и его отдают окна, а последними и обои.
    fn take(&mut self, at: &Rect, push: bool, last: bool) -> Result<Canvas> {
        let (stride, words) = Self::measure(at);
        let mut given: Vec<u32> = Vec::new();
        let memory = loop {
            if let Ok(memory) = self.free_memory(words, &given, last) {
                break memory;
            }
            if !push {
                return Err(Error::NO_MEMORY);
            }
            let can = |layer: &&Layer| layer.canvas.is_some() && !given.contains(&layer.number);
            let windows = || self.layers.iter().filter(can).filter(|layer| layer.window() && !layer.record.lost());
            let spare = || self.layers.iter().filter(can).find(|layer| layer.kind == Kind::Picture { spare: true });
            let next = windows().find(|layer| layer.hidden).or_else(|| windows().next()).or_else(spare).map(|layer| layer.number);
            given.push(next.ok_or(Error::NO_MEMORY)?);
        };
        // Картинки лишаются только те, кто и вправду мешает. Окно остаётся на экране — теперь оно рисуется по записи.
        for number in given {
            let Some(i) = self.index(number).filter(|&i| self.layers[i].canvas.as_ref().is_some_and(|canvas| canvas.touches(memory, words))) else { continue };
            if self.layers[i].window() {
                self.bare(number);
            } else {
                self.remove(i);
            }
        }
        let taken = |surface: &u32| self.layers.iter().any(|layer| layer.canvas.as_ref().is_some_and(|canvas| canvas.surface == *surface));
        let surface = PICTURES.into_iter().find(|surface| !taken(surface)).ok_or(Error::FULL)?;
        self.commands.surface(surface, memory, RGB565, stride, (at.width(), at.height()));
        self.commands.target(surface);
        self.commands.clear(&Rect::sized(0, 0, at.width(), at.height()), 0);
        Ok(Canvas { surface, memory, stride, words })
    }
    /// `hidden` — окно открывают свёрнутым: картинка ему понадобится, только когда его развернут.
    fn make(&mut self, kind: Kind, client: u32, floor: i32, at: Rect, port: Option<Sender>, title: &str, hidden: bool) -> Result<u32> {
        let window = matches!(kind, Kind::Window { .. } | Kind::Full { .. });
        let same = self.layers.iter().filter(|layer| layer.window() == window).count();
        if same >= if window { SCREEN_WINDOWS } else { SCREEN_SHEETS } as usize {
            return Err(Error::FULL);
        }
        let push = match kind {
            Kind::Window { .. } | Kind::Full { .. } => Push::All,
            // Прежние обои ещё лежат: пусть оболочка сначала уберёт их, а не окна отдают место второй картинке.
            Kind::Picture { spare: true } if self.layers.iter().any(|layer| layer.kind == kind) => Push::Nobody,
            _ => Push::Behind,
        };
        let canvas = if kind == Kind::Sheet || hidden { None } else { Some(self.canvas(&at, push, !window)?) };
        // «Значок, табуляция, заголовок» — или один заголовок.
        let (icon, title) = title.split_once('\t').unwrap_or(("", title));
        self.last += 1;
        self.put(Layer {
            number: self.last,
            client,
            kind,
            floor,
            rank: 0,
            at,
            port: port.map(|port| RefCell::new(Mailbox::new(port))),
            canvas,
            drawing: Drawing::default(),
            notice: None,
            title: title.into(),
            icon: icon.into(),
            hidden,
            hot: false,
            pointer: SCREEN_ARROW as usize,
            language: None,
            record: Record::default(),
            rough: false,
            video_pending: false,
            video_shown: 0,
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
        self.stop_video(layer.number);
        self.restless = true;
        if !layer.hidden && !(layer.notice.is_some() && self.refresh_notice(None)) {
            self.spoil(layer.outside());
        }
        for held in [&mut self.over, &mut self.held, &mut self.dragged, &mut self.crossed, &mut self.front, &mut self.typed] {
            held.take_if(|number| *number == layer.number);
        }
        if layer.window() {
            self.settle();
            // Память освободилась: окнам, которые рисовались по записи, возвращаем картинки — верхним раньше.
            let ghosts: Vec<u32> = self.layers.iter().rev().filter(|layer| layer.window() && layer.canvas.is_none()).map(|layer| layer.number).collect();
            ghosts.into_iter().for_each(|number| self.regain(number, Push::Nobody));
        }
    }
    /// Вернуть окну картинку в памяти Tang и нарисовать её по записи. `Push::All` — так делает окно, которое вышло вперёд.
    fn regain(&mut self, number: u32, push: Push) {
        let Some(at) =
            self.index(number).map(|i| &self.layers[i]).filter(|layer| layer.window() && layer.canvas.is_none() && !layer.record.lost()).map(|layer| layer.at)
        else {
            return;
        };
        if let Ok(canvas) = self.canvas(&at, push, false) {
            self.redraw(number, &at, canvas);
        }
    }
    /// Отдать окну эту картинку и нарисовать её по записи.
    fn redraw(&mut self, number: u32, at: &Rect, canvas: Canvas) {
        let Some(i) = self.index(number) else { return };
        // `take` уже направила ускоритель на новую картинку и очистила её: остаётся повторить запись.
        self.layers[i].record.replay(&mut self.commands, &Rect::sized(0, 0, at.width(), at.height()));
        self.layers[i].canvas = Some(canvas);
        self.spoil_layer(number);
    }

    // ---- Вызовы ----

    /// Открыть окно. Возвращает его номер.
    pub fn open(&mut self, client: u32, port: Option<Sender>, width: u32, height: u32, how: u32, title: &str) -> Result<u32> {
        let (full, menus) = (how & SCREEN_FULL != 0, how & SCREEN_MENUS != 0);
        let was = self.again(client, full);
        let hidden = was.as_ref().is_some_and(|was| was.hidden);
        let number = if full {
            self.make(Kind::Full { menus }, client, SCREEN_FLOOR_FULL as i32, self.screen, port, title, hidden)?
        } else {
            let at = self.spot(width, height, was.as_ref())?;
            self.make(Kind::Window { menus }, client, 0, at, port, title, hidden)?
        };
        self.lift(number);
        if let Some(was) = &was {
            self.put_back(number, was);
        }
        self.settle();
        if !hidden {
            self.spoil_layer(number);
        }
        Ok(number)
    }
    /// Где встать окну с рамкой. `was` — где оно стояло, если его открывают снова.
    fn spot(&self, width: u32, height: u32, was: Option<&Past>) -> Result<Rect> {
        let (most_wide, most_high) = (self.screen.x1 - 2 * BORDER, self.screen.y1 - BAR - BORDER);
        if width == 0 || height == 0 || width > most_wide as u32 || height > most_high as u32 {
            return Err(WRONG);
        }
        let (wide, high, room) = (width as i32, height as i32, self.room);
        // Насколько правее и ниже середины свободного места. Прежнее окно — насколько стояло; новое — на ступеньку от каждого, которое видно:
        // тогда из-под него видны и они.
        let (right, down) = match was {
            Some(was) if was.room == room && (was.at.width(), was.at.height()) == (wide, high) => return Ok(was.at), // точно туда же
            Some(Past { at, room, .. }) => ((at.x0 + at.x1 - room.x0 - room.x1) / 2, (at.y0 + at.y1 - room.y0 - room.y1 - BAR + BORDER) / 2),
            None => {
                let step = 28 * self.windows().filter(|window| window.framed() && !window.hidden).count() as i32;
                (step, step)
            }
        };
        // Не помещается в свободное место — лишь бы на экране.
        let fit = |at: i32, least: i32, most: i32| at.min(most).max(least);
        let x = fit((room.x0 + room.x1 - wide) / 2 + right, BORDER, self.screen.x1 - BORDER - wide);
        let (top, bottom) = if high + BAR + BORDER <= room.height() { (room.y0, room.y1) } else { (0, self.screen.y1) };
        let y = fit((room.y0 + room.y1 - high + BAR - BORDER) / 2 + down, top + BAR, bottom - BORDER - high);
        Ok(Rect::sized(x, y, wide, high))
    }
    /// Запомнить, как стоит окно `gone` — не названо, так все: программы сейчас откроют их снова.
    fn remember(&mut self, gone: Option<u32>) {
        let now = os::clock_us();
        if now > self.past_until {
            self.past.clear();
        }
        self.past_until = now + REOPENS;
        let (aside, room) = (&self.aside, self.room);
        let old = self.layers.iter().filter(|layer| layer.window() && gone.is_none_or(|gone| gone == layer.number)).map(|window| Past {
            number: window.number,
            client: window.client,
            full: !window.framed(),
            rank: window.rank,
            hidden: window.hidden,
            aside: aside.contains(&window.number),
            at: window.at,
            room,
        });
        self.past.extend(old);
        self.past.sort_by_key(|past| past.number); // своих окон у программы несколько — откроет их, скорее всего, в том же порядке
    }
    /// Как стояло окно, которое программа сейчас открывает снова. Ничего — оно и вправду новое.
    fn again(&mut self, client: u32, full: bool) -> Option<Past> {
        if os::clock_us() > self.past_until {
            self.past.clear();
        }
        let i = self.past.iter().position(|past| past.client == client && past.full == full)?;
        Some(self.past.remove(i))
    }
    /// Окно открыто снова: оно встаёт на прежнюю высоту среди остальных, а открытые уже после — выше него.
    fn put_back(&mut self, number: u32, was: &Past) {
        let Some(i) = self.index(number) else { return };
        let layer = &mut self.layers[i];
        layer.rank = was.rank;
        if was.hidden {
            layer.post(SCREEN_EV_SHOWN, 0, 0, 0);
        }
        if was.aside {
            self.aside.push(number);
        }
        let mut order: Vec<(u32, u32)> = self.windows().map(|window| (window.rank, window.number)).collect();
        order.sort_unstable();
        let mut over = false; // ниже уже есть приложение на весь экран: окна с рамкой, которые над ним, живут на его этаже
        for (_, number) in order {
            let Some(i) = self.index(number) else { continue };
            let mut layer = self.layers.remove(i);
            let full = matches!(layer.kind, Kind::Full { .. });
            over |= full && !layer.hidden;
            layer.floor = if full || over { SCREEN_FLOOR_FULL as i32 } else { 0 };
            self.put(layer);
        }
    }
    pub fn sheet(&mut self, client: u32, port: Option<Sender>, floor: i32, at: Rect, how: u32) -> Result<u32> {
        if at.empty() || at.width() > 2040 || at.height() > 2040 {
            return Err(WRONG);
        }
        let spare = how & SCREEN_SPARE != 0;
        let kind = if spare || how & SCREEN_PICTURE != 0 { Kind::Picture { spare } } else { Kind::Sheet };
        let number = self.make(kind, client, floor, at, port, "", false)?;
        if kind != Kind::Sheet {
            self.spoil(at);
        }
        Ok(number)
    }
    /// `again` — программа тут же откроет вместо него другое: оно встанет на то же место.
    pub fn close(&mut self, client: u32, number: u32, again: bool) -> Result {
        let i = self.his(client, number)?;
        if again {
            self.remember(Some(number));
        }
        self.remove(i);
        Ok(())
    }
    /// Клиент ушёл.
    pub fn leave(&mut self, client: u32) {
        self.past.retain(|past| past.client != client);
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
        self.shell = Some((client, Mailbox::new(port)));
        Ok(())
    }
    /// При нехватке PSRAM оставляем большой рисунок переднего окна только в Tang.
    /// Закрепляем так не больше одной картинки: другим окнам тоже надо где-то рисовать.
    pub fn trim(&mut self) {
        if self.windows().any(|layer| layer.record.lost()) {
            return;
        }
        if let Some(i) = self.front.and_then(|number| self.index(number)) {
            let layer = &mut self.layers[i];
            if matches!(layer.kind, Kind::Full { .. }) && layer.canvas.is_some() {
                layer.record.trim();
            }
        }
    }
    /// Только собственная поверхность окна. Слой мыши, меню и соседние окна в неё не входят.
    pub fn scroll(&mut self, client: u32, number: u32, from: u32, to: u32, lines: u32) -> Result {
        let i = self.his(client, number)?;
        let layer = &self.layers[i];
        let at = layer.at;
        if !matches!(layer.kind, Kind::Full { .. }) || lines == 0 || lines > at.height() as u32
            || from.max(to) > at.height() as u32 - lines
        {
            return Err(WRONG);
        }
        let surface = layer.canvas.as_ref().ok_or(Error::BUSY)?.surface;
        // Как в trim: только одно окно может закрепить свою картинку в Tang.
        // Повторить старую запись после COPY уже нельзя.
        if self.front != Some(number) || layer.hidden || self.windows().any(|other| other.number != number && other.record.lost()) {
            return Err(Error::BUSY);
        }
        if from != to {
            self.layers[i].record.give_up();
            let rows = Rect::sized(0, to as i32, at.width(), lines as i32);
            self.commands.scroll(surface, from as i32, &rows);
            self.spoil(rows.moved(at.x0, at.y0));
        }
        Ok(())
    }
    /// Последние 32 строки ленты вмещают слой ARGB. Включаем его
    /// синхронно с первым сдвигом, когда старой кнопки в кадре уже нет.
    pub fn pin(&mut self, client: u32, [window, token, xy, wh]: [u32; 4], bytes: &[u8]) -> Result {
        self.his(client, window)?;
        if self.notice.is_some() { return Err(Error::BUSY) }
        let strip = self.strip.as_mut().filter(|s| s.window == window && token == self.generation).ok_or(Error::BUSY)?;
        if strip.band.is_some() || strip.hi > 1408 || strip.pin.is_some() || strip.showing { return Err(Error::BUSY) }
        let area = Rect::sized((xy & 65535) as i32, (xy >> 16) as i32, (wh & 65535) as i32, (wh >> 16) as i32);
        let (w,h) = (area.width(),area.height());
        let stride = (w as u32).next_multiple_of(8);
        if area.empty() || area.cut(&self.screen) != area || w > 448 || w*h > 16380 ||
            stride*h as u32 > 2*FRAME_WORDS - PIN_AT || bytes.len() != (w*h*4) as usize {
            return Err(WRONG)
        }
        let to = &mut self.commands;
        to.surface(PIN, PIN_AT, ARGB8888, stride, (w,h));
        to.target(PIN);
        to.upload(&Rect::sized(0,0,w,h));
        to.0.extend(bytes.as_chunks().0.iter().map(|&word| u32::from_le_bytes(word)));
        strip.pin = Some((area,stride));
        Ok(())
    }
    /// Поверх движущегося документа системные листы образуют одну
    /// неподвижную плоскость. Холст, обе половины ленты и чужие окна
    /// остаются нетронутыми. Меню и диалоги требуют обычной композиции.
    fn notice_plane(&mut self, i: usize, surface: u32, dirty: Option<Rect>) -> Result {
        let above = &self.layers[i+1..];
        let visible = |l: &&Layer| !l.hidden && !l.at.cut(&self.screen).empty();
        let mut area = None::<Rect>;
        for layer in above.iter().filter(visible) {
            if layer.kind != Kind::Sheet || layer.floor <= SCREEN_FLOOR_FULL as i32
                || layer.floor >= SCREEN_FLOOR_MENU as i32 || self.shell.as_ref().is_none_or(|s| s.0 != layer.client)
            { return Err(Error::BUSY) }
            if layer.notice.is_none() {
                if layer.drawing.places().next().is_some() { return Err(Error::BUSY) }
                continue
            }
            let part = layer.at.cut(&self.screen);
            area = Some(area.map_or(part, |a| a.with(&part)));
        }
        let Some(at) = area else {
            if self.notice.take().is_some() {
                self.commands.flip(surface);
                self.commands.no_plane();
            }
            return Ok(())
        };
        // За строку Tang успевает прочесть до 896 слов по 16 бит.
        if at.width() > 448 || at.height() > 384 { return Err(Error::BUSY) }
        let stride = (at.width() as u32).next_multiple_of(8);
        let words = stride * at.height() as u32;
        let memory = match &self.notice {
            Some(c) if c.words >= words => c.memory,
            _ => self.free_memory(words, &[], false).map_err(|_| Error::BUSY)?,
        };
        // Подготовить команды до переключения. Если нет места, прежняя
        // плоскость остаётся читаемой вплоть до обычного FLIP.
        let changed = dirty.filter(|_| self.notice.is_some()).map_or(at, |r| r.cut(&at));
        if changed.empty() { return Ok(()) }
        let mut picture = Commands::default();
        picture.surface(NOTICE, memory, ARGB8888, stride, (at.width(), at.height()));
        picture.target(NOTICE);
        picture.clear(&changed.moved(-at.x0,-at.y0), 0);
        for layer in above.iter().filter(visible) {
            let Some(data) = &layer.notice else { continue };
            let (dx,dy) = (layer.at.x0-at.x0,layer.at.y0-at.y0);
            let clip = layer.at.cut(&changed).moved(-at.x0,-at.y0);
            if clip.empty() { continue }
            picture.clip(&clip);
            for step in steps::read(data, None)? {
                if let Step::Fill { place, color } = step {
                    let piece = place.moved(dx,dy).cut(&clip);
                    if !piece.empty() { picture.clear(&piece, color | 0xff00_0000) }
                } else {
                    step.draw(&mut picture,dx,dy);
                }
            }
        }
        self.commands.flip(surface);
        self.commands.0.extend_from_slice(&picture.0);
        self.commands.put([0x22ff_0300, memory, two(at.x0,at.y0), two(at.width(),at.height()), stride]);
        self.notice = Some(Canvas { surface: NOTICE, memory, stride, words });
        Ok(())
    }

    fn refresh_notice(&mut self, dirty: Option<Rect>) -> bool {
        let Some(strip) = self.strip else { return false };
        if strip.pin.is_some() || self.front != Some(strip.window) { return false }
        let Some(i) = self.index(strip.window) else { return false };
        let Some(surface) = self.layers[i].canvas.as_ref().map(|c| c.surface) else { return false };
        self.notice_plane(i, surface, dirty).is_ok()
    }

    /// Пока одно окно занимает весь экран, сканер может читать его холст
    /// напрямую. Два обычных кадра тогда образуют ленту из 1440 строк.
    /// При движении всего кадра меняется только адрес чтения. Если неподвижны
    /// края, копируем в окно только строки между ними.
    pub fn pan(&mut self, client: u32, [window, token, row, frames]: [u32; 4], bytes: &[u8]) -> Result<u32> {
        let i = self.his(client, window)?;
        let layer = &self.layers[i];
        let (w, h) = FRAME;
        if !matches!(layer.kind, Kind::Full { .. }) || layer.at != Rect::sized(0, 0, w, h) {
            return Err(WRONG);
        }
        if self.front != Some(window) || layer.hidden || self.asleep || self.changed || self.lit || self.movie.is_some() || self.dragged.is_some()
            || self.windows().any(|l| l.number != window && l.record.lost())
        {
            return Err(Error::BUSY);
        }
        let surface = layer.canvas.as_ref().ok_or(Error::BUSY)?.surface;
        let stride = w as u32 / 2;
        if token != 0 && frames == 0x4000_0000 {
            let strip = self.strip.as_mut().filter(|s| s.window == window && token == self.generation).ok_or(Error::BUSY)?;
            let band = strip.band.ok_or(WRONG)?;
            if strip.count != 0 || strip.pin.is_some() || row != 0 { return Err(WRONG) }
            let badge = match bytes.len() {
                0 => None,
                8 => {
                    let u = |n| u16::from_le_bytes([bytes[n],bytes[n+1]]) as i32;
                    let r = Rect::new(u(0),u(2),u(4),u(6));
                    if r.empty() || r.cut(&band) != r || r.x1 > w-14 { return Err(WRONG) }
                    Some(r)
                }
                _ => return Err(WRONG)
            };
            if strip.badge != badge {
                if let Some(old) = strip.badge {
                    self.commands.target(surface);
                    self.commands.rows(STRIP, strip.y + old.y0, &old);
                }
                strip.badge = badge;
            }
            return Ok(token)
        }
        // Локальное изменение уже показанного документа. DRAW отзывает
        // ленту ради композиции окон. Здесь верхний холст и лента остаются
        // у одного окна, а неподвижные строки в ленту не попадают.
        if token != 0 && frames & 0x8000_0000 != 0 {
            let strip = self.strip.as_ref().filter(|s| s.window == window && token == self.generation).ok_or(Error::BUSY)?;
            let band = strip.band.ok_or(WRONG)?;
            if strip.count != 0 || strip.pin.is_some() { return Err(WRONG) }
            if row >> 16 != strip.y as u32 { return Err(Error::BUSY) }
            let x = ((frames >> 16) & 0x7fff) as i32;
            let y = (row & 0xffff) as i32;
            let width = (frames & 0xffff) as i32;
            if width == 0 || (x | width) & 1 != 0 || x + width > w || y >= h
                || bytes.is_empty() || bytes.len() > 1280*24*2 || bytes.len() % (2*width as usize) != 0 {
                return Err(WRONG)
            }
            let n = (bytes.len() / (2*width as usize)) as i32;
            if y + n > h { return Err(WRONG) }
            let patch = Rect::sized(x, y, width, n);
            let part = patch.cut(&band);
            if !part.empty() && (strip.y + part.y0 < strip.lo || strip.y + part.y1 > strip.hi) {
                return Err(Error::BUSY)
            }
            let to = &mut self.commands;
            if strip.badge.is_some_and(|b| !b.cut(&patch).empty()) {
                // Сначала обновить в ленте всё содержимое под плашкой.
                // Отдельно передать строки неподвижной шапки и подвала.
                for (start,end) in [(y,part.y0),(part.y0,part.y1),(part.y1,y+n)] {
                    if start >= end { continue }
                    let moving = start == part.y0 && end == part.y1;
                    to.target(if moving { STRIP } else { surface });
                    to.upload(&Rect::sized(x, start + if moving {strip.y} else {0}, width, end-start));
                    let offset = |v:i32| (v-y) as usize * width as usize * 2;
                    to.0.extend(bytes[offset(start)..offset(end)].as_chunks().0.iter().map(|&word| u32::from_le_bytes(word)));
                }
                to.target(surface);
                strip.copy_visible(to,strip.y,&part);
                return Ok(token)
            }
            to.target(surface);
            to.upload(&patch);
            to.0.extend(bytes.as_chunks().0.iter().map(|&word| u32::from_le_bytes(word)));
            if !part.empty() {
                to.target(STRIP);
                to.rows(surface, part.y0, &Rect::sized(x, strip.y + part.y0, width, part.height()));
            }
            return Ok(token)
        }
        let crop = token == 0 && frames == u32::MAX;
        // Во время движения дорожка принадлежит холсту, а не ленте.
        // Расположение и цвета переданы вместе с командой, без вызова
        // программы или обмена растрами между промежуточными кадрами.
        let rail = if token != 0 && frames != 0 && bytes.len() == 10 {
            let word = |n:usize| i32::from(u16::from_le_bytes([bytes[n],bytes[n+1]]));
            let (start,end,len)=(word(0),word(2),word(4));
            if len == 0 || start.max(end)+len > h { return Err(WRONG) }
            let both = |n| word(n) as u32 * 0x10001;
            Some((start,end,len,both(6),both(8)))
        } else { None };
        if row >= 2 * h as u32 || token != 0 && frames > 10
            || !crop && rail.is_none() && !bytes.len().is_multiple_of(w as usize * 2) {
            return Err(WRONG);
        }
        let y = row as i32;
        if token == 0 {
            if y > h || !crop && !bytes.is_empty() { return Err(WRONG) }
            let mut regions = [self.screen; 6];
            let mut count = 0;
            let band = if crop {
                if bytes.is_empty() || bytes.len() > regions.len()*8 || bytes.len()%8 != 0 { return Err(WRONG) }
                for b in bytes.chunks_exact(8) {
                    let u = |i:usize| u16::from_le_bytes([b[i],b[i+1]]) as i32;
                    let r = Rect::new(u(0),u(2),u(4),u(6));
                    if r.empty() || r.cut(&self.screen) != r || regions[..count].iter().any(|a| !r.cut(a).empty()) {
                        return Err(WRONG)
                    }
                    regions[count] = r;
                    count += 1;
                }
                // Для произвольной маски требуем весь исходный кадр.
                Some(self.screen)
            } else if frames == 0 {
                None
            } else {
                let (top, bottom) = ((frames >> 16) as i32, (frames & 65535) as i32);
                if top >= bottom || bottom > h { return Err(WRONG) }
                Some(Rect::new(0, top, w, bottom))
            };
            self.notice_plane(i, surface, None)?;
            let to = &mut self.commands;
            self.layers[i].record.give_up();
            self.generation = self.generation.wrapping_add(1).max(1);
            if self.notice.is_none() && self.strip.is_some_and(|s| s.showing) { to.no_plane() }
            self.strip = Some(Strip { window, lo: y, hi: y + h, y, band, regions, count, badge: None, pin: None, showing: false });
            // Сначала убрать развёртку с обоих кадров. FLIP ждёт гашения.
            to.flip(surface);
            to.surface(STRIP, 0, RGB565, stride, (w, 2 * h));
            to.target(STRIP);
            to.copy(surface, &Rect::sized(0, y, w, h));
            // При первом обычном рисунке стол соберёт каждый кадр полностью.
            self.stale.iter_mut().for_each(|s| s.add(self.screen));
            return Ok(self.generation);
        }
        let to = &mut self.commands;
        let strip = self.strip.as_mut().filter(|s| s.window == window && token == self.generation).ok_or(Error::BUSY)?;
        let bottom = if strip.pin.is_some() { 1408 } else { 2*h };
        if !bytes.is_empty() && rail.is_none() {
            let n = (bytes.len() / (w as usize * 2)) as i32;
            if frames != 0 || y + n > bottom || y > strip.hi || y + n < strip.lo { return Err(WRONG) }
            to.target(STRIP);
            to.upload(&Rect::sized(0, y, w, n));
            to.0.extend(bytes.as_chunks().0.iter().map(|&word| u32::from_le_bytes(word)));
            strip.lo = strip.lo.min(y);
            strip.hi = strip.hi.max(y + n);
        } else if frames == 0 {
            // Сдвинуть запас, оставляя видимую часть на месте в самом окне.
            if y + h > bottom { return Err(WRONG) }
            let delta = y - strip.y;
            strip.lo = (strip.lo + delta).max(0);
            strip.hi = (strip.hi + delta).min(bottom);
            if delta != 0 {
                to.scroll(STRIP, strip.lo - delta, &Rect::new(0, strip.lo, w, strip.hi));
            }
            strip.y = y;
        } else {
            // Строки за неподвижной шапкой в кадре не читаются. При
            // обратном ходе первая нужная строка может совпадать с lo,
            // хотя начало виртуального кадра ещё левее границы запаса.
            let first = y + strip.band.map_or(0, |band| band.y0);
            if first < strip.lo || y + h > strip.hi { return Err(WRONG) }
            let frames = frames as i32;
            if rail.is_some() && strip.pin.is_some() { return Err(WRONG) }
            if let Some(band) = strip.band.or_else(|| rail.map(|_|self.screen)) {
                // Развёртка всё время читает холст окна. FLIP ждёт гашения
                // перед каждой копией. Полная лента остаётся для обратного хода.
                // Один FLIP на шаг независимо от числа прямоугольников.
                to.target(surface);
                let mut previous = strip.y;
                for step in 1..=frames {
                    let row = strip.y + (y - strip.y) * step / frames;
                    if previous != row || y == strip.y && step == frames {
                        to.flip(surface);
                        // Развёртка может догнать длинный COPY. Сначала
                        // меняем только бегунок. Ни одна копия документа
                        // не пересекает дорожку, даже на промежуточном кадре.
                        let (left,right)=(w-14,w-8);
                        if let Some((from,end,len,track,thumb)) = rail {
                            let t=from+(end-from)*step/frames;
                            to.clear(&Rect::sized(left,0,right-left,h),track);
                            to.clear(&Rect::sized(left,t,right-left,len),thumb);
                        }
                        let regions = if strip.count == 0 { core::slice::from_ref(&band) }
                            else { &strip.regions[..strip.count] };
                        for r in regions {
                            if rail.is_none() || r.x1 <= left || r.x0 >= right {
                                strip.copy_visible(to, row, r);
                                continue
                            }
                            if r.x0 < left {
                                strip.copy_visible(to, row, &Rect::new(r.x0,r.y0,left,r.y1));
                            }
                            if r.x1 > right {
                                strip.copy_visible(to, row, &Rect::new(right,r.y0,r.x1,r.y1));
                            }
                        }
                        previous = row;
                    }
                }
                to.flip(surface);
                strip.y = y;
                return Ok(token)
            }
            for step in 1..=frames {
                let top = strip.y + (y - strip.y) * step / frames;
                to.surface(VIEW, top as u32 * stride, RGB565, stride, FRAME);
                to.flip(VIEW);
                if !strip.showing && let Some((at,stride)) = strip.pin {
                    to.put([0x2200_0300 | 255 << 16, PIN_AT, two(at.x0,at.y0), two(at.width(),at.height()), stride]);
                    strip.showing = true;
                }
            }
            // Единственная копия за всё движение. Следующий вызов, смена
            // окна или появление меню видят уже конечную картинку.
            to.target(surface);
            to.rows(STRIP, y, &self.screen);
            to.flip(surface);
            strip.y = y;
        }
        Ok(token)
    }

    pub fn playing_video(&self) -> bool {
        self.movie.is_some()
    }

    fn stop_video(&mut self, window: u32) {
        if self.movie.take_if(|m| m.window == window).is_some() {
            // Снять плоскость до повторного использования памяти, даже если окно уже закрыто.
            if core::mem::take(&mut self.movie_lit) {
                self.commands.no_video();
            }
            self.changed = true;
        }
    }

    /// Плоскость выше всего стола. Нельзя накрыть ею меню, рамку или соседнее окно.
    fn video_place(&self, i: usize, at: Rect) -> Option<Rect> {
        let layer = &self.layers[i];
        let place = Rect::sized(layer.at.x0 + at.x0, layer.at.y0 + at.y0, at.width(), at.height());
        if self.asleep || layer.hidden || self.strip.is_some() || place.cut(&layer.at) != place || place.cut(&self.screen) != place
            || self.layers[i + 1..].iter().any(|l| !l.hidden && !l.outside().cut(&place).empty())
        {
            return None;
        }
        Some(place)
    }

    pub fn video_pending(&self, client: u32, window: u32) -> bool {
        self.movie.as_ref().is_some_and(|m| m.window == window && m.pending
            && self.his(client, window).is_ok_and(|i| self.video_place(i, m.at).is_some()))
    }

    pub fn video(&mut self, client: u32, window: u32, at: Rect, src: (i32, i32), bands: usize, size: usize, read: impl FnOnce(&mut [u8]) -> Result) -> Result {
        let i = self.his(client, window)?;
        if !self.layers[i].window() { return Err(WRONG) }
        if src == (0, 0) && size == 0 && bands == 0 {
            self.stop_video(window);
            return Ok(());
        }
        let (w, h) = src;
        if !(1..=640).contains(&w) || !(1..=480).contains(&h) || w > at.width() || h > at.height()
            || size % 4 != 0 {
            return Err(WRONG);
        }
        let blocks = bands == usize::MAX;
        if blocks {
            if w % 4 != 0 || size != (w as usize / 2) * (h as usize).next_multiple_of(4) {
                return Err(WRONG);
            }
        } else if bands != 0 {
            let tiles = bands * (w as usize / 16);
            if w % 16 != 0 || h as usize > bands * 8 || !(tiles..=tiles * 65).contains(&(size / 4)) {
                return Err(WRONG);
            }
        } else if size != ((w + 1) / 2 * h * 4) as usize {
            return Err(WRONG);
        }
        if self.movie.as_ref().is_some_and(|m| m.window != window) || self.video_place(i, at).is_none() {
            return Err(Error::BUSY);
        }
        let image = Rect::sized(0, 0, w, h);
        // Пока не получены все строки, состояние обоих буферов остаётся прежним.
        let mut input = self.movie.as_mut().map_or_else(Vec::new, |m| core::mem::take(&mut m.input));
        let n = size / 4;
        input.try_reserve_exact(n.saturating_sub(input.len())).map_err(|_| Error::NO_MEMORY)?;
        input.resize(n, 0);
        read(os::bytes_of_mut(&mut input))?;
        if self.movie.as_ref().is_none_or(|m| m.src != src || m.bands != bands) {
            self.stop_video(window);
            let (stride, one) = Self::measure(&image);
            let words = one * 2;
            // При нехватке памяти свой фон и панель можно рисовать по записи, не вытесняя чужих окон.
            let (memory, bare) = self.free_memory(words, &[], false).map(|p| (p, false)).or_else(|why| {
                if self.layers[i].record.lost() { return Err(why) }
                let memory = self.free_memory(words, &[window], false)?;
                Ok((memory, true))
            })?;
            if bare { self.bare(window) }
            let buffers = Canvas { surface: VIDEO, memory, stride, words };
            self.movie = Some(Movie { window, at, src, buffers, front: 0, pending: false, bands, frames: [Vec::new(), Vec::new()], input: Vec::new() });
        }
        let m = self.movie.as_mut().unwrap();
        let base = m.buffers.memory + (1 - m.front) * (m.buffers.words / 2);
        if blocks {
            // Читается весь кадр. Прежние полукадры и дополнительная копия
            // в SDRAM не нужны. Неполную последнюю полосу обрежет TARGET.
            self.commands.0.try_reserve_exact(input.len() + 8).map_err(|_| Error::NO_MEMORY)?;
            self.commands.surface(VIDEO, base, RGB565, m.buffers.stride, src);
            self.commands.target(VIDEO);
            self.commands.put([0x1300_0000, 0, crate::commands::two(w, (h + 3) & !3)]);
            self.commands.0.extend_from_slice(&input);
            m.input = input;
            m.at = at;
            m.pending = true;
            self.changed = true;
            return Ok(());
        }
        let seed = m.front == 0 && m.frames.iter().all(Vec::is_empty);
        let back = &mut m.frames[(1 - m.front) as usize];
        let start = self.commands.0.len();
        self.commands.surface(VIDEO, base, RGB565, m.buffers.stride, src);
        self.commands.target(VIDEO);
        let written = if bands == 0 {
            self.commands.video_pixels(&image, &input, back)
        } else {
            self.commands.video_tiles(VIDEO, &image, bands, &input, back)
        };
        if let Err(why) = written {
            self.commands.0.truncate(start);
            return Err(why);
        }
        m.input = core::mem::replace(back, input);
        // Пока первая картинка ещё не показана, Tang может сам заполнить
        // вторую половину. Тогда после пуска звука уже не надо передавать
        // повторно весь фон. Для отображаемой половины это делать нельзя.
        let [other, first] = &mut m.frames;
        if seed && other.try_reserve_exact(first.len()).is_ok() {
            other.extend_from_slice(first);
            self.commands.surface(VIDEO_SEED, m.buffers.memory, RGB565, m.buffers.stride, src);
            self.commands.target(VIDEO_SEED);
            self.commands.copy(VIDEO, &image);
            self.commands.target(VIDEO);
        }
        m.at = at;
        m.pending = true;
        self.changed = true;
        Ok(())
    }

    pub fn video_mark(&mut self, client: u32, number: u32, last: bool) -> Result<u32> {
        let i = self.his(client, number)?;
        let layer = &mut self.layers[i];
        layer.video_pending |= last && !layer.hidden;
        Ok(layer.video_shown)
    }

    pub fn draw(&mut self, client: u32, number: u32, steps: &[u8]) -> Result {
        let i = self.his(client, number)?;
        let layer = &self.layers[i];
        let (at, hidden, window) = (layer.at, layer.hidden, layer.window());
        let inside = Rect::sized(0, 0, at.width(), at.height());
        let surface = layer.canvas.as_ref().map(|canvas| canvas.surface);
        if surface.is_none() && !window {
            return Err(WRONG); // лист без картинки рисуют целиком, вызовом SCREEN_SHOW
        }
        let read = steps::read(steps, Some((at.width(), at.height())))?;
        if let Some(surface) = surface {
            self.commands.target(surface);
        }
        let (mut changed, mut rest, mut nowhere) = (Stale::new(), steps, Commands::default());
        let mut clip = inside;
        for step in &read {
            // Сам шаг, как его прислали: он пойдёт в запись окна.
            let (bytes, after) = rest.split_at(usize::from(u16::from_le_bytes([rest[0], rest[1]])));
            rest = after;
            if let Step::Clip { place } = step {
                let seen = place.cut(&inside);
                clip = if place.empty() {
                    inside
                } else if seen.empty() {
                    Rect::default()
                } else {
                    seen
                };
                if surface.is_some() {
                    self.commands.clip(&clip);
                }
                continue;
            }
            // У окна без картинки рисовать некуда: узнаём только место шага, а на экран он попадёт из записи.
            let exact = matches!(step, Step::Pixels { .. }) && clip != inside; // готовые точки не обрезаем
            let place = if surface.is_some() {
                if exact {
                    self.commands.clip(&inside);
                }
                let place = step.draw(&mut self.commands, 0, 0);
                if exact {
                    self.commands.clip(&clip);
                }
                place
            } else {
                nowhere.0.clear();
                step.draw(&mut nowhere, 0, 0)
            };
            let place = place.cut(if exact { &inside } else { &clip });
            if window {
                let layer = &mut self.layers[i];
                let had = !layer.record.lost();
                layer.record.add(step, place, &inside, bytes, clip != inside, surface.is_none());
                if had && surface.is_none() && layer.record.lost() {
                    os::error!("no memory to keep the picture of window {}: it stays empty until it is drawn again", layer.number);
                }
            }
            changed.add(place);
        }
        if !hidden && !self.behind_strip(i) {
            // При PAN развёртка уже читает этот холст. Обновление глобуса
            // над документом или текста внутри плашки не меняет ленту.
            let parts = changed.take();
            let kept = self.strip.as_ref().is_some_and(|s| s.window == number && s.count == 0
                && s.band.is_some_and(|band| parts.iter().all(|p|
                    p.cut(&band).empty() || s.badge.is_some_and(|b| p.cut(&b) == *p))));
            if !kept {
                parts.iter().for_each(|part| self.spoil(part.moved(at.x0, at.y0)));
            }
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
        let same_area = layer.notice.is_some() && layer.at == at;
        if same_area && layer.notice.as_deref() == Some(steps) { return Ok(()) }
        layer.notice = None;
        if layer.floor > SCREEN_FLOOR_FULL as i32 && layer.floor < SCREEN_FLOOR_MENU as i32
            && self.shell.as_ref().is_some_and(|s| s.0 == client) && steps.len() <= 16384 {
            let mut data = Vec::new();
            if data.try_reserve_exact(steps.len()).is_ok() {
                data.extend_from_slice(steps);
                layer.notice = Some(data);
            }
        }
        let was = core::mem::replace(&mut layer.at, at);
        let old = core::mem::replace(&mut layer.drawing, fresh);
        // Часы рабочего стола продолжают идти под полноэкранным окном.
        // Свежий рисунок уже записан, видимая часть экрана не изменилась.
        if self.behind_strip(i) { return Ok(()) }
        if was == at {
            let parts = old.differs(&self.layers[i].drawing);
            if self.layers[i].notice.is_some() {
                // Пока границы листа те же, движущаяся полоска не должна
                // очищать всю плашку и заставлять Tang повторять её тень.
                let dirty = if same_area { parts.iter().copied().reduce(|a,b| a.with(&b)) } else { None };
                if self.refresh_notice(dirty) { return Ok(()) }
            }
            parts.iter().for_each(|part| self.spoil(part.cut(&at)));
        } else {
            if self.layers[i].notice.is_some() && self.refresh_notice(None) { return Ok(()) }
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
    /// Клавиши — этому листу, пока он открыт; 0 — снова окнам. `leaves` — его можно бросить ради Alt + Tab.
    pub fn keys(&mut self, client: u32, number: u32, leaves: bool) -> Result {
        self.calling = false;
        if number != 0 {
            self.typed = Some(self.layers[self.his(client, number)?].number);
            self.leaves = leaves;
        } else if self.layer(self.typed).is_some_and(|layer| layer.client == client) {
            self.typed = None;
        }
        self.tell_tongue(); // пока печатали в лист, язык могли сменить — окно об этом ещё не знает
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
        if self.room != was {
            self.keep_clear(was);
        }
        Ok(self.room != was)
    }
    /// Панели встали иначе: окна, которые прежде помещались на свободном месте целиком, отодвигаются из-под них. Окно, наполовину уведённое
    /// за край рукой, там и остаётся — но заголовок и у него не под панелью: за него окно берут мышью.
    fn keep_clear(&mut self, was: Rect) {
        let room = self.room;
        let moves: Vec<(u32, Rect)> = self
            .windows()
            .filter(|window| window.framed())
            .map(|window| {
                let (at, whole) = (window.at, window.at.wider(BORDER, BAR, BORDER, BORDER));
                let (mut x, mut y) = (at.x0, at.y0);
                if whole.x0 >= was.x0 && whole.x1 <= was.x1 {
                    x = x.min(room.x1 - BORDER - at.width()).max(room.x0 + BORDER);
                }
                if whole.y1 <= was.y1 {
                    y = y.min(room.y1 - BORDER - at.height());
                }
                (window.number, Rect::sized(x, y.max(room.y0 + BAR), at.width(), at.height()))
            })
            .collect();
        for (number, at) in moves {
            let Some(i) = self.index(number).filter(|&i| self.layers[i].at != at) else { continue };
            self.spoil_layer(number);
            (self.layers[i].at, self.layers[i].rough) = (at, true); // рамка нарисована на прежнем месте
            self.spoil_layer(number);
        }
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
        let full = matches!(layer.kind, Kind::Full { .. }) || self.full();
        layer.floor = if full { SCREEN_FLOOR_FULL as i32 } else { 0 };
        self.lifts += 1;
        layer.rank = self.lifts;
        self.put(layer);
    }
    /// Видно ли приложение на весь экран.
    fn full(&self) -> bool {
        self.layers.iter().any(|layer| matches!(layer.kind, Kind::Full { .. }) && !layer.hidden)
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
        if ahead.is_some() {
            self.aside.clear(); // выбрали окно — остальные остаются свёрнутыми
        }
        if was != ahead {
            self.tell_tongue();
        }
        self.restless = true; // окно свернули или убрали клавишами — указатель стоит, а под ним уже другое
        self.tell_shell(SCREEN_EV_WINDOWS, [0; 3]);
    }
    /// Окно наверх, и клавиши — ему. `any` — можно и чужое.
    pub fn raise(&mut self, client: u32, any: bool, number: u32) -> Result {
        let i = self.window(number)?;
        if !any && self.layers[i].client != client {
            return Err(WRONG);
        }
        if self.front != Some(number) {
            if core::mem::take(&mut self.layers[i].hidden) {
                self.layers[i].post(SCREEN_EV_SHOWN, 1, 0, 0);
            }
            self.lift(number);
            // Окно вышло вперёд: с ним работают, и картинка в памяти Tang нужна ему больше, чем тем, что ниже.
            self.regain(number, Push::All);
            self.spoil_layer(number);
            self.settle();
        }
        Ok(())
    }
    /// Новый заголовок: в браузере открылась другая страница. Значок в нём не назван — остаётся прежний.
    pub fn title(&mut self, client: u32, number: u32, title: &str) -> Result {
        let i = self.window(number)?;
        let layer = &mut self.layers[i];
        if layer.client != client {
            return Err(WRONG);
        }
        let (icon, title) = title.split_once('\t').unwrap_or((&layer.icon[..], title));
        if (icon, title) == (&layer.icon[..], &layer.title[..]) {
            return Ok(());
        }
        (layer.icon, layer.title) = (icon.into(), title.into());
        self.frame(i);
        if !self.layers[i].hidden {
            self.spoil(self.layers[i].outside());
        }
        self.tell_shell(SCREEN_EV_WINDOWS, [0; 3]);
        Ok(())
    }
    /// Alt + Tab или колесо с клавишей Windows: на `by` задач дальше по кругу, меньше нуля — назад. Открыта плита — громкость, погода, «Пуск»:
    /// уходим от неё, а оболочка по клавише `key` её закроет. Окон нет — идти некуда, и плита остаётся.
    fn walk(&mut self, by: i32, [key, sign, time]: [u32; 3]) {
        if self.windows().next().is_none() {
            return;
        }
        if let Some(sheet) = self.typed.take() {
            if let Some(layer) = self.layer(Some(sheet)) {
                layer.post(SCREEN_EV_KEY, key, sign, time);
            }
            self.tell_tongue();
        }
        self.next_task(by);
    }
    /// Можно ли сейчас уйти к другой задаче. Вопрос, на который надо ответить, не бросают.
    fn walks(&self) -> bool {
        self.typed.is_none() || self.leaves
    }
    /// Следующая задача по кругу. Круг начинается с окна, с которым работают, за ним — окна под ним,
    /// свёрнутые, а последним — рабочий стол: он тоже задача, и есть всегда (решение пользователя 28.12.2026). Держат Alt или отпускают
    /// его после каждого нажатия — всё равно: круг помнится, пока вперёд не вышло что-то другое. Начинать его заново с каждым нажатием
    /// Alt нельзя: тогда оно водило бы только между двумя последними окнами, и до стола очередь не доходила бы.
    fn next_task(&mut self, by: i32) {
        let whole = self.round.len() == self.windows().count() + 1 && self.round.iter().flatten().all(|&number| self.index(number).is_some());
        if !whole || self.round.get(self.turn) != Some(&self.front) {
            self.gather_tasks();
        } else if self.rested {
            self.stood = self.standing();
        }
        self.rested = false;
        // Круг — это хотя бы одно окно и стол. Колесо могло крутануться сразу на весь круг: тогда всё остаётся как есть.
        let turn = (self.turn as i32 + by).rem_euclid(self.round.len() as i32) as usize;
        if turn == self.turn {
            return;
        }
        self.turn = turn;
        // Прошлая задача только промелькнула: окна — на прежние места, как стояли.
        if let Some(front) = self.front {
            self.spoil_layer(front);
        }
        for Stood { number, floor, rank, hidden } in self.stood.clone() {
            let Some(i) = self.index(number) else { continue };
            let mut layer = self.layers.remove(i);
            let changed = core::mem::replace(&mut layer.hidden, hidden) != hidden;
            (layer.floor, layer.rank) = (floor, rank);
            self.put(layer);
            if changed {
                self.shown(number, !hidden);
            }
        }
        match self.round[self.turn] {
            Some(number) => drop(self.raise(0, true, number)),
            None => {
                self.aside = self.windows().filter(|window| !window.hidden).map(|window| window.number).collect();
                for number in self.aside.clone() {
                    if let Some(i) = self.index(number) {
                        self.layers[i].hidden = true;
                        self.shown(number, false);
                    }
                }
                self.settle();
            }
        }
    }
    /// Собрать круг задач: сначала окна, которые видно, сверху вниз, потом свёрнутые, потом рабочий стол. Если сейчас виден он, то он
    /// первый, а окна, которые он убрал, считаются открытыми: они вернутся.
    fn gather_tasks(&mut self) {
        let stood = self.standing();
        let part = |hidden: bool| stood.iter().rev().filter(move |window| window.hidden == hidden).map(|window| Some(window.number));
        let mut round: Vec<Option<u32>> = part(false).chain(part(true)).collect();
        round.insert(if self.front.is_some() { round.len() } else { 0 }, None);
        (self.round, self.turn, self.stood) = (round, 0, stood);
    }
    /// Как окна стоят сейчас, снизу вверх. Убранные рабочим столом считаются открытыми.
    fn standing(&self) -> Vec<Stood> {
        let hidden = |window: &Layer| window.hidden && !self.aside.contains(&window.number);
        self.windows().map(|window| Stood { number: window.number, floor: window.floor, rank: window.rank, hidden: hidden(window) }).collect()
    }
    /// Окно появилось на экране или ушло с него: место рисуем заново, программе говорим.
    fn shown(&mut self, number: u32, shown: bool) {
        if shown {
            self.regain(number, Push::All);
        }
        self.spoil_layer(number);
        if let Some(layer) = self.layer(Some(number)) {
            layer.post(SCREEN_EV_SHOWN, u32::from(shown), 0, 0);
        }
    }
    pub fn hide(&mut self, number: u32) -> Result {
        let i = self.window(number)?;
        if !self.layers[i].hidden {
            self.spoil_layer(number);
            self.layers[i].hidden = true;
            self.layers[i].post(SCREEN_EV_SHOWN, 0, 0, 0);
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
    /// Окно под этим номером по счёту, снизу вверх: его номер, признаки, заголовок — тоже со значком, если окно его назвало.
    pub fn list(&self, index: u32) -> Result<(u32, u32, u32, String)> {
        let window = self.windows().nth(index as usize).ok_or(Error::NOT_FOUND)?;
        let front = if self.front == Some(window.number) { SCREEN_FRONT } else { 0 };
        let title = if window.icon.is_empty() { window.title.clone() } else { [window.icon.as_str(), &window.title].join("\t") };
        Ok((window.number, front | if window.hidden { SCREEN_HIDDEN } else { 0 }, two(window.at.x0, window.at.y0), title))
    }

    // ---- События ----

    fn tell_shell(&mut self, code: u32, [a, b, c]: [u32; 3]) {
        if let Some((_, port)) = &mut self.shell {
            // «Пуск» или меню. Клавиши переходят оболочке, только если зов до неё дойдёт: иначе печатать стало бы некуда.
            self.calling |= port.post(code, [a, b, c, 0]) && !matches!(code, SCREEN_EV_WINDOWS | SCREEN_EV_HINT);
        }
    }
    /// Отдать то, что окна и оболочка не успели забрать. `true` — кто-то ещё не забрал.
    pub fn deliver(&mut self) -> bool {
        let mut late = self.shell.as_mut().is_some_and(|(_, port)| port.flush());
        for port in self.layers.iter_mut().filter_map(|layer| layer.port.as_mut()) {
            late |= port.get_mut().flush();
        }
        late
    }
    /// Меню просят над окном: `place` — где на экране, `spot` — где в самом окне, `inside` — внутри рамки.
    fn ask_menu(&mut self, number: u32, place: u32, spot: u32, inside: bool, time: u32) {
        let asked = inside && self.layer(Some(number)).is_some_and(Layer::menus);
        self.tell_shell(SCREEN_EV_MENU, [place, number, u32::from(asked) | u32::from(spot == u32::MAX) << 1]);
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
        let mut hint = None; // указатель встал на крестик окна или ушёл с него: об этом узнает оболочка
        for i in 0..self.layers.len() {
            let layer = &mut self.layers[i];
            let number = Some(layer.number);
            let hot = number == under && zone == Zone::Cross && (self.crossed.is_none() || self.crossed == number);
            if layer.framed() && layer.hot != hot {
                hint = Some((layer.number, hot)).filter(|_| hot || hint.is_none());
                layer.hot = hot;
                let cross = layer.cross();
                self.frame(i);
                self.spoil(cross);
            }
        }
        // Подсказку «Закрыть — Alt+F4» рисует оболочка: у неё и слова на нужном языке, и подсказки всех остальных кнопок.
        if let Some((number, hot)) = hint {
            self.tell_shell(SCREEN_EV_HINT, [two(self.x, self.y), number, if hot { SCREEN_HINT_CLOSE } else { 0 }]);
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

    /// Где указатель на экране.
    pub fn pointer_at(&self) -> (i32, i32) {
        (self.x, self.y)
    }
    /// Язык сменили: окно впереди его запомнит.
    pub fn language(&mut self, language: u32) {
        if let Some(i) = self.front.and_then(|number| self.index(number)) {
            self.layers[i].language = Some(language);
        }
    }
    /// Каким языком печатают и сколько их выбрано. Пишут об этом сами поля ввода: у правого края.
    pub fn tongue(&mut self, tongue: [u32; 3]) {
        self.tongue = tongue;
        self.tell_tongue();
    }
    /// Сказать о языке тому, кому идут клавиши. Остальные узнают, когда клавиши достанутся им.
    fn tell_tongue(&self) {
        let [low, high, count] = self.tongue;
        if count != 0
            && let Some(layer) = self.layer(self.typed.or(self.front))
        {
            layer.post(SCREEN_EV_LANGUAGE, low, high, count);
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

    /// Мышь: сдвиг уже в точках экрана или готовое место. Кнопки — все, что нажаты сейчас, на всех мышах вместе.
    pub fn mouse(&mut self, Move { by: (dx, dy), to, mut wheel, mut lines, buttons }: Move, time: u32) {
        let (width, height) = self.size();
        if width == 0 {
            return;
        }
        if !self.seen {
            (self.seen, self.moved) = (true, true);
            (self.x, self.y) = (width / 2, height / 2);
        }
        let was = (self.x, self.y);
        let (x, y) = to.map_or((self.x + dx, self.y + dy), |(x, y)| (x * width >> 16, y * height >> 16));
        (self.x, self.y) = (x.clamp(0, width - 1), y.clamp(0, height - 1));
        let moved = was != (self.x, self.y);
        self.moved |= moved;
        let (left, right) = (1, 2);
        let changed = (buttons ^ self.buttons) & 0x7F;
        let pressed = changed & buttons;
        self.buttons = buttons;
        if self.win && wheel != 0 {
            // Клавиша Windows и колесо — то же, что Alt + Tab (решение пользователя 31.12.2026): на себя — следующая задача, от себя — предыдущая.
            // Окну под указателем такое колесо не достаётся, а «Пуск», когда клавишу отпустят, не откроется. Окно тащат или выделяют в нём — не до задач.
            self.alone = false;
            if self.dragged.is_none() && self.held.is_none() && self.walks() {
                self.walk(-wheel, [INPUT_KEY_TAB | INPUT_ALT | INPUT_PRESSED, 0, time]);
            }
            (wheel, lines) = (0, 0);
        }
        if let Some(number) = self.dragged {
            self.drag(number);
            if buttons & left == 0 {
                self.dragged = None;
                self.changed |= self.lit; // плоскость гаснет вместе с кадром, где окно уже нарисовано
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
        let (at, asks) = self.layer(under).map_or_default(|layer| (layer.at, layer.asks()));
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
                if asks && pressed & right != 0 {
                    self.ask_menu(number, place, spot, zone == Zone::Inside, time);
                } else if zone == Zone::Inside {
                    self.held = under;
                } else if pressed & left != 0 && zone == Zone::Cross {
                    self.crossed = under;
                } else if pressed & left != 0 {
                    (self.dragged, self.grip, self.glides) = (under, grip, false);
                }
            } else if pressed & right != 0 {
                self.tell_shell(SCREEN_EV_MENU, [place, 0, 0]);
            }
        }
        self.aim(time);
        if zone == Zone::Inside
            && (moved || changed != 0 || wheel != 0)
            && !(asks && changed & right != 0)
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
    /// События мыши потерялись: что нажато, неизвестно. Начатое — перетаскивание, щелчок, крестик — бросаем, не доводя до конца. Окну, которое видело
    /// нажатие, говорим, что кнопки уже отпущены, но не то, что их отпустили сейчас: щелчком это не станет.
    pub fn let_go(&mut self) {
        let held = self.held.take();
        if self.dragged.take().is_some() {
            self.changed |= self.lit;
        }
        (self.crossed, self.click, self.buttons) = (None, None, 0);
        if let Some(layer) = self.layer(held) {
            let spot = two(self.x - layer.at.x0, self.y - layer.at.y0);
            layer.post(SCREEN_EV_MOUSE, spot, 0, 0);
        }
        self.moved = true;
    }
    fn drag(&mut self, number: u32) {
        let Some(i) = self.index(number) else { return };
        let (at, (width, height)) = (self.layers[i].at, self.size());
        // За край можно увести почти всё окно, но не заголовок: за него его вернут.
        let x = (self.x - self.grip.0).max(80 - at.width()).min(width - 80);
        let y = (self.y - self.grip.1).max(self.room.y0 + BAR).min(height - 8);
        if (x, y) != (at.x0, at.y0) {
            self.spoil_layer(number);
            (self.layers[i].at, self.layers[i].rough, self.glides) = (Rect::sized(x, y, at.width(), at.height()), true, true);
            self.spoil_layer(number);
        }
    }

    /// Нажать и отпустить правую кнопку мыши там, где стоит указатель: всё, что умеет правая кнопка, случится само.
    fn right_click(&mut self, time: u32) {
        let held = self.buttons;
        for buttons in [held | 2, held & !2] {
            self.mouse(Move { buttons, ..Move::default() }, time);
        }
    }
    pub fn key(&mut self, key: u32, sign: u32, time: u32) {
        let (code, down) = (key & INPUT_KEY_CODE, key & INPUT_PRESSED != 0);
        let (fresh, alt) = (down && key & INPUT_REPEATED == 0, key & INPUT_ALT != 0);
        // Клавиша Windows сама по себе — «Пуск»; вместе с другой — сочетание. Поэтому решаем, когда её отпустили.
        if matches!(code, INPUT_KEY_LEFT_GUI | INPUT_KEY_RIGHT_GUI) {
            self.alone |= fresh;
            self.win = down || key & INPUT_GUI != 0; // отпустили одну, а другую ещё держат
            self.rested |= !self.win; // задача выбрана
            if !down && core::mem::take(&mut self.alone) {
                self.tell_shell(SCREEN_EV_START, [0; 3]);
            }
            return;
        }
        self.alone &= !down;
        self.win = key & INPUT_GUI != 0;
        // Правый Alt (AltGr) сам по себе — то же, что правая кнопка мыши: меню того, что под указателем (решение пользователя
        // 27.12.2026). Вместе с другой клавишей он, как и раньше, даёт третий знак раскладки (@, €), поэтому решаем, когда его
        // отпустили: нажали и отпустили, ничего больше не тронув, — меню. Пока человек набирает текст в поле, меню не выскакивает.
        if code == INPUT_KEY_RIGHT_ALT {
            self.alone_alt |= fresh;
            if !down && core::mem::take(&mut self.alone_alt) && self.typed.is_none() {
                self.right_click(time);
            }
        } else {
            self.alone_alt &= !down;
        }
        if !alt && !self.win || (code == INPUT_KEY_LEFT_ALT && !down) {
            self.rested = true; // Alt отпустили — задача выбрана
        }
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
            // Win + стрелка вниз — свернуть верхнее окно: клавиша пункта «Свернуть» в меню окна.
            INPUT_KEY_DOWN if key & INPUT_GUI != 0 && self.typed.is_none() => {
                if let (true, Some(front)) = (fresh, self.front) {
                    let _ = self.hide(front);
                }
            }
            INPUT_KEY_TAB if alt && self.walks() => {
                if down {
                    self.walk(if key & INPUT_SHIFT != 0 { -1 } else { 1 }, [key, sign, time]);
                }
            }
            INPUT_KEY_MENU if self.typed.is_none() => {
                let front = self.layer(self.front).map(|layer| (layer.number, layer.asks(), two(layer.at.x0, layer.at.y0)));
                match front {
                    _ if !fresh => {}
                    Some((number, true, corner)) => self.ask_menu(number, corner, u32::MAX, true, time),
                    other => self.tell_shell(SCREEN_EV_MENU, [two(self.screen.x1 / 2, self.screen.y1 / 2), other.map_or(0, |front| front.0), 0]),
                }
            }
            _ => match &mut self.shell {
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

    /// SCREEN_PAN выдаётся только верхнему непрозрачному окну размером
    /// с экран. Оба фона при этом уже помечены устаревшими целиком.
    fn behind_strip(&self, i: usize) -> bool {
        self.strip.is_some_and(|s| self.front == Some(s.window)
            && self.index(s.window).is_some_and(|j| j > i && !self.layers[j].hidden
                && self.layers[j].at == self.screen))
    }
    /// Это место устарело.
    fn spoil(&mut self, part: Rect) {
        let part = part.cut(&self.screen);
        if !part.empty() {
            // Обычная композиция снимет временный слой вместе с FLIP.
            if self.strip.take().is_some_and(|s| s.showing) || self.notice.is_some() {
                // После PAN развёртка читает холст окна. Оба кадра свободны,
                // но в хвосте второго до FLIP ещё читается плоскость PIN.
                self.back = 0;
                self.lit = true;
            }
            self.stale.iter_mut().for_each(|stale| stale.add(part));
            self.changed = true;
        }
    }
    fn spoil_layer(&mut self, number: u32) {
        if let Some(i) = self.index(number) {
            self.spoil(self.layers[i].outside());
        }
    }
    /// Подвинуть указатель, не дожидаясь кадра.
    pub fn point(&mut self) {
        if self.seen && !self.asleep && core::mem::take(&mut self.moved) {
            self.show_pointer();
        }
    }
    fn show_pointer(&mut self) {
        let (side, tip) = (self.pointer.side(), TIPS[self.shape]);
        let (left, top) = (self.x - tip.0 * side / ARROW, self.y - tip.1 * side / ARROW);
        let seen = Rect::sized(left, top, side, side).cut(&self.screen);
        let start = POINTERS_AT + self.shape as u32 * POINTER_WORDS + ((seen.y0 - top) * POINTER_SIDE + seen.x0 - left) as u32;
        self.commands.pointer(&seen, start, POINTER_SIDE as u32);
    }
    /// Что показать плоскостью: слой, который тащат, и место экрана. Поверх него может лежать панель или лист: плоскость закрыла бы их,
    /// поэтому берём ту часть окна, над которой никого нет. Остальное рисуется в кадр, как всегда.
    fn plane(&self) -> Option<(usize, Rect)> {
        /// Шире плоскость не делаем, точек: ядро должно успеть прочитать за время одной строки и кадр, и её, и указатель.
        const WIDEST: i32 = 896;
        /// Мельче этого — не стоит.
        const LEAST: i32 = 64;
        let i = self.index(self.dragged.filter(|_| self.glides && !self.asleep)?)?;
        self.layers[i].canvas.as_ref().filter(|_| !self.layers[i].hidden)?;
        let mut seen = self.layers[i].at.cut(&self.screen);
        for above in self.layers[i + 1..].iter().filter(|layer| !layer.hidden) {
            let taken = above.outside().cut(&seen);
            if !taken.empty() {
                seen = seen.around(&taken).into_iter().filter(|part| !part.empty()).max_by_key(Rect::area)?;
            }
        }
        seen.x1 = seen.x1.min(seen.x0 + WIDEST);
        (seen.width() >= LEAST && seen.height() >= LEAST).then_some((i, seen))
    }
    /// Привести монитор в согласие со столом. `true` — команды есть: следующий раз — когда ускоритель их исполнит.
    pub fn paint(&mut self) -> bool {
        if core::mem::take(&mut self.restless) && self.seen {
            self.aim(0); // под стоящим указателем теперь может быть другое
        }
        let (changed, moved) = (core::mem::take(&mut self.changed), core::mem::take(&mut self.moved));
        if changed {
            for i in 0..self.layers.len() {
                if self.layers[i].rough {
                    self.frame(i);
                }
            }
            let movie = self.movie.as_ref().and_then(|m| {
                let i = self.index(m.window)?;
                self.video_place(i, m.at).map(|seen| (i, seen))
            });
            let plane = if movie.is_none() { self.plane() } else { None };
            self.commands.target(self.back as u32);
            let (layers, wall) = if self.asleep { (&[][..], 0) } else { (&self.layers[..], self.look().wall) };
            let mut later = Vec::new(); // под плоскостью не рисуем: этого всё равно не видно
            for part in self.stale[self.back].take() {
                let under = plane.map_or_default(|(_, seen)| seen.cut(&part));
                if under.empty() {
                    compose(&mut self.commands, layers, &part, layers.len(), wall);
                    continue;
                }
                later.push(under);
                part.around(&under).iter().for_each(|rest| compose(&mut self.commands, layers, rest, layers.len(), wall));
            }
            later.into_iter().for_each(|part| self.stale[self.back].add(part));
            self.commands.flip(self.back as u32); // ускоритель ждёт гашения: дальше он уже рисует в тот кадр, который погас
            for layer in &mut self.layers {
                if core::mem::take(&mut layer.video_pending) && !layer.hidden && !self.asleep {
                    layer.video_shown = layer.video_shown.wrapping_add(1);
                }
            }
            self.back ^= 1;
            // Плоскость сменится в том же гашении, что и кадр.
            if let Some((layer, seen)) = plane.map(|(i, seen)| (&self.layers[i], seen))
                && let Some(canvas) = &layer.canvas
            {
                self.commands.plane(canvas.memory, canvas.stride, &layer.at, &seen);
            } else if self.lit {
                self.commands.no_plane();
            }
            self.lit = plane.is_some();
            self.notice = None;
            if let Some((i, at)) = movie && let Some(m) = &mut self.movie {
                if core::mem::take(&mut m.pending) {
                    m.front ^= 1;
                    self.layers[i].video_shown = self.layers[i].video_shown.wrapping_add(1);
                }
                let memory = m.buffers.memory + m.front * (m.buffers.words / 2);
                self.commands.video(memory, m.buffers.stride, m.src, at);
            } else if self.movie_lit {
                self.commands.no_video();
            }
            self.movie_lit = movie.is_some();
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
    let solid = |layer: &Layer| !layer.hidden && layer.solid() && !layer.at.cut(part).empty();
    let Some(i) = layers[..below].iter().rposition(solid) else {
        to.clip(part);
        to.fill(part, wall);
        return draw(to, layers, part, 0, false, wall);
    };
    let here = layers[i].at.cut(part);
    to.clip(&here);
    draw(to, layers, &here, i, true, wall);
    for rest in part.around(&here) {
        compose(to, layers, &rest, i, wall);
    }
}
/// Слои от `from` вверх. `covered` — нижний из них закрывает всё место целиком.
fn draw(to: &mut Commands, layers: &[Layer], part: &Rect, from: usize, covered: bool, wall: u32) {
    for (i, layer) in layers.iter().enumerate().skip(from) {
        if layer.hidden || layer.outside().cut(part).empty() {
            continue;
        }
        if !(covered && i == from) {
            layer.drawing.draw(to, &if layer.kind == Kind::Sheet { part.cut(&layer.at) } else { *part });
        }
        let seen = layer.at.cut(part);
        if seen.empty() {
            continue;
        }
        if let Some(canvas) = &layer.canvas {
            to.copy(canvas.surface, &layer.at);
        } else if layer.window() {
            // Окно без картинки в памяти Tang рисуется по своей записи — в пределах самого окна.
            to.clip(&seen);
            layer.record.draw(to, &layer.at, &seen, wall);
            to.clip(part);
        }
    }
}
