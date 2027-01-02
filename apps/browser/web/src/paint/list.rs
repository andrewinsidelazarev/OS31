//! Опись картинки: что нарисовать и в каком порядке.
//!
//! Картинка экрана рисуется полосами (`paint/mod.rs`), и обходить ради каждой полосы всё дерево страницы было бы долго. Поэтому дерево
//! обходится один раз, а получается ОПИСЬ: «залить этот прямоугольник», «положить эти буквы», «начать полупрозрачный слой». Полоса потом
//! берёт из описи только то, что её задевает.
//!
//! ПОРЯДОК. Позже нарисованное закрывает раннее, и CSS говорит точно, что раньше, а что позже. Внутри одного СЛОЯ снизу вверх идут: фон
//! и рамка хозяина, слои с `z-index` меньше нуля, фоны обычных блоков, плавающие коробки, строки с текстом, коробки с `position` и слои с
//! нулевым `z-index`, слои с `z-index` больше нуля. Слой заводят `opacity`, `transform`, `z-index` и ещё несколько свойств; снаружи слой —
//! одно целое, ничто чужое между его частями не попадёт.
use super::{
    image::Stock,
    ink::{Area, Clip, Dots, Edge, Gradient, Round, Shown, cross, faded, is_empty, premultiplied},
    path::Path,
};
use crate::{
    css::{
        color,
        props::{self, Prop, p},
        shape::{self, Matrix, SAME, apply, back, join},
        style::{Style, Styles},
        value::Val,
        word::{Word, w},
    },
    dom::{Dom, Id, Kind},
    names::n,
    float::{ceil, floor, round},
    font::{Fonts, Look},
    layout::{
        At, BOTTOM, LEFT, Layout, Part, RIGHT, Role, Sort, TOP,
        inline::{Do, Tail},
        place::{is_turned, matrix_of, scroll_of},
    },
    pictures::Pictures,
};
use alloc::{boxed::Box, collections::BTreeMap, rc::Rc, sync::Arc, vec::Vec};

#[derive(Clone, Copy)]
pub enum Paint {
    Plain(u32),
    /// Номер в `List::gradients`.
    Gradient(u32),
    /// Номер в `List::pictures`.
    Picture(u32, Shown),
}
#[derive(Clone, Copy)]
pub struct Glyph {
    pub x: f32,
    pub face: u16,
    pub glyph: u16,
}
#[derive(Clone, Copy)]
pub enum What {
    /// Закрасить всё место.
    Rect(Paint),
    /// Скруглённый прямоугольник, может быть, с вырезом: номера в `List::rounds`.
    Round { outer: u32, hole: Option<u32>, paint: Paint },
    /// Фигура из отрезков `List::edges`.
    Shape { from: u32, to: u32, even_odd: bool, paint: Paint },
    Shadow { body: [f32; 4], radius: f32, sigma: f32, inner: bool, hole: u32, color: u32 },
    /// Буквы `List::glyphs`: размер и начертание у них одни.
    Text { from: u32, to: u32, size: f32, look: Look, base: i32, paint: Paint },
    /// Всё до описания с номером `end` рисуется отдельно и кладётся одним слоем.
    Layer { end: u32, effect: u32 },
}
pub struct Item {
    pub area: Area,
    pub clip: u16,
    pub what: What,
    /// Число, которое меняется вместе с видом: по нему узнают, надо ли рисовать заново.
    pub mark: u32,
}
#[derive(Clone)]
pub enum Filter {
    /// Таблица цветов, как в `Canvas::recolor`.
    Colors([f32; 12]),
    Blur(f32),
    Shadow { x: i32, y: i32, sigma: f32, color: u32 },
}
pub struct Effect {
    pub part: f32,
    pub mode: Word,
    pub filters: Vec<Filter>,
    /// На сколько точек размытие вылезает за края.
    pub spill: i32,
    /// Маски, от нижней к верхней: от слоя остаётся только то, где они непрозрачны.
    pub masks: Vec<Mask>,
}
/// Маска: строки описи, которые её рисуют.
pub struct Mask {
    pub from: u32,
    pub to: u32,
    /// Как соединить с масками под ней: `add`, `subtract`, `intersect`, `exclude`.
    pub way: Word,
    /// Прозрачность — это яркость рисунка, а не его собственная прозрачность.
    pub light: bool,
}
#[derive(Default)]
pub struct List {
    pub(super) tang: bool,
    pub(super) grain_y: i32,
    pub(super) rail_start: Option<usize>,
    // Для ленты: номер операции, файл страницы, прямоугольник источника
    // в экранных координатах. Не держит ссылок на сами растры.
    pub(super) sources: Vec<(usize,u32,u32,Area)>,
    pub items: Vec<Item>,
    /// Полуоткрытые интервалы верхних слоёв в координатах окна.
    pub fixed: Vec<(usize, usize)>,
    /// Исключаем из построчного COPY, но не выносим на плоскость fixed.
    pub(super) sticky: Vec<(usize, usize)>,
    pub clips: Vec<Clip>,
    pub rounds: Vec<Round>,
    pub edges: Vec<Edge>,
    pub glyphs: Vec<Glyph>,
    pub gradients: Vec<Gradient>,
    pub pictures: Vec<Arc<Dots>>,
    pub effects: Vec<Effect>,
    /// Адреса картинок фона, которых ещё никто не просил.
    pub asks: Vec<Box<str>>,
    // У растра есть место в ленте, но декодер пока не вернул точки.
    pub(super) deferred: Vec<[i32;4]>,
    /// Цвет, на котором лежит страница.
    pub ground: u32,
}
impl List {
    // У движущихся теней матрица полутонов едет вместе с документом.
    // У неподвижных слоёв она по-прежнему привязана к экрану.
    pub(super) fn shadow_phase(&self, index: usize) -> i32 {
        if self.grain_y == 0 || self.fixed.iter().chain(&self.sticky)
            .any(|&(a,b)| a<=index && index<b) { 0 } else { self.grain_y }
    }

    // Tang копирует готовые точки без альфа-слоя. Внешняя тень
    // закреплённой шапки иначе запечётся в картинку и уедет с ней.
    // Обрезаем только хвост под сплошной по ширине шапкой. Тени
    // карточек, текст, содержимое меню и внутренние тени остаются.
    pub(super) fn separate_header(&mut self) {
        for &(from,to) in self.sticky.iter().chain(&self.fixed) {
            for item in &mut self.items[from..to] {
                if let What::Shadow {inner:false,hole,..}=item.what {
                    let [l,t,r,b]=self.rounds[hole as usize].area;
                    if l<=0 && r>=1280 && t<=0 && (48..=360).contains(&b) {
                        item.area[3]=item.area[3].min(b).max(item.area[1]);
                    }
                }
            }
        }
    }
}
/// Система координат коробки: куда на экране попадает её угол и что обрезано.
#[derive(Clone, Copy)]
pub struct Place {
    pub matrix: Matrix,
    pub clip: u16,
}
impl Place {
    /// Только сдвиг: без поворотов и масштаба.
    pub fn is_plain(&self) -> bool {
        self.matrix[..4] == SAME[..4]
    }
    pub fn moved(&self, x: f32, y: f32) -> Place {
        Place { matrix: join(&self.matrix, &[1.0, 0.0, 0.0, 1.0, x, y]), clip: self.clip }
    }
    /// Во сколько раз всё увеличено.
    pub fn zoom(&self) -> f32 {
        let m = &self.matrix;
        crate::float::sqrt((m[0] * m[3] - m[1] * m[2]).abs())
    }
}
/// Смешать число с пометкой.
fn mix(mark: u32, value: u32) -> u32 {
    (mark ^ value).wrapping_mul(0x0100_0193).rotate_left(7)
}
pub struct Painter<'a> {
    pub layout: &'a Layout,
    pub dom: &'a Dom,
    pub styles: &'a mut Styles,
    pub fonts: &'a mut Fonts,
    pub pictures: &'a Pictures,
    pub stock: &'a mut Stock,
    pub list: List,
    pub view: Area,
    pub corners: &'a mut super::ink::Corners,
    /// Элемент, у которого клавиатура, и видна ли сейчас палочка курсора.
    pub focus: Id,
    pub caret: bool,
    /// Видна ли полоса прокрутки страницы и держатся ли за неё.
    pub bar: Option<bool>,
    /// Вместо рисования: найти самое верхнее под этой точкой.
    pub aim: Option<(f32, f32)>,
    pub found: Id,
    places: BTreeMap<At, (Place, Place)>,
    /// Черновик для фигур.
    pub(super) depth: u32,
}
impl<'a> Painter<'a> {
    pub fn new(layout: &'a Layout, dom: &'a Dom, styles: &'a mut Styles, fonts: &'a mut Fonts, pictures: &'a Pictures, stock: &'a mut Stock, corners: &'a mut super::ink::Corners) -> Painter<'a> {
        let view = [0, 0, ceil(layout.view.width) as i32, ceil(layout.view.height) as i32];
        let list = List { clips: alloc::vec![Clip { area: view, ..Clip::default() }], ground: color::WHITE, ..List::default() };
        Painter { layout, dom, styles, fonts, pictures, stock, list, view, corners, focus: 0, caret: false, bar: None, aim: None, found: 0, places: BTreeMap::new(), depth: 0 }
    }
    /// Описать всю страницу.
    pub fn page(&mut self) {
        let root = self.layout.root;
        if root == 0 {
            return;
        }
        self.ground();
        self.layer(root);
        // Верхний слой: каждое окно — со своей подложкой, она закрывает страницу под ним.
        for id in self.dom.top.clone() {
            let at = self.dom[id].layout;
            if at != 0 {
                self.backdrop(id, at);
                self.layer(at);
            }
        }
        if self.list.tang && self.bar.is_some() {
            self.list.rail_start=Some(self.list.items.len());
        }
        self.page_bar();
    }
    /// Подложка окна верхнего слоя (`::backdrop`). У модального окна она не даёт нажать на то, что под ней.
    fn backdrop(&mut self, id: Id, at: At) {
        let whole = [0.0, 0.0, self.view_size().0, self.view_size().1];
        if self.aim.is_some() {
            if self.dom[id].is(n::dialog) {
                self.found = id;
            }
            return;
        }
        let style = self.layout[at].style.clone();
        let ink = self.styles.backdrop(self.dom, id, &style);
        if color::alpha(ink) != 0 {
            self.rounded(&Place { matrix: SAME, clip: 0 }, whole, &[(0.0, 0.0); 4], None, Painter::plain(ink));
        }
    }
    /// Полоса прокрутки самой страницы: узкая, поверх всего, места не занимает и видна, только пока нужна.
    fn page_bar(&mut self) {
        let layout = self.layout;
        let room = layout.scroll_room(layout.root).1;
        let Some(held) = self.bar.filter(|_| self.aim.is_none() && room > 0.5) else { return };
        let stopped = [self.dom.html(), self.dom.body()].iter().any(|id| self.dom[*id].style.as_ref().is_some_and(|style| style.is(p::overflow_y, w::hidden)));
        if stopped || layout[layout.root].style.is(p::scrollbar_width, w::none) {
            return;
        }
        let (wide, high) = self.view_size();
        let thumb = crate::input::Thumb::new(high, room, layout.scroll.1);
        let colors = layout.view.bar;
        let place = Place { matrix: SAME, clip: 0 };
        if self.list.tang {
            // SCREEN_PAN закрывает шесть столбцов от края до края.
            // При обновлении фона под бегунком нужна та же геометрия.
            let x=wide-14.0;
            self.rect(&place,[x,0.0,6.0,high],Painter::plain(colors.track));
            let ink=if held {colors.drag} else {colors.thumb};
            self.rect(&place,[x,round(thumb.from),6.0,round(thumb.long)],Painter::plain(ink));
            return
        }
        self.rounded(&place, [wide - 12.0, 8.0, 4.0, high - 16.0], &[(2.0, 2.0); 4], None, Painter::plain(colors.track));
        let (x, thick, color) = if held { (wide - 14.0, 6.0, colors.drag) } else { (wide - 12.0, 4.0, colors.thumb) };
        self.rounded(&place, [x, thumb.from, thick, thumb.long], &[(thick / 2.0, thick / 2.0); 4], None, Painter::plain(color));
    }
    fn view_size(&self) -> (f32, f32) {
        (self.layout.view.width, self.layout.view.height)
    }

    // ───────── Где что стоит ─────────

    /// Прокручивает содержимое этой коробки не она сама, а окно.
    fn is_page(&self, at: At) -> bool {
        let root = self.layout.root;
        at == root || self.layout[at].node == self.dom.body() && !self.layout[root].clips() && self.layout[at].part == Part::Own
    }
    fn place(&mut self, at: At) -> Place {
        self.places_of(at).0
    }
    pub(super) fn places_of(&mut self, at: At) -> (Place, Place) {
        if let Some(known) = self.places.get(&at) {
            return *known;
        }
        let layout = self.layout;
        let bx = &layout[at];
        let base = layout.base_of(at);
        let outer = if base != 0 {
            self.places_of(base).1
        } else {
            let scroll = if bx.style.is(p::position, w::fixed) { (0.0, 0.0) } else { layout.scroll };
            Place { matrix: [1.0, 0.0, 0.0, 1.0, -scroll.0, -scroll.1], clip: 0 }
        };
        let shift = layout.shift_of(self.dom, at);
        let mut own = outer.moved(bx.x + shift.0, bx.y + shift.1);
        if let Some(matrix) = matrix_of(&bx.style, bx.w, bx.h) {
            own.matrix = join(&own.matrix, &matrix);
        }
        let mut inner = own;
        if bx.sort != Sort::Image && bx.clips() && !self.is_page(at) {
            let border = bx.border;
            let rect = [border[LEFT], border[TOP], bx.w - border[LEFT] - border[RIGHT], bx.h - border[TOP] - border[BOTTOM]];
            let radii = inner_radii(&radii(&bx.style, bx.w, bx.h), &border);
            inner.clip = self.clip(&own, rect, &radii);
            if bx.scrolls() {
                let scroll = scroll_of(self.dom, bx.node);
                inner = inner.moved(-scroll.0, -scroll.1);
            }
        }
        // Запоминаем только то, от чего считают место другие: у коробки без содержимого посчитать заново дешевле, чем искать.
        // В описи узкой полосы не держим координаты всего документа.
        // Обрезки запоминаем всегда, чтобы потомки разделяли один номер.
        if inner.clip != own.clip || !bx.kids.is_empty() && (!self.stock.preview || self.places.len() < 192) {
            self.places.insert(at, (own, inner));
        }
        (own, inner)
    }
    /// Обрезать дальнейшее прямоугольником: ответ — номер новой обрезки.
    pub fn clip(&mut self, place: &Place, rect: [f32; 4], radii: &[(f32, f32); 4]) -> u16 {
        let mut clip = self.list.clips[place.clip as usize].clone();
        if place.is_plain() {
            let area = snapped(place, rect);
            clip.area = cross(clip.area, area);
            let round = Round::new(area, radii, self.corners);
            if !round.is_square() {
                clip.rounds.push(round);
            }
        } else {
            let mut path = Path::new(place.zoom());
            path.rounded(rect, radii);
            path.turn(&place.matrix);
            self.clip_path(&mut clip, &path);
        }
        self.add_clip(clip)
    }
    pub(super) fn clip_path(&mut self, clip: &mut Clip, path: &Path) {
        let Some(bounds) = path.bounds() else {
            clip.area = [0; 4];
            return;
        };
        clip.area = cross(clip.area, around(bounds));
        let from = self.list.edges.len() as u32;
        add_edges(&mut self.list.edges, path);
        clip.shapes.push((from, self.list.edges.len() as u32));
    }
    pub(super) fn add_clip(&mut self, clip: Clip) -> u16 {
        if self.list.clips.len() >= 0xFFFF {
            return 0;
        }
        self.list.clips.push(clip);
        self.list.clips.len() as u16 - 1
    }

    // ───────── Запись в опись ─────────

    pub(super) fn push(&mut self, area: Area, clip: u16, what: What) {
        let edge = &self.list.clips[clip as usize];
        let area = cross(area, edge.area);
        if is_empty(area) || self.aim.is_some() {
            return;
        }
        let mut mark = 0x811C_9DC5;
        let place = area.iter().chain(&edge.area).fold(mark, |mark, one| mix(mark, *one as u32));
        mark = edge.rounds.iter().flat_map(|round| round.area).fold(place, |mark, one| mix(mark, one as u32));
        for (from, to) in &edge.shapes {
            mark = mark_edges(mark, &self.list.edges[*from as usize..*to as usize]);
        }
        let paint_mark = |mark: u32, paint: &Paint| match paint {
            Paint::Plain(color) => mix(mark, *color),
            Paint::Gradient(number) => {
                let gradient = &self.list.gradients[*number as usize];
                let tile = gradient.tile.as_ref().map_or([0; 6], |tile| tile.back.map(f32::to_bits));
                gradient.tape.iter().step_by(5).copied().chain(gradient.back.map(f32::to_bits)).chain(tile).fold(mix(mark, 7), mix)
            }
            Paint::Picture(number, shown) => {
                let dots = &self.list.pictures[*number as usize];
                shown.back.map(f32::to_bits).into_iter().chain([dots.serial, shown.part as u32]).fold(mix(mark, 9), mix)
            }
        };
        let round_mark = |mark: u32, number: u32| {
            let round = &self.list.rounds[number as usize];
            round.corners.iter().map(|one| one.as_ref().map_or(0, |one| one.mark)).chain(round.area.map(|one| one as u32)).fold(mark, mix)
        };
        mark = match &what {
            What::Rect(paint) => paint_mark(mix(mark, 1), paint),
            What::Round { outer, hole, paint } => paint_mark(hole.map_or(round_mark(mark, *outer), |hole| round_mark(round_mark(mark, *outer), hole)), paint),
            What::Shape { from, to, even_odd, paint } => paint_mark(mark_edges(mix(mark, *even_odd as u32), &self.list.edges[*from as usize..*to as usize]), paint),
            What::Shadow { body, radius, sigma, inner, hole, color } => round_mark(body.iter().chain([radius, sigma]).fold(mix(mix(mark, *color), *inner as u32), |mark, one| mix(mark, one.to_bits())), *hole),
            What::Text { from, to, size, look, base, paint } => {
                let mark = self.list.glyphs[*from as usize..*to as usize].iter().fold(mix(mix(mark, size.to_bits()), *base as u32), |mark, one| mix(mix(mark, one.x.to_bits()), (one.face as u32) << 16 | one.glyph as u32));
                paint_mark(mix(mark, look.slant as u32 * 2 + look.thick as u32), paint)
            }
            What::Layer { .. } => mark,
        };
        self.list.items.push(Item { area, clip, what, mark });
    }
    pub fn rect(&mut self, place: &Place, rect: [f32; 4], paint: Paint) {
        if place.is_plain() {
            self.push(snapped(place, rect), place.clip, What::Rect(paint));
        } else {
            let mut path = Path::new(1.0);
            path.rect(rect[0], rect[1], rect[2], rect[3]);
            self.shape(place, path, false, paint);
        }
    }
    /// Залить фигуру; её точки — в координатах `place`.
    pub fn shape(&mut self, place: &Place, mut path: Path, even_odd: bool, paint: Paint) {
        path.turn(&place.matrix);
        let Some(bounds) = path.bounds() else { return };
        let area = around(bounds);
        if self.aim.is_some() || is_empty(cross(area, self.list.clips[place.clip as usize].area)) {
            return;
        }
        let from = self.list.edges.len() as u32;
        add_edges(&mut self.list.edges, &path);
        self.push(area, place.clip, What::Shape { from, to: self.list.edges.len() as u32, even_odd, paint });
    }
    fn add_round(&mut self, round: Round) -> u32 {
        self.list.rounds.push(round);
        self.list.rounds.len() as u32 - 1
    }
    /// Скруглённый прямоугольник с вырезом или без.
    pub(super) fn rounded(&mut self, place: &Place, rect: [f32; 4], radii: &[(f32, f32); 4], hole: Option<([f32; 4], [(f32, f32); 4])>, paint: Paint) {
        if rect[2] <= 0.0 || rect[3] <= 0.0 {
            return;
        }
        if !place.is_plain() {
            let mut path = Path::new(place.zoom());
            path.rounded(rect, radii);
            if let Some((rect, radii)) = hole
                && rect[2] > 0.0
                && rect[3] > 0.0
            {
                path.rounded(rect, &radii);
            }
            return self.shape(place, path, true, paint);
        }
        let outer = Round::new(snapped(place, rect), radii, self.corners);
        if hole.is_none() && outer.is_square() {
            return self.push(outer.area, place.clip, What::Rect(paint));
        }
        let area = outer.area;
        let hole = hole.map(|(rect, radii)| Round::new(snapped(place, rect), &radii, self.corners)).filter(|hole| !is_empty(hole.area));
        let hole = hole.map(|hole| self.add_round(hole));
        let outer = self.add_round(outer);
        self.push(area, place.clip, What::Round { outer, hole, paint });
    }
    pub fn plain(color: u32) -> Paint {
        Paint::Plain(premultiplied(color))
    }
    pub fn gradient(&mut self, gradient: Gradient) -> Paint {
        self.list.gradients.push(gradient);
        Paint::Gradient(self.list.gradients.len() as u32 - 1)
    }
    pub fn dots(&mut self, dots: Arc<Dots>, shown: Shown) -> Paint {
        let known = self.list.pictures.iter().position(|one| Arc::ptr_eq(one, &dots));
        let number = known.unwrap_or_else(|| {
            self.list.pictures.push(dots);
            self.list.pictures.len() - 1
        });
        Paint::Picture(number as u32, shown)
    }

    // ───────── Слои ─────────

    /// Нарисовать коробку со всем содержимым; если надо — отдельным слоем.
    fn layer(&mut self, at: At) {
        let style = self.layout[at].style.clone();
        let fixed = self.aim.is_none() && style.is(p::position, w::fixed) && self.layout.base_of(at) == 0;
        if fixed && self.stock.preview { return }
        let start = self.list.items.len();
        let nested = self.list.fixed.len();
        let (place, _) = self.places_of(at);
        let bx = &self.layout[at];
        let whole = [0.0, 0.0, bx.w, bx.h];
        let inside = shrunk(whole, &bx.border);
        self.with_effects(&style, &place, [whole, inside, shrunk(inside, &bx.padding)], bx.node, |me| me.stack(at, makes_layer(me.layout, at) || at == me.layout.root));
        if fixed {
            self.list.fixed.truncate(nested);
            let end = self.list.items.len();
            if end > start { self.list.fixed.push((start,end)) }
        } else if self.aim.is_none() && style.is(p::position, w::sticky) && start < self.list.items.len() {
            self.list.sticky.push((start,self.list.items.len()));
        }
    }
    /// Выполнить `draw`, а нарисованное им положить с прозрачностью, фильтрами, обрезкой и масками из стиля. `boxes` — место элемента `id` с
    /// рамкой, без рамки и без полей.
    pub fn with_effects(&mut self, style: &Rc<Style>, place: &Place, boxes: [[f32; 4]; 3], id: Id, draw: impl FnOnce(&mut Self)) {
        let part = style.number(p::opacity).clamp(0.0, 1.0);
        let mode = style.word(p::mix_blend_mode);
        let filters = if style.is(p::filter, w::none) { Vec::new() } else { filters(style) };
        let cut = matches!(style.get(p::clip_path).parts().first(), Some(Val::Func(_)));
        let masked = !style.is(p::mask_image, w::none);
        if self.aim.is_some() || part == 1.0 && matches!(mode, w::normal | w::none) && filters.is_empty() && !cut && !masked {
            return draw(self);
        }
        if part == 0.0 {
            return;
        }
        let mut clip = 0;
        if cut && let Some(path) = self.clip_shape(style, place, (boxes[0][2], boxes[0][3])) {
            let mut own = self.list.clips[place.clip as usize].clone();
            self.clip_path(&mut own, &path);
            clip = self.add_clip(own);
        }
        let spill = filters.iter().map(|one| match one {
            Filter::Blur(sigma) => ceil(sigma * 3.0) as i32,
            Filter::Shadow { x, y, sigma, .. } => ceil(sigma * 3.0) as i32 + x.abs().max(y.abs()),
            Filter::Colors(_) => 0,
        });
        let spill = spill.sum();
        let start = self.list.items.len();
        self.list.effects.push(Effect { part, mode: if mode == w::none { w::normal } else { mode }, filters, spill, masks: Vec::new() });
        let effect = self.list.effects.len() as u32 - 1;
        self.list.items.push(Item { area: [0; 4], clip, what: What::Layer { end: 0, effect }, mark: 0 });
        draw(self);
        let end = self.list.items.len();
        if end == start + 1 {
            self.list.items.pop();
            return;
        }
        // Место слоя — рамка вокруг всего, что в нём нарисовано.
        let around = |items: &[Item]| {
            items.iter().fold([i32::MAX, i32::MAX, i32::MIN, i32::MIN], |area, item| [area[0].min(item.area[0]), area[1].min(item.area[1]), area[2].max(item.area[2]), area[3].max(item.area[3])])
        };
        let mut area = around(&self.list.items[start + 1..end]);
        let content = end;
        if masked && let Some(masks) = self.masks(style, place, boxes, id) {
            // Где маски нет, там нет и слоя.
            area = cross(area, around(&self.list.items[content..]));
            if is_empty(area) {
                self.list.items.truncate(start);
                self.list.fixed.retain(|&(_,end)| end <= start);
                self.list.sticky.retain(|&(_,end)| end <= start);
                return;
            }
            self.list.effects[effect as usize].masks = masks;
        }
        let end = self.list.items.len();
        let mark = [part.to_bits(), mode.0 as u32, spill as u32].into_iter().fold(0, mix);
        let mark = self.list.effects[effect as usize].masks.iter().fold(mark, |mark, one| mix(mark, one.way.0 as u32 * 2 + one.light as u32));
        let mut mark = self.list.items[start + 1..end].iter().fold(mark, |mark, item| mix(mark, item.mark));
        for filter in &self.list.effects[effect as usize].filters {
            mark = match filter {
                Filter::Colors(table) => table.iter().fold(mark, |mark, one| mix(mark, one.to_bits())),
                Filter::Blur(sigma) => mix(mark, sigma.to_bits()),
                Filter::Shadow { x, y, sigma, color } => [*x as u32, *y as u32, sigma.to_bits(), *color].into_iter().fold(mark, mix),
            };
        }
        let area = cross([area[0] - spill, area[1] - spill, area[2] + spill, area[3] + spill], self.list.clips[clip as usize].area);
        self.list.items[start] = Item { area, clip, what: What::Layer { end: end as u32, effect }, mark };
    }
    /// Содержимое слоя в правильном порядке. `real` — слой настоящий; иначе коробки с `position` из него принадлежат слою снаружи.
    fn stack(&mut self, at: At, real: bool) {
        let mut raised: Vec<(i32, At)> = Vec::new();
        if real {
            self.gather(at, &mut raised);
            js::order::sort_by_key(&mut raised, |one| one.0);
        }
        self.decor(at);
        let zero = raised.partition_point(|one| one.0 < 0);
        for (_, one) in &raised[..zero] {
            self.layer(*one);
        }
        if self.layout[at].sort == Sort::Image {
            self.image(at);
        } else {
            self.blocks(at);
            self.floats(at);
            self.lines(at);
        }
        for (_, one) in &raised[zero..] {
            self.layer(*one);
        }
        self.outline(at);
        self.scroll_bars(at);
    }
    /// Собрать всех, кто рисуется не на своём месте по порядку, а по `z-index`.
    fn gather(&self, at: At, to: &mut Vec<(i32, At)>) {
        for kid in &self.layout[at].kids {
            // Кто стоит в верхнем слое, нарисуется после всей страницы.
            if self.is_top(*kid) {
                continue;
            }
            let (real, placed) = (makes_layer(self.layout, *kid), is_placed(self.layout, *kid));
            if real || placed {
                to.push((self.layout[*kid].style.number(p::z_index) as i32, *kid));
            }
            if !real {
                self.gather(*kid, to);
            }
        }
    }
    fn is_top(&self, at: At) -> bool {
        let bx = &self.layout[at];
        bx.part == Part::Own && self.dom[bx.node].flags & crate::dom::flag::TOP != 0
    }
    fn is_raised(&self, at: At) -> bool {
        self.is_top(at) || is_placed(self.layout, at) || makes_layer(self.layout, at)
    }
    /// Рисуется ли эта коробка целиком, вместе со всем, что внутри: так ведут себя предметы гибких рядов и сеток.
    fn is_whole(&self, at: At) -> bool {
        let up = self.layout[at].up;
        up != 0 && matches!(self.layout[up].sort, Sort::Flex | Sort::Grid)
    }
    /// Стоит ли заглядывать внутрь: всё содержимое может быть за краем экрана.
    fn is_far(&mut self, at: At) -> bool {
        let bx = &self.layout[at];
        let (w, h) = (bx.w.max(bx.reach.0), bx.h.max(bx.reach.1));
        let (place, _) = self.places_of(at);
        if !place.is_plain() {
            return false;
        }
        // Запас на то, что торчит влево и вверх: отрицательные отступы, тени.
        const SPARE: i32 = 200;
        let area = snapped(&place, [0.0, 0.0, w, h]);
        let clip = self.list.clips[place.clip as usize].area;
        is_empty(cross([area[0] - SPARE, area[1] - SPARE, area[2] + SPARE, area[3] + SPARE], clip))
    }
    /// Фоны и рамки обычных блоков.
    fn blocks(&mut self, at: At) {
        for index in 0..self.layout[at].kids.len() {
            let kid = self.layout[at].kids[index];
            if self.layout[kid].role != Role::Flow || self.is_raised(kid) || self.is_whole(kid) || self.is_far(kid) {
                continue;
            }
            self.decor(kid);
            if self.layout[kid].sort != Sort::Image {
                self.blocks(kid);
            }
        }
    }
    fn floats(&mut self, at: At) {
        for index in 0..self.layout[at].kids.len() {
            let kid = self.layout[at].kids[index];
            if self.is_raised(kid) || self.is_far(kid) {
                continue;
            }
            match self.layout[kid].role {
                Role::Float => self.stack(kid, false),
                Role::Flow if !self.is_whole(kid) => self.floats(kid),
                _ => {}
            }
        }
    }
    /// Текст и всё, что стоит в строках.
    fn lines(&mut self, at: At) {
        self.marker(at);
        if self.layout[at].inline.is_some() {
            self.text(at);
        }
        for index in 0..self.layout[at].kids.len() {
            let kid = self.layout[at].kids[index];
            if self.layout[kid].role != Role::Flow || self.is_raised(kid) || self.is_far(kid) {
                continue;
            }
            if self.is_whole(kid) {
                self.stack(kid, false);
            } else if self.layout[kid].sort == Sort::Image {
                self.image(kid);
                self.outline(kid);
            } else {
                self.lines(kid);
                self.outline(kid);
                self.scroll_bars(kid);
            }
        }
    }

    // ───────── Фон, рамка, тени ─────────

    /// Фон страницы — фон `<html>`, а если его нет, то `<body>`: он занимает весь экран, какой бы высоты сама страница ни была.
    fn ground(&mut self) {
        let root = self.layout.root;
        let owner = self.ground_owner();
        if self.layout[root].style.is(p::color_scheme, w::dark) {
            self.list.ground = color::rgba(18, 18, 18, 255);
        }
        if owner == 0 {
            return;
        }
        let style = self.layout[owner].style.clone();
        let own = style.color(p::background_color);
        if own >> 24 != 0 {
            self.list.ground = if own >> 24 == 255 { own } else { color::between(self.list.ground | 0xFF00_0000, own | 0xFF00_0000, (own >> 24) as f32 / 255.0) };
        }
        if !style.is(p::background_image, w::none) {
            let place = self.place(root);
            let size = (self.layout[root].w.max(self.layout.view.width), self.layout[root].h.max(self.layout.view.height));
            let still = Place { matrix: SAME, clip: 0 };
            let screen = [0.0, 0.0, self.layout.view.width, self.layout.view.height];
            self.background_images(&style, &place, [[0.0, 0.0, size.0, size.1]; 3], &[(0.0, 0.0); 4], Some((still, screen)));
        }
    }
    fn ground_owner(&self) -> At {
        let has = |at: At| at != 0 && (self.layout[at].style.color(p::background_color) >> 24 != 0 || !self.layout[at].style.is(p::background_image, w::none));
        let (root, body) = (self.layout.root, self.dom[self.dom.body()].layout);
        if has(root) { root } else if has(body) { body } else { 0 }
    }
    fn is_seen(style: &Style) -> bool {
        style.is(p::visibility, w::visible)
    }
    /// Попал ли прицел в прямоугольник.
    pub(super) fn aimed(&mut self, place: &Place, rect: [f32; 4], style: &Style, node: Id) {
        let Some((x, y)) = self.aim else { return };
        if style.is(p::pointer_events, w::none) || !Painter::is_seen(style) {
            return;
        }
        let clip = self.list.clips[place.clip as usize].area;
        if x < clip[0] as f32 || y < clip[1] as f32 || x >= clip[2] as f32 || y >= clip[3] as f32 {
            return;
        }
        let Some(matrix) = back(&place.matrix) else { return };
        let (px, py) = apply(&matrix, x, y);
        if px >= rect[0] && py >= rect[1] && px < rect[0] + rect[2] && py < rect[1] + rect[3] {
            self.found = node;
        }
    }
    /// Фон, рамка и тени коробки.
    fn decor(&mut self, at: At) {
        let bx = &self.layout[at];
        if bx.part == Part::Nameless {
            return;
        }
        let (style, node, rect, border, padding) = (bx.style.clone(), bx.node, [0.0, 0.0, bx.w, bx.h], bx.border, bx.padding);
        let place = self.place(at);
        self.aimed(&place, rect, &style, node);
        if self.aim.is_some() || !Painter::is_seen(&style) || at == self.layout.root {
            return;
        }
        self.dress(&style, &place, rect, &border, &padding, [true, true], self.ground_owner() == at);
    }
    /// То же для любого прямоугольника. `ends` — есть ли у куска левый и правый край; `bare` — фон уже нарисован.
    #[allow(clippy::too_many_arguments)]
    fn dress(&mut self, style: &Rc<Style>, place: &Place, rect: [f32; 4], border: &[f32; 4], padding: &[f32; 4], ends: [bool; 2], bare: bool) {
        let mut radii = radii(style, rect[2], rect[3]);
        if !ends[0] {
            (radii[0], radii[3]) = ((0.0, 0.0), (0.0, 0.0));
        }
        if !ends[1] {
            (radii[1], radii[2]) = ((0.0, 0.0), (0.0, 0.0));
        }
        if !style.is(p::box_shadow, w::none) {
            self.shadows(style, place, rect, &radii, false);
        }
        let inside = shrunk(rect, border);
        if !bare {
            let color = style.color(p::background_color);
            if color >> 24 != 0 {
                let (rect, radii) = match last_layer(style.get(p::background_clip)) {
                    w::padding_box => (inside, inner_radii(&radii, border)),
                    w::content_box => (shrunk(inside, padding), [(0.0, 0.0); 4]),
                    w::text => ([0.0; 4], radii),
                    _ => (rect, radii),
                };
                self.rounded(place, rect, &radii, None, Painter::plain(color));
            }
            if !style.is(p::background_image, w::none) {
                self.background_images(style, place, [rect, inside, shrunk(inside, padding)], &radii, None);
            }
        }
        if !style.is(p::box_shadow, w::none) {
            self.shadows(style, place, inside, &inner_radii(&radii, border), true);
        }
        if border.iter().any(|side| *side > 0.0) {
            self.border(style, place, rect, &radii, border);
        }
    }
    fn shadows(&mut self, style: &Style, place: &Place, rect: [f32; 4], radii: &[(f32, f32); 4], inner: bool) {
        // Первая в списке лежит выше всех.
        for shadow in style.get(p::box_shadow).layers().iter().rev() {
            let parts = shadow.parts();
            let size = |at: usize| parts.get(at).and_then(|part| part.length(0.0)).unwrap_or(0.0);
            if parts.len() < 5 || inner != parts.last().is_some_and(|last| last.is(w::inset)) {
                continue;
            }
            let color = style.tint(&parts[4]);
            if color >> 24 == 0 {
                continue;
            }
            let grow = if inner { -size(3) } else { size(3) };
            let sigma = size(2) / 2.0;
            let body = [rect[0] + size(0) - grow, rect[1] + size(1) - grow, rect[2] + 2.0 * grow, rect[3] + 2.0 * grow];
            if !place.is_plain() {
                // Под поворотом размытия не видно: достаточно обычной подложки.
                if !inner {
                    self.rounded(place, body, radii, None, Painter::plain(faded(color, if sigma > 0.0 { 0.5 } else { 1.0 })));
                }
                continue;
            }
            let hole = Round::new(snapped(place, rect), radii, self.corners);
            let (x, y) = (place.matrix[4], place.matrix[5]);
            let body = [body[0] + x, body[1] + y, body[0] + x + body[2], body[1] + y + body[3]];
            let far = ceil(sigma * 3.0) as i32 + 1;
            let area = if inner { hole.area } else { [floor(body[0]) as i32 - far, floor(body[1]) as i32 - far, ceil(body[2]) as i32 + far, ceil(body[3]) as i32 + far] };
            let radius = radii.iter().map(|one| one.0.max(one.1)).fold(0.0, f32::max);
            let radius = if radius > 0.0 { (radius + grow).max(0.0) } else { 0.0 };
            let hole = self.add_round(hole);
            self.push(area, place.clip, What::Shadow { body, radius, sigma, inner, hole, color: premultiplied(color) });
        }
    }
    fn border(&mut self, style: &Style, place: &Place, rect: [f32; 4], radii: &[(f32, f32); 4], border: &[f32; 4]) {
        let looks: [(Word, u32); 4] = core::array::from_fn(|side| (style.word(props::BORDER_STYLE[side]), style.color(props::BORDER_COLOR[side])));
        let seen: Vec<usize> = (0..4).filter(|side| border[*side] > 0.0).collect();
        if seen.iter().all(|side| looks[*side].1 >> 24 == 0) {
            return;
        }
        let first = looks[seen[0]];
        let same = seen.iter().all(|side| looks[*side] == first);
        let inside = shrunk(rect, border);
        if same && first.0 == w::solid {
            return self.rounded(place, rect, radii, Some((inside, inner_radii(radii, border))), Painter::plain(first.1));
        }
        if same && first.0 == w::double && seen.len() == 4 && border[0] >= 3.0 {
            let third = border.map(|side| floor(side / 3.0 + 0.5));
            let two = border.map(|side| side - floor(side / 3.0 + 0.5));
            let outer_hole = (shrunk(rect, &third), inner_radii(radii, &third));
            self.rounded(place, rect, radii, Some(outer_hole), Painter::plain(first.1));
            return self.rounded(place, shrunk(rect, &two), &inner_radii(radii, &two), Some((inside, inner_radii(radii, border))), Painter::plain(first.1));
        }
        if same && matches!(first.0, w::groove | w::ridge) && seen.len() == 4 && border[0] >= 2.0 {
            // Желобок — это две рамки: снаружи вдавленная, внутри выпуклая. У гребня наоборот.
            let half = border.map(|side| floor(side / 2.0 + 0.5));
            let rest: [f32; 4] = core::array::from_fn(|side| border[side] - half[side]);
            let (a, b) = if first.0 == w::groove { (w::inset, w::outset) } else { (w::outset, w::inset) };
            self.sides(place, rect, radii, &half, [(a, first.1); 4]);
            return self.sides(place, shrunk(rect, &half), &inner_radii(radii, &half), &rest, [(b, first.1); 4]);
        }
        if same && matches!(first.0, w::dashed | w::dotted) && seen.len() == 4 && radii.iter().any(|one| one.0 > 0.0) {
            // Пунктир по скруглённой рамке: линия идёт посередине её толщины.
            let half = border.map(|side| side / 2.0);
            let mut path = Path::new(place.zoom());
            path.rounded(shrunk(rect, &half), &inner_radii(radii, &half));
            return self.broken_line(place, path, border[0], first);
        }
        self.sides(place, rect, radii, border, looks);
    }
    /// Рамка, стороны которой рисуются по одной.
    fn sides(&mut self, place: &Place, rect: [f32; 4], radii: &[(f32, f32); 4], border: &[f32; 4], looks: [(Word, u32); 4]) {
        let inside = shrunk(rect, border);
        let seen = (0..4).filter(|side| border[*side] > 0.0);
        let broken = |word: Word| matches!(word, w::dashed | w::dotted);
        // Углы скруглены, а стороны разные: каждую сторону вырезаем из общей рамки.
        let curved = radii.iter().any(|one| one.0 > 0.0 && one.1 > 0.0);
        for side in seen {
            let (word, color) = looks[side];
            if color >> 24 == 0 {
                continue;
            }
            let (x0, y0, x1, y1) = (rect[0], rect[1], rect[0] + rect[2], rect[1] + rect[3]);
            let (ix0, iy0, ix1, iy1) = (inside[0], inside[1], inside[0] + inside[2], inside[1] + inside[3]);
            if broken(word) && !curved {
                let half = border[side] / 2.0;
                let (a, b) = match side {
                    TOP => ((x0, y0 + half), (x1, y0 + half)),
                    RIGHT => ((x1 - half, y0), (x1 - half, y1)),
                    BOTTOM => ((x0, y1 - half), (x1, y1 - half)),
                    _ => ((x0 + half, y0), (x0 + half, y1)),
                };
                let mut path = Path::new(place.zoom());
                path.start(a.0, a.1);
                path.line(b.0, b.1);
                self.broken_line(place, path, border[side], (word, color));
                continue;
            }
            let dark = |color: u32| color::between(color, color::rgba(0, 0, 0, (color >> 24) as u8), 0.35);
            let color = match word {
                w::inset if side == TOP || side == LEFT => dark(color),
                w::outset if side == RIGHT || side == BOTTOM => dark(color),
                _ => color,
            };
            let corners = match side {
                TOP => [(x0, y0), (x1, y0), (ix1, iy0), (ix0, iy0)],
                RIGHT => [(x1, y0), (x1, y1), (ix1, iy1), (ix1, iy0)],
                BOTTOM => [(x1, y1), (x0, y1), (ix0, iy1), (ix1, iy1)],
                _ => [(x0, y1), (x0, y0), (ix0, iy0), (ix0, iy1)],
            };
            let neighbours = [(side + 1) % 4, (side + 3) % 4];
            if !curved && neighbours.iter().all(|other| border[*other] == 0.0 || looks[*other].1 == color) {
                let whole = match side {
                    TOP => [x0, y0, x1 - x0, border[TOP]],
                    RIGHT => [ix1, y0, border[RIGHT], y1 - y0],
                    BOTTOM => [x0, iy1, x1 - x0, border[BOTTOM]],
                    _ => [x0, y0, border[LEFT], y1 - y0],
                };
                self.rect(place, whole, Painter::plain(color));
                continue;
            }
            let mut path = Path::new(1.0);
            path.start(corners[0].0, corners[0].1);
            if curved {
                // Клин от внешнего угла к середине коробки: внутри скруглённой рамки он отрежет как раз свою сторону.
                let middle = (((ix0 + ix1) / 2.0).clamp(x0, x1), ((iy0 + iy1) / 2.0).clamp(y0, y1));
                path.line(corners[1].0, corners[1].1);
                let depth = |from: (f32, f32), to: (f32, f32)| {
                    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
                    let long = if side % 2 == 0 { (middle.1 - from.1) / if dy == 0.0 { 1.0 } else { dy } } else { (middle.0 - from.0) / if dx == 0.0 { 1.0 } else { dx } };
                    let long = if long.is_finite() && long > 0.0 { long } else { 1.0 };
                    (from.0 + dx * long, from.1 + dy * long)
                };
                let (a, b) = (depth(corners[1], corners[2]), depth(corners[0], corners[3]));
                path.line(a.0, a.1);
                path.line(b.0, b.1);
                path.turn(&place.matrix);
                let mut clip = self.list.clips[place.clip as usize].clone();
                self.clip_path(&mut clip, &path);
                let clipped = Place { matrix: place.matrix, clip: self.add_clip(clip) };
                self.rounded(&clipped, rect, radii, Some((inside, inner_radii(radii, border))), Painter::plain(color));
            } else {
                corners[1..].iter().for_each(|corner| path.line(corner.0, corner.1));
                self.shape(place, path, false, Painter::plain(color));
            }
        }
    }
    fn broken_line(&mut self, place: &Place, path: Path, width: f32, (word, color): (Word, u32)) {
        let mut long = 0.0;
        for index in 0..path.parts.len() {
            let points = path.part(index);
            long += points.windows(2).map(|pair| color::length_of(pair[1].0 - pair[0].0, pair[1].1 - pair[0].1)).sum::<f32>();
            if path.parts[index].1 && points.len() > 1 {
                let (a, b) = (points[points.len() - 1], points[0]);
                long += color::length_of(b.0 - a.0, b.1 - a.1);
            }
        }
        // Штрихов должно поместиться целое число.
        let dotted = word == w::dotted;
        let (dash, gap) = if dotted { (0.01, width * 2.0) } else { (width * 2.0, width) };
        let count = floor(long / (dash + gap) + 0.5).max(1.0);
        let gap = (long / count - dash).max(0.01);
        let stroke = super::path::Stroke { width, cap: if dotted { w::round } else { w::butt }, join: w::miter, miter: 4.0, dash: alloc::vec![dash, gap], offset: if dotted { -gap / 2.0 } else { dash / 2.0 } };
        self.shape(place, path.stroke(&stroke), false, Painter::plain(color));
    }
    /// Рамка вокруг элемента, которая места не занимает.
    fn outline(&mut self, at: At) {
        let bx = &self.layout[at];
        let style = bx.style.clone();
        if bx.part != Part::Own || style.is(p::outline_style, w::none) || !Painter::is_seen(&style) || self.aim.is_some() {
            return;
        }
        let width = style.length(p::outline_width, 0.0).unwrap_or(0.0);
        let color = style.color(p::outline_color);
        if width <= 0.0 || color >> 24 == 0 {
            return;
        }
        let gap = style.length(p::outline_offset, 0.0).unwrap_or(0.0);
        let own = radii(&style, bx.w, bx.h);
        let rect = [0.0, 0.0, bx.w, bx.h];
        let grown = |by: f32| ([rect[0] - by, rect[1] - by, rect[2] + 2.0 * by, rect[3] + 2.0 * by], own.map(|(rx, ry)| if rx > 0.0 && ry > 0.0 { ((rx + by).max(0.0), (ry + by).max(0.0)) } else { (0.0, 0.0) }));
        let (outer, inner) = (grown(gap + width), grown(gap));
        let place = self.place(at);
        self.rounded(&place, outer.0, &outer.1, Some(inner), Painter::plain(color));
    }
    /// Тонкая полоска справа или снизу: видно, что содержимое прокручивается и на каком оно месте.
    fn scroll_bars(&mut self, at: At) {
        let bx = &self.layout[at];
        if self.aim.is_some() || bx.sort == Sort::Image || !bx.scrolls() || self.is_page(at) || !Painter::is_seen(&bx.style) || bx.style.is(p::scrollbar_width, w::none) {
            return;
        }
        let room = self.layout.scroll_room(at);
        let scroll = scroll_of(self.dom, bx.node);
        let (wide, high) = (bx.w - bx.border[LEFT] - bx.border[RIGHT], bx.h - bx.border[TOP] - bx.border[BOTTOM]);
        let place = self.place(at).moved(bx.border[LEFT], bx.border[TOP]);
        let tint = Painter::plain(color::rgba(128, 128, 128, 150));
        const THICK: f32 = 5.0;
        let shows = |prop: Prop| matches!(bx.style.word(prop), w::auto | w::scroll);
        let bar = |size: f32, room: f32, at: f32| {
            let long = (size * size / (size + room)).max(24.0).min(size);
            (long, (size - long) * (at / room))
        };
        if shows(p::overflow_y) && room.1 > 0.5 && high > 30.0 {
            let (long, from) = bar(high, room.1, scroll.1);
            self.rounded(&place, [wide - THICK - 2.0, from + 2.0, THICK, long - 4.0], &[(2.5, 2.5); 4], None, tint);
        }
        if shows(p::overflow_x) && room.0 > 0.5 && wide > 30.0 {
            let (long, from) = bar(wide, room.0, scroll.0);
            self.rounded(&place, [from + 2.0, high - THICK - 2.0, long - 4.0, THICK], &[(2.5, 2.5); 4], None, tint);
        }
    }

    // ───────── Текст ─────────

    fn text(&mut self, at: At) {
        let layout = self.layout;
        let Some(inline) = &layout[at].inline else { return };
        let (_, inner) = self.places_of(at);
        let clip = self.list.clips[inner.clip as usize].area;
        for line in &inline.lines {
            // Строка целиком выше или ниже видимого места.
            if inner.is_plain() && self.aim.is_none() {
                let y = inner.matrix[5] + line.y;
                if y > clip[3] as f32 + 100.0 || y + line.h < clip[1] as f32 - 100.0 {
                    continue;
                }
            }
            for frag in &inline.frags[line.from as usize..line.to as usize] {
                let span = &inline.spans[frag.span as usize];
                let shift = layout.span_shift(at, frag.span);
                let place = inner.moved(shift.0, shift.1);
                let rect = [frag.x, frag.y, frag.w, frag.h];
                match frag.what {
                    Do::Open => {
                        if !span.real || !Painter::is_seen(&span.style) {
                            continue;
                        }
                        self.aimed(&place, rect, &span.style, span.node);
                        if self.aim.is_some() {
                            continue;
                        }
                        let side = |list: &[Prop; 4]| -> [f32; 4] { core::array::from_fn(|side| span.style.length(list[side], layout[at].w).unwrap_or(0.0)) };
                        let mut border: [f32; 4] = core::array::from_fn(|side| span.style.border(side));
                        if !span.left {
                            border[LEFT] = 0.0;
                        }
                        if !span.right {
                            border[RIGHT] = 0.0;
                        }
                        self.dress(&span.style, &place, rect, &border, &side(&props::PADDING), [span.left, span.right], false);
                    }
                    Do::Text => {
                        self.aimed(&place, rect, &span.style, span.node);
                        if self.aim.is_some() || !Painter::is_seen(&span.style) {
                            continue;
                        }
                        let text = &inline.text[frag.from as usize..frag.to as usize];
                        self.letters(&span.style, &place, (frag.x, frag.y), text, frag.extra, frag.tail);
                        self.lines_at_text(&span.style, span.node, &place, rect);
                    }
                    _ => {}
                }
            }
        }
        // Всё, что стоит в строках коробками, рисуется вместе с ними.
        for kid in &layout[at].kids {
            if layout[*kid].role == Role::Atom && !self.is_raised(*kid) && !self.is_far(*kid) {
                self.stack(*kid, false);
            }
        }
    }
    /// Записать буквы. `x`, `y` — левый верхний угол места, где стоят буквы, без межстрочных промежутков.
    pub fn letters(&mut self, style: &Rc<Style>, place: &Place, spot: (f32, f32), text: &str, extra: f32, tail: Tail) {
        self.letters_with(style, place, spot, text, extra, tail, None);
    }
    /// То же, но краска может быть своя, а не из свойства `color`.
    #[allow(clippy::too_many_arguments)]
    pub fn letters_with(&mut self, style: &Rc<Style>, place: &Place, (x, y): (f32, f32), text: &str, extra: f32, tail: Tail, paint: Option<Paint>) {
        let font = self.fonts.of(style);
        let (look, size, ascent) = {
            let font = &self.fonts.list[font as usize];
            (font.look, font.size, font.ascent)
        };
        let color = if style.is(p::text_fill, w::current) { style.color(p::color) } else { style.color(p::text_fill) };
        let clipped = last_layer(style.get(p::background_clip)) == w::text;
        if size < 0.5 || color >> 24 == 0 && !clipped && paint.is_none() {
            return;
        }
        let (letter_gap, word_gap) = (style.length(p::letter_spacing, 0.0).unwrap_or(0.0), style.length(p::word_spacing, 0.0).unwrap_or(0.0));
        let from = self.list.glyphs.len();
        let (mut at, mut before) = (x, '\0');
        let ending = match tail {
            Tail::None => "",
            Tail::Dots => "…",
            Tail::Hyphen => "-",
        };
        for letter in text.chars().chain(ending.chars()) {
            at += self.fonts.pair(font, before, letter);
            before = letter;
            if letter == ' ' {
                at += self.fonts.letter(font, ' ') + letter_gap + word_gap + extra;
                continue;
            }
            let wide = self.fonts.letter(font, letter);
            if wide > 0.0 && letter != '\u{A0}' {
                let (face, glyph, _) = self.fonts.glyph(look.face, letter);
                self.list.glyphs.push(Glyph { x: at, face, glyph });
            }
            at += wide + letter_gap;
        }
        if self.list.glyphs.len() == from {
            return;
        }
        let base = y + ascent;
        let own = (from, self.list.glyphs.len());
        if !style.is(p::text_shadow, w::none) {
            for shadow in style.get(p::text_shadow).layers().iter().rev() {
                let parts = shadow.parts();
                let size_of = |at: usize| parts.get(at).and_then(|part| part.length(0.0)).unwrap_or(0.0);
                let Some(tint) = parts.get(4) else { continue };
                // Размытая тень букв — просто бледнее: сами буквы мелкие, и настоящего размытия не разглядеть.
                let blur = size_of(2);
                let tint = faded(style.tint(tint), if blur > 0.0 { (2.0 / blur).clamp(0.12, 0.8) } else { 1.0 });
                if tint >> 24 != 0 {
                    self.run(own, &place.moved(size_of(0), size_of(1)), base, size, look, (x, at), Painter::plain(tint));
                }
            }
        }
        let paint = if let Some(paint) = paint { paint } else if clipped && color >> 24 != 255 { self.text_paint(style, place, [x, y, at - x, size * 1.2]).unwrap_or(Painter::plain(color)) } else { Painter::plain(color) };
        self.run(own, place, base, size, look, (x, at), paint);
    }
    /// `background-clip: text`: буквы закрашены переливом фона.
    fn text_paint(&mut self, style: &Style, place: &Place, rect: [f32; 4]) -> Option<Paint> {
        let image = style.get(p::background_image).layers().first()?;
        let gradient = super::shade::css(image, style, rect, &place.matrix)?;
        Some(self.gradient(gradient))
    }
    /// Отправить в опись буквы с номерами от `from` до `to`. Место каждой пока считано от угла `place`.
    #[allow(clippy::too_many_arguments)]
    fn run(&mut self, (from, to): (usize, usize), place: &Place, base: f32, size: f32, look: Look, (left, right): (f32, f32), paint: Paint) {
        let m = place.matrix;
        if place.is_plain() {
            let line = round(m[5] + base) as i32;
            let tall = ceil(size * 1.4) as i32;
            let area = [floor(m[4] + left) as i32 - tall / 3 - 1, line - tall, ceil(m[4] + right) as i32 + tall / 3 + 1, line + tall / 2];
            if is_empty(cross(area, self.list.clips[place.clip as usize].area)) {
                return;
            }
            // Тень и сами буквы стоят на разных местах, поэтому у каждой записи свои буквы.
            let start = self.list.glyphs.len();
            for index in from..to {
                let glyph = self.list.glyphs[index];
                self.list.glyphs.push(Glyph { x: glyph.x + m[4], ..glyph });
            }
            return self.push(area, place.clip, What::Text { from: start as u32, to: self.list.glyphs.len() as u32, size, look, base: line, paint });
        }
        // Повёрнутые и растянутые буквы рисуются как обычные фигуры.
        let mut path = Path::new(place.zoom());
        for index in from..to {
            let glyph = self.list.glyphs[index];
            let face = self.fonts.face(glyph.face);
            let scale = size / face.units.max(1) as f32;
            let lean = if look.slant { 0.2 * scale } else { 0.0 };
            face.outline(glyph.glyph, &mut Tracer { path: &mut path, matrix: [scale, 0.0, lean, -scale, glyph.x, base] });
        }
        self.shape(place, path, false, paint);
    }
    /// Подчёркивание и зачёркивание: их задаёт не только сам элемент, но и любой из тех, внутри кого он стоит.
    fn lines_at_text(&mut self, style: &Style, node: Id, place: &Place, rect: [f32; 4]) {
        let mut up = node;
        while up != 0 && self.dom[up].kind == Kind::Element {
            let Some(own) = self.dom[up].style.clone() else { return };
            if !own.is(p::text_decoration_line, w::none) {
                self.decoration(&own, style, place, rect);
            }
            // Стоящая в строке коробка и вынутая из потока чужих линий не получают.
            if matches!(own.word(p::display), w::inline_block | w::inline_flex | w::inline_grid | w::inline_table) || !own.is(p::float, w::none) || matches!(own.word(p::position), w::absolute | w::fixed) {
                return;
            }
            up = self.dom.parent_or_host(up);
        }
    }
    fn decoration(&mut self, own: &Style, text: &Style, place: &Place, rect: [f32; 4]) {
        let size = text.font_size();
        let color = own.color(p::text_decoration_color);
        let thick = own.length(p::text_decoration_thickness, size).unwrap_or_else(|| crate::font::line_width(size)).max(1.0);
        let ascent = rect[3] * 0.81;
        for part in own.get(p::text_decoration_line).parts() {
            let y = rect[1] + match part.word() {
                Some(w::underline) => ascent + own.length(p::text_underline_offset, size).unwrap_or((size / 10.0).max(1.0)),
                Some(w::line_through) => ascent - size * 0.28,
                Some(w::overline) => 0.0,
                _ => continue,
            };
            let y = if place.is_plain() { round(y + place.matrix[5]) - place.matrix[5] } else { y };
            let kind = own.word(p::text_decoration_style);
            if matches!(kind, w::dotted | w::dashed) {
                let mut path = Path::new(place.zoom());
                path.start(rect[0], y + thick / 2.0);
                path.line(rect[0] + rect[2], y + thick / 2.0);
                self.broken_line(place, path, thick, (kind, color));
                continue;
            }
            self.rect(place, [rect[0], y, rect[2], thick], Painter::plain(color));
            if kind == w::double {
                self.rect(place, [rect[0], y + 2.0 * thick, rect[2], thick], Painter::plain(color));
            }
        }
    }
    /// Знак перед пунктом списка.
    fn marker(&mut self, at: At) {
        let layout = self.layout;
        let bx = &layout[at];
        let Some(text) = bx.marker() else { return };
        if !Painter::is_seen(&bx.style) || self.aim.is_some() {
            return;
        }
        let (_, place) = self.places_of(at);
        let style = bx.style.clone();
        let font = self.fonts.of(&style);
        let ascent = self.fonts.list[font as usize].ascent;
        let y = bx.first_base.get().unwrap_or(bx.inner_y() + ascent) - ascent;
        // Кружки и квадратики рисуются фигурами: в шрифтах они разного размера.
        let offset = floor(ascent * 2.0 / 3.0);
        let side = floor((offset + 1.0) / 2.0);
        let (x, top) = (-offset - 7.0, y + floor(3.0 * (ascent - offset) / 2.0));
        let (middle, half) = ((x + side / 2.0, top + side / 2.0), side / 2.0);
        let paint = Painter::plain(style.color(p::color));
        let mut path = Path::new(place.zoom());
        match text {
            "•" => path.ellipse(middle.0, middle.1, half, half),
            "◦" => {
                path.ellipse(middle.0, middle.1, half - 0.5, half - 0.5);
                path = path.stroke(&super::path::Stroke { width: 1.0, cap: w::butt, join: w::miter, miter: 4.0, dash: Vec::new(), offset: 0.0 });
            }
            "▪" => return self.rect(&place, [x, top, side, side], paint),
            text => {
                let wide = self.fonts.width(font, text) + self.fonts.letter(font, ' ');
                return self.letters(&style, &place, (bx.inner_x().min(0.0) - wide, y), text, 0.0, Tail::None);
            }
        }
        self.shape(&place, path, false, paint);
    }
}
/// Перо, которое переводит буквы шрифта в точки страницы.
struct Tracer<'a> {
    path: &'a mut Path,
    matrix: Matrix,
}
impl crate::font::ttf::Pen for Tracer<'_> {
    fn start(&mut self, x: f32, y: f32) {
        let (x, y) = apply(&self.matrix, x, y);
        self.path.start(x, y);
    }
    fn line(&mut self, x: f32, y: f32) {
        let (x, y) = apply(&self.matrix, x, y);
        self.path.line(x, y);
    }
    fn curve(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        let ((cx, cy), (x, y)) = (apply(&self.matrix, cx, cy), apply(&self.matrix, x, y));
        self.path.curve(cx, cy, x, y);
    }
}

// ───────── Мелочи ─────────

fn is_placed(layout: &Layout, at: At) -> bool {
    layout[at].part != Part::Nameless && !layout[at].style.is(p::position, w::r#static)
}
/// Заводит ли коробка свой слой.
fn makes_layer(layout: &Layout, at: At) -> bool {
    let bx = &layout[at];
    let style = &*bx.style;
    if bx.part == Part::Nameless {
        return false;
    }
    let position = style.word(p::position);
    let numbered = !style.is(p::z_index, w::auto) && (position != w::r#static || bx.up != 0 && matches!(layout[bx.up].sort, Sort::Flex | Sort::Grid));
    numbered || matches!(position, w::fixed | w::sticky) || style.number(p::opacity) < 1.0 || is_turned(style) || !matches!(style.word(p::mix_blend_mode), w::normal | w::none) || !style.is(p::filter, w::none) || !style.is(p::backdrop_filter, w::none) || !style.is(p::clip_path, w::none) || !style.is(p::mask_image, w::none) || style.is(p::isolation, w::isolate)
}
/// Прямоугольник на экране, прижатый к целым точкам: так у линий чёткие края.
pub fn snapped(place: &Place, rect: [f32; 4]) -> Area {
    let (x, y) = (rect[0] + place.matrix[4], rect[1] + place.matrix[5]);
    let edge = |value: f32| round(value.clamp(-1e6, 1e6)) as i32;
    [edge(x), edge(y), edge(x + rect[2]), edge(y + rect[3])]
}
pub fn around(bounds: [f32; 4]) -> Area {
    let edge = |value: f32| value.clamp(-1e6, 1e6);
    [floor(edge(bounds[0])) as i32, floor(edge(bounds[1])) as i32, ceil(edge(bounds[2])) as i32, ceil(edge(bounds[3])) as i32]
}
fn mark_edges(mark: u32, edges: &[Edge]) -> u32 {
    edges.iter().fold(mark, |mark, edge| edge.iter().fold(mark, |mark, one| mix(mark, one.to_bits())))
}
fn add_edges(edges: &mut Vec<Edge>, path: &Path) {
    for index in 0..path.parts.len() {
        let points = path.part(index);
        for (at, a) in points.iter().enumerate() {
            let b = points[(at + 1) % points.len()];
            // Горизонтальный отрезок ничего не закрашивает.
            if a.1 != b.1 {
                edges.push([a.0, a.1, b.0, b.1]);
            }
        }
    }
}
pub fn shrunk(rect: [f32; 4], by: &[f32; 4]) -> [f32; 4] {
    [rect[0] + by[LEFT], rect[1] + by[TOP], (rect[2] - by[LEFT] - by[RIGHT]).max(0.0), (rect[3] - by[TOP] - by[BOTTOM]).max(0.0)]
}
/// Радиусы углов. Если соседние вместе длиннее стороны, все уменьшаются поровну.
pub fn radii(style: &Style, width: f32, height: f32) -> [(f32, f32); 4] {
    let mut radii = props::RADIUS.map(|prop| {
        let parts = style.get(prop).parts();
        let across = parts.first().and_then(|part| part.length(width)).unwrap_or(0.0).max(0.0);
        let down = parts.get(1).or(parts.first()).and_then(|part| part.length(height)).unwrap_or(0.0).max(0.0);
        (across, down)
    });
    let sums = [(radii[0].0 + radii[1].0, width), (radii[3].0 + radii[2].0, width), (radii[0].1 + radii[3].1, height), (radii[1].1 + radii[2].1, height)];
    let part = sums.iter().filter(|(sum, _)| *sum > 0.0).map(|(sum, side)| side / sum).fold(1.0, f32::min);
    if part < 1.0 {
        radii.iter_mut().for_each(|one| *one = (one.0 * part, one.1 * part));
    }
    radii
}
/// Радиусы внутреннего края рамки.
pub fn inner_radii(radii: &[(f32, f32); 4], border: &[f32; 4]) -> [(f32, f32); 4] {
    let sides = [(LEFT, TOP), (RIGHT, TOP), (RIGHT, BOTTOM), (LEFT, BOTTOM)];
    core::array::from_fn(|at| ((radii[at].0 - border[sides[at].0]).max(0.0), (radii[at].1 - border[sides[at].1]).max(0.0)))
}
/// Слово последнего слоя: по нему обрезается цвет фона.
fn last_layer(val: &Val) -> Word {
    val.layers().last().and_then(Val::word).unwrap_or(w::border_box)
}
fn filters(style: &Style) -> Vec<Filter> {
    let mut list = Vec::new();
    for part in style.get(p::filter).parts() {
        let Val::Func(func) = part else { continue };
        let args = &func.args;
        let number = |usual: f32| match args.first() {
            Some(Val::Dim(number, crate::css::value::Unit::Percent)) => number / 100.0,
            Some(val) => val.number().unwrap_or(usual),
            None => usual,
        };
        let same = |k: f32| Filter::Colors([k, 0.0, 0.0, 0.0, 0.0, k, 0.0, 0.0, 0.0, 0.0, k, 0.0]);
        // Доля каждого цвета в яркости.
        const LIGHT: [f32; 3] = [0.2126, 0.7152, 0.0722];
        let toward = |k: f32| {
            let mut table = [0.0; 12];
            for row in 0..3 {
                for column in 0..3 {
                    table[row * 4 + column] = LIGHT[column] * (1.0 - k) + if row == column { k } else { 0.0 };
                }
            }
            Filter::Colors(table)
        };
        list.push(match func.name {
            w::blur => Filter::Blur(args.first().and_then(|val| val.length(0.0)).unwrap_or(0.0)),
            w::brightness => same(number(1.0)),
            w::contrast => {
                let k = number(1.0);
                let add = 0.5 - 0.5 * k;
                Filter::Colors([k, 0.0, 0.0, add, 0.0, k, 0.0, add, 0.0, 0.0, k, add])
            }
            w::grayscale => toward(1.0 - number(1.0).min(1.0)),
            w::saturate => toward(number(1.0)),
            w::invert => {
                let k = number(1.0).min(1.0);
                let own = 1.0 - 2.0 * k;
                Filter::Colors([own, 0.0, 0.0, k, 0.0, own, 0.0, k, 0.0, 0.0, own, k])
            }
            w::sepia => {
                let k = number(1.0).min(1.0);
                let table = [0.393, 0.769, 0.189, 0.0, 0.349, 0.686, 0.168, 0.0, 0.272, 0.534, 0.131, 0.0];
                Filter::Colors(core::array::from_fn(|at| table[at] * k + if at % 5 == 0 { 1.0 - k } else { 0.0 }))
            }
            w::hue_rotate => {
                let angle = match args.first() {
                    Some(Val::Dim(number, _)) => number.to_radians(),
                    _ => 0.0,
                };
                let (c, s) = (crate::float::cos(angle), crate::float::sin(angle));
                let sines = [[-0.213, -0.715, 0.928], [0.143, 0.140, -0.283], [-0.787, 0.715, 0.072]];
                let light = [0.213, 0.715, 0.072];
                let mut table = [0.0; 12];
                for row in 0..3 {
                    for column in 0..3 {
                        let own = if row == column { 1.0 } else { 0.0 };
                        table[row * 4 + column] = light[column] + c * (own - light[column]) + s * sines[row][column];
                    }
                }
                Filter::Colors(table)
            }
            w::drop_shadow => {
                let sizes: Vec<f32> = args.iter().filter_map(|arg| arg.length(0.0)).collect();
                let tint = args.iter().find(|arg| matches!(arg, Val::Color(_) | Val::Word(w::current))).map_or(style.color(p::color), |arg| style.tint(arg));
                let size = |at: usize| sizes.get(at).copied().unwrap_or(0.0);
                Filter::Shadow { x: round(size(0)) as i32, y: round(size(1)) as i32, sigma: size(2), color: tint }
            }
            _ => continue,
        });
    }
    list
}
impl Painter<'_> {
    /// Фигура из `clip-path`.
    fn clip_shape(&self, style: &Style, place: &Place, (wide, high): (f32, f32)) -> Option<Path> {
        let val = style.get(p::clip_path).parts().first()?;
        let Val::Func(func) = val else { return None };
        let mut path = Path::new(place.zoom());
        let args: Vec<&Val> = func.args.iter().filter(|arg| **arg != crate::css::value::COMMA).collect();
        let position = args.iter().position(|arg| arg.is(w::at));
        let point = |at: usize, base: f32, low: Word, high_word: Word| match args.get(at) {
            Some(Val::Word(word)) if *word == low => 0.0,
            Some(Val::Word(word)) if *word == high_word => base,
            Some(val) => val.length(base).unwrap_or(base / 2.0),
            None => base / 2.0,
        };
        let middle = position.map_or((wide / 2.0, high / 2.0), |at| (point(at + 1, wide, w::left, w::right), point(at + 2, high, w::top, w::bottom)));
        let radius = |at: usize, base: f32, near: f32, far: f32| match args.get(at).filter(|_| position.is_none_or(|end| at < end)) {
            Some(Val::Word(w::farthest_side)) => near.max(far),
            Some(Val::Word(_)) | None => near.min(far),
            Some(val) => val.length(base).unwrap_or(0.0),
        };
        match func.name {
            w::inset => {
                let end = args.iter().position(|arg| arg.is(w::round)).unwrap_or(args.len());
                let sides: Vec<&Val> = args[..end].to_vec();
                let side = |at: usize, base: f32| {
                    let at = match (at, sides.len()) {
                        (_, 1) => 0,
                        (at, 2) => at % 2,
                        (3, 3) => 1,
                        (at, _) => at,
                    };
                    sides.get(at).and_then(|val| val.length(base)).unwrap_or(0.0)
                };
                let by = [side(0, high), side(1, wide), side(2, high), side(3, wide)];
                let radius = args.get(end + 1).and_then(|val| val.length(wide)).unwrap_or(0.0);
                path.rounded(shrunk([0.0, 0.0, wide, high], &by), &[(radius, radius); 4]);
            }
            w::circle => {
                let base = color::length_of(wide, high) / core::f32::consts::SQRT_2;
                let near = middle.0.min(middle.1).min(wide - middle.0).min(high - middle.1);
                let far = middle.0.max(middle.1).max(wide - middle.0).max(high - middle.1);
                let radius = radius(0, base, near, far);
                path.ellipse(middle.0, middle.1, radius, radius);
            }
            w::ellipse => {
                let (rx, ry) = (radius(0, wide, middle.0, wide - middle.0), radius(1, high, middle.1, high - middle.1));
                path.ellipse(middle.0, middle.1, rx, ry);
            }
            w::polygon => {
                let numbers: Vec<&&Val> = args.iter().filter(|arg| arg.word().is_none()).collect();
                for (index, pair) in numbers.chunks_exact(2).enumerate() {
                    let (x, y) = (pair[0].length(wide).unwrap_or(0.0), pair[1].length(high).unwrap_or(0.0));
                    if index == 0 { path.start(x, y) } else { path.line(x, y) }
                }
            }
            w::path => {
                let text = args.iter().find_map(|arg| if let Val::Text(text) = arg { Some(text.clone()) } else { None })?;
                path = super::path::read(&text, place.zoom());
            }
            _ => return None,
        }
        path.turn(&place.matrix);
        Some(path)
    }
}
/// Поставить картинку размером `size` в прямоугольник `rect`: матрица из точек экрана в точки картинки.
pub fn mapping(matrix: &Matrix, rect: [f32; 4], size: (f32, f32)) -> Matrix {
    let to = [rect[2] / size.0.max(1e-6), 0.0, 0.0, rect[3] / size.1.max(1e-6), rect[0], rect[1]];
    back(&shape::join(matrix, &to)).unwrap_or(SAME)
}
