//! Шаги рисования (`abi/screen.h`) → команды ускорителя.
use crate::{
    commands::{A8, Commands, Contour, DOT},
    fonts::{ATLAS, ATLAS_SIZE, CHARS, FONTS, Font},
    rect::Rect,
};
use os::{
    Error, Result,
    abi::*,
    alloc::{string::String, vec::Vec},
    icons::Icon,
};

// ---- Буквы ----

/// Номер поверхности, где лежит атлас.
const ATLAS_SURFACE: u32 = 2;
const COUNT: u32 = CHARS.len() as u32;
/// Начала таблиц — кратно пакету памяти.
const TABLE_WORDS: u32 = (4 * COUNT).next_multiple_of(8);
/// Сколько слов в памяти Tang займут буквы.
pub const FONT_WORDS: u32 = ATLAS.len() as u32 + FONTS.len() as u32 * TABLE_WORDS;

/// Номер знака в шрифте. Буквы нет — «?».
fn number(letter: char) -> u16 {
    const { assert!(CHARS[0] == ' ' as u32 && CHARS[0x7E - 0x20] == '~' as u32 && ATLAS.len() % 8 == 0) }
    let place = |code: u32| CHARS.binary_search(&code);
    let found = match letter {
        ' '..='~' => letter as usize - 0x20, // эти стоят первыми и подряд
        _ => place(letter as u32).unwrap_or('?' as usize - 0x20),
    };
    found as u16
}
/// На сколько от знака идёт перо, в 1/256 точки.
fn advance(font: &Font, number: u16) -> i32 {
    font.table[usize::from(number)][3] as i32
}
pub fn width(font: &Font, text: &str) -> i32 {
    (text.chars().map(|letter| advance(font, number(letter))).sum::<i32>() + DOT - 1) / DOT
}
/// Какое место на самом деле займут буквы, если левый верхний угол строки — `x`, `top`. Цифры, например, ниже верха строки на несколько точек и до её низа не
/// достают. Считаем по буквам, а не по всей строке: программа рисует под новой надписью фон там, где видела прежнюю, и если место больше самих
/// букв хоть на точку, то этой точки фон не закроет, и прежняя надпись останется в записи окна навсегда (`record.rs`). Время песни меняется
/// каждую секунду — за двадцать минут таких надписей набиралась тысяча, каждый шаг перебирал их все, и служба экрана занимала почти целое
/// ядро (31.12.2026).
fn place(font: &Font, x: i32, top: i32, text: &str) -> Rect {
    let (mut pen, base, mut all) = (x * DOT, top + font.ascent, Rect::default());
    for letter in text.chars() {
        // Слова таблицы: место в атласе; размер знака — высота и ширина; на сколько его верх выше базовой линии и насколько он правее пера.
        let [_, size, shift, step] = font.table[usize::from(number(letter))];
        let half = |word: u32| i32::from(word as i16);
        let sign = Rect::sized(pen / DOT + half(shift), base - half(shift >> 16), half(size), half(size >> 16));
        if !sign.empty() {
            all = if all.empty() { sign } else { all.with(&sign) };
        }
        pen += step as i32;
    }
    all
}
/// Написать строку: `x`, `top` — её левый верхний угол. `font` — номер, `at` — где в памяти Tang лежат буквы.
pub fn text(to: &mut Commands, font: usize, x: i32, top: i32, text: &str, color: u32) {
    let signs: Vec<u16> = text.chars().map(number).collect();
    let (mut pen, form) = (x * DOT, &FONTS[font]);
    to.font(ATLAS_SURFACE, FONTS_AT + ATLAS.len() as u32 + font as u32 * TABLE_WORDS, COUNT, false);
    to.paint(color);
    for part in signs.chunks(128) {
        to.text(pen, (top + form.ascent) * DOT, part);
        pen += part.iter().map(|&sign| advance(form, sign)).sum::<i32>();
    }
}
/// Где в памяти Tang лежат буквы: сразу за двумя кадрами и тремя указателями.
pub const FONTS_AT: u32 = crate::desk::POINTERS_AT + 3 * crate::desk::POINTER_WORDS;

/// Память Tang чиста: выгрузить туда атлас и таблицы. `table` — номер поверхности на время выгрузки.
pub fn load_fonts(to: &mut Commands, table: u32) {
    const ROW: usize = 256; // слов
    let mut upload = |at: u32, words: &[u32]| {
        let rows = words.len().div_ceil(ROW) as i32;
        to.surface(table, at, A8, ROW as u32, (4 * ROW as i32, rows));
        to.target(table);
        for (row, part) in words.chunks(ROW).enumerate() {
            to.upload(&Rect::sized(0, row as i32, 4 * part.len() as i32, 1));
            to.0.extend_from_slice(part);
        }
    };
    upload(FONTS_AT, &ATLAS);
    let tables = FONTS_AT + ATLAS.len() as u32;
    for (i, font) in (0..).zip(&FONTS) {
        upload(tables + i * TABLE_WORDS, font.table.as_flattened());
    }
    to.surface(ATLAS_SURFACE, FONTS_AT, A8, ATLAS_SIZE.0 as u32 / 4, ATLAS_SIZE);
    for i in 0..FONTS.len() as u32 {
        to.font(ATLAS_SURFACE, tables + i * TABLE_WORDS, COUNT, true);
    }
}

// ---- Контуры ----

/// Контур числами `SCREEN_PATH`. `point` переводит их в место на экране, в 1/256 точки. `None` — числа неверные.
fn contour(numbers: impl Iterator<Item = i16>, point: impl Fn(i32, i32) -> (i32, i32)) -> Option<Contour> {
    let (mut numbers, mut contour, mut first) = (numbers.map(i32::from), Contour::new(), true);
    while let Some(step) = numbers.next() {
        let mut next = || Some(point(numbers.next()?, numbers.next()?));
        match step as u32 {
            SCREEN_MOVE => contour.start(next()?),
            _ if first => return None,
            SCREEN_LINE => contour.line(next()?),
            SCREEN_CURVE => contour.curve(next()?, next()?),
            SCREEN_BEZIER => contour.bezier(next()?, next()?, next()?),
            _ => return None,
        }
        first = false;
    }
    (!first).then_some(contour)
}
/// Значок размером `size` точек с углом в `x`, `y`; `color` — всем частям этот цвет.
pub fn icon(to: &mut Commands, icon: Icon, x: i32, y: i32, size: i32, color: Option<u32>) {
    icon_with(to, icon, x, y, size, |usual| color.unwrap_or(usual));
}
/// То же, но каждой части — свой цвет вместо обычного.
pub fn icon_with(to: &mut Commands, icon: Icon, x: i32, y: i32, size: i32, color: impl Fn(u32) -> u32) {
    // Клетка значка — 24 × 64 единицы: точка в них — DOT · size / (24 · 64), то есть size / 6.
    let point = |a: i32, b: i32| (x * DOT + a * size / 6, y * DOT + b * size / 6);
    for part in icon {
        if let Some(contour) = contour(part.numbers.iter().copied(), point) {
            to.paint(color(part.colors[0]));
            to.contour(contour, part.holes);
        }
    }
}

// ---- Шаги ----

pub enum Step<'a> {
    Fill {
        place: Rect,
        color: u32,
    },
    Round {
        place: Rect,
        color: u32,
        radius: i32,
        line: i32,
        blur: i32,
    },
    Text {
        x: i32,
        y: i32,
        font: usize,
        letters: &'a [u8],
        color: u32,
    },
    Path {
        x: i32,
        y: i32,
        numbers: &'a [u8],
        holes: bool,
        color: u32,
    },
    Pixels {
        place: Rect,
        points: &'a [u8],
    },
    /// Дальше рисовать только здесь; пусто — везде.
    Clip {
        place: Rect,
    },
}

/// Разобрать весь список. Неверен хоть один шаг — ошибка: рисовать половину незачем. `picture` — размер картинки, если рисуют прямо
/// в неё: тогда можно и готовые точки.
pub fn read(mut bytes: &[u8], picture: Option<(i32, i32)>) -> Result<Vec<Step<'_>>> {
    let mut steps = Vec::new();
    while !bytes.is_empty() {
        let size = usize::from(u16::from_le_bytes(*bytes.first_chunk().ok_or(Error::BAD_VALUE)?));
        if size < 4 || size % 4 != 0 || size > bytes.len() {
            return Err(Error::BAD_VALUE);
        }
        let (step, rest) = bytes.split_at(size);
        steps.push(one(step, picture).ok_or(Error::BAD_VALUE)?);
        bytes = rest;
    }
    Ok(steps)
}
fn one(step: &[u8], picture: Option<(i32, i32)>) -> Option<Step<'_>> {
    let half = |at: usize| step.get(at..at + 2)?.try_into().ok().map(u16::from_le_bytes);
    let wide = |at: usize| step.get(at..at + 4)?.try_into().ok().map(u32::from_le_bytes);
    let int = |at: usize| half(at).map(i32::from);
    let signed = |at: usize| half(at).map(|v| i32::from(v as i16));
    let (x, y) = (signed(4)?, signed(6)?);
    let (a, b) = (int(8)?, int(10)?); // у прямоугольников — ширина и высота
    let place = Rect::sized(x, y, a, b);
    Some(match u32::from(half(2)?) {
        SCREEN_FILL if step.len() == size_of::<screen_fill>() => Step::Fill { place, color: wide(12)? },
        SCREEN_BOX if step.len() == size_of::<screen_box>() => {
            let (radius, line, blur) = (int(16)?, int(18)?, int(20)?);
            if a > 4000 || b > 4000 || blur > 128 || line > 64 {
                return None;
            }
            Step::Round { place, color: wide(12)?, radius: radius.min(a.min(b) / 2), line, blur }
        }
        SCREEN_TEXT => {
            let start = size_of::<screen_text>();
            let font = usize::try_from(a).ok().filter(|&font| font < FONTS.len())?;
            Step::Text { x, y, font, letters: step.get(start..start + b as usize)?, color: 0xFF00_0000 | wide(12)? }
        }
        SCREEN_PATH if a <= SCREEN_PATH_NUMBERS as i32 => {
            let start = size_of::<screen_path>();
            let numbers = step.get(start..start + 2 * a as usize)?;
            contour(int16(numbers), |_, _| (0, 0))?; // у каждого хода свои числа?
            Step::Path { x, y, numbers, holes: b != 0, color: wide(12)? }
        }
        SCREEN_PIXELS => {
            let (points, (width, height)) = (step.get(size_of::<screen_pixels>()..)?, picture?);
            if place.empty() || x < 0 || y < 0 || place.x1 > width || place.y1 > height || points.len() != ((a + 1) / 2 * 4 * b) as usize {
                return None;
            }
            Step::Pixels { place, points }
        }
        SCREEN_CLIP if step.len() == size_of::<screen_clip>() => picture.map(|_| Step::Clip { place })?,
        _ => return None,
    })
}
fn int16(bytes: &[u8]) -> impl Iterator<Item = i16> {
    bytes.as_chunks().0.iter().map(|&pair| i16::from_le_bytes(pair))
}

impl Step<'_> {
    /// Нарисовать, считая координаты от `dx`, `dy`. Возвращает, какое место шаг занял.
    pub fn draw(&self, to: &mut Commands, dx: i32, dy: i32) -> Rect {
        match *self {
            Step::Fill { ref place, .. } | Step::Round { ref place, .. } if place.empty() => Rect::default(),
            Step::Fill { ref place, color } => {
                let place = place.moved(dx, dy);
                to.fill(&place, color);
                place
            }
            Step::Round { ref place, color, radius, line, blur } => {
                let (place, edge) = (place.moved(dx, dy), blur / 2 + 2);
                to.paint(color);
                to.round(&place, [radius; 4], line, blur);
                place.wider(edge, edge, edge, edge)
            }
            Step::Text { letters: [], .. } | Step::Clip { .. } => Rect::default(),
            Step::Text { x, y, font, letters, color } => {
                let (x, y, letters) = (x + dx, y + dy, String::from_utf8_lossy(letters));
                text(to, font, x, y, &letters, color);
                place(&FONTS[font], x, y, &letters)
            }
            Step::Path { x, y, numbers, holes, color } => {
                let point = |a: i32, b: i32| ((x + dx) * DOT + a * (DOT / 16), (y + dy) * DOT + b * (DOT / 16));
                let Some(contour) = contour(int16(numbers), point) else { return Rect::default() };
                let place = contour.place();
                to.paint(color);
                if to.contour(contour, holes) { place } else { Rect::default() }
            }
            Step::Pixels { ref place, points } => {
                let place = place.moved(dx, dy);
                to.upload(&place);
                to.0.extend(points.as_chunks().0.iter().map(|&word| u32::from_le_bytes(word)));
                place
            }
        }
    }
}

// ---- Готовый рисунок ----

/// Рисунок, уже переведённый в команды: место на экране у него одно, поэтому считать контуры и буквы каждый раз заново не нужно.
/// Команды каждой части записаны отдельно: когда на экране устарел только уголок, уходят лишь те, что его задевают.
#[derive(Default)]
pub struct Drawing {
    words: Vec<u32>,
    parts: Vec<Part>,
}
struct Part {
    place: Rect,
    from: usize,
    to: usize,
}
impl Drawing {
    /// Память кончилась — ошибка, прежний рисунок у клиента цел.
    pub fn build(steps: &[Step], x: i32, y: i32) -> Result<Drawing> {
        let (mut drawing, mut scratch) = (Drawing::default(), Commands::default());
        for step in steps {
            scratch.0.clear();
            let place = step.draw(&mut scratch, x, y);
            drawing.words.try_reserve(scratch.0.len()).map_err(|_| Error::NO_MEMORY)?;
            drawing.parts.try_reserve(1).map_err(|_| Error::NO_MEMORY)?;
            drawing.part(place, |to| to.0.extend_from_slice(&scratch.0));
        }
        Ok(drawing)
    }
    /// Ещё одна часть: сколько места на экране она занимает и чем её рисуют.
    pub fn part(&mut self, place: Rect, draw: impl FnOnce(&mut Commands)) {
        if place.empty() {
            return;
        }
        let mut commands = Commands(core::mem::take(&mut self.words));
        let from = commands.0.len();
        draw(&mut commands);
        self.words = commands.0;
        self.parts.push(Part { place, from, to: self.words.len() });
    }
    /// Нарисовать всё, что задевает это место. Отсечение уже задано.
    pub fn draw(&self, to: &mut Commands, stale: &Rect) {
        for part in &self.parts {
            if !part.place.cut(stale).empty() {
                to.0.extend_from_slice(&self.words[part.from..part.to]);
            }
        }
    }
    /// Места, где новый рисунок не такой, как этот.
    pub fn differs(&self, fresh: &Drawing) -> Vec<Rect> {
        let mut places = Vec::new();
        if self.parts.len() == fresh.parts.len() {
            for (old, new) in self.parts.iter().zip(&fresh.parts) {
                if old.place != new.place || self.words[old.from..old.to] != fresh.words[new.from..new.to] {
                    places.extend([old.place, new.place]);
                }
            }
        } else {
            places.extend(self.places().chain(fresh.places()));
        }
        places
    }
    pub fn places(&self) -> impl Iterator<Item = Rect> {
        self.parts.iter().map(|part| part.place)
    }
}
