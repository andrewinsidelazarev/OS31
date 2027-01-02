//! Рисование страницы: от раскладки до точек экрана.
//!
//! 1. `list.rs` обходит страницу и составляет опись: что нарисовать и в каком порядке.
//! 2. Экран поделён на плитки. Для каждой считается пометка — число, которое зависит от всего, что её задевает. Пометка прежняя —
//!    плитка не изменилась, и рисовать её незачем.
//! 3. Изменившиеся плитки рисуются полосами (`ink.rs`) и сразу отдаются программе. Целого экрана в памяти нет нигде: полоса в 24
//!    строки занимает в тридцать раз меньше.
//!
//! Остальные файлы: `path.rs` — контуры, `shade.rs` — фоны и переливы, `image.rs` — картинки, `svg.rs` — рисунки из линий,
//! `control.rs` — поля ввода, `glyphs.rs` — запас готовых букв.
pub mod control;
pub mod glyphs;
pub mod image;
pub mod pool;
pub mod ink;
pub mod list;
pub mod path;
pub mod shade;
mod scroll;
mod draft;
pub use draft::Draft;
pub use scroll::MoveRows;
pub mod svg;

use crate::{
    dom::Id,
    float::floor,
    font::Fonts,
    world::World,
};
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU32, Ordering};
use image::Stock;
use ink::{Area, Canvas, Ink, Tools, cross, is_empty, premultiplied};
use list::{Filter, List, Paint, Painter, What};

/// Номер, который не повторяется: им отличают одну распакованную картинку от другой.
pub fn serial() -> u32 {
    static NEXT: AtomicU32 = AtomicU32::new(1);
    let next = NEXT.load(Ordering::Relaxed);
    NEXT.store(next + 1, Ordering::Relaxed);
    next
}
/// Плитка экрана.
const TILE: (i32, i32) = (40, 24);

// 32 столбца по 40 точек, дополнительная строка для неполного шага.
// top=0 оставляет обычное сравнение плиток для произвольных окон.
struct Bands {
    top: i32,
    phase: i32,
    rows: [u32; 720 / scroll::LINE as usize + 1],
}
impl Bands {
    fn new() -> Self { Self { top:0, phase:0, rows:[0;91] } }
    fn force(&mut self, col:i32) {
        if self.top != 0 { for mask in &mut self.rows { *mask |= 1<<col } }
    }
}

/// Узкие полосы (например, бегунок скролла) отправляем одним прямоугольником.
/// Две верхние строки плиток оставляем отдельными для панели браузера.
/// Не больше обычной полосы 1280×24, с учётом выравнивания строк RGB565.
fn changed_regions(size: (i32,i32), before: &[u32], after: &[u32], bands:&Bands) -> Vec<Area> {
    let columns = (size.0 + TILE.0 - 1) / TILE.0;
    // У последней плитки шапки и первой полосы документа общая
    // граница, даже когда высота меню не кратна восьми строкам.
    let boundary=if bands.top!=0 {bands.top} else {size.1};
    let rows = (boundary+TILE.1-1)/TILE.1;
    let extra = if bands.top != 0 {
        (size.1+bands.phase-1)/scroll::LINE+1-(bands.top+bands.phase)/scroll::LINE
    } else { 0 };
    let mut result = Vec::<Area>::new();
    let mut above = alloc::vec![usize::MAX; columns as usize];
    for row in 0..rows+extra {
        let line = row - rows + (bands.top+bands.phase)/scroll::LINE;
        let (top,bottom) = if row < rows {
            (row*TILE.1, ((row+1)*TILE.1).min(boundary))
        } else {
            let y = line*scroll::LINE-bands.phase;
            (y.max(bands.top), (y+scroll::LINE).min(size.1))
        };
        let changed = |c: i32| {
            if row >= rows { return bands.rows[line as usize] & (1<<c) != 0 }
            let at = (row * columns + c) as usize;
            before.get(at) != Some(&after[at])
        };
        let mut c = 0;
        while c < columns {
            if !changed(c) { c += 1; continue }
            let start = c;
            while c < columns && changed(c) { c += 1 }
            let (left, right) = (start * TILE.0, (c * TILE.0).min(size.0));
            let slot = &mut above[start as usize];
            if let Some(prev) = result.get_mut(*slot)
                && prev[1] >= 48 && prev[2] == right && prev[3] == top
                && ((right - left + 1) & !1) * (bottom - prev[1]) <= 1280 * 24 {
                prev[3] = bottom;
                continue;
            }
            *slot = result.len();
            result.push([left, top, right, bottom]);
        }
    }
    result
}

#[test]
fn split_damage_follows_document_even_across_tile_and_viewport_edges() {
    let marks = [0; 32*30];
    for phase in 0..8 {
        let mut bands = Bands::new();
        bands.top = 96;
        bands.phase = phase;
        bands.rows[12] = 1;
        bands.rows[15] = 3 << 5;
        bands.rows[16] = 3 << 5;
        bands.rows[89] = 1 << 31;
        bands.rows[90] = 1 << 31;
        assert_eq!(changed_regions((1280,720), &marks, &marks, &bands), [
            [0,96,40,104-phase], [200,120-phase,280,136-phase], [1240,712-phase,1280,720]]);
    }
}

#[test]
fn narrow_bar_needs_only_one_upload_below_the_panel() {
    let regions = |size, before:&[u32], after:&[u32]| changed_regions(size, before, after, &Bands::new());
    // Край экрана может проходить посреди последней плитки.
    let mut marks = [0; 32*30];
    for row in marks.chunks_exact_mut(32) { row[31] = 1 }
    let blank = [0; 32*30];
    assert_eq!(regions((1279,720), &blank, &marks), [
        [1240,0,1279,24], [1240,24,1279,48], [1240,48,1279,720]]);
    marks[12*32+31] = 0;
    assert_eq!(&regions((1280,720), &blank, &marks)[2..], &[
        [1240,48,1280,288], [1240,312,1280,720]]);
    for area in regions((1280,720), &[], &marks) {
        assert!((area[2]-area[0])*(area[3]-area[1]) <= 1280*24);
    }
}

/// Всё, что рисованию нужно помнить от раза к разу.
#[derive(Default)]
pub struct Brush {
    /// Аппаратная лента. Программный рендер не зависит от её ограничений.
    pub tang: bool,
    pub tools: Tools,
    marks: Vec<u32>,
    scroll: scroll::Scroll,
    uploaded: scroll::Uploaded,
    pixels: scroll::Pixels,
    check_pixels: bool,
    covers: Vec<Area>,
    pub column: Option<Area>,
    rail: bool,
    fixed: bool,
    sticky: bool,
    size: (i32, i32),
    dots: Vec<u16>,
}
impl Brush {
    pub fn committed(&mut self, top:i32, bottom:i32) {
        if self.size == (1280,720) {
            self.scroll.record(&mut self.uploaded,top,bottom);
        }
    }
    pub fn unsaved_rows(&mut self,y:i32,rows:i32) {
        self.uploaded.invalidate(y,rows);
        // Список ключей не поместился, но полученные Tang пиксели
        // известны. Обновление существующей таблицы не выделяет память.
        self.pixels.sent(y,rows,&self.dots);
    }
    pub fn begin_strip(&mut self) {
        self.uploaded = Default::default();
        self.pixels=Default::default();
        self.check_pixels=false;
    }
    pub fn check_strip(&mut self,top:i32,allocate:bool) {
        if allocate { self.pixels.open(top) }
        else if !self.pixels.matches_top(top) { self.pixels=Default::default() }
        self.pixels.separate_rail=self.tang;
        self.check_pixels=true;
    }
    /// До подтверждения SCREEN_PAN полоса не считается показанной.
    pub fn sent_rows(&mut self, preview: &mut Preview, y:i32, rows:i32) {
        self.pixels.sent(y,rows,&self.dots);
        if y < 0 || rows <= 0 || y < preview.span.0 || y+rows > preview.span.1 { return }
        if preview.keys.is_empty() {
            preview.keys = scroll::preview_keys(&preview.list,preview.top);
        }
        self.uploaded.note(preview.top,&preview.keys,y,rows);
    }
    /// Видеоконтроллер уже показал соседний участок той же страницы.
    pub fn after_pan(&self) -> bool { self.scroll.shifted }
    pub fn shifted(&mut self) { self.scroll.shifted() }
    pub fn shifted_below(&mut self, top: i32) {
        self.scroll.shifted();
        self.scroll.held = top;
    }
    pub fn pan_top(&self) -> Option<i32> { self.scroll.header() }
    // Высокую боковую панель оставляем в холсте. Для маленьких
    // значков вырезаем только их прямоугольник. В ленте под ними
    // хранятся строки документа. Все части сдвигаются в одном FLIP.
    pub fn moving_regions(&self) -> Option<(Vec<u16>,Option<Area>,Vec<Area>)> {
        if self.size != (1280,720) || self.covers.is_empty() { return None }
        let mut column = None;
        let mut pins = Vec::new();
        let mut bounds = [0,0,1280,720];
        for &[l,t,r,b] in &self.covers {
            if b-t > 280 && (l >= 640 || r <= 640) && column.is_none() {
                let left = l & !1;
                let right = (r+1)&!1;
                if l>=640 {
                    bounds[2]=left;
                    column=Some([left,0,1280,720]);
                } else {
                    bounds[0]=right;
                    column=Some([0,0,right,720]);
                }
            } else if b-t <= 180 && self.fixed {
                pins.push([l&!1,t,(r+1)&!1,b]);
            } else { return None }
        }
        let mut parts = alloc::vec![bounds];
        for &pin in &pins {
            let mut next = Vec::new();
            for a in parts {
                let [l,t,r,b] = cross(a,pin);
                if l>=r || t>=b { next.push(a); continue }
                let [x,y,u,v]=a;
                for piece in [[x,y,u,t],[x,b,u,v],[x,t,l,b],[r,t,u,b]] {
                    if !is_empty(piece) { next.push(piece) }
                }
            }
            if next.len()>6 || next.is_empty() { return None }
            parts=next;
        }
        Some((parts.into_iter().flatten().map(|n|n as u16).collect(),column,pins))
    }
    pub fn can_pin(&self) -> bool { self.fixed && !self.sticky }
    pub(crate) fn relieve(&mut self) {
        // Отпечатки и положение ленты нужны даже после сборки мусора.
        self.dots = Vec::new();
        self.tools = Default::default();
    }
    /// Забыть, что на экране: в следующий раз рисуется всё.
    pub fn forget(&mut self) {
        self.begin_strip();
        self.marks.clear();
        self.scroll.clear();
    }
    /// То же, но только в этом месте экрана: там побывало что-то, кроме страницы.
    pub fn forget_in(&mut self, area: Area) {
        self.pixels=Default::default();
        self.scroll.clear();
        let columns = (self.size.0 + TILE.0 - 1) / TILE.0;
        for (at, mark) in self.marks.iter_mut().enumerate() {
            let (x, y) = (at as i32 % columns * TILE.0, at as i32 / columns * TILE.1);
            if x < area[2] && x + TILE.0 > area[0] && y < area[3] && y + TILE.1 > area[1] {
                *mark = !*mark;
            }
        }
    }
}
/// Исполнитель описи.
pub struct Player<'a> {
    pub list: &'a List,
    pub fonts: &'a mut Fonts,
    pub brush: &'a mut Brush,
}
impl Player<'_> {
    /// Нарисовать строки описи с `from` до `to` на холсте.
    pub fn play(&mut self, from: usize, to: usize, canvas: &mut Canvas) {
        let list = self.list;
        let mut at = from;
        while at < to {
            let item = &list.items[at];
            at += 1;
            let clip = &list.clips[item.clip as usize];
            let seen = !is_empty(cross(item.area, canvas.area));
            if let What::Layer { end, effect } = item.what {
                if seen {
                    self.layer(at, end as usize, effect as usize, item.area, item.clip, canvas);
                }
                at = end as usize;
                continue;
            }
            if !seen {
                continue;
            }
            let ink = |paint: &Paint| -> Ink {
                match *paint {
                    Paint::Plain(color) => Ink::Plain(color),
                    Paint::Gradient(number) => Ink::Gradient(&list.gradients[number as usize]),
                    Paint::Picture(number, shown) => Ink::Picture(&list.pictures[number as usize], shown),
                }
            };
            let tools = &mut self.brush.tools;
            match &item.what {
                What::Rect(paint) => tools.rect(canvas, item.area, clip, &list.edges, &ink(paint)),
                What::Round { outer, hole, paint } => tools.round(canvas, &list.rounds[*outer as usize], hole.map(|hole| &list.rounds[hole as usize]), clip, &list.edges, &ink(paint)),
                What::Shape { from, to, even_odd, paint } => tools.fill(canvas, item.area, &list.edges[*from as usize..*to as usize], *even_odd, clip, &list.edges, &ink(paint)),
                What::Shadow { body, radius, sigma, inner, hole, color } => tools.shadow(canvas, item.area, *body, *radius, *sigma, *inner, &list.rounds[*hole as usize], clip, &list.edges, *color, list.shadow_phase(at-1)),
                What::Text { from, to, size, look, base, paint } => {
                    let ink = ink(paint);
                    for glyph in &list.glyphs[*from as usize..*to as usize] {
                        // Буква стоит на четверти точки: ближе глаз не различает, а готовых рисунков нужно вчетверо меньше, чем могло бы.
                        let place = floor(glyph.x * 4.0 + 0.5) / 4.0;
                        let whole = floor(place);
                        let Fonts { glyphs, .. } = &mut *self.fonts;
                        if glyphs.find(glyph, *look, *size, ((place - whole) * 4.0) as u8).is_none() {
                            self.fonts.draw(glyph, *look, *size, ((place - whole) * 4.0) as u8);
                        }
                        let Some((spot, cover)) = self.fonts.glyphs.last() else { continue };
                        tools.glyph(canvas, [whole as i32 + spot.left as i32, base - spot.top as i32], spot.width as usize, cover, clip, &list.edges, &ink);
                    }
                }
                What::Layer { .. } => {}
            }
        }
    }
    fn layer(&mut self, from: usize, to: usize, effect: usize, area: Area, clip: u16, canvas: &mut Canvas) {
        let list = self.list;
        let effect = &list.effects[effect];
        let spill = effect.spill;
        let near = canvas.area;
        let own = cross([near[0] - spill, near[1] - spill, near[2] + spill, near[3] + spill], area);
        if is_empty(own) {
            return;
        }
        let mut layer = Canvas::new(own, 0);
        self.play(from, effect.masks.first().map_or(to, |mask| mask.from as usize), &mut layer);
        for filter in &effect.filters {
            match filter {
                Filter::Colors(table) => layer.recolor(table),
                Filter::Blur(sigma) => layer.blur(*sigma),
                Filter::Shadow { x, y, sigma, color } => {
                    let mut shadow = layer.tinted(*color, *x, *y);
                    shadow.blur(*sigma);
                    let mut both = Canvas::new(own, 0);
                    let free = ink::Clip { area: own, ..ink::Clip::default() };
                    self.brush.tools.merge(&mut both, &shadow, 1.0, crate::css::word::w::normal, &free, &[]);
                    self.brush.tools.merge(&mut both, &layer, 1.0, crate::css::word::w::normal, &free, &[]);
                    layer = both;
                }
            }
        }
        let mut whole: Option<Canvas> = None;
        for mask in &effect.masks {
            let mut one = Canvas::new(own, 0);
            self.play(mask.from as usize, mask.to as usize, &mut one);
            if mask.light {
                one.lights();
            }
            if let Some(under) = &whole {
                one.compose(under, mask.way);
            }
            whole = Some(one);
        }
        if let Some(mask) = &whole {
            layer.keep(mask);
        }
        self.brush.tools.merge(canvas, &layer, effect.part, effect.mode, &list.clips[clip as usize], &list.edges);
    }
}

/// Только опись соседних строк. Растр остаётся в видеопамяти Tang.
pub struct Preview {
    keys: Vec<u32>,
    top: i32,
    span: (i32,i32),
    list: List,
}
impl World {
    pub fn pan_limit(&self) -> i32 {
        if self.view.width != 1280.0 || self.view.height != 720.0 || self.layout.root == 0 { return 0 }
        if self.live.focus != 0 && self.dom[self.live.focus].connected() && self.typing(self.live.focus) { return 0 }
        crate::float::ceil(self.layout.scroll_room(self.layout.root).1) as i32
    }
    /// Слой готовим один раз, когда нет ввода. Прозрачный фон и предумноженная
    /// альфа. Вложение в чужой эффект и перекрытие сверху требуют обычного кадра.
    pub fn pan_layer(&mut self) -> Result<Option<Canvas>, ()> {
        if !self.brush.fixed { return Ok(None) }
        let (list,_) = self.describe(None);
        let mut area = [1280,720,0,0];
        let mut index = 0;
        let mut cursor = 0;
        while cursor < list.items.len() {
            let item = &list.items[cursor];
            let next = if let What::Layer {end,..} = item.what {end as usize} else {cursor+1};
            let rect = cross(item.area,[0,0,1280,720]);
            let (start,end) = list.fixed.get(index).copied().unwrap_or((usize::MAX,usize::MAX));
            if cursor < start && start < next { return Err(()) }
            if cursor >= start {
                if next > end { return Err(()) }
                if !is_empty(rect) {
                    area = [area[0].min(rect[0]),area[1].min(rect[1]),area[2].max(rect[2]),area[3].max(rect[3])];
                }
                if next == end { index += 1 }
            } else if !is_empty(cross(rect,area)) { return Err(()) }
            cursor = next;
        }
        if is_empty(area) { return Ok(None) }
        let [x,y,right,bottom] = area;
        let (w,h) = ((right-x) as usize,(bottom-y) as usize);
        if w > 448 || w*h > 16380 || w.next_multiple_of(8)*h > 20480 { return Err(()) }
        let mut result = Canvas::new(area,0);
        let mut player = Player {list:&list, fonts:&mut self.layout.fonts, brush:&mut self.brush};
        for &(start,end) in &list.fixed { player.play(start,end,&mut result) }
        // Холст AABBGGRR, плоскость Tang AARRGGBB.
        for color in &mut result.dots {
            *color = (*color & 0xff00ff00) | (*color & 255)<<16 | (*color>>16 & 255);
        }
        Ok(Some(result))
    }
    /// Подготовить полосу вне экрана. Здесь нет scroll-события или вызова JS.
    /// Выбираем середину соседнего окна, чтобы не повторять шапку на каждом стыке.
    pub fn pan_rows(&mut self, cache: &mut Option<Preview>, y: i32, rows: i32, send: &mut dyn FnMut(&[u16])) {
        self.update_rows(cache,y,rows,false,send);
    }
    // При повторном наполнении за краем окна не затираем сохранённые
    // точки фоном, если JS временно вытеснил исходный растр. При первом
    // заполнении всегда отправляем данные. Возвращаем факт вызова send.
    pub fn update_rows(&mut self, cache: &mut Option<Preview>, y:i32, rows:i32, buffered:bool, send:&mut dyn FnMut(&[u16])) -> bool {
        let limit = self.pan_limit();
        if cache.as_ref().is_none_or(|p| y < p.span.0 || y + rows > p.span.1) {
            *cache = None;
            // Стык двух описей не должен разрезать одну восьмёрку.
            // У конца страницы ограничение важнее выравнивания.
            let top = ((y - 348).div_euclid(scroll::LINE)*scroll::LINE).clamp(0,limit);
            let saved = core::mem::replace(&mut self.layout.scroll.1, top as f32);
            let bar = core::mem::replace(&mut self.bar_seen,false);
            self.stock.preview = true;
            // В тесноте описываем только соседние строки. Размер окна
            // для CSS и расчёта sticky не меняется.
            let free = (self.system.room)();
            let (lo,hi) = if free < 896 << 10 {
                let pad = if free < 448 << 10 { 32 } else { 96 };
                let first=(y-pad).div_euclid(scroll::LINE)*scroll::LINE;
                let last=(y+rows+pad+scroll::LINE-1)/scroll::LINE*scroll::LINE;
                ((first-top).max(0), (last-top).min(720))
            } else { (0,720) };
            let (list,_) = self.describe_band(None,Some((lo,hi)));
            self.stock.preview = false;
            self.bar_seen = bar;
            self.layout.scroll.1 = saved;
            self.layout.slide(&self.dom, self.system.room);
            *cache = Some(Preview { top, span:(top+lo,top+hi), list, keys:Vec::new() });
        }
        let p = cache.as_mut().unwrap();
        let line = y - p.top;
        if buffered {
            if p.list.deferred.iter().any(|a| a[1] < line+rows && a[3] > line) { return false }
            if p.keys.is_empty() && (self.system.room)() >= 320 << 10 {
                p.keys = scroll::preview_keys(&p.list,p.top);
            }
            if self.brush.uploaded.same(p,y,rows) { return false }
        }
        let mut canvas = Canvas::new([0,line,1280,line+rows], premultiplied(p.list.ground | 0xFF00_0000));
        Player { list:&p.list, fonts:&mut self.layout.fonts, brush:&mut self.brush }.play(0,p.list.items.len(), &mut canvas);
        canvas.finish(&mut self.brush.dots);
        drop(canvas);
        send(&self.brush.dots);
        true
    }
    /// Опись страницы. Раскладка должна быть свежей.
    fn describe(&mut self, aim: Option<(f32, f32)>) -> (List, Id) {
        self.describe_band(aim,None)
    }
    fn describe_band(&mut self, aim: Option<(f32, f32)>, band: Option<(i32,i32)>) -> (List, Id) {
        self.layout.slide(&self.dom, self.system.room);
        let mut fonts = core::mem::take(&mut self.layout.fonts);
        let bar = self.bar_seen.then(|| self.holds_page());
        let mut painter = Painter::new(&self.layout, &self.dom, &mut self.styles, &mut fonts, &self.pictures, &mut self.stock, &mut self.brush.tools.corners);
        painter.list.tang = self.brush.tang && self.view.width==1280.0 && self.view.height==720.0 && aim.is_none();
        if painter.list.tang { painter.list.grain_y=(self.layout.scroll.1 as i32)&3; }
        painter.focus = self.live.focus;
        painter.caret = self.caret_seen;
        painter.bar = bar;
        painter.aim = aim;
        painter.found = if aim.is_some() { self.dom.html() } else { 0 };
        if let Some((lo,hi)) = band {
            painter.list.clips[0].area = [0,lo,1280,hi];
        } else if painter.list.tang && self.brush.check_pixels {
            // Отпечаток последней восьмёрки должен быть одинаков при
            // подходе снизу и сверху. Расширяем только опись, не viewport
            // CSS и не область вывода. Максимум семь строк за окном.
            let phase=(self.layout.scroll.1 as i32).rem_euclid(scroll::LINE);
            painter.list.clips[0].area[3]+=(-phase).rem_euclid(scroll::LINE);
        }
        painter.page();
        if painter.list.tang { painter.list.separate_header() }
        let (list, found) = (painter.list, painter.found);
        self.layout.fonts = fonts;
        (list, found)
    }
    /// Перенос в холсте окна, если лента ещё не готова или отозвана.
    /// Только открытые края, следы закреплённых элементов и сама полоса
    /// прокрутки. Отказ COPY не вызывает paint().
    pub fn slide_surface(&mut self, from: i32, target: MoveRows, out: &mut dyn FnMut(Area,&[u16])) -> Option<(i32,usize)> {
        let (width,height) = self.brush.size;
        if width <= 0 || height <= 0 || width != self.view.width as i32 || height != self.view.height as i32 { return None }
        let delta = self.layout.scroll.1 as i32 - from;
        let header = self.brush.pan_top().unwrap_or(0);
        let top = target.top.max(header).clamp(0,height);
        let end = target.bottom.clamp(top,height);
        let count = (end-top-delta.abs()).max(0);
        let dest = top+(-delta).max(0);
        let mut pieces = Vec::<Area>::new();
        let mut add = |rect:Area| {
            let a = cross(rect,[0,0,width,height]);
            if !is_empty(a) && !pieces.contains(&a) { pieces.push(a) }
        };
        if delta != 0 {
            if count > 0 && !(target.copy)(dest+delta,dest,count) { return None }
            if count == 0 {
                // У дальней цели нет ни одной общей строки с прежним видом.
                add([0,header,width,height]);
            } else {
                add([0,header,width,dest]);
                add([0,dest+count,width,height]);
                for &[l,t,r,b] in &self.brush.covers {
                    add(cross([l,t-delta,r,b-delta],[0,dest,width,dest+count]));
                }
            }
        }
        self.stock.begin();
        let (list,_) = self.describe(None);
        self.ask_visible(&list);
        if delta != 0 {
            for &[l,t,r,b] in &self.brush.covers {
                if b > header { add([l,t,r,b]) }
            }
            self.brush.covers = covers(&list,(width,height));
            for &[l,t,r,b] in &self.brush.covers {
                if b > header { add([l,t,r,b]) }
            }
            self.brush.shifted_below(header);
        }
        if let Some(column) = self.brush.column.take() && (delta != 0 || target.top > 0) {
            add(column);
            self.brush.covers = covers(&list,(width,height));
        }
        if delta == 0 && target.top > 0 {
            // Лента содержала фон под кнопкой браузера и под слоем PIN.
            // Вернуть только эти области при снятии слоя.
            add([0,0,width,target.top]);
            for &a in &self.brush.covers {
                if a[3]-a[1]<=280 { add(a) }
            }
        }
        if self.brush.rail || self.bar_seen || self.rail_changed {
            if list.tang && delta==0 && target.top==0 {
                add([width-14,0,width-8,height]);
            } else {
                add([width-20,0,width,height]);
            }
        }
        self.rail_changed = false;
        self.brush.rail = self.bar_seen;
        let ground = premultiplied(list.ground | 0xff00_0000);
        let mut dots = core::mem::take(&mut self.brush.dots);
        let mut pixels = 0;
        let max_rows = if (self.system.room)() < 384<<10 { 8 } else { 24 };
        for [l,mut t,r,b] in pieces {
            while t < b {
                let h = (max_rows*width/(r-l)).min(b-t).min(if t < 48 { 48-t } else { height });
                let area = [l,t,r,t+h];
                let mut canvas = Canvas::new(area,ground);
                Player {list:&list, fonts:&mut self.layout.fonts, brush:&mut self.brush}.play(0,list.items.len(),&mut canvas);
                canvas.finish(&mut dots);
                drop(canvas);
                pixels += dots.len();
                out(area,&dots);
                t += h;
            }
        }
        self.brush.dots = dots;
        self.finish_stock();
        Some((if delta==0 {0} else {count},pixels))
    }

    /// Пропущенные во время JS растры запрашиваем, пока окно
    /// показывает готовые строки. Никаких записей на экран.
    pub fn request_visible(&mut self) {
        self.fresh();
        if self.too_big { return }
        self.stock.begin();
        let (list,_)=self.describe(None);
        self.ask_visible(&list);
        drop(list);
        self.finish_stock();
    }
    pub fn release_paint_buffers(&mut self) {
        self.brush.relieve();
        let room=(self.system.room)();
        if room<320<<10 { self.stock.relieve(room,384<<10) }
    }
    fn finish_stock(&mut self) {
        let room = (self.system.room)();
        if self.scroll_surface && room < js::TIGHT {
            self.stock.keep_edges(self.layout.scroll.1 as i32,self.view.height as i32,room);
        }
        self.stock.sweep(room < js::TIGHT);
    }
    fn ask_visible(&mut self, list:&List) {
        for url in &list.asks {
            let number = self.picture_for(url);
            self.ask_picture(number);
        }
    }

    /// Нарисовать то, что изменилось. `out` получает готовые куски: место на экране и точки.
    pub fn paint(&mut self, out: &mut dyn FnMut(Area, &[u16])) {
        self.paint_moving(out, None);
    }
    pub fn paint_moving(&mut self, out: &mut dyn FnMut(Area, &[u16]), movement: Option<MoveRows>) {
        self.paint_while(&mut |area,dots| { out(area,dots); true }, movement);
    }
    /// Прерываемый проход. При отказе получателя остаток областей не рисуем.
    /// Вызывающий возвращает отпечатки последнего подтверждённого кадра.
    pub(crate) fn paint_while(&mut self, out: &mut dyn FnMut(Area, &[u16]) -> bool, movement: Option<MoveRows>) {
        self.fresh();
        self.redraw = false;
        let room = (self.system.room)();
        if room < js::LAST {
            self.stock.relieve(room, js::LAST / 2); // Пока строим новую опись, видимое на прошлом кадре закреплено.
        }
        self.stock.begin();
        let (list, _) = self.describe(None);
        self.ask_visible(&list);
        let size = (self.view.width as i32, self.view.height as i32);
        let columns = (size.0 + TILE.0 - 1) / TILE.0;
        let rows = (size.1 + TILE.1 - 1) / TILE.1;
        let mut marks = alloc::vec![list.ground; (columns * rows) as usize];
        let mut at = 0;
        let overlay = list.tang && self.brush.check_pixels;
        let end = if overlay {list.rail_start.unwrap_or(list.items.len())} else {list.items.len()};
        while at < end {
            let item = &list.items[at];
            at = if let What::Layer { end, .. } = item.what { end as usize } else { at + 1 };
            let area = cross(item.area, [0, 0, size.0, size.1]);
            if is_empty(area) {
                continue;
            }
            // Непрозрачный прямоугольник полностью скрывает слои под ним.
            // Например, при движении страницы фон шапки остаётся прежним.
            let solid = match item.what {
                What::Rect(Paint::Plain(color)) if color>>24 == 255 => {
                    let clip = &list.clips[item.clip as usize];
                    (clip.shapes.is_empty() && clip.rounds.is_empty()).then_some(color)
                }
                _ => None,
            };
            for row in area[1] / TILE.1..=(area[3] - 1) / TILE.1 {
                for column in area[0] / TILE.0..=(area[2] - 1) / TILE.0 {
                    let mark = &mut marks[(row * columns + column) as usize];
                    if let Some(color) = solid
                        && column*TILE.0 >= area[0] && (column+1)*TILE.0 <= area[2]
                        && row*TILE.1 >= area[1] && (row+1)*TILE.1 <= area[3] {
                        *mark = color;
                    } else {
                        *mark = (*mark ^ item.mark).wrapping_mul(0x0100_0193).rotate_left(5);
                    }
                }
            }
        }
        let mut brush = core::mem::take(&mut self.brush);
        let check=core::mem::take(&mut brush.check_pixels) && size==(1280,720);
        if !check { brush.pixels=Default::default() }
        if brush.size != size || brush.marks.len() != marks.len() {
            brush.forget();
            brush.size = size;
        }
        // Первый обычный DRAW снимает плоскость Tang. Вместе с ним
        // вернуть на холст весь закреплённый элемент и фон под ним.
        let mut first = None;
        if brush.scroll.shifted && brush.scroll.held == 0 && !list.fixed.is_empty() {
            let mut r = [size.0,size.1,0,0];
            for &(start,end) in &list.fixed {
                for item in &list.items[start..end] {
                    let a = cross(item.area,[0,0,size.0,size.1]);
                    if !is_empty(a) {
                        r = [r[0].min(a[0]),r[1].min(a[1]),r[2].max(a[2]),r[3].max(a[3])];
                    }
                }
            }
            if !is_empty(r) {
                let (l,t) = (r[0]/TILE.0, r[1]/TILE.1);
                let (right,bottom) = ((r[2]+TILE.0-1)/TILE.0, (r[3]+TILE.1-1)/TILE.1);
                let a = [l*TILE.0,t*TILE.1,(right*TILE.0).min(size.0),(bottom*TILE.1).min(size.1)];
                if (a[1] >= 48 || a[3] <= 48) && ((a[2]-a[0]+1)&!1)*(a[3]-a[1]) <= 1280*24 {
                    first = Some(a);
                }
            }
        }
        brush.fixed = !list.fixed.is_empty();
        brush.sticky = !list.sticky.is_empty();
        brush.covers = covers(&list,size);
        brush.rail = self.bar_seen;
        // Дорожка живёт поверх ленты. После сверки отдельная операция
        // скрывает её точно в шести столбцах, не меняя меток документа.
        let rail_damage = self.rail_changed && self.scroll_surface && !overlay;
        if !overlay { self.rail_changed = false; }
        let column = brush.column.take().filter(|_| brush.scroll.shifted);
        let hold = brush.scroll.held;
        let mut bands = Bands::new();
        brush.scroll.prepare(&list, size, self.layout.scroll.1 as i32, &mut brush.marks, &marks, movement,&brush.uploaded,&mut bands);
        if rail_damage && bands.top != 0 {
            // Одна передача на всю дорожку. Иначе при исчезновении
            // бегунка несколько кадров содержат только часть полосы.
            for row in 0..rows {
                let i=((row+1)*columns-1) as usize;
                brush.marks[i]=marks[i];
            }
            for mask in &mut bands.rows { *mask &= !(1<<31) }
            first = Some([1240,0,1280,720]);
        } else if rail_damage && brush.marks.len() == marks.len() {
            bands.force(columns-1);
            // После аппаратного шага DRAW должен вернуть край целиком,
            // даже если метки документа у шапки остались прежними.
            for row in 0..rows {
                let i=((row+1)*columns-1) as usize;
                brush.marks[i]=!marks[i];
            }
        }
        if let Some([l,_,r,_])=column {
            for col in l/TILE.0..=(r-1)/TILE.0 { bands.force(col) }
            // В колонке оставался старый холст, а не строки ленты.
            for row in 0..rows {
                for col in l/TILE.0..=(r-1)/TILE.0 {
                    let i=(row*columns+col) as usize;
                    brush.marks[i]=!marks[i];
                }
            }
        }
        // Временный отказ распаковки не стирает готовые пиксели Tang.
        // Только для того же изображения на том же месте документа.
        // Восстановление точек снова сравнит эти ячейки с данными ленты.
        if hold>=48 && bands.top!=0 && self.scroll_surface
            && (self.stock.is_waiting() || !self.scripts_off && room < 1<<20) {
            for &area in &list.deferred {
                let a = cross(area,[0,hold,1240,720]);
                if is_empty(a) { continue }
                for col in a[0]/TILE.0..=(a[2]-1)/TILE.0 {
                    for row in (a[1]+bands.phase)/scroll::LINE..=(a[3]-1+bands.phase)/scroll::LINE {
                        bands.rows[row as usize] &= !(1<<col);
                    }
                }
                brush.scroll.pending(&brush.uploaded,a,columns);
            }
        }
        let ground = premultiplied(list.ground | 0xFF00_0000);
        let mut dots = core::mem::take(&mut brush.dots);
        if let Some([l,t,r,b]) = first {
            for y in t/TILE.1..=(b-1)/TILE.1 {
                let from = (y*columns+l/TILE.0) as usize;
                let to = (y*columns+(r-1)/TILE.0+1) as usize;
                brush.marks[from..to].copy_from_slice(&marks[from..to]);
            }
        }
        let mut dirty = first.into_iter().chain(changed_regions(size, &brush.marks, &marks, &bands));
        let mut complete = true;
        while let Some(area) = dirty.next() {
            let mut canvas = Canvas::new(area, ground);
            Player { list: &list, fonts: &mut self.layout.fonts, brush: &mut brush }.play(0, list.items.len(), &mut canvas);
            canvas.finish(&mut dots);
            drop(canvas);
            let ok=if check {brush.pixels.forward(area,self.layout.scroll.1 as i32,&mut dots,out)} else {out(area,&dots)};
            if !ok {
                // Ввод опередил передачу. Подтверждённые плитки уже в ленте.
                // Не разрешать ни обычному сравнению, ни PAN пропустить
                // прямоугольники, которые ещё не дошли до видеоконтроллера.
                // Разные непереданные полоски могут касаться одной плитки.
                // Повторная пометка не должна вернуть ей исходное значение.
                complete = false;
                brush.marks.clone_from(&marks);
                for a in core::iter::once(area).chain(dirty) {
                    brush.scroll.pending(&brush.uploaded,a, columns);
                    for row in a[1]/TILE.1..=(a[3]-1)/TILE.1 {
                        for col in a[0]/TILE.0..=(a[2]-1)/TILE.0 {
                            let i = (row * columns + col) as usize;
                            brush.marks[i] = !marks[i];
                        }
                    }
                }
                self.redraw = true;
                break
            }
        }
        brush.dots = dots;
        if complete { brush.marks = marks }
        self.brush = brush;
        if self.layout.reading { self.stock.window(&self.layout) }
        self.finish_stock();
    }
    /// Что лежит под точкой экрана.
    pub(crate) fn find_under(&mut self, x: f32, y: f32) -> Id {
        if x < 0.0 || y < 0.0 || x >= self.view.width || y >= self.view.height {
            return 0;
        }
        self.describe(Some((x, y))).1
    }
}
fn covers(list:&List,(w,h):(i32,i32)) -> Vec<Area> {
    let mut result = Vec::new();
    for &(from,to) in list.fixed.iter().chain(&list.sticky) {
        let mut r = [w,h,0,0];
        for item in &list.items[from..to] {
            let a = cross(item.area,[0,0,w,h]);
            if !is_empty(a) { r=[r[0].min(a[0]),r[1].min(a[1]),r[2].max(a[2]),r[3].max(a[3])] }
        }
        if !is_empty(r) { result.push(r) }
    }
    result
}
impl Stock {
    /// Занято ли что-нибудь сейчас: для отчётов.
    pub fn is_empty(&self) -> bool {
        self.bytes() == 0
    }
}
