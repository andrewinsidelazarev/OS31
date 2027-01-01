//! Раскладка: где на странице стоит каждый элемент и какого он размера.
//!
//! У каждого видимого элемента есть КОРОБКА: содержимое, вокруг него поля (padding), рамка (border) и отступы (margin). Коробки
//! строятся по дереву страницы (`build.rs`) и вкладываются друг в друга. Как коробка раскладывает своё содержимое, зависит от её рода:
//!
//! | Файл | Что раскладывает |
//! |---|---|
//! | `block.rs` | коробки столбиком, плавающие картинки, размеры |
//! | `inline.rs` | текст и всё, что стоит в строках |
//! | `flex.rs` | гибкие ряды и столбцы (`display: flex`) |
//! | `grid.rs` | сетки (`display: grid`) |
//! | `table.rs` | таблицы |
//! | `place.rs` | то, что вынуто из потока (`position: absolute`), и вопросы «где это на экране?» |
//!
//! Место коробки записано относительно коробки-родителя: подвинули родителя — всё внутри подвинулось само. Коробка помнит, для какого
//! места её раскладывали; если место то же, а внутри ничего не менялось, работа не повторяется.
use crate::{
    css::{
        props::{self, Prop, p},
        sheet::View,
        style::Style,
        value::Val,
        word::{Word, w},
    },
    dom::{Dom, Id},
    font::Fonts,
};
use alloc::{boxed::Box, rc::Rc, string::String, vec::Vec};

pub mod block;
pub mod build;
pub mod flex;
pub mod grid;
pub mod inline;
pub mod place;
pub mod table;
mod window;

pub type At = u32;
/// Род коробки: как она обращается с содержимым.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sort {
    Block,
    Flex,
    Grid,
    Table,
    Caption,
    /// Группа строк таблицы, строка, ячейка, описание столбцов.
    Group,
    Row,
    Cell,
    Column,
    /// Содержимое рисует не раскладка: картинка, SVG, поле ввода.
    Image,
}
/// Как коробка стоит у родителя.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role {
    /// По порядку, одна за другой.
    Flow,
    /// Прижата к краю, остальное её обтекает.
    Float,
    /// Вынута из потока.
    Away,
    /// Стоит в строке, как большая буква.
    Atom,
}
/// Чей это кусок: сам элемент, то, что приписано ему стилем, или безымянная обёртка вокруг строк.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Part {
    Own,
    Before,
    After,
    Nameless,
}
/// Собственный размер картинки; чего нет — неизвестно.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Natural {
    pub width: Option<f32>,
    pub height: Option<f32>,
    /// Ширина, делённая на высоту.
    pub ratio: Option<f32>,
    /// Поля ввода: насколько линия букв ниже середины.
    pub base: Option<f32>,
}
/// Место, которое даёт коробке родитель.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Space {
    /// Ширина содержимого родителя: от неё считаются проценты.
    pub width: f32,
    /// Высота содержимого родителя, если она известна заранее.
    pub height: Option<f32>,
    /// Размеры, которые родитель уже решил (вместе с рамкой).
    pub fixed_w: Option<f32>,
    pub fixed_h: Option<f32>,
    /// Без названной ширины занимать не всё место, а сколько нужно содержимому.
    pub shrink: bool,
}
/// Число или «неизвестно» — в четырёх байтах вместо восьми: «неизвестно» записано числом, которого у размеров не бывает. Коробок на
/// странице тысячи, поэтому хранятся такие места плотно, а считают с ними как с обычным `Option`.
#[derive(Clone, Copy)]
pub struct Maybe(f32);
impl Maybe {
    pub const NONE: Maybe = Maybe(f32::NAN);
    pub fn get(self) -> Option<f32> {
        if self.0.is_nan() { None } else { Some(self.0) }
    }
}
impl From<Option<f32>> for Maybe {
    fn from(value: Option<f32>) -> Maybe {
        value.map_or(Maybe::NONE, Maybe)
    }
}
/// Место, для которого коробку раскладывали. Самих чисел не храним, только сумму из них: таких мест у каждой коробки три, а сравнивают
/// их лишь на равенство. Две разные пятёрки чисел дают одну сумму раз на четыре миллиарда.
#[derive(Clone, Copy, PartialEq)]
pub struct Seen(u32);
impl Seen {
    /// Её ещё не раскладывали.
    pub const NEVER: Seen = Seen(0);
    pub fn is(&self, space: &Space) -> bool {
        *self == Seen::from(*space)
    }
}
impl From<Space> for Seen {
    fn from(space: Space) -> Seen {
        // Прибавление нуля делает из «минус нуля» обычный: это одно и то же место.
        let word = |value: Option<f32>| value.map_or(f32::NAN.to_bits(), |value| (value + 0.0).to_bits());
        let words = [word(Some(space.width)), word(space.height), word(space.fixed_w), word(space.fixed_h), space.shrink as u32];
        let sum = words.into_iter().fold(0x9E37_79B9u32, |sum, word| {
            let sum = (sum ^ word).wrapping_mul(0x85EB_CA6B);
            sum ^ sum >> 15
        });
        Seen((sum.wrapping_mul(0xC2B2_AE35) ^ sum >> 13).max(1))
    }
}
/// Отступы, которые сливаются: берётся наибольший из положительных и наименьший из отрицательных.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Strut {
    pub plus: f32,
    pub minus: f32,
}
impl Strut {
    pub fn of(margin: f32) -> Strut {
        Strut { plus: margin.max(0.0), minus: margin.min(0.0) }
    }
    pub fn join(self, other: Strut) -> Strut {
        Strut { plus: self.plus.max(other.plus), minus: self.minus.min(other.minus) }
    }
    pub fn value(self) -> f32 {
        self.plus + self.minus
    }
}
pub const TOP: usize = 0;
pub const RIGHT: usize = 1;
pub const BOTTOM: usize = 2;
pub const LEFT: usize = 3;

pub struct Bx {
    pub node: Id,
    pub part: Part,
    pub sort: Sort,
    pub role: Role,
    pub style: Rc<Style>,
    pub up: At,
    pub kids: Vec<At>,
    /// Строки текста, если коробка состоит из них.
    pub inline: Option<Box<inline::Inline>>,
    /// То, что есть у немногих коробок.
    pub rare: Option<Box<Rare>>,
    /// Место относительно рамки родителя и размер вместе с рамкой.
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub margin: [f32; 4],
    /// Поля и рамка.
    pub padding: [f32; 4],
    pub border: [f32; 4],
    /// Линия букв первой и последней строки, от верха коробки.
    pub first_base: Maybe,
    pub last_base: Maybe,
    /// Нижний отступ, который ещё может слиться со следующим.
    pub tail: Strut,
    /// Насколько далеко вправо и вниз тянется содержимое: сюда можно прокрутить.
    pub reach: (f32, f32),
    /// Наибольшая и наименьшая полезная ширина вместе с рамкой.
    pub range: (Maybe, f32),
    /// Для какого места раскладывали.
    pub space: Seen,
    pub dirty: bool,
    /// Плавающая коробка изнутри торчит наружу.
    pub leaks: bool,
    /// Вынутая из потока: где бы она стояла, если бы её не вынимали, и элемент строки, внутри которого она записана.
    pub still: (f32, f32),
    pub span: u16,
    /// Содержимое стоит посередине высоты: так устроены кнопки.
    pub middle: bool,
    /// На сколько содержимое опущено от своего обычного места.
    pub sink: f32,
    /// Размеры, которые уже получались: для какого места — какие.
    pub known: [(Seen, (f32, f32)); 2],
    /// Вынутая из потока: от угла какой коробки считается её место; 0 — от угла окна.
    pub anchor: At,
    /// Ячейка таблицы: сколько столбцов и строк она занимает (0 строк — все до конца) и какие линии рамки рисует не она, а сосед.
    pub wide: u16,
    pub tall: u16,
    pub hide: [bool; 4],
    stamp: u32,
}
#[derive(Clone, Default)]
pub struct Rare {
    pub natural: Natural,
    /// Знак перед пунктом списка: `•`, `12.`.
    pub marker: Option<Box<str>>,
}
pub struct Layout {
    /// Страница старая и переходная: см. `Dom::quirks` и `Dom::loose`.
    pub quirks: bool,
    pub loose: bool,
    pub boxes: js::Chunks<Bx>,
    pub(crate) reading: bool,
    window: Option<Box<window::Window>>,
    free: Vec<At>,
    pub root: At,
    pub fonts: Fonts,
    pub view: View,
    /// Насколько прокручена страница.
    pub scroll: (f32, f32),
    pub(crate) first: Rc<Style>,
    stamp: u32,
    /// Черновик строки: один на всех, чтобы не просить память каждый раз.
    runs: Vec<inline::Run>,
    /// Сколько коробок разложено заново: видно, работает ли память о прошлом разе.
    pub count: u32,
}
impl core::ops::Index<At> for Layout {
    type Output = Bx;
    fn index(&self, at: At) -> &Bx {
        &self.boxes[at as usize]
    }
}
impl core::ops::IndexMut<At> for Layout {
    fn index_mut(&mut self, at: At) -> &mut Bx {
        &mut self.boxes[at as usize]
    }
}
impl Bx {
    pub fn natural(&self) -> Natural {
        self.rare.as_ref().map_or(Natural::default(), |rare| rare.natural)
    }
    pub fn marker(&self) -> Option<&str> {
        self.rare.as_ref()?.marker.as_deref()
    }
    /// Поля и рамка по ширине и по высоте вместе.
    pub fn frame_w(&self) -> f32 {
        self.padding[LEFT] + self.padding[RIGHT] + self.border[LEFT] + self.border[RIGHT]
    }
    pub fn frame_h(&self) -> f32 {
        self.padding[TOP] + self.padding[BOTTOM] + self.border[TOP] + self.border[BOTTOM]
    }
    /// Где начинается содержимое.
    pub fn inner_x(&self) -> f32 {
        self.padding[LEFT] + self.border[LEFT]
    }
    pub fn inner_y(&self) -> f32 {
        self.padding[TOP] + self.border[TOP]
    }
    pub fn outer_w(&self) -> f32 {
        self.w + self.margin[LEFT] + self.margin[RIGHT]
    }
    pub fn outer_h(&self) -> f32 {
        self.h + self.margin[TOP] + self.margin[BOTTOM]
    }
    /// Содержимое, которое не помещается, обрезается или прокручивается.
    pub fn clips(&self) -> bool {
        !matches!(self.style.word(p::overflow_x), w::visible) || !matches!(self.style.word(p::overflow_y), w::visible)
    }
    pub fn scrolls(&self) -> bool {
        matches!(self.style.word(p::overflow_x), w::auto | w::scroll | w::hidden | w::overlay) || matches!(self.style.word(p::overflow_y), w::auto | w::scroll | w::hidden | w::overlay)
    }
}
impl Layout {
    pub fn new(view: View, first: &Style) -> Layout {
        let first = Rc::new(first.clone());
        let mut layout = Layout { quirks: false, loose: false, boxes: js::Chunks::new(), reading: false, window: None, free: Vec::new(), root: 0, fonts: Fonts::default(), view, scroll: (0.0, 0.0), first: first.clone(), stamp: 0, runs: Vec::new(), count: 0 };
        // Номер 0 — «никакой коробки».
        let nobody = layout.blank(0, Part::Nameless, Sort::Block, first);
        layout.boxes.push(nobody);
        layout
    }
    /// Сбросить старую раскладку, сохранив дерево, стили, шрифты и прокрутку.
    /// При root == 0 rebuild заново обходит весь документ. Коробка 0 нужна
    /// даже до пересборки. Оставляем её на месте без выделений памяти в GC.
    pub(crate) fn discard_boxes(&mut self, dom: &mut Dom) {
        for node in dom.nodes.iter_mut() {
            node.layout = 0;
        }
        self.root = 0;
        self.window = None;
        self.boxes.truncate(1);
        self.free = Vec::new();
        self.runs = Vec::new();
    }
    fn blank(&self, node: Id, part: Part, sort: Sort, style: Rc<Style>) -> Bx {
        Bx {
            node,
            part,
            sort,
            role: Role::Flow,
            style,
            up: 0,
            kids: Vec::new(),
            inline: None,
            rare: None,
            x: 0.0,
            y: 0.0,
            w: 0.0,
            h: 0.0,
            margin: [0.0; 4],
            padding: [0.0; 4],
            border: [0.0; 4],
            first_base: Maybe::NONE,
            last_base: Maybe::NONE,
            tail: Strut::default(),
            reach: (0.0, 0.0),
            range: (Maybe::NONE, 0.0),
            space: Seen::NEVER,
            dirty: true,
            leaks: false,
            still: (0.0, 0.0),
            span: 0,
            middle: false,
            sink: 0.0,
            known: [(Seen::NEVER, (0.0, 0.0)); 2],
            anchor: 0,
            wide: 1,
            tall: 1,
            hide: [false; 4],
            stamp: 0,
        }
    }
    /// Привести раскладку в порядок после перемен на странице. Ответ — менялось ли что-нибудь.
    pub fn update(&mut self, dom: &mut Dom, view: View, facts: &dyn build::Facts) -> bool {
        let resized = self.view != view;
        if self.window.is_some() {
            use crate::dom::{DOCUMENT, flag};
            if resized || self[self.root].dirty || dom[dom.html()].layout != self.root
                || dom[DOCUMENT].flags & (flag::RESHAPE | flag::RESHAPE_BELOW) != 0 {
                self.thaw();
            }
        }
        self.view = view;
        let built = self.rebuild(dom, facts);
        if self.root == 0 || !built && !resized && !self[self.root].dirty {
            return built;
        }
        let space = Space { width: view.width, height: Some(view.height), ..Space::default() };
        self.layout(self.root, space);
        let root = self.root;
        let bx = &mut self[root];
        (bx.x, bx.y) = (bx.margin[LEFT], bx.margin[TOP]);
        self.place_away(self.root);
        self.reach(self.root);
        true
    }
    /// Коробку пора разложить заново, а значит, и все, внутри которых она стоит.
    pub fn soil(&mut self, at: At) {
        let mut at = at;
        while at != 0 {
            let bx = &mut self[at];
            bx.dirty = true;
            bx.range.0 = Maybe::NONE;
            at = bx.up;
        }
    }

    // ───────── Отступы и размеры из стиля ─────────

    /// Посчитать отступы, поля и рамку. Проценты — от ширины родителя, даже у верхних и нижних.
    pub(crate) fn edges(&mut self, at: At, base: f32) {
        let style = self[at].style.clone();
        let bx = &mut self[at];
        for side in 0..4 {
            bx.margin[side] = style.length(props::MARGIN[side], base).unwrap_or(0.0);
            bx.padding[side] = style.length(props::PADDING[side], base).unwrap_or(0.0).max(0.0);
            bx.border[side] = style.border(side);
        }
        match bx.sort {
            // Строкам и группам строк отступы не положены: место между ячейками задаёт сама таблица.
            Sort::Group | Sort::Row | Sort::Column => (bx.margin, bx.padding, bx.border) = ([0.0; 4], [0.0; 4], [0.0; 4]),
            Sort::Cell => {
                bx.margin = [0.0; 4];
                for side in 0..4 {
                    if bx.hide[side] {
                        bx.border[side] = 0.0;
                    }
                }
            }
            Sort::Table if style.is(p::border_collapse, w::collapse) => bx.padding = [0.0; 4],
            _ => {}
        }
    }
    /// Размер из стиля в размер вместе с рамкой.
    fn with_frame(&self, at: At, value: f32, across: bool) -> f32 {
        let bx = &self[at];
        let frame = if across { bx.frame_w() } else { bx.frame_h() };
        if bx.style.is(p::box_sizing, w::border_box) { value.max(frame) } else { value.max(0.0) + frame }
    }
    /// Ширина или высота, названная в стиле, вместе с рамкой. `base` — от чего считать проценты; `None` — ещё не известно.
    pub(crate) fn given(&mut self, at: At, prop: Prop, base: Option<f32>, across: bool) -> Option<f32> {
        let style = self[at].style.clone();
        match style.get(prop) {
            Val::Word(word) => self.by_word(at, *word, base, across),
            Val::Func(func) if func.name == w::fit_content => {
                let most = self.with_frame(at, func.args.first()?.length(base?)?, across);
                let (least, best) = self.measure(at);
                Some(best.min(most).max(least))
            }
            val => {
                if val.has_percent() && base.is_none() {
                    return None;
                }
                let value = val.length(base.unwrap_or(0.0))?;
                Some(self.with_frame(at, value, across))
            }
        }
    }
    fn by_word(&mut self, at: At, word: Word, base: Option<f32>, across: bool) -> Option<f32> {
        let margins = if across { self[at].margin[LEFT] + self[at].margin[RIGHT] } else { self[at].margin[TOP] + self[at].margin[BOTTOM] };
        match word {
            w::stretch | w::webkit_fill_available | w::moz_available => Some((base? - margins).max(0.0)),
            _ if !across => None,
            w::min_content => Some(self.measure(at).0),
            w::max_content => Some(self.measure(at).1),
            w::fit_content => {
                let (least, most) = self.measure(at);
                Some(most.min((base? - margins).max(least)))
            }
            _ => None,
        }
    }
    /// Наименьшая и наибольшая разрешённая ширина или высота.
    pub(crate) fn limits(&mut self, at: At, base: Option<f32>, across: bool) -> (f32, f32) {
        let (low, high) = if across { (p::min_width, p::max_width) } else { (p::min_height, p::max_height) };
        let frame = if across { self[at].frame_w() } else { self[at].frame_h() };
        let least = self.given(at, low, base, across).unwrap_or(0.0).max(frame);
        let most = self.given(at, high, base, across).unwrap_or(f32::MAX);
        (least, most)
    }
    /// Отношение ширины к высоте, если стиль его назвал или его знает картинка.
    pub(crate) fn ratio(&self, at: At) -> Option<f32> {
        self[at].style.get(p::aspect_ratio).number().or(self[at].natural().ratio)
    }
    /// Начинает ли коробка свой собственный поток: чужие плавающие коробки внутрь не заходят, свои не выходят.
    pub(crate) fn is_apart(&self, at: At) -> bool {
        let bx = &self[at];
        bx.role != Role::Flow
            || bx.sort != Sort::Block
            || at == self.root
            || matches!(bx.style.word(p::display), w::flow_root | w::inline_block)
            || !matches!(bx.style.word(p::overflow_x), w::visible | w::clip)
            || matches!(self[bx.up].sort, Sort::Flex | Sort::Grid)
            || matches!(bx.style.word(p::contain), w::layout | w::content | w::strict | w::paint)
            || bx.style.get(p::contain).parts().len() > 1
    }
}
