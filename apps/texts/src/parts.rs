//! Части документа, которые стоят не в строке: таблицы, колонтитулы, сноски, примечания, надписи. Команды для них — из меню
//! правой кнопки, — и мышь: граница столбца, край и углы надписи.
//!
//! ГРАНИЦУ СТОЛБЦА тянут мышью: пока кнопка нажата, таблица стоит на месте, а едет одна линия с подписью в сантиметрах. Новая
//! ширина применяется, когда кнопку отпустят: раскладывать длинную таблицу на каждое движение мыши незачем. Соседний столбец
//! отдаёт ровно столько, сколько взял этот, — вся таблица остаётся прежней ширины; у последнего столбца соседа нет, и меняется
//! ширина таблицы.
//!
//! НАДПИСЬ видна в рамке, пока в ней курсор: за край её двигают, за квадратики меняют размер. Это тоже один шаг отмены.
use super::*;
use engine::{
    doc::{AUTO, Base, Float, Frame, Hold, Home, Object, Remark, Wrap},
    table::{Beside, Edge},
};

/// Что сделать.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Deed {
    /// Выделить ячейку, ряд, столбец, таблицу.
    Cell,
    Row,
    Column,
    Table,
    /// Ряд сверху и снизу, столбец слева и справа.
    Above,
    Below,
    Before,
    After,
    Merge,
    Split,
    /// Ряды до этого повторять вверху каждой страницы.
    Head,
    DropRow,
    DropColumn,
    DropTable,
    /// Вставить.
    Note,
    EndNote,
    Remark,
    Frame,
    Top,
    Foot,
    PageNumber,
    PageCount,
    /// Вернуться к тому месту текста, где стоит ссылка на эту сноску.
    Back,
    DropNote,
    DropHead,
    DropFrame,
    /// Примечание у курсора.
    EditRemark(usize),
    DropRemark(usize),
}
/// Где стоит курсор: от этого зависит, что в меню.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Spot {
    Text,
    Top,
    Foot,
    Note,
    Frame,
}
/// Таблица у курсора: что с ней сейчас можно.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Cells {
    pub merge: bool,
    pub split: bool,
    /// Этот ряд — в шапке, которая повторяется на каждой странице.
    pub head: bool,
}

/// Уже не бывает: 4 мм.
const LEAST: f32 = 240.0;
/// Надпись не меньше этого, твипы: 1 см.
const SMALL_FRAME: f32 = 567.0;

/// Мышь ведёт границу столбца или край надписи.
#[derive(Clone, Copy, PartialEq)]
pub enum Split {
    Column(Column),
    Frame(Hand),
}
/// Граница столбца `at`: справа от столбца `at - 1`. Всё в твипах ленты.
#[derive(Clone, Copy, PartialEq)]
pub struct Column {
    grid: usize,
    at: usize,
    /// Левый край столбца, граница сейчас, самое левое и самое правое её место.
    left: f32,
    now: f32,
    least: f32,
    most: f32,
    /// Верх и низ таблицы на этой странице.
    top: f32,
    bottom: f32,
    /// Насколько указатель был правее границы, когда её взяли, и где он по высоте, точки.
    shift: f32,
    y: i32,
}
/// Рука на надписи: за какие края её взяли. По каждому направлению −1 — левый (верхний), 1 — правый (нижний), 0 — не взят;
/// оба нуля — двигают всю.
#[derive(Clone, Copy, PartialEq)]
pub struct Hand {
    object: usize,
    side: (i8, i8),
    from: (f32, f32),
    /// Место до того, как взяли, и теперь: левый край, верх, ширина, высота.
    old: [f32; 4],
    now: [f32; 4],
}
/// Что нарисовать поверх листа: плотные прямоугольники и подпись.
#[derive(Default)]
pub struct Marks {
    pub fills: Vec<(Rect, bool)>,
    pub label: Option<(Rect, String)>,
    /// Черта у колонтитула, который правят, и его название в её конце: где оно начинается и какое.
    pub head: Option<(Rect, i32, String)>,
}
/// Сантиметры с двумя знаками: «5,19 см».
fn centimeters(twips: f32, words: &Words) -> String {
    let hundredths = round(twips * 254.0 / 1440.0).max(0);
    format!("{}{}{:02}", hundredths / 100, words.say("unit.point"), hundredths % 100)
}
/// Рамка толщиной `wide` точек вокруг места, в `gap` точках от него.
fn outline(at: Rect, gap: i32, wide: i32, fills: &mut Vec<(Rect, bool)>) {
    let out = at.inside(-gap);
    let sides = [Rect { h: wide, ..out }, Rect { y: out.bottom() - wide, h: wide, ..out }, Rect { w: wide, ..out }, Rect { x: out.right() - wide, w: wide, ..out }];
    fills.extend(sides.map(|side| (side, true)));
}
/// Квадратики на углах и серединах сторон.
fn grips(at: Rect) -> [((i8, i8), Rect); 8] {
    let (x, y) = ([at.x, at.x + at.w / 2, at.right()], [at.y, at.y + at.h / 2, at.bottom()]);
    [(0, 0), (1, 0), (2, 0), (0, 1), (2, 1), (0, 2), (1, 2), (2, 2)].map(|(a, b): (usize, usize)| ((a as i8 - 1, b as i8 - 1), Rect::new(x[a] - 4, y[b] - 4, 8, 8)))
}
/// Место на ленте → точки окна.
fn dots(sheet: &Sheet, doc: &Doc, [x, y, wide, high]: [f32; 4]) -> Rect {
    let (left, scale) = (sheet.text(&doc.page), sheet.scale());
    let (x0, y0) = (round(left + x * scale), round(sheet.y(y)));
    Rect::new(x0, y0, round(left + (x + wide) * scale) - x0, round(sheet.y(y + high)) - y0)
}
/// Где поставить подпись с размером: на оси `middle` или рядом, над местом или под ним (`ys` — в каком порядке пробовать), но не на
/// словах и не за краем. Если чистого места нет — там, где она целиком видна.
fn label_place(wide: i32, middle: i32, ys: [i32; 2], room: Rect, busy: &[Rect]) -> Rect {
    const HIGH: i32 = 30;
    let room = room.inside(8);
    let fits = |x: i32| x.min(room.right() - wide).max(room.x);
    let axis = fits(middle - wide / 2);
    let ys = ys.into_iter().filter(|y| (room.y..=room.bottom() - HIGH).contains(y));
    let free = |place: &Rect| {
        let near = Rect { x: place.x - 8, w: place.w + 16, ..*place };
        !busy.iter().any(|one| one.touches(&near))
    };
    for shift in 0..=wide / 2 + 8 {
        for y in ys.clone() {
            for x in [axis - shift, axis + shift] {
                let place = Rect::new(x, y, wide, HIGH);
                if x == fits(x) && free(&place) {
                    return place;
                }
            }
        }
    }
    match ys.clone().next() {
        Some(y) => Rect::new(axis, y, wide, HIGH),
        // И сверху, и снизу место за краем окна: подпись стоит у верхнего края, сбоку от того, что тянут.
        None => Rect::new(fits(if middle < (room.x + room.right()) / 2 { middle + 12 } else { middle - 12 - wide }), room.y, wide, HIGH),
    }
}

impl Texts {
    fn home(&self) -> u32 {
        self.doc.paras[self.at.para].home
    }
    pub(super) fn root(&self) -> u32 {
        self.doc.root(self.home())
    }
    /// В каком тексте курсор: в самом документе, в сноске, в колонтитуле или в надписи.
    pub(super) fn spot_kind(&self) -> Spot {
        let root = self.root();
        match (root as usize).checked_sub(1).and_then(|at| self.doc.homes.get(at)) {
            Some(Home::Head) if self.doc.heads.homes[3..].contains(&root) => Spot::Foot,
            Some(Home::Head) => Spot::Top,
            Some(Home::Note) => Spot::Note,
            Some(Home::Frame) => Spot::Frame,
            _ => Spot::Text,
        }
    }
    fn ends(&self) -> (Pos, Pos) {
        self.selection().unwrap_or((self.at, self.at))
    }
    pub(super) fn in_cell(&self) -> Option<Cells> {
        let (from, to) = self.ends();
        let (number, rows, columns) = self.doc.area(from, to)?;
        let grid = &self.doc.grids[number];
        let cells = match self.doc.chosen(from, to) {
            Chosen::Cells { cells, .. } => cells.len(),
            Chosen::Text(..) => 1,
        };
        // Ряд бывает короче таблицы: прямоугольника тогда нет, и объединять нечего.
        let full = (rows.0..=rows.1).all(|row| [columns.0, columns.1].iter().all(|column| grid.covers(row, *column).is_some()));
        Some(Cells { merge: cells > 1 && full, split: cells == 1 && (rows.1 > rows.0 || columns.1 > columns.0), head: grid.rows[rows.1].head })
    }
    /// Tab: к следующей ячейке, а из последней — в новый ряд; Shift+Tab — к предыдущей. `false` — курсор не в таблице.
    pub(super) fn next_cell(&mut self, forward: bool) -> bool {
        if self.doc.seat(self.home()).is_none() {
            return false;
        }
        // Выделено несколько ячеек — идём от последней из них (или от первой, если назад).
        let from = if forward { self.at.max(self.anchor) } else { self.at.min(self.anchor) };
        match self.doc.next_cell(from, forward) {
            // Содержимое ячейки сразу выделено, как в любой таблице: набрал — заменил.
            Some((from, till)) => self.choose_part(from, till),
            None if forward => {
                self.before();
                if let Some(at) = self.doc.add_row(from, Beside::After) {
                    self.typing = false;
                    // Новый ряд начинают с первой ячейки.
                    let at = self.doc.next_cell(from, true).map_or(at, |(first, _)| first);
                    self.after_grid(at);
                }
            }
            None => {}
        }
        true
    }
    /// После правки таблицы: линии и заливки меняются и там, где ничего не сдвинулось.
    fn after_grid(&mut self, at: Pos) {
        self.after(at);
        self.stain_all();
    }
    pub(super) fn add_table(&mut self, rows: usize, columns: usize) {
        self.before();
        self.drop_selection();
        // Таблица внутри ячейки или надписи — по ширине того места, где стоит.
        let room = self.flow.laid[self.at.para].room;
        let at = self.doc.add_table(self.at, rows, columns, room.max(1440.0) as u32);
        self.typing = false;
        self.after_grid(at);
    }
    /// Первый и последний абзац ячейки, которая накрывает это место таблицы.
    fn cell_ends(&self, number: usize, row: usize, column: usize, last: bool) -> Option<Pos> {
        let grid = &self.doc.grids[number];
        // Ряд короче таблицы — берём его крайнюю ячейку.
        let place = grid.covers(row, column).unwrap_or(if last { grid.rows[row].cells.len().checked_sub(1)? } else { 0 });
        let (row, cell) = grid.owner(row, place);
        let (first, end) = self.doc.paras_of(grid.rows[row].cells[cell].home)?;
        Some(if last { Pos { para: end, at: self.doc.text(end).len() } } else { Pos { para: first, at: 0 } })
    }
    pub(super) fn deed(&mut self, deed: Deed) {
        let (from, to) = self.ends();
        let area = self.doc.area(from, to);
        // Выделить: от одной угловой ячейки до другой.
        if let (Deed::Cell | Deed::Row | Deed::Column | Deed::Table, Some((number, rows, columns))) = (deed, area) {
            let grid = &self.doc.grids[number];
            let most = (grid.rows.len() - 1, grid.columns.len().saturating_sub(1));
            let (rows, columns) = match deed {
                Deed::Row => (rows, (0, most.1)),
                Deed::Column => ((0, most.0), columns),
                Deed::Table => ((0, most.0), (0, most.1)),
                _ => (rows, columns),
            };
            if let (Some(from), Some(to)) = (self.cell_ends(number, rows.0, columns.0, false), self.cell_ends(number, rows.1, columns.1, true)) {
                self.choose_part(from, to);
            }
            return;
        }
        self.before();
        self.typing = false;
        let grid = match deed {
            Deed::Above => self.doc.add_row(from, Beside::Before),
            Deed::Below => self.doc.add_row(to, Beside::After),
            Deed::Before => self.doc.add_column(from, Beside::Before),
            Deed::After => self.doc.add_column(to, Beside::After),
            Deed::Merge => self.doc.merge_cells(from, to),
            Deed::Split => self.doc.split_cell(from),
            Deed::DropRow => self.doc.drop_rows(from, to),
            Deed::DropColumn => self.doc.drop_columns(from, to),
            Deed::DropTable => self.doc.drop_table(from),
            Deed::Head => area.map(|(number, rows, _)| {
                // Шапка — всегда сверху: повторяются все ряды до этого, а выключают — этот и всё, что ниже.
                self.doc.regrid(number, self.at, |grid| {
                    let on = !grid.rows[rows.1].head;
                    for (at, row) in grid.rows.iter_mut().enumerate() {
                        row.head = if on { row.head || at <= rows.1 } else { row.head && at < rows.0 };
                    }
                });
                self.at
            }),
            _ => None,
        };
        if let Some(at) = grid {
            return self.after_grid(at);
        }
        let style = self.current();
        let page = self.flow.page_of(self.at);
        match deed {
            Deed::Note | Deed::EndNote => {
                let at = self.doc.add_note(to, deed == Deed::EndNote, style);
                self.after(at);
            }
            Deed::Top | Deed::Foot => {
                self.flow.page = page;
                let at = self.doc.add_head(page, deed == Deed::Foot, self.at);
                self.after(at);
            }
            Deed::PageNumber | Deed::PageCount => {
                self.drop_selection();
                let at = self.doc.add_field(self.at, if deed == Deed::PageNumber { Object::Page } else { Object::Pages }, style);
                self.after(at);
            }
            Deed::Frame => {
                // Шесть сантиметров на два, у правого края: текст обходит надпись слева.
                let hold = |side| Hold { base: Base::Text, shift: 0, side };
                let float = Float { across: hold(Some(1)), down: hold(None), wrap: Wrap::Around, gaps: [60, 180, 60, 180] };
                let frame = Frame { home: 0, width: 3402, height: 1134, grows: true, pad: [100, 150, 100, 150], fill: AUTO, edge: Edge::THIN, float: Some(float), tall: 0 };
                let at = self.doc.add_frame(to, frame, style);
                self.after(at);
                self.stain_all();
            }
            Deed::Back => {
                let at = self.doc.owner(self.root()).unwrap_or_else(|| self.way_back(page));
                self.go(at, false);
            }
            Deed::DropNote | Deed::DropFrame => {
                // Убрать сноску — значит убрать её знак в тексте: сам текст сноски уходит вместе с ним.
                if let Some(after) = self.doc.owner(self.root()) {
                    let before = Pos { at: walk_sign(self.doc.text(after.para), after.at), ..after };
                    self.stain_all();
                    let at = self.doc.remove(before, after);
                    self.after(at);
                }
            }
            Deed::DropHead => {
                let back = self.way_back(page);
                if self.doc.drop_head(self.at).is_some() {
                    self.after(back);
                    self.stain_all();
                }
            }
            Deed::Remark => self.ask_remark(None),
            Deed::EditRemark(number) => self.ask_remark(Some(number)),
            Deed::DropRemark(number) => {
                self.doc.drop_remark(number, self.at);
                self.after(self.at);
                self.stain_all();
            }
            _ => {}
        }
    }
    /// Куда вернуться из колонтитула: где курсор стоял до него, а если это другая страница — на первую строку этой.
    fn way_back(&self, page: usize) -> Pos {
        let at = self.text_at;
        let there = at.para < self.doc.body() && self.doc.text(at.para).is_char_boundary(at.at);
        if there && self.flow.page_of(at) == page { at } else { self.top_of(page) }
    }
    /// Первая строка основного текста на этой странице.
    fn top_of(&self, page: usize) -> Pos {
        let Some(start) = self.flow.leaves.get(page).map(|leaf| leaf.start).filter(|start| start.para < self.doc.body()) else { return Pos::default() };
        Pos { para: start.para, at: self.flow.laid[start.para].lines.get(start.line).map_or(0, |line| line.from as usize) }
    }

    // ---- Примечания ----

    /// Примечания к слову у курсора.
    pub(super) fn remarks_here(&self) -> Vec<usize> {
        let set = self.doc.chars.get(self.doc.style_at(self.at)).talk;
        let next = self.doc.text(self.at.para)[self.at.at..].chars().next().map(|sign| Pos { at: self.at.at + sign.len_utf8(), ..self.at });
        let set = if set != 0 { set } else { next.map_or(0, |next| self.doc.chars.get(self.doc.style_at(next)).talk) };
        self.doc.talk(set).iter().map(|number| usize::from(*number)).collect()
    }
    /// Окно с текстом примечания: нового — к выделенному или к слову у курсора — или того, что уже есть.
    fn ask_remark(&mut self, number: Option<usize>) {
        if number.is_none() && self.selection().is_none() {
            let text = self.doc.text(self.at.para);
            let (from, till) = walk::word_at(text, self.at.at);
            if text[from..till].trim().is_empty() {
                return self.tell("remark.none");
            }
            self.choose_part(Pos { at: from, ..self.at }, Pos { at: till, ..self.at });
        }
        // Поле — в одну строку, и конец абзаца в нём виден знаком ¶: так он не пропадёт при правке.
        let text = number.and_then(|number| self.doc.remarks.get(number)).map_or(String::new(), |remark| remark.text.replace('\n', "¶"));
        let title = if number.is_some() { "remark.edit" } else { "remark.title" };
        let row = vec![("remark.done", Choice::Make), ("cancel", Choice::Cancel)];
        self.question(Ask::new(About::Remark(number), os::icons::RENAME, title, String::new(), row).with_text(&text));
    }
    /// Текст примечания набрали.
    pub(super) fn remark(&mut self, number: Option<usize>, text: &str) {
        let text = text.trim().replace('¶', "\n");
        if let Some(number) = number {
            if text.is_empty() {
                return self.deed(Deed::DropRemark(number));
            }
            let old = self.doc.remarks[number].clone();
            self.doc.change_remark(number, self.at, Remark { text, ..old });
            return self.lay_out();
        }
        let (Some((from, to)), false) = (self.selection(), text.is_empty()) else { return };
        let date = self.clock.as_ref().and_then(Clock::now).map(|now| Date::of(now.seconds)).map_or(String::new(), |date| {
            format!("{:04}-{:02}-{:02}T{:02}:{:02}:00Z", date.year, date.month, date.day, date.hour, date.minute)
        });
        self.doc.add_remark(from, to, Remark { author: String::new(), date, text });
        self.after(to);
        self.stain_all();
    }
    /// Указатель стоит на слове с примечанием — показать его, как подсказку. Рисует её оболочка.
    pub(super) fn over_talk(&mut self, mouse: &Mouse) {
        if self.doc.remarks.is_empty() && self.told == 0 {
            return;
        }
        let set = if mouse.down != 0 || self.over() { 0 } else { self.talk_under(mouse.x, mouse.y) };
        if set == self.told {
            return;
        }
        self.told = set;
        let remarks = self.doc.talk(set).iter().filter_map(|number| self.doc.remarks.get(usize::from(*number)));
        let text: Vec<String> = remarks.map(|remark| self.remark_text(remark)).collect();
        let _ = Shell::open().and_then(|shell| shell.hint(self.window, &text.join("\n"), ""));
    }
    /// Первая строка — чьё и когда, ниже — само примечание строками не шире полусотни знаков.
    fn remark_text(&self, remark: &Remark) -> String {
        let mut date = remark.date.get(..10).unwrap_or("").split('-');
        let date = match (date.next(), date.next(), date.next()) {
            (Some(year), Some(month), Some(day)) if day.len() == 2 => format!("{day}.{month}.{year}"),
            _ => String::new(),
        };
        let who = if remark.author.is_empty() { self.words.say("remark.title") } else { &remark.author };
        let mut out = if date.is_empty() { String::from(who) } else { format!("{who}, {date}") };
        for line in remark.text.lines() {
            let mut long = 0;
            out.push('\n');
            for word in line.split(' ') {
                let count = word.chars().count();
                if long > 0 && long + count > 52 {
                    out.push('\n');
                    long = 0;
                } else if long > 0 {
                    out.push(' ');
                }
                out += word;
                long += count + 1;
            }
        }
        out
    }
    fn talk_under(&self, x: i32, y: i32) -> u16 {
        let (x, y) = self.spot(x, y);
        let at = self.flow.hit(&self.doc, &self.book, x, y);
        let (left, top, high) = self.flow.caret(&self.doc, &self.book, at);
        if !(top..top + high).contains(&y) || (x - left).abs() > 700.0 {
            return 0;
        }
        // Ближайшее место — между двумя буквами: указатель стоит на той, в чью сторону он сдвинут.
        let text = self.doc.text(at.para);
        let on = if x >= left { text[at.at..].chars().next().map(|sign| at.at + sign.len_utf8()) } else { Some(at.at).filter(|at| *at > 0) };
        on.map_or(0, |on| self.doc.chars.get(self.doc.style_at(Pos { at: on, ..at })).talk)
    }

    // ---- Мышь на границах ----

    /// Надпись, в которой стоит курсор: номер вложения и её место на ленте.
    fn own_frame(&self) -> Option<(usize, [f32; 4])> {
        let root = self.root();
        let object = self.doc.objects.iter().position(|object| matches!(object, Object::Frame(frame) if frame.home == root && root != 0))?;
        self.flow.shows.iter().find(|show| show.object == object).map(|show| (object, show.place))
    }
    /// Надпись с курсором выбрана целиком.
    pub(super) fn whole_frame(&self) -> bool {
        self.whole.is_some() && self.own_frame().map(|(object, _)| object) == self.whole
    }
    /// Граница столбца под указателем.
    fn column_under(&self, mouse: &Mouse) -> Option<Column> {
        let (x, y) = self.spot(mouse.x, mouse.y);
        let near = 4.0 / self.sheet.scale();
        for show in self.flow.shows.iter().rev() {
            let Some(tale) = self.flow.tales.get(show.tale) else { continue };
            let inside = |cell: &&engine::flow::Spot| (show.y + cell.y..show.y + cell.y + cell.h).contains(&y) && (show.x + cell.x + cell.w - x).abs() < near;
            // Внутренняя таблица лежит позже внешней: её граница ближе к человеку.
            let Some(cell) = tale.cells.iter().rev().find(inside) else { continue };
            let grid = &self.doc.grids[cell.grid];
            let at = grid.column(cell.row, cell.cell) + usize::from(grid.rows[cell.row].cells[cell.cell].wide);
            let now = show.x + cell.x + cell.w;
            let left = now - grid.columns.get(at - 1).copied().unwrap_or(0) as f32;
            let most = match grid.columns.get(at) {
                Some(next) => now + *next as f32 - LEAST,
                None => (self.doc.page.width.saturating_sub(self.doc.page.left)) as f32,
            };
            let page = self.flow.page_at(y);
            let mine = tale.cells.iter().filter(|one| one.grid == cell.grid && self.flow.page_at(show.y + one.y) == page);
            let (top, bottom) = mine.fold((f32::MAX, f32::MIN), |out, one| (out.0.min(show.y + one.y), out.1.max(show.y + one.y + one.h)));
            return Some(Column { grid: cell.grid, at, left, now, least: (left + LEAST).min(now), most: most.max(now), top, bottom, shift: x - now, y: mouse.y });
        }
        None
    }
    /// Край или угол надписи под указателем.
    fn hand_under(&self, mouse: &Mouse) -> Option<Hand> {
        let (object, old) = self.own_frame()?;
        let at = dots(&self.sheet, &self.doc, old);
        let side = match grips(at).into_iter().find(|(_, grip)| self.whole == Some(object) && grip.inside(-2).has(mouse.x, mouse.y)) {
            Some((side, _)) => side,
            None if at.inside(-4).has(mouse.x, mouse.y) && !at.inside(4).has(mouse.x, mouse.y) => (0, 0),
            None => return None,
        };
        Some(Hand { object, side, from: self.spot(mouse.x, mouse.y), old, now: old })
    }
    /// Мышь у границы столбца или у края надписи. `true` — она занята этим, документу не достаётся.
    pub(super) fn over_edge(&mut self, mouse: &Mouse) -> bool {
        let (x, y) = self.spot(mouse.x, mouse.y);
        if let Some(mut split) = self.split {
            self.stain_split();
            match &mut split {
                Split::Column(column) => (column.now, column.y) = ((x - column.shift).clamp(column.least, column.most), mouse.y),
                // За край двигают только то, что стоит поверх листа: надпись в строке ходит вместе со строкой.
                Split::Frame(hand) if hand.side == (0, 0) && self.doc.float(hand.object).is_none() => {}
                Split::Frame(hand) => hand.pull(x, y),
            }
            self.split = Some(split);
            self.stain_split();
            if mouse.down & 1 == 0 {
                self.split = None;
                self.let_go(split);
            }
            return true;
        }
        let found = if self.dragging || mouse.down & !1 != 0 { None } else { self.hand_under(mouse).map(Split::Frame).or_else(|| self.column_under(mouse).map(Split::Column)) };
        if self.grip != found.is_some() {
            self.grip = found.is_some();
            let _ = self.screen.pointer(self.window, if self.grip { SCREEN_HAND } else { SCREEN_ARROW });
        }
        if mouse.pressed(1) && found.is_some() {
            self.split = found;
            if let Some(Split::Frame(hand)) = found {
                // Взялись за край — выбрана вся надпись, а не слова в ней.
                if self.selection().is_some() {
                    self.go(self.at, false);
                }
                self.whole = Some(hand.object);
            }
            self.stain_split();
            return true;
        }
        false
    }
    /// Кнопку отпустили: новая ширина столбца, новое место или размер надписи.
    fn settle_column(&mut self, column: Column) {
        let wide = round(column.now - column.left).max(1) as u32;
        self.doc.regrid(column.grid, self.at, |grid| {
            let old = core::mem::replace(&mut grid.columns[column.at - 1], wide);
            if let Some(next) = grid.columns.get_mut(column.at) {
                *next = (*next + old).saturating_sub(wide).max(LEAST as u32 / 2);
            }
        });
    }
    fn let_go(&mut self, split: Split) {
        // Просто щёлкнули: менять в документе нечего. Надпись при этом выбрана целиком.
        if matches!(split, Split::Frame(hand) if hand.now == hand.old) {
            return;
        }
        self.before();
        self.typing = false;
        match split {
            Split::Column(column) => self.settle_column(column),
            Split::Frame(hand) => {
                if let Some(Object::Frame(frame)) = self.doc.objects.get(hand.object) {
                    let mut frame = frame.clone();
                    let by = |at: usize| round(hand.now[at] - hand.old[at]);
                    frame.width = round(hand.now[2]).max(1) as u32;
                    if hand.side.1 != 0 {
                        // Выше текста — высота такая, как вытянули; ниже — ровно по тексту: прятать его нельзя.
                        frame.height = round(hand.now[3]).max(1) as u32;
                        frame.grows = frame.height <= frame.tall;
                    }
                    if let Some(float) = &mut frame.float {
                        // Прижатое к краю отпускаем: теперь оно стоит там, куда его поставили.
                        if float.across.side.is_some() && by(0) != 0 {
                            float.across = Hold { base: Base::Text, shift: round(hand.old[0]), side: None };
                        }
                        float.across.shift += by(0);
                        if float.down.side.is_some() && by(1) != 0 {
                            let para = self.doc.owner(frame.home).map_or(0, |at| at.para);
                            float.down = Hold { base: Base::Text, shift: round(hand.old[1] - self.flow.line_top(para, 0)), side: None };
                        }
                        float.down.shift += by(1);
                    }
                    self.doc.change_object(hand.object, self.at, Object::Frame(frame));
                }
            }
        }
        self.lay_out();
        self.stain_all();
        self.awake();
    }
    /// Подпись с размером: белым по лиловому. `above` и `below` — где ей стоять, если там нет слов.
    fn label(&self, text: String, middle: i32, ys: [i32; 2]) -> (Rect, String) {
        let size = self.sheet.size;
        let left = if self.bar.visible() { super::bar::WIDE } else { 0 };
        let mut busy = Vec::from([self.info.place(size)]);
        let (low, high) = (ys[0].min(ys[1]), ys[0].max(ys[1]) + 30);
        self.flow.rows(self.sheet.tape(low), self.sheet.tape(high), &mut |row| busy.push(dots(&self.sheet, &self.doc, row)));
        (label_place(self.screen.width(BODY, &text) + 32, middle, ys, Rect::new(left, 0, size.0 - left, size.1), &busy), text)
    }
    /// Рамка надписи с курсором или то, что ведёт мышь.
    pub(super) fn marks(&self) -> Marks {
        let mut out = Marks::default();
        match self.split {
            Some(Split::Column(column)) => {
                let at = dots(&self.sheet, &self.doc, [column.now, column.top, 0.0, column.bottom - column.top]);
                // На шестнадцать точек дальше таблицы с каждого конца.
                out.fills.push((Rect::new(at.x - 1, at.y - 16, 2, at.h + 32), true));
                let size = format!("{} {}", centimeters(column.now - column.left, &self.words), self.words.say("unit.cm"));
                out.label = Some(self.label(size, at.x, [at.bottom() + 28, at.y - 64]));
            }
            Some(Split::Frame(hand)) => {
                let at = dots(&self.sheet, &self.doc, hand.now);
                outline(at, 1, 2, &mut out.fills);
                // Из квадратиков остаётся тот, за который взялись.
                for (_, grip) in grips(at).into_iter().filter(|(side, _)| *side == hand.side) {
                    out.fills.extend([(grip, true), (grip.inside(2), false)]);
                }
                let size = format!("{} × {} {}", centimeters(hand.now[2], &self.words), centimeters(hand.now[3], &self.words), self.words.say("unit.cm"));
                out.label = Some(self.label(size, at.x + at.w / 2, [at.y - 40, at.bottom() + 10]));
            }
            None => {
                out.head = self.head_mark().map(|(rule, x, text, _)| (rule, x, text));
                if let Some((object, place)) = self.own_frame() {
                    let at = dots(&self.sheet, &self.doc, place);
                    if self.whole != Some(object) {
                        // Внутри пишут: тонкая линия, чтобы не спорить с курсором.
                        outline(at, 3, 1, &mut out.fills);
                    } else {
                        outline(at, 1, 2, &mut out.fills);
                        for (_, grip) in grips(at) {
                            out.fills.extend([(grip, true), (grip.inside(2), false)]);
                        }
                    }
                }
            }
        }
        out
    }
    /// Колонтитул, в котором курсор: его рассказ и страница.
    pub(super) fn live_head(&self) -> Option<(usize, usize)> {
        if !matches!(self.spot_kind(), Spot::Top | Spot::Foot) {
            return None;
        }
        self.flow.shown(self.at.para).map(|show| (show.tale, show.page))
    }
    /// Черта у этого колонтитула, где начинается его название, само название и место всего вместе с колонтитулом. Черта — между ним и
    /// текстом страницы: под верхним, над нижним.
    fn head_mark(&self) -> Option<(Rect, i32, String, Rect)> {
        self.live_head()?;
        let show = self.flow.shown(self.at.para)?;
        let top = self.spot_kind() == Spot::Top;
        let page = &self.doc.page;
        let wide = page.width.saturating_sub(page.left + page.right) as f32;
        let at = dots(&self.sheet, &self.doc, [0.0, show.y, wide, self.flow.tales[show.tale].high]);
        let text = self.words.say(if top { "insert.top" } else { "insert.foot" });
        let x = at.right() - self.screen.width(SMALL, text);
        let y = if top { at.bottom() + 10 } else { at.y - 11 };
        let whole = Rect::new(at.x, at.y.min(y - 10), at.w, at.h + 21);
        Some((Rect::new(at.x, y, (x - 10 - at.x).max(0), 1), x, text.into(), whole))
    }
    /// Место того, что вид меняет от одного курсора: рамки с квадратиками вокруг надписи или колонтитула с его чертой. Пока надпись тянут,
    /// квадратиков нет: вместо них — новая граница.
    pub(super) fn framed_place(&self) -> Option<Rect> {
        if let Some((.., whole)) = self.head_mark() {
            return Some(whole);
        }
        let (object, place) = self.own_frame().filter(|_| !matches!(self.split, Some(Split::Frame(_))))?;
        // У выбранной целиком место шире на квадратики — так видно, что вид переменился.
        Some(dots(&self.sheet, &self.doc, place).inside(if self.whole == Some(object) { -6 } else { -4 }))
    }
    fn stain_split(&mut self) {
        let marks = self.marks();
        // На точку шире: сглаженный край ложится и на соседние точки.
        for place in marks.fills.iter().map(|(place, _)| place).chain(marks.label.iter().map(|(place, _)| place)) {
            self.stain(place.inside(-1));
        }
    }
}
impl Hand {
    /// Указатель передвинулся: сдвинуть взятые края. Противоположные стоят на месте.
    fn pull(&mut self, x: f32, y: f32) {
        let (dx, dy) = (x - self.from.0, y - self.from.1);
        let [left, top, wide, high] = self.old;
        if self.side == (0, 0) {
            self.now = [left + dx, top + dy, wide, high];
            return;
        }
        let side = |side: i8, from: f32, long: f32, by: f32| match side {
            -1 => {
                let by = by.min(long - SMALL_FRAME);
                (from + by, long - by)
            }
            1 => (from, (long + by).max(SMALL_FRAME)),
            _ => (from, long),
        };
        let (across, down) = (side(self.side.0, left, wide, dx), side(self.side.1, top, high, dy));
        self.now = [across.0, down.0, across.1, down.1];
    }
}
/// Начало знака, который кончается в `at`.
fn walk_sign(text: &str, at: usize) -> usize {
    text[..at].char_indices().next_back().map_or(0, |(place, _)| place)
}
