//! Рисование листа: разложенный абзац → точки экрана.
//!
//! ПОЛОСЫ. Экран Tang принимает картинку кусками, и держать в памяти весь лист (1280×720 точек — 1,8 МБ) незачем.
//! Лист рисуется ПОЛОСАМИ: программа берёт полосу высотой в несколько десятков строк точек, просит нарисовать на ней
//! всё, что в неё попадает, отправляет на экран и берёт следующую. Абзац, который пересекает границу полос,
//! рисуется дважды, и каждый раз в полосу попадает своя часть.
//!
//! ТОЧКИ — RGB565: 5 битов красного, 6 зелёного, 5 синего, как их хранит экран. Буква приходит от растеризатора как
//! доли закраски (0–255), и каждая точка смешивается с тем, что уже лежит под ней: так края букв получаются гладкими
//! на любом фоне — на бумаге, на маркере, на выделении.
//!
//! ЛЕНТА ЦЕЛИКОМ (`tape`). Снизу вверх: рамки под текстом, текст с таблицами, колонтитулы и сноски, рамки поверх текста. В таблице
//! сначала заливки ячеек, потом буквы, потом линии: линия соседней ячейки не прячется под чужой заливкой.
//!
//! ЗАПАС БУКВ (`Cache`). Рисовать букву из контура долго, а одни и те же буквы повторяются тысячи раз. Готовые
//! картинки лежат в запасе по ключу «шрифт, глиф, размер, доля точки». Когда запас переполняется, уходят те, что
//! дольше всех не были нужны.

use crate::doc::{ANCHOR, AUTO, CharStyle, Chosen, Doc, Object, STRIKE, UNDERLINE};
use crate::flow::{Flow, NONE, Role, Show, Spot};
use crate::fonts::{Book, Pick};
use crate::layout::{Laid, Sign, lay, mark_pick, signs, step};
use crate::mesh::drawn;
use crate::num::{floor, round};
use crate::raster::{self, Bitmap, Shape};
use crate::table::{BOTTOM, Edge, HEAD_FILL, LEFT, Line, RIGHT, TOP};
use alloc::{collections::BTreeMap, vec::Vec};

/// Ключ буквы в запасе: шрифт, глиф, размер в 1/16 точки, четверть точки и признаки (наклон, утолщение).
type Key = (u16, u16, u16, u8);

pub struct Cache {
    ready: BTreeMap<Key, (Bitmap, u32)>,
    bytes: usize,
    limit: usize,
    /// Счётчик обращений: по нему видно, какая буква давно не нужна.
    clock: u32,
}
impl Cache {
    /// Запас не больше `limit` байтов.
    pub fn new(limit: usize) -> Cache {
        Cache { ready: BTreeMap::new(), bytes: 0, limit, clock: 0 }
    }
    pub fn bytes(&self) -> usize {
        self.bytes
    }
    fn get(&mut self, book: &Book, pick: Pick, glyph: u16, size: f32, shift: u8) -> Option<&Bitmap> {
        let key: Key = (pick.face as u16, glyph, (size * 16.0) as u16, shift | u8::from(pick.slant) << 2 | u8::from(pick.thick) << 3);
        self.clock += 1;
        if !self.ready.contains_key(&key) {
            let shape = Shape { size, shift: f32::from(shift) * 0.25, slant: pick.slant, bold: if pick.thick { size / 24.0 } else { 0.0 } };
            let bitmap = raster::draw(book.face(pick.face), glyph, shape)?;
            self.bytes += bitmap.alpha.len() + 48;
            self.ready.insert(key, (bitmap, self.clock));
            if self.bytes > self.limit {
                self.trim(key);
            }
        }
        let (bitmap, used) = self.ready.get_mut(&key)?;
        *used = self.clock;
        Some(bitmap)
    }
    /// Убрать половину запаса — ту, что дольше не была нужна. Только что нарисованную букву `keep` не трогаем.
    fn trim(&mut self, keep: Key) {
        let mut ages: Vec<u32> = self.ready.values().map(|(_, used)| *used).collect();
        ages.sort_unstable();
        let old = ages[ages.len() / 2];
        let mut freed = 0;
        self.ready.retain(|key, (bitmap, used)| {
            let stays = *used > old || *key == keep;
            if !stays {
                freed += bitmap.alpha.len() + 48;
            }
            stays
        });
        self.bytes -= freed;
    }
}

/// Цвет 0xRRGGBB → точка RGB565.
pub fn point(color: u32) -> u16 {
    ((color >> 8 & 0xF800) | (color >> 5 & 0x07E0) | (color >> 3 & 0x001F)) as u16
}

/// То же, но с округлением — как это делает сам экран, когда рисует плашки. Нужно там, где готовые точки ложатся на его плашку:
/// с простым отбрасыванием вышел бы прямоугольник чуть другого оттенка.
pub fn near(color: u32) -> u16 {
    let part = |shift: u32, most: u32| ((color >> shift & 255) * most * 2 + 255) / 510;
    (part(16, 31) << 11 | part(8, 63) << 5 | part(0, 31)) as u16
}

/// Полоса листа: её точки и место на экране.
pub struct Band<'a> {
    pub pixels: &'a mut [u16],
    pub width: usize,
    pub height: usize,
    /// Какая точка экрана лежит в левом верхнем углу полосы.
    pub left: i32,
    pub top: i32,
}
impl Band<'_> {
    /// Залить прямоугольник (координаты экрана; что вне полосы — отрезается).
    pub fn fill(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, color: u16) {
        let (x0, x1) = ((x0 - self.left).clamp(0, self.width as i32) as usize, (x1 - self.left).clamp(0, self.width as i32) as usize);
        let (y0, y1) = ((y0 - self.top).clamp(0, self.height as i32) as usize, (y1 - self.top).clamp(0, self.height as i32) as usize);
        for row in y0..y1 {
            self.pixels[row * self.width + x0..row * self.width + x1].fill(color);
        }
    }
    /// Положить картинку на место `[left, top, width, height]`. Готова она в другом размере — растянуть, взяв ближайшие точки.
    /// `over` — цвет выделения: картинка просвечивает сквозь него наполовину.
    fn picture(&mut self, [left, top, width, height]: [i32; 4], dots: &Dots, over: Option<u16>) {
        let (x0, x1) = (left.max(self.left), (left + width).min(self.left + self.width as i32));
        for y in top.max(self.top)..(top + height).min(self.top + self.height as i32) {
            let from = (y - top) as usize * dots.height / height as usize * dots.stride;
            let row = &mut self.pixels[(y - self.top) as usize * self.width..][..self.width];
            for x in x0..x1 {
                let at = from + (x - left) as usize * dots.width / width as usize * 2;
                let Some(two) = dots.pixels.get(at..at + 2) else { return };
                let dot = u16::from_le_bytes([two[0], two[1]]);
                // Половина точки — это её цвета, сдвинутые на один бит; маска убирает бит, который перешёл бы к соседнему цвету.
                row[(x - self.left) as usize] = over.map_or(dot, |over| (dot >> 1 & 0x7BEF) + (over >> 1 & 0x7BEF));
            }
        }
    }
    /// Положить букву цветом `color` (0xRRGGBB): её левый верхний угол — в точке экрана `x, y`.
    fn blend(&mut self, x: i32, y: i32, bitmap: &Bitmap, color: u32) {
        let (red, green, blue) = ((color >> 16 & 255) as i32, (color >> 8 & 255) as i32, (color & 255) as i32);
        for row in 0..bitmap.height {
            let line = y + row as i32 - self.top;
            if line < 0 || line >= self.height as i32 {
                continue;
            }
            for column in 0..bitmap.width {
                let alpha = i32::from(bitmap.alpha[row * bitmap.width + column]);
                let at = x + column as i32 - self.left;
                if alpha == 0 || at < 0 || at >= self.width as i32 {
                    continue;
                }
                let place = &mut self.pixels[line as usize * self.width + at as usize];
                if alpha == 255 {
                    *place = point(color);
                    continue;
                }
                // Из точки достаём три цвета, каждый сдвигаем к цвету буквы на долю закраски и складываем обратно.
                let under = i32::from(*place);
                let (r, g, b) = (under >> 8 & 0xF8, under >> 3 & 0xFC, under << 3 & 0xF8);
                let mix = |from: i32, to: i32| from + (to - from) * alpha / 255;
                *place = ((mix(r, red) << 8 & 0xF800) | (mix(g, green) << 3 & 0x07E0) | (mix(b, blue) >> 3)) as u16;
            }
        }
    }
}

/// Точки картинки, уже готовые для экрана: RGB565, строка за строкой, `stride` байтов на строку.
pub struct Dots<'a> {
    pub width: usize,
    pub height: usize,
    pub stride: usize,
    pub pixels: &'a [u8],
}
/// Откуда берутся картинки. Разбирает их служба ОС, и не сразу: пока картинки нет, на её месте рамка.
pub trait Pictures {
    /// Точки картинки номер `object`, которой на экране отведено это место: `left, top, width, height`.
    fn dots(&self, object: usize, place: [i32; 4]) -> Option<Dots<'_>>;
}
impl Pictures for () {
    fn dots(&self, _: usize, _: [i32; 4]) -> Option<Dots<'_>> {
        None
    }
}

/// Сколько света у цвета с такой долей краски: экран прибавляет свет не ровно, а всё быстрее. Доля — 0–63, свет — 0–65535.
#[rustfmt::skip]
static GLOW: [u16; 64] = [
    0, 80, 159, 241, 340, 458, 599, 761, 947, 1156, 1391, 1651, 1937, 2250, 2592, 2961,
    3464, 3900, 4366, 4864, 5392, 5953, 6547, 7174, 7834, 8528, 9258, 10022, 10822, 11658, 12530, 13440,
    14629, 15623, 16656, 17727, 18837, 19987, 21177, 22407, 23678, 24990, 26344, 27739, 29176, 30656, 32179, 33745,
    35764, 37429, 39138, 40891, 42690, 44534, 46423, 48359, 50341, 52369, 54445, 56567, 58737, 60955, 63221, 65535,
];
/// Сколько света даёт этот цвет: зелёный глаз видит ярче всего, синий — слабее всего. Так меряют, читаются ли слова (WCAG). Считаем
/// то, что покажет экран: у него 5, 6 и 5 разрядов на цвет.
fn glow(color: u32) -> u32 {
    let dot = u32::from(point(color));
    let part = |step: u32| u32::from(GLOW[step as usize]);
    let (red, green, blue) = (dot >> 11, dot >> 5 & 63, dot & 31);
    (part(red << 1 | red >> 4) * 2126 + part(green) * 7152 + part(blue << 1 | blue >> 4) * 722) / 10_000
}
/// Во сколько раз один цвет светлее другого, в десятых долях: 10 — одинаковы, 45 — слова читаются, 210 — чёрное на белом.
fn apart(one: u32, other: u32) -> u32 {
    const LEAST: u32 = 3277; // свет, который есть и у чёрного экрана: двадцатая доля белого
    let (one, other) = (glow(one) + LEAST, glow(other) + LEAST);
    one.max(other) * 10 / one.min(other)
}
/// Сдвинуть каждую из трёх красок.
fn each(color: u32, change: impl Fn(u32) -> u32) -> u32 {
    [16, 8, 0].iter().fold(0, |all, shift| all << 8 | change(color >> shift & 255).min(255))
}
/// Сделать цвет светлее — ровно настолько, чтобы он отличался от того, что под ним, в `least` десятых раза.
fn lift(color: u32, under: u32, least: u32) -> u32 {
    (0..=16).map(|step| each(color, |part| part + ((255 - part) * step * 16 + 128) / 256)).find(|color| apart(*color, under) >= least).unwrap_or(0xFF_FFFF)
}
/// Заливка ячейки, надписи или маркер на этом листе.
///
/// Белое и бледное, задуманное для белого листа, на тёмном слепит. Поэтому там светлая заливка темнеет, пока не станет вдесятеро темнее
/// белого: оттенок остаётся, а светлые буквы на ней читаются. В документе цвет прежний.
fn dusk(fill: u32, view: &View) -> u32 {
    let Some(night) = view.night else { return fill };
    // Эти три встречаются чаще всего, и цвет к ним подобран вручную: белое — сама бумага, шапка таблицы, новая надпись.
    match fill {
        0xFF_FFFF => return night,
        HEAD_FILL => return 0x33_3D50,
        0xFF_F1D9 => return 0x4A_4031,
        _ => {}
    }
    let mut fill = fill;
    while glow(fill) > 6554 {
        fill = each(fill, |part| (part * 224 + 128) / 256);
    }
    fill
}
/// Каким цветом нарисовать буквы, чтобы их было видно.
///
/// В документах Word чёрный цвет часто записан прямо: на белом листе это незаметно, а на тёмном буквы бы пропали. Цвет меняется только на
/// экране: в документе и в файле он остаётся каким был.
fn seen(look: &CharStyle, view: &View) -> u32 {
    let under = if look.back == AUTO { view.paper } else { dusk(look.back, view) };
    if look.color == AUTO {
        // Своего цвета у букв нет — и на тёмной ячейке белого листа они сами становятся светлыми.
        return if apart(view.ink, under) >= 45 { view.ink } else if glow(under) > 11_000 { 0x18_1E34 } else { 0xF3_F5FF };
    }
    if view.night.is_none() {
        return look.color; // цвет выбрал автор, а бумага белая — как у него: показываем то, что он видел
    }
    let parts = [16, 8, 0].map(|shift| look.color >> shift & 255);
    let gray = parts.iter().max().unwrap_or(&0) - parts.iter().min().unwrap_or(&0) < 24;
    // Чёрный и тёмно-серый — просто цвет обычных букв; остальные светлеют, пока не станут читаться.
    if gray && apart(look.color, under) < 45 { view.ink } else { lift(look.color, under, 45) }
}

/// Как рисовать лист.
#[derive(Clone, Copy)]
pub struct View<'a> {
    /// Точек экрана в одном твипе: при масштабе 100 % это 96 / 1440.
    pub scale: f32,
    /// Цвет букв, у которых своего цвета нет, 0xRRGGBB.
    pub ink: u32,
    /// Цвет выделения.
    pub select: u32,
    /// Цвет бумаги и рамки вместо картинки, которой ещё нет.
    pub paper: u32,
    pub frame: u32,
    /// Линии таблиц, у которых своего цвета нет; рамка выделенных ячеек; буквы колонтитулов; слова с примечанием.
    pub line: u32,
    pub mark: u32,
    pub dim: u32,
    pub talk: u32,
    /// Пунктир под словами с примечанием и знаки сносок.
    pub dash: u32,
    pub note: u32,
    /// Короткая черта над сносками и линии таблицы внутри выделенных ячеек: на лиловом обычная линия почти не видна.
    pub rule: u32,
    pub seam: u32,
    /// Лист тёмный: вот цвет его бумаги. На нём заливки темнеют, а тёмные буквы и линии светлеют.
    pub night: Option<u32>,
    /// Колонтитул, который сейчас правят: его рассказ и страница. Он виден как обычный текст, остальные — бледными.
    pub live: Option<(usize, usize)>,
    /// Номер страницы, на которой рисуем, и сколько их всего.
    pub pages: crate::layout::Pages,
    pub pictures: &'a dyn Pictures,
}

/// Нарисовать абзац на полосе. `x`, `y` — точка экрана, где левый верхний угол абзаца (левое поле колонки и верх
/// интервала «до»). `select` — выделенные байты абзаца.
#[allow(clippy::too_many_arguments)]
pub fn paragraph(band: &mut Band, doc: &Doc, para: usize, laid: &Laid, book: &Book, cache: &mut Cache, view: &View, x: f32, y: f32, select: Option<(u32, u32)>) {
    let scale = view.scale;
    let mut known = (u16::MAX, CharStyle::PLAIN, 0); // цвет считается один на все буквы одного оформления
    for (number, line) in laid.lines.iter().enumerate() {
        let top = y + laid.line_top(number) * scale;
        let bottom = top + line.height * scale;
        let (first, last) = (floor(top) as i32, floor(bottom) as i32 + 1);
        if last > band.top && first < band.top + band.height as i32 {
            // Базовая линия — на целой точке: иначе все буквы строки размыты по вертикали.
            let base = round(top + line.ascent * scale);
            if !laid.label.is_empty() && core::ptr::eq(line, &laid.lines[0]) {
                let look = doc.chars.get(doc.paras[para].mark);
                let color = seen(&CharStyle { back: AUTO, ..look }, view);
                let size = f32::from(look.size) * 10.0 * scale;
                words(Some(band), book, cache, mark_pick(doc, para, book), &laid.label, size, x + laid.label_x * scale, base, color);
            }
            let mut pen = line.x; // твипы от левого поля
            let mut draw = |sign: Sign| {
                let step = step(&sign, pen, line.stretch);
                let (left, right) = (x + pen * scale, x + (pen + step) * scale);
                if known.0 != sign.style {
                    let look = doc.chars.get(sign.style);
                    known = (sign.style, look, seen(&look, view));
                }
                let (_, look, color) = known;
                let color = if sign.note && look.color == AUTO { view.note } else { color };
                let chosen = select.is_some_and(|(from, to)| sign.at >= from && sign.at < to);
                if chosen || look.back != AUTO || look.talk != 0 {
                    band.fill(floor(left) as i32, first, floor(right) as i32, last - 1, point(if chosen { view.select } else if look.back != AUTO { dusk(look.back, view) } else { view.talk }));
                }
                if look.talk != 0 {
                    // Пунктир: три точки есть, двух нет. Счёт — от края окна, поэтому у соседних букв он сходится.
                    // На маркере такого же цвета он бы пропал: там он цвета букв.
                    let under = if chosen { view.select } else if look.back != AUTO { dusk(look.back, view) } else { view.talk };
                    let dash = if apart(view.dash, under) >= 20 { view.dash } else { view.ink };
                    for dot in (floor(left) as i32..floor(right) as i32).filter(|dot| dot.rem_euclid(5) < 3) {
                        band.fill(dot, last - 2, dot + 1, last - 1, point(dash));
                    }
                }
                let size = sign.size * scale;
                let lift = round(sign.rise * scale);
                if sign.object != 0 {
                    // Якорь не виден вовсе, а рамку с текстом рисует `tape`: место ей уже отведено.
                    if sign.sign == ANCHOR || !matches!(doc.objects.get(usize::from(sign.object) - 1), Some(Object::Picture { .. })) {
                        pen += step;
                        return;
                    }
                    let high = round(sign.ascent * scale).max(1);
                    let place = [floor(left) as i32, base - high, (floor(right) as i32 - floor(left) as i32).max(1), high];
                    match view.pictures.dots(usize::from(sign.object) - 1, place) {
                        Some(dots) => band.picture(place, &dots, chosen.then_some(point(view.select))),
                        None => band.fill(place[0], place[1], place[0] + place[2], base, point(if chosen { view.select } else { view.frame })),
                    }
                } else if let Some(bitmap) = doc.mesh.and_then(|mesh| drawn(sign.sign, floor(right) as i32 - floor(left) as i32, mesh.line() as i32)) {
                    band.blend(floor(left) as i32, first, &bitmap, color);
                } else if sign.sign != '\t' && sign.sign != ' ' {
                    let shift = ((left - floor(left)) * 4.0) as u8 & 3;
                    if let Some(bitmap) = cache.get(book, sign.pick, sign.glyph, size, shift) {
                        band.blend(floor(left) as i32 + bitmap.left, base - lift - bitmap.top, bitmap, color);
                    }
                }
                // Подчёркивание и зачёркивание — полоски; где им быть и какой толщины, сказано в шрифте.
                let face = book.face(sign.pick.face);
                let unit = size / f32::from(face.units);
                for (on, (place, thick)) in [(look.marks & UNDERLINE != 0, face.underline), (look.marks & STRIKE != 0, face.strike)] {
                    if on {
                        let high = round(f32::from(thick) * unit).max(1);
                        let from = base - lift - round(f32::from(place) * unit);
                        band.fill(floor(left) as i32, from, floor(right) as i32 + 1, from + high, point(color));
                    }
                }
                pen += step;
            };
            signs(doc, para, book, view.pages, line.from as usize, line.to as usize, &mut draw);
        }
    }
}

/// Лист на полосе: `left` — точка экрана, где начинается колонка текста, `top` — где начало ленты.
#[allow(clippy::too_many_arguments)]
pub fn tape(band: &mut Band, doc: &Doc, flow: &Flow, book: &Book, cache: &mut Cache, view: &View, left: f32, top: f32, select: Option<&Chosen>) {
    // Что задевает полосу, твипы; с запасом на буквы, которые вылезают из своей строки.
    let (from, to) = ((band.top as f32 - top) / view.scale - 90.0, ((band.top + band.height as i32) as f32 - top) / view.scale + 90.0);
    let mut it = Brush { band, doc, flow, book, cache, left, top, from, to, select };
    let frames = |under: bool| flow.shows.iter().filter(move |show| show.role == Role::Frame && show.under == under);
    for show in frames(true) {
        it.frame(show, view);
    }
    for show in flow.shows.iter().filter(|show| show.role == Role::Body) {
        it.tale(show, view);
    }
    for show in flow.shows.iter().filter(|show| matches!(show.role, Role::Head | Role::Note)) {
        it.tale(show, &if show.role == Role::Head && view.live != Some((show.tale, show.page)) { View { ink: view.dim, ..*view } } else { *view });
    }
    let wide = doc.page.width.saturating_sub(doc.page.left + doc.page.right) as f32;
    for y in flow.rules.iter().filter(|y| (from..to).contains(*y)) {
        let y = floor(top + y * view.scale) as i32;
        it.band.fill(floor(left) as i32, y, floor(left + wide / 3.0 * view.scale) as i32, y + 1, point(view.rule));
    }
    for show in frames(false) {
        it.frame(show, view);
    }
}
/// Всё, что нужно, чтобы рисовать рассказы один за другим.
struct Brush<'a, 'b> {
    band: &'a mut Band<'b>,
    doc: &'a Doc,
    flow: &'a Flow,
    book: &'a Book,
    cache: &'a mut Cache,
    left: f32,
    top: f32,
    /// Какой кусок ленты виден на полосе, твипы.
    from: f32,
    to: f32,
    select: Option<&'a Chosen>,
}
impl Brush<'_, '_> {
    fn tale(&mut self, show: &Show, view: &View) {
        let Some(tale) = self.flow.tales.get(show.tale).filter(|tale| show.y < self.to && show.y + tale.high > self.from) else { return };
        let (from, to) = (self.from - show.y, self.to - show.y);
        let first = tale.chunks.partition_point(|chunk| chunk.top <= from).saturating_sub(1);
        for chunk in tale.chunks[first..].iter().take_while(|chunk| chunk.top < to) {
            if chunk.cells.0 == chunk.cells.1 {
                self.para(show, chunk.first, 0.0, view, None);
            } else {
                self.table(show, (chunk.first, chunk.last), &tale.cells[chunk.cells.0..chunk.cells.1], 0.0, view);
            }
        }
        for echo in tale.echoes.iter().filter(|echo| echo.top + echo.down < to && echo.top + echo.down + echo.high > from) {
            self.table(show, (echo.first, echo.last), &tale.cells[echo.cells.0..echo.cells.1], echo.down, view);
        }
    }
    /// Абзац рассказа, сдвинутый на `down`. `under` — цвет ячейки под ним.
    fn para(&mut self, show: &Show, para: usize, down: f32, view: &View, under: Option<u32>) {
        let (laid, spot) = (&self.flow.laid[para], self.flow.spots[para]);
        let y = show.y + spot.1 + down;
        if laid.lines.is_empty() || y >= self.to || y + laid.tall() <= self.from {
            return;
        }
        let page = if show.role == Role::Body { self.flow.page_at(y) } else { show.page };
        let view = View { pages: self.flow.numbers(self.doc, page), paper: under.unwrap_or(view.paper), ..*view };
        // Номер страницы на каждой свой — такую строку раскладываем здесь заново: по центру или справа она встанет иначе.
        let own;
        let laid = if laid.paged {
            own = Laid { gaps: laid.gaps.clone(), ..lay(self.doc, para, self.book, laid.room, &laid.label, view.pages, &laid.around) };
            &own
        } else {
            laid
        };
        let (x, y) = (self.left + (show.x + spot.0) * view.scale, self.top + y * view.scale);
        let mut chosen = None;
        if let Some(Chosen::Text(from, to)) = self.select
            && from.para <= para && para <= to.para
        {
            chosen = Some((if from.para == para { from.at } else { 0 } as u32, if to.para == para { to.at } else { self.doc.text(para).len() } as u32));
            // Выделение идёт дальше этого абзаца: у его конца — ещё кусочек, иначе не видно, что пустая строка и сам перевод строки
            // тоже выделены.
            if to.para > para
                && let Some(row) = laid.lines.last()
            {
                let end = floor(x + (row.x + row.width) * view.scale) as i32;
                let line = y + laid.line_top(laid.lines.len() - 1) * view.scale;
                self.band.fill(end, floor(line) as i32, end + 6, floor(line + row.height * view.scale) as i32, point(view.select));
            }
        }
        paragraph(self.band, self.doc, para, laid, self.book, self.cache, &view, x, y, chosen);
    }
    fn table(&mut self, show: &Show, (first, last): (usize, usize), cells: &[Spot], down: f32, view: &View) {
        let (doc, flow, select, from, to) = (self.doc, self.flow, self.select, self.from, self.to);
        let seen = |cell: &&Spot| show.y + cell.y + down < to && show.y + cell.y + down + cell.h > from;
        let area = |it: &Self, cell: &Spot| {
            let (x, y) = (it.left + (show.x + cell.x) * view.scale, it.top + (show.y + cell.y + down) * view.scale);
            [round(x), round(y), round(x + cell.w * view.scale), round(y + cell.h * view.scale)]
        };
        let picked = |home: u32| matches!(select, Some(Chosen::Cells { cells, .. }) if doc.chain(home).any(|home| cells.contains(&home)));
        let fill = |cell: &Spot| doc.grids[cell.grid].rows[cell.row].cells[cell.cell].fill;
        for cell in cells.iter().filter(seen) {
            let color = if picked(cell.home) { view.select } else { fill(cell) };
            if color != AUTO {
                let color = if color == view.select { color } else { dusk(color, view) };
                let [x0, y0, x1, y1] = area(self, cell);
                self.band.fill(x0, y0, x1, y1, point(color));
            }
        }
        // У абзаца из залитой ячейки цвет букв подбирается под заливку. Ячейки идут в том же порядке, что и абзацы.
        for para in first..=last {
            let spot = flow.spots[para].1 + down + show.y;
            if spot >= self.to || spot + flow.laid[para].tall() <= self.from {
                continue;
            }
            let home = doc.paras[para].home;
            let under = doc.chain(home).filter_map(|home| doc.seat(home)).map(|(grid, row, cell)| doc.grids[grid].rows[row].cells[cell].fill).find(|fill| *fill != AUTO).map(|fill| dusk(fill, view));
            self.para(show, para, down, view, if picked(home) { Some(view.select) } else { under });
        }
        for cell in cells.iter().filter(seen) {
            let one = &doc.grids[cell.grid].rows[cell.row].cells[cell.cell];
            // Нижняя граница объединённой ячейки записана у её нижнего продолжения, правая — у неё самой.
            let mut edges = one.edges;
            let grid = &doc.grids[cell.grid];
            let end = cell.row + grid.tall(cell.row, cell.cell) - 1;
            if end > cell.row
                && let Some(at) = grid.covers(end, grid.column(cell.row, cell.cell))
            {
                edges[BOTTOM] = grid.rows[end].cells[at].edges[BOTTOM];
            }
            let [x0, y0, x1, y1] = area(self, cell);
            let view = &if picked(cell.home) { View { line: view.seam, ..*view } } else { *view };
            self.edge(edges[TOP], view, (x0, y0), (x1, y0));
            self.edge(edges[BOTTOM], view, (x0, y1), (x1, y1));
            self.edge(edges[LEFT], view, (x0, y0), (x0, y1));
            self.edge(edges[RIGHT], view, (x1, y0), (x1, y1));
        }
        // Выделенные ячейки — в общей рамке; у таблицы, порванной между страницами, рамка своя у каждой части.
        if down == 0.0 && select.is_some_and(|chosen| matches!(chosen, Chosen::Cells { .. })) {
            let mut frame: Option<[i32; 4]> = None;
            let mut page = usize::MAX;
            for cell in cells.iter().filter(|cell| picked(cell.home) && matches!(select, Some(Chosen::Cells { grid, .. }) if *grid == cell.grid)) {
                let now = area(self, cell);
                let here = flow.page_at(show.y + cell.y);
                frame = Some(match frame.filter(|_| here == page) {
                    Some(old) => [old[0].min(now[0]), old[1].min(now[1]), old[2].max(now[2]), old[3].max(now[3])],
                    None => {
                        if let Some(old) = frame {
                            self.outline(old, 2, view.mark);
                        }
                        now
                    }
                });
                page = here;
            }
            if let Some(frame) = frame {
                self.outline(frame, 2, view.mark);
            }
        }
    }
    /// Рамка толщиной `wide`, середина линии — на границе.
    fn outline(&mut self, [x0, y0, x1, y1]: [i32; 4], wide: i32, color: u32) {
        let (out, dot) = (wide / 2, point(color));
        self.band.fill(x0 - out, y0 - out, x1 - out + wide, y0 - out + wide, dot);
        self.band.fill(x0 - out, y1 - out, x1 - out + wide, y1 - out + wide, dot);
        self.band.fill(x0 - out, y0 - out, x0 - out + wide, y1 - out + wide, dot);
        self.band.fill(x1 - out, y0 - out, x1 - out + wide, y1 - out + wide, dot);
    }
    /// Линия таблицы между двумя точками: ровно вдоль или ровно вниз.
    fn edge(&mut self, edge: Edge, view: &View, (x0, y0): (i32, i32), (x1, y1): (i32, i32)) {
        if !edge.seen() {
            return;
        }
        // Чёрная линия на тёмной бумаге пропала бы: там она светлеет.
        let color = point(if edge.color == AUTO { view.line } else if view.night.is_some() { lift(edge.color, view.paper, 30) } else { edge.color });
        // Толщина записана в восьмых долях пункта, в пункте 20 твипов.
        let wide = round(f32::from(edge.wide) * 2.5 * view.scale).max(1);
        let across = y0 == y1;
        let from = -(wide / 2);
        let mut bar = |shift: i32, wide: i32, start: i32, end: i32| {
            if across { self.band.fill(start, y0 + shift, end, y0 + shift + wide, color) } else { self.band.fill(x0 + shift, start, x0 + shift + wide, end, color) }
        };
        // Концы линий сходятся в углах: каждая длиннее на толщину.
        let (start, end) = if across { (x0 + from, x1 + from + wide) } else { (y0 + from, y1 + from + wide) };
        match edge.line {
            Line::None => {}
            Line::Single => bar(from, wide, start, end),
            Line::Double => {
                bar(from - wide, wide, start - wide, end + wide);
                bar(from + wide, wide, start - wide, end + wide);
            }
            Line::Dotted | Line::Dashed => {
                let (dash, gap) = if edge.line == Line::Dotted { (wide, wide.max(2)) } else { (wide * 4, wide * 3) };
                let mut at = start;
                while at < end {
                    bar(from, wide, at, (at + dash).min(end));
                    at += dash + gap;
                }
            }
        }
    }
    /// То, что стоит поверх листа, и рамки в строке.
    fn frame(&mut self, show: &Show, view: &View) {
        let [x, y, wide, high] = show.place;
        if show.object == NONE || y >= self.to || y + high <= self.from {
            return;
        }
        let (x0, y0) = (round(self.left + x * view.scale), round(self.top + y * view.scale));
        let (x1, y1) = (round(self.left + (x + wide) * view.scale), round(self.top + (y + high) * view.scale));
        match &self.doc.objects[show.object] {
            Object::Picture { .. } => {
                let place = [x0, y0, (x1 - x0).max(1), (y1 - y0).max(1)];
                match view.pictures.dots(show.object, place) {
                    Some(dots) => self.band.picture(place, &dots, None),
                    None => self.band.fill(x0, y0, x1, y1, point(view.frame)),
                }
            }
            Object::Frame(frame) => {
                let inside = View { paper: if frame.fill == AUTO { view.paper } else { dusk(frame.fill, view) }, ..*view };
                if frame.fill != AUTO {
                    self.band.fill(x0, y0, x1, y1, point(inside.paper));
                }
                self.tale(show, &inside);
                for (from, to) in [((x0, y0), (x1, y0)), ((x0, y1), (x1, y1)), ((x0, y0), (x0, y1)), ((x1, y0), (x1, y1))] {
                    self.edge(frame.edge, &inside, from, to);
                }
            }
            _ => {}
        }
    }
}

/// Одна строка этим шрифтом, без документа: так в списке шрифтов каждое имя написано само собой. `x` — левый край, `base` —
/// базовая линия, `size` — кегль в точках. Ответ — где строка кончилась. `band` нет — только измерить.
#[allow(clippy::too_many_arguments)]
pub fn words(mut band: Option<&mut Band>, book: &Book, cache: &mut Cache, pick: Pick, text: &str, size: f32, x: f32, base: i32, color: u32) -> f32 {
    let mut pen = x;
    for sign in text.chars() {
        let (face, glyph) = book.glyph(pick, sign);
        let one = Pick { face, ..pick };
        if let Some(band) = band.as_deref_mut()
            && sign != ' '
            && let Some(bitmap) = cache.get(book, one, glyph, size, ((pen - floor(pen)) * 4.0) as u8 & 3)
        {
            band.blend(floor(pen) as i32 + bitmap.left, base - bitmap.top, bitmap, color);
        }
        let face = book.face(face);
        pen += f32::from(face.advance(glyph)) * size / f32::from(face.units);
    }
    pen
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Чёрные буквы документа на тёмной бумаге становятся светлыми, цветные — светлее, а на белой всё остаётся как у автора.
    #[test]
    fn letters_are_seen() {
        let view = |ink, paper, night| View { scale: 1.0, ink, select: 0, paper, frame: 0, line: 0, mark: 0, dim: 0, talk: 0, dash: 0, note: 0, rule: 0, seam: 0, night, live: None, pages: Default::default(), pictures: &() };
        let (day, night) = (view(0x181E34, 0xFFFFFF, None), view(0xF3F5FF, 0x232835, Some(0x232835)));
        let look = |color, back| CharStyle { color, back, ..CharStyle::PLAIN };
        assert_eq!([seen(&look(AUTO, AUTO), &day), seen(&look(0xFFFF00, AUTO), &day), seen(&look(0, AUTO), &day)], [0x181E34, 0xFFFF00, 0]);
        assert_eq!([seen(&look(AUTO, AUTO), &night), seen(&look(0, AUTO), &night), seen(&look(0x333333, AUTO), &night)], [0xF3F5FF; 3]);
        // Маркер под буквами: «автоматический» цвет подстраивается под него, а на тёмном листе темнеет и сам маркер.
        assert_eq!([seen(&look(AUTO, 0xFFE33D), &night), seen(&look(AUTO, 0), &day), seen(&look(0x0000FF, 0xFFE33D), &day)], [0xF3F5FF, 0xF3F5FF, 0x0000FF]);
        let blue = seen(&look(0x0000C0, AUTO), &night);
        assert!(apart(blue, 0x232835) >= 45 && blue & 255 > (blue >> 16 & 255) + 20, "{blue:06X}");
        assert_eq!(seen(&look(0xFFB000, AUTO), &night), 0xFFB000);
        assert!(apart(0, 0xFFFFFF) >= 205 && (44..=46).contains(&apart(0x767676, 0xFFFFFF))); // второй серый — пример из стандарта: 4,54
        // Заливки: белая — сама бумага, цветные темнеют, тёмные и всё на белом листе остаются как есть.
        assert_eq!([dusk(0xFFFFFF, &night), dusk(HEAD_FILL, &night), dusk(0x203040, &night), dusk(0xFFFF00, &day)], [0x232835, 0x333D50, 0x203040, 0xFFFF00]);
        for fill in [0xFFFF00, 0x00FF00, 0xD9D9D9, 0xFF0000, 0x9CC2E5, 0xFBE4D5] {
            let dark = dusk(fill, &night);
            assert!(apart(0xF3F5FF, dark) >= 45, "{fill:06X} → {dark:06X}");
        }
    }
    /// Картинка ложится на своё место, лишнее отрезает край полосы, а готовая в другом размере растягивается.
    #[test]
    fn pictures_on_a_band() {
        let mut pixels = [0u16; 12];
        let mut band = Band { pixels: &mut pixels, width: 4, height: 3, left: 10, top: 20 };
        let bytes: Vec<u8> = [1u16, 2, 3, 4].iter().flat_map(|dot| dot.to_le_bytes()).collect();
        let dots = Dots { width: 2, height: 2, stride: 4, pixels: &bytes };
        band.picture([9, 21, 4, 4], &dots, None);
        assert_eq!(pixels, [0, 0, 0, 0, 1, 2, 2, 0, 1, 2, 2, 0]);
        let mut band = Band { pixels: &mut pixels, width: 4, height: 3, left: 10, top: 20 };
        band.picture([10, 20, 2, 2], &Dots { width: 1, height: 1, stride: 4, pixels: &[0xFF, 0xFF] }, Some(0));
        assert_eq!(pixels[..2], [0x7BEF, 0x7BEF]);
    }

    /// Экран округляет цвет плашки до ближайшего из своих 65 тысяч, и готовые точки обязаны сделать так же.
    #[test]
    fn near_is_the_nearest() {
        assert_eq!((near(0xFFFFFF), near(0)), (0xFFFF, 0));
        for value in 0..=255u32 {
            let (red, green) = (u32::from(near(value << 16) >> 11), u32::from(near(value << 8) >> 5));
            assert!((red * 255).abs_diff(value * 31) * 2 <= 255 && (green * 255).abs_diff(value * 63) * 2 <= 255, "{value}");
        }
    }
}
