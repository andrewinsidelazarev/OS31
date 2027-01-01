//! Таблицы DOCX: чтение.
//!
//! ИЗ ЧЕГО СКЛАДЫВАЕТСЯ ВИД ЯЧЕЙКИ. Опять слоями. Сначала — стиль таблицы: у него есть общий вид и отдельные виды для первой
//! строки, последней строки, крайних столбцов, для полос через одну. Какие из них включены, записано у самой таблицы
//! (`tblLook`). Поверх — рамки и поля самой таблицы, и последними — свойства ячейки. Тот же стиль меняет и буквы в ячейках:
//! жирная первая строка — это он.
//!
//! СОСЕДИ. Линия между двумя ячейками одна, а записать её может каждая. Если одна назвала её сама, а у другой она досталась от
//! таблицы, права та, что назвала сама.
use super::*;
use crate::doc::Home;
use crate::table::{BOTTOM, Cell, Edge, Grid, LEFT, Line, RIGHT, Row, Stand, TOP};
use alloc::vec;

/// Кроме четырёх сторон бывают линии внутри: между рядами и между столбцами.
const ACROSS: usize = 4;
const BETWEEN: usize = 5;

/// Один слой вида: чего в нём нет, того он не меняет.
#[derive(Clone, Copy, Default)]
struct Dress {
    edges: [Option<Edge>; 6],
    pad: [Option<i32>; 4],
    fill: Option<u32>,
    stand: Option<Stand>,
}
impl Dress {
    fn add(&mut self, layer: &Dress) {
        for (to, from) in self.edges.iter_mut().zip(layer.edges) {
            *to = from.or(*to);
        }
        for (to, from) in self.pad.iter_mut().zip(layer.pad) {
            *to = from.or(*to);
        }
        (self.fill, self.stand) = (layer.fill.or(self.fill), layer.stand.or(self.stand));
    }
    /// Прочитать `tblPr`, `tcPr` или то и другое подряд.
    fn read(&mut self, text: &str) {
        let mut reader = Reader::new(text);
        while let Some(token) = reader.next() {
            let Token::Open { name, attrs, alone } = token else { continue };
            let inner = if alone { "" } else { reader.inner() };
            match local(name) {
                "tblBorders" | "tcBorders" => {
                    for token in Reader::new(inner) {
                        let Token::Open { name, attrs, .. } = token else { continue };
                        if let Some(side) = side(local(name)) {
                            self.edges[side] = Some(edge(attrs));
                        }
                    }
                }
                "tblCellMar" | "tcMar" => {
                    for token in Reader::new(inner) {
                        let Token::Open { name, attrs, .. } = token else { continue };
                        if let Some(side) = side(local(name)).filter(|side| *side < ACROSS) {
                            self.pad[side] = attrs.number("w").map(|wide| wide.clamp(0, 5000) as i32);
                        }
                    }
                }
                "shd" => self.fill = Some(shade(attrs)),
                "vAlign" => {
                    self.stand = Some(match attrs.raw("val") {
                        Some("center") => Stand::Middle,
                        Some("bottom") => Stand::Bottom,
                        _ => Stand::Top,
                    })
                }
                _ => {}
            }
        }
    }
}
fn side(name: &str) -> Option<usize> {
    Some(match name {
        "top" => TOP,
        "left" | "start" => LEFT,
        "bottom" => BOTTOM,
        "right" | "end" => RIGHT,
        "insideH" => ACROSS,
        "insideV" => BETWEEN,
        _ => return None,
    })
}
fn edge(attrs: Attrs) -> Edge {
    let line = match attrs.raw("val") {
        None | Some("nil" | "none") => return Edge::NONE,
        Some("double" | "triple") => Line::Double,
        Some("dotted") => Line::Dotted,
        Some("dashed" | "dashSmallGap" | "dotDash" | "dotDotDash" | "dashDotStroked") => Line::Dashed,
        // Двойные линии разной толщины: «тонкая — толстая».
        Some(kind) if kind.starts_with("thin") || kind.starts_with("thick") && kind != "thick" => Line::Double,
        _ => Line::Single,
    };
    Edge { line, wide: attrs.number("sz").unwrap_or(4).clamp(2, 96) as u8, color: color(attrs.raw("color")) }
}
/// Заливка: сплошная или узор, у которого есть доля второго цвета, — его показываем ровным цветом той же яркости.
pub(super) fn shade(attrs: Attrs) -> u32 {
    let (fill, over) = (color(attrs.raw("fill")), color(attrs.raw("color")));
    let part = match attrs.raw("val") {
        Some("solid") => 100,
        Some(kind) => kind.strip_prefix("pct").and_then(|part| part.parse::<u32>().ok()).unwrap_or(0).min(100),
        None => 0,
    };
    rich::blend(fill, over, part)
}

/// Виды стиля таблицы в том порядке, в каком они ложатся друг на друга.
const KINDS: [&str; 13] = ["wholeTable", "band1Vert", "band2Vert", "band1Horz", "band2Horz", "firstRow", "lastRow", "firstCol", "lastCol", "nwCell", "neCell", "swCell", "seCell"];
/// Свойства абзацев и букв, которые стиль таблицы даёт своей ячейке. Кладутся после умолчаний и до стиля самого абзаца.
#[derive(Clone, Default)]
pub(super) struct Under<'a> {
    pub shape: Vec<&'a str>,
    pub look: Vec<&'a str>,
}
struct Wear<'a> {
    dress: [Dress; KINDS.len()],
    under: Vec<Under<'a>>,
    /// Ширина полос: сколько рядов и столбцов в каждой.
    bands: (usize, usize),
    /// Что стиль говорит о самой таблице: её отступ.
    own: Vec<&'a str>,
}
/// Что из стиля включено: первая и последняя строка, первый и последний столбец, полосы строк и столбцов.
#[derive(Clone, Copy)]
struct Looks {
    first: bool,
    last: bool,
    left: bool,
    right: bool,
    rows: bool,
    columns: bool,
}
impl Looks {
    fn of(attrs: Option<Attrs>) -> Looks {
        let bits = attrs.and_then(|attrs| attrs.raw("val")).and_then(|text| u32::from_str_radix(text, 16).ok()).unwrap_or(0x04A0);
        let has = |name: &str, bit: u32| attrs.and_then(|attrs| attrs.raw(name)).map_or(bits & bit != 0, |value| value == "1" || value == "true" || value == "on");
        Looks {
            first: has("firstRow", 0x20),
            last: has("lastRow", 0x40),
            left: has("firstColumn", 0x80),
            right: has("lastColumn", 0x100),
            rows: !has("noHBand", 0x200),
            columns: !has("noVBand", 0x400),
        }
    }
}
/// Ячейка, пока таблица читается.
struct Raw<'a> {
    own: &'a str,
    inner: &'a str,
    column: usize,
    wide: usize,
    /// Объединена с теми, что ниже; продолжает ту, что выше.
    starts: bool,
    goes_on: bool,
}
struct RawRow<'a> {
    own: &'a str,
    /// Отступления от вида таблицы, записанные у ряда.
    apart: &'a str,
    skip: usize,
    cells: Vec<Raw<'a>>,
}
/// Содержимое всех пометок с этим именем — прямо здесь или в обёртках: их бывает несколько.
fn gather<'a>(text: &'a str, wanted: &str, out: &mut Vec<&'a str>, lost: &mut Lost, deep: u32) {
    let mut reader = Reader::new(text);
    while let Some(token) = reader.next() {
        let Token::Open { name, alone: false, .. } = token else { continue };
        let inner = reader.inner();
        match local(name) {
            name if name == wanted => out.push(inner),
            wrap @ ("sdt" | "sdtContent" | "customXml" | "ins" | "moveTo") if deep < 20 => {
                if matches!(wrap, "ins" | "moveTo") {
                    lost.add(Lost::CHANGES);
                }
                gather(inner, wanted, out, lost, deep + 1);
            }
            "del" | "moveFrom" => lost.add(Lost::CHANGES),
            _ => {}
        }
    }
}
/// Первая пометка с этим именем на верхнем уровне куска.
pub(super) fn find<'a>(text: &'a str, wanted: &str) -> Option<Attrs<'a>> {
    let mut reader = Reader::new(text);
    while let Some(token) = reader.next() {
        if let Token::Open { name, attrs, alone } = token {
            if local(name) == wanted {
                return Some(attrs);
            }
            if !alone {
                reader.inner();
            }
        }
    }
    None
}
/// Ширина: сколько твипов или какая доля от места.
fn wide(attrs: Option<Attrs>, room: u32) -> Option<u32> {
    let attrs = attrs?;
    let text = attrs.raw("w")?;
    let value = attrs.number("w").filter(|value| *value > 0)?;
    let twips = match attrs.raw("type") {
        _ if text.ends_with('%') => i64::from(room) * value.min(1000) / 100,
        Some("pct") => i64::from(room) * value.min(50_000) / 5000,
        Some("dxa") | None => value,
        _ => return None,
    };
    Some(twips.clamp(1, FAR) as u32)
}

impl<'a> Book<'a> {
    fn wear(&self, own: &'a str) -> Wear<'a> {
        let named = find(own, "tblStyle").and_then(|attrs| attrs.raw("val")).filter(|id| self.styles.iter().any(|style| style.id == *id)).unwrap_or(self.usual_table);
        let mut out = Wear { dress: Default::default(), under: vec![Under::default(); KINDS.len()], bands: (1, 1), own: Vec::new() };
        for at in self.chain(named) {
            let inner = self.styles[at].inner;
            let table = part(inner, "tblPr");
            for (name, to) in [("tblStyleRowBandSize", 0), ("tblStyleColBandSize", 1)] {
                if let Some(size) = find(table, name).and_then(|attrs| attrs.number("val")) {
                    *(if to == 0 { &mut out.bands.0 } else { &mut out.bands.1 }) = size.clamp(1, 100) as usize;
                }
            }
            out.own.push(table);
            let mut reader = Reader::new(inner);
            let mut layers = vec![(0, inner)];
            while let Some(token) = reader.next() {
                let Token::Open { name, attrs, alone: false } = token else { continue };
                let inner = reader.inner();
                if local(name) == "tblStylePr"
                    && let Some(kind) = attrs.raw("type").and_then(|kind| KINDS.iter().position(|one| *one == kind))
                {
                    layers.push((kind, inner));
                }
            }
            for (kind, inner) in layers {
                for name in ["tblPr", "tcPr"] {
                    out.dress[kind].read(part(inner, name));
                }
                let under = &mut out.under[kind];
                for (name, to) in [("pPr", &mut under.shape), ("rPr", &mut under.look)] {
                    let layer = part(inner, name);
                    if !layer.is_empty() {
                        to.push(layer);
                    }
                }
            }
        }
        out
    }
    /// Прочитать таблицу. `inner` — всё, что внутри `w:tbl`.
    pub(super) fn table(&mut self, inner: &'a str, deep: u32) {
        let own = part(inner, "tblPr");
        let wear = self.wear(own);
        let looks = Looks::of(find(own, "tblLook"));
        if ["tblpPr", "bidiVisual", "tblCellSpacing"].iter().any(|name| find(own, name).is_some()) {
            self.lost.add(Lost::TRIFLES);
        }
        let rows = self.rows(inner);
        let count = rows.iter().map(|row| row.skip + row.cells.iter().map(|cell| cell.wide).sum::<usize>()).max().unwrap_or(0);
        if count == 0 {
            return;
        }
        let mut usual = Dress::default();
        usual.read(own);
        let number = self.build.doc.grids.len();
        self.build.doc.grids.push(Grid::default());
        let mut grid = Grid { home: self.build.home(), columns: self.columns(inner, own, &rows, count), left: 0, align: None, rows: Vec::new() };
        // Кто назвал линию сам: 1 — ячейка, 0 — таблица или её стиль.
        let mut said: Vec<Vec<[bool; 4]>> = Vec::new();
        let last = rows.len() - 1;
        // Какие столбцы сейчас объединяются вниз. Продолжение, над которым объединения никто не начинал, — обычная ячейка.
        let mut open = vec![false; count];
        for (row, raw) in rows.iter().enumerate() {
            let mut apart = usual;
            apart.read(raw.apart);
            let mut new = Row { skip: raw.skip as u16, ..Row::default() };
            if let Some(attrs) = find(raw.own, "trHeight") {
                let high = attrs.number("val").unwrap_or(0).clamp(0, FAR) as i32;
                new.high = if attrs.raw("hRule") == Some("exact") { -high } else { high };
            }
            new.head = find(raw.own, "tblHeader").is_some_and(on);
            new.whole = find(raw.own, "cantSplit").is_some_and(on);
            let mut told = Vec::new();
            for cell in &raw.cells {
                let ends = (cell.column, cell.column + cell.wide - 1);
                let kinds = kinds(looks, wear.bands, (row, last), ends, count - 1);
                // Рамки таблицы стоят по её краю, рамки «первой строки» — по краю первой строки, и так у каждого вида.
                let mut dress = Dress::default();
                let mut under = Under::default();
                for (kind, rows, columns) in &kinds {
                    let mut layer = wear.dress[*kind];
                    if *kind == 0 {
                        layer.add(&apart);
                    }
                    dress.add(&placed(&layer, (row, *rows), (ends, *columns)));
                    under.shape.extend(&wear.under[*kind].shape);
                    under.look.extend(&wear.under[*kind].look);
                }
                // Рамки, заливку и поля самой таблицы стиль первой строки перекрывает, а рамки, названные у таблицы прямо, — нет:
                // Word кладёт их поверх стиля.
                dress.add(&Dress { fill: None, ..placed(&apart, (row, (0, last)), (ends, (0, count - 1))) });
                let mut mine = Dress::default();
                mine.read(cell.own);
                dress.add(&Dress { edges: [mine.edges[0], mine.edges[1], mine.edges[2], mine.edges[3], None, None], ..mine });
                told.push([0, 1, 2, 3].map(|side| mine.edges[side].is_some()));
                if ["textDirection", "tcFitText"].iter().any(|name| find(cell.own, name).is_some()) {
                    self.lost.add(Lost::TRIFLES);
                }
                let above = grid.rows.last().map(|_| row - 1).filter(|_| cell.goes_on && open[cell.column]).and_then(|above| Some((above, grid.covers(above, cell.column)?)));
                let goes_on = above.is_some_and(|(above, at)| grid.column(above, at) == cell.column && usize::from(grid.rows[above].cells[at].wide) == cell.wide);
                open[cell.column..cell.column + cell.wide].fill(cell.starts || goes_on);
                let pad = dress.pad.map(|pad| pad.unwrap_or(0));
                let home = if goes_on { 0 } else { self.build.place(Home::Cell(number as u32)) };
                if home != 0 {
                    let room = grid.span(cell.column, cell.wide).saturating_sub((pad[LEFT] + pad[RIGHT]) as u32).max(300);
                    self.inside(home, room, under, cell.inner, deep);
                }
                let edges = [0, 1, 2, 3].map(|side| dress.edges[side].unwrap_or(Edge::NONE));
                new.cells.push(Cell { home, wide: cell.wide as u16, fill: dress.fill.unwrap_or(AUTO), edges, pad, stand: dress.stand.unwrap_or_default() });
            }
            grid.rows.push(new);
            said.push(told);
        }
        agree(&mut grid, &said);
        self.stand_table(&mut grid, own, &wear);
        grid.tidy();
        self.build.doc.grids[number] = grid;
    }
    /// Текст ячейки.
    fn inside(&mut self, home: u32, room: u32, under: Under<'a>, inner: &'a str, deep: u32) {
        let back = self.build.turn(home);
        let (room, under) = (core::mem::replace(&mut self.room, room), core::mem::replace(&mut self.under, under));
        self.before = (String::new(), false);
        self.blocks(&mut Reader::new(inner), deep + 1);
        self.build.seal();
        self.build.turn(back);
        (self.room, self.under, self.before, self.torn) = (room, under, (String::new(), false), false);
    }
    fn rows(&mut self, inner: &'a str) -> Vec<RawRow<'a>> {
        let (mut rows, mut out) = (Vec::new(), Vec::new());
        gather(inner, "tr", &mut rows, &mut self.lost, 0);
        for row in rows {
            let own = part(row, "trPr");
            if find(own, "del").is_some() || find(own, "ins").is_some() {
                self.lost.add(Lost::CHANGES);
            }
            if find(own, "del").is_some() {
                continue;
            }
            let skip = find(own, "gridBefore").and_then(|attrs| attrs.number("val")).unwrap_or(0).clamp(0, 63) as usize;
            let mut it = RawRow { own, apart: part(row, "tblPrEx"), skip, cells: Vec::new() };
            let (mut cells, mut column) = (Vec::new(), skip);
            gather(row, "tc", &mut cells, &mut self.lost, 0);
            for inner in cells {
                let own = part(inner, "tcPr");
                let wide = find(own, "gridSpan").and_then(|attrs| attrs.number("val")).unwrap_or(1).clamp(1, 63) as usize;
                if column + wide > 256 {
                    self.lost.add(Lost::TABLES); // столько столбцов не бывает и у самого Word
                    break;
                }
                // Старый способ объединить вширь: лишние ячейки стоят на месте, но помечены продолжением.
                if find(own, "hMerge").is_some_and(|attrs| attrs.raw("val") != Some("restart"))
                    && let Some(before) = it.cells.last_mut()
                {
                    before.wide += wide;
                } else {
                    let down = find(own, "vMerge").map(|attrs| attrs.raw("val") == Some("restart"));
                    it.cells.push(Raw { own, inner, column, wide, starts: down == Some(true), goes_on: down == Some(false) });
                }
                column += wide;
            }
            if !it.cells.is_empty() {
                out.push(it);
            }
        }
        out
    }
    /// Ширины столбцов. Обычно верна сетка таблицы: её пишет сам Word. Но программы, которые собирают DOCX без раскладки, кладут туда
    /// одинаковые числа, а настоящую ширину называют у ячеек.
    fn columns(&self, inner: &str, own: &str, rows: &[RawRow], count: usize) -> Vec<u32> {
        let grid: Vec<u32> = Reader::new(part(inner, "tblGrid"))
            .filter_map(|token| match token {
                Token::Open { name, attrs, .. } if local(name) == "gridCol" => Some(attrs.number("w").unwrap_or(0).clamp(0, FAR) as u32),
                _ => None,
            })
            .take(count)
            .collect();
        let mut cells = vec![0; count];
        for cell in rows.iter().flat_map(|row| &row.cells).filter(|cell| cell.wide == 1) {
            if cells[cell.column] == 0 {
                cells[cell.column] = wide(find(cell.own, "tcW"), self.room).unwrap_or(0);
            }
        }
        let whole = grid.len() == count && !grid.contains(&0);
        let even = whole && count > 1 && grid.iter().all(|one| one.abs_diff(grid[0]) < 20);
        let mut out = if whole && !(even && !cells.contains(&0) && cells.iter().any(|one| one.abs_diff(cells[0]) >= 20)) {
            grid
        } else {
            // Чего не знаем, делим поровну из того, что осталось.
            let mut out: Vec<u32> = (0..count).map(|at| if cells[at] > 0 { cells[at] } else { grid.get(at).copied().unwrap_or(0) }).collect();
            let blank = out.iter().filter(|one| **one == 0).count() as u32;
            let left = self.room.saturating_sub(out.iter().sum());
            out.iter_mut().filter(|one| **one == 0).for_each(|one| *one = (left / blank.max(1)).max(300));
            out
        };
        // Названа ширина всей таблицы — столбцы делят её в тех же долях.
        let sum: u32 = out.iter().sum::<u32>().max(1);
        if let Some(target) = wide(find(own, "tblW"), self.room).filter(|target| target.abs_diff(sum) > sum / 50) {
            out.iter_mut().for_each(|one| *one = (u64::from(*one) * u64::from(target) / u64::from(sum)) as u32);
        }
        out
    }
    /// Где таблица стоит в колонке текста.
    fn stand_table(&self, grid: &mut Grid, own: &'a str, wear: &Wear) {
        let layers = || wear.own.iter().copied().chain([own]);
        grid.align = layers().filter_map(|layer| find(layer, "jc")).next_back().and_then(|attrs| match attrs.raw("val") {
            Some("center") => Some(Align::Center),
            Some("right" | "end") => Some(Align::Right),
            _ => None,
        });
        let shift = layers().filter_map(|layer| find(layer, "tblInd")).next_back().filter(|attrs| !matches!(attrs.raw("type"), Some("pct" | "auto" | "nil")));
        grid.left = shift.and_then(|attrs| attrs.number("w")).unwrap_or(0).clamp(-FAR, FAR) as i32;
        // До Word 2013 с краем текста совпадали буквы первой ячейки, а не её рамка.
        if self.modern {
            return;
        }
        grid.left -= grid.rows.first().and_then(|row| row.cells.first()).map_or(0, |cell| cell.pad[LEFT]);
    }
}

/// Какие виды стиля достались ячейке, и край каждого: ряды и столбцы, на которых он лежит.
type Region = (usize, usize);
fn kinds(looks: Looks, bands: (usize, usize), (row, last): (usize, usize), (left, right): (usize, usize), most: usize) -> Vec<(usize, Region, Region)> {
    let (rows, columns) = ((0, last), (0, most));
    let mut out = vec![(0, rows, columns)];
    let (top, low) = (looks.first && row == 0, looks.last && row == last && last > 0);
    let (near, far) = (looks.left && left == 0, looks.right && right == most && most > 0);
    // Полосы считаются с первого ряда после заголовка.
    let band = |at: usize, from: usize, size: usize, end: usize| {
        let number = (at - from) / size;
        (number % 2, (from + number * size, (from + (number + 1) * size - 1).min(end)))
    };
    if looks.columns && !near && !far {
        let (odd, place) = band(left, usize::from(looks.left).min(left), bands.1, most - usize::from(looks.right).min(most));
        out.push((1 + odd, rows, place));
    }
    if looks.rows && !top && !low {
        let (odd, place) = band(row, usize::from(looks.first).min(row), bands.0, last - usize::from(looks.last).min(last));
        out.push((3 + odd, place, columns));
    }
    for (kind, yes, rows, columns) in [
        (5, top, (0, 0), columns),
        (6, low, (last, last), columns),
        (7, near, rows, (0, right)),
        (8, far, rows, (left, most)),
        (9, top && near, (0, 0), (0, right)),
        (10, top && far, (0, 0), (left, most)),
        (11, low && near, (last, last), (0, right)),
        (12, low && far, (last, last), (left, most)),
    ] {
        if yes {
            out.push((kind, rows, columns));
        }
    }
    out
}
/// Рамки области → стороны ячейки в ней: у края — крайние, внутри — внутренние.
fn placed(layer: &Dress, (row, rows): (usize, Region), ((left, right), columns): (Region, Region)) -> Dress {
    let pick = |at_edge: bool, side: usize, inner: usize| if at_edge { layer.edges[side] } else { layer.edges[inner] };
    let edges = [pick(row == rows.0, TOP, ACROSS), pick(left == columns.0, LEFT, BETWEEN), pick(row == rows.1, BOTTOM, ACROSS), pick(right == columns.1, RIGHT, BETWEEN), None, None];
    Dress { edges, ..*layer }
}
/// Договорить соседей об общей линии.
fn agree(grid: &mut Grid, said: &[Vec<[bool; 4]>]) {
    for row in 0..grid.rows.len() {
        for cell in 0..grid.rows[row].cells.len() {
            let (column, end) = (grid.column(row, cell), grid.column(row, cell) + usize::from(grid.rows[row].cells[cell].wide));
            let right = Some((row, cell + 1)).filter(|(_, next)| *next < grid.rows[row].cells.len());
            let below = grid.covers(row + 1, column).filter(|at| grid.column(row + 1, *at) == column && column + usize::from(grid.rows[row + 1].cells[*at].wide) == end).map(|at| (row + 1, at));
            for (other, mine, theirs) in [(right, RIGHT, LEFT), (below, BOTTOM, TOP)] {
                let Some((to, at)) = other else { continue };
                match (said[row][cell][mine], said[to][at][theirs]) {
                    (true, false) => grid.rows[to].cells[at].edges[theirs] = grid.rows[row].cells[cell].edges[mine],
                    (false, true) => grid.rows[row].cells[cell].edges[mine] = grid.rows[to].cells[at].edges[theirs],
                    _ => {}
                }
            }
        }
    }
}
