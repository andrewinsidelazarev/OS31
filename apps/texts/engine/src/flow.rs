//! Поток: весь документ, разложенный по строкам, таблицам и листам, и ответы на вопросы «где».
//!
//! Раскладка (`layout`) умеет один абзац. Поток держит раскладку ВСЕХ абзацев и следит, чтобы она не отставала от
//! документа: после правки заново раскладывается только изменённый абзац (у него документ сбрасывает высоту `tall`
//! в ноль), остальные сдвигаются.
//!
//! ЛЕНТА. Документ вытянут в одну ленту: пустые поля между страницами на ней не показаны. Поток знает:
//! - где на ленте стоит каждый абзац, каждая строка и ячейка;
//! - с какого места начинается каждый ЛИСТ (`leaves`);
//! - в какое место текста попал щелчок мыши (`hit`) и где рисовать курсор (`caret`).
//!
//! РАССКАЗЫ (`Tale`). Основной текст — один рассказ, каждый колонтитул, сноска и надпись — свой. Место абзаца отсчитано от начала
//! его рассказа. А где рассказ стоит на ленте, говорит ПОКАЗ (`Show`): у колонтитула их столько, сколько страниц.
//!
//! СТЫК СТРАНИЦ. Если в документе есть колонтитулы или на странице есть сноски, между страницами на ленте стоят: сноски, нижний
//! колонтитул, черта, верхний колонтитул следующей страницы. Нет ни того, ни другого — только черта.
//!
//! РАЗБИВКА НА ЛИСТЫ. Строки кладутся на лист, пока помещаются. Правила, как в Word:
//! 1. «Висячие строки»: абзац не оставляет на листе одну строку — ни внизу (первую), ни вверху следующего (последнюю).
//!    Рвётся он так, чтобы с каждой стороны было хотя бы две.
//! 2. «Не отрывать от следующего»: заголовок не остаётся последним на листе — он уходит на следующий вместе с началом
//!    абзаца, который идёт за ним.
//! 3. «С новой страницы»: абзац начинает лист.
//! 4. Сноска стоит на той же странице, что и ссылка на неё: место под неё отнимается у текста.
//! 5. Ряд таблицы, который не поместился, рвётся по строкам, а если ему это запрещено — уходит на следующий лист целиком.
//!    Ряды-заголовки повторяются на каждом листе (`Echo`).

use crate::doc::{Align, Base, Doc, Hold, Object, Pos, Wrap};
use crate::fonts::Book;
use crate::layout::{Block, Laid, Pages, lay, signs, step};
use crate::mesh::Mesh;
use crate::table::{BOTTOM, LEFT, RIGHT, Stand, TOP};
use alloc::{collections::BTreeMap, string::String, vec::Vec};

/// Просвет вокруг колонтитулов и сносок на ленте, твипы.
const GAP: f32 = 150.0;
/// От текста до черты над сносками; от неё до первой сноски остаётся 120.
const ABOVE: f32 = 180.0;
/// «Нет такого»: у показа без текста, у вложения без номера.
pub const NONE: usize = usize::MAX;

/// Строка абзаца.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Place {
    pub para: usize,
    pub line: usize,
}
/// Лист: с какой строки начинается, на какой высоте ленты черта перед ним и где начинается его текст.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Leaf {
    pub start: Place,
    pub line: f32,
    pub top: f32,
}
/// Ячейка — или часть ячейки, которую порвал конец страницы. Место — от начала рассказа.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Spot {
    pub grid: usize,
    pub row: usize,
    pub cell: usize,
    pub home: u32,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// Абзацы ячейки, первый и последний.
    pub first: usize,
    pub last: usize,
}
impl Spot {
    fn has(&self, x: f32, y: f32) -> bool {
        (self.x..self.x + self.w).contains(&x) && (self.y..self.y + self.h).contains(&y)
    }
}
/// Кусок рассказа: абзац или целая таблица.
#[derive(Clone, PartialEq, Debug)]
pub struct Chunk {
    pub top: f32,
    pub first: usize,
    pub last: usize,
    /// Её ячейки в `Tale::cells`; у абзаца — пусто.
    pub cells: (usize, usize),
}
/// То, что стоит поверх листа или рамкой в строке.
#[derive(Clone, PartialEq, Debug)]
pub struct Over {
    pub object: usize,
    /// К какому абзацу привязано.
    pub para: usize,
    pub place: [f32; 4],
    pub under: bool,
}
/// Повтор рядов-заголовков на следующей странице: те же ячейки, сдвинутые на `down`.
#[derive(Clone, PartialEq, Debug)]
pub struct Echo {
    pub first: usize,
    pub last: usize,
    pub cells: (usize, usize),
    pub top: f32,
    pub down: f32,
    pub high: f32,
}
#[derive(Default, PartialEq, Debug)]
pub struct Tale {
    pub home: u32,
    pub first: usize,
    pub last: usize,
    pub high: f32,
    pub chunks: Vec<Chunk>,
    pub cells: Vec<Spot>,
    pub overs: Vec<Over>,
    pub echoes: Vec<Echo>,
}
/// Чем показан рассказ.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role {
    Body,
    Head,
    Note,
    Frame,
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Show {
    pub role: Role,
    /// Какой рассказ; у картинки его нет.
    pub tale: usize,
    /// Где на ленте его начало.
    pub x: f32,
    pub y: f32,
    pub page: usize,
    /// Надпись или картинка: номер вложения и вся её рамка — `left, top, width, height`.
    pub object: usize,
    pub place: [f32; 4],
    pub under: bool,
}

#[derive(Default)]
pub struct Flow {
    /// Раскладка каждого абзаца и его место — от начала рассказа.
    pub laid: Vec<Laid>,
    pub spots: Vec<(f32, f32)>,
    pub tales: Vec<Tale>,
    pub shows: Vec<Show>,
    pub leaves: Vec<Leaf>,
    /// Высоты чёрточек, отделяющих сноски от текста.
    pub rules: Vec<f32>,
    /// Колонтитул на какой странице сейчас правят: он виден на всех, а курсор нужен на одной.
    pub page: usize,
    height: f32,
    /// Для какого листа всё разложено.
    paper: Option<(crate::doc::Page, Option<Mesh>)>,
}

/// Страница, которую сейчас заполняем.
struct Pager {
    page: usize,
    /// Где начался её текст и сколько места под него.
    top: f32,
    room: f32,
    /// Сноски, на которые на ней уже сослались, и сколько места они заняли.
    notes: Vec<usize>,
    taken: f32,
}
impl Pager {
    fn limit(&self) -> f32 {
        self.top + self.room - self.taken + 0.5
    }
    fn used(&self, y: f32) -> bool {
        y > self.top + 0.5
    }
}
/// Ячейка, чьи ряды ещё не кончились.
struct Open {
    /// Её часть на этой странице — в `Tale::cells`.
    spot: usize,
    home: u32,
    first: usize,
    last: usize,
    /// Последний ряд, который она занимает.
    end: usize,
    pad: [i32; 4],
    stand: Stand,
    /// Где кончается её содержимое вместе с нижним полем.
    bottom: f32,
    torn: bool,
}
/// Неделимый кусок содержимого ячейки: строка абзаца или вложенная таблица.
struct Unit {
    para: usize,
    /// Строка; у таблицы — `NONE`.
    line: usize,
    top: f32,
    bottom: f32,
}

/// Расстановка: всё, что нужно, пока документ раскладывается по ленте.
struct Press<'a> {
    doc: &'a Doc,
    book: &'a Book,
    laid: Vec<Laid>,
    spots: Vec<(f32, f32)>,
    /// Какие абзацы пришлось разложить заново.
    changed: Vec<usize>,
    stale: Vec<bool>,
    labels: Vec<(usize, String)>,
    pages: Pages,
    tales: Vec<Tale>,
    /// Рассказ каждого отдельного места и его абзацы.
    known: BTreeMap<u32, usize>,
    ranges: BTreeMap<u32, (usize, usize)>,
    shows: Vec<Show>,
    leaves: Vec<Leaf>,
    rules: Vec<f32>,
    /// Сноски, которые встанут в конце документа.
    ends: Vec<usize>,
    /// Насколько выросли надписи: по номерам вложений.
    grown: Vec<(usize, u32)>,
    width: f32,
}

impl Press<'_> {
    /// Разложить абзац, если его раскладка устарела или досталась ему от другой ширины.
    fn ready(&mut self, para: usize, width: f32, around: &[Block]) {
        let label = self.labels.binary_search_by_key(&para, |(owner, _)| *owner).map_or("", |at| self.labels[at].1.as_str());
        let one = &self.laid[para];
        if self.stale[para] || one.lines.is_empty() || one.room != width || one.label != label || one.around != around {
            self.laid[para] = lay(self.doc, para, self.book, width, label, self.pages, around);
            self.stale[para] = false;
            self.changed.push(para);
        }
    }
    /// Первые строки абзаца, который встанет следующим: по ним видно, не останется ли заголовок без текста.
    fn head_of(&mut self, para: usize, home: u32, width: f32) -> f32 {
        let own = self.doc.paras[para].home;
        let mut width = width;
        if own != home
            && let Some((grid, row, cell)) = self.doc.seat(own)
        {
            let grid = &self.doc.grids[grid];
            let one = &grid.rows[row].cells[cell];
            width = (grid.span(grid.column(row, cell), usize::from(one.wide)) as i32 - one.pad[LEFT] - one.pad[RIGHT]).max(100) as f32;
        }
        if self.stale[para] || self.laid[para].lines.is_empty() || self.laid[para].room != width {
            self.ready(para, width, &[]);
        }
        let one = &self.laid[para];
        one.lines[1.min(one.lines.len() - 1)].top + one.lines[1.min(one.lines.len() - 1)].height
    }
    /// Рассказ этого места: сноска, колонтитул, надпись. Раскладывается один раз.
    fn tale(&mut self, home: u32, width: f32) -> Option<usize> {
        if let Some(known) = self.known.get(&home) {
            return Some(*known).filter(|known| *known != NONE);
        }
        let (first, last) = *self.ranges.get(&home)?;
        self.known.insert(home, NONE); // надпись, которая стоит сама в себе, дальше не пойдёт
        let mut tale = Tale { home, first, last, ..Tale::default() };
        tale.high = self.column(&mut tale, (first, last), home, (0.0, 0.0), width, None);
        self.tales.push(tale);
        self.known.insert(home, self.tales.len() - 1);
        Some(self.tales.len() - 1)
    }
    /// Вложения абзаца: номер каждого и где оно в тексте.
    fn objects(&self, para: usize) -> Vec<(usize, usize)> {
        let mut at = 0;
        let runs = self.doc.paras[para].runs.iter().map(|run| {
            at += run.len as usize;
            (usize::from(run.object), at - run.len as usize)
        });
        runs.filter(|(object, _)| *object != 0 && *object <= self.doc.objects.len()).map(|(object, at)| (object - 1, at)).collect()
    }
    /// Высота надписи: выросла вместе с текстом или осталась как задана.
    fn frame(&mut self, object: usize) -> f32 {
        let Object::Frame(frame) = &self.doc.objects[object] else { return 0.0 };
        let inner = (frame.width as i32 - frame.pad[LEFT] - frame.pad[RIGHT]).max(200) as f32;
        let tale = self.tale(frame.home, inner);
        let text = tale.map_or(0.0, |tale| self.tales[tale].high) + (frame.pad[TOP] + frame.pad[BOTTOM]) as f32;
        let high = if frame.grows { text } else { frame.height as f32 };
        if !self.grown.iter().any(|(one, _)| *one == object) {
            self.grown.push((object, text as u32));
        }
        high
    }
    /// Расставить абзацы и таблицы места `home` столбиком. Ответ — где он кончился.
    fn column(&mut self, tale: &mut Tale, (first, last): (usize, usize), home: u32, (x, y): (f32, f32), width: f32, mut pager: Option<&mut Pager>) -> f32 {
        let own = home == tale.home;
        let (mut para, mut y) = (first, y);
        let mut around: Vec<Block> = Vec::new(); // что приходится обходить; места — от начала рассказа
        while para <= last {
            around.retain(|block| block.bottom > y);
            let grid = if self.doc.paras[para].home == home { None } else { self.doc.lift(self.doc.paras[para].home, home).and_then(|cell| self.doc.seat(cell)) };
            let (cells, from) = (tale.cells.len(), para);
            let top;
            if let Some((grid, ..)) = grid {
                // Таблица рядом с надписью не стоит — уходит под неё.
                y = around.iter().map(|block| block.bottom).fold(y, f32::max);
                (para, y) = self.table(tale, grid, (para, last), (x, y), width, pager.as_deref_mut());
                top = tale.cells.get(cells).map_or(y, |cell| cell.y);
            } else {
                y = self.para(tale, para, last, (x, y), width, &mut around, pager.as_deref_mut());
                (top, para) = (self.spots[para].1, para + 1);
            }
            if own {
                tale.chunks.push(Chunk { top, first: from, last: para - 1, cells: (cells, tale.cells.len()) });
            }
        }
        around.iter().map(|block| block.bottom).fold(y, f32::max)
    }
    /// Поставить один абзац. Ответ — где он кончился.
    #[allow(clippy::too_many_arguments)]
    fn para(&mut self, tale: &mut Tale, para: usize, last: usize, (x, mut y): (f32, f32), width: f32, around: &mut Vec<Block>, mut pager: Option<&mut Pager>) -> f32 {
        let doc = self.doc;
        let shape = doc.shapes.get(doc.paras[para].shape);
        let objects = self.objects(para);
        let turn = |it: &mut Self, pager: &mut Pager, around: &mut Vec<Block>, y: f32, line: usize| {
            let y = around.iter().map(|block| block.bottom).fold(y, f32::max);
            around.clear();
            it.turn(pager, y, Place { para, line })
        };
        if let Some(pager) = pager.as_deref_mut().filter(|pager| shape.page_before && pager.used(y)) {
            y = turn(self, pager, around, y, 0);
        }
        // Сноски абзаца: где на них ссылаются и какой они высоты.
        let mut notes = Vec::new();
        if pager.is_some() {
            for (object, at) in &objects {
                let Object::Note { home, end, .. } = doc.objects[*object] else { continue };
                let Some(note) = self.tale(home, self.width) else { continue };
                if end { self.ends.push(note) } else { notes.push((*at as u32, note, self.tales[note].high)) }
            }
        }
        let overs = tale.overs.len();
        loop {
            tale.overs.truncate(overs);
            let blocks = around.len();
            for (object, _) in &objects {
                self.over(tale, para, *object, (x, y), width, around, pager.as_deref());
            }
            let near: Vec<Block> = around.iter().map(|block| Block { left: round(block.left - x), right: round(block.right - x), top: round(block.top - y), bottom: round(block.bottom - y), whole: block.whole }).collect();
            self.ready(para, width, &near);
            self.laid[para].gaps.clear();
            let Some(pager) = pager.as_deref_mut() else { break };
            let again = |it: &mut Self, pager: &mut Pager, around: &mut Vec<Block>, y: f32| {
                around.truncate(blocks);
                turn(it, pager, around, y, 0)
            };
            // Заголовок с «не отрывать»: вместе с ним на листе должны поместиться две первые строки следующего абзаца.
            if shape.keep_next && pager.used(y) && para < last {
                let whole = self.laid[para].height + self.head_of(para + 1, doc.paras[para].home, width);
                if y + whole > pager.limit() && whole <= pager.room {
                    y = again(self, pager, around, y);
                    continue;
                }
            }
            if self.lines(para, y, pager, &notes, around) {
                break;
            }
            y = again(self, pager, around, y);
        }
        self.spots[para] = (x, y);
        // Рамки, которые стоят прямо в строке: их место известно только теперь.
        for (object, at) in objects.iter().filter(|(object, _)| matches!(&doc.objects[*object], Object::Frame(frame) if frame.float.is_none())) {
            let Object::Frame(frame) = &doc.objects[*object] else { continue };
            let one = &self.laid[para];
            let line = one.lines.iter().rposition(|row| row.from as usize <= *at).unwrap_or(0);
            let row = one.lines[line];
            let mut pen = row.x;
            signs(doc, para, self.book, self.pages, row.from as usize, *at, &mut |sign| pen += step(&sign, pen, row.stretch));
            let high = frame.high() as f32;
            tale.overs.push(Over { object: *object, para, place: [x + pen, y + one.line_top(line) + row.ascent - high, frame.width as f32, high], under: false });
        }
        y + self.laid[para].tall()
    }
    /// Разложить строки абзаца по листам. `false` — на этом листе ему не начаться: нужен новый.
    fn lines(&mut self, para: usize, y: f32, pager: &mut Pager, notes: &[(u32, usize, f32)], around: &mut Vec<Block>) -> bool {
        let count = self.laid[para].lines.len();
        let (mut line, mut y) = (0, y); // `y` — верх абзаца с учётом уже сделанных разрывов
        while line < count {
            let rows = &self.laid[para].lines;
            let cost = |to: usize| {
                let (from, to) = (rows[line].from, rows[to].to.max(rows[to].from + 1));
                let mine = notes.iter().filter(|(at, ..)| *at >= from && *at < to);
                mine.enumerate().map(|(i, (.., high))| high + if i == 0 && pager.notes.is_empty() { 2.0 * GAP } else { 0.0 }).sum::<f32>()
            };
            let mut fit = 0;
            while line + fit < count && y + rows[line + fit].top + rows[line + fit].height + cost(line + fit) <= pager.limit() {
                fit += 1;
            }
            let left = count - line;
            if fit < left {
                // Абзац рвётся. Не оставляем одну строку внизу листа и одну — вверху следующего.
                if left - fit < 2 {
                    fit = left.saturating_sub(2);
                }
                if fit < 2 {
                    fit = 0;
                }
                // На пустом листе хоть что-то класть обязаны: иначе строка выше листа (огромная картинка) зациклит счёт.
                let empty = !pager.used(y + if line == 0 { 0.0 } else { rows[line].top });
                if fit == 0 && empty {
                    fit = if left <= 3 { left } else { 2 }.max(1);
                }
            }
            if fit == 0 && line == 0 {
                return false;
            }
            if fit > 0 {
                let (from, to) = (rows[line].from, rows[line + fit - 1].to.max(rows[line + fit - 1].from + 1));
                for (_, note, high) in notes.iter().filter(|(at, ..)| *at >= from && *at < to) {
                    pager.taken += high + if pager.notes.is_empty() { 2.0 * GAP } else { 0.0 };
                    pager.notes.push(*note);
                }
                line += fit;
            }
            if line < count {
                let end = y + self.laid[para].lines[line].top;
                let low = around.iter().map(|block| block.bottom).fold(end, f32::max);
                around.clear();
                let next = self.turn(pager, low, Place { para, line });
                if next != end {
                    self.laid[para].gaps.push((line, next - end));
                    y += next - end;
                }
            }
        }
        true
    }
    /// Место того, что стоит поверх листа. Обходить его — тоже отсюда.
    #[allow(clippy::too_many_arguments)]
    fn over(&mut self, tale: &mut Tale, para: usize, object: usize, (x, y): (f32, f32), width: f32, around: &mut Vec<Block>, pager: Option<&Pager>) {
        let doc = self.doc;
        let high = match &doc.objects[object] {
            Object::Frame(_) => self.frame(object),
            Object::Picture { height, .. } => *height as f32,
            _ => return,
        };
        let (Some(float), Object::Frame(_) | Object::Picture { .. }) = (doc.objects[object].float(), &doc.objects[object]) else { return };
        let wide = match &doc.objects[object] {
            Object::Frame(frame) => frame.width as f32,
            Object::Picture { width, .. } => *width as f32,
            _ => 0.0,
        };
        let page = &doc.page;
        // Прижать к краю или отступить от начала.
        let put = |hold: Hold, from: f32, room: f32, size: f32| match hold.side {
            None => from + hold.shift as f32,
            Some(side) => from + (room - size) * f32::from(side + 1) / 2.0,
        };
        let (from, room) = match float.across.base {
            Base::Text => (x, width),
            Base::Margin => (0.0, self.width),
            Base::Page => (-(page.left as f32), page.width as f32),
        };
        let left = put(float.across, from, room, wide).min(page.width as f32 - page.left as f32 - wide).max(-(page.left as f32));
        let (top, tall) = pager.map_or((0.0, 0.0), |pager| (pager.top, pager.room));
        let (from, room) = match float.down.base {
            Base::Text => (y, 0.0),
            Base::Margin => (top, tall),
            Base::Page => (top - if pager.is_some() { page.top } else { page.head } as f32, page.height as f32),
        };
        let mut place = put(float.down, from, room, high);
        let wraps = matches!(float.wrap, Wrap::Around | Wrap::Between);
        if let Some(pager) = pager {
            // За край страницы не вылезает, а то, что текст обходит, не поднимается выше своего абзаца: там всё уже стоит.
            place = place.min(pager.limit() - high).max(pager.top);
        }
        if wraps {
            place = place.max(y);
        }
        tale.overs.push(Over { object, para, place: [left, place, wide, high], under: float.wrap == Wrap::Under });
        if wraps {
            let [up, near, down, far] = float.gaps.map(|gap| gap as f32);
            around.push(Block { left: left - near, right: left + wide + far, top: place - up, bottom: place + high + down, whole: float.wrap == Wrap::Between });
        }
    }

    // ---- Таблицы ----

    /// Поставить таблицу, которая начинается с абзаца `first`. Ответ — какой абзац идёт за ней и где она кончилась.
    fn table(&mut self, tale: &mut Tale, number: usize, (first, last): (usize, usize), (x, y): (f32, f32), width: f32, mut pager: Option<&mut Pager>) -> (usize, f32) {
        let doc = self.doc;
        let grid = &doc.grids[number];
        let whole = grid.width() as f32;
        let left = x + match grid.align {
            Some(Align::Center) => (width - whole) / 2.0,
            Some(Align::Right) => width - whole,
            _ => grid.left as f32,
        };
        let edge = |column: usize| left + grid.span(0, column) as f32;
        let heads = Some(grid.rows.iter().take_while(|row| row.head).count()).filter(|heads| *heads < grid.rows.len()).unwrap_or(0);
        let (from, origin) = (tale.cells.len(), y);
        let mut head = None; // что повторять на следующих страницах
        let (mut para, mut y) = (first, y);
        let mut base = f32::MIN; // где на нынешней странице начинаются ряды: ниже повторённого заголовка
        let mut open: Vec<Open> = Vec::new();
        for (row, it) in grid.rows.iter().enumerate() {
            let mark = (tale.cells.len(), tale.overs.len(), open.len(), para);
            // Первый абзац ряда просит новую страницу — просит её за весь ряд.
            let asks = it.cells.first().is_some_and(|cell| cell.home != 0) && doc.shapes.get(doc.paras[para.min(last)].shape).page_before;
            loop {
                tale.cells.truncate(mark.0);
                tale.overs.truncate(mark.1);
                open.truncate(mark.2);
                para = mark.3;
                for (cell, one) in it.cells.iter().enumerate().filter(|(_, one)| one.home != 0) {
                    let begin = para;
                    while para <= last && doc.within(doc.paras[para].home, one.home) {
                        para += 1;
                    }
                    if para == begin {
                        continue;
                    }
                    let column = grid.column(row, cell);
                    let (near, far) = (edge(column), edge(column + usize::from(one.wide)));
                    let spot = tale.cells.len();
                    tale.cells.push(Spot { grid: number, row, cell, home: one.home, x: near, y, w: far - near, h: 0.0, first: begin, last: para - 1 });
                    let pad = one.pad.map(|pad| pad as f32);
                    let bottom = self.column(tale, (begin, para - 1), one.home, (near + pad[LEFT], y + pad[TOP]), (far - near - pad[LEFT] - pad[RIGHT]).max(100.0), None) + pad[BOTTOM];
                    open.push(Open { spot, home: one.home, first: begin, last: para - 1, end: row + grid.tall(row, cell) - 1, pad: one.pad, stand: one.stand, bottom, torn: false });
                }
                let need = |open: &[Open], top: f32| open.iter().filter(|one| one.end == row).map(|one| one.bottom - top).fold(it.high.max(0) as f32, f32::max);
                let high = if it.high < 0 { -it.high as f32 } else { need(&open, y) };
                let high = if high <= 0.0 { 240.0 } else { high };
                let Some(pager) = pager.as_deref_mut() else {
                    y += high;
                    break;
                };
                // Сноски этого ряда встанут на ту страницу, где он начался.
                let mut notes = Vec::new();
                for one in mark.3..para {
                    for (object, _) in self.objects(one) {
                        let Object::Note { home, end, .. } = doc.objects[object] else { continue };
                        let Some(note) = self.tale(home, self.width) else { continue };
                        if end && !self.ends.contains(&note) { self.ends.push(note) } else if !end { notes.push(note) }
                    }
                }
                let cost = notes.iter().map(|note| self.tales[*note].high).sum::<f32>() + if notes.is_empty() || !pager.notes.is_empty() { 0.0 } else { 2.0 * GAP };
                let limit = pager.limit() - cost;
                let fits = y + high <= limit;
                let empty = !pager.used(y) || y <= base + 0.5;
                // Рвать ряд можно, если в каждой его ячейке хоть строка остаётся на этой странице.
                let tears = it.high >= 0 && (empty || !it.whole) && open[mark.2..].iter().all(|one| one.bottom <= limit || self.units(tale, one).first().is_none_or(|unit| unit.bottom + one.pad[BOTTOM] as f32 <= limit));
                if (asks || !fits && !tears) && !empty {
                    tale.cells.truncate(mark.0);
                    tale.overs.truncate(mark.1);
                    open.truncate(mark.2);
                    let limit = pager.limit();
                    y = self.tear(tale, &mut open, pager, limit, y, Place { para: mark.3, line: 0 }, (row >= heads).then_some(head.as_ref()).flatten(), &mut base);
                    continue;
                }
                pager.taken += cost;
                pager.notes.extend(notes);
                if fits || !tears {
                    y += high;
                    break;
                }
                // Рвём по строкам: то, что ниже края листа, уходит на следующий — столько раз, сколько понадобится.
                let (mut top, mut rest) = (y, high);
                for _ in 0..1000 {
                    let limit = pager.limit();
                    if top + rest <= limit {
                        break;
                    }
                    let place = open.iter().flat_map(|one| self.units(tale, one).into_iter().find(|unit| unit.bottom + one.pad[BOTTOM] as f32 > limit)).next();
                    // Ниже края — только пустая высота ряда: на следующий лист уходит она.
                    let place = place.map_or(Place { para: mark.3, line: 0 }, |unit| Place { para: unit.para, line: if unit.line == NONE { 0 } else { unit.line } });
                    let room = limit - top;
                    top = self.tear(tale, &mut open, pager, limit, top, place, (row >= heads).then_some(head.as_ref()).flatten(), &mut base);
                    // Ряду задана высота — на новый лист переходит и её остаток.
                    let spare = if it.high > 0 { (high - room).max(0.0) } else { 0.0 };
                    rest = open.iter().filter(|one| one.end == row).map(|one| one.bottom - top).fold(spare, f32::max);
                }
                y = top + rest;
                break;
            }
            // Ряд стоит. Ячейкам, которые в нём кончились, — их высота; текст, если просили, — в середину или вниз.
            for one in open.iter().filter(|one| one.end == row) {
                tale.cells[one.spot].h = y - tale.cells[one.spot].y;
                let down = (y - one.bottom).max(0.0) * match one.stand { Stand::Top => 0.0, Stand::Middle => 0.5, Stand::Bottom => 1.0 };
                if down > 0.0 && !one.torn {
                    self.shift(tale, (one.first, one.last), (one.spot + 1, tale.cells.len()), down);
                }
            }
            open.retain(|one| one.end != row);
            if row + 1 == heads && base == f32::MIN {
                let high = y - tale.cells.get(from).map_or(origin, |cell| cell.y);
                head = Some(Echo { first, last: para - 1, cells: (from, tale.cells.len()), top: y - high, down: 0.0, high });
            }
        }
        (para, y)
    }
    /// Сдвинуть абзацы, вложенные ячейки и то, что к этим абзацам привязано.
    fn shift(&mut self, tale: &mut Tale, (first, last): (usize, usize), cells: (usize, usize), down: f32) {
        self.spots[first..=last].iter_mut().for_each(|spot| spot.1 += down);
        tale.cells[cells.0..cells.1].iter_mut().filter(|cell| cell.first >= first && cell.last <= last).for_each(|cell| cell.y += down);
        tale.overs.iter_mut().filter(|over| (first..=last).contains(&over.para)).for_each(|over| over.place[1] += down);
    }
    /// Содержимое ячейки по неделимым кускам.
    fn units(&self, tale: &Tale, one: &Open) -> Vec<Unit> {
        let mut out = Vec::new();
        let mut para = one.first;
        while para <= one.last {
            let laid = &self.laid[para];
            if self.doc.paras[para].home == one.home {
                for line in 0..laid.lines.len() {
                    let top = self.spots[para].1 + laid.line_top(line);
                    out.push(Unit { para, line, top: if line == 0 { self.spots[para].1 } else { top }, bottom: top + laid.lines[line].height });
                }
                para += 1;
                continue;
            }
            let from = para;
            while para < one.last && self.doc.paras[para + 1].home != one.home {
                para += 1;
            }
            let inner = tale.cells.iter().filter(|cell| cell.first >= from && cell.last <= para && cell.home != one.home);
            let (top, bottom) = inner.fold((f32::MAX, f32::MIN), |(top, bottom), cell| (top.min(cell.y), bottom.max(cell.y + cell.h)));
            out.push(Unit { para: from, line: NONE, top, bottom });
            para += 1;
        }
        out
    }
    /// Кончилась страница, а ячейки `open` — ещё нет. Всё, что в них ниже `limit`, переезжает на следующую; `low` — ниже этого места на
    /// старой странице уже что-то стоит. Ответ — где на новой продолжаются ряды.
    #[allow(clippy::too_many_arguments)]
    fn tear(&mut self, tale: &mut Tale, open: &mut [Open], pager: &mut Pager, limit: f32, low: f32, place: Place, head: Option<&Echo>, base: &mut f32) -> f32 {
        let mut low = low;
        let cuts: Vec<Option<usize>> = open.iter().map(|one| {
            let units = self.units(tale, one);
            let cut = units.iter().position(|unit| unit.bottom + one.pad[BOTTOM] as f32 > limit);
            if let Some(last) = units[..cut.unwrap_or(units.len())].last() {
                low = low.max((last.bottom + one.pad[BOTTOM] as f32).min(limit));
            }
            cut
        }).collect();
        let mut y = self.turn(pager, low, place);
        // Заголовок таблицы — ещё раз; если он не занимает собой пол-листа.
        if let Some(head) = head.filter(|head| head.high < pager.room / 2.0) {
            tale.echoes.push(Echo { down: y - head.top, ..head.clone() });
            y += head.high;
        }
        *base = y;
        for (one, cut) in open.iter_mut().zip(cuts) {
            let spot = tale.cells[one.spot];
            tale.cells[one.spot].h = low - spot.y;
            if let Some(cut) = cut {
                let units = self.units(tale, one);
                let unit = &units[cut];
                let down = y + one.pad[TOP] as f32 - unit.top;
                let mut from = unit.para;
                if unit.line != NONE && unit.line > 0 {
                    self.laid[unit.para].gaps.push((unit.line, down));
                    from += 1; // сам абзац остался, вниз уехали его строки
                }
                if from <= one.last {
                    self.shift(tale, (from, one.last), (one.spot + 1, tale.cells.len()), down);
                }
                one.bottom += down;
            } else {
                one.bottom = y; // её текст весь на прежней странице
            }
            one.torn = true;
            one.spot = tale.cells.len();
            tale.cells.push(Spot { y, h: 0.0, ..spot });
        }
        y
    }

    // ---- Страницы ----

    fn show(&mut self, role: Role, tale: usize, y: f32, page: usize) -> f32 {
        self.shows.push(Show { role, tale, x: 0.0, y, page, object: NONE, place: [0.0; 4], under: false });
        y + self.tales[tale].high
    }
    /// Колонтитул этой страницы.
    fn head(&mut self, page: usize, foot: bool) -> Option<usize> {
        let home = self.doc.heads.of(page, self.doc.first_page + page as u32, foot);
        if home == 0 { None } else { self.tale(home, self.width) }
    }
    /// Начать страницу: верхний колонтитул и место под текст.
    fn begin(&mut self, pager: &mut Pager, mut y: f32) {
        let page = &self.doc.page;
        let (head, foot) = (self.head(pager.page, false), self.head(pager.page, true));
        if pager.page > 0 && self.doc.heads.any() {
            y += GAP;
        }
        if let Some(head) = head {
            y = self.show(Role::Head, head, y, pager.page) + 2.0 * GAP;
        }
        // Колонтитул выше поля отодвигает текст.
        let edge = |margin: u32, from: u32, tale: Option<usize>| (margin as f32).max(tale.map_or(0.0, |tale| from as f32 + self.tales[tale].high));
        pager.room = (page.height as f32 - edge(page.top, page.head, head) - edge(page.bottom, page.foot, foot)).max(1440.0);
        (pager.top, pager.taken) = (y, 0.0);
        pager.notes.clear();
    }
    /// Закончить страницу: сноски и нижний колонтитул. Ответ — где она кончилась.
    fn close(&mut self, pager: &mut Pager, mut y: f32) -> f32 {
        let notes = core::mem::take(&mut pager.notes);
        let foot = self.head(pager.page, true);
        if notes.is_empty() && foot.is_none() {
            return y + if self.doc.heads.any() { GAP } else { 0.0 };
        }
        if !notes.is_empty() {
            self.rules.push(y + ABOVE);
            y += 2.0 * GAP;
            for note in notes {
                y = self.show(Role::Note, note, y, pager.page);
            }
        }
        if let Some(foot) = foot {
            y = self.show(Role::Head, foot, y + 2.0 * GAP, pager.page);
        }
        y + GAP
    }
    /// Страница кончилась на высоте `y`, следующая начнётся со строки `start`. Ответ — где на ленте её текст.
    fn turn(&mut self, pager: &mut Pager, y: f32, start: Place) -> f32 {
        let line = self.close(pager, y);
        pager.page += 1;
        self.begin(pager, line);
        self.leaves.push(Leaf { start, line, top: pager.top });
        pager.top
    }
    /// Весь документ. Ответ — высота ленты.
    fn all(&mut self) -> f32 {
        let last = self.doc.body() - 1;
        let mut pager = Pager { page: 0, top: 0.0, room: 0.0, notes: Vec::new(), taken: 0.0 };
        self.tales.push(Tale { home: 0, last, ..Tale::default() });
        self.shows.push(Show { role: Role::Body, tale: 0, x: 0.0, y: 0.0, page: 0, object: NONE, place: [0.0; 4], under: false });
        self.begin(&mut pager, 0.0);
        self.leaves.push(Leaf { start: Place { para: 0, line: 0 }, line: 0.0, top: pager.top });
        let mut body = Tale { home: 0, last, ..Tale::default() };
        let mut y = self.column(&mut body, (0, last), 0, (0.0, pager.top), self.width, Some(&mut pager));
        // Сноски в конце документа: их место — сразу за текстом.
        let mut ends = core::mem::take(&mut self.ends);
        ends.dedup();
        for (i, note) in ends.into_iter().enumerate() {
            if i == 0 {
                self.rules.push(y + ABOVE);
                y += 2.0 * GAP;
            }
            if y + self.tales[note].high > pager.limit() && pager.used(y) {
                y = self.turn(&mut pager, y, Place { para: last, line: self.laid[last].lines.len() });
            }
            y = self.show(Role::Note, note, y, pager.page);
        }
        let y = self.close(&mut pager, y);
        body.high = y;
        self.tales[0] = body;
        y
    }
    /// Показать всё, что стоит поверх листа, — у каждого показа своего рассказа.
    fn frames(&mut self) {
        let mut at = 0;
        while at < self.shows.len() && self.shows.len() < 20_000 {
            let show = self.shows[at];
            at += 1;
            let Some(tale) = self.tales.get(show.tale) else { continue };
            for over in &tale.overs {
                let [x, y, wide, high] = over.place;
                let place = [show.x + x, show.y + y, wide, high];
                let (inner, pad) = match &self.doc.objects[over.object] {
                    Object::Frame(frame) => (self.known.get(&frame.home).copied().unwrap_or(NONE), [frame.pad[LEFT] as f32, frame.pad[TOP] as f32]),
                    _ => (NONE, [0.0; 2]),
                };
                let page = if show.role == Role::Body { self.leaves.partition_point(|leaf| leaf.line <= place[1]).saturating_sub(1) } else { show.page };
                self.shows.push(Show { role: Role::Frame, tale: inner, x: place[0] + pad[0], y: place[1] + pad[1], page, object: over.object, place, under: over.under });
            }
        }
    }
}
fn round(value: f32) -> f32 {
    crate::num::round(value) as f32
}

/// Какой кусок ленты изменился, твипы.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Change {
    pub from: f32,
    pub to: f32,
}

impl Flow {
    pub fn new() -> Flow {
        Flow::default()
    }
    /// Привести раскладку в соответствие с документом. Ответ — какой кусок ленты стал другим, или `None`, если всё на месте.
    pub fn sync(&mut self, doc: &mut Doc, book: &Book) -> Option<Change> {
        // Сменился лист или поля — всё раскладывается заново.
        if self.paper != Some((doc.page, doc.mesh)) || self.laid.len() + doc.shifts.iter().map(|shift| shift.added).sum::<usize>() < doc.shifts.iter().map(|shift| shift.removed).sum::<usize>() {
            self.paper = Some((doc.page, doc.mesh));
            self.laid.clear();
            self.spots.clear();
            doc.shifts.clear();
            doc.paras.iter_mut().for_each(|para| para.tall = 0);
        }
        // Где прибавились и убавились абзацы — то же самое делаем со своими списками.
        let mut changed = self.leaves.is_empty() || !doc.shifts.is_empty() || doc.moved;
        for shift in doc.shifts.drain(..) {
            let at = shift.at.min(self.laid.len());
            let end = (at + shift.removed).min(self.laid.len());
            self.laid.splice(at..end, core::iter::repeat_with(Laid::default).take(shift.added));
            self.spots.splice(at..end, core::iter::repeat_n((-1.0, -1.0), shift.added));
        }
        self.laid.resize_with(doc.paras.len(), Laid::default);
        self.spots.resize(doc.paras.len(), (-1.0, -1.0));
        // Номера сносок и списков считаются по всему документу: вставили один — сдвинулись у всех, кто ниже.
        let counts = doc.numbers();
        let same = !changed && counts == doc.counts;
        if counts != doc.counts {
            let moved = |object: u16| usize::from(object).checked_sub(1).is_some_and(|at| counts.get(at) != doc.counts.get(at));
            for para in &mut doc.paras {
                if para.runs.iter().any(|run| moved(run.object)) {
                    para.tall = 0;
                }
            }
            doc.counts = counts;
        }
        let labels = doc.labels();
        let label = |para: usize| labels.binary_search_by_key(&para, |(owner, _)| *owner).map_or("", |at| labels[at].1.as_str());
        changed |= (0..doc.paras.len()).any(|para| doc.paras[para].tall == 0 || self.laid[para].lines.is_empty() && doc.paras[para].home == 0 || self.laid[para].label != label(para) && doc.paras[para].home == 0);
        if !changed {
            return None;
        }
        if same && let Some(change) = self.quick(doc, book, label) {
            return Some(change).filter(|change| change.from <= change.to);
        }
        doc.moved = false;
        let old = (self.spots.clone(), core::mem::take(&mut self.shows), core::mem::take(&mut self.leaves), core::mem::take(&mut self.tales), self.height);
        let gaps: Vec<(usize, Vec<(usize, f32)>)> = self.laid.iter().enumerate().filter(|(_, one)| !one.gaps.is_empty()).map(|(at, one)| (at, one.gaps.clone())).collect();
        let mut fresh = Vec::new();
        let count = old.2.len().max(1) as u32;
        let mut ranges = BTreeMap::new();
        for para in doc.body()..doc.paras.len() {
            ranges.entry(doc.root(doc.paras[para].home)).or_insert((para, para)).1 = para;
        }
        // Обычно хватает одного прохода. Второй нужен, если выросла надпись, которая стоит прямо в строке.
        for _ in 0..3 {
            let number = doc.first_page + count - 1;
            let mut press = Press {
                laid: core::mem::take(&mut self.laid),
                spots: core::mem::take(&mut self.spots),
                stale: doc.paras.iter().map(|para| para.tall == 0).collect(),
                labels: labels.clone(),
                pages: Pages { now: number, all: count },
                changed: Vec::new(),
                tales: Vec::new(),
                known: BTreeMap::new(),
                ranges: ranges.clone(),
                shows: Vec::new(),
                leaves: Vec::new(),
                rules: Vec::new(),
                ends: Vec::new(),
                grown: Vec::new(),
                width: doc.page.width.saturating_sub(doc.page.left + doc.page.right).max(1440) as f32,
                doc,
                book,
            };
            self.height = press.all();
            press.frames();
            let Press { laid, spots, changed, tales, shows, leaves, rules, grown, .. } = press;
            (self.laid, self.spots, self.tales, self.shows, self.leaves, self.rules) = (laid, spots, tales, shows, leaves, rules);
            for para in &changed {
                doc.paras[*para].tall = (self.laid[*para].height as u32).max(1);
            }
            fresh.extend(changed);
            let mut again = false;
            for (object, tall) in grown {
                if let Object::Frame(frame) = &mut doc.objects[object]
                    && frame.tall != tall
                {
                    let old = frame.high();
                    frame.tall = tall;
                    // Надпись в строке стала другой высоты — строка под неё тоже.
                    if frame.float.is_none() && frame.high() != old {
                        again = true;
                        let number = object as u16 + 1;
                        doc.paras.iter_mut().filter(|para| para.runs.iter().any(|run| run.object == number)).for_each(|para| para.tall = 0);
                    }
                }
            }
            if !again {
                break;
            }
        }
        // Отдельные абзацы, которые сейчас нигде не показаны (их ссылку стёрли), не раскладываются — но и ждать их незачем.
        doc.paras.iter_mut().filter(|para| para.tall == 0).for_each(|para| para.tall = 1);
        // Правка там, где её не видно, ничего на ленте не меняет.
        Some(self.differs(old, gaps, fresh)).filter(|change| change.from <= change.to)
    }
    /// Обычная буква: изменился один абзац, а строк в нём столько же и той же высоты. Тогда всё, что стоит ниже, — на своих местах, и
    /// расставлять документ заново незачем. `None` — это не тот случай. Ответ в остальном тот же, что у полного прохода: это сверяет
    /// проверка на случайных правках.
    fn quick<'a>(&mut self, doc: &mut Doc, book: &Book, label: impl Fn(usize) -> &'a str) -> Option<Change> {
        let mut stale = (0..doc.paras.len()).filter(|para| doc.paras[*para].tall == 0);
        let (para, None) = (stale.next()?, stale.next()) else { return None };
        let old = self.laid.get(para).filter(|old| !old.lines.is_empty() && old.shape == doc.paras[para].shape && old.label == label(para))?;
        // Надписи и рисунки поверх листа привязаны к абзацу: с ними — полный проход.
        let heavy = |object: &Object| object.float().is_some() || matches!(object, Object::Frame(_));
        if doc.paras[para].runs.iter().any(|run| usize::from(run.object).checked_sub(1).and_then(|at| doc.objects.get(at)).is_some_and(heavy)) {
            return None;
        }
        let tale = self.tales.iter().position(|tale| (tale.first..=tale.last).contains(&para));
        if tale.is_some_and(|tale| self.tales[tale].overs.iter().any(|over| over.para == para)) {
            return None;
        }
        let all = self.leaves.len().max(1) as u32;
        let mut new = lay(doc, para, book, old.room, &old.label, Pages { now: doc.first_page + all - 1, all }, &old.around);
        let alike = new.height == old.height && new.notes == old.notes && new.lines.len() == old.lines.len() && new.lines.iter().zip(&old.lines).all(|(new, old)| (new.top, new.height) == (old.top, old.height));
        if !alike {
            return None;
        }
        new.gaps = old.gaps.clone();
        doc.paras[para].tall = (new.height as u32).max(1);
        self.laid[para] = new;
        let mut change = Change { from: f32::MAX, to: f32::MIN };
        for show in self.shows.iter().filter(|show| Some(show.tale) == tale) {
            let top = show.y + self.spots[para].1;
            (change.from, change.to) = (change.from.min(top), change.to.max(top + self.laid[para].tall()));
        }
        Some(change)
    }
    /// Что стало другим: места всего, что стоит на ленте, сравниваем с прежними.
    #[allow(clippy::type_complexity)]
    fn differs(&self, old: (Vec<(f32, f32)>, Vec<Show>, Vec<Leaf>, Vec<Tale>, f32), gaps: Vec<(usize, Vec<(usize, f32)>)>, fresh: Vec<usize>) -> Change {
        let (spots, shows, leaves, tales, height) = old;
        let mut change = Change { from: f32::MAX, to: f32::MIN };
        // Абзацы, разложенные заново, — на всех местах, где они показаны.
        let mut mark = |tale: usize, from: f32, to: f32| {
            for show in self.shows.iter().filter(|show| show.tale == tale) {
                (change.from, change.to) = (change.from.min(show.y + from), change.to.max(show.y + to));
            }
        };
        let tale_of = |para: usize| self.tales.iter().position(|tale| (tale.first..=tale.last).contains(&para));
        for para in fresh.iter().copied().filter(|para| *para < self.laid.len()) {
            if let Some(tale) = tale_of(para) {
                mark(tale, self.spots[para].1, self.spots[para].1 + self.laid[para].tall());
            }
        }
        // А если что-то сдвинулось — всё от первого сдвинутого и до конца.
        let mut down = f32::MAX;
        if let Some(para) = (0..self.spots.len()).find(|para| spots.get(*para) != self.spots.get(*para))
            && let Some(tale) = tale_of(para)
        {
            let least = self.shows.iter().filter(|show| show.tale == tale).map(|show| show.y + self.spots[para].1).fold(f32::MAX, f32::min);
            down = down.min(least);
        }
        if let Some(show) = self.shows.iter().zip(&shows).find(|(new, old)| new != old).map(|(new, old)| if new.object == NONE { new.y.min(old.y) } else { new.place[1].min(old.place[1]) }) {
            down = down.min(show);
        }
        if let Some(leaf) = self.leaves.iter().zip(&leaves).find(|(new, old)| new != old).map(|(new, old)| new.line.min(old.line)) {
            down = down.min(leaf);
        }
        if let (Some(new), Some(old)) = (self.tales.first(), tales.first()) {
            let cell = new.cells.iter().zip(&old.cells).find(|(new, old)| (new.x, new.y, new.w, new.h) != (old.x, old.y, old.w, old.h)).map(|(new, old)| new.y.min(old.y));
            down = down.min(cell.unwrap_or(f32::MAX));
        }
        let now: Vec<(usize, Vec<(usize, f32)>)> = self.laid.iter().enumerate().filter(|(_, one)| !one.gaps.is_empty()).map(|(at, one)| (at, one.gaps.clone())).collect();
        if let Some((para, _)) = now.iter().zip(&gaps).find(|(new, old)| new != old).map(|(new, _)| new).or(if now.len() != gaps.len() { now.last().or(gaps.last()) } else { None }) {
            down = down.min(self.spots.get(*para).map_or(0.0, |spot| spot.1));
        }
        if self.shows.len() != shows.len() || self.leaves.len() != leaves.len() || self.tales.len() != tales.len() || self.height != height || self.tales.iter().zip(&tales).any(|(new, old)| new.cells.len() != old.cells.len()) {
            let end = |height: f32| if down == f32::MAX { height } else { down };
            down = down.min(change.from).min(end(height)).min(end(self.height));
        }
        if down < f32::MAX {
            (change.from, change.to) = (change.from.min(down), f32::MAX);
        }
        change
    }

    /// Высота всей ленты, твипы.
    pub fn height(&self) -> f32 {
        self.height
    }
    /// Ширина самой длинной строки, твипы: простой текст без переноса прокручивают вбок до её конца.
    pub fn widest(&self) -> f32 {
        self.laid.iter().flat_map(|one| &one.lines).map(|line| line.x + line.width).fold(0.0, f32::max)
    }
    /// Сколько листов.
    pub fn pages(&self) -> usize {
        self.leaves.len().max(1)
    }
    /// Сколько слов в основном тексте: сноски и колонтитулы не в счёт, как в Word.
    pub fn words(&self, doc: &Doc) -> usize {
        self.laid[..doc.body().min(self.laid.len())].iter().map(|one| one.words as usize).sum()
    }
    /// На каком листе эта высота ленты.
    pub fn page_at(&self, y: f32) -> usize {
        self.leaves.partition_point(|leaf| leaf.line <= y).saturating_sub(1)
    }
    /// Рассказ, в котором стоит абзац, и где он показан. Колонтитул виден на многих страницах — берём ту, которую правят.
    pub fn shown(&self, para: usize) -> Option<&Show> {
        let tale = self.tales.iter().position(|tale| (tale.first..=tale.last).contains(&para))?;
        let mut shows = self.shows.iter().filter(|show| show.tale == tale);
        let first = shows.next()?;
        Some(if first.page == self.page { first } else { shows.find(|show| show.page == self.page).unwrap_or(first) })
    }
    /// Все строки с буквами, которые видны на куске ленты: `[левый край, верх, ширина, высота]`. По ним выбирают место для подписи,
    /// чтобы она не закрыла слов.
    pub fn rows(&self, from: f32, to: f32, each: &mut dyn FnMut([f32; 4])) {
        for show in &self.shows {
            let Some(tale) = self.tales.get(show.tale).filter(|tale| show.y < to && show.y + tale.high > from) else { continue };
            let first = tale.chunks.partition_point(|chunk| chunk.top <= from - show.y).saturating_sub(1);
            for chunk in tale.chunks[first..].iter().take_while(|chunk| show.y + chunk.top < to) {
                for para in chunk.first..=chunk.last {
                    let (spot, laid) = (self.spots[para], &self.laid[para]);
                    for (at, line) in laid.lines.iter().enumerate() {
                        let y = show.y + spot.1 + laid.line_top(at);
                        if line.width > 0.0 && y < to && y + line.height > from {
                            each([show.x + spot.0 + line.x, y, line.width, line.height]);
                        }
                    }
                }
            }
        }
    }
    /// Какой кусок ленты занимают абзацы с первого по последний и ячейки, в которых они стоят, твипы.
    pub fn reach(&self, doc: &Doc, first: usize, last: usize) -> (f32, f32) {
        let mut out = (f32::MAX, f32::MIN);
        let mut add = |from: f32, to: f32| out = (out.0.min(from), out.1.max(to));
        for para in first..=last.min(self.laid.len().saturating_sub(1)) {
            let top = self.line_top(para, 0);
            add(top, top + self.laid[para].tall());
        }
        if let Some(show) = self.shown(first) {
            for cell in &self.tales[show.tale].cells {
                if (first..=last).any(|para| doc.within(doc.paras[para].home, cell.home)) {
                    add(show.y + cell.y, show.y + cell.y + cell.h);
                }
            }
        }
        out
    }
    /// Верх строки абзаца на ленте.
    pub fn line_top(&self, para: usize, line: usize) -> f32 {
        self.shown(para).map_or(0.0, |show| show.y) + self.spots[para].1 + self.laid[para].line_top(line)
    }
    /// Что лежит в этой точке ленты: показ и строка в нём. Мимо строк — ближайшая.
    fn locate(&self, doc: &Doc, x: f32, y: f32) -> (&Show, Place) {
        let inside = |[left, top, wide, high]: [f32; 4]| (left..left + wide).contains(&x) && (top..top + high).contains(&y);
        // Сначала то, что лежит сверху: надписи, потом колонтитулы и сноски, потом текст.
        let frames = self.shows.iter().rev().filter(|show| show.role == Role::Frame && show.tale != NONE && inside(show.place));
        if let Some(show) = frames.clone().find(|show| !show.under) {
            return (show, self.nearest(doc, show.tale, x - show.x, y - show.y));
        }
        let aside = |show: &&Show| matches!(show.role, Role::Head | Role::Note) && (show.y..show.y + self.tales[show.tale].high).contains(&y);
        if let Some(show) = self.shows.iter().find(aside) {
            return (show, self.nearest(doc, show.tale, x - show.x, y - show.y));
        }
        let place = self.nearest(doc, 0, x, y);
        // Надпись под текстом достаётся щелчку, если над этим местом нет строки.
        let (top, row) = (self.spots[place.para].1 + self.laid[place.para].line_top(place.line), self.laid[place.para].lines[place.line]);
        if !(top..top + row.height).contains(&y)
            && let Some(show) = frames.clone().next()
        {
            return (show, self.nearest(doc, show.tale, x - show.x, y - show.y));
        }
        (&self.shows[0], place)
    }
    /// Ближайшая к точке строка рассказа; точка — от его начала.
    fn nearest(&self, doc: &Doc, tale: usize, x: f32, y: f32) -> Place {
        let it = &self.tales[tale];
        let chunk = &it.chunks[it.chunks.partition_point(|chunk| chunk.top <= y).saturating_sub(1)];
        let (mut first, mut last, mut home) = (chunk.first, chunk.last, it.home);
        let mut shift = 0.0;
        if chunk.cells.0 < chunk.cells.1 {
            // Повторённый заголовок показывает на настоящий.
            if let Some(echo) = it.echoes.iter().find(|echo| (echo.top + echo.down..echo.top + echo.down + echo.high).contains(&y)) {
                shift = echo.down;
            }
            let y = y - shift;
            let cells = &it.cells[chunk.cells.0..chunk.cells.1];
            // Самая глубокая ячейка под точкой, а мимо таблицы — ближайшая к ней.
            let away = |cell: &&Spot| {
                let out = |at: f32, from: f32, size: f32| (from - at).max(at - from - size).max(0.0);
                ((out(y, cell.y, cell.h) * 4096.0) as u64, (out(x, cell.x, cell.w) * 16.0) as u64)
            };
            let cell = cells.iter().rev().find(|cell| cell.has(x, y)).or_else(|| cells.iter().min_by_key(away));
            if let Some(cell) = cell {
                (first, last, home) = (cell.first, cell.last, cell.home);
            }
        }
        let y = y - shift;
        let mut best = (f32::MAX, Place { para: first, line: 0 });
        for para in (first..=last).filter(|para| doc.paras[*para].home == home) {
            let one = &self.laid[para];
            for (line, row) in one.lines.iter().enumerate() {
                let top = self.spots[para].1 + one.line_top(line);
                let far = (top - y).max(y - top - row.height).max(0.0);
                if far < best.0 {
                    best = (far, Place { para, line });
                }
            }
        }
        best.1
    }
    /// Место в строке под точкой `x` (от начала рассказа).
    fn along(&self, doc: &Doc, book: &Book, Place { para, line }: Place, x: f32, page: usize) -> Pos {
        let x = x - self.spots[para].0;
        let row = self.laid[para].lines[line];
        let (mut pen, mut at) = (row.x, row.to as usize);
        let mut found = false;
        signs(doc, para, book, self.numbers(doc, page), row.from as usize, row.to as usize, &mut |sign| {
            let wide = step(&sign, pen, row.stretch);
            // Щелчок левее середины знака ставит курсор перед ним.
            if !found && x < pen + wide / 2.0 {
                (at, found) = (sign.at as usize, true);
            }
            pen += wide;
        });
        // Пробел, которым кончается перенесённая строка, «свисает» за край: курсор встаёт перед ним, иначе он оказался
        // бы в начале следующей строки.
        let text = doc.text(para);
        if !found && line + 1 < self.laid[para].lines.len() && text[..at].ends_with(' ') {
            at -= 1;
        }
        Pos { para, at }
    }
    /// Номер этой страницы и сколько их всего.
    pub fn numbers(&self, doc: &Doc, page: usize) -> Pages {
        Pages { now: doc.first_page + page as u32, all: self.pages() as u32 }
    }
    /// В какое место текста попадает точка: `x` — твипы от левого поля колонки, `y` — высота на ленте.
    pub fn hit(&self, doc: &Doc, book: &Book, x: f32, y: f32) -> Pos {
        let (show, place) = self.locate(doc, x, y);
        self.along(doc, book, place, x - show.x, show.page)
    }
    /// То же, но только в том рассказе, где стоит абзац `para`: стрелки не уводят из текста в колонтитул.
    pub fn hit_near(&self, doc: &Doc, book: &Book, para: usize, x: f32, y: f32) -> Pos {
        let Some(show) = self.shown(para) else { return Pos { para, at: 0 } };
        self.along(doc, book, self.nearest(doc, show.tale, x - show.x, y - show.y), x - show.x, show.page)
    }
    /// Место строкой выше (`down` — ниже), на той же вертикали `goal`. `None` — выше или ниже строк нет.
    pub fn beside(&self, doc: &Doc, book: &Book, at: Pos, goal: f32, down: bool) -> Option<Pos> {
        let show = self.shown(at.para)?;
        let line = self.line_of(at);
        let one = &self.laid[at.para];
        let top = self.spots[at.para].1 + one.line_top(line);
        let mut y = if down { top + one.lines[line].height + 1.0 } else { top - 1.0 };
        // Под строкой может быть и поле ячейки, и просвет между абзацами: идём, пока не найдём другую строку.
        while y > -60.0 && y < self.tales[show.tale].high + 60.0 {
            let place = self.nearest(doc, show.tale, goal - show.x, y);
            let there = self.spots[place.para].1 + self.laid[place.para].line_top(place.line);
            if (place.para, place.line) != (at.para, line) && if down { there + 1.0 > top } else { there < top + 1.0 } {
                return Some(self.along(doc, book, place, goal - show.x, show.page));
            }
            y += if down { 40.0 } else { -40.0 };
        }
        None
    }
    /// Строка курсора — последняя, которая начинается не позже него.
    pub fn line_of(&self, at: Pos) -> usize {
        self.laid[at.para].lines.iter().rposition(|row| row.from as usize <= at.at).unwrap_or(0)
    }
    /// Где рисовать курсор: `x` от левого поля колонки, верх и высота строки на ленте.
    pub fn caret(&self, doc: &Doc, book: &Book, at: Pos) -> (f32, f32, f32) {
        let Some(show) = self.shown(at.para).filter(|_| !self.laid[at.para].lines.is_empty()) else { return (0.0, 0.0, 276.0) };
        let (line, spot) = (self.line_of(at), self.spots[at.para]);
        let row = self.laid[at.para].lines[line];
        let mut pen = row.x;
        signs(doc, at.para, book, self.numbers(doc, show.page), row.from as usize, at.at.min(row.to as usize), &mut |sign| pen += step(&sign, pen, row.stretch));
        (show.x + spot.0 + pen, show.y + spot.1 + self.laid[at.para].line_top(line), row.height)
    }
    /// На каком листе стоит курсор (с нуля).
    pub fn page_of(&self, at: Pos) -> usize {
        match self.shown(at.para) {
            Some(show) if show.role != Role::Body => show.page,
            Some(_) => self.page_at(self.spots[at.para].1 + self.laid[at.para].line_top(self.line_of(at))),
            None => 0,
        }
    }
    /// Ячейки таблиц под этой точкой и рядом: нужно тем, кто ведёт границу столбца.
    pub fn cells(&self) -> &[Spot] {
        self.tales.first().map_or(&[], |tale| &tale.cells)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::{Align, Page, ParaStyle};
    use crate::ttf::Face;

    fn book() -> Book {
        let mut book = Book::new();
        let bytes = std::fs::read(r"C:\Windows\Fonts\LiberationSerif-Regular.ttf").expect("шрифты Liberation ставит LibreOffice");
        book.add(Face::open(Box::new(bytes), 0).expect("шрифт"));
        book
    }
    /// Лист, на котором помещается ровно `lines` строк по 12 пунктов (строка — 276 твипов).
    fn page(lines: u32) -> Page {
        Page { width: 6000, height: 276 * lines + 10, left: 500, right: 500, top: 0, bottom: 0, head: 0, foot: 0 }
    }
    const LONG: &str = "Съешь же ещё этих мягких французских булок, да выпей чаю. Съешь же ещё этих мягких французских булок, да выпей чаю. Съешь же ещё этих мягких французских булок.";

    #[test]
    fn pages_by_lines() {
        let book = book();
        let mut doc = Doc::from_plain((0..25).map(|i| format!("строка {i}")).collect::<Vec<_>>().join("\n"));
        doc.page = page(10);
        let mut flow = Flow::new();
        assert!(flow.sync(&mut doc, &book).is_some());
        assert_eq!(flow.leaves.iter().map(|leaf| leaf.start).collect::<Vec<_>>(), [Place { para: 0, line: 0 }, Place { para: 10, line: 0 }, Place { para: 20, line: 0 }]);
        assert_eq!((flow.page_of(Pos { para: 9, at: 0 }), flow.page_of(Pos { para: 10, at: 0 }), flow.page_of(Pos { para: 24, at: 0 })), (0, 1, 2));
        assert!((flow.height() - 25.0 * 276.0).abs() < 60.0);
        assert_eq!(flow.sync(&mut doc, &book), None); // ничего не меняли — ничего и не раскладывалось
    }
    /// Видимые строки: ровно те, что задевают кусок ленты; у пустой строки букв нет, и она места не занимает.
    #[test]
    fn rows_of_a_piece() {
        let book = book();
        let mut doc = Doc::from_plain((0..25).map(|i| if i == 11 { String::new() } else { format!("строка {i}") }).collect::<Vec<_>>().join("\n"));
        doc.page = page(10);
        let mut flow = Flow::new();
        flow.sync(&mut doc, &book);
        let rows = |from: f32, to: f32| {
            let mut out = Vec::new();
            flow.rows(from, to, &mut |row| out.push(row));
            out
        };
        let all = rows(0.0, flow.height());
        assert_eq!(all.len(), 24);
        let two = rows(all[10][1] + 1.0, all[11][1] + 1.0);
        assert_eq!(two, all[10..12]);
        assert!(all.iter().all(|row| row[2] > 0.0 && row[3] > 0.0));
    }
    #[test]
    fn no_lonely_lines() {
        let book = book();
        // Длинный абзац в несколько строк, а перед ним столько коротких строк, чтобы на листе в десять строк для него
        // осталось место ровно под одну строку, под две, под три и так далее.
        for fits in 1..6 {
            let before = 10 - fits;
            let mut text: Vec<String> = (0..before).map(|i| format!("строка {i}")).collect();
            text.push(LONG.into());
            let mut doc = Doc::from_plain(text.join("\n"));
            doc.page = page(10);
            let mut flow = Flow::new();
            flow.sync(&mut doc, &book);
            let count = flow.laid[before].lines.len();
            assert!(count >= 4, "проверке нужен абзац хотя бы в четыре строки, а в нём {count}");
            if fits >= count {
                assert_eq!(flow.pages(), 1, "абзац поместился целиком");
                continue;
            }
            // Правило своими словами: одна строка внизу не остаётся — абзац уходит целиком; одна наверх не уходит —
            // внизу остаётся на строку меньше, чем помещалось.
            let wanted = if fits < 2 { 0 } else if count - fits < 2 { count - 2 } else { fits };
            assert_eq!(flow.leaves[1].start, Place { para: before, line: wanted }, "на листе место под {fits} из {count} строк");
        }
    }
    #[test]
    fn heading_stays_with_text() {
        let book = book();
        let mut text: Vec<String> = (0..9).map(|i| format!("строка {i}")).collect();
        text.push("Заголовок".into());
        text.push(LONG.into());
        let mut doc = Doc::from_plain(text.join("\n"));
        doc.page = page(10);
        let mut flow = Flow::new();
        flow.sync(&mut doc, &book);
        assert_eq!(flow.leaves[1].start, Place { para: 10, line: 0 }); // без «не отрывать» заголовок остался внизу один
        doc.reshape(9, 9, |shape| ParaStyle { keep_next: true, ..shape });
        flow.sync(&mut doc, &book);
        assert_eq!(flow.leaves[1].start, Place { para: 9, line: 0 });
        doc.reshape(3, 3, |shape| ParaStyle { page_before: true, ..shape });
        flow.sync(&mut doc, &book);
        assert_eq!(flow.leaves[1].start, Place { para: 3, line: 0 });
    }
    #[test]
    fn click_and_caret_agree() {
        let book = book();
        let mut doc = Doc::from_plain(format!("коротко\n{LONG}\n\tс табуляцией и концом"));
        doc.reshape(1, 1, |shape| ParaStyle { align: Align::Justify, first: 400, ..shape });
        let mut flow = Flow::new();
        flow.sync(&mut doc, &book);
        // Курсор в любом месте текста и щелчок в то место, где он нарисован, — одно и то же место.
        for para in 0..3 {
            let text = doc.text(para).to_string();
            for (at, _) in text.char_indices().chain([(text.len(), ' ')]) {
                let (x, top, high) = flow.caret(&doc, &book, Pos { para, at });
                let back = flow.hit(&doc, &book, x + 0.5, top + high / 2.0);
                // Исключение одно: конец перенесённой строки и начало следующей — один и тот же байт; курсор
                // рисуется в начале следующей.
                assert_eq!(back, Pos { para, at }, "абзац {para}, байт {at}: x {x} y {top}");
            }
        }
        // Щелчок далеко справа от строки — её конец, далеко слева — начало; ниже документа — последняя строка.
        let row = flow.laid[1].lines[0];
        assert_eq!(flow.hit(&doc, &book, 1.0e6, flow.line_top(1, 0) + 10.0).at, row.to as usize - 1);
        assert_eq!(flow.hit(&doc, &book, -50.0, flow.line_top(1, 1) + 10.0).at, row.to as usize);
        assert_eq!(flow.hit(&doc, &book, 0.0, 1.0e9).para, 2);
    }
    /// Пункт вставили в середину списка — номера ниже сдвинулись, и эти абзацы разложены заново; обычный абзац счёт не сбил.
    #[test]
    fn list_numbers_follow() {
        use crate::doc::List;
        let book = book();
        let mut doc = Doc::from_plain("раз\nвложенный\nпросто\nдва\nвложенный".into());
        doc.lists.push(List::numbers());
        for (para, level) in [(0, 0), (1, 1), (3, 0), (4, 1)] {
            doc.reshape(para, para, |shape| ParaStyle { list: 1, level, left: 720, first: -360, ..shape });
        }
        let labels = |flow: &Flow| flow.laid.iter().map(|one| one.label.clone()).collect::<Vec<_>>();
        let mut flow = Flow::new();
        flow.sync(&mut doc, &book);
        assert_eq!(labels(&flow), ["1.", "a.", "", "2.", "a."]);
        doc.insert(Pos { para: 0, at: 0 }, "нуль\n", 0, false);
        assert_eq!(flow.sync(&mut doc, &book), Some(Change { from: 0.0, to: f32::MAX }));
        assert_eq!(labels(&flow), ["1.", "2.", "a.", "", "3.", "a."]);
    }
    #[test]
    fn follows_edits() {
        let book = book();
        let mut doc = Doc::from_plain(format!("раз\n{LONG}\nтри\nчетыре"));
        let mut flow = Flow::new();
        flow.sync(&mut doc, &book);
        doc.insert(Pos { para: 1, at: 10 }, "новый\nабзац\nи ещё", 0, false);
        doc.remove(Pos { para: 0, at: 2 }, Pos { para: 1, at: 4 });
        doc.insert(Pos { para: 3, at: 0 }, "x", 0, false);
        assert_eq!(flow.sync(&mut doc, &book).map(|change| change.from), Some(0.0));
        // После правок поток совпадает с раскладкой каждого абзаца с нуля.
        let width = (doc.page.width - doc.page.left - doc.page.right) as f32;
        assert_eq!(flow.laid.len(), doc.paras.len());
        for para in 0..doc.paras.len() {
            assert_eq!(flow.laid[para], lay(&doc, para, &book, width, "", Pages::default(), &[]), "абзац {para}");
        }
        doc.undo();
        doc.undo();
        doc.undo();
        flow.sync(&mut doc, &book);
        assert_eq!((flow.laid.len(), doc.paras.len()), (4, 4));
        assert_eq!(flow.laid[1], lay(&doc, 1, &book, width, "", Pages::default(), &[]));
    }

    // ---- Таблицы, сноски, колонтитулы, надписи ----

    use crate::doc::{CharStyle, Float, Frame, Home};
    use crate::table::{Beside, Edge, tests::pos};

    /// Цел ли разложенный документ: строки не выходят за лист, лежат внутри своих ячеек, а сноски — на странице своих ссылок.
    fn sound(doc: &Doc, flow: &Flow) {
        let end = |page: usize| flow.leaves.get(page + 1).map_or(flow.height(), |leaf| leaf.line);
        for para in 0..doc.body() {
            for line in 0..flow.laid[para].lines.len() {
                let top = flow.line_top(para, line);
                let page = flow.page_at(top);
                let bottom = top + flow.laid[para].lines[line].height;
                assert!(top + 0.6 >= flow.leaves[page].top && bottom <= end(page) + 0.6, "строка {para}/{line} на стыке: {top}..{bottom}, лист {page}: {}..{}", flow.leaves[page].top, end(page));
                if let Some((grid, row, cell)) = doc.seat(doc.paras[para].home).filter(|(grid, row, _)| doc.grids[*grid].rows[*row].high >= 0) {
                    let inside = |spot: &&Spot| (spot.grid, spot.row, spot.cell) == (grid, row, cell) && top + 0.6 >= spot.y && bottom <= spot.y + spot.h + 0.6;
                    assert!(flow.tales[0].cells.iter().any(|spot| inside(&spot)), "строка {para}/{line} вылезла из ячейки {grid}:{row}:{cell}: {top}..{bottom} {:?}", flow.tales[0].cells.iter().filter(|spot| (spot.grid, spot.row, spot.cell) == (grid, row, cell)).collect::<Vec<_>>());
                }
            }
        }
    }
    /// Поток, который следил за правками, — такой же, как разложенный заново.
    fn same_as_new(doc: &mut Doc, flow: &Flow, book: &Book) {
        doc.stale();
        let mut new = Flow::new();
        new.sync(doc, book);
        assert_eq!((flow.height(), flow.pages(), flow.shows.len()), (new.height(), new.pages(), new.shows.len()));
        for para in 0..doc.body() {
            assert_eq!((flow.spots[para], &flow.laid[para]), (new.spots[para], &new.laid[para]), "абзац {para}");
        }
        assert_eq!((&flow.tales, &flow.shows, &flow.leaves), (&new.tales, &new.shows, &new.leaves));
    }
    fn table(text: &str, rows: usize, columns: usize) -> Doc {
        let mut doc = Doc::from_plain(format!("до\n{text}"));
        doc.page = page(10);
        doc.add_table(pos(1, 0), rows, columns, 5000);
        doc
    }

    #[test]
    fn cells_stand_in_a_grid() {
        let book = book();
        let mut doc = table("после", 2, 2);
        doc.insert(pos(2, 0), "широкая ячейка в несколько строк", 0, false);
        let mut flow = Flow::new();
        flow.sync(&mut doc, &book);
        sound(&doc, &flow);
        let cells = &flow.tales[0].cells;
        assert_eq!((cells[0].x, cells[0].w, cells[1].x, cells[1].w), (0.0, 2500.0, 2500.0, 2500.0));
        assert_eq!((cells[0].h, cells[2].y), (cells[1].h, cells[0].y + cells[0].h)); // высота ряда — по самой высокой ячейке
        assert_eq!(flow.tales[0].chunks.len(), 3);
        assert_eq!(flow.line_top(5, 0), cells[2].y + cells[2].h);
        // Щелчок в пустую ячейку, мимо её строки, — в неё же; левее таблицы — в крайнюю левую.
        let middle = |cell: &Spot| (cell.x + cell.w / 2.0, cell.y + cell.h - 5.0);
        for cell in 0..4 {
            let (x, y) = middle(&cells[cell]);
            assert_eq!(flow.hit(&doc, &book, x, y).para, cell + 1);
        }
        assert_eq!(flow.hit(&doc, &book, -300.0, cells[2].y + 5.0).para, 3);
        // Стрелка вниз проходит строки своей ячейки, потом столбец и выходит под таблицу.
        let (mut at, mut seen) = (pos(0, 0), vec![0]);
        while let Some(next) = flow.beside(&doc, &book, at, 3000.0, true) {
            at = next;
            seen.push(at.para);
        }
        seen.dedup();
        assert_eq!((seen, flow.beside(&doc, &book, at, 0.0, true)), (vec![0, 2, 4, 5], None));
        assert_eq!(flow.beside(&doc, &book, pos(5, 0), 100.0, false), Some(pos(3, 0)));
    }
    /// Длинный ряд рвётся по строкам, а тот, которому нельзя, уходит на следующий лист; заголовок повторяется.
    #[test]
    fn rows_and_pages() {
        let book = book();
        let mut doc = table("после", 4, 2);
        for para in [3, 5, 8] {
            doc.insert(pos(para, 0), LONG, 0, false);
        }
        let mut flow = Flow::new();
        flow.sync(&mut doc, &book);
        sound(&doc, &flow);
        assert!(flow.pages() >= 4 && flow.tales[0].cells.len() > 8 + 4, "{} листов", flow.pages());
        let was = flow.pages();
        doc.regrid(0, pos(1, 0), |grid| grid.rows[0].head = true);
        flow.sync(&mut doc, &book);
        sound(&doc, &flow);
        same_as_new(&mut doc, &flow, &book);
        assert!(flow.tales[0].echoes.len() + 1 >= was);
        // Щелчок в повторённый заголовок попадает в настоящий.
        let echo = &flow.tales[0].echoes[0];
        assert_eq!(flow.hit(&doc, &book, 3000.0, echo.top + echo.down + echo.high / 2.0).para, 2);
        let mut doc = table("после", 3, 2);
        doc.insert(pos(3, 0), "раз\nдва\nтри\nчетыре\nпять", 0, false);
        doc.insert(pos(9, 0), "раз\nдва\nтри\nчетыре\nпять", 0, false);
        doc.regrid(0, pos(1, 0), |grid| grid.rows[2].whole = true);
        flow = Flow::new();
        flow.sync(&mut doc, &book);
        sound(&doc, &flow);
        assert_eq!((flow.pages(), flow.leaves[1].start), (2, Place { para: 9, line: 0 }));
    }
    #[test]
    fn notes_and_heads_on_pages() {
        let book = book();
        let mut doc = Doc::from_plain((0..25).map(|i| format!("строка {i}")).collect::<Vec<_>>().join("\n"));
        doc.page = page(10);
        let at = doc.add_note(pos(9, 0), false, 0); // последняя строка первого листа
        doc.insert(at, "сноска", 0, false);
        let mut flow = Flow::new();
        flow.sync(&mut doc, &book);
        sound(&doc, &flow);
        // Сноске на первом листе места нет — и строка уходит на второй вместе с ней.
        assert_eq!(flow.leaves[1].start, Place { para: 9, line: 0 });
        let note = *flow.shows.iter().find(|show| show.role == Role::Note).unwrap();
        assert_eq!((note.page, flow.rules.len()), (1, 1));
        assert!(note.y > flow.line_top(15, 0) && note.y < flow.leaves[2].line);
        // Щелчок по сноске — в её текст, а стрелка вниз из неё не уходит.
        let to = flow.hit(&doc, &book, 5000.0, note.y + 50.0);
        assert_eq!((to.para, flow.beside(&doc, &book, to, 0.0, true)), (25, None));
        assert_eq!(flow.page_of(to), 1);
        // Колонтитулы — на каждом листе, с номером страницы; у первой — свой.
        let foot = doc.add_head(0, true, pos(0, 0));
        doc.add_field(foot, Object::Page, 0);
        flow.sync(&mut doc, &book);
        sound(&doc, &flow);
        same_as_new(&mut doc, &flow, &book);
        let feet: Vec<usize> = flow.shows.iter().filter(|show| show.role == Role::Head).map(|show| show.page).collect();
        assert_eq!(feet, (0..flow.pages()).collect::<Vec<_>>());
        flow.page = 2;
        let (_, y, _) = flow.caret(&doc, &book, foot);
        assert_eq!((flow.page_at(y), flow.page_of(foot)), (2, 2));
        // Сноски в конце документа — за текстом.
        let end = doc.add_note(pos(0, 0), true, 0);
        doc.insert(end, "в конце", 0, false);
        flow.sync(&mut doc, &book);
        sound(&doc, &flow);
        let last = flow.shows.iter().rfind(|show| show.role == Role::Note).unwrap();
        assert!(last.y > flow.line_top(24, 0));
    }
    #[test]
    fn text_goes_around() {
        let book = book();
        for (wrap, shift) in [(Wrap::Around, 3500), (Wrap::Around, 0), (Wrap::Between, 1000), (Wrap::Over, 1000)] {
            let mut doc = Doc::from_plain([LONG; 3].join("\n"));
            doc.page = page(40);
            let hold = |base, shift| Hold { base, shift, side: None };
            let float = Float { across: hold(Base::Text, shift), down: hold(Base::Text, 300), wrap, gaps: [0, 100, 0, 100] };
            let frame = Frame { home: 0, width: 1500, height: 500, grows: true, pad: [50; 4], fill: 0xFFFFFF, edge: Edge::THIN, float: Some(float), tall: 0 };
            let at = doc.add_frame(pos(0, 10), frame, 0);
            doc.insert(at, "надпись в несколько строк, чтобы рамка выросла", 0, false);
            let mut flow = Flow::new();
            flow.sync(&mut doc, &book);
            let show = *flow.shows.iter().find(|show| show.role == Role::Frame).unwrap();
            let [left, top, wide, high] = show.place;
            assert!(high > 900.0 && (top - flow.line_top(0, 0) - 300.0).abs() < 1.0, "{high}");
            let mut crossed = 0;
            for para in 0..3 {
                for (line, row) in flow.laid[para].lines.iter().enumerate() {
                    let y = flow.line_top(para, line);
                    let beside = y < top + high && y + row.height > top;
                    crossed += usize::from(beside && row.x < left + wide && row.x + row.width > left);
                    assert!(!beside || wrap != Wrap::Between, "строка рядом с рамкой");
                }
            }
            assert_eq!(crossed > 0, wrap == Wrap::Over, "{wrap:?}");
            // Щелчок по надписи — в её текст, курсор в ней — внутри рамки.
            let to = flow.hit(&doc, &book, left + 100.0, top + 100.0);
            assert_eq!(to.para, 3);
            let (x, y, _) = flow.caret(&doc, &book, to);
            assert!(x >= left && x < left + wide && y >= top && y < top + high);
            same_as_new(&mut doc, &flow, &book);
        }
    }
    /// Высота надписи: заданная — пока текст помещается, дальше — по тексту; отмена возвращает и текст, и высоту.
    #[test]
    fn frame_grows_when_needed() {
        let book = book();
        let mut doc = Doc::from_plain("слово".into());
        let frame = Frame { home: 0, width: 1500, height: 900, grows: false, pad: [50; 4], fill: 0, edge: Edge::NONE, float: None, tall: 0 };
        let at = doc.add_frame(pos(0, 0), frame, 0);
        let home = doc.paras[at.para].home;
        let mut flow = Flow::new();
        let mut high = |doc: &mut Doc| {
            flow.sync(doc, &book);
            if doc.let_grow(home) {
                flow.sync(doc, &book);
            }
            same_as_new(doc, &flow, &book);
            (flow.shows.iter().find(|show| show.role == Role::Frame).unwrap().place[3], flow.height())
        };
        let (short, tape) = high(&mut doc);
        assert_eq!(short, 900.0);
        doc.insert(at, "надпись в несколько строк, чтобы рамке пришлось вырасти", 0, false);
        let (tall, long) = high(&mut doc);
        assert!(tall > 1000.0 && (long - tape - (tall - short)).abs() < 2.0, "{tall} {tape} {long}");
        doc.undo();
        assert_eq!(high(&mut doc), (short, tape));
        doc.redo();
        assert_eq!(high(&mut doc), (tall, long));
    }
    /// Случайные правки: поток после каждой цел и совпадает с разложенным заново.
    #[test]
    fn follows_everything() {
        let book = book();
        for seed in 0..60u32 {
            let mut seed = seed * 7919 + 11;
            let mut next = move |limit: usize| {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                (seed >> 8) as usize % limit.max(1)
            };
            let mut doc = table(LONG, 3, 3);
            let mut flow = Flow::new();
            let place = |doc: &Doc, para: usize, wish: usize| {
                let text = doc.text(para);
                pos(para, (0..=wish.min(text.len())).rev().find(|at| text.is_char_boundary(*at)).unwrap_or(0))
            };
            for step in 0..25 {
                let para = next(doc.paras.len());
                let from = place(&doc, para, next(60));
                let (_, last) = doc.story(para);
                let to = place(&doc, (para + next(5)).min(last), next(30)).max(from);
                let side = if next(2) == 0 { Beside::Before } else { Beside::After };
                let what = next(14);
                match what {
                    0..=3 => drop(doc.insert(from, ["я", LONG, "\n", "ё\nж", "и", " ", "ш", "."][next(8)], 0, false)),
                    4 => drop(doc.remove(from, to)),
                    5 => drop(doc.add_row(from, side)),
                    6 => drop(doc.add_column(from, side)),
                    7 => drop(doc.merge_cells(from, to)),
                    8 if doc.paras.len() < 100 => drop(doc.add_table(from, 1 + next(3), 1 + next(3), 5000)),
                    9 => drop(doc.add_note(from, next(3) == 0, 0)),
                    10 => drop(doc.add_head(next(3), next(2) == 0, from)),
                    11 => drop(doc.undo()),
                    12 if doc.root(doc.paras[para].home) == 0 => {
                        let float = Float { across: Hold { base: Base::Margin, shift: 0, side: Some(1) }, down: Hold { base: Base::Text, shift: 100, side: None }, wrap: Wrap::Around, gaps: [0; 4] };
                        doc.add_frame(from, Frame { home: 0, width: 1200, height: 600, grows: true, pad: [50; 4], fill: 0, edge: Edge::NONE, float: Some(float).filter(|_| next(3) > 0), tall: 0 }, 0);
                    }
                    _ if next(2) == 0 => doc.reshape(from.para, to.para, |look| ParaStyle { page_before: !look.page_before, keep_next: true, ..look }),
                    _ => doc.restyle(from, to, |look| CharStyle { size: 40, ..look }),
                }
                let before = flow.height();
                let change = flow.sync(&mut doc, &book);
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    if !doc.homes.contains(&Home::Frame) && !doc.grids.iter().any(|grid| grid.home != 0) {
                        sound(&doc, &flow);
                    }
                    assert!(change.is_none_or(|change| change.from <= change.to), "{change:?} {before}");
                    let mut copy = Doc::from_plain(String::new());
                    core::mem::swap(&mut copy, &mut doc);
                    same_as_new(&mut copy, &flow, &book);
                    assert_eq!(flow.words(&copy), (0..copy.body()).map(|para| crate::walk::words(copy.text(para))).sum::<usize>());
                    core::mem::swap(&mut copy, &mut doc);
                })).unwrap_or_else(|_| panic!("шаг {step}: действие {what}, {from:?}–{to:?}"));
            }
        }
    }
}
