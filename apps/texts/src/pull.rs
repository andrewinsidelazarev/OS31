//! Списки, которые выпадают из столбца команд: шрифт, размер букв, масштаб.
//!
//! ШРИФТ. Сверху — шрифты, которые есть, и каждое имя написано самим шрифтом: видно, что выбираешь. Среди них стоит и
//! шрифт документа, которого на картах нет, — с пометкой, чем он заменён. Ниже — «Можно скачать»: выбрал — и он качается, а
//! буквы пока показаны заменой.
//!
//! РАЗМЕР. Поле, куда число можно набрать, и частые размеры под ним.
//!
//! ПРОСТОЙ ТЕКСТ. Точки на знак, шрифт, шаг табуляции, кодировка и концы строк — короткие списки слов с галочкой у того, что
//! стоит сейчас. Кодировку и концы строк выбирают и в плашке у часов: тогда список вырастает из неё вверх.
//!
//! МАСШТАБ. Три правила («Между столбцами», «По ширине листа», «По ширине текста») и круглые числа.
//!
//! Общее для всех: стрелки ходят, Enter выбирает, Esc закрывает без изменений, щелчок мимо только закрывает.
//!
//! ПЕРЕРИСОВКА. Список собран из частей (строки, полоса прокрутки, поле), и на экран уходят только те, что переменились: имена
//! шрифтов — готовые точки, и пересылать их все при каждом нажатии стрелки незачем. Тень рисуется один раз, при открытии.
use crate::fetch::Loads;
use crate::over::{self, Aim, Env, Hit};
use crate::sheet::Fit;
use engine::{
    catalog::{Catalog, Offer},
    fonts::Book,
    paint::{self, Band, Cache},
};
use os::{
    abi::*,
    alloc::{format, string::String, vec, vec::Vec},
    bytes_of,
    icons,
    screen::*,
    ui::{Canvas, Line, Zone},
    words::Words,
};

/// Что выпало.
#[derive(Clone, Copy, PartialEq)]
pub enum Which {
    Font,
    Size,
    Table,
    Zoom,
    /// Простой текст: точек на знак, шрифт, табуляция, кодировка, концы строк.
    Cell,
    Face,
    Tabs,
    Codec,
    Ends,
}
pub enum Answer {
    Nothing,
    Cancel,
    /// Гарнитура, которая есть.
    Font(String),
    /// Гарнитура из каталога: её надо скачать.
    Offer(String),
    /// Перестать качать.
    Stop(String),
    /// Размер букв в полупунктах.
    Size(u16),
    /// Таблица: рядов и столбцов.
    Table(usize, usize),
    Zoom(Fit),
    /// Такая по счёту строка короткого списка.
    Line(usize),
}

/// Строка списка шрифтов. Пустая — название группы «Можно скачать».
#[derive(Clone, Default, PartialEq)]
struct Row {
    name: String,
    /// Шрифт есть: имя можно написать им самим.
    here: bool,
    /// Чем заменён шрифт документа, которого нет.
    instead: String,
    /// Сколько байтов качать; 0 — в каталоге такого нет.
    offer: u32,
}
impl Row {
    fn head(&self) -> bool {
        self.name.is_empty()
    }
    fn high(&self) -> i32 {
        if self.head() { HEAD } else { ROW }
    }
}

const X: i32 = 182;
const PAD: i32 = 8;
const WIDE: i32 = 380;
const ROW: i32 = 46;
const HEAD: i32 = 32;
/// Столько точек строк видно сразу: восемь обычных и название группы.
const VIEW: i32 = 8 * ROW + HEAD;
/// Кегль, которым написаны имена.
const SAMPLE: f32 = 21.0;
/// Подсветка строки отступает от краёв списка на столько.
const INSET: i32 = 12;
/// Имя начинается отсюда: левее — место для галочки.
const NAME: i32 = 48;
/// Справа место для значка: его середина — на столько от края списка. Числа кончаются ещё левее.
const LANE: i32 = 28;
const VALUE: i32 = 48;
/// Полоса прокрутки у правого края.
const TRACK: i32 = 4;

const SIZES: [u16; 18] = [8, 9, 10, 11, 12, 13, 14, 15, 16, 18, 20, 22, 24, 26, 28, 36, 48, 72];
const SIZE_WIDE: i32 = 206;
const SIZE_HIGH: i32 = 298;
/// Новая таблица: сетка десять на восемь, клетка 22 точки через каждые 26.
const ACROSS: usize = 10;
const DOWN: usize = 8;
const TABLE_WIDE: i32 = 290;
const TABLE_HIGH: i32 = 272;
/// Масштабы: сначала правила, потом круглые числа.
const ZOOM_ROW: i32 = 40;
const ZOOM_WIDE: i32 = 234;
/// Короткие списки простого текста: строки той же высоты, а ширина своя. От плашки у часов до списка над ней — 6 точек.
const LINES_WIDE: i32 = 228;
const ABOVE: i32 = 6;
static FITS: [(Fit, &str); 3] = [(Fit::Between, "zoom.between"), (Fit::Sheet, "zoom.sheet"), (Fit::Text, "zoom.text")];
const PERCENTS: [u32; 7] = [50, 75, 90, 100, 125, 150, 200];
/// Меньше и больше этого буквы не бывают, пункты.
const SMALLEST: u32 = 4;
const LARGEST: u32 = 200;

/// Готовая часть рисунка.
struct Part {
    at: Rect,
    steps: Steps,
}

pub struct Pull {
    pub which: Which,
    /// Кнопка столбца, из которой он выпал: щелчок по ней же закрывает.
    near: Rect,
    /// Что стоит в тексте сейчас: у него галочка.
    now: String,
    rows: Vec<Row>,
    /// Строка или клетка под выбором; у размеров `None` — выбор в поле.
    pick: Option<usize>,
    /// Масштаб или строка короткого списка, которые стоят сейчас: у них галочка.
    stands: Option<usize>,
    /// Строки короткого списка: слова и пояснение у правого края.
    lines: Vec<(String, &'static str)>,
    /// Список открыт из плашки в углу: он стоит над ней, а не рядом.
    above: bool,
    /// На сколько точек строки уехали вверх.
    scroll: i32,
    line: Line,
    /// Число предложено программой: первая же цифра заменит его целиком.
    offered: bool,
    trouble: bool,
    pulling: bool,
    aim: Aim,
    zones: Vec<Zone<Hit>>,
    drawn: Vec<Part>,
    tipped: bool,
    pub dirty: bool,
}

/// Чем пользуется список, кроме окна: шрифты и то, что качается.
pub struct Shelf<'a> {
    pub book: &'a Book,
    pub cache: &'a mut Cache,
    pub loads: &'a Loads,
    pub catalog: &'a Catalog,
}

impl Pull {
    fn new(which: Which, near: Rect, now: String) -> Pull {
        Pull {
            which,
            near,
            now,
            rows: Vec::new(),
            pick: None,
            stands: None,
            lines: Vec::new(),
            above: false,
            scroll: 0,
            line: Line::default(),
            offered: true,
            trouble: false,
            pulling: false,
            aim: Aim::default(),
            zones: Vec::new(),
            drawn: Vec::new(),
            tipped: false,
            dirty: true,
        }
    }
    /// Список шрифтов. `used` — какими шрифтами написан документ.
    pub fn fonts(near: Rect, now: &str, used: &[String], book: &Book, catalog: &Catalog) -> Pull {
        let mut it = Pull::new(Which::Font, near, now.into());
        it.fill(used, book, catalog);
        it.pick = it.rows.iter().position(|row| row.name.eq_ignore_ascii_case(now)).or(Some(0));
        it.reach();
        it
    }
    /// Составить строки — и составить заново, когда шрифт скачался. Выбор остаётся на том же имени.
    pub fn fill(&mut self, used: &[String], book: &Book, catalog: &Catalog) {
        let chosen: Option<String> = self.pick.and_then(|row| self.rows.get(row)).map(|row| row.name.clone());
        let mut rows: Vec<Row> = book.families().into_iter().map(|name| Row { name: name.into(), here: true, ..Row::default() }).collect();
        for name in used.iter().chain([&self.now]).filter(|name| !name.is_empty() && !book.has(name)) {
            let instead = book.face(book.pick(name, false, false).face).family.clone();
            rows.push(Row { name: name.clone(), here: false, instead, offer: catalog.find(name).map_or(0, Offer::size) });
        }
        rows.sort_by_cached_key(|row| row.name.to_lowercase());
        rows.dedup_by(|a, b| a.name.to_lowercase() == b.name.to_lowercase());
        let shown = |offer: &&Offer| !rows.iter().any(|row| row.name.eq_ignore_ascii_case(&offer.family));
        let offers: Vec<Row> = catalog.offers.iter().filter(shown).map(|offer| Row { name: offer.family.clone(), offer: offer.size(), ..Row::default() }).collect();
        if !offers.is_empty() {
            rows.push(Row::default());
            rows.extend(offers);
        }
        self.rows = rows;
        if let Some(name) = chosen {
            self.pick = self.rows.iter().position(|row| row.name == name).or(Some(0));
        }
        self.dirty = true;
        self.reach();
    }
    /// Список размеров; `now` — нынешний, в полупунктах.
    pub fn sizes(near: Rect, now: u16) -> Pull {
        let text = half(now);
        Pull { line: Line::new(&text), ..Pull::new(Which::Size, near, text) }
    }

    /// Сетка новой таблицы: сначала два на два, дальше — куда поведут.
    pub fn table(near: Rect) -> Pull {
        Pull { pick: Some(ACROSS + 1), ..Pull::new(Which::Table, near, String::new()) }
    }

    /// Список масштабов; `now` — выбранный сейчас. Процента, которого в списке нет, — нет и галочки.
    pub fn zooms(near: Rect, now: Fit) -> Pull {
        let mut it = Pull::new(Which::Zoom, near, String::new());
        it.stands = (0..it.count()).find(|row| it.fit(*row) == now);
        it.pick = it.stands.or(Some(0));
        it
    }
    /// Короткий список слов. `stands` — которая строка стоит сейчас; `above` — он открыт из плашки в углу.
    pub fn lines(which: Which, near: Rect, lines: Vec<(String, &'static str)>, stands: Option<usize>, above: bool) -> Pull {
        Pull { lines, stands, above, pick: stands.or(Some(0)), ..Pull::new(which, near, String::new()) }
    }
    fn count(&self) -> usize {
        if self.which == Which::Zoom { FITS.len() + PERCENTS.len() } else { self.lines.len() }
    }
    fn fit(&self, row: usize) -> Fit {
        FITS.get(row).map_or_else(|| Fit::Percent(PERCENTS[row - FITS.len()]), |(fit, _)| *fit)
    }

    // ---- Место ----

    /// Место списка в окне: рядом со своей кнопкой, но не ближе 8 точек к краям.
    fn place(&self, size: (i32, i32)) -> Rect {
        let (wide, high) = match self.which {
            Which::Font => (WIDE, (self.long().min(VIEW) + 2 * PAD).min(size.1 - 16)),
            Which::Size => (SIZE_WIDE, SIZE_HIGH),
            Which::Table => (TABLE_WIDE, TABLE_HIGH),
            Which::Zoom => (ZOOM_WIDE, self.count() as i32 * ZOOM_ROW + 2 * PAD),
            _ => (LINES_WIDE, self.count() as i32 * ZOOM_ROW + 2 * PAD),
        };
        if self.above {
            return Rect::new(self.near.right() - wide, self.near.y - ABOVE - high, wide, high);
        }
        Rect::new(X, self.near.y.min(size.1 - 8 - high).max(8), wide, high)
    }
    /// Всё, что трогает список вместе с тенью: перерисовали лист под ним — рисовать и его.
    pub fn reach_of(&self, size: (i32, i32)) -> Rect {
        let at = self.place(size);
        Rect::new(at.x - 36, at.y - 31, at.w + 72, at.h + 72)
    }
    /// Высота всех строк.
    fn long(&self) -> i32 {
        self.rows.iter().map(Row::high).sum()
    }
    fn top_of(&self, row: usize) -> i32 {
        self.rows[..row].iter().map(Row::high).sum()
    }
    fn deepest(&self) -> i32 {
        (self.long() - VIEW).max(0)
    }
    /// Какая строка — название группы.
    fn head(&self) -> Option<usize> {
        self.rows.iter().position(Row::head)
    }
    /// Прокрутить так, чтобы выбранная строка была видна целиком.
    fn reach(&mut self) {
        if let Some(row) = self.pick.filter(|row| *row < self.rows.len() && self.which == Which::Font) {
            let (mut top, bottom) = (self.top_of(row), self.top_of(row) + self.rows[row].high());
            // Название группы стоит у верхнего края, пока видна сама группа: строка должна быть ниже него.
            if self.head().is_some_and(|head| row > head) {
                top -= HEAD;
            }
            self.scroll = self.scroll.clamp((bottom - VIEW).min(top), top).clamp(0, self.deepest());
        }
    }
    /// Перейти на столько строк; название группы пропускается.
    fn step(&mut self, by: i32) {
        let last = self.rows.len() as i32 - 1;
        let mut to = (self.pick.unwrap_or(0) as i32 + by).clamp(0, last);
        if self.rows[to as usize].head() {
            to += if by < 0 { -1 } else { 1 };
        }
        self.pick = Some(to.clamp(0, last) as usize);
        self.reach();
    }

    // ---- Клавиши и мышь ----

    pub fn key(&mut self, key: &Key, loads: &Loads) -> Answer {
        (self.dirty, self.aim.tip) = (true, false);
        if key.code == INPUT_KEY_ESC || key.code == INPUT_KEY_TAB {
            return Answer::Cancel;
        }
        match self.which {
            Which::Size => return self.key_size(key),
            Which::Table => return self.key_table(key),
            Which::Font => {}
            _ => return self.key_zoom(key),
        }
        match key.code {
            INPUT_KEY_UP => self.step(-1),
            INPUT_KEY_DOWN => self.step(1),
            INPUT_KEY_PAGE_UP => self.step(-7),
            INPUT_KEY_PAGE_DOWN => self.step(7),
            INPUT_KEY_HOME => self.step(-1000),
            INPUT_KEY_END => self.step(1000),
            INPUT_KEY_DELETE => {
                // Клавиша «Delete» на строке, которая качается, — то же, что крестик.
                if let Some(name) = self.pick.map(|row| &self.rows[row].name).filter(|name| loads.of(name).is_some()) {
                    return Answer::Stop(name.clone());
                }
            }
            _ if over::enter(key) || key.code == INPUT_KEY_SPACE => return self.choose(self.pick),
            _ => {
                // Буква — к следующему шрифту на эту букву, по кругу. Имена почти все латинские, поэтому при русской
                // раскладке годится и латинская буква той же клавиши.
                if let Some(sign) = key.sign.filter(|_| !key.ctrl && !key.alt) {
                    let latin = key.code.checked_sub(INPUT_KEY_A).filter(|number| *number < 26).map_or(sign, |number| (b'a' + number as u8) as char);
                    let count = self.rows.len();
                    let from = self.pick.map_or(0, |row| row + 1);
                    let begins = |row: &usize| self.rows[*row].name.chars().next().is_some_and(|first| first.to_lowercase().eq(sign.to_lowercase()) || first.eq_ignore_ascii_case(&latin));
                    if let Some(row) = (0..count).map(|step| (from + step) % count).find(begins) {
                        // Строка встаёт у верха, а не у низа: видны и соседи на ту же букву.
                        (self.pick, self.scroll) = (Some(row), self.top_of(row) - HEAD - ROW);
                        self.reach();
                    }
                }
            }
        }
        Answer::Nothing
    }
    fn choose(&self, row: Option<usize>) -> Answer {
        match row.and_then(|row| self.rows.get(row)).filter(|row| !row.head()) {
            Some(row) if row.here || row.offer == 0 => Answer::Font(row.name.clone()),
            Some(row) => Answer::Offer(row.name.clone()),
            None => Answer::Nothing,
        }
    }
    /// Стрелки растягивают таблицу, Enter вставляет.
    fn key_table(&mut self, key: &Key) -> Answer {
        let at = self.pick.unwrap_or(0);
        let (row, column) = (at / ACROSS, at % ACROSS);
        let (row, column) = match key.code {
            INPUT_KEY_LEFT => (row, column.saturating_sub(1)),
            INPUT_KEY_RIGHT => (row, (column + 1).min(ACROSS - 1)),
            INPUT_KEY_UP => (row.saturating_sub(1), column),
            INPUT_KEY_DOWN => ((row + 1).min(DOWN - 1), column),
            INPUT_KEY_HOME => (0, 0),
            INPUT_KEY_END => (DOWN - 1, ACROSS - 1),
            _ if over::enter(key) || key.code == INPUT_KEY_SPACE => return Answer::Table(row + 1, column + 1),
            _ => (row, column),
        };
        self.pick = Some(row * ACROSS + column);
        Answer::Nothing
    }
    /// Стрелки ходят по кругу: от последнего масштаба до первого — один шаг.
    fn key_zoom(&mut self, key: &Key) -> Answer {
        let (at, count) = (self.pick.unwrap_or(0), self.count());
        self.pick = Some(match key.code {
            INPUT_KEY_UP => (at + count - 1) % count,
            INPUT_KEY_DOWN => (at + 1) % count,
            INPUT_KEY_HOME | INPUT_KEY_PAGE_UP => 0,
            INPUT_KEY_END | INPUT_KEY_PAGE_DOWN => count - 1,
            _ if over::enter(key) || key.code == INPUT_KEY_SPACE => return self.line_answer(at),
            _ => at,
        });
        Answer::Nothing
    }
    fn line_answer(&self, row: usize) -> Answer {
        if self.which == Which::Zoom { Answer::Zoom(self.fit(row)) } else { Answer::Line(row) }
    }
    fn key_size(&mut self, key: &Key) -> Answer {
        let last = SIZES.len() - 1;
        match (key.code, self.pick) {
            (INPUT_KEY_DOWN, None) => {
                // Из поля — в клетку с этим же размером, а нет такой — в первую.
                self.pick = Some(SIZES.iter().position(|size| format!("{size}") == self.line.text).unwrap_or(0));
            }
            (INPUT_KEY_DOWN, Some(at)) => self.pick = Some(if at + 3 <= last { at + 3 } else { at }),
            (INPUT_KEY_UP, Some(at)) => self.pick = at.checked_sub(3),
            (INPUT_KEY_LEFT, Some(at)) => self.pick = Some(at.saturating_sub(1)),
            (INPUT_KEY_RIGHT, Some(at)) => self.pick = Some((at + 1).min(last)),
            (INPUT_KEY_SPACE, Some(at)) => return Answer::Size(SIZES[at] * 2),
            (_, Some(at)) if over::enter(key) => return Answer::Size(SIZES[at] * 2),
            _ if over::enter(key) => {
                match points(&self.line.text) {
                    Some(size) => return Answer::Size(size),
                    None => self.trouble = true,
                }
            }
            _ => {
                // Цифры идут в поле, где бы ни стоял выбор; буквы числу не нужны.
                let digit = key.sign.is_some_and(|sign| sign.is_ascii_digit() || sign == ',' || sign == '.');
                if key.sign.is_some() && !key.ctrl && !digit {
                    return Answer::Nothing;
                }
                if core::mem::take(&mut self.offered) && (digit || matches!(key.code, INPUT_KEY_BACKSPACE | INPUT_KEY_DELETE)) {
                    self.line = Line::default();
                }
                (self.pick, self.trouble) = (None, false);
                if digit && self.line.text.len() >= 5 {
                    return Answer::Nothing;
                }
                self.line.key(key);
            }
        }
        Answer::Nothing
    }
    /// `None` — щёлкнули мимо списка.
    pub fn mouse(&mut self, env: &Env, mouse: &Mouse) -> Option<Answer> {
        let at = self.place(env.size);
        if self.pulling {
            self.dirty = true;
            if mouse.down & 1 != 0 { self.pull(mouse.y - at.y - PAD) } else { self.pulling = false }
            return Some(Answer::Nothing);
        }
        if self.aim.at(&self.zones, mouse.x, mouse.y) {
            self.dirty = true;
            // Подсветка одна: и мышь, и стрелки двигают один и тот же выбор.
            match self.aim.hot {
                Some(Hit::Row(row) | Hit::Choice(row)) => self.pick = Some(row),
                Some(Hit::Stop(row)) => self.pick = Some(row),
                _ => {}
            }
        }
        if mouse.lines != 0 && self.which == Which::Font {
            let to = (self.scroll - mouse.lines * ROW).clamp(0, self.deepest());
            self.dirty |= to != self.scroll;
            self.scroll = to;
        }
        if mouse.pressed(1) {
            if !at.has(mouse.x, mouse.y) {
                return None;
            }
            match self.aim.hot {
                Some(Hit::Track) => {
                    self.pulling = true;
                    self.pull(mouse.y - at.y - PAD);
                }
                Some(Hit::Name) => (self.pick, self.offered, self.dirty) = (None, false, true),
                _ => {}
            }
        }
        Some(match self.aim.click(mouse) {
            Some(Hit::Row(row)) => self.choose(Some(row)),
            Some(Hit::Stop(row)) => Answer::Stop(self.rows[row].name.clone()),
            Some(Hit::Choice(at)) if self.which == Which::Table => Answer::Table(at / ACROSS + 1, at % ACROSS + 1),
            Some(Hit::Choice(row)) if self.which == Which::Size => Answer::Size(SIZES[row] * 2),
            Some(Hit::Choice(row)) => self.line_answer(row),
            _ => Answer::Nothing,
        })
    }
    /// Полосу прокрутки ведут мышью: её середина — под указателем.
    fn pull(&mut self, y: i32) {
        let thumb = self.thumb();
        self.scroll = ((y - thumb / 2) * self.deepest() / (VIEW - thumb).max(1)).clamp(0, self.deepest());
    }
    fn thumb(&self) -> i32 {
        (VIEW * VIEW / self.long().max(1)).max(36)
    }
    /// Снова показать всё: лист под списком перерисован.
    pub fn forget(&mut self) {
        self.drawn.clear();
        self.dirty = true;
    }
    pub fn tick(&mut self) {
        self.dirty |= self.aim.ripe();
    }
    pub fn waits(&self) -> bool {
        self.aim.waits()
    }

    // ---- Рисунок ----

    pub fn draw(&mut self, env: &Env, paper: &mut Paper, shelf: &mut Shelf) {
        let (look, at) = (env.look, self.place(env.size));
        self.zones.clear();
        let mut parts = Vec::new();
        match self.which {
            Which::Font => self.draw_fonts(env, at, shelf, &mut parts),
            Which::Size => self.draw_sizes(env, at, &mut parts),
            Which::Table => self.draw_table(env, at, &mut parts),
            _ => self.draw_zooms(env, at, &mut parts),
        }
        let tip = self.draw_tip(env, at, shelf);
        // Подсказка лежит поверх строк: появилась или ушла — строки под ней рисуются заново. И когда строк стало больше или
        // меньше — тоже все. А тень — только один раз: положенная дважды, она стала бы вдвое темнее.
        let over = tip.is_some() || self.tipped || self.drawn.len() != parts.len();
        if self.drawn.is_empty() {
            paper.shape(at.moved(0, 5), 112 << 24 | look.shadow, 14, 0, 36);
            paper.round(at, look.pop, 14);
            paper.border(at, look.edge, 14);
        }
        for (number, part) in parts.iter().enumerate() {
            if over || self.drawn[number].at != part.at || self.drawn[number].steps.0 != part.steps.0 {
                paper.room(part.steps.size());
                paper.add(&part.steps);
            }
        }
        if let Some(tip) = &tip {
            paper.room(tip.size());
            paper.add(tip);
        }
        (self.drawn, self.tipped, self.dirty) = (parts, tip.is_some(), false);
    }
    fn draw_fonts(&mut self, env: &Env, at: Rect, shelf: &mut Shelf, parts: &mut Vec<Part>) {
        let (look, screen) = (env.look, env.screen);
        // Имена из каталога бледнее: этими буквами ещё не напишешь.
        let pale = if look.light { 0x586880 } else { 0xA8B6CE };
        let long = self.long() > VIEW;
        let view = Rect::new(at.x + 2, at.y + PAD, at.w - if long { 10 } else { 4 }, at.h - 2 * PAD);
        let (mut y, mut top) = (view.y - self.scroll, view.y);
        for (number, row) in self.rows.iter().enumerate() {
            let mut whole = Rect::new(view.x, y, view.w, row.high());
            y += row.high();
            if row.head() {
                // Название группы доезжает до верха и остаётся там, а строки группы уходят под него.
                whole.y = whole.y.max(view.y);
                top = whole.bottom();
            }
            // Крайние строки видны не целиком: рисуем то, что помещается.
            let from = if row.head() { view.y } else { top.max(view.y) };
            let Some(seen) = whole.cut(&Rect::new(view.x, from, view.w, view.bottom() - from)) else { continue };
            let mut c: Canvas<Hit> = Canvas::new(screen, look, env.words, None);
            c.steps.clip(Some(seen));
            c.steps.round(seen, look.pop, 1);
            let plate = Rect::new(at.x + INSET, whole.y + 3, at.w - 2 * INSET, ROW - 6);
            if row.head() {
                // Слова посередине, по бокам — черты до краёв подсветки.
                let (text, middle) = (env.say("fonts.net"), whole.y + HEAD / 2);
                let wide = screen.width(BODY, text);
                let x = plate.x + (plate.w - wide) / 2;
                c.text(BODY, x, whole.y, HEAD, text, look.soft);
                c.steps.round(Rect::new(plate.x, middle, x - INSET - plate.x, 1), look.line, 1);
                c.steps.round(Rect::new(x + wide + INSET, middle, plate.right() - x - wide - INSET, 1), look.line, 1);
                c.steps.clip(None);
                parts.push(Part { at: seen, steps: c.steps });
                continue;
            }
            let (chosen, current) = (self.pick == Some(number), row.name.eq_ignore_ascii_case(&self.now));
            let middle = whole.y + ROW / 2;
            if chosen {
                c.steps.round(plate, look.lift, 8);
            }
            if current {
                c.icon(icons::TICK, at.x + 18, middle - 10, 20, Some(look.accent));
            }
            self.zones.push(Zone { at: seen, act: Hit::Row(number) });
            // Правый край: размер и «скачать», а пока качается — проценты и крестик.
            let mut right = plate.right() - 8;
            let going = shelf.loads.of(&row.name).filter(|load| load.trouble.is_none());
            if row.offer > 0 {
                let button = Rect::new(at.right() - LANE - 16, middle - 16, 32, 32);
                right = at.right() - VALUE;
                if let Some(load) = going {
                    let hot = self.aim.hot == Some(Hit::Stop(number));
                    if hot {
                        c.steps.round(button.inside(2), look.red, 7);
                    }
                    c.icon(icons::CLOSE, button.x + 7, button.y + 7, 18, Some(if hot { look.pop } else { look.ink }));
                    self.zones.push(Zone { at: button, act: Hit::Stop(number) });
                    c.right(BODY, right, middle - 12, 24, &format!("{} %", load.percent()), look.accent);
                } else {
                    c.icon(crate::icons::DOWNLOAD, button.x + 4, button.y + 4, 24, Some(look.accent));
                    c.right(BODY, right, middle - 12, 24, &megabytes(env.words, row.offer), pale);
                }
                right = at.right() - VALUE - 76;
            }
            let color = if chosen || current { look.accent } else if row.here || going.is_some() || !row.instead.is_empty() { look.ink } else { pale };
            // Под именем шрифта, которого нет, — чем он заменён: имя тогда стоит выше. А пока он качается, там полоска хода.
            let line = middle + 14;
            let middle = if row.instead.is_empty() || going.is_some() { middle } else { middle - 9 };
            let name = Rect::new(at.x + NAME, middle - 14, right - at.x - NAME, 28);
            let pick = shelf.book.pick(&row.name, false, false);
            if !row.here && row.instead.is_empty() || shelf.book.face(pick.face).symbol {
                // Шрифта ещё нет — или это шрифт значков: своим именем он не напишется, вместо букв вышли бы картинки.
                c.short(LABEL, name, &row.name, color);
            } else {
                let end = paint::words(None, shelf.book, shelf.cache, pick, &row.name, SAMPLE, 0.0, 0, 0);
                // Росчерки выходят за ширину буквы: по несколько точек запаса с обеих сторон. По высоте — вся подсветка.
                let place = Rect::new(name.x - 6, plate.y + 1, (end as i32 + 14).min(name.w), plate.h - 2);
                if let Some(place) = place.cut(&seen) {
                    let across = place.w as usize;
                    let mut dots = vec![paint::near(if chosen { look.lift } else { look.pop }); across * place.h as usize];
                    let mut band = Band { pixels: &mut dots, width: across, height: place.h as usize, left: place.x, top: place.y };
                    paint::words(Some(&mut band), shelf.book, shelf.cache, pick, &row.name, SAMPLE, name.x as f32, middle + 7, color);
                    c.steps.rows(place, dots.chunks_exact(across).map(bytes_of));
                }
            }
            if let Some(load) = going {
                bar(&mut c.steps, look, Rect::new(name.x, line, at.right() - VALUE - name.x, 4), load.percent());
            } else if !row.instead.is_empty() {
                let text = env.say("fonts.instead").replacen('%', &row.instead, 1);
                c.short(SMALL, Rect::new(name.x, middle + 10, name.w, 20), &text, look.yellow);
            }
            c.steps.clip(None);
            parts.push(Part { at: seen, steps: c.steps });
        }
        if long {
            let place = Rect::new(at.right() - 8, at.y + INSET, TRACK, at.h - 2 * INSET);
            let thumb = self.thumb();
            let y = place.y + (place.h - thumb) * self.scroll / self.deepest().max(1);
            let mut steps = Steps::new();
            steps.round(place, look.line, 2);
            steps.round(Rect::new(place.x, y, TRACK, thumb), if self.pulling || self.aim.hot == Some(Hit::Track) { look.accent } else { look.dim }, 2);
            parts.push(Part { at: place, steps });
            self.zones.push(Zone { at: Rect::new(place.x - 2, at.y, 10, at.h), act: Hit::Track });
        }
    }
    fn draw_table(&mut self, env: &Env, at: Rect, parts: &mut Vec<Part>) {
        let look = env.look;
        let pick = self.pick.unwrap_or(0);
        let (row, column) = (pick / ACROSS, pick % ACROSS);
        let head = Rect::new(at.x + 15, at.y + 10, at.w - 30, 30);
        let mut c: Canvas<Hit> = Canvas::new(env.screen, look, env.words, None);
        c.steps.round(head, look.pop, 1);
        c.text(LABEL, head.x, head.y, head.h, env.say("table.title"), look.ink);
        c.right(LABEL, head.right(), head.y, head.h, &format!("{} × {}", column + 1, row + 1), look.accent);
        parts.push(Part { at: head, steps: c.steps });
        for number in 0..ACROSS * DOWN {
            let (down, across) = (number / ACROSS, number % ACROSS);
            let cell = Rect::new(at.x + 17 + across as i32 * 26, at.y + 51 + down as i32 * 26, 22, 22);
            let on = down <= row && across <= column;
            let mut c: Canvas<Hit> = Canvas::new(env.screen, look, env.words, None);
            c.steps.round(cell, if on { look.lift } else { look.pop }, 4);
            c.steps.border(cell, if on { look.accent } else { look.edge }, 4);
            if on {
                c.steps.border(cell.inside(1), look.accent, 3);
            }
            parts.push(Part { at: cell, steps: c.steps });
            self.zones.push(Zone { at: cell.inside(-2), act: Hit::Choice(number) });
        }
    }
    fn draw_sizes(&mut self, env: &Env, at: Rect, parts: &mut Vec<Part>) {
        let look = env.look;
        let field = Rect::new(at.x + 10, at.y + 10, at.w - 20, 44);
        let mut c: Canvas<Hit> = Canvas::new(env.screen, look, env.words, None);
        c.steps.round(field.inside(-2), look.pop, 1);
        self.line.draw(&mut c, field, self.pick.is_none());
        if self.trouble {
            c.steps.border(field, look.red, 9);
            c.steps.border(field.inside(1), look.red, 8);
        }
        parts.push(Part { at: field, steps: c.steps });
        self.zones.push(Zone { at: field, act: Hit::Name });
        for (number, size) in SIZES.iter().enumerate() {
            let middle = (at.x + 41 + number as i32 % 3 * 62, at.y + 62 + 19 + number as i32 / 3 * 38);
            let cell = Rect::new(middle.0 - 29, middle.1 - 17, 58, 34);
            let text = format!("{size}");
            let (chosen, current) = (self.pick == Some(number), text == self.now);
            let mut c: Canvas<Hit> = Canvas::new(env.screen, look, env.words, None);
            c.steps.round(cell, look.pop, 1);
            if chosen || current && self.pick.is_none() {
                c.steps.round(cell, look.lift, 8);
            }
            c.center(LABEL, cell, &text, if chosen || current { look.accent } else { look.ink });
            parts.push(Part { at: cell, steps: c.steps });
            self.zones.push(Zone { at: Rect::new(middle.0 - 31, middle.1 - 19, 62, 38), act: Hit::Choice(number) });
        }
    }
    fn draw_zooms(&mut self, env: &Env, at: Rect, parts: &mut Vec<Part>) {
        let look = env.look;
        for row in 0..self.count() {
            let place = Rect::new(at.x + 7, at.y + PAD + row as i32 * ZOOM_ROW, at.w - 14, ZOOM_ROW);
            let color = if self.pick == Some(row) || self.stands == Some(row) { look.accent } else { look.ink };
            let mut c: Canvas<Hit> = Canvas::new(env.screen, look, env.words, None);
            c.steps.round(place, look.pop, 1);
            if self.pick == Some(row) {
                c.steps.round(Rect::new(place.x, place.y + 2, place.w, ZOOM_ROW - 4), look.lift, 8);
            }
            if self.stands == Some(row) {
                c.icon(icons::TICK, place.x + 12, place.y + (ZOOM_ROW - 16) / 2, 16, Some(look.accent));
            }
            let text = match self.lines.get(row) {
                Some((text, note)) => {
                    c.right(SMALL, place.right() - 12, place.y, place.h, note, look.dim);
                    text.clone()
                }
                None => match self.fit(row) {
                    Fit::Percent(zoom) => format!("{zoom} %"),
                    _ => env.say(FITS[row].1).into(),
                },
            };
            c.text(BODY, place.x + 40, place.y, place.h, &env.screen.fit(BODY, &text, place.w - 50), color);
            parts.push(Part { at: place, steps: c.steps });
            self.zones.push(Zone { at: place, act: Hit::Choice(row) });
        }
    }
    /// Подсказка: что будет, если выбрать, и чей это шрифт.
    fn draw_tip(&self, env: &Env, at: Rect, shelf: &Shelf) -> Option<Steps> {
        let (text, keys, near) = if self.trouble {
            (env.say("size.limits").into(), "", Hit::Name)
        } else {
            let hot = self.aim.hot.filter(|_| self.aim.tip && !self.pulling)?;
            match hot {
                Hit::Stop(_) => (env.say("fonts.stop").into(), "Delete", hot),
                Hit::Row(row) => match &self.rows[row] {
                    Row { name, offer: 1.., .. } if shelf.loads.of(name).is_none_or(|load| load.trouble.is_some()) => {
                        let offer = shelf.catalog.find(name)?;
                        let key = if offer.ask.is_empty() { "fonts.free" } else { "fonts.theirs" };
                        (env.say(key).replacen('%', &offer.owner, 1), "", hot)
                    }
                    _ => return None,
                },
                _ => return None,
            }
        };
        let near = self.zones.iter().find(|zone| zone.act == near)?.at;
        let mut c = Canvas::new(env.screen, env.look, env.words, None);
        c.steps.clip(Some(at.inside(1)));
        over::tip(&mut c, near, at, &text, keys);
        c.steps.clip(None);
        Some(c.steps)
    }
}
/// Полоска хода.
pub fn bar(to: &mut Steps, look: &Look, at: Rect, percent: u32) {
    to.round(at, look.line, 2);
    let done = at.w * percent.min(100) as i32 / 100;
    if done > 0 {
        to.round(Rect { w: done.max(4), ..at }, look.accent, 2);
    }
}
/// Размер файла: «1,4 МБ» — по-русски и по-итальянски с запятой, по-английски с точкой.
pub fn megabytes(words: &Words, bytes: u32) -> String {
    let tenths = (bytes + 52428) / 104858;
    if tenths < 1 {
        return format!("{} {}", bytes.div_ceil(1024), words.say("unit.kb"));
    }
    format!("{}{}{} {}", tenths / 10, words.say("unit.point"), tenths % 10, words.say("unit.mb"))
}
/// Полупункты словами: 21 → «10,5».
pub fn half(size: u16) -> String {
    format!("{}{}", size / 2, if size % 2 == 0 { "" } else { ",5" })
}
/// Набранное число → полупункты. Половины бывают, других долей — нет: берётся ближайшая.
fn points(text: &str) -> Option<u16> {
    let (whole, part) = text.split_once([',', '.']).unwrap_or((text, ""));
    let part = match part.bytes().next() {
        None | Some(b'0'..=b'2') => 0,
        Some(b'3'..=b'7') => 1,
        _ => 2,
    };
    let size = whole.parse::<u32>().ok()? * 2 + part;
    (SMALLEST * 2..=LARGEST * 2).contains(&size).then_some(size as u16)
}
