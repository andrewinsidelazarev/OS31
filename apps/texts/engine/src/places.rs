//! Места документа: ячейки таблиц, сноски, колонтитулы, надписи — и правка, которая не путает их между собой.
//!
//! ЦЕПОЧКА МЕСТ. Абзац стоит в ячейке, ячейка — в таблице, таблица — в тексте, в надписи или в другой ячейке. Поднимаясь по
//! этой цепочке, узнаём, где на самом деле лежит абзац и что у двух абзацев общего. Общее место двух концов выделения и решает,
//! что выделено: просто текст, прямоугольник из ячеек или текст вместе с рядами таблицы (`chosen`).
//!
//! ГРАНИЦА МЕСТА НЕ СТИРАЕТСЯ. Удаляя выделенное, ячейки очищаем, а таблицу, которая попала в выделение вместе с текстом
//! вокруг, убираем целиком.
use crate::doc::{Chosen, CharStyle, Doc, Float, Frame, Heads, Home, Object, Op, Para, ParaStyle, Part, Piece, Pos, Remark, SUPER};
use crate::table::Grid;
use alloc::{boxed::Box, collections::BTreeMap, vec, vec::Vec};

impl Doc {
    /// Место, в котором стоит таблица этой ячейки. `None` — это не ячейка.
    pub fn above(&self, home: u32) -> Option<u32> {
        match self.homes.get((home as usize).checked_sub(1)?)? {
            Home::Cell(grid) => self.grids.get(*grid as usize).map(|grid| grid.home),
            _ => None,
        }
    }
    /// Само место и всё, внутри чего оно стоит.
    pub fn chain(&self, home: u32) -> impl Iterator<Item = u32> {
        // Испорченный файл мог бы замкнуть цепочку в кольцо — поэтому не больше ста шагов.
        core::iter::successors(Some(home), |home| self.above(*home)).take(100)
    }
    /// Где всё это лежит: 0 — в основном тексте, иначе — отдельный текст.
    pub fn root(&self, home: u32) -> u32 {
        self.chain(home).last().unwrap_or(0)
    }
    pub fn within(&self, home: u32, of: u32) -> bool {
        self.chain(home).any(|one| one == of)
    }
    fn common(&self, a: u32, b: u32) -> Option<u32> {
        self.chain(a).find(|one| self.within(b, *one))
    }
    /// Ячейка этой цепочки, таблица которой стоит прямо в месте `of`.
    pub(crate) fn lift(&self, home: u32, of: u32) -> Option<u32> {
        if home == of { None } else { self.chain(home).find(|one| self.above(*one) == Some(of)) }
    }
    /// Таблица, ряд и номер ячейки с этим местом. Место — не ячейка: `None`.
    pub fn seat(&self, home: u32) -> Option<(usize, usize, usize)> {
        let Home::Cell(grid) = self.homes.get((home as usize).checked_sub(1)?)? else { return None };
        let (row, cell) = self.grids.get(*grid as usize)?.find(home)?;
        Some((*grid as usize, row, cell))
    }
    /// Первый и последний абзацы места, вместе с таблицами внутри него.
    pub fn paras_of(&self, home: u32) -> Option<(usize, usize)> {
        if home == 0 {
            return Some((0, self.body() - 1));
        }
        let some = self.paras.iter().position(|para| para.home == home)?;
        let first = (0..some).rev().take_while(|para| self.within(self.paras[*para].home, home)).last().unwrap_or(some);
        let last = (some + 1..self.paras.len()).take_while(|para| self.within(self.paras[*para].home, home)).last().unwrap_or(some);
        Some((first, last))
    }
    /// Отдельный текст, в котором стоит этот абзац, — его первый и последний абзацы. У основного текста — весь он.
    pub fn story(&self, para: usize) -> (usize, usize) {
        self.paras_of(self.root(self.paras[para].home)).unwrap_or((para, para))
    }
    /// Конец текста, в котором стоит это место.
    pub fn end_of(&self, para: usize) -> Pos {
        let para = self.story(para).1;
        Pos { para, at: self.text(para).len() }
    }
    /// Длина текста абзаца, снятого с места.
    pub(crate) fn long(&self, para: &Para) -> usize {
        self.long_text(para)
    }

    /// Что выделено между двумя местами.
    pub fn chosen(&self, from: Pos, to: Pos) -> Chosen {
        let (a, b) = (self.paras[from.para].home, self.paras[to.para].home);
        let Some(common) = self.common(a, b).filter(|_| a != b) else { return Chosen::Text(from, to) };
        let (first, last) = (self.lift(a, common), self.lift(b, common));
        let seats = (first.and_then(|home| self.seat(home)), last.and_then(|home| self.seat(home)));
        if let (Some((grid, top, left)), Some((other, bottom, right))) = seats
            && grid == other
        {
            let it = &self.grids[grid];
            let mut rows = (top.min(bottom), (top + it.tall(top, left)).max(bottom + it.tall(bottom, right)) - 1);
            let ends = |row: usize, cell: usize| (it.column(row, cell), it.column(row, cell) + usize::from(it.rows[row].cells[cell].wide) - 1);
            let (one, two) = (ends(top, left), ends(bottom, right));
            let mut columns = (one.0.min(two.0), one.1.max(two.1));
            // Объединённая ячейка, которую прямоугольник задел краем, входит в него вся: растим его, пока растёт.
            loop {
                let before = (rows, columns);
                for row in rows.0..=rows.1 {
                    for column in columns.0..=columns.1 {
                        let Some(cell) = it.covers(row, column) else { continue };
                        let (row, cell) = it.owner(row, cell);
                        let ends = ends(row, cell);
                        columns = (columns.0.min(ends.0), columns.1.max(ends.1));
                        rows = (rows.0.min(row), rows.1.max(row + it.tall(row, cell) - 1));
                    }
                }
                if (rows, columns) == before {
                    break;
                }
            }
            let mut cells = Vec::new();
            for row in rows.0..=rows.1 {
                for (at, cell) in it.rows[row].cells.iter().enumerate().filter(|(_, cell)| cell.home != 0) {
                    let ends = ends(row, at);
                    if ends.0 >= columns.0 && ends.1 <= columns.1 {
                        cells.push(cell.home);
                    }
                }
            }
            return Chosen::Cells { grid, cells, rows, columns };
        }
        // Один конец в таблице, другой — вне её: таблица входит целыми рядами.
        let mut out = (from, to);
        if let Some((grid, row, _)) = seats.0
            && let Some((first, _)) = self.rows_paras(grid, row, row)
        {
            out.0 = Pos { para: first, at: 0 };
        }
        if let Some((grid, row, _)) = seats.1
            && let Some((_, last)) = self.rows_paras(grid, row, row)
        {
            out.1 = Pos { para: last, at: self.text(last).len() };
        }
        Chosen::Text(out.0, out.1)
    }
    /// Первый и последний абзацы рядов таблицы.
    pub(crate) fn rows_paras(&self, grid: usize, first: usize, last: usize) -> Option<(usize, usize)> {
        let homes: Vec<u32> = self.grids[grid].rows[first..=last].iter().flat_map(|row| &row.cells).map(|cell| cell.home).filter(|home| *home != 0).collect();
        Some((self.paras_of(*homes.first()?)?.0, self.paras_of(*homes.last()?)?.1))
    }
    /// То же выделение отрезками текста: у прямоугольника из ячеек — по отрезку на ячейку.
    pub fn parts(&self, from: Pos, to: Pos) -> Vec<(Pos, Pos)> {
        match self.chosen(from, to) {
            Chosen::Text(from, to) => vec![(from, to)],
            Chosen::Cells { cells, .. } => {
                let whole = |(first, last): (usize, usize)| (Pos { para: first, at: 0 }, Pos { para: last, at: self.text(last).len() });
                cells.into_iter().filter_map(|home| self.paras_of(home)).map(whole).collect()
            }
        }
    }

    // ---- Удаление ----

    /// Удалить выделенное. Ячейки очищаются, таблица вместе с текстом вокруг — убирается. Ответ — где теперь курсор.
    pub fn remove(&mut self, from: Pos, to: Pos) -> Pos {
        if from >= to {
            return from;
        }
        let mut ops = Vec::new();
        let at = match self.chosen(from, to) {
            Chosen::Cells { cells, .. } => {
                for home in cells.iter().rev() {
                    self.clear(&mut ops, *home);
                }
                Pos { para: cells.first().and_then(|home| self.paras_of(*home)).map_or(from.para, |(first, _)| first), at: 0 }
            }
            Chosen::Text(from, to) => self.erase(&mut ops, from, to),
        };
        if !ops.is_empty() {
            self.done(ops, to, at);
        }
        at
    }
    /// Опустошить место: остаётся один пустой абзац того же вида.
    fn clear(&mut self, ops: &mut Vec<Op>, home: u32) {
        let Some((first, last)) = self.paras_of(home) else { return };
        if first < last || !self.text(first).is_empty() {
            let blank = self.blank(first, home);
            ops.push(self.swap_paras(first, last + 1 - first, vec![blank]));
        }
    }
    fn erase(&mut self, ops: &mut Vec<Op>, from: Pos, to: Pos) -> Pos {
        let (a, b) = (self.paras[from.para].home, self.paras[to.para].home);
        let Some(common) = self.common(a, b) else { return from };
        let table = |it: &Doc, para: usize| it.lift(it.paras[para].home, common).and_then(|home| it.seat(home));
        let (head, tail) = (table(self, from.para), table(self, to.para));
        if head.is_none() && tail.is_none() {
            self.take(ops, from, to);
            return from;
        }
        // Снизу вверх: так номера абзацев выше остаются верными. Сначала ряды нижней таблицы.
        let (mut start, mut end) = (from, to);
        if let Some((grid, row, _)) = tail {
            let first = self.grid_paras(grid).map_or(to.para, |(first, _)| first);
            self.cut_rows(ops, grid, 0, row);
            let Some(before) = first.checked_sub(1) else { return Pos { para: 0, at: 0 } };
            end = Pos { para: before, at: self.text(before).len() };
        }
        if let Some((grid, ..)) = head {
            let last = self.grid_paras(grid).map_or(from.para, |(_, last)| last);
            start = Pos { para: last + 1, at: 0 };
        }
        // Потом то, что между ними. Таблицы, которые стоят там у самого края, убираем целиком.
        while start.para <= end.para
            && let Some((grid, ..)) = table(self, start.para)
            && let Some((first, last)) = self.grid_paras(grid)
        {
            ops.push(self.swap_paras(first, last + 1 - first, Vec::new()));
            end.para = end.para.saturating_sub(last + 1 - first);
        }
        while start.para < end.para
            && let Some((grid, ..)) = table(self, end.para)
            && let Some((first, last)) = self.grid_paras(grid)
        {
            ops.push(self.swap_paras(first, last + 1 - first, Vec::new()));
            end = Pos { para: first - 1, at: self.text(first - 1).len() };
        }
        if start < end && self.paras[start.para].home == self.paras[end.para].home {
            self.take(ops, start, end);
        }
        // И ряды верхней.
        if let Some((grid, row, _)) = head {
            let (first, count) = (self.rows_paras(grid, row, self.grids[grid].rows.len() - 1), self.paras.len());
            let last = self.grids[grid].rows.len() - 1;
            self.cut_rows(ops, grid, row, last);
            start.para = if first.is_some() { (start.para + self.paras.len()).saturating_sub(count) } else { start.para };
        }
        start
    }

    // ---- Копия и вставка ----

    /// Скопировать отрезок фрагментом, ничего не меняя.
    pub fn copy(&self, from: Pos, to: Pos) -> Piece {
        let mut piece = Piece::default();
        // Место, внутри которого всё выделенное: таблицы снаружи него во фрагмент не входят.
        let root;
        match self.chosen(from, to) {
            Chosen::Text(from, to) => {
                let base = self.common(self.paras[from.para].home, self.paras[to.para].home).unwrap_or(0);
                root = base;
                for para in from.para..=to.para {
                    let (start, end) = (if para == from.para { from.at } else { 0 }, if para == to.para { to.at } else { self.text(para).len() });
                    piece.parts.push(self.part(para, start, end, base, para < to.para));
                }
            }
            Chosen::Cells { grid, cells, .. } => {
                root = self.grids[grid].home;
                for (first, last) in cells.iter().filter_map(|home| self.paras_of(*home)) {
                    piece.parts.extend((first..=last).map(|para| self.part(para, 0, self.text(para).len(), u32::MAX, true)));
                }
            }
        }
        // Описания таблиц, ячейки которых попали во фрагмент, — только с этими ячейками. Внешние — раньше внутренних.
        let mut numbers = Vec::new();
        for part in &piece.parts {
            let mut outer: Vec<usize> = self.chain(part.home).take_while(|home| *home != root).filter_map(|home| self.seat(home)).map(|(grid, ..)| grid).collect();
            outer.reverse();
            numbers.extend(outer);
        }
        let (mut seen, mut lost) = (Vec::new(), u32::MAX);
        for number in numbers {
            if seen.contains(&number) {
                continue;
            }
            seen.push(number);
            let has = |home: u32| home != 0 && piece.parts.iter().any(|part| self.within(part.home, home));
            let mut grid = self.grids[number].clone();
            if !grid.homes().any(has) {
                continue;
            }
            let rows: Vec<usize> = (0..grid.rows.len()).filter(|row| grid.rows[*row].cells.iter().any(|cell| has(cell.home))).collect();
            let (top, bottom) = (rows[0], *rows.last().unwrap_or(&rows[0]));
            grid.rows = grid.rows.drain(top..=bottom).collect();
            if let Chosen::Cells { grid: chosen, columns, .. } = self.chosen(from, to)
                && chosen == number
            {
                for row in &mut grid.rows {
                    let mut left = usize::from(row.skip);
                    row.cells.retain(|cell| {
                        let here = left;
                        left += usize::from(cell.wide);
                        here >= columns.0 && left <= columns.1 + 1
                    });
                    row.skip = 0;
                }
                grid.rows.retain(|row| !row.cells.is_empty());
                grid.columns = grid.columns[columns.0..=columns.1].to_vec();
            }
            // Продолжение, у которого верхняя половина осталась за краем выделенного, — теперь просто пустая ячейка.
            let mut at = piece.parts.iter().position(|part| grid.homes().any(|home| self.within(part.home, home))).unwrap_or(0);
            for row in 0..grid.rows.len() {
                for cell in 0..grid.rows[row].cells.len() {
                    let home = grid.rows[row].cells[cell].home;
                    if home != 0 {
                        at += piece.parts[at..].iter().take_while(|part| self.within(part.home, home)).count();
                    } else if grid.orphan(row, cell) {
                        lost -= 1;
                        grid.rows[row].cells[cell].home = lost;
                        let like = &piece.parts[at.min(piece.parts.len() - 1)];
                        let blank = Part { text: Default::default(), runs: Vec::new(), home: lost, ..*like };
                        piece.parts.insert(at, blank);
                        at += 1;
                    }
                }
            }
            piece.grids.push(grid);
        }
        piece
    }
    /// Завести фрагменту свои места: у каждой вставленной таблицы — свои ячейки, у вставленной сноски — свой текст.
    fn adopt(&mut self, ops: &mut Vec<Op>, mut piece: Piece, home: u32) -> Piece {
        let mut known: BTreeMap<u32, u32> = BTreeMap::new();
        for mut grid in core::mem::take(&mut piece.grids) {
            let number = self.grids.len();
            grid.home = known.get(&grid.home).copied().unwrap_or(home);
            for cell in grid.rows.iter_mut().flat_map(|row| &mut row.cells).filter(|cell| cell.home != 0) {
                let new = self.add_home(Home::Cell(number as u32));
                known.insert(cell.home, new);
                cell.home = new;
            }
            self.grids.push(Grid::default());
            ops.push(self.swap_grid(number, grid));
        }
        for part in &mut piece.parts {
            part.home = known.get(&part.home).copied().unwrap_or(0);
            for run in part.runs.iter_mut() {
                if let Some(number) = usize::from(run.object).checked_sub(1) {
                    run.object = self.twin(ops, number);
                }
                // Примечание остаётся у прежних слов: у копии его нет. А если прежние вырезали — переезжает вместе с ними.
                let look = self.chars.get(run.style);
                if look.talk != 0 && self.paras.iter().any(|para| para.runs.iter().any(|run| self.chars.get(run.style).talk == look.talk)) {
                    run.style = self.chars.id(CharStyle { talk: 0, ..look });
                }
            }
        }
        piece
    }
    /// Вложение для вставки: то же самое, если в документе его сейчас нет, а иначе — копия, у сноски и надписи — со своим текстом.
    fn twin(&mut self, ops: &mut Vec<Op>, number: usize) -> u16 {
        let same = number as u16 + 1;
        let (Some(object), true) = (self.objects.get(number).cloned(), self.paras.iter().any(|para| para.runs.iter().any(|run| run.object == same))) else { return same };
        let (home, kind) = match &object {
            Object::Note { home, .. } => (*home, Home::Note),
            Object::Frame(frame) => (frame.home, Home::Frame),
            _ => return same, // картинке, стоящей в тексте дважды, хватит одного файла
        };
        let Ok(new) = u16::try_from(self.objects.len() + 1) else { return same };
        let place = self.add_home(kind);
        let mut paras: Vec<Para> = self.paras_of(home).map_or(Vec::new(), |(first, last)| self.paras[first..=last].iter().filter(|para| para.home == home).cloned().collect());
        paras.iter_mut().for_each(|para| para.home = place);
        self.objects.push(match object {
            Object::Note { end, mute, .. } => Object::Note { home: place, end, mute },
            Object::Frame(frame) => Object::Frame(Box::new(Frame { home: place, ..*frame })),
            other => other,
        });
        // Номер в начале сноски — тоже вложение, и он говорит о своей сноске.
        for run in paras.iter_mut().flat_map(|para| para.runs_mut()) {
            if let Some(Object::Number { .. }) = usize::from(run.object).checked_sub(1).and_then(|at| self.objects.get(at)) {
                self.objects.push(Object::Number { home: place });
                run.object = self.objects.len().min(65_535) as u16;
            }
        }
        let end = self.paras.len();
        ops.push(self.swap_paras(end, 0, paras));
        new
    }
    /// Вставить готовый фрагмент (из буфера обмена).
    pub fn paste(&mut self, at: Pos, piece: Piece) -> Pos {
        let mut ops = Vec::new();
        let home = self.paras[at.para].home;
        let edge = |part: Option<&Part>| part.is_some_and(|part| part.home != 0);
        let (first, last) = (edge(piece.parts.first()), edge(piece.parts.last()));
        // Одни ячейки, а курсор в таблице — их тексты ложатся в её ячейки, начиная с этой.
        if first && last && piece.grids.len() == 1 && self.seat(home).is_some() {
            let cursor = self.fill_cells(&mut ops, home, &piece);
            self.done(ops, at, cursor);
            return cursor;
        }
        let mut piece = self.adopt(&mut ops, piece, home);
        // Фрагмент начинается или кончается таблицей: ей нужен абзац до и после.
        let plain = Part { text: Default::default(), runs: Vec::new(), mark: self.paras[at.para].mark, shape: self.paras[at.para].shape, home: 0 };
        if first {
            piece.parts.insert(0, plain.clone());
        }
        if last {
            piece.parts.push(plain);
        }
        let mut end = self.put(&mut ops, at, piece);
        if first && at.at == 0 {
            ops.push(self.swap_paras(at.para, 1, Vec::new())); // абзац перед ней оказался пустым и лишним
            end.para -= 1;
        }
        self.done(ops, at, end);
        end
    }
    fn fill_cells(&mut self, ops: &mut Vec<Op>, home: u32, piece: &Piece) -> Pos {
        let Some((number, top, left)) = self.seat(home) else { return Pos::default() };
        let left = self.grids[number].column(top, left);
        let from = &piece.grids[0];
        let mut targets = Vec::new();
        for (row, one) in from.rows.iter().enumerate() {
            for (cell, one) in one.cells.iter().enumerate().filter(|(_, one)| one.home != 0) {
                let grid = &self.grids[number];
                let to = grid.covers(top + row, left + from.column(row, cell)).map(|at| grid.rows[top + row].cells[at].home).filter(|home| *home != 0);
                if let Some(to) = to {
                    targets.push((one.home, to));
                }
            }
        }
        for (from, to) in targets.iter().rev() {
            let Some((first, last)) = self.paras_of(*to) else { continue };
            let mut paras = Vec::new();
            for part in piece.parts.iter().filter(|part| part.home == *from) {
                let mut para = self.blank(first, *to);
                para.set(part);
                paras.push(para);
            }
            if !paras.is_empty() {
                ops.push(self.swap_paras(first, last + 1 - first, paras));
            }
        }
        let last = targets.last().and_then(|(_, to)| self.paras_of(*to)).map_or(0, |(_, last)| last);
        Pos { para: last, at: self.text(last).len() }
    }

    // ---- Сноски, примечания, колонтитулы, надписи ----

    /// Поставить сноску. Ответ — место в её тексте, где писать.
    pub fn add_note(&mut self, at: Pos, end: bool, style: u16) -> Pos {
        let mut ops = Vec::new();
        let home = self.add_home(Home::Note);
        let look = CharStyle { link: 0, talk: 0, ..self.chars.get(style) };
        // Текст сноски мельче основного: десять пунктов против двенадцати, как в Word.
        let small = CharStyle { size: (look.size * 5 / 6).max(16).min(look.size), marks: 0, ..look };
        let (mark, plain) = (self.chars.id(small), self.shapes.id(ParaStyle::PLAIN));
        let blank = Para { mark, shape: plain, ..self.blank(at.para, home) };
        let para = self.paras.len();
        ops.push(self.swap_paras(para, 0, vec![blank]));
        let raised = self.chars.id(CharStyle { marks: SUPER, ..small });
        let start = self.put_object(&mut ops, Pos { para, at: 0 }, Object::Number { home }, raised);
        let part = Part { text: " ".into(), runs: vec![crate::doc::Run { len: 1, style: mark, object: 0 }], mark: 0, shape: 0, home: 0 };
        let to = self.put(&mut ops, start, Piece { parts: vec![part], grids: Vec::new() });
        let sign = self.chars.id(CharStyle { marks: look.marks | SUPER, ..look });
        self.put_object(&mut ops, at, Object::Note { home, end, mute: false }, sign);
        self.done(ops, at, to);
        to
    }
    /// Место, где в тексте стоит ссылка на эту сноску или якорь этой надписи, — сразу за ней.
    pub fn owner(&self, home: u32) -> Option<Pos> {
        let mine = |object: &Object| match object {
            Object::Note { home: one, .. } => *one == home,
            Object::Frame(frame) => frame.home == home,
            _ => false,
        };
        self.paras.iter().enumerate().filter(|(_, para)| para.home != home).find_map(|(number, para)| {
            let mut at = 0;
            para.runs.iter().find_map(|run| {
                at += run.len as usize;
                usize::from(run.object).checked_sub(1).and_then(|one| self.objects.get(one)).filter(|object| mine(object)).map(|_| Pos { para: number, at })
            })
        })
    }
    /// Завести колонтитул этой страницы, если его ещё нет. Ответ — место в нём.
    pub fn add_head(&mut self, page: usize, foot: bool, at: Pos) -> Pos {
        let number = self.first_page + page as u32;
        if let Some((first, _)) = Some(self.heads.of(page, number, foot)).filter(|home| *home != 0).and_then(|home| self.paras_of(home)) {
            return Pos { para: first, at: 0 };
        }
        let home = self.add_home(Home::Head);
        let kind = if self.heads.first && page == 0 { 1 } else if self.heads.even && number.is_multiple_of(2) { 2 } else { 0 };
        let mut heads = self.heads;
        heads.homes[usize::from(foot) * 3 + kind] = home;
        let plain = self.shapes.id(ParaStyle::PLAIN);
        let blank = Para { shape: plain, ..self.blank(at.para, home) };
        let para = self.paras.len();
        self.moved = true;
        let ops = vec![self.swap_paras(para, 0, vec![blank]), Op::Heads(core::mem::replace(&mut self.heads, heads))];
        let to = Pos { para, at: 0 };
        self.done(ops, at, to);
        to
    }
    /// Убрать колонтитул, в котором стоит курсор. Ответ — место в основном тексте.
    pub fn drop_head(&mut self, at: Pos) -> Option<Pos> {
        let home = self.root(self.paras[at.para].home);
        let place = self.heads.homes.iter().position(|one| *one == home && home != 0)?;
        let mut heads: Heads = self.heads;
        heads.homes[place] = 0;
        self.moved = true;
        let op = Op::Heads(core::mem::replace(&mut self.heads, heads));
        self.done(vec![op], at, Pos::default());
        Some(Pos::default())
    }
    /// Вставить номер страницы или их число.
    pub fn add_field(&mut self, at: Pos, field: Object, style: u16) -> Pos {
        let mut ops = Vec::new();
        let to = self.put_object(&mut ops, at, field, style);
        self.done(ops, at, to);
        to
    }
    /// Поставить надпись, привязанную к этому месту. Ответ — место в ней.
    pub fn add_frame(&mut self, at: Pos, mut frame: Frame, style: u16) -> Pos {
        let mut ops = Vec::new();
        let home = self.add_home(Home::Frame);
        frame.home = home;
        let plain = self.shapes.id(ParaStyle::PLAIN);
        let blank = Para { shape: plain, mark: style, ..self.blank(at.para, home) };
        let para = self.paras.len();
        ops.push(self.swap_paras(para, 0, vec![blank]));
        self.put_object(&mut ops, at, Object::Frame(Box::new(frame)), style);
        let to = Pos { para, at: 0 };
        self.done(ops, at, to);
        to
    }
    /// Поменять вложение: размер, место на листе.
    pub fn change_object(&mut self, number: usize, at: Pos, object: Object) {
        self.moved = true;
        self.stale();
        let op = Op::Object { number, old: Box::new(core::mem::replace(&mut self.objects[number], object)) };
        self.done(vec![op], at, at);
    }
    /// Текст в надписи с заданной высотой перестал помещаться: дальше она растёт сама. Отменяется вместе с правкой, после которой это
    /// случилось. Ответ — случилось ли.
    pub fn let_grow(&mut self, home: u32) -> bool {
        let tight = |object: &Object| matches!(object, Object::Frame(frame) if frame.home == home && !frame.grows && frame.tall > frame.height);
        let Some(number) = self.objects.iter().position(tight) else { return false };
        let old = Box::new(self.objects[number].clone());
        if let Object::Frame(frame) = &mut self.objects[number] {
            frame.grows = true;
        }
        self.stale();
        if let Some(step) = self.undo.last_mut() {
            step.ops.push(Op::Object { number, old });
        }
        true
    }
    /// Написать примечание к выделенным словам. Ответ — его номер.
    pub fn add_remark(&mut self, from: Pos, to: Pos, remark: Remark) -> usize {
        let number = self.remarks.len();
        self.remarks.push(remark);
        // На этих словах уже могло стоять примечание — тогда у них будет набор из двух.
        let mut ops = Vec::new();
        for (from, to) in self.parts(from, to) {
            for para in from.para..=to.para {
                let styles: Vec<u16> = self.runs(para).iter().map(|run| run.style).chain([self.paras[para].mark]).collect();
                for style in styles {
                    let mut set = self.talk(self.chars.get(style).talk).to_vec();
                    if !set.contains(&(number as u16)) {
                        set.push(number as u16);
                    }
                    self.talks_id(set);
                }
            }
        }
        let known = self.talks.clone();
        let with = |look: CharStyle| {
            let mut set = usize::from(look.talk).checked_sub(1).and_then(|at| known.get(at)).cloned().unwrap_or_default();
            set.push(number as u16);
            CharStyle { talk: known.iter().position(|one| *one == set).map_or(look.talk, |at| at as u16 + 1), ..look }
        };
        for (from, to) in self.parts(from, to) {
            self.dress_all(&mut ops, from, to, &with);
        }
        self.done(ops, from, to);
        number
    }
    /// Номера примечаний этого набора.
    pub fn talk(&self, talk: u16) -> &[u16] {
        usize::from(talk).checked_sub(1).and_then(|at| self.talks.get(at)).map_or(&[], Vec::as_slice)
    }
    /// Номер набора; новый — прибавляется.
    pub fn talks_id(&mut self, set: Vec<u16>) -> u16 {
        if set.is_empty() {
            return 0;
        }
        let at = self.talks.iter().position(|one| *one == set).unwrap_or_else(|| {
            self.talks.push(set);
            self.talks.len() - 1
        });
        (at + 1).min(65_535) as u16
    }
    pub fn change_remark(&mut self, number: usize, at: Pos, remark: Remark) {
        let op = Op::Remark { number, old: Box::new(core::mem::replace(&mut self.remarks[number], remark)) };
        self.done(vec![op], at, at);
    }
    /// Убрать примечание: слова остаются, а пометка с них уходит.
    pub fn drop_remark(&mut self, number: usize, at: Pos) {
        let sets: Vec<Vec<u16>> = self.talks.iter().map(|set| set.iter().copied().filter(|one| usize::from(*one) != number).collect()).collect();
        let new: Vec<u16> = sets.into_iter().map(|set| self.talks_id(set)).collect();
        let without = |look: CharStyle| CharStyle { talk: usize::from(look.talk).checked_sub(1).and_then(|at| new.get(at)).copied().unwrap_or(look.talk), ..look };
        let mut ops = Vec::new();
        for para in 0..self.paras.len() {
            let has = |style: u16| self.talk(self.chars.get(style).talk).contains(&(number as u16));
            if has(self.paras[para].mark) || self.runs(para).iter().any(|run| has(run.style)) {
                let end = Pos { para, at: self.text(para).len() };
                self.dress_all(&mut ops, Pos { para, at: 0 }, end, &without);
            }
        }
        if !ops.is_empty() {
            self.done(ops, at, at);
        }
    }
    /// Где стоит то, что лежит поверх листа, и как текст его обходит.
    pub fn float(&self, object: usize) -> Option<&Float> {
        self.objects.get(object)?.float()
    }
}
