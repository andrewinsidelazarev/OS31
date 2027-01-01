//! Таблицы.
//!
//! Ширину столбца решают все его ячейки вместе: самое длинное слово — меньше нельзя, самая длинная строка — больше незачем. Если всем
//! хватает — каждый столбец получает желаемое, а лишнее делится; если нет — столбцы ужимаются, но не уже самого длинного слова.
use super::{block::Inside, *};

#[derive(Clone, Copy)]
struct Spot {
    at: At,
    row: usize,
    col: usize,
    wide: usize,
    tall: usize,
}
/// Чего хочет столбец.
#[derive(Clone, Copy, Default)]
struct Wants {
    low: f32,
    high: f32,
    /// Ширина в точках, которую назвал автор, и доля от ширины таблицы.
    fixed: Option<f32>,
    percent: f32,
}
/// Таблица, разобранная на строки и ячейки.
struct Sheet {
    captions: Vec<At>,
    /// Строка и группа, в которой она стоит (0 — прямо в таблице).
    rows: Vec<(At, At)>,
    spots: Vec<Spot>,
    cols: usize,
    /// Описания столбцов: `<col width=…>`.
    marks: Vec<At>,
}
impl Layout {
    fn sheet(&mut self, at: At) -> Sheet {
        let mut sheet = Sheet { captions: Vec::new(), rows: Vec::new(), spots: Vec::new(), cols: 0, marks: Vec::new() };
        let (mut head, mut body, mut foot) = (Vec::new(), Vec::new(), Vec::new());
        for kid in self[at].kids.clone() {
            match self[kid].sort {
                Sort::Caption => sheet.captions.push(kid),
                Sort::Row => body.push((kid, 0)),
                Sort::Column => {
                    for _ in 0..self[kid].wide.max(1) {
                        sheet.marks.push(kid);
                    }
                }
                Sort::Group => {
                    let list = match self[kid].style.word(p::display) {
                        w::table_header_group if head.is_empty() => &mut head,
                        w::table_footer_group if foot.is_empty() => &mut foot,
                        _ => &mut body,
                    };
                    list.extend(self[kid].kids.iter().filter(|row| self[**row].sort == Sort::Row).map(|row| (*row, kid)));
                }
                _ => {}
            }
        }
        sheet.rows = [head, body, foot].concat();
        // Ячейки с `rowspan` свешиваются в следующие строки и занимают там место.
        let mut busy: Vec<usize> = Vec::new();
        for (row, (line, _)) in sheet.rows.iter().enumerate() {
            let mut col = 0;
            for cell in self[*line].kids.iter().copied().filter(|cell| self[*cell].sort == Sort::Cell) {
                while busy.get(col).is_some_and(|until| *until > row) {
                    col += 1;
                }
                let (wide, tall) = (self[cell].wide.max(1) as usize, self[cell].tall as usize);
                let tall = if tall == 0 { sheet.rows.len() - row } else { tall.min(sheet.rows.len() - row) };
                if busy.len() < col + wide {
                    busy.resize(col + wide, 0);
                }
                busy[col..col + wide].fill(row + tall);
                sheet.spots.push(Spot { at: cell, row, col, wide, tall });
                col += wide;
            }
        }
        sheet.cols = busy.len();
        // Общие линии соседних ячеек рисует одна из них.
        let collapse = self[at].style.is(p::border_collapse, w::collapse);
        for spot in &sheet.spots {
            let mut hide = [false; 4];
            if collapse {
                let near = |row: usize, col: usize, side: usize| sheet.spots.iter().any(|other| (other.row..other.row + other.tall).contains(&row) && (other.col..other.col + other.wide).contains(&col) && self[other.at].style.border(side) > 0.0);
                hide[TOP] = spot.row > 0 && near(spot.row - 1, spot.col, BOTTOM);
                hide[LEFT] = spot.col > 0 && near(spot.row, spot.col - 1, RIGHT);
            }
            if self[spot.at].hide != hide {
                self[spot.at].hide = hide;
                self[spot.at].dirty = true;
                self[spot.at].range.0 = Maybe::NONE;
            }
        }
        sheet
    }
    fn table_gap(&self, at: At) -> (f32, f32) {
        let style = &self[at].style;
        if style.is(p::border_collapse, w::collapse) {
            return (0.0, 0.0);
        }
        let parts = style.get(p::border_spacing).parts();
        let one = parts.first().and_then(|val| val.length(0.0)).unwrap_or(0.0);
        (one, parts.get(1).and_then(|val| val.length(0.0)).unwrap_or(one))
    }
    fn wants(&mut self, sheet: &Sheet, gap: f32) -> Vec<Wants> {
        let mut cols = alloc::vec![Wants::default(); sheet.cols];
        for (col, mark) in cols.iter_mut().zip(&sheet.marks) {
            let val = self[*mark].style.get(p::width).clone();
            if let Val::Dim(number, crate::css::value::Unit::Percent) = val {
                col.percent = number;
            } else if let Some(size) = val.length(0.0) {
                (col.fixed, col.low, col.high) = (Some(size), 0.0, size);
            }
        }
        let mut spots = sheet.spots.clone();
        js::order::sort_by_key(&mut spots, |spot| spot.wide);
        for spot in spots {
            // Ячейка уже своего самого длинного слова не бывает, даже если автор назвал меньше.
            let bare = self.measure_content(spot.at);
            let (low, high) = self.measure(spot.at);
            let (low, high) = (low.max(bare), high.max(bare));
            let named = self[spot.at].style.get(p::width).clone();
            let range = &mut cols[spot.col..spot.col + spot.wide];
            if let [col] = range {
                (col.low, col.high) = (col.low.max(if named.length(0.0).is_some() && !named.has_percent() { high } else { low }), col.high.max(high));
                match named {
                    Val::Dim(number, crate::css::value::Unit::Percent) => col.percent = col.percent.max(number),
                    val if val.length(0.0).is_some() && !val.has_percent() => col.fixed = Some(col.fixed.unwrap_or(0.0).max(high)),
                    _ => {}
                }
                continue;
            }
            let gaps = gap * (range.len() - 1) as f32;
            let (lows, highs) = (range.iter().map(|col| col.low).sum::<f32>() + gaps, range.iter().map(|col| col.high).sum::<f32>() + gaps);
            let count = range.len() as f32;
            let highs_only = highs - gaps;
            for col in range.iter_mut() {
                let share = if highs_only > 0.0 { col.high / highs_only } else { 1.0 / count };
                col.low += (low - lows).max(0.0) * share;
                col.high = (col.high + (high - highs).max(0.0) * share).max(col.low);
            }
            if let Val::Dim(number, crate::css::value::Unit::Percent) = named {
                let free = range.iter().filter(|col| col.percent == 0.0).count();
                let rest = number - range.iter().map(|col| col.percent).sum::<f32>();
                if rest > 0.0 && free > 0 {
                    range.iter_mut().filter(|col| col.percent == 0.0).for_each(|col| col.percent = rest / free as f32);
                }
            }
        }
        cols
    }
    pub(super) fn table_range(&mut self, at: At) -> (f32, f32) {
        let sheet = self.sheet(at);
        let gap = self.table_gap(at).0;
        let cols = self.wants(&sheet, gap);
        let gaps = gap * (cols.len() + 1) as f32;
        let low = cols.iter().map(|col| col.low).sum::<f32>() + if cols.is_empty() { 0.0 } else { gaps };
        let mut high = cols.iter().map(|col| col.high.max(col.low)).sum::<f32>() + if cols.is_empty() { 0.0 } else { gaps };
        // Столбец в 20 % хочет 100 точек — значит, вся таблица хочет 500.
        for col in cols.iter().filter(|col| col.percent > 0.0) {
            high = high.max((col.high * 100.0 / col.percent).min(100_000.0) + gaps);
        }
        let caption = sheet.captions.iter().map(|caption| self.measure_outer(*caption).0).fold(0.0, f32::max);
        (low.max(caption), high.max(caption))
    }
    /// Поделить ширину таблицы между столбцами.
    fn widths(&mut self, at: At, sheet: &Sheet, gap: f32, room: f32) -> Vec<f32> {
        let fixed = self[at].style.is(p::table_layout, w::fixed) && !self[at].style.is(p::width, w::auto);
        if fixed {
            // Ширину решает первая строка, остальные подчиняются: содержимое не измеряется вовсе.
            let mut sizes: Vec<Option<f32>> = alloc::vec![None; sheet.cols];
            for (size, mark) in sizes.iter_mut().zip(&sheet.marks) {
                *size = self[*mark].style.length(p::width, room);
            }
            for spot in sheet.spots.iter().filter(|spot| spot.row == 0) {
                self.edges(spot.at, room);
                if let Some(wide) = self.given(spot.at, p::width, Some(room), true) {
                    let each = (wide - gap * (spot.wide - 1) as f32) / spot.wide as f32;
                    sizes[spot.col..spot.col + spot.wide].iter_mut().for_each(|size| *size = size.or(Some(each)));
                }
            }
            let known: f32 = sizes.iter().flatten().sum();
            let free = sizes.iter().filter(|size| size.is_none()).count();
            if free > 0 {
                let each = (room - known).max(0.0) / free as f32;
                return sizes.into_iter().map(|size| size.unwrap_or(each)).collect();
            }
            let factor = if known > 0.0 { (room / known).max(1.0) } else { 0.0 };
            return sizes.into_iter().map(|size| size.unwrap_or(0.0) * factor).collect();
        }
        let cols = self.wants(sheet, gap);
        let lows: f32 = cols.iter().map(|col| col.low).sum();
        if room <= lows {
            return cols.iter().map(|col| col.low).collect();
        }
        // Чего хочет каждый: доля, названная ширина или строка целиком.
        let hope: Vec<f32> = cols.iter().map(|col| if col.percent > 0.0 { (room * col.percent / 100.0).max(col.low) } else { col.fixed.unwrap_or(col.high).max(col.low) }).collect();
        let sum: f32 = hope.iter().sum();
        if sum >= room {
            // Каждый отдаёт часть того, что сверх самого необходимого. Доли уступают последними.
            let firm: f32 = cols.iter().zip(&hope).map(|(col, hope)| if col.percent > 0.0 { *hope } else { col.low }).sum();
            if firm <= room {
                let soft: f32 = cols.iter().zip(&hope).filter(|(col, _)| col.percent == 0.0).map(|(col, hope)| hope - col.low).sum();
                let part = if soft > 0.0 { (room - firm) / soft } else { 0.0 };
                return cols.iter().zip(&hope).map(|(col, hope)| if col.percent > 0.0 { *hope } else { col.low + (hope - col.low) * part }).collect();
            }
            let spare: f32 = cols.iter().zip(&hope).map(|(col, hope)| hope - col.low).sum();
            let part = if spare > 0.0 { (room - lows) / spare } else { 0.0 };
            return cols.iter().zip(&hope).map(|(col, hope)| col.low + (hope - col.low) * part).collect();
        }
        // Лишнее достаётся столбцам без названной ширины, по их величине; нет таких — названным, потом долям.
        let rest = room - sum;
        let free = |col: &Wants| col.percent == 0.0 && col.fixed.is_none();
        let named = |col: &Wants| col.percent == 0.0 && col.fixed.is_some();
        let kinds: [&dyn Fn(&Wants) -> bool; 3] = [&free, &named, &|_| true];
        for kind in kinds {
            let all: f32 = cols.iter().zip(&hope).filter(|(col, _)| kind(col)).map(|(_, hope)| hope).sum();
            let count = cols.iter().filter(|col| kind(col)).count();
            if count > 0 {
                return cols.iter().zip(&hope).map(|(col, hope)| if kind(col) { hope + if all > 0.0 { rest * hope / all } else { rest / count as f32 } } else { *hope }).collect();
            }
        }
        hope
    }
    pub(super) fn table(&mut self, at: At, inside: Inside) -> f32 {
        let sheet = self.sheet(at);
        let (left, top) = (self[at].inner_x(), self[at].inner_y());
        let gap = self.table_gap(at);
        let mut y = top;
        let lower: Vec<At> = sheet.captions.iter().copied().filter(|caption| self[*caption].style.is(p::caption_side, w::bottom)).collect();
        for caption in sheet.captions.iter().filter(|caption| !lower.contains(caption)) {
            y = self.caption(*caption, left, y, inside.w);
        }
        if sheet.cols > 0 {
            let room = inside.w - gap.0 * (sheet.cols + 1) as f32;
            let widths = self.widths(at, &sheet, gap.0, room.max(0.0));
            let mut xs = Vec::with_capacity(widths.len() + 1);
            let mut x = gap.0;
            for wide in &widths {
                xs.push(x);
                x += wide + gap.0;
            }
            let wide_of = |spot: &Spot| widths[spot.col..spot.col + spot.wide].iter().sum::<f32>() + gap.0 * (spot.wide - 1) as f32;
            // Высота строк: по самой высокой ячейке, потом — ячейки в несколько строк.
            let mut highs: Vec<f32> = Vec::with_capacity(sheet.rows.len());
            let mut bases: Vec<f32> = alloc::vec![0.0; sheet.rows.len()];
            for (row, _) in &sheet.rows {
                let named = self[*row].style.length(p::height, inside.h.unwrap_or(0.0)).unwrap_or(0.0);
                highs.push(named);
            }
            let mut below: Vec<f32> = alloc::vec![0.0; sheet.rows.len()];
            let mut natural: Vec<(f32, f32)> = Vec::with_capacity(sheet.spots.len());
            for spot in &sheet.spots {
                let space = Space { width: inside.w, height: None, fixed_w: Some(wide_of(spot)), ..Space::default() };
                let (_, high) = self.size(spot.at, space);
                let mut base = 0.0;
                if self.is_on_base(spot.at) {
                    self.layout(spot.at, space);
                    base = self[spot.at].first_base.get().unwrap_or(high) - self[spot.at].sink;
                    bases[spot.row] = bases[spot.row].max(base);
                    if spot.tall == 1 {
                        below[spot.row] = below[spot.row].max(high - base);
                    }
                }
                natural.push((high, base));
                if spot.tall == 1 {
                    highs[spot.row] = highs[spot.row].max(high);
                }
            }
            for (row, high) in highs.iter_mut().enumerate() {
                *high = high.max(bases[row] + below[row]);
            }
            for (spot, (high, _)) in sheet.spots.iter().zip(&natural).filter(|(spot, _)| spot.tall > 1) {
                let range = &mut highs[spot.row..spot.row + spot.tall];
                let have: f32 = range.iter().sum::<f32>() + gap.1 * (spot.tall - 1) as f32;
                if *high > have {
                    let count = range.len() as f32;
                    let sum: f32 = range.iter().sum();
                    range.iter_mut().for_each(|row| *row += (high - have) * if sum > 0.0 { *row / sum } else { 1.0 / count });
                }
            }
            // Таблице назвали высоту больше: лишнее делят строки.
            let sum: f32 = highs.iter().sum();
            let want = inside.h.unwrap_or(inside.low) - gap.1 * (highs.len() + 1) as f32 - (y - top);
            if want > sum && !highs.is_empty() {
                let count = highs.len() as f32;
                highs.iter_mut().for_each(|row| *row += (want - sum) * if sum > 0.0 { *row / sum } else { 1.0 / count });
            }
            let mut ys = Vec::with_capacity(highs.len());
            let mut line = y + gap.1;
            for high in &highs {
                ys.push(line);
                line += high + gap.1;
            }
            // Группы и строки: их рамок не видно, но фон у них бывает.
            let wide = x - gap.0 * 2.0;
            for (index, (row, group)) in sheet.rows.iter().enumerate() {
                let (mut from_x, mut from_y) = (left + gap.0, ys[index]);
                if *group != 0 {
                    let first = sheet.rows.iter().position(|other| other.1 == *group).unwrap_or(0);
                    let last = sheet.rows.iter().rposition(|other| other.1 == *group).unwrap_or(0);
                    self.settle(*group, inside.w);
                    let bx = &mut self[*group];
                    (bx.x, bx.y, bx.w, bx.h) = (left + gap.0, ys[first], wide, ys[last] + highs[last] - ys[first]);
                    (from_x, from_y) = (0.0, ys[index] - ys[first]);
                }
                self.settle(*row, inside.w);
                let bx = &mut self[*row];
                (bx.x, bx.y, bx.w, bx.h) = (from_x, from_y, wide, highs[index]);
            }
            for (spot, (_, base)) in sheet.spots.iter().zip(&natural) {
                let high = highs[spot.row..spot.row + spot.tall].iter().sum::<f32>() + gap.1 * (spot.tall - 1) as f32;
                let space = Space { width: inside.w, height: None, fixed_w: Some(wide_of(spot)), fixed_h: Some(high), ..Space::default() };
                self.layout(spot.at, space);
                if self.is_on_base(spot.at) {
                    self.sink(spot.at, bases[spot.row] - base);
                }
                (self[spot.at].x, self[spot.at].y) = (xs[spot.col] - gap.0, 0.0);
            }
            if let Some(high) = highs.first() {
                let base = ys[0] + if bases[0] > 0.0 { bases[0] } else { *high };
                self[at].first_base = Some(base).into();
                self[at].last_base = Some(base).into();
            }
            y = line;
        }
        for caption in lower {
            y = self.caption(caption, left, y, inside.w);
        }
        y - top
    }
    fn is_on_base(&self, cell: At) -> bool {
        !matches!(self[cell].style.word(p::vertical_align), w::middle | w::top | w::bottom)
    }
    /// Строка и группа сами ничего не раскладывают: это сделала таблица.
    fn settle(&mut self, at: At, width: f32) {
        self.edges(at, width);
        self[at].dirty = false;
    }
    fn caption(&mut self, caption: At, left: f32, y: f32, width: f32) -> f32 {
        self.layout(caption, Space { width, ..Space::default() });
        let bx = &mut self[caption];
        (bx.x, bx.y) = (left + bx.margin[LEFT], y + bx.margin[TOP]);
        y + bx.outer_h()
    }
}
