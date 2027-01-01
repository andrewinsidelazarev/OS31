//! Таблицы RTF: чтение.
//!
//! КАК ОНИ ЗАПИСАНЫ. Описания таблицы в RTF нет — есть описание РЯДА: `\trowd`, за ним свойства каждой ячейки и `\cellx` — где её
//! правый край. Дальше идут абзацы ряда: `\cell` кончает ячейку, `\row` — ряд. Ряды, идущие подряд, — одна таблица. У разных рядов края
//! ячеек могут не совпадать, поэтому столбцы таблицы мы находим сами: каждый край любой ячейки — граница столбца.
//!
//! ТАБЛИЦА В ЯЧЕЙКЕ. Глубину называет абзац: `\itap2` — он во вложенной таблице. Её ячейки кончает `\nestcell`, а описание ряда стоит ПОСЛЕ
//! них, в группе `\nesttableprops`.
use super::*;
use crate::doc::Home;
use crate::table::{BOTTOM, Cell, Edge, Grid, LEFT, Line, RIGHT, Row, Stand, TOP};

/// Края ближе друг к другу, чем на столько твипов, — один и тот же край: программы округляют по-разному.
const NEAR: i32 = 20;

/// Ячейка в описании ряда.
#[derive(Clone, Default)]
struct Wish {
    right: i32,
    edges: [Option<Edge>; 4],
    pad: [Option<i32>; 4],
    fill: u32,
    /// Второй цвет заливки и его доля в сотых процента.
    over: (u32, u32),
    stand: Stand,
    /// Объединение вширь и вниз: начинает, продолжает.
    wide: (bool, bool),
    down: (bool, bool),
}
/// Описание ряда.
#[derive(Clone, Default)]
pub(super) struct Plan {
    left: i32,
    gap: i32,
    /// Верх, лево, низ, право, между рядами, между ячейками.
    edges: [Option<Edge>; 6],
    pad: [Option<i32>; 4],
    head: bool,
    whole: bool,
    high: i32,
    align: Option<Align>,
    cells: Vec<Wish>,
    /// Ячейка, у которой ещё не назван край.
    next: Wish,
}
/// К чему относятся следующие слова о линии.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Side {
    None,
    Row(usize),
    Cell(usize),
}
struct Ready {
    plan: Plan,
    /// Место каждой ячейки.
    homes: Vec<u32>,
}
/// Таблица, пока она читается.
pub(super) struct Table {
    number: u32,
    rows: Vec<Ready>,
    homes: Vec<u32>,
    /// Последняя ячейка ещё не кончилась.
    open: bool,
}

/// Смешать заливку со вторым цветом: узор показываем ровным цветом той же яркости.
fn mix(under: u32, (over, part): (u32, u32)) -> u32 {
    rich::blend(under, over, part.min(10_000) / 100)
}

impl Reader<'_> {
    /// Встать на глубину `level`: 0 — обычный текст, 1 — таблица, 2 — таблица в её ячейке. После этого абзац можно заканчивать.
    pub(super) fn stand(&mut self, level: usize) {
        let level = level.min(12);
        while self.tables.len() > level {
            self.table_ready();
        }
        while self.tables.len() < level {
            self.open_cell();
            let number = self.build.doc.grids.len() as u32;
            self.build.doc.grids.push(Grid { home: self.build.home(), ..Grid::default() });
            self.tables.push(Table { number, rows: Vec::new(), homes: Vec::new(), open: false });
        }
        self.open_cell();
    }
    /// Место, в котором сейчас идут абзацы: последняя ячейка самой глубокой таблицы. Её может ещё не быть.
    fn open_cell(&mut self) {
        let Some(table) = self.tables.last_mut() else {
            self.build.turn(self.base);
            return;
        };
        if !table.open {
            let home = self.build.place(Home::Cell(table.number));
            table.homes.push(home);
            table.open = true;
        }
        if let Some(home) = table.homes.last() {
            self.build.turn(*home);
        }
    }
    /// Ячейка кончилась. Её последний абзац кончается вместе с ней, даже пустой.
    pub(super) fn cell(&mut self, level: usize) {
        self.flush();
        self.torn = false;
        self.now.nest = level as u8;
        self.end_para();
        if let Some(table) = self.tables.last_mut() {
            table.open = false;
        }
    }
    pub(super) fn row(&mut self, level: usize) {
        self.flush();
        // Буквы между последней ячейкой и концом ряда — ошибка в файле; пусть будут ещё одной ячейкой.
        if !self.build.is_empty() {
            self.cell(level);
        }
        while self.tables.len() > level {
            self.table_ready();
        }
        if self.tables.len() < level {
            return;
        }
        let plan = self.plans.get(level - 1).cloned().unwrap_or_default();
        self.row_ready(plan);
    }
    fn row_ready(&mut self, mut plan: Plan) {
        let Some(table) = self.tables.last_mut() else { return };
        let mut homes = core::mem::take(&mut table.homes);
        table.open = false;
        if homes.is_empty() {
            return;
        }
        // Ячеек в тексте больше, чем в описании, — описываем недостающие; меньше — дописываем пустые.
        while plan.cells.len() < homes.len().min(256) {
            let (left, wide) = match plan.cells.as_slice() {
                [] => (plan.left, 2000),
                [one] => (one.right, one.right - plan.left),
                [.., before, last] => (last.right, last.right - before.right),
            };
            plan.cells.push(Wish { right: left + wide.max(300), fill: AUTO, ..Wish::default() });
        }
        while homes.len() < plan.cells.len() {
            let home = self.build.place(Home::Cell(table.number));
            homes.push(home);
            self.build.turn(home);
            self.build.end(CharStyle::PLAIN, ParaStyle::PLAIN);
        }
        // Объединение вширь: лишние ячейки стоят на месте, а текст, если он в них есть, уходит в первую.
        let mut at = 1;
        while at < plan.cells.len() {
            if plan.cells[at].wide.1 {
                let wish = plan.cells.remove(at);
                plan.cells[at - 1].right = wish.right;
                self.build.join(homes.remove(at), homes[at - 1]);
            } else {
                at += 1;
            }
        }
        table.rows.push(Ready { plan, homes });
    }
    /// Таблица кончилась: свести ряды в одну сетку.
    fn table_ready(&mut self) {
        if self.tables.last().is_some_and(|table| !table.homes.is_empty()) {
            let plan = self.plans.get(self.tables.len() - 1).cloned().unwrap_or_default();
            self.row_ready(plan); // ряд оборвался
        }
        let Some(table) = self.tables.pop() else { return };
        // Границы столбцов.
        let mut lines: Vec<i32> = Vec::new();
        for row in &table.rows {
            lines.push(row.plan.left);
            let mut left = row.plan.left;
            for cell in &row.plan.cells {
                left = cell.right.max(left + NEAR + 1);
                lines.push(left);
            }
        }
        lines.sort_unstable();
        let mut borders: Vec<i32> = Vec::new();
        for line in lines {
            if borders.last().is_none_or(|last| line - last > NEAR) {
                borders.push(line);
            }
        }
        let near = |line: i32| borders.iter().rposition(|one| *one <= line).unwrap_or(0);
        let first = table.rows.first().map(|row| &row.plan);
        let mut grid = Grid {
            home: self.build.doc.grids[table.number as usize].home,
            columns: borders.windows(2).map(|pair| (pair[1] - pair[0]) as u32).collect(),
            left: borders.first().copied().unwrap_or(0),
            align: first.and_then(|plan| plan.align),
            rows: Vec::new(),
        };
        let (last, mut gone, mut open) = (table.rows.len().saturating_sub(1), Vec::new(), vec![false; grid.columns.len() + 1]);
        for (row, Ready { plan, homes }) in table.rows.iter().enumerate() {
            let mut left = plan.left;
            let mut new = Row { high: plan.high, head: plan.head, whole: plan.whole, skip: near(plan.left) as u16, cells: Vec::new() };
            for (at, (wish, home)) in plan.cells.iter().zip(homes).enumerate() {
                let right = wish.right.max(left + NEAR + 1);
                let (column, end) = (near(left), near(right));
                let wide = end.saturating_sub(column).max(1);
                left = right;
                // Продолжает ли она ту, что выше: та должна быть точно над ней и такой же ширины.
                let above = row.checked_sub(1).and_then(|above| Some((above, grid.covers(above, column)?)));
                let same = above.is_some_and(|(above, at)| grid.column(above, at) == column && usize::from(grid.rows[above].cells[at].wide) == wide);
                let goes_on = wish.down.1 && same && open[column] && self.build.is_blank(*home);
                if goes_on {
                    gone.push(*home);
                }
                open[column..(column + wide).min(grid.columns.len())].fill(wish.down.0 || goes_on);
                // Чего не сказала ячейка, сказал ряд: у края — крайняя линия, внутри — внутренняя.
                let ends = [row == 0, at == 0, row == last, at + 1 == plan.cells.len()];
                let edges = [TOP, LEFT, BOTTOM, RIGHT].map(|side| wish.edges[side].or(plan.edges[if ends[side] { side } else { 4 + side % 2 }]).unwrap_or(Edge::NONE));
                let usual = [0, plan.gap, 0, plan.gap];
                let pad = [TOP, LEFT, BOTTOM, RIGHT].map(|side| wish.pad[side].or(plan.pad[side]).unwrap_or(usual[side]).clamp(0, 5000));
                new.cells.push(Cell { home: if goes_on { 0 } else { *home }, wide: wide as u16, fill: mix(wish.fill, wish.over), edges, pad, stand: wish.stand });
            }
            grid.rows.push(new);
        }
        self.build.forget(&gone);
        grid.tidy();
        self.build.doc.grids[table.number as usize] = grid;
        self.build.turn(self.base);
        self.open_cell_again();
    }
    /// Вложенная таблица кончилась — абзацы снова идут в ту ячейку, где она стояла.
    fn open_cell_again(&mut self) {
        if let Some(home) = self.tables.last().filter(|table| table.open).and_then(|table| table.homes.last()) {
            self.build.turn(*home);
        }
    }

    /// Слова описания ряда. `false` — слово не отсюда.
    pub(super) fn plan(&mut self, name: &str, number: i32, on: bool) -> bool {
        // Чьё это описание: вложенные ряды описывает группа `\nesttableprops`.
        let level = if self.now.props { usize::from(self.now.nest).max(2) } else { 1 };
        if self.plans.len() < level {
            self.plans.resize_with(level.min(12), Plan::default);
        }
        let color = self.color(number);
        let Some(plan) = self.plans.get_mut(level - 1) else { return false };
        let sides = |name: &str| ["t", "l", "b", "r", "h", "v"].iter().position(|side| *side == name);
        match name {
            "trowd" => {
                *plan = Plan { next: Wish { fill: AUTO, over: (AUTO, 0), ..Wish::default() }, ..Plan::default() };
                self.side = Side::None;
            }
            "trleft" => plan.left = number.clamp(-FAR, FAR),
            "trgaph" => plan.gap = number.clamp(0, 5000),
            "trhdr" => plan.head = true,
            "trkeep" => plan.whole = true,
            "trrh" => plan.high = number.clamp(-FAR, FAR),
            "trql" => plan.align = None,
            "trqc" => plan.align = Some(Align::Center),
            "trqr" => plan.align = Some(Align::Right),
            "cellx" => {
                plan.next.right = number.clamp(-FAR, FAR);
                let cell = core::mem::replace(&mut plan.next, Wish { fill: AUTO, over: (AUTO, 0), ..Wish::default() });
                if plan.cells.len() < 256 {
                    plan.cells.push(cell);
                }
                self.side = Side::None;
            }
            "clmgf" => plan.next.wide.0 = true,
            "clmrg" => plan.next.wide.1 = true,
            "clvmgf" => plan.next.down.0 = true,
            "clvmrg" => plan.next.down.1 = true,
            "clvertalt" => plan.next.stand = Stand::Top,
            "clvertalc" => plan.next.stand = Stand::Middle,
            "clvertalb" => plan.next.stand = Stand::Bottom,
            "clcbpat" => plan.next.fill = color,
            "clcfpat" => plan.next.over.0 = color,
            "clshdng" => plan.next.over.1 = number.clamp(0, 10_000) as u32,
            "cltxtbrl" | "cltxbtlr" | "cltxlrtbv" | "cltxtbrlv" | "taprtl" | "tdfrmtxtLeft" | "tposx" | "tposy" => self.lost.add(Lost::TRIFLES),
            // Единица измерения полей: 3 — твипы, 0 — «поле не названо».
            _ if name.starts_with("trpaddf") || name.starts_with("clpadf") => {
                let pads = if name.starts_with("tr") { &mut plan.pad } else { &mut plan.next.pad };
                if let Some(side) = name.get(name.len() - 1..).and_then(sides).filter(|side| *side < 4 && number == 0) {
                    pads[pad_side(name, side)] = None;
                }
            }
            _ if name.starts_with("trpadd") => {
                if let Some(side) = sides(&name[6..]).filter(|side| *side < 4) {
                    plan.pad[side] = Some(number);
                }
            }
            _ if name.starts_with("clpad") => {
                if let Some(side) = sides(&name[5..]).filter(|side| *side < 4) {
                    plan.next.pad[pad_side(name, side)] = Some(number);
                }
            }
            _ if name.starts_with("trbrdr") => {
                let Some(side) = sides(&name[6..]) else { return true };
                plan.edges[side] = Some(Edge::NONE);
                self.side = Side::Row(side);
            }
            _ if name.starts_with("clbrdr") => {
                let Some(side) = sides(&name[6..]).filter(|side| *side < 4) else { return true };
                plan.next.edges[side] = Some(Edge::NONE);
                self.side = Side::Cell(side);
            }
            "cldglu" | "cldgll" => {
                self.lost.add(Lost::TRIFLES); // косая черта через ячейку
                self.side = Side::None;
            }
            _ if name.starts_with("brdr") => {
                let edge = match self.side {
                    Side::Row(side) => &mut plan.edges[side],
                    Side::Cell(side) => &mut plan.next.edges[side],
                    Side::None => return false,
                };
                let Some(edge) = edge else { return true };
                match &name[4..] {
                    "w" => edge.wide = ((number.clamp(1, 255) * 2 + 2) / 5).clamp(2, 96) as u8,
                    "cf" => edge.color = color,
                    "none" | "nil" | "tbl" => *edge = Edge::NONE,
                    kind => {
                        if kind == "sh" && !on {
                            return true;
                        }
                        edge.line = match kind {
                            "dot" => Line::Dotted,
                            "dash" | "dashsm" | "dashd" | "dashdd" | "dashdot" | "dashdotdot" | "dashdotstr" => Line::Dashed,
                            "db" | "triple" | "wavydb" => Line::Double,
                            kind if kind.starts_with("tn") || kind.starts_with("thtn") => Line::Double,
                            _ => Line::Single,
                        };
                        if edge.wide == 0 {
                            edge.wide = 4;
                        }
                    }
                }
            }
            _ => return false,
        }
        true
    }
}
/// Верх и лево у полей ячейки Word путает местами — и когда пишет, и когда читает; остальные программы под него подстроились.
fn pad_side(name: &str, side: usize) -> usize {
    match side {
        TOP if name.starts_with("cl") => LEFT,
        LEFT if name.starts_with("cl") => TOP,
        side => side,
    }
}
