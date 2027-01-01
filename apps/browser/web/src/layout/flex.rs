//! Гибкие ряды: `display: flex`.
//!
//! Предметы стоят вдоль ГЛАВНОЙ оси (в ряду — слева направо, в столбце — сверху вниз); другая ось — ПОПЕРЕЧНАЯ. Сначала каждый предмет
//! называет желаемый размер вдоль главной оси. Осталось место — его делят между собой те, у кого `flex-grow`; не хватило — ужимаются
//! те, у кого `flex-shrink`. Кто упёрся в свой наименьший или наибольший размер, выходит из дележа, и остаток делится заново.
use super::{block::Inside, *};

struct Piece {
    at: At,
    /// Желаемый размер, он же в разрешённых границах, и окончательный; всё — вместе с рамкой, без отступов.
    base: f32,
    hope: f32,
    main: f32,
    low: f32,
    high: f32,
    grow: f32,
    shrink: f32,
    /// Рамка и поля вдоль главной оси: они не сжимаются.
    frame: f32,
    /// Отступы вдоль осей и сколько из них `auto`.
    margin: f32,
    side: f32,
    autos: u32,
    cross: f32,
    /// Высота линии букв, если предмет равняют по ней.
    line: Option<f32>,
    done: bool,
}
/// Последнее слово значения: у `safe center` и `first baseline` важно оно.
pub(super) fn last_word(val: &Val) -> Word {
    val.parts().iter().rev().find_map(Val::word).unwrap_or(w::normal)
}
/// Как расставить `count` вещей, если осталось `rest` места: отступ перед первой и добавка к промежуткам.
pub(super) fn spread(word: Word, rest: f32, count: usize) -> (f32, f32) {
    let many = count as f32;
    match word {
        w::center => (rest / 2.0, 0.0),
        w::flex_end | w::end | w::right => (rest, 0.0),
        w::space_between if count > 1 => (0.0, rest.max(0.0) / (many - 1.0)),
        w::space_around if rest > 0.0 => (rest / many / 2.0, rest / many),
        w::space_evenly if rest > 0.0 => (rest / (many + 1.0), rest / (many + 1.0)),
        w::space_around | w::space_evenly => (0.0, 0.0),
        _ => (0.0, 0.0),
    }
}
impl Layout {
    /// Как предмет стоит поперёк: его собственное слово или общее.
    pub(super) fn align_of(&self, at: At, kid: At) -> Word {
        match last_word(self[kid].style.get(p::align_self)) {
            w::auto => last_word(self[at].style.get(p::align_items)),
            word => word,
        }
    }
    fn is_row(&self, at: At) -> bool {
        matches!(self[at].style.word(p::flex_direction), w::row | w::row_reverse)
    }
    /// Дети по порядку `order`; равные — как в странице.
    pub(super) fn in_order(&self, at: At) -> Vec<At> {
        let mut kids: Vec<At> = self[at].kids.iter().copied().filter(|kid| self[*kid].role != Role::Away).collect();
        let order = |kid: &At| self[*kid].style.number(p::order) as i32;
        if kids.iter().any(|kid| order(kid) != 0) {
            js::order::sort_by_key(&mut kids, order);
        }
        kids
    }
    pub(super) fn gap(&self, at: At, prop: Prop, base: f32) -> f32 {
        self[at].style.length(prop, base).unwrap_or(0.0).max(0.0)
    }
    pub(super) fn flex(&mut self, at: At, inside: Inside) -> f32 {
        let style = self[at].style.clone();
        let row = self.is_row(at);
        let (left, top) = (self[at].inner_x(), self[at].inner_y());
        for index in 0..self[at].kids.len() {
            let kid = self[at].kids[index];
            if self[kid].role == Role::Away {
                self[kid].still = (left, top);
            }
        }
        let kids = self.in_order(at);
        let (gap_main, gap_cross) = if row { (p::column_gap, p::row_gap) } else { (p::row_gap, p::column_gap) };
        let tall = inside.h.unwrap_or(0.0);
        let (gap_main, gap_cross) = (self.gap(at, gap_main, if row { inside.w } else { tall }), self.gap(at, gap_cross, if row { tall } else { inside.w }));
        // Место вдоль главной оси: у столбца без названной высоты его столько, сколько попросят.
        let room = if row { Some(inside.w) } else { inside.h };
        let wrap = !style.is(p::flex_wrap, w::nowrap);
        let mut pieces: Vec<Piece> = Vec::with_capacity(kids.len());
        for kid in kids {
            let piece = self.piece(at, kid, row, inside, wrap);
            pieces.push(piece);
        }
        // Ряды: новый начинается, когда следующий предмет не помещается.
        let mut rows: Vec<(usize, usize)> = Vec::new();
        let (mut from, mut used) = (0, 0.0);
        for (index, piece) in pieces.iter().enumerate() {
            let need = piece.hope + piece.margin;
            let limit = room.unwrap_or(if inside.high < f32::MAX { inside.high } else { f32::MAX });
            if wrap && index > from && used + gap_main + need > limit + 0.02 {
                rows.push((from, index));
                (from, used) = (index, 0.0);
            }
            used += need + if index > from { gap_main } else { 0.0 };
        }
        if from < pieces.len() {
            rows.push((from, pieces.len()));
        }
        // Дележ места вдоль главной оси.
        let mut length = room.unwrap_or(0.0);
        for (from, to) in &rows {
            let line = &mut pieces[*from..*to];
            let gaps = gap_main * (line.len() - 1) as f32;
            let sum: f32 = line.iter().map(|piece| piece.hope + piece.margin).sum::<f32>() + gaps;
            let space = room.unwrap_or_else(|| sum.min(inside.high).max(inside.low));
            length = length.max(space);
            share(line, space - gaps, sum - gaps);
        }
        // Поперечные размеры.
        let single = rows.len() == 1 && !wrap;
        let known_cross = if row { inside.h } else { Some(inside.w) };
        let mut lines: Vec<(f32, f32)> = Vec::with_capacity(rows.len());
        for (from, to) in &rows {
            let (mut high, mut above, mut below) = (0.0f32, 0.0f32, 0.0f32);
            for index in *from..*to {
                let (kid, main) = (pieces[index].at, pieces[index].main);
                let align = self.align_of(at, kid);
                let stretch = self.stretches(kid, row, align);
                let cross = if let (true, true, Some(known)) = (single, stretch, known_cross) {
                    let (low, high) = self.limits(kid, if row { inside.h } else { Some(inside.w) }, !row);
                    (known - pieces[index].side).min(high).max(low)
                } else {
                    let space = self.piece_space(row, inside, main, None);
                    let (w, h) = self.size(kid, space);
                    if row { h } else { w }
                };
                pieces[index].cross = cross;
                if row && matches!(align, w::baseline | w::last) {
                    // Предметы, которые равняют по буквам.
                    self.layout(kid, self.piece_space(row, inside, main, None));
                    let base = self[kid].first_base.get().unwrap_or(self[kid].h) + self[kid].margin[TOP];
                    pieces[index].line = Some(base);
                    above = above.max(base);
                    below = below.max(cross + pieces[index].side - base);
                } else {
                    high = high.max(cross + pieces[index].side);
                }
            }
            lines.push((0.0, high.max(above + below)));
        }
        let gaps = gap_cross * lines.len().saturating_sub(1) as f32;
        if single {
            if let Some(line) = lines.first_mut() {
                line.1 = match known_cross {
                    Some(known) => known,
                    None => line.1.min(inside.high).max(inside.low),
                };
            }
        }
        let total: f32 = lines.iter().map(|line| line.1).sum::<f32>() + gaps;
        let cross_size = known_cross.unwrap_or_else(|| total.min(inside.high).max(inside.low));
        let (mut start, mut step) = (0.0, 0.0);
        if !single && !lines.is_empty() {
            let rest = cross_size - total;
            match last_word(style.get(p::align_content)) {
                w::normal | w::stretch => {
                    let extra = rest.max(0.0) / lines.len() as f32;
                    lines.iter_mut().for_each(|line| line.1 += extra);
                }
                word => (start, step) = spread(word, rest, lines.len()),
            }
        }
        let mut cross = start;
        for line in &mut lines {
            line.0 = cross;
            cross += line.1 + gap_cross + step;
        }
        // Всё известно: разложить предметы окончательно и расставить.
        let backwards = matches!(style.word(p::flex_direction), w::row_reverse | w::column_reverse);
        let flipped = style.is(p::flex_wrap, w::wrap_reverse);
        let mut justify = last_word(style.get(p::justify_content));
        if backwards {
            justify = match justify {
                w::start | w::left => w::flex_end,
                w::end | w::right => w::flex_start,
                word => word,
            };
        }
        for ((from, to), (line_at, line_high)) in rows.iter().zip(&lines) {
            let used: f32 = pieces[*from..*to].iter().map(|piece| piece.main + piece.margin).sum::<f32>() + gap_main * (to - from - 1) as f32;
            let rest = length - used;
            let autos: u32 = pieces[*from..*to].iter().map(|piece| piece.autos).sum();
            let each = if autos > 0 { rest.max(0.0) / autos as f32 } else { 0.0 };
            let (mut main, step) = if autos > 0 { (0.0, 0.0) } else { spread(justify, rest, to - from) };
            let above = pieces[*from..*to].iter().filter_map(|piece| piece.line).fold(0.0, f32::max);
            for piece in &pieces[*from..*to] {
                let kid = piece.at;
                let own = self[kid].style.clone();
                let mut align = self.align_of(at, kid);
                let sides = if row { [LEFT, RIGHT, TOP, BOTTOM] } else { [TOP, BOTTOM, LEFT, RIGHT] };
                let auto = sides.map(|side| own.is(props::MARGIN[side], w::auto));
                let mut cross = piece.cross;
                let stretch = self.stretches(kid, row, align) && !auto[2] && !auto[3];
                if stretch {
                    let (low, high) = self.limits(kid, if row { inside.h } else { Some(inside.w) }, !row);
                    cross = (line_high - piece.side).min(high).max(low);
                }
                let space = self.piece_space(row, inside, piece.main, if stretch || !row { Some(cross) } else { None });
                self.layout(kid, space);
                for (index, side) in sides.iter().enumerate().take(2) {
                    if auto[index] {
                        self[kid].margin[*side] = each;
                    }
                }
                let cross_rest = line_high - cross - piece.side;
                if auto[2] || auto[3] {
                    let share = cross_rest.max(0.0) / (auto[2] as u32 + auto[3] as u32) as f32;
                    for index in 2..4 {
                        if auto[index] {
                            self[kid].margin[sides[index]] = share;
                        }
                    }
                    align = w::flex_start;
                }
                if flipped {
                    align = match align {
                        w::flex_start | w::normal | w::stretch => w::flex_end,
                        w::flex_end => w::flex_start,
                        word => word,
                    };
                }
                let offset = match align {
                    w::center => cross_rest / 2.0,
                    w::flex_end | w::end | w::self_end => cross_rest,
                    w::baseline | w::last if row => above - piece.line.unwrap_or(above),
                    _ => 0.0,
                };
                let outer = piece.main + self[kid].margin[sides[0]] + self[kid].margin[sides[1]];
                let along = if backwards { length - main - outer } else { main } + self[kid].margin[sides[0]];
                let line_at = if flipped { cross_size - line_at - line_high } else { *line_at };
                let across = line_at + offset + self[kid].margin[sides[2]];
                let (x, y) = if row { (along, across) } else { (across, along) };
                (self[kid].x, self[kid].y) = (left + x, top + y);
                main += outer + gap_main + step;
            }
        }
        // Линия букв всего ряда — у первого предмета первой строки.
        if let Some((from, to)) = rows.first() {
            let lead = pieces[*from..*to].iter().find(|piece| piece.line.is_some()).unwrap_or(&pieces[*from]).at;
            let base = self[lead].y + self[lead].first_base.get().unwrap_or(self[lead].h);
            (self[at].first_base, self[at].last_base) = (Some(base).into(), Some(base).into());
        }
        if row { cross_size } else { length }
    }
    /// Растягивается ли предмет поперёк: так просит выравнивание, а своего размера у предмета нет.
    fn stretches(&self, kid: At, row: bool, align: Word) -> bool {
        let style = &self[kid].style;
        let (size, before, after) = if row { (p::height, p::margin_top, p::margin_bottom) } else { (p::width, p::margin_left, p::margin_right) };
        matches!(align, w::normal | w::stretch) && style.is(size, w::auto) && !style.is(before, w::auto) && !style.is(after, w::auto)
    }
    fn piece_space(&self, row: bool, inside: Inside, main: f32, cross: Option<f32>) -> Space {
        let (fixed_w, fixed_h) = if row { (Some(main), cross) } else { (cross, Some(main)) };
        Space { width: inside.w, height: inside.h, fixed_w, fixed_h, shrink: true }
    }
    /// Желаемый размер предмета и его границы вдоль главной оси.
    fn piece(&mut self, at: At, kid: At, row: bool, inside: Inside, wrap: bool) -> Piece {
        self.edges(kid, inside.w);
        let style = self[kid].style.clone();
        let base_of = if row { Some(inside.w) } else { inside.h };
        let size = if row { p::width } else { p::height };
        let basis = match style.get(p::flex_basis) {
            Val::Word(w::auto) => self.given(kid, size, base_of, row),
            Val::Word(w::content) => None,
            val if val.has_percent() && base_of.is_none() => None,
            _ => self.given(kid, p::flex_basis, base_of, row),
        };
        // Без названной высоты столбцу нужно знать, сколько займёт содержимое при своей ширине.
        let align = self.align_of(at, kid);
        let content = |layout: &mut Layout| -> f32 {
            if row {
                return layout.measure(kid).1;
            }
            let side = layout[kid].margin[LEFT] + layout[kid].margin[RIGHT];
            let fixed_w = if !wrap && layout.stretches(kid, row, align) {
                let (low, high) = layout.limits(kid, Some(inside.w), true);
                Some((inside.w - side).min(high).max(low))
            } else {
                None
            };
            layout.size(kid, Space { width: inside.w, height: None, fixed_w, fixed_h: None, shrink: true }).1
        };
        let base = match basis {
            Some(basis) => basis,
            None => content(self),
        };
        let (mut low, high) = self.limits(kid, base_of, row);
        let least = if row { p::min_width } else { p::min_height };
        let shows = matches!(style.word(if row { p::overflow_x } else { p::overflow_y }), w::visible | w::clip);
        if style.is(least, w::auto) && shows {
            // Меньше своего содержимого предмет по доброй воле не станет.
            let least = if row { self.measure_content(kid) } else if basis.is_none() { base } else { content(self) };
            let named = self.given(kid, size, base_of, row).unwrap_or(f32::MAX);
            low = low.max(least.min(named).min(high));
        }
        let (margin, side) = {
            let margin = &self[kid].margin;
            let (across, down) = (margin[LEFT] + margin[RIGHT], margin[TOP] + margin[BOTTOM]);
            if row { (across, down) } else { (down, across) }
        };
        let ends = if row { [p::margin_left, p::margin_right] } else { [p::margin_top, p::margin_bottom] };
        let hope = base.min(high).max(low);
        Piece {
            at: kid,
            base,
            hope,
            main: hope,
            low,
            high,
            grow: style.number(p::flex_grow),
            shrink: style.number(p::flex_shrink),
            frame: if row { self[kid].frame_w() } else { self[kid].frame_h() },
            margin,
            side,
            autos: ends.iter().filter(|end| style.is(**end, w::auto)).count() as u32,
            cross: 0.0,
            line: None,
            done: false,
        }
    }
    /// Наименьшая ширина содержимого, что бы ни говорило свойство `width`.
    pub(super) fn measure_content(&mut self, at: At) -> f32 {
        if self[at].style.is(p::width, w::auto) || self[at].sort == Sort::Image {
            return self.measure(at).0;
        }
        let low = match self[at].sort {
            Sort::Flex => self.flex_range(at),
            Sort::Grid => self.grid_range(at),
            Sort::Table => self.table_range(at),
            _ if self[at].inline.is_some() => self.lines_range(at),
            Sort::Block | Sort::Cell => self.stack_range(at),
            _ => return self.measure(at).0,
        };
        low.0 + self[at].frame_w()
    }
    pub(super) fn flex_range(&mut self, at: At) -> (f32, f32) {
        let row = self.is_row(at);
        let gap = self.gap(at, p::column_gap, 0.0);
        let wrap = !self[at].style.is(p::flex_wrap, w::nowrap);
        let (mut low, mut high, mut count) = (0.0f32, 0.0f32, 0);
        for index in 0..self[at].kids.len() {
            let kid = self[at].kids[index];
            if self[kid].role == Role::Away {
                continue;
            }
            let (least, most) = self.measure_outer(kid);
            count += 1;
            if row {
                high += most;
                low = if wrap { low.max(least) } else { low + least };
            } else {
                (low, high) = (low.max(least), high.max(most));
            }
        }
        if row && count > 1 {
            let gaps = gap * (count - 1) as f32;
            high += gaps;
            if !wrap {
                low += gaps;
            }
        }
        (low, high)
    }
}
/// Поделить место между предметами одного ряда. `space` — всё место без промежутков, `sum` — сколько хотят вместе.
fn share(line: &mut [Piece], space: f32, sum: f32) {
    let growing = sum < space;
    for piece in line.iter_mut() {
        let factor = if growing { piece.grow } else { piece.shrink };
        piece.done = factor == 0.0 || if growing { piece.base > piece.hope } else { piece.base < piece.hope };
        piece.main = piece.hope;
    }
    let free = |line: &[Piece]| space - line.iter().map(|piece| piece.margin + if piece.done { piece.main } else { piece.base }).sum::<f32>();
    let first = free(line);
    while line.iter().any(|piece| !piece.done) {
        let mut rest = free(line);
        let factors: f32 = line.iter().filter(|piece| !piece.done).map(|piece| if growing { piece.grow } else { piece.shrink }).sum();
        // Доли меньше единицы вместе: раздаётся не всё место, а такая его часть.
        if factors < 1.0 && (first * factors).abs() < rest.abs() {
            rest = first * factors;
        }
        let scaled: f32 = line.iter().filter(|piece| !piece.done).map(|piece| piece.shrink * (piece.base - piece.frame)).sum();
        let mut over = 0.0;
        for piece in line.iter_mut().filter(|piece| !piece.done) {
            let wish = if growing {
                piece.base + rest * piece.grow / factors
            } else if scaled > 0.0 {
                piece.base + rest * piece.shrink * (piece.base - piece.frame) / scaled
            } else {
                piece.base
            };
            piece.main = wish.min(piece.high).max(piece.low);
            over += piece.main - wish;
            piece.hope = wish;
        }
        for piece in line.iter_mut().filter(|piece| !piece.done) {
            piece.done = if over.abs() < 0.001 { true } else if over > 0.0 { piece.main > piece.hope } else { piece.main < piece.hope };
        }
        if over.abs() >= 0.001 && line.iter().all(|piece| !piece.done) {
            break;
        }
    }
}
