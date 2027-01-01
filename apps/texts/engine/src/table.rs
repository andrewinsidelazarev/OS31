//! Таблицы: из чего состоят и как их меняют.
//!
//! КАК ХРАНИТСЯ. Таблица — это описание (`Grid`): ширины столбцов и ряды, в ряду — ячейки. Текста в описании нет: у ячейки
//! записан номер её МЕСТА, и все абзацы с этим номером — её текст. Лежат они в общем массиве документа подряд, ряд за рядом,
//! ячейка за ячейкой, поэтому печатать, выделять и отменять в таблице — то же самое, что в обычном тексте.
//!
//! ОБЪЕДИНЁННЫЕ ЯЧЕЙКИ. Вширь: ячейка просто занимает несколько столбцов (`wide`). Вниз: текст живёт в верхней, а под ней в
//! каждом ряду стоит ПРОДОЛЖЕНИЕ — ячейка с местом 0, своих абзацев у неё нет. Так же устроены таблицы и в DOCX, и в RTF.
//!
//! ТАБЛИЦА В ЯЧЕЙКЕ. У описания записано место, в котором стоит вся таблица: 0 — в тексте, иначе — номер места ячейки или
//! надписи.
use crate::doc::{AUTO, Align, Doc, Home, Op, Para, ParaStyle, Pos};
use alloc::{vec, vec::Vec};

/// Стороны ячейки: в таком порядке лежат её рамки и поля.
pub const TOP: usize = 0;
pub const LEFT: usize = 1;
pub const BOTTOM: usize = 2;
pub const RIGHT: usize = 3;

/// Заливка шапки таблицы, как её нарисовал дизайнер: на тёмном листе у этого цвета своя пара.
pub const HEAD_FILL: u32 = 0xEE_F2F7;

/// Чем нарисована линия.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Line {
    #[default]
    None,
    Single,
    Double,
    Dotted,
    Dashed,
}
/// Линия рамки.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Edge {
    pub line: Line,
    /// Толщина в восьмых долях пункта — так она записана в DOCX.
    pub wide: u8,
    pub color: u32,
}
impl Edge {
    pub const NONE: Edge = Edge { line: Line::None, wide: 0, color: AUTO };
    /// Обычная тонкая линия, полпункта.
    pub const THIN: Edge = Edge { line: Line::Single, wide: 4, color: AUTO };
    pub fn seen(&self) -> bool {
        self.line != Line::None
    }
}
impl Default for Edge {
    fn default() -> Edge {
        Edge::NONE
    }
}
/// Где в высокой ячейке стоит текст.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Stand {
    #[default]
    Top,
    Middle,
    Bottom,
}
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Cell {
    /// Место её абзацев; 0 — это продолжение ячейки, которая стоит выше.
    pub home: u32,
    /// Сколько столбцов она занимает.
    pub wide: u16,
    /// Заливка или `AUTO` — без неё.
    pub fill: u32,
    pub edges: [Edge; 4],
    /// Поля внутри, твипы.
    pub pad: [i32; 4],
    pub stand: Stand,
}
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Row {
    /// Высота: 0 — по тексту; больше нуля — не меньше стольких твипов; меньше — ровно столько.
    pub high: i32,
    /// Заголовок таблицы: повторяется на каждой странице.
    pub head: bool,
    /// Не разрывать между страницами.
    pub whole: bool,
    /// Сколько столбцов слева пропущено.
    pub skip: u16,
    pub cells: Vec<Cell>,
}
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Grid {
    /// Место, в котором стоит таблица.
    pub home: u32,
    /// Ширины столбцов, твипы.
    pub columns: Vec<u32>,
    /// На сколько левый край сдвинут от края колонки текста и к какой стороне колонки таблица прижата.
    pub left: i32,
    pub align: Option<Align>,
    pub rows: Vec<Row>,
}
impl Grid {
    /// Ряд и номер в нём у ячейки с этим местом.
    pub fn find(&self, home: u32) -> Option<(usize, usize)> {
        if home == 0 {
            return None;
        }
        self.rows.iter().enumerate().find_map(|(row, one)| Some((row, one.cells.iter().position(|cell| cell.home == home)?)))
    }
    /// С какого столбца начинается ячейка.
    pub fn column(&self, row: usize, cell: usize) -> usize {
        let row = &self.rows[row];
        usize::from(row.skip) + row.cells[..cell].iter().map(|cell| usize::from(cell.wide)).sum::<usize>()
    }
    /// Какая ячейка ряда накрывает этот столбец.
    pub fn covers(&self, row: usize, column: usize) -> Option<usize> {
        let mut at = usize::from(self.rows.get(row)?.skip);
        if column < at {
            return None;
        }
        self.rows[row].cells.iter().position(|cell| {
            at += usize::from(cell.wide);
            column < at
        })
    }
    /// Где лежит текст ячейки: у продолжения — в одном из рядов выше.
    pub fn owner(&self, mut row: usize, mut cell: usize) -> (usize, usize) {
        while self.rows[row].cells[cell].home == 0 && row > 0 {
            let Some(above) = self.covers(row - 1, self.column(row, cell)) else { break };
            (row, cell) = (row - 1, above);
        }
        (row, cell)
    }
    /// Продолжение, которому нечего продолжать: над ним нет ячейки ровно такой же ширины.
    pub fn orphan(&self, row: usize, cell: usize) -> bool {
        let column = self.column(row, cell);
        self.rows[row].cells[cell].home == 0
            && row.checked_sub(1).and_then(|above| Some((above, self.covers(above, column)?))).is_none_or(|(above, at)| self.column(above, at) != column || self.rows[above].cells[at].wide != self.rows[row].cells[cell].wide)
    }
    /// Сколько рядов занимает ячейка.
    pub fn tall(&self, row: usize, cell: usize) -> usize {
        let column = self.column(row, cell);
        1 + (row + 1..self.rows.len()).take_while(|below| self.covers(*below, column).is_some_and(|at| self.rows[*below].cells[at].home == 0 && self.column(*below, at) == column)).count()
    }
    /// Ширина столбцов с `from`, `count` штук.
    pub fn span(&self, from: usize, count: usize) -> u32 {
        self.columns.iter().skip(from).take(count).sum()
    }
    pub fn width(&self) -> u32 {
        self.columns.iter().sum()
    }
    /// Места всех ячеек по порядку текста, без продолжений.
    pub fn homes(&self) -> impl Iterator<Item = u32> {
        self.rows.iter().flat_map(|row| &row.cells).map(|cell| cell.home).filter(|home| *home != 0)
    }
    /// Привести в порядок: ширины столбцов есть у всех, а ни одна ячейка не выходит за последний.
    pub fn tidy(&mut self) {
        let most = self.rows.iter().map(|row| usize::from(row.skip) + row.cells.iter().map(|cell| usize::from(cell.wide)).sum::<usize>()).max().unwrap_or(0);
        let usual = self.columns.last().copied().filter(|wide| *wide > 0).unwrap_or(1440);
        self.columns.resize(most.max(1), usual);
        self.columns.iter_mut().for_each(|wide| *wide = (*wide).clamp(30, 31_680));
    }
}

/// Что сделать со столбцом или рядом.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Beside {
    Before,
    After,
}

impl Doc {
    /// Первый и последний абзацы таблицы.
    pub fn grid_paras(&self, grid: usize) -> Option<(usize, usize)> {
        let homes: Vec<u32> = self.grids.get(grid)?.homes().collect();
        Some((self.paras_of(*homes.first()?)?.0, self.paras_of(*homes.last()?)?.1))
    }
    /// Перед каким абзацем должен лежать текст ячейки: порядок абзацев — порядок ячеек.
    fn place_for(&self, grid: usize, row: usize, cell: usize) -> usize {
        let rows = &self.grids[grid].rows;
        let after = rows[row].cells[cell + 1..].iter().chain(rows[row + 1..].iter().flat_map(|row| &row.cells));
        if let Some((first, _)) = after.filter(|cell| cell.home != 0).find_map(|cell| self.paras_of(cell.home)) {
            return first;
        }
        let before = rows[..row].iter().flat_map(|row| &row.cells).chain(&rows[row].cells[..cell]);
        before.rev().filter(|cell| cell.home != 0).find_map(|cell| self.paras_of(cell.home)).map_or(self.body() - 1, |(_, last)| last + 1)
    }
    /// Дать места ячейкам, у которых их нет, а сверху продолжать нечего, — и по пустому абзацу каждой.
    fn settle(&mut self, ops: &mut Vec<Op>, number: usize, like: usize) {
        let mut grid = self.grids[number].clone();
        let mut fresh = Vec::new();
        for row in 0..grid.rows.len() {
            for cell in 0..grid.rows[row].cells.len() {
                if grid.orphan(row, cell) {
                    grid.rows[row].cells[cell].home = self.add_home(Home::Cell(number as u32));
                    fresh.push((row, cell));
                }
            }
        }
        if fresh.is_empty() {
            return;
        }
        let homes: Vec<u32> = fresh.iter().map(|(row, cell)| grid.rows[*row].cells[*cell].home).collect();
        ops.push(self.swap_grid(number, grid));
        for ((row, cell), home) in fresh.into_iter().zip(homes).rev() {
            let at = self.place_for(number, row, cell);
            let like = like.min(self.paras.len() - 1);
            let blank = self.blank(like, home);
            ops.push(self.swap_paras(at, 0, vec![blank]));
        }
    }
    /// Вставить таблицу перед абзацем курсора; посреди абзаца — разделив его. `width` — ширина колонки текста. Ответ — первая ячейка.
    pub fn add_table(&mut self, at: Pos, rows: usize, columns: usize, width: u32) -> Pos {
        let (rows, columns) = (rows.clamp(1, 200), columns.clamp(1, 60));
        let mut ops = Vec::new();
        let style = self.style_at(at);
        let mut para = at.para;
        if at.at > 0 {
            let mark = (self.paras[at.para].mark, self.paras[at.para].shape);
            let part = |_| crate::doc::Part { text: Default::default(), runs: Vec::new(), mark: mark.0, shape: mark.1, home: 0 };
            para = self.put(&mut ops, at, crate::doc::Piece { parts: (0..2).map(part).collect(), grids: Vec::new() }).para;
        }
        let number = self.grids.len();
        let (home, plain) = (self.paras[para].home, self.shapes.id(ParaStyle::PLAIN));
        let cell = |home| Cell { home, wide: 1, fill: AUTO, edges: [Edge::THIN; 4], pad: [150; 4], stand: Stand::Top };
        let mut grid = Grid { home, columns: vec![width / columns as u32; columns], left: 0, align: None, rows: Vec::new() };
        // Что не поделилось поровну, достаётся последнему столбцу: край таблицы встаёт ровно по краю текста.
        grid.columns[columns - 1] += width - width / columns as u32 * columns as u32;
        for _ in 0..rows {
            let cells = (0..columns).map(|_| cell(self.add_home(Home::Cell(number as u32)))).collect();
            grid.rows.push(Row { cells, ..Row::default() });
        }
        let link = self.chars.get(style);
        let mark = self.chars.id(crate::doc::CharStyle { link: 0, talk: 0, ..link });
        let blank = |home| Para { mark, shape: plain, ..self.blank(para, home) };
        let fresh: Vec<Para> = grid.homes().map(blank).collect();
        self.grids.push(Grid::default());
        ops.push(self.swap_grid(number, grid));
        ops.push(self.swap_paras(para, 0, fresh));
        let to = Pos { para, at: 0 };
        self.done(ops, at, to);
        to
    }
    /// Документ (или надпись) начинается прямо с таблицы, и встать перед ней негде: Enter в самом начале её первой ячейки
    /// ставит перед таблицей пустой абзац.
    pub fn open_above(&mut self, at: Pos) -> Option<Pos> {
        let home = self.paras[at.para].home;
        let root = self.root(home);
        let first = self.lift(home, root)?;
        if at.at > 0 || self.paras_of(root)?.0 != at.para || self.paras_of(first)?.0 != at.para {
            return None;
        }
        let blank = Para { shape: self.shapes.id(ParaStyle::PLAIN), ..self.blank(at.para, root) };
        let op = self.swap_paras(at.para, 0, vec![blank]);
        self.done(vec![op], at, at);
        Some(at)
    }
    /// Соседняя ячейка: следующая по чтению или предыдущая. Ответ — где в ней начинается и кончается текст.
    pub fn next_cell(&self, at: Pos, forward: bool) -> Option<(Pos, Pos)> {
        let home = self.paras[at.para].home;
        let (number, ..) = self.seat(home)?;
        let homes: Vec<u32> = self.grids[number].homes().filter(|home| *home != 0).collect();
        let now = homes.iter().position(|one| *one == home)?;
        let next = homes.get(if forward { now + 1 } else { now.checked_sub(1)? })?;
        let (first, last) = self.paras_of(*next)?;
        Some((Pos { para: first, at: 0 }, Pos { para: last, at: self.text(last).len() }))
    }
    /// Прибавить ряд над этим или под ним. Ответ — курсор в новом ряду, в том же столбце.
    pub fn add_row(&mut self, at: Pos, side: Beside) -> Option<Pos> {
        let (number, row, cell) = self.seat(self.paras[at.para].home)?;
        let mut grid = self.grids[number].clone();
        let column = grid.column(row, cell);
        // Под объединённой вниз ячейкой новый ряд встаёт после всей неё.
        let to = if side == Beside::After { row + grid.tall(row, cell) } else { row };
        let like = if side == Beside::After { to - 1 } else { row };
        let mut new = grid.rows[like].clone();
        (new.head, new.high) = (new.head && side == Beside::Before && row > 0, new.high.max(0));
        for (at, cell) in new.cells.iter_mut().enumerate() {
            // Ряд встал внутрь объединённой ячейки — она его и накроет: новая ячейка станет ещё одним продолжением.
            let column = grid.column(like, at);
            let inside = grid.rows.get(to).is_some() && grid.covers(to, column).is_some_and(|at| grid.rows[to].cells[at].home == 0 && grid.column(to, at) == column);
            cell.home = if inside { 0 } else { self.add_home(Home::Cell(number as u32)) };
        }
        let mut ops = Vec::new();
        let homes: Vec<(usize, u32)> = new.cells.iter().enumerate().filter(|(_, cell)| cell.home != 0).map(|(at, cell)| (at, cell.home)).collect();
        let source = at.para;
        grid.rows.insert(to, new);
        ops.push(self.swap_grid(number, grid));
        let first = self.place_for(number, to, self.grids[number].rows[to].cells.len() - 1);
        let fresh: Vec<Para> = homes.iter().map(|(_, home)| self.blank(source, *home)).collect();
        ops.push(self.swap_paras(first, 0, fresh));
        let grid = &self.grids[number];
        let under = grid.covers(to, column).map_or(0, |at| grid.rows[to].cells[at].home);
        let home = homes.iter().map(|(_, home)| *home).find(|home| *home == under).or(homes.first().map(|(_, home)| *home))?;
        let cursor = Pos { para: self.paras_of(home)?.0, at: 0 };
        self.done(ops, at, cursor);
        Some(cursor)
    }
    /// Прибавить столбец слева от этой ячейки или справа. Вся таблица остаётся прежней ширины. Ответ — курсор в новом столбце.
    pub fn add_column(&mut self, at: Pos, side: Beside) -> Option<Pos> {
        let (number, row, cell) = self.seat(self.paras[at.para].home)?;
        let mut grid = self.grids[number].clone();
        let from = grid.column(row, cell);
        let wide = usize::from(grid.rows[row].cells[cell].wide);
        let to = if side == Beside::After { from + wide } else { from };
        let whole = grid.width();
        let share = grid.span(from, wide) / wide.max(1) as u32;
        grid.columns.insert(to.min(grid.columns.len()), share);
        let sum = grid.width().max(1);
        grid.columns.iter_mut().for_each(|one| *one = (u64::from(*one) * u64::from(whole) / u64::from(sum)).max(30) as u32);
        let mut fresh = Vec::new();
        for number_of in 0..grid.rows.len() {
            let (skip, count) = (usize::from(grid.rows[number_of].skip), grid.rows[number_of].cells.len());
            if to < skip {
                grid.rows[number_of].skip += 1;
                continue;
            }
            // Граница прошла посередине широкой ячейки — она просто станет шире.
            let mut left = skip;
            let mut place = count;
            let mut inside = None;
            for (at, one) in grid.rows[number_of].cells.iter().enumerate() {
                let right = left + usize::from(one.wide);
                if to == left {
                    place = at;
                    break;
                }
                if to < right {
                    inside = Some(at);
                    break;
                }
                left = right;
            }
            if let Some(at) = inside {
                grid.rows[number_of].cells[at].wide += 1;
                continue;
            }
            // Вид и продолжение вниз — как у соседки, рядом с которой встаём.
            let Some(like) = (if side == Beside::After { place.checked_sub(1) } else { Some(place.min(count.saturating_sub(1))) }) else { continue };
            let Some(near) = grid.rows[number_of].cells.get(like).cloned() else { continue };
            let home = if near.home == 0 { 0 } else { self.add_home(Home::Cell(number as u32)) };
            grid.rows[number_of].cells.insert(place, Cell { home, wide: 1, ..near });
            if home != 0 {
                fresh.push((number_of, place, home));
            }
        }
        let mut ops = vec![self.swap_grid(number, grid)];
        let home = fresh.iter().rev().find(|(one, ..)| *one <= row).or(fresh.first()).map(|(.., home)| *home);
        let source = at.para;
        let like = self.blank(source, 0);
        for (row, cell, home) in fresh.into_iter().rev() {
            let to = self.place_for(number, row, cell);
            ops.push(self.swap_paras(to, 0, vec![Para { home, ..like.clone() }]));
        }
        let cursor = Pos { para: home.and_then(|home| self.paras_of(home)).map_or(at.para, |(first, _)| first), at: 0 };
        self.done(ops, at, cursor);
        Some(cursor)
    }
    /// Забрать абзацы ячейки: они лягут в другое место.
    fn lift_paras(&mut self, ops: &mut Vec<Op>, home: u32) -> Vec<Para> {
        let Some((first, last)) = self.paras_of(home) else { return Vec::new() };
        let taken = self.paras[first..=last].to_vec();
        ops.push(self.swap_paras(first, last + 1 - first, Vec::new()));
        taken
    }
    /// Убрать ряды с `first` по `last` среди действий шага. Объединённая ячейка, которая тянулась ниже, остаётся со своим текстом.
    pub(crate) fn cut_rows(&mut self, ops: &mut Vec<Op>, number: usize, first: usize, last: usize) {
        let mut grid = self.grids[number].clone();
        let like = self.grid_paras(number).map_or(0, |(first, _)| first);
        if first == 0 && last + 1 >= grid.rows.len() {
            if let Some((from, to)) = self.grid_paras(number) {
                ops.push(self.swap_paras(from, to + 1 - from, Vec::new()));
            }
            return;
        }
        // Тексты, которые переживут свой ряд: у этих ячеек есть продолжение ниже.
        let mut saved = Vec::new();
        for row in first..=last {
            for cell in 0..grid.rows[row].cells.len() {
                let home = grid.rows[row].cells[cell].home;
                if home != 0 && row + grid.tall(row, cell) > last + 1 {
                    let below = grid.covers(last + 1, grid.column(row, cell)).unwrap_or(0);
                    saved.push((below, home, self.lift_paras(ops, home)));
                }
            }
        }
        for (below, home, _) in &saved {
            grid.rows[last + 1].cells[*below].home = *home;
            for cell in grid.rows[first..=last].iter_mut().flat_map(|row| &mut row.cells).filter(|cell| cell.home == *home) {
                cell.home = 0;
            }
        }
        let gone: Vec<u32> = grid.rows[first..=last].iter().flat_map(|row| &row.cells).map(|cell| cell.home).filter(|home| *home != 0).collect();
        for home in gone.into_iter().rev() {
            self.lift_paras(ops, home);
        }
        grid.rows.drain(first..=last);
        ops.push(self.swap_grid(number, grid));
        for (below, _, paras) in saved.into_iter().rev() {
            let to = self.place_for(number, first, below);
            ops.push(self.swap_paras(to, 0, paras));
        }
        self.settle(ops, number, like);
    }
    /// Удалить ряды выделенного или тот, где курсор. Ответ — куда поставить курсор.
    pub fn drop_rows(&mut self, from: Pos, to: Pos) -> Option<Pos> {
        let (number, rows, _) = self.area(from, to)?;
        let first = self.grid_paras(number)?.0;
        let mut ops = Vec::new();
        self.cut_rows(&mut ops, number, rows.0, rows.1);
        // Курсор — в ряд, который встал на место удалённых, а если его нет — в последний оставшийся; таблицы нет — за ней.
        let grid = &self.grids[number];
        let left = grid.rows.len().min(rows.0 + 1);
        let next = grid.rows[..left].iter().rev().flat_map(|row| row.cells.first()).map(|cell| cell.home).find(|home| *home != 0);
        let para = next.and_then(|home| self.paras_of(home)).map_or(first, |(first, _)| first).min(self.paras.len() - 1);
        let cursor = Pos { para, at: 0 };
        self.done(ops, from, cursor);
        Some(cursor)
    }
    /// Удалить столбцы выделенного или тот, где курсор.
    pub fn drop_columns(&mut self, from: Pos, to: Pos) -> Option<Pos> {
        let (number, rows, columns) = self.area(from, to)?;
        let mut grid = self.grids[number].clone();
        if columns.0 == 0 && columns.1 + 1 >= grid.columns.len() {
            return self.drop_table(from);
        }
        let start = self.grid_paras(number)?.0;
        let mut ops = Vec::new();
        let mut gone = Vec::new();
        for row in &mut grid.rows {
            let mut left = usize::from(row.skip);
            row.skip -= (columns.0..=columns.1).filter(|column| *column < left).count() as u16;
            for cell in &mut row.cells {
                let right = left + usize::from(cell.wide);
                cell.wide -= (columns.0..=columns.1).filter(|column| (left..right).contains(column)).count() as u16;
                if cell.wide == 0 && cell.home != 0 {
                    gone.push(cell.home);
                }
                left = right;
            }
            row.cells.retain(|cell| cell.wide > 0);
        }
        grid.columns.drain(columns.0..=columns.1);
        for home in gone.into_iter().rev() {
            self.lift_paras(&mut ops, home);
        }
        // От ряда могло ничего не остаться: он весь состоял из этих столбцов.
        grid.rows.retain(|row| !row.cells.is_empty());
        ops.push(self.swap_grid(number, grid));
        self.settle(&mut ops, number, start.min(self.paras.len() - 1));
        let grid = &self.grids[number];
        let row = rows.0.min(grid.rows.len().saturating_sub(1));
        let place = grid.covers(row, columns.0).or(columns.0.checked_sub(1).and_then(|column| grid.covers(row, column))).unwrap_or(0);
        let (row, cell) = grid.owner(row, place);
        let cursor = Pos { para: self.paras_of(grid.rows[row].cells[cell].home).map_or(start, |(first, _)| first), at: 0 };
        self.done(ops, from, cursor);
        Some(cursor)
    }
    /// Удалить таблицу целиком. Курсор встаёт туда, где она была.
    pub fn drop_table(&mut self, at: Pos) -> Option<Pos> {
        let (number, ..) = self.seat(self.paras[at.para].home)?;
        let (first, last) = self.grid_paras(number)?;
        let op = self.swap_paras(first, last + 1 - first, Vec::new());
        let cursor = Pos { para: first, at: 0 };
        self.done(vec![op], at, cursor);
        Some(cursor)
    }
    /// Ряды и столбцы выделенного; не выделено ничего — ячейки, где курсор.
    pub fn area(&self, from: Pos, to: Pos) -> Option<(usize, (usize, usize), (usize, usize))> {
        if let crate::doc::Chosen::Cells { grid, rows, columns, .. } = self.chosen(from, to) {
            return Some((grid, rows, columns));
        }
        let (number, row, cell) = self.seat(self.paras[from.para].home)?;
        let grid = &self.grids[number];
        let column = grid.column(row, cell);
        Some((number, (row, row + grid.tall(row, cell) - 1), (column, column + usize::from(grid.rows[row].cells[cell].wide) - 1)))
    }
    /// Объединить выделенные ячейки: их тексты идут друг за другом. `None` — объединять нечего.
    pub fn merge_cells(&mut self, from: Pos, to: Pos) -> Option<Pos> {
        let crate::doc::Chosen::Cells { grid: number, cells, rows, columns } = self.chosen(from, to) else { return None };
        let mut grid = self.grids[number].clone();
        let keep = *cells.first()?;
        if cells.len() < 2 {
            return None;
        }
        // Ряды бывают короче таблицы: тогда прямоугольника нет, и объединять нечего. Узнать это надо до первой правки.
        let ends: Option<Vec<(usize, usize)>> = (rows.0..=rows.1).map(|row| Some((grid.covers(row, columns.0)?, grid.covers(row, columns.1)?))).collect();
        let ends = ends?;
        let mut ops = Vec::new();
        let mut texts = Vec::new();
        for home in cells[1..].iter().rev() {
            let paras = self.lift_paras(&mut ops, *home);
            // Пустые ячейки ничего не добавляют.
            if paras.len() > 1 || paras.iter().any(|para| self.long(para) > 0) {
                texts.push((*home, paras));
            }
        }
        let after = self.paras_of(keep)?.1 + 1;
        let moved = texts.into_iter().rev().flat_map(|(old, paras)| paras.into_iter().map(move |para| if para.home == old { Para { home: keep, ..para } } else { para }));
        let moved: Vec<Para> = moved.collect();
        // Таблицы, которые стояли в этих ячейках, переезжают вместе с текстом.
        for inner in 0..self.grids.len() {
            if inner != number && cells[1..].contains(&self.grids[inner].home) {
                let new = Grid { home: keep, ..self.grids[inner].clone() };
                ops.push(self.swap_grid(inner, new));
            }
        }
        ops.push(self.swap_paras(after, 0, moved));
        for row in rows.0..=rows.1 {
            let (first, last) = ends[row - rows.0];
            let mut one = grid.rows[row].cells[first].clone();
            one.edges[RIGHT] = grid.rows[row].cells[last].edges[RIGHT];
            (one.wide, one.home) = ((columns.1 + 1 - columns.0) as u16, if row == rows.0 { keep } else { 0 });
            grid.rows[row].cells.splice(first..=last, [one]);
        }
        ops.push(self.swap_grid(number, grid));
        let cursor = Pos { para: self.paras_of(keep)?.0, at: 0 };
        self.done(ops, from, cursor);
        Some(cursor)
    }
    /// Разъединить ячейку, которая занимает несколько столбцов или рядов. Текст остаётся в первой.
    pub fn split_cell(&mut self, at: Pos) -> Option<Pos> {
        let (number, row, cell) = self.seat(self.paras[at.para].home)?;
        let mut grid = self.grids[number].clone();
        let (tall, wide) = (grid.tall(row, cell), grid.rows[row].cells[cell].wide);
        if tall == 1 && wide == 1 {
            return None;
        }
        let column = grid.column(row, cell);
        for below in row..row + tall {
            let place = grid.covers(below, column)?;
            let one = Cell { wide: 1, ..grid.rows[below].cells[place].clone() };
            let keep = one.home;
            let mut fresh = Vec::new();
            for part in 0..wide {
                let home = if part == 0 && keep != 0 { keep } else { self.add_home(Home::Cell(number as u32)) };
                fresh.push(Cell { home, ..one.clone() });
            }
            grid.rows[below].cells.splice(place..=place, fresh);
        }
        let homes: Vec<(usize, usize, u32)> = (row..row + tall).flat_map(|below| {
            let place = grid.covers(below, column).unwrap_or(0);
            (place..place + usize::from(wide)).map(move |at| (below, at)).collect::<Vec<_>>()
        }).map(|(row, at)| (row, at, grid.rows[row].cells[at].home)).collect();
        let mut ops = vec![self.swap_grid(number, grid)];
        for (row, cell, home) in homes.into_iter().rev().filter(|(.., home)| self.paras_of(*home).is_none()).collect::<Vec<_>>() {
            let to = self.place_for(number, row, cell);
            let blank = self.blank(at.para.min(self.paras.len() - 1), home);
            ops.push(self.swap_paras(to, 0, vec![blank]));
        }
        self.done(ops, at, at);
        Some(at)
    }
    /// Поменять описание таблицы: ширину столбца, рамки, заливку. Число рядов и ячеек остаётся прежним.
    pub fn regrid(&mut self, number: usize, at: Pos, change: impl FnOnce(&mut Grid)) {
        let mut grid = self.grids[number].clone();
        change(&mut grid);
        if grid != self.grids[number] {
            let op = self.swap_grid(number, grid);
            self.done(vec![op], at, at);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::doc::{Builder, CharStyle, Chosen, Object};
    use alloc::{format, string::String};

    /// Всё ли в документе на своих местах: ячейки каждой таблицы идут подряд и по порядку, пустых мест нет, за таблицей всегда
    /// есть абзац.
    pub fn sound(doc: &Doc) {
        fn walk(doc: &Doc, home: u32, mut at: usize, end: usize) {
            assert!(at < end, "место {home} пустое");
            assert_eq!(doc.paras[end - 1].home, home, "место {home} кончается таблицей");
            while at < end {
                if doc.paras[at].home == home {
                    at += 1;
                    continue;
                }
                let cell = doc.chain(doc.paras[at].home).find(|one| doc.above(*one) == Some(home)).unwrap_or_else(|| panic!("чужой абзац {at}"));
                let (grid, ..) = doc.seat(cell).unwrap_or_else(|| panic!("ячейки {cell} нет в таблице"));
                let grid = &doc.grids[grid];
                let sum = |row: &Row| usize::from(row.skip) + row.cells.iter().map(|cell| usize::from(cell.wide)).sum::<usize>();
                assert!(grid.rows.iter().all(|row| sum(row) <= grid.columns.len() && !row.cells.is_empty()), "ряды не сходятся со столбцами");
                for one in grid.homes() {
                    let first = at;
                    while at < end && doc.within(doc.paras[at].home, one) {
                        at += 1;
                    }
                    walk(doc, one, first, at);
                }
            }
        }
        walk(doc, 0, 0, doc.body());
        let mut at = doc.body();
        while at < doc.paras.len() {
            let home = doc.root(doc.paras[at].home);
            assert_ne!(home, 0, "основной текст среди отдельных");
            let first = at;
            while at < doc.paras.len() && doc.root(doc.paras[at].home) == home {
                at += 1;
            }
            walk(doc, home, first, at);
        }
    }
    pub fn pos(para: usize, at: usize) -> Pos {
        Pos { para, at }
    }
    /// Таблица словами: ряды через `/`, ячейки через `|`, абзацы внутри ячейки через `,`, продолжение — `^`, ширина в столбцах —
    /// числом, если их больше одного.
    pub fn told(doc: &Doc, number: usize) -> String {
        let cell = |cell: &Cell| {
            let text = match doc.paras_of(cell.home).filter(|_| cell.home != 0) {
                None => "^".into(),
                Some((first, last)) => (first..=last).map(|para| doc.text(para)).collect::<Vec<_>>().join(","),
            };
            if cell.wide > 1 { format!("{text}:{}", cell.wide) } else { text }
        };
        doc.grids[number].rows.iter().map(|row| row.cells.iter().map(cell).collect::<Vec<_>>().join("|")).collect::<Vec<_>>().join("/")
    }
    /// «до», таблица 3×3 с буквами от «а» до «и», «после».
    pub fn sample() -> Doc {
        let mut doc = Doc::from_plain("до\nпосле".into());
        doc.add_table(pos(1, 0), 3, 3, 9000);
        for (at, sign) in "абвгдежзи".chars().enumerate() {
            doc.insert(pos(at + 1, 0), &format!("{sign}"), 0, false);
        }
        sound(&doc);
        assert_eq!(told(&doc, 0), "а|б|в/г|д|е/ж|з|и");
        doc
    }
    fn back(doc: &mut Doc, before: &str) {
        let after = doc.to_plain();
        doc.undo();
        sound(doc);
        assert_eq!(doc.to_plain(), before);
        doc.redo();
        sound(doc);
        assert_eq!(doc.to_plain(), after);
    }

    #[test]
    fn a_new_table() {
        let mut doc = Doc::from_plain("до\nпосле".into());
        let at = doc.add_table(pos(1, 2), 2, 2, 9001); // посреди слова: абзац делится
        assert_eq!((at, doc.to_plain().as_str()), (pos(2, 0), "до\nп\n\t\n\t\nосле"));
        assert_eq!(doc.grids[0].columns, [4500, 4501]);
        sound(&doc);
        doc.undo();
        assert_eq!(doc.to_plain(), "до\nпосле");
        let doc = sample();
        assert_eq!(doc.to_plain(), "до\nа\tб\tв\nг\tд\tе\nж\tз\tи\nпосле");
        assert_eq!((doc.body(), doc.end()), (11, pos(10, 10)));
    }
    #[test]
    fn rows_and_columns() {
        let mut doc = sample();
        let before = doc.to_plain();
        assert_eq!(doc.add_row(pos(5, 0), Beside::After), Some(pos(8, 0))); // стояли на «д» — и новый ряд в том же столбце
        assert_eq!(told(&doc, 0), "а|б|в/г|д|е/||/ж|з|и");
        back(&mut doc, &before);
        doc.undo();
        assert_eq!(doc.add_row(pos(1, 0), Beside::Before), Some(pos(1, 0)));
        assert_eq!(told(&doc, 0), "||/а|б|в/г|д|е/ж|з|и");
        doc.undo();
        assert_eq!(doc.add_column(pos(5, 0), Beside::After), Some(pos(7, 0)));
        assert_eq!(told(&doc, 0), "а|б||в/г|д||е/ж|з||и");
        assert_eq!(doc.grids[0].columns, [2250; 4]);
        back(&mut doc, &before);
        doc.undo();
        assert_eq!(doc.add_column(pos(1, 0), Beside::Before), Some(pos(1, 0)));
        assert_eq!(told(&doc, 0), "|а|б|в/|г|д|е/|ж|з|и");
        doc.undo();
        assert_eq!(doc.drop_rows(pos(5, 0), pos(5, 0)), Some(pos(4, 0)));
        assert_eq!(told(&doc, 0), "а|б|в/ж|з|и");
        back(&mut doc, &before);
        doc.undo();
        assert_eq!(doc.drop_columns(pos(5, 0), pos(6, 0)), Some(pos(2, 0)));
        assert_eq!(told(&doc, 0), "а/г/ж");
        back(&mut doc, &before);
        doc.undo();
        assert_eq!(doc.drop_table(pos(5, 0)), Some(pos(1, 0)));
        assert_eq!(doc.to_plain(), "до\nпосле");
        back(&mut doc, &before);
    }
    #[test]
    fn merged_cells() {
        let mut doc = sample();
        let before = doc.to_plain();
        // «а», «б», «г», «д» — в одну; пустых строк от пустых ячеек нет.
        doc.remove(pos(2, 0), pos(2, 2));
        assert_eq!(doc.merge_cells(pos(1, 0), pos(5, 0)), Some(pos(1, 0)));
        assert_eq!(told(&doc, 0), "а,г,д:2|в/^:2|е/ж|з|и");
        sound(&doc);
        // Прямоугольник, задевший объединённую ячейку краем, берёт её всю.
        let chosen = doc.chosen(pos(5, 0), pos(6, 0));
        assert!(matches!(chosen, Chosen::Cells { rows: (0, 2), columns: (0, 2), .. }), "{chosen:?}");
        // Ряд между её половинами продолжает её, а ряд под ней — нет.
        doc.add_row(pos(5, 0), Beside::Before);
        assert_eq!(told(&doc, 0), "а,г,д:2|в/^:2|/^:2|е/ж|з|и");
        doc.undo();
        doc.add_row(pos(1, 0), Beside::After);
        assert_eq!(told(&doc, 0), "а,г,д:2|в/^:2|е/:2|/ж|з|и");
        doc.undo();
        // Верхний ряд удалили — текст переехал в следующий.
        doc.drop_rows(pos(4, 0), pos(4, 0));
        assert_eq!(told(&doc, 0), "а,г,д:2|е/ж|з|и");
        sound(&doc);
        doc.undo();
        doc.drop_columns(pos(6, 0), pos(6, 0));
        assert_eq!(told(&doc, 0), "а,г,д|в/^|е/з|и");
        sound(&doc);
        doc.undo();
        doc.split_cell(pos(2, 0));
        assert_eq!(told(&doc, 0), "а,г,д||в/||е/ж|з|и");
        sound(&doc);
        while doc.undo().is_some() {}
        assert_eq!(doc.to_plain(), "до\nпосле");
        while doc.redo().is_some() {}
        doc.undo();
        doc.undo();
        doc.undo();
        assert_eq!(doc.to_plain(), before);
    }
    #[test]
    fn what_is_chosen_and_erased() {
        let mut doc = sample();
        let before = doc.to_plain();
        // Прямоугольник: «б», «в», «д», «е». Ячейки пустеют, сетка остаётся.
        assert_eq!(doc.remove(pos(2, 0), pos(6, 2)), pos(2, 0));
        assert_eq!(told(&doc, 0), "а||/г||/ж|з|и");
        back(&mut doc, &before);
        doc.undo();
        // Выделяли справа налево: углы те же.
        doc.remove(pos(3, 0), pos(5, 0));
        assert_eq!(told(&doc, 0), "а||/г||/ж|з|и");
        doc.undo();
        // С текста до середины таблицы: уходят текст и целые ряды.
        assert_eq!(doc.remove(pos(0, 2), pos(5, 0)), pos(0, 2));
        assert_eq!(doc.to_plain(), "д\nж\tз\tи\nпосле");
        back(&mut doc, &before);
        doc.undo();
        assert_eq!(doc.remove(pos(5, 0), pos(10, 4)), pos(4, 0));
        assert_eq!(doc.to_plain(), "до\nа\tб\tв\nсле");
        back(&mut doc, &before);
        doc.undo();
        // Таблица целиком посреди выделенного.
        assert_eq!(doc.remove(pos(0, 2), pos(10, 4)), pos(0, 2));
        assert_eq!(doc.to_plain(), "дсле");
        back(&mut doc, &before);
        doc.undo();
        // Граница ячейки не стирается.
        doc.remove(pos(1, 2), pos(2, 0));
        assert_eq!(told(&doc, 0), "||в/г|д|е/ж|з|и"); // две соседние ячейки — прямоугольник
    }
    #[test]
    fn styles_of_cells() {
        let mut doc = sample();
        let bold = |look: CharStyle| CharStyle { marks: look.marks | crate::doc::BOLD, ..look };
        doc.restyle(pos(1, 0), pos(5, 0), bold);
        let is = |doc: &Doc| (1..10).filter(|para| doc.chars.get(doc.paras[*para].mark).marks == 1).map(|para| doc.text(para)).collect::<String>();
        assert_eq!(is(&doc), "абгд");
        doc.undo();
        assert_eq!(is(&doc), "");
    }
    #[test]
    fn copies_of_cells() {
        let mut doc = sample();
        let piece = doc.copy(pos(5, 0), pos(9, 0));
        assert_eq!(piece.plain(), "д\tе\nз\tи");
        // В обычный текст ложится таблица 2×2, в таблицу — тексты по ячейкам.
        let before = doc.to_plain();
        let end = doc.paste(pos(10, 10), piece.clone());
        sound(&doc);
        assert_eq!((end, doc.to_plain()), (pos(15, 0), format!("{before}\nд\tе\nз\tи\n")));
        assert_eq!(doc.grids[1].columns, [3000, 3000]);
        back(&mut doc, &before);
        doc.undo();
        doc.paste(pos(1, 0), piece);
        assert_eq!(told(&doc, 0), "д|е|в/з|и|е/ж|з|и");
        back(&mut doc, &before);
        doc.undo();
        // Весь документ — в ячейку: таблица в таблице.
        let end = doc.end();
        let piece = doc.copy(Pos::default(), end);
        assert_eq!(piece.plain(), before);
        doc.paste(pos(5, 0), piece);
        sound(&doc);
        assert_eq!(doc.grids.last().map(|grid| grid.home), Some(doc.grids[0].rows[1].cells[1].home));
        assert_eq!(told(&doc, 0), "а|б|в/г|до,а,б,в,г,д,е,ж,з,и,последд|е/ж|з|и".replace("дд", "д"));
        back(&mut doc, &before);
    }
    /// Случайные действия подряд: после каждого документ цел, а отмена возвращает его к началу.
    #[test]
    fn anything_can_be_undone() {
        for seed in 0..300u32 {
            let mut seed = seed * 7919 + 3;
            let mut next = move |limit: usize| {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                (seed >> 8) as usize % limit.max(1)
            };
            let mut doc = sample();
            let shot = |doc: &Doc| (doc.to_plain(), format!("{:?}{:?}", doc.heads, doc.paras.iter().map(|para| (para.home, para.shape, para.mark)).collect::<Vec<_>>()));
            let start = shot(&doc);
            let mut steps = 0;
            let place = |doc: &Doc, para: usize, wish: usize| {
                let text = doc.text(para);
                pos(para, (0..=wish.min(text.len())).rev().find(|at| text.is_char_boundary(*at)).unwrap_or(0))
            };
            for _ in 0..40 {
                let para = next(doc.paras.len());
                let from = place(&doc, para, next(6));
                let (_, last) = doc.story(para);
                let to = place(&doc, (para + next(7)).min(last), next(6)).max(from);
                let side = if next(2) == 0 { Beside::Before } else { Beside::After };
                let what = next(15);
                let shape = |doc: &Doc| format!("{:?}\n{}", doc.paras.iter().map(|para| para.home).collect::<Vec<_>>(), doc.grids.iter().map(|grid| format!("в {}: {}\n", grid.home, grid.rows.iter().map(|row| row.cells.iter().map(|cell| format!("{}:{}", cell.home, cell.wide)).collect::<Vec<_>>().join(" | ")).collect::<Vec<_>>().join(" / "))).collect::<String>());
                let before = shape(&doc);
                match what {
                    0 | 1 => drop(doc.insert(from, ["я", "word", "\n", "ё\nж"][next(4)], 0, false)),
                    2 | 3 => drop(doc.remove(from, to)),
                    4 => drop(doc.add_row(from, side)),
                    5 => drop(doc.add_column(from, side)),
                    6 => drop(doc.drop_rows(from, to)),
                    7 => drop(doc.drop_columns(from, to)),
                    8 => drop(doc.merge_cells(from, to)),
                    9 => drop(doc.split_cell(from)),
                    10 if doc.paras.len() < 300 => drop(doc.add_table(from, 1 + next(3), 1 + next(3), 6000)),
                    11 => drop(doc.add_note(from, next(2) == 0, 0)),
                    12 => drop(doc.add_head(next(3), next(2) == 0, from)),
                    13 if doc.root(doc.paras[from.para].home) == 0 => drop(doc.add_field(from, Object::Page, 0)),
                    _ if doc.paras.len() < 300 => {
                        let piece = doc.copy(from, to);
                        let to = place(&doc, next(doc.paras.len()), next(6));
                        doc.paste(to, piece);
                    }
                    _ => {}
                }
                let _ = &mut steps;
                steps += 1;
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| sound(&doc))).unwrap_or_else(|_| panic!("шаг {steps}: действие {what}, {side:?}, {from:?}–{to:?}\n{before}{}", shape(&doc)));
            }
            let finish = shot(&doc);
            while doc.undo().is_some() {}
            assert_eq!(doc.to_plain(), "до\nпосле");
            while doc.redo().is_some() {}
            assert_eq!(shot(&doc), finish);
            let _ = &start;
        }
    }
    /// Сноска не теряется вместе с копией, а у копии — свой текст.
    #[test]
    fn notes_have_numbers() {
        let mut doc = Doc::from_plain("раз два\nтри".into());
        let at = doc.add_note(pos(1, 6), false, 0);
        doc.insert(at, "вторая", 0, false);
        let at = doc.add_note(pos(0, 6), false, 0);
        doc.insert(at, "первая", 0, false);
        assert_eq!(doc.to_plain(), "раз[1] два\nтри[2]\n\n[1] первая\n[2] вторая");
        let piece = doc.copy(pos(0, 0), pos(0, 9));
        doc.paste(pos(1, 9), piece);
        assert_eq!(doc.to_plain(), "раз[1] два\nтри[2]раз[3]\n\n[1] первая\n[2] вторая\n[3] первая");
        // Стёрли ссылку — сноска ушла со страницы, номера сдвинулись. Вырезали и вставили — вернулась та же.
        let cut = doc.copy(pos(0, 6), pos(0, 9));
        doc.remove(pos(0, 6), pos(0, 9));
        assert_eq!(doc.to_plain(), "раз два\nтри[1]раз[2]\n\n[1] вторая\n[2] первая");
        doc.paste(pos(0, 0), cut);
        assert_eq!(doc.to_plain(), "[1]раз два\nтри[2]раз[3]\n\n[1] первая\n[2] вторая\n[3] первая");
        sound(&doc);
        while doc.undo().is_some() {}
        assert_eq!(doc.to_plain(), "раз два\nтри");
    }
    /// Сборка документа: сноска посреди абзаца, таблица в ячейке.
    #[test]
    fn building() {
        let mut build = Builder::new();
        let (look, shape) = (CharStyle::PLAIN, ParaStyle::PLAIN);
        build.text("начало", look);
        let note = build.place(Home::Note);
        build.object(Object::Note { home: note, end: false, mute: false }, look);
        build.enter(note);
        build.object(Object::Number { home: note }, look);
        build.text(" сноска", look);
        build.leave();
        build.text(" конец", look);
        build.end(look, shape);
        let cells: Vec<u32> = (0..2).map(|_| build.place(Home::Cell(0))).collect();
        let one = |home| Cell { home, wide: 1, fill: AUTO, edges: [Edge::THIN; 4], pad: [0; 4], stand: Stand::Top };
        build.doc.grids.push(Grid { columns: vec![100, 200], rows: vec![Row { cells: cells.iter().map(|home| one(*home)).collect(), ..Row::default() }], ..Grid::default() });
        for (at, home) in cells.iter().enumerate() {
            let old = build.turn(*home);
            build.text(["раз", "два"][at], look);
            build.seal();
            build.turn(old);
        }
        let doc = build.finish("Liberation Serif");
        sound(&doc);
        assert_eq!(doc.to_plain(), "начало[1] конец\nраз\tдва\n\n\n[1] сноска");
    }
}
