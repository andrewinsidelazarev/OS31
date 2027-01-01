//! Сетка простого текста: у каждого знака своя клетка, и все клетки одинаковые.
//!
//! В TXT, INI и текстах программ важны столбцы, отступы и рамки из чёрточек, а не страницы. Поэтому такой файл
//! раскладывается не на лист, а в СЕТКУ, как на экране старого компьютера: один шрифт на весь файл, ширина клетки —
//! целое число точек экрана, высота строки — тоже. Тогда буквы стоят ровно друг под другом и нигде не расплываются.
//!
//! РАЗМЕР. Обычно размер букв задают в пунктах, а ширина получается какая получится: 7,2 точки, 8,4… Здесь наоборот:
//! человек выбирает, СКОЛЬКО ТОЧЕК занимает знак, — 8, 9, 10 или 12, — а размер букв считается из этого. У Liberation
//! Mono знак занимает 0,6 размера, значит, размер — это клетка, делённая на 0,6.
//!
//! ЕДИНИЦЫ. Раскладка считает в твипах (1/1440 дюйма), а при 100 % в точке экрана ровно 15 твипов. Поэтому и клетка, и
//! строка — целые числа твипов, и ни на какой длине строки ошибка не накапливается.
//!
//! РАМКИ. Знаки `┌ ═ ╬` рисуем сами, а не берём из шрифта. В шрифте у них размытые края, и на стыке двух клеток видны
//! светлые щели. Своя чёрточка доходит до самого края клетки, и соседние смыкаются без просвета.

use crate::doc::Doc;
use crate::fonts::{Book, Pick};
use crate::layout::Sign;
use crate::num::round;
use crate::raster::Bitmap;
use alloc::{vec, vec::Vec};

/// Твипов в точке экрана при 100 %.
pub const DOT: u32 = 15;
/// Ширины клетки, из которых выбирают, и высота строки к каждой.
pub const CELLS: [(u32, u32); 4] = [(8, 15), (9, 17), (10, 19), (12, 23)];
/// Шаги табуляции.
pub const TABS: [u32; 3] = [2, 4, 8];
/// Ширина строки, которую не переносят: так далеко вправо текст не уходит никогда.
const ENDLESS: u32 = 1 << 28;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Mesh {
    /// Точек на знак.
    pub cell: u32,
    /// Табуляция — до следующей позиции, кратной этому числу знаков.
    pub tab: u32,
    /// Длинная строка переносится, а не уходит вправо.
    pub wrap: bool,
    /// Шрифт с буквами одной ширины. Иначе — обычный, с той же высотой букв: им удобнее читать, но столбцы не держатся.
    pub mono: bool,
}
impl Default for Mesh {
    fn default() -> Mesh {
        Mesh { cell: 9, tab: 4, wrap: true, mono: true }
    }
}
impl Mesh {
    /// Высота строки, точек.
    pub fn line(&self) -> u32 {
        CELLS.iter().find(|(cell, _)| *cell == self.cell).map_or(self.cell * 17 / 9, |(_, line)| *line)
    }
    pub fn family(&self) -> &'static str {
        if self.mono { "Liberation Mono" } else { "Liberation Sans" }
    }
    /// Размер букв, твипы: клетка / 0,6.
    pub fn size(&self) -> f32 {
        (self.cell * DOT) as f32 / 0.6
    }
    /// От верха строки до линии, на которой стоят буквы, твипы — целое число точек.
    pub fn ascent(&self) -> f32 {
        // Под линию уходят хвостики «у» и «р»: у Mono 615 единиц из 2048, у Sans — 434. Что осталось, стоит над ней.
        let below = self.size() / DOT as f32 * if self.mono { 615.0 } else { 434.0 } / 2048.0;
        (self.line() * DOT) as f32 - (round(below) as u32 * DOT) as f32
    }
    /// Ширина колонки, твипы: `dots` — сколько точек в окне. Клеток помещается целое число.
    pub fn width(&self, dots: u32) -> u32 {
        if self.wrap { (dots / self.cell).max(10) * self.cell * DOT } else { ENDLESS }
    }
    /// Обойти знаки куска абзаца. Оформления в простом тексте нет, поэтому `style` у всех — нулевой.
    pub fn signs(&self, doc: &Doc, para: usize, book: &Book, from: usize, to: usize, each: &mut dyn FnMut(Sign)) {
        let pick = book.pick(self.family(), false, false);
        let (cell, size, ascent) = ((self.cell * DOT) as f32, self.size(), self.ascent());
        let descent = (self.line() * DOT) as f32 - ascent;
        let text = doc.text(para);
        for (offset, sign) in text[from..to.min(text.len())].char_indices() {
            let (found, glyph) = book.glyph(pick, sign);
            let face = book.face(found);
            let own = f32::from(face.advance(glyph)) * size / f32::from(face.units);
            let advance = match sign {
                '\t' => (self.tab.max(1) as f32) * cell,
                // Иероглиф занимает две клетки, значок, который ставится над буквой, — ни одной.
                _ if self.mono => if own < cell * 0.25 { 0.0 } else { round(own / cell).max(1) as f32 * cell },
                _ => own,
            };
            each(Sign { at: (from + offset) as u32, sign, style: 0, object: 0, note: false, pick: Pick { face: found, ..pick }, glyph, size, rise: 0.0, advance, ascent, descent });
        }
    }
}

/// Чем нарисован луч рамки: ничем, одной чертой, двумя или толстой.
const NO: u8 = 0;
const ONE: u8 = 1;
const TWO: u8 = 2;
const FAT: u8 = 3;
/// Знаки рамок и их лучи: вверх, вниз, влево, вправо.
const FRAMES: [(char, [u8; 4]); 51] = [
    ('─', [NO, NO, ONE, ONE]), ('│', [ONE, ONE, NO, NO]), ('┌', [NO, ONE, NO, ONE]), ('┐', [NO, ONE, ONE, NO]),
    ('└', [ONE, NO, NO, ONE]), ('┘', [ONE, NO, ONE, NO]), ('├', [ONE, ONE, NO, ONE]), ('┤', [ONE, ONE, ONE, NO]),
    ('┬', [NO, ONE, ONE, ONE]), ('┴', [ONE, NO, ONE, ONE]), ('┼', [ONE, ONE, ONE, ONE]),
    ('━', [NO, NO, FAT, FAT]), ('┃', [FAT, FAT, NO, NO]), ('┏', [NO, FAT, NO, FAT]), ('┓', [NO, FAT, FAT, NO]),
    ('┗', [FAT, NO, NO, FAT]), ('┛', [FAT, NO, FAT, NO]), ('┣', [FAT, FAT, NO, FAT]), ('┫', [FAT, FAT, FAT, NO]),
    ('┳', [NO, FAT, FAT, FAT]), ('┻', [FAT, NO, FAT, FAT]), ('╋', [FAT, FAT, FAT, FAT]),
    ('═', [NO, NO, TWO, TWO]), ('║', [TWO, TWO, NO, NO]), ('╒', [NO, ONE, NO, TWO]), ('╓', [NO, TWO, NO, ONE]),
    ('╔', [NO, TWO, NO, TWO]), ('╕', [NO, ONE, TWO, NO]), ('╖', [NO, TWO, ONE, NO]), ('╗', [NO, TWO, TWO, NO]),
    ('╘', [ONE, NO, NO, TWO]), ('╙', [TWO, NO, NO, ONE]), ('╚', [TWO, NO, NO, TWO]), ('╛', [ONE, NO, TWO, NO]),
    ('╜', [TWO, NO, ONE, NO]), ('╝', [TWO, NO, TWO, NO]), ('╞', [ONE, ONE, NO, TWO]), ('╟', [TWO, TWO, NO, ONE]),
    ('╠', [TWO, TWO, NO, TWO]), ('╡', [ONE, ONE, TWO, NO]), ('╢', [TWO, TWO, ONE, NO]), ('╣', [TWO, TWO, TWO, NO]),
    ('╤', [NO, ONE, TWO, TWO]), ('╥', [NO, TWO, ONE, ONE]), ('╦', [NO, TWO, TWO, TWO]), ('╧', [ONE, NO, TWO, TWO]),
    ('╨', [TWO, NO, ONE, ONE]), ('╩', [TWO, NO, TWO, TWO]), ('╪', [ONE, ONE, TWO, TWO]), ('╫', [TWO, TWO, ONE, ONE]),
    ('╬', [TWO, TWO, TWO, TWO]),
];

/// Прямоугольники, из которых состоит рамка или закрашенная клетка: `[x0, y0, x1, y1]` внутри клетки шириной `wide` и
/// высотой `high`, и плотность закраски. Пусто — этот знак рисует шрифт.
pub fn strokes(sign: char, wide: i32, high: i32) -> Vec<([i32; 4], u8)> {
    let all = |place: [i32; 4]| vec![(place, 255)];
    // Закрашенные клетки: половины, доли и три вида «серого».
    let eighth = |size: i32, part: u32| (size * part as i32 + 4) / 8;
    match sign {
        '█' => return all([0, 0, wide, high]),
        '▀' => return all([0, 0, wide, high / 2]),
        '\u{2581}'..='\u{2587}' => return all([0, high - eighth(high, sign as u32 - 0x2580), wide, high]),
        '\u{2589}'..='\u{258F}' => return all([0, 0, eighth(wide, 0x2590 - sign as u32), high]),
        '▐' => return all([eighth(wide, 4), 0, wide, high]),
        '░' => return vec![([0, 0, wide, high], 64)],
        '▒' => return vec![([0, 0, wide, high], 128)],
        '▓' => return vec![([0, 0, wide, high], 192)],
        _ => {}
    }
    let Some((_, arms)) = FRAMES.iter().find(|(one, _)| *one == sign) else { return Vec::new() };
    let (cx, cy) = (wide / 2, (high - 2) / 2);
    let mut out = Vec::new();
    for (arm, &kind) in arms.iter().enumerate() {
        // Луч идёт от середины клетки к её краю: `ahead` — в какую сторону. Напротив него — луч `other`, а поперёк — два:
        // `sides[0]` слева (или сверху), `sides[1]` справа (или снизу).
        let (upright, ahead) = (arm < 2, if arm % 2 == 0 { -1 } else { 1 });
        let other = arms[arm ^ 1];
        let sides = if upright { [arms[2], arms[3]] } else { [arms[0], arms[1]] };
        // Черта луча: `track` — на сколько она в стороне от середины. `start` — откуда она начинается: у двойных рамок
        // внутренняя черта угла короче внешней, и только тогда угол не перечёркнут крест-накрест.
        let mut line = |track: i32, start: i32, thick: i32| {
            let (middle, along, size) = if upright { (cx, cy, high) } else { (cy, cx, wide) };
            let from = along + ahead * start;
            let (from, to) = if ahead < 0 { (0, from + 1) } else { (from, size) };
            let (low, up) = (middle + track - thick / 2, middle + track - thick / 2 + thick);
            out.push((if upright { [low, from, up, to] } else { [from, low, to, up] }, 255));
        };
        match kind {
            ONE => {
                let doubles = sides.iter().filter(|side| **side == TWO).count();
                line(0, if other != NO { 0 } else { [0, -1, 1][doubles] }, 1);
            }
            TWO => {
                for (track, near, far) in [(-1, sides[0], sides[1]), (1, sides[1], sides[0])] {
                    let start = if near == TWO { 1 } else if near == NO && other == NO && far == TWO { -1 } else { 0 };
                    line(track, start, 1);
                }
            }
            FAT => line(0, -1, 3),
            _ => {}
        }
    }
    out
}
/// Нарисовать такой знак картинкой в клетку: её левый верхний угол — угол клетки. `None` — знак рисует шрифт.
pub fn drawn(sign: char, wide: i32, high: i32) -> Option<Bitmap> {
    if !('\u{2500}'..='\u{259F}').contains(&sign) {
        return None;
    }
    let strokes = strokes(sign, wide, high);
    if strokes.is_empty() {
        return None;
    }
    let mut alpha = vec![0u8; (wide * high) as usize];
    for ([x0, y0, x1, y1], much) in strokes {
        for y in y0.max(0)..y1.min(high) {
            alpha[(y * wide + x0.max(0)) as usize..(y * wide + x1.min(wide)) as usize].fill(much);
        }
    }
    Some(Bitmap { left: 0, top: 0, width: wide as usize, height: high as usize, alpha })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::Pos;
    use crate::flow::Flow;
    use crate::layout::{Pages, lay};
    use crate::ttf::Face;

    fn book() -> Book {
        let mut book = Book::new();
        for file in ["LiberationSerif-Regular.ttf", "LiberationSans-Regular.ttf", "LiberationMono-Regular.ttf"] {
            let bytes = std::fs::read(format!(r"C:\Windows\Fonts\{file}")).expect("шрифты Liberation ставит LibreOffice");
            book.add(Face::open(Box::new(bytes), 0).expect("шрифт"));
        }
        book
    }
    fn plain(text: &str, mesh: Mesh, dots: u32) -> Doc {
        let mut doc = Doc::from_plain(text.into());
        doc.lay_plain(mesh, dots);
        doc
    }

    /// Каждый знак стоит ровно в своей клетке, на любом месте строки и при любой ширине клетки.
    #[test]
    fn every_sign_in_its_cell() {
        let book = book();
        for (cell, line) in CELLS {
            let mesh = Mesh { cell, ..Mesh::default() };
            let doc = plain("Жiw№—│ W.,│ёЩ║", mesh, 900);
            let mut at = 0;
            mesh.signs(&doc, 0, &book, 0, doc.text(0).len(), &mut |sign| {
                assert_eq!((sign.advance, sign.ascent + sign.descent), ((cell * DOT) as f32, (line * DOT) as f32), "{}", sign.sign);
                at += 1;
            });
            assert_eq!(at, 14);
            assert_eq!(mesh.ascent() % DOT as f32, 0.0);
        }
    }
    /// Перенос — по пробелу, а если его нет — по краю сетки; без переноса строка одна, какой бы длинной ни была.
    #[test]
    fn wraps_by_cells() {
        let book = book();
        let long = "раз два три четыре пять шесть семь восемь девять десять";
        let doc = plain(long, Mesh::default(), 9 * 20 + 5);
        let laid = lay(&doc, 0, &book, doc.page.width as f32, "", Pages::default(), &[]);
        let lines: Vec<&str> = laid.lines.iter().map(|line| &doc.text(0)[line.from as usize..line.to as usize]).collect();
        assert_eq!(lines, ["раз два три четыре ", "пять шесть семь ", "восемь девять десять"]);
        let doc = plain(&"═".repeat(50), Mesh::default(), 9 * 20);
        let laid = lay(&doc, 0, &book, doc.page.width as f32, "", Pages::default(), &[]);
        assert_eq!(laid.lines.iter().map(|line| (line.to - line.from) / 3).collect::<Vec<_>>(), [20, 20, 10]);
        let doc = plain(&long.repeat(300), Mesh { wrap: false, ..Mesh::default() }, 180);
        let laid = lay(&doc, 0, &book, doc.page.width as f32, "", Pages::default(), &[]);
        assert_eq!(laid.lines.len(), 1);
        assert_eq!(laid.lines[0].width, (long.chars().count() * 300 * 9 * 15) as f32);
    }
    /// Табуляция идёт до следующей позиции, а не на одинаковое расстояние.
    #[test]
    fn tabs_stop_at_columns() {
        let book = book();
        for tab in TABS {
            let mut doc = plain("a\tb\nabc\tb\nabcdefgh\tb", Mesh { tab, ..Mesh::default() }, 900);
            let mut flow = Flow::new();
            flow.sync(&mut doc, &book);
            for (para, before) in [(0usize, 1u32), (1, 3), (2, 8)] {
                let column = flow.caret(&doc, &book, Pos { para, at: before as usize + 1 }).0 / 135.0;
                assert_eq!(column, ((before / tab + 1) * tab) as f32);
            }
        }
    }
    /// Страниц нет: сколько бы строк ни было, это одна лента без разрывов, а строка — ровно столько точек, сколько обещано.
    #[test]
    fn one_endless_page() {
        let book = book();
        let mut doc = plain(&"строка\n".repeat(20_000), Mesh::default(), 900);
        let mut flow = Flow::new();
        flow.sync(&mut doc, &book);
        assert_eq!(flow.pages(), 1);
        for para in [0usize, 1, 777, 9_999, 20_000] {
            assert_eq!((flow.line_top(para, 0) / 15.0 + 0.05).floor(), (para * 17) as f32);
        }
        // Щелчок по середине знака попадает в него самого, на любой строке.
        for para in [3usize, 15_000] {
            assert_eq!(flow.hit(&doc, &book, 135.0 * 2.2, (para * 255) as f32 + 100.0), Pos { para, at: 4 });
        }
        // Набрали букву — изменилась одна строка.
        doc.insert(Pos { para: 100, at: 0 }, "ы", 0, false);
        let change = flow.sync(&mut doc, &book).expect("изменилось");
        assert_eq!((change.from, change.to), (100.0 * 255.0, 101.0 * 255.0));
    }
    /// Рамка смыкается: луч каждого знака доходит до края клетки, а у соседа начинается с того же места.
    #[test]
    fn frames_join() {
        for (wide, high) in CELLS {
            let (wide, high) = (wide as i32, high as i32);
            let edge = |sign: char, side: usize| -> Vec<bool> {
                let it = drawn(sign, wide, high).unwrap();
                let at = |x: i32, y: i32| it.alpha[(y * wide + x) as usize] != 0;
                if side < 2 { (0..wide).map(|x| at(x, if side == 0 { 0 } else { high - 1 })).collect() } else { (0..high).map(|y| at(if side == 2 { 0 } else { wide - 1 }, y)).collect() }
            };
            for (sign, arms) in FRAMES {
                for (side, kind) in arms.iter().enumerate() {
                    let straight = match (side < 2, *kind) { (true, ONE) => '│', (true, TWO) => '║', (true, FAT) => '┃', (false, ONE) => '─', (false, TWO) => '═', (false, FAT) => '━', _ => {
                        assert!(edge(sign, side).iter().all(|on| !on), "{sign}: лишний луч {side}");
                        continue;
                    } };
                    assert_eq!(edge(sign, side), edge(straight, side ^ 1), "{sign}, сторона {side}");
                }
            }
        }
    }
    /// Углы двойной рамки: внешняя черта длинная, внутренняя короткая, между ними просвет.
    #[test]
    fn double_corner() {
        let it = drawn('╔', 9, 17).unwrap();
        let rows: Vec<String> = it.alpha.chunks(9).skip(5).take(6).map(|row| row.iter().map(|dot| if *dot != 0 { '#' } else { '.' }).collect()).collect();
        assert_eq!(rows, [".........", "...######", "...#.....", "...#.####", "...#.#...", "...#.#..."]);
        let it = drawn('╬', 9, 17).unwrap();
        let rows: Vec<String> = it.alpha.chunks(9).skip(5).take(5).map(|row| row.iter().map(|dot| if *dot != 0 { '#' } else { '.' }).collect()).collect();
        assert_eq!(rows, ["...#.#...", "####.####", ".........", "####.####", "...#.#..."]);
    }
}
