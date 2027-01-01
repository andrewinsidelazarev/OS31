//! Команды ускорителя ядра ОС (`../GPU2D.md`): слова по 32 бита, в старшем байте первого — код команды. Здесь они только собираются,
//! в Tang их отправляет [`crate::link`].
//!
//! Места фигур и текста считаются в 1/256 точки: край может лежать и между точками, ускоритель его сгладит.
use crate::rect::Rect;
use os::{alloc::vec::Vec, sqrt};

/// Точка — это столько частей.
pub const DOT: i32 = 256;

/// Из чего состоит поверхность.
pub const RGB565: u32 = 0;
pub const ARGB8888: u32 = 1;
/// Только непрозрачность, байт на точку.
pub const A8: u32 = 4;

/// Две половины по 16 битов: `low` — младшая. Отрицательное — как есть, в дополнительном коде.
pub fn two(low: i32, high: i32) -> u32 {
    (high as u32) << 16 | low as u32 & 0xFFFF
}

#[derive(Default)]
pub struct Commands(pub Vec<u32>);
impl Commands {
    pub fn put<const N: usize>(&mut self, words: [u32; N]) {
        self.0.extend_from_slice(&words);
    }

    // ---- Куда, откуда, чем ----

    /// Описать поверхность: с какого слова памяти начинается, из чего состоит, сколько слов в строке, каков размер в точках.
    pub fn surface(&mut self, number: u32, base: u32, form: u32, stride: u32, (width, height): (i32, i32)) {
        self.put([0x0300_0000 | number, base, form << 16 | stride, two(width, height)]);
    }
    /// Куда рисовать. Отсечение — вся поверхность.
    pub fn target(&mut self, surface: u32) {
        self.put([0x0100_0000 | surface]);
    }
    pub fn clip(&mut self, to: &Rect) {
        self.put([0x0400_0000, two(to.x0, to.y0), two(to.x1, to.y1)]);
    }
    /// Краски, как их ждёт всё остальное: непрозрачность общая — полная, смешивание — «положить сверху».
    pub fn defaults(&mut self) {
        self.put([0x3100_00FF, 0x3200_0000]);
    }
    /// Чем рисовать фигуры и текст: 0xAARRGGBB.
    pub fn paint(&mut self, color: u32) {
        self.put([0x3000_0000, color]);
    }
    /// Атлас знаков и таблица к нему. `fresh` — таблица по этому адресу новая, запомненное о прежней забыть.
    pub fn font(&mut self, atlas: u32, table: u32, count: u32, fresh: bool) {
        self.put([0x0500_0000 | atlas, table, u32::from(fresh) << 31 | count]);
    }

    // ---- Точки как есть ----

    /// Цвет — 0xRRGGBB, поверхность — RGB565.
    pub fn fill(&mut self, place: &Rect, color: u32) {
        let color = color >> 8 & 0xF800 | color >> 5 & 0x07E0 | color >> 3 & 0x001F;
        self.clear(place, color << 16 | color);
    }
    /// То же, но `points` — точки уже такие, какие лежат в поверхности.
    pub fn clear(&mut self, place: &Rect, points: u32) {
        // Ускоритель принимает не больше 4095 точек за раз, а дальше экрана всё равно ничего нет.
        self.put([0x1000_0000, points, two(place.x0, place.y0), two(place.width().min(4095), place.height().min(4095))]);
    }
    /// Вся поверхность `from` — на место `to`.
    pub fn copy(&mut self, from: u32, to: &Rect) {
        self.put([0x0200_0000 | from, 0x1100_0000, 0, two(to.x0, to.y0), two(to.width(), to.height())]);
    }
    /// COPY у Tang выбирает направление как memmove, даже при перекрытии строк.
    pub fn scroll(&mut self, surface: u32, from: i32, to: &Rect) {
        self.target(surface);
        self.put([0x0200_0000 | surface, 0x1100_0000, two(0, from), two(0, to.y0), two(to.width(), to.height())]);
    }
    /// Полоса из произвольной строки другой поверхности.
    pub fn rows(&mut self, source: u32, y: i32, to: &Rect) {
        self.put([0x0200_0000 | source, 0x1100_0000, two(to.x0, y), two(to.x0, to.y0), two(to.width(), to.height())]);
    }
    /// Дальше идут сами точки: строка за строкой, каждая дополнена до целого слова.
    pub fn upload(&mut self, place: &Rect) {
        self.put([0x1200_0000, two(place.x0, place.y0), two(place.width(), place.height())]);
    }

    /// Кадр RGB565. Совпадающие плитки уже на месте. Соседние меняющиеся
    /// плитки уходят одной полосой, сплошной цвет — четырьмя словами FILL.
    pub fn video_pixels(&mut self, image: &Rect, pixels: &[u32], old: &[u32]) -> os::Result {
        // Сетка B4 совпадает с сеткой кодека V31. Одна изменённая точка
        // больше не требует пересылать семь соседних блоков 4×4.
        if image.width() <= 512 && image.width() % 4 == 0 && image.height() % 4 == 0 {
            self.video_bands::<2, 4>(image, pixels, old)
        } else {
            self.video_bands::<8, 8>(image, pixels, old)
        }
    }

    fn video_bands<const WORDS: usize, const ROWS: usize>(&mut self, image: &Rect, pixels: &[u32], old: &[u32]) -> os::Result {
        let w = image.width() as usize;
        let stride = w.div_ceil(2);
        let cols = stride.div_ceil(WORDS);
        for (i, band) in pixels.chunks(ROWS * stride).enumerate() {
            let pos = i * ROWS * stride;
            let before = old.get(pos..pos + band.len());
            if before == Some(band) { continue }
            let lines = band.len() / stride;
            // Ещё одна полоса с заголовками даже в случае, когда каждая плитка отдельная.
            self.0.try_reserve(band.len() + 4 * cols).map_err(|_| os::Error::NO_MEMORY)?;
            let mut run: Option<(usize, Option<u32>)> = None;
            for tile in 0..=cols {
                let x = (tile * WORDS).min(stride);
                let end = (x + WORDS).min(stride);
                let spans = || (0..lines).map(|row| row * stride + x..row * stride + end);
                let next = if x == stride {
                    None
                } else if WORDS == 2 && ROWS == 4 {
                    // Две точки на слово. Развёрнутое сравнение без вызовов
                    // memcmp для каждой из четырёх коротких строк.
                    let block = |p: &[u32]| {
                        let r = &p[x..x + 3 * stride + 2];
                        [r[0], r[1], r[stride], r[stride + 1], r[2 * stride], r[2 * stride + 1], r[3 * stride], r[3 * stride + 1]]
                    };
                    let a = block(band);
                    if before.is_some_and(|p| block(p) == a) {
                        None
                    } else {
                        let c = a[0];
                        Some((c == c.rotate_left(16) && a == [c; 8]).then_some(c))
                    }
                } else if before.is_some_and(|p| spans().all(|s| p[s.clone()] == band[s])) {
                    None
                } else {
                    let c = band[x];
                    let solid = c == c.rotate_left(16) && spans().all(|s| band[s].iter().all(|v| *v == c));
                    Some(solid.then_some(c))
                };
                if run.map(|(_, color)| color) == next { continue }
                if let Some((from, color)) = run {
                    let area = Rect::new((from * 2) as i32, (i * ROWS) as i32, (x * 2).min(w) as i32, (i * ROWS + lines) as i32);
                    if let Some(color) = color {
                        self.clear(&area, color);
                    } else {
                        self.upload(&area);
                        for row in band.chunks_exact(stride) {
                            self.0.extend_from_slice(&row[from..x]);
                        }
                    }
                }
                run = next.map(|color| (x, color));
            }
        }
        Ok(())
    }

    /// Декодируем только изменённые плитки относительно той же половины SDRAM.
    /// Пакет остаётся в сжатом виде и при сравнении, и между двумя FLIP.
    pub fn video_tiles(&mut self, surface: u32, image: &Rect, bands: usize, mut data: &[u32], mut old: &[u32]) -> os::Result {
        #[inline(always)]
        fn take<'a>(input: &mut &'a [u32]) -> os::Result<&'a [u32]> {
            let n = match input.first() {
                Some(0..=65535) => 1,
                Some(65536) => 9,
                Some(131072) => 65,
                _ => return Err(os::Error::BAD_VALUE),
            };
            let (op, rest) = input.split_at_checked(n).ok_or(os::Error::BAD_VALUE)?;
            *input = rest;
            Ok(op)
        }
        let cols = image.width() as usize / 16;
        // Предыдущая полоса этой же половины SDRAM уже нарисована либо
        // совпала с ней. Для вертикальных границ часто достаточно одной COPY
        // на всю группу соседних плиток, без пересылки строки через LINK.
        let mut above: [Option<&[u32]>; 640 / 16] = [None; 640 / 16];
        if cols > above.len() { return Err(os::Error::BAD_VALUE) }
        let compare = !old.is_empty();
        self.put([0x0200_0000 | surface]); // COPY читает из текущей половины
        for y in 0..bands {
            let top = y as i32 * 8;
            let lines = (image.height() - top).clamp(0, 8) as usize;
            let mut fill = None;
            let mut copy_from = None;
            self.0.try_reserve(cols * 67).map_err(|_| os::Error::NO_MEMORY)?;
            for x in 0..=cols {
                let left = x as i32 * 16;
                let mut copy = false;
                let op = if x < cols {
                    let tile = take(&mut data)?;
                    let same = compare && take(&mut old)? == tile;
                    let row = (tile.len() == 9).then_some(tile);
                    let prev = core::mem::replace(&mut above[x], row);
                    copy = !same && lines != 0 && row.is_some() && prev == row;
                    if same || lines == 0 { None } else { Some(tile) }
                } else { None };
                if !copy && let Some(from) = copy_from.take() {
                    self.put([0x1100_0000, two(from, top - 8), two(from, top), two(left - from, lines as i32)]);
                }
                let color = op.filter(|t| t.len() == 1).map(|t| t[0]);
                if let Some((from, c)) = fill {
                    if color == Some(c) { continue }
                    self.clear(&Rect::new(from, top, left, top + lines as i32), c * 0x10001);
                    fill = None;
                }
                if copy {
                    copy_from.get_or_insert(left);
                } else if let Some(c) = color {
                    fill = Some((left, c));
                } else if let Some(tile) = op {
                    let count = if tile.len() == 9 { 1 } else { lines };
                    self.upload(&Rect::new(left, top, left + 16, top + count as i32));
                    self.0.extend_from_slice(&tile[1..1 + count * 8]);
                    if lines > count {
                        // Повтор: одна строка через LINK, остальные строит Tang.
                        // 1 → 2 → 4 → 8. Каждая команда читает только уже готовые
                        // строки, в последней полосе учитываем высоту до панели.
                        for rows in [1, 2, 4] {
                            if rows >= lines { break }
                            let copy = rows.min(lines - rows) as i32;
                            self.put([0x1100_0000, two(left, top), two(left, top + rows as i32), two(16, copy)]);
                        }
                    }
                }
            }
        }
        if !data.is_empty() || !old.is_empty() { return Err(os::Error::BAD_VALUE) }
        Ok(())
    }

    // ---- Фигуры ----

    /// Прямоугольник с круглыми углами: правый нижний, левый нижний, правый верхний, левый верхний. `line` — толщина рамки, 0 — залит весь.
    /// `soft` — ширина мягкого края: так делают тени; 0 — край обычный.
    pub fn round(&mut self, place: &Rect, corners: [i32; 4], line: i32, soft: i32) {
        let edge = soft.max(1) * DOT / 2 + DOT; // запас на край
        let (width, height) = (place.width(), place.height());
        self.put([0x4300_0000 | if soft > 0 { 8 } else { 0 }]);
        self.put([place.x0 * DOT - edge, place.y0 * DOT - edge, place.x1 * DOT + edge, place.y1 * DOT + edge].map(|v| v as u32));
        self.put([(place.x0 * DOT + width * (DOT / 2)) as u32, (place.y0 * DOT + height * (DOT / 2)) as u32]); // середина
        self.put([1 << 16, 0, 0, 1 << 16]); // без поворота
        // Полуоси, радиусы и толщина — в 1/16 точки; край — обратной величиной.
        self.put([two(width * 8, height * 8), two(corners[0] * 16, corners[1] * 16), two(corners[2] * 16, corners[3] * 16)]);
        self.put([two(if soft > 1 { (65536 + soft / 2) / soft } else { 0 }, line * 16)]);
    }
    /// Знаки шрифта по их номерам; `x`, `y` — перо первого, в 1/256 точки.
    pub fn text(&mut self, x: i32, y: i32, signs: &[u16]) {
        self.put([0x4200_0000 | signs.len() as u32, x as u32, y as u32]);
        self.0.extend(signs.chunks(2).map(|pair| u32::from(*pair.get(1).unwrap_or(&0xFFFF)) << 16 | u32::from(pair[0])));
    }

    // ---- Кадр ----

    /// Показать поверхность со следующего гашения.
    pub fn flip(&mut self, surface: u32) {
        self.put([0x2000_0000 | surface]);
    }
    /// Плоскость вывода 0: поверх кадра показать место `seen` картинки, которая лежит в памяти с `memory`, по `stride` слов в строке, и
    /// стоит на экране в `at`. Точки — RGB565.
    pub fn plane(&mut self, memory: u32, stride: u32, at: &Rect, seen: &Rect) {
        let (left, top) = ((seen.x0 - at.x0) as u32, (seen.y0 - at.y0) as u32);
        let start = memory + top * stride + left / 2; // две точки в слове: старший разряд — начать со второй
        self.put([0x2200_0000 | 0x100 | 255 << 16, start | (left & 1) << 31, two(seen.x0, seen.y0), two(seen.width(), seen.height()), stride]);
    }
    pub fn no_plane(&mut self) {
        self.put([0x2200_0000]);
    }
    /// Плоскость 1, RGB565. Вход выровнен на 16 точек, флаг масштаба в младшем бите шага.
    pub fn video(&mut self, memory: u32, stride: u32, src: (i32, i32), at: Rect) {
        let step = stride | 1 | (src.0 as u32) << 12 | (src.1 as u32) << 22;
        self.put([0x22FF_0101, memory, two(at.x0, at.y0), two(at.width(), at.height()), step]);
    }
    pub fn no_video(&mut self) {
        self.put([0x2200_0001]);
    }
    pub fn no_pointer(&mut self) {
        self.put([0x2200_0000 | 4]);
    }
    /// Указатель мыши поверх кадра: `start` — слово памяти его первой видимой точки, `stride` — слов в строке.
    pub fn pointer(&mut self, place: &Rect, start: u32, stride: u32) {
        self.put([0x2200_0000 | 4 | 0x300 | 255 << 16, start, two(place.x0, place.y0), two(place.width(), place.height()), stride]);
    }
}

// ---- Контуры ----

/// Плитка, по которым контур раскладывает ускоритель: 64 × 16 точек.
const TILE: (i32, i32) = (64 * DOT, 16 * DOT);
/// Контур сложнее этого не рисуем вовсе: нарочно неверный занял бы ускоритель надолго.
const MOST_PIECES: usize = 3072;
const MOST_WORDS: usize = 16384;

/// Отрезок внутри одной плитки, концы — от её угла.
struct Piece {
    row: i32,
    column: i32,
    from: u32,
    to: u32,
}
/// Контур из замкнутых частей. Кривые сразу превращаются в отрезки, а отрезки — в куски по плиткам. Координаты — в 1/256 точки.
pub struct Contour {
    at: (i32, i32),
    start: (i32, i32),
    pieces: Vec<Piece>,
    spoiled: bool,
    /// Наименьший прямоугольник, в котором все точки контура.
    around: Rect,
}
impl Contour {
    pub fn new() -> Contour {
        Contour { at: (0, 0), start: (0, 0), pieces: Vec::new(), spoiled: false, around: Rect::new(i32::MAX, i32::MAX, i32::MIN, i32::MIN) }
    }
    /// Место на экране, целыми точками.
    pub fn place(&self) -> Rect {
        let Rect { x0, y0, x1, y1 } = self.around;
        if x0 > x1 { Rect::default() } else { Rect::new(x0.div_euclid(DOT), y0.div_euclid(DOT), x1.div_euclid(DOT) + 2, y1.div_euclid(DOT) + 2) }
    }
    fn see(&mut self, points: &[(i32, i32)]) {
        for &(x, y) in points {
            let around = &mut self.around;
            *around = Rect::new(around.x0.min(x), around.y0.min(y), around.x1.max(x), around.y1.max(y));
        }
    }
    pub fn start(&mut self, at: (i32, i32)) {
        self.close();
        self.see(&[at]);
        (self.at, self.start) = (at, at);
    }
    fn close(&mut self) {
        self.segment(self.start);
    }
    pub fn line(&mut self, to: (i32, i32)) {
        self.see(&[to]);
        self.segment(to);
    }
    pub fn curve(&mut self, a: (i32, i32), to: (i32, i32)) {
        // Кривая второго порядка — это кривая третьего, у которой контрольные точки на двух третях пути к своей.
        let third = |from: i32, a: i32| from + (a - from) * 2 / 3;
        let from = self.at;
        self.bezier((third(from.0, a.0), third(from.1, a.1)), (third(to.0, a.0), third(to.1, a.1)), to);
    }
    pub fn bezier(&mut self, a: (i32, i32), b: (i32, i32), to: (i32, i32)) {
        self.see(&[a, b, to]);
        if self.spoiled {
            return;
        }
        let from = self.at;
        // Отклонение кривой от n её хорд — не больше ¾ · max|P0 − 2P1 + P2| / n². Хватит одной восьмой точки.
        let bend = |p: i32, q: i32, r: i32| (p - 2 * q + r) as f32;
        let length = |x: f32, y: f32| sqrt(x * x + y * y);
        let most = length(bend(from.0, a.0, b.0), bend(from.1, a.1, b.1)).max(length(bend(a.0, b.0, to.0), bend(a.1, b.1, to.1)));
        let count = sqrt(0.75 * most / (DOT / 8) as f32) as i32 + 1;
        for i in 1..count {
            let t = i as f32 / count as f32;
            let u = 1.0 - t;
            let k = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
            let at = |p: i32, a: i32, b: i32, q: i32| {
                let v = k[0] * p as f32 + k[1] * a as f32 + k[2] * b as f32 + k[3] * q as f32;
                (if v < 0.0 { v - 0.5 } else { v + 0.5 }) as i32
            };
            self.segment((at(from.0, a.0, b.0, to.0), at(from.1, a.1, b.1, to.1)));
        }
        self.segment(to);
    }

    /// Разрезать отрезок по границам плиток: сначала на полосы, потом каждую полосу — на плитки.
    fn segment(&mut self, to: (i32, i32)) {
        let from = self.at;
        self.at = to;
        if from.1 == to.1 {
            return; // горизонтальный отрезок площади не даёт
        }
        let down = to.1 > from.1;
        let mut a = from;
        while a != to && !self.spoiled {
            let edge = border(a.1, TILE.1, down);
            let last = if down { edge >= to.1 } else { edge <= to.1 };
            let b = if last { to } else { (between((from.1, from.0), (to.1, to.0), edge), edge) };
            self.strip(a, b);
            a = b;
        }
    }
    fn strip(&mut self, from: (i32, i32), to: (i32, i32)) {
        let right = to.0 > from.0;
        let mut a = from;
        while a != to && !self.spoiled {
            let edge = border(a.0, TILE.0, right);
            let last = from.0 == to.0 || if right { edge >= to.0 } else { edge <= to.0 };
            let b = if last { to } else { (edge, between(from, to, edge)) };
            if a.1 != b.1 {
                let (column, row) = (a.0.min(b.0).div_euclid(TILE.0), a.1.min(b.1).div_euclid(TILE.1));
                // Ускоритель ведёт отрезок сверху вниз. Если он, идя влево, коснётся края плитки раньше своего конца, остаток попадёт не в ту
                // точку, и за контуром останется черта до конца плитки. Поэтому такой отрезок кончается на 1/256 точки правее края.
                let (above, below) = if a.1 < b.1 { (a, b) } else { (b, a) };
                let shy = below.0 == column * TILE.0 && above.0 > below.0;
                let inside = |p: (i32, i32)| two(p.0 - column * TILE.0 + i32::from(shy && p == below), p.1 - row * TILE.1);
                self.spoiled = self.pieces.len() == MOST_PIECES;
                self.pieces.push(Piece { row, column, from: inside(a), to: inside(b) });
            }
            a = b;
        }
    }
}
/// Ближайшая граница плиток в эту сторону; от самой границы — уже следующая.
fn border(at: i32, size: i32, forward: bool) -> i32 {
    if forward { (at.div_euclid(size) + 1) * size } else { ((at + size - 1).div_euclid(size) - 1) * size }
}
/// Второе число точки на отрезке, у которой первое — `at`.
fn between(from: (i32, i32), to: (i32, i32), at: i32) -> i32 {
    // Считаем всегда от меньшего к большему: округление половины при отрицательной длине сдвинуло бы и ровный отрезок.
    let (from, to) = if from.0 < to.0 { (from, to) } else { (to, from) };
    let whole = i64::from(to.0 - from.0);
    let part = i64::from(to.1 - from.1) * i64::from(at - from.0);
    from.1 + ((2 * part + whole).div_euclid(2 * whole)) as i32
}

impl Commands {
    /// Залить контур. `holes` — место, обведённое дважды, пустое. `false` — слишком сложный, не нарисован.
    pub fn contour(&mut self, mut contour: Contour, holes: bool) -> bool {
        contour.close();
        if contour.spoiled {
            return false;
        }
        let pieces = &mut contour.pieces;
        pieces.sort_unstable_by_key(|piece| (piece.row, piece.column));
        let begin = self.0.len();
        // Полосы сверху вниз, в полосе — плитки слева направо, без пропусков: через пустые идёт перенос покрытия.
        for strip in pieces.chunk_by(|a, b| a.row == b.row) {
            let mut rest = strip;
            let (first, last) = (strip[0].column, strip[strip.len() - 1].column);
            for column in first..=last {
                let (here, next) = rest.split_at(rest.partition_point(|piece| piece.column == column));
                rest = next;
                self.put([0x4400_0000 | u32::from(holes) << 23 | u32::from(column == first) << 22 | here.len() as u32, two(column, strip[0].row)]);
                here.iter().for_each(|piece| self.put([piece.from, piece.to]));
                if self.0.len() - begin > MOST_WORDS {
                    self.0.truncate(begin);
                    return false;
                }
            }
        }
        true
    }
}
