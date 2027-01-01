//! Сетка: `display: grid`.
//!
//! Сначала предметы получают клетки: кому место названо — туда, остальным — первые свободные. Потом считаются ДОРОЖКИ (столбцы, за ними
//! строки): у одних размер назван, другие растут до размера своего содержимого, а `1fr`, `2fr` делят между собой всё, что осталось.
use super::{
    block::Inside,
    flex::{last_word, spread},
    *,
};
use crate::css::value::Unit;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Breadth {
    Size(f32),
    /// Доля свободного места.
    Part(f32),
    Auto,
    Min,
    Max,
    /// Как `Max`, но не больше названного.
    Fit(f32),
}
#[derive(Clone, Copy, Debug)]
struct Track {
    low: Breadth,
    high: Breadth,
    size: f32,
    limit: f32,
    /// Дорожка из `auto-fit`: пустая исчезает вместе с промежутком.
    fold: bool,
}
impl Track {
    fn new(low: Breadth, high: Breadth) -> Track {
        Track { low, high, size: 0.0, limit: 0.0, fold: false }
    }
}
/// Предмет и его клетки: с какой по какую (не включая).
#[derive(Clone, Copy, Debug)]
struct Cell {
    at: At,
    col: (i32, i32),
    row: (i32, i32),
}
/// Чего ждать от предмета: сколько ему нужно по-хорошему или самое меньшее.
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Real,
    Least,
    Most,
}
fn breadth(val: &Val, base: Option<f32>) -> Breadth {
    match val {
        Val::Word(w::min_content) => Breadth::Min,
        Val::Word(w::max_content) => Breadth::Max,
        Val::Word(_) => Breadth::Auto,
        Val::Dim(number, Unit::Fr) => Breadth::Part(number.max(0.0)),
        val if val.has_percent() && base.is_none() => Breadth::Auto,
        val => val.length(base.unwrap_or(0.0)).map_or(Breadth::Auto, |size| Breadth::Size(size.max(0.0))),
    }
}
fn track(val: &Val, base: Option<f32>) -> Track {
    if let Val::Func(func) = val {
        let args: Vec<&Val> = func.args.iter().filter(|arg| !matches!(arg, Val::Sign(_))).collect();
        match (func.name, &args[..]) {
            (w::minmax, [low, high]) => {
                let low = match breadth(low, base) {
                    Breadth::Part(_) => Breadth::Auto,
                    low => low,
                };
                return Track::new(low, breadth(high, base));
            }
            (w::fit_content, [most]) => {
                return Track::new(Breadth::Auto, match breadth(most, base) {
                    Breadth::Size(most) => Breadth::Fit(most),
                    _ => Breadth::Max,
                });
            }
            _ => {}
        }
    }
    let one = breadth(val, base);
    Track::new(if matches!(one, Breadth::Part(_)) { Breadth::Auto } else { one }, one)
}
/// Дорожки из `grid-template-…` и имена линий между ними.
#[derive(Default)]
struct Plan {
    tracks: Vec<Track>,
    names: Vec<(String, i32)>,
}
fn name_of(val: &Val) -> Option<&str> {
    match val {
        Val::Name(name) => Some(name),
        Val::Word(word) => Some(word.text()),
        _ => None,
    }
}
impl Plan {
    fn add(&mut self, vals: &[Val], base: Option<f32>, gap: f32, room: Option<f32>) {
        for val in vals {
            match val {
                Val::Func(func) if func.name == w::line_names => {
                    let line = self.tracks.len() as i32;
                    self.names.extend(func.args.iter().filter_map(name_of).map(|name| (name.into(), line)));
                }
                Val::Func(func) if func.name == w::repeat => {
                    let Some(comma) = func.args.iter().position(|arg| matches!(arg, Val::Sign(_))) else { continue };
                    let inner = &func.args[comma + 1..];
                    let flexible = matches!(func.args[0], Val::Word(w::auto_fill | w::auto_fit));
                    let count = if flexible {
                        // Столько повторов, сколько поместится целиком.
                        let mut one = Plan::default();
                        one.add(inner, base, gap, None);
                        let size: f32 = one.tracks.iter().map(|track| fixed_size(track) + gap).sum();
                        let others: f32 = vals.iter().filter(|other| *other != val).map(|other| { let mut plan = Plan::default(); plan.add(core::slice::from_ref(other), base, gap, None); plan.tracks.iter().map(|track| fixed_size(track) + gap).sum::<f32>() }).sum();
                        match room {
                            Some(room) if size > 0.0 => (((room - others + gap + 0.01) / size) as i32).max(1),
                            _ => 1,
                        }
                    } else {
                        func.args[0].number().unwrap_or(1.0) as i32
                    };
                    for _ in 0..count.clamp(0, 1000) {
                        let from = self.tracks.len();
                        self.add(inner, base, gap, None);
                        if func.args[0].is(w::auto_fit) {
                            self.tracks[from..].iter_mut().for_each(|track| track.fold = true);
                        }
                    }
                }
                Val::Word(w::none | w::subgrid | w::masonry) | Val::Sign(_) => {}
                val => self.tracks.push(track(val, base)),
            }
        }
    }
}
fn fixed_size(track: &Track) -> f32 {
    match (track.low, track.high) {
        (_, Breadth::Size(high)) => match track.low {
            Breadth::Size(low) => high.max(low),
            _ => high,
        },
        (Breadth::Size(low), _) => low,
        _ => 0.0,
    }
}
/// Куда предмет попросился по одной оси.
#[derive(Clone, Copy, Debug)]
struct Wish {
    from: Option<i32>,
    span: i32,
}
/// Одна граница: `3`, `-1`, `span 2`, `имя`.
enum Bound {
    Auto,
    Line(i32),
    Span(i32),
    Name(String, i32, bool),
}
fn bound(val: &Val) -> Bound {
    let parts = val.parts();
    let number = parts.iter().find_map(Val::number).map(|number| number as i32);
    let spans = parts.iter().any(|part| part.is(w::span));
    let name = parts.iter().filter(|part| !part.is(w::span) && !part.is(w::auto)).find_map(name_of);
    match (name, number) {
        (Some(name), number) => Bound::Name(name.into(), number.unwrap_or(1), spans),
        (None, Some(number)) if spans => Bound::Span(number.max(1)),
        (None, Some(number)) if number != 0 => Bound::Line(number),
        _ if spans => Bound::Span(1),
        _ => Bound::Auto,
    }
}
fn wish(from: &Val, to: &Val, names: &[(String, i32)], count: i32) -> Wish {
    let find = |bound: Bound, end: bool| -> Bound {
        let Bound::Name(name, number, spans) = bound else { return bound };
        if spans {
            return Bound::Span(1);
        }
        // Область `menu` сама называет свои линии `menu-start` и `menu-end`.
        let side = alloc::format!("{name}-{}", if end { "end" } else { "start" });
        let line = names.iter().find(|one| one.0 == side).or_else(|| names.iter().filter(|one| one.0 == name).nth((number.max(1) - 1) as usize));
        line.map_or(Bound::Auto, |line| Bound::Line(line.1 + 1))
    };
    // Отрицательные номера считаются с конца названных дорожек.
    let line = |number: i32| if number > 0 { number - 1 } else { count + 1 + number };
    match (find(bound(from), false), find(bound(to), true)) {
        (Bound::Line(from), Bound::Line(to)) => {
            let (from, to) = (line(from), line(to));
            let (from, to) = if from == to { (from, from + 1) } else { (from.min(to), from.max(to)) };
            Wish { from: Some(from), span: to - from }
        }
        (Bound::Line(from), Bound::Span(span)) => Wish { from: Some(line(from)), span },
        (Bound::Line(from), _) => Wish { from: Some(line(from)), span: 1 },
        (Bound::Span(span), Bound::Line(to)) => Wish { from: Some(line(to) - span), span },
        (_, Bound::Line(to)) => Wish { from: Some(line(to) - 1), span: 1 },
        (Bound::Span(span), _) | (_, Bound::Span(span)) => Wish { from: None, span },
        _ => Wish { from: None, span: 1 },
    }
}
/// Какие клетки уже заняты.
#[derive(Default)]
struct Board(Vec<Vec<bool>>);
impl Board {
    fn is_free(&self, across: (i32, i32), down: (i32, i32)) -> bool {
        (down.0..down.1).all(|row| self.0.get(row as usize).is_none_or(|cells| (across.0..across.1).all(|col| !cells.get(col as usize).copied().unwrap_or(false))))
    }
    fn take(&mut self, across: (i32, i32), down: (i32, i32)) {
        for row in down.0..down.1 {
            if self.0.len() <= row as usize {
                self.0.resize(row as usize + 1, Vec::new());
            }
            let cells = &mut self.0[row as usize];
            if cells.len() < across.1 as usize {
                cells.resize(across.1 as usize, false);
            }
            cells[across.0 as usize..across.1 as usize].fill(true);
        }
    }
}
/// Разметка сетки: дорожки и предметы на своих клетках.
struct Map {
    cols: Vec<Track>,
    rows: Vec<Track>,
    cells: Vec<Cell>,
    gaps: (f32, f32),
}
impl Layout {
    fn map(&mut self, at: At, width: Option<f32>, height: Option<f32>) -> Map {
        let style = self[at].style.clone();
        let gaps = (self.gap(at, p::column_gap, width.unwrap_or(0.0)), self.gap(at, p::row_gap, height.unwrap_or(0.0)));
        let (mut cols, mut rows) = (Plan::default(), Plan::default());
        cols.add(style.get(p::grid_template_columns).parts(), width, gaps.0, width);
        rows.add(style.get(p::grid_template_rows).parts(), height, gaps.1, height);
        // Области, нарисованные буквами: "head head" "menu page".
        let mut areas: Vec<(String, [i32; 4])> = Vec::new();
        let (mut wide, mut tall) = (0, 0);
        for (row, line) in style.get(p::grid_template_areas).parts().iter().filter_map(|part| if let Val::Text(line) = part { Some(line) } else { None }).enumerate() {
            tall = row as i32 + 1;
            for (col, name) in line.split_ascii_whitespace().enumerate() {
                let (row, col) = (row as i32, col as i32);
                wide = wide.max(col + 1);
                if name.bytes().all(|byte| byte == b'.') {
                    continue;
                }
                match areas.iter_mut().find(|area| area.0 == name) {
                    Some((_, area)) => *area = [area[0].min(row), area[1].min(col), area[2].max(row + 1), area[3].max(col + 1)],
                    None => areas.push((name.into(), [row, col, row + 1, col + 1])),
                }
            }
        }
        for (name, area) in &areas {
            rows.names.push((alloc::format!("{name}-start"), area[0]));
            rows.names.push((alloc::format!("{name}-end"), area[2]));
            cols.names.push((alloc::format!("{name}-start"), area[1]));
            cols.names.push((alloc::format!("{name}-end"), area[3]));
        }
        let auto = |prop: Prop, base: Option<f32>| -> Vec<Track> { style.get(prop).parts().iter().map(|val| track(val, base)).collect() };
        let (auto_cols, auto_rows) = (auto(p::grid_auto_columns, width), auto(p::grid_auto_rows, height));
        let next = |list: &[Track], index: usize| list.get(index % list.len().max(1)).copied().unwrap_or(Track::new(Breadth::Auto, Breadth::Auto));
        while (cols.tracks.len() as i32) < wide {
            cols.tracks.push(next(&auto_cols, 0));
        }
        while (rows.tracks.len() as i32) < tall {
            rows.tracks.push(next(&auto_rows, 0));
        }
        let named = (cols.tracks.len() as i32, rows.tracks.len() as i32);
        let flow = style.get(p::grid_auto_flow).parts();
        let by_column = flow.iter().any(|part| part.is(w::column));
        let dense = flow.iter().any(|part| part.is(w::dense));
        // Пожелания. Главная ось — та, вдоль которой заполняем: обычно строки слева направо.
        let kids = self.in_order(at);
        let mut wishes: Vec<(At, Wish, Wish)> = kids
            .iter()
            .map(|kid| {
                let own = &self[*kid].style;
                let col = wish(own.get(p::grid_column_start), own.get(p::grid_column_end), &cols.names, named.0);
                let row = wish(own.get(p::grid_row_start), own.get(p::grid_row_end), &rows.names, named.1);
                if by_column { (*kid, row, col) } else { (*kid, col, row) }
            })
            .collect();
        // Линии левее первой: сдвинуть всё, чтобы счёт шёл от нуля.
        let least = |pick: fn(&(At, Wish, Wish)) -> Wish| wishes.iter().filter_map(|one| pick(one).from).min().unwrap_or(0).min(0);
        let shift = (least(|one| one.1), least(|one| one.2));
        for one in &mut wishes {
            one.1.from = one.1.from.map(|from| from - shift.0);
            one.2.from = one.2.from.map(|from| from - shift.1);
        }
        let named_main = if by_column { named.1 - shift.0 } else { named.0 - shift.0 };
        let most = wishes.iter().map(|one| one.1.from.unwrap_or(0) + one.1.span).max().unwrap_or(1);
        let line = named_main.max(most).max(1);
        let mut board = Board::default();
        let mut places: Vec<((i32, i32), (i32, i32))> = alloc::vec![((0, 0), (0, 0)); wishes.len()];
        // Сначала те, у кого названо всё, потом закреплённые за своей строкой, потом остальные по порядку.
        for (index, (_, main, cross)) in wishes.iter().enumerate() {
            if let (Some(m), Some(c)) = (main.from, cross.from) {
                places[index] = ((m, m + main.span), (c, c + cross.span));
                board.take(places[index].0, places[index].1);
            }
        }
        for (index, (_, main, cross)) in wishes.iter().enumerate() {
            if let (None, Some(c)) = (main.from, cross.from) {
                let down = (c, c + cross.span);
                let m = (0..).find(|m| board.is_free((*m, m + main.span), down)).unwrap_or(0);
                places[index] = ((m, m + main.span), down);
                board.take(places[index].0, places[index].1);
            }
        }
        let line = line.max(places.iter().map(|place| place.0.1).max().unwrap_or(0));
        let mut cursor = (0, 0);
        for (index, (_, main, cross)) in wishes.iter().enumerate() {
            if cross.from.is_some() {
                continue;
            }
            if dense {
                cursor = (0, 0);
            }
            if let Some(m) = main.from {
                if m < cursor.0 {
                    cursor.1 += 1;
                }
                cursor.0 = m;
                while !board.is_free((m, m + main.span), (cursor.1, cursor.1 + cross.span)) {
                    cursor.1 += 1;
                }
            } else {
                while cursor.0 + main.span > line && cursor.0 > 0 || !board.is_free((cursor.0, cursor.0 + main.span), (cursor.1, cursor.1 + cross.span)) {
                    cursor.0 += 1;
                    if cursor.0 + main.span > line {
                        cursor = (0, cursor.1 + 1);
                    }
                }
            }
            places[index] = ((cursor.0, cursor.0 + main.span), (cursor.1, cursor.1 + cross.span));
            board.take(places[index].0, places[index].1);
        }
        let cells: Vec<Cell> = wishes.iter().zip(&places).map(|(one, place)| if by_column { Cell { at: one.0, col: place.1, row: place.0 } } else { Cell { at: one.0, col: place.0, row: place.1 } }).collect();
        // Дорожки, которых никто не называл: слева от названных и после них.
        let before = if by_column { (-shift.1, -shift.0) } else { (-shift.0, -shift.1) };
        let fill = |list: &mut Vec<Track>, auto: &[Track], before: i32, need: i32| {
            for index in 0..before {
                list.insert(0, next(auto, auto.len().max(1) * 1000 - 1 - index as usize));
            }
            let mut index = 0;
            while (list.len() as i32) < need {
                list.push(next(auto, index));
                index += 1;
            }
        };
        fill(&mut cols.tracks, &auto_cols, before.0, cells.iter().map(|cell| cell.col.1).max().unwrap_or(0));
        fill(&mut rows.tracks, &auto_rows, before.1, cells.iter().map(|cell| cell.row.1).max().unwrap_or(0));
        let empty = |list: &mut [Track], used: &dyn Fn(i32) -> bool| {
            for (index, track) in list.iter_mut().enumerate().filter(|one| one.1.fold) {
                if used(index as i32) {
                    track.fold = false;
                } else {
                    *track = Track { fold: true, ..Track::new(Breadth::Size(0.0), Breadth::Size(0.0)) };
                }
            }
        };
        empty(&mut cols.tracks, &|index| cells.iter().any(|cell| cell.col.0 <= index && index < cell.col.1));
        empty(&mut rows.tracks, &|index| cells.iter().any(|cell| cell.row.0 <= index && index < cell.row.1));
        Map { cols: cols.tracks, rows: rows.tracks, cells, gaps }
    }
    /// Посчитать размеры дорожек одной оси.
    #[allow(clippy::too_many_arguments)]
    fn tracks(&mut self, tracks: &mut [Track], items: &[(At, (i32, i32))], gap: f32, room: Option<f32>, mode: Mode, stretch: bool, least: f32, need: &mut dyn FnMut(&mut Layout, At) -> (f32, f32)) {
        for track in tracks.iter_mut() {
            track.size = if let Breadth::Size(size) = track.low { size } else { 0.0 };
            track.limit = match track.high {
                Breadth::Size(size) => size.max(track.size),
                _ => f32::INFINITY,
            };
        }
        // Дорожки по содержимому: сначала предметы в одну клетку, потом те, что занимают несколько.
        let grows = |track: &Track| !matches!(track.low, Breadth::Size(_)) || !matches!(track.high, Breadth::Size(_) | Breadth::Part(_));
        let mut sorted: Vec<(At, (i32, i32))> = items.iter().copied().filter(|item| tracks[item.1.0 as usize..item.1.1 as usize].iter().any(grows)).collect();
        js::order::sort_by_key(&mut sorted, |item| item.1.1 - item.1.0);
        for (at, (from, to)) in sorted {
            let (low, high) = need(self, at);
            let range = &mut tracks[from as usize..to as usize];
            let gaps = gap * (range.iter().filter(|track| !track.fold).count().max(1) - 1) as f32;
            let parts = range.iter().any(|track| matches!(track.high, Breadth::Part(_)));
            // Наименьшие размеры.
            let wants = |track: &Track| match track.low {
                Breadth::Size(_) => None,
                Breadth::Max => Some(high),
                Breadth::Auto if mode == Mode::Most => Some(high),
                _ => Some(low),
            };
            let want = range.iter().filter_map(wants).fold(0.0, f32::max);
            let have: f32 = range.iter().map(|track| track.size).sum::<f32>() + gaps;
            if want > have {
                // Предмет поверх долей: прибавку получают только доли.
                let takes = |track: &Track| !matches!(track.low, Breadth::Size(_)) && (!parts || matches!(track.high, Breadth::Part(_)));
                let all: f32 = range.iter().filter(|track| takes(track)).map(|track| if let Breadth::Part(part) = track.high { part } else { 1.0 }).sum();
                let extra = want - have;
                for track in range.iter_mut().filter(|track| takes(track)) {
                    let share = if let Breadth::Part(part) = track.high { part } else { 1.0 };
                    track.size += if all > 0.0 { extra * share / all } else { 0.0 };
                    track.limit = track.limit.max(track.size);
                }
            }
            if parts {
                continue;
            }
            // Наибольшие: до них дорожка дорастёт, если останется место.
            let count = range.iter().filter(|track| !matches!(track.high, Breadth::Size(_))).count();
            if count > 0 {
                let known: f32 = range.iter().map(|track| if track.limit.is_finite() { track.limit } else { track.size }).sum::<f32>() + gaps;
                for track in range.iter_mut().filter(|track| !matches!(track.high, Breadth::Size(_))) {
                    let want = if track.high == Breadth::Min { low } else { high };
                    let now = if track.limit.is_finite() { track.limit } else { track.size };
                    let mut limit = now + (want - known).max(0.0) / count as f32;
                    if let Breadth::Fit(most) = track.high {
                        limit = limit.min(most.max(track.size));
                    }
                    track.limit = limit.max(track.size);
                }
            }
        }
        for track in tracks.iter_mut() {
            if !track.limit.is_finite() || track.limit < track.size {
                track.limit = track.size;
            }
        }
        let gaps = gap * (tracks.iter().filter(|track| !track.fold).count().max(1) - 1) as f32;
        // Раздать свободное место тем, кому есть куда расти.
        let room_now = match (room, mode) {
            (Some(room), _) => Some(room),
            (None, Mode::Least) => Some(0.0),
            (None, _) => None,
        };
        match room_now {
            None => tracks.iter_mut().filter(|track| !matches!(track.high, Breadth::Part(_))).for_each(|track| track.size = track.limit),
            Some(room) => loop {
                let free = room - gaps - tracks.iter().map(|track| track.size).sum::<f32>();
                let count = tracks.iter().filter(|track| track.limit > track.size && !matches!(track.high, Breadth::Part(_))).count();
                if free <= 0.01 || count == 0 {
                    break;
                }
                let each = free / count as f32;
                for track in tracks.iter_mut().filter(|track| track.limit > track.size && !matches!(track.high, Breadth::Part(_))) {
                    track.size = (track.size + each).min(track.limit);
                }
            },
        }
        // Доли делят остаток.
        let part_of = |track: &Track| if let Breadth::Part(part) = track.high { part } else { 0.0 };
        if tracks.iter().any(|track| matches!(track.high, Breadth::Part(_))) {
            let unit = match room_now.filter(|_| mode == Mode::Real) {
                Some(room) => {
                    // Доля меньше своего содержимого выходит из дележа, остальные делят заново.
                    let mut out: Vec<bool> = alloc::vec![false; tracks.len()];
                    loop {
                        let taken: f32 = tracks.iter().zip(&out).filter(|(track, out)| **out || !matches!(track.high, Breadth::Part(_))).map(|(track, _)| track.size).sum();
                        let sum: f32 = tracks.iter().zip(&out).filter(|(_, out)| !**out).map(|(track, _)| part_of(track)).sum();
                        let unit = (room - gaps - taken).max(0.0) / sum.max(1.0);
                        let mut again = false;
                        for (track, out) in tracks.iter().zip(&mut out).filter(|(track, out)| !**out && matches!(track.high, Breadth::Part(_))) {
                            if part_of(track) * unit < track.size - 0.001 {
                                (*out, again) = (true, true);
                            }
                        }
                        if !again {
                            break unit;
                        }
                    }
                }
                None => {
                    let mut unit = tracks.iter().filter(|track| matches!(track.high, Breadth::Part(_))).map(|track| track.size / part_of(track).max(1.0)).fold(0.0, f32::max);
                    if mode != Mode::Least {
                        for (at, (from, to)) in items {
                            let range = &tracks[*from as usize..*to as usize];
                            let sum: f32 = range.iter().map(part_of).sum();
                            if sum > 0.0 {
                                let high = need(self, *at).1;
                                let taken: f32 = range.iter().filter(|track| part_of(track) == 0.0).map(|track| track.size).sum::<f32>() + gap * (to - from - 1) as f32;
                                unit = unit.max((high - taken) / sum.max(1.0));
                            }
                        }
                    }
                    let taken: f32 = tracks.iter().filter(|track| part_of(track) == 0.0).map(|track| track.size).sum();
                    let sum: f32 = tracks.iter().map(part_of).sum();
                    unit.max((least - gaps - taken) / sum.max(1.0))
                }
            };
            for track in tracks.iter_mut().filter(|track| matches!(track.high, Breadth::Part(_))) {
                track.size = track.size.max(part_of(track) * unit);
            }
        }
        // Обычные дорожки растягиваются на всё, что осталось.
        let auto = tracks.iter().filter(|track| track.high == Breadth::Auto && !track.fold).count();
        if stretch && auto > 0 && mode == Mode::Real {
            let free = room.unwrap_or(least) - gaps - tracks.iter().map(|track| track.size).sum::<f32>();
            if free > 0.0 {
                tracks.iter_mut().filter(|track| track.high == Breadth::Auto && !track.fold).for_each(|track| track.size += free / auto as f32);
            }
        }
    }
    pub(super) fn grid(&mut self, at: At, inside: Inside) -> f32 {
        let style = self[at].style.clone();
        let (left, top) = (self[at].inner_x(), self[at].inner_y());
        let mut map = self.map(at, Some(inside.w), inside.h);
        let across: Vec<(At, (i32, i32))> = map.cells.iter().map(|cell| (cell.at, cell.col)).collect();
        let (justify, align) = (last_word(style.get(p::justify_content)), last_word(style.get(p::align_content)));
        let soft = |word: Word| matches!(word, w::normal | w::stretch);
        self.tracks(&mut map.cols, &across, map.gaps.0, Some(inside.w), Mode::Real, soft(justify), 0.0, &mut |layout, kid| layout.cell_range(kid));
        let used: f32 = map.cols.iter().map(|track| track.size).sum::<f32>() + map.gaps.0 * (map.cols.iter().filter(|track| !track.fold).count().max(1) - 1) as f32;
        let xs = lines_of(&map.cols, map.gaps.0, spread(justify, inside.w - used, map.cols.len()));
        // Ширина клеток известна — теперь высота предметов в них.
        let mut spaces: Vec<(At, Space, Word, Word)> = Vec::with_capacity(map.cells.len());
        for cell in &map.cells {
            let wide = (xs[cell.col.1 as usize - 1].1 - xs[cell.col.0 as usize].0).max(0.0);
            let (space, side, down) = self.cell_space(at, cell.at, wide);
            spaces.push((cell.at, space, side, down));
        }
        let down: Vec<(At, (i32, i32))> = map.cells.iter().map(|cell| (cell.at, cell.row)).collect();
        self.tracks(&mut map.rows, &down, map.gaps.1, inside.h, Mode::Real, soft(align), inside.low, &mut |layout, kid| {
            let space = spaces.iter().find(|one| one.0 == kid).map_or(Space::default(), |one| one.1);
            let (_, high) = layout.size(kid, space);
            let high = high + layout[kid].margin[TOP] + layout[kid].margin[BOTTOM];
            let low = if layout[kid].style.is(p::min_height, w::auto) && !layout[kid].clips() { high } else { layout.limits(kid, None, false).0.min(high) };
            // Наименьшая высота: содержимое, которое прокручивается, себе места не требует, но без названной высоты занимает его всё.
            (if inside.h.is_some() { low } else { high }, high)
        });
        let used: f32 = map.rows.iter().map(|track| track.size).sum::<f32>() + map.gaps.1 * (map.rows.iter().filter(|track| !track.fold).count().max(1) - 1) as f32;
        let tall = inside.h.unwrap_or_else(|| used.min(inside.high).max(inside.low));
        let ys = lines_of(&map.rows, map.gaps.1, spread(align, tall - used, map.rows.len()));
        let mut first: Option<(i32, f32)> = None;
        for (cell, (kid, mut space, side, down)) in map.cells.iter().zip(spaces) {
            let (x0, x1) = (xs[cell.col.0 as usize].0, xs[cell.col.1 as usize - 1].1);
            let (y0, y1) = (ys[cell.row.0 as usize].0, ys[cell.row.1 as usize - 1].1);
            let high = (y1 - y0).max(0.0);
            space.height = Some(high);
            let own = self[kid].style.clone();
            let auto = [TOP, RIGHT, BOTTOM, LEFT].map(|side| own.is(props::MARGIN[side], w::auto));
            self.edges(kid, space.width);
            let margins = self[kid].margin[TOP] + self[kid].margin[BOTTOM];
            let image = self[kid].sort == Sort::Image || own.get(p::aspect_ratio).number().is_some();
            if own.is(p::height, w::auto) && !auto[TOP] && !auto[BOTTOM] && (down == w::stretch || down == w::normal && !image) {
                let (low, most) = self.limits(kid, Some(high), false);
                space.fixed_h = Some((high - margins).min(most).max(low));
            }
            self.layout(kid, space);
            let rest = (x1 - x0 - self[kid].outer_w(), high - self[kid].outer_h());
            let place = |word: Word, rest: f32, before: bool, after: bool| match (before, after) {
                (true, true) => rest.max(0.0) / 2.0,
                (true, false) => rest.max(0.0),
                (false, true) => 0.0,
                _ => match word {
                    w::center => rest / 2.0,
                    w::end | w::flex_end | w::self_end | w::right => rest,
                    _ => 0.0,
                },
            };
            let x = x0 + place(side, rest.0, auto[LEFT], auto[RIGHT]) + self[kid].margin[LEFT];
            let y = y0 + place(down, rest.1, auto[TOP], auto[BOTTOM]) + self[kid].margin[TOP];
            (self[kid].x, self[kid].y) = (left + x, top + y);
            if first.is_none_or(|first| cell.row.0 < first.0) {
                first = Some((cell.row.0, self[kid].y + self[kid].first_base.get().unwrap_or(self[kid].h)));
            }
        }
        (self[at].first_base, self[at].last_base) = (first.map(|first| first.1).into(), first.map(|first| first.1).into());
        // Вынутые из потока стоят в углу сетки, если их клетка не названа.
        for index in 0..self[at].kids.len() {
            let kid = self[at].kids[index];
            if self[kid].role == Role::Away {
                self[kid].still = (left, top);
            }
        }
        tall
    }
    /// Место предмета в клетке этой ширины и как он в ней стоит.
    fn cell_space(&mut self, at: At, kid: At, wide: f32) -> (Space, Word, Word) {
        let style = self[kid].style.clone();
        let own = |own: Prop, common: Prop| match last_word(style.get(own)) {
            w::auto => match last_word(self[at].style.get(common)) {
                w::legacy => w::normal,
                word => word,
            },
            word => word,
        };
        let (side, down) = (own(p::justify_self, p::justify_items), own(p::align_self, p::align_items));
        self.edges(kid, wide);
        let image = self[kid].sort == Sort::Image;
        let ratio = style.get(p::aspect_ratio).number().is_some() && !style.is(p::height, w::auto);
        let auto = style.is(p::margin_left, w::auto) || style.is(p::margin_right, w::auto);
        let mut space = Space { width: wide, shrink: true, ..Space::default() };
        if style.is(p::width, w::auto) && !auto && (side == w::stretch || side == w::normal && !image && !ratio) {
            let margins = self[kid].margin[LEFT] + self[kid].margin[RIGHT];
            let (low, high) = self.limits(kid, Some(wide), true);
            space.fixed_w = Some((wide - margins).min(high).max(low));
        }
        (space, side, down)
    }
    /// Сколько ширины просит предмет: самое меньшее и по-хорошему.
    fn cell_range(&mut self, kid: At) -> (f32, f32) {
        let (low, high) = self.measure_outer(kid);
        let style = &self[kid].style;
        // То, что умеет прокручиваться, может сжаться до нуля.
        let soft = !style.is(p::overflow_x, w::visible) && style.is(p::min_width, w::auto) && style.is(p::width, w::auto);
        (if soft { 0.0 } else { low }, high)
    }
    pub(super) fn grid_range(&mut self, at: At) -> (f32, f32) {
        let map = self.map(at, None, None);
        let across: Vec<(At, (i32, i32))> = map.cells.iter().map(|cell| (cell.at, cell.col)).collect();
        let gaps = map.gaps.0 * (map.cols.iter().filter(|track| !track.fold).count().max(1) - 1) as f32;
        let mut sum = |mode: Mode| {
            let mut cols = map.cols.clone();
            self.tracks(&mut cols, &across, map.gaps.0, None, mode, false, 0.0, &mut |layout, kid| if mode == Mode::Least { layout.cell_range(kid) } else { layout.measure_outer(kid) });
            cols.iter().map(|track| track.size).sum::<f32>() + gaps
        };
        (sum(Mode::Least), sum(Mode::Most))
    }
}
/// Начало и конец каждой дорожки.
fn lines_of(tracks: &[Track], gap: f32, (start, step): (f32, f32)) -> Vec<(f32, f32)> {
    let mut at = start;
    tracks
        .iter()
        .map(|track| {
            let from = at;
            at += track.size;
            let to = at;
            if !track.fold {
                at += gap + step;
            }
            (from, to)
        })
        .collect()
}
