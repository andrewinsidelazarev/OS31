//! Лист консоли: какие буквы где стоят, что из этого видно и что надо перерисовать.
//!
//! Здесь только расчёт: ни об Evo, ни об окнах лист не знает. Поток байтов, который печатает консоль, он раскладывает по клеткам, а по
//! просьбе собирает шаги рисования — ровно те, без которых экран отстал бы от листа. Экран бывает двух видов: окно на экране ОС
//! ([`Sheet::paint`]) и текстовый экран Evo ([`Sheet::draw`], шаги приказа TEXT — `evo/PROTOCOL.md`).
//!
//! Длинная строка переносится по словам, а продолжение встаёт под начало последней колонки: так таблицы остаются таблицами. То, что
//! человек набирает, приходит по букве и переносится по букве: иначе Backspace не нашёл бы дороги назад.
//!
//! Видно строк 30 или около того, остальные — то, что уехало вверх, их можно пролистать назад. Для окна лист помнит 512 строк, для экрана
//! Evo — сколько помещается в её памяти: там их 64. Лист — кольцо, как и эта память: новая строка ложится на место самой старой. Строки
//! считаются с начала сеанса, место в кольце — остаток от деления на его длину.
//!
//! Под листом в окне — строка подсказки. Она не уезжает: как позвать справку и сколько строк ушло вверх, видно всегда.
use os::{
    alloc::{format, string::String, vec, vec::Vec},
    screen::{self, Rect, Steps},
};

pub const COLUMNS: usize = 80;
const ROWS: u32 = 512;
/// Экран Evo: строк в памяти и на виду.
const EVO_ROWS: u32 = 64;
const EVO_HEIGHT: u32 = 30;

// Цвета Evo: красный — 2, зелёный — 4.
pub const YELLOW: u8 = 6;
pub const WHITE: u8 = 7;
pub const BRIGHT: u8 = 8;

/// Байтов в самой длинной букве UTF-8: печатают больше — это текст.
const ONE_LETTER: usize = 4;
/// Отступ продолжения — не дальше середины.
const DEEPEST: usize = COLUMNS / 2;

/// Те же цвета в окне: обычные и яркие.
const PALETTE: [u32; 16] = [
    0x0C1016, 0x3A6EA5, 0xC0524A, 0xA06AB4, 0x5FA35A, 0x5AA7B4, 0xC2A04A, 0xC8D0DA, 0x5A6675, 0x6BA4E8, 0xFF7A6E, 0xD49AE8, 0x8FD98A, 0x86DCEC, 0xFFD76A,
    0xFFFFFF,
];
const HINT_BACK: u32 = 0x1C2A3C;
const HINT_QUIET: u32 = 0x9AA8BA;
const HINT_LOUD: u32 = 0xFFD76A;

/// Буквы, которые есть и в Unicode, и на экране Evo (CP866), кроме обычных латинских и русских.
const SIGNS: [(char, u8); 8] = [('Ё', 0xF0), ('ё', 0xF1), ('°', 0xF8), ('·', 0xFA), ('←', 0x1B), ('↑', 0x18), ('→', 0x1A), ('↓', 0x19)];

/// Буква Unicode — в CP866. Нет такой — «?».
fn cp866(letter: char) -> u8 {
    let code = letter as u32;
    match letter {
        ' '..='~' => code as u8,
        'А'..='п' => (code - 0x410 + 0x80) as u8,
        'р'..='я' => (code - 0x440 + 0xE0) as u8,
        '\u{A0}' => b' ',
        '«' | '»' | '“' | '”' | '„' => b'"',
        '‘' | '’' => b'\'',
        '\u{2010}'..='\u{2014}' | '\u{2212}' => b'-',
        '•' => 0xFA,
        '×' => b'x',
        _ => SIGNS.iter().find(|sign| sign.0 == letter).map_or(b'?', |sign| sign.1),
    }
}
/// И обратно; к буквам `cp866` ничего лишнего добавить не может.
fn unicode(letter: u8) -> char {
    let code = u32::from(letter);
    let code = match letter {
        0x80..0xB0 => code - 0x80 + 0x410,
        0xE0..0xF0 => code - 0xE0 + 0x440,
        _ => return SIGNS.iter().find(|sign| sign.1 == letter).map_or(char::from(letter), |sign| sign.0),
    };
    char::from_u32(code).unwrap_or('?')
}

#[derive(Clone, Copy)]
struct Cell {
    letter: u8,
    colour: u8,
}
const EMPTY: Cell = Cell { letter: b' ', colour: WHITE };

#[derive(Clone)]
struct Row {
    cells: [Cell; COLUMNS],
    /// Клетки `from..to` на экране ещё не такие.
    from: usize,
    to: usize,
    /// Строка началась не с новой строки: не поместилась предыдущая.
    wrapped: bool,
}

/// Что из потока байтов ещё не разобрано до конца.
enum Half {
    Nothing,
    /// Буква UTF-8: что уже есть и сколько байтов впереди.
    Letter(u32, u8),
    /// Был ESC; `true` — а за ним «[».
    Escape(bool),
}

pub struct Sheet {
    rows: Vec<Row>,
    /// Строк на виду и строк, которые помним.
    height: u32,
    keep: u32,
    /// Где курсор. `column == COLUMNS` — строка полна, следующая буква начнёт новую.
    line: u32,
    column: usize,
    /// На сколько строк пролистали назад.
    back: u32,
    /// Верхняя строка на экране.
    shown_top: u32,
    /// Что сказано в подсказке: сколько строк выше и ниже.
    told: (u32, u32),
    /// Язык ввода большими буквами, «EN»: он стоит в начале нижней строки окна (решение пользователя 27.12.2026).
    language: String,
    /// На экране есть что-то от этого листа; курсор виден.
    open: bool,
    cursor: bool,
    ink: u8,
    half: Half,
    /// Печатают текст, а не по букве: переносить по словам.
    flow: bool,
    /// Где началось слово; отступ продолжения; пробелов подряд.
    word: usize,
    hang: usize,
    spaces: usize,
}

impl Sheet {
    pub fn new() -> Sheet {
        let row = Row { cells: [EMPTY; COLUMNS], from: 0, to: COLUMNS, wrapped: false };
        let mut sheet = Sheet {
            rows: vec![row; ROWS as usize],
            height: EVO_HEIGHT,
            keep: 0,
            line: 0,
            column: 0,
            back: 0,
            shown_top: 0,
            told: (0, 0),
            language: String::new(),
            open: false,
            cursor: false,
            ink: WHITE,
            half: Half::Nothing,
            flow: false,
            word: 0,
            hang: 0,
            spaces: 0,
        };
        sheet.reset(false);
        sheet
    }
    /// Чистый лист: для окна или для экрана Evo, который надо включить заново.
    pub fn reset(&mut self, window: bool) {
        self.height = EVO_HEIGHT;
        self.keep = if window { ROWS } else { EVO_ROWS - 1 }; // место строки, которая вот-вот появится, в памяти Evo уже занято
        (self.line, self.column, self.back) = (0, 0, 0);
        (self.word, self.hang, self.spaces, self.flow) = (0, 0, 0, false);
        (self.half, self.ink, self.cursor) = (Half::Nothing, WHITE, false);
        (0..ROWS).for_each(|number| self.clear(number, false));
        self.forget();
    }
    /// Лист прежний, а на экране его больше нет: нарисовать всё снова.
    pub fn forget(&mut self) {
        (self.open, self.shown_top) = (false, 0);
    }
    /// Окно открыто, строк в нём столько.
    pub fn fit(&mut self, height: u32) {
        (self.height, self.back) = (height, 0);
        self.forget();
    }
    /// Чем писать дальше.
    pub fn colour(&mut self, ink: u8) {
        self.ink = ink;
    }
    pub fn cursor(&mut self, shown: bool) {
        if shown != self.cursor {
            self.cursor = true;
            self.touch_cursor();
            self.cursor = shown;
        }
    }

    // ---- Место ----

    fn row(&mut self, number: u32) -> &mut Row {
        &mut self.rows[(number % ROWS) as usize]
    }
    fn first(&self) -> u32 {
        (self.line + 1).saturating_sub(self.height)
    }
    /// Верхняя строка на виду.
    fn top(&self) -> u32 {
        self.first() - self.back
    }
    fn oldest(&self) -> u32 {
        (self.line + 1).saturating_sub(self.keep)
    }
    /// То, что сейчас видно на экране, текстом: строка за строкой, без пробелов в конце и без пустых строк внизу. Выделить
    /// кусок в консоли нечем, поэтому «копировать» берёт весь видимый экран. Строка, которая не поместилась и продолжилась на
    /// следующей, склеивается обратно в одну.
    pub fn text(&self) -> String {
        let mut out = String::new();
        for i in 0..self.height {
            let row = &self.rows[((self.top() + i) % ROWS) as usize];
            if row.wrapped && out.ends_with('\n') {
                out.pop();
            }
            let line: String = row.cells.iter().map(|cell| unicode(cell.letter)).collect();
            out.push_str(line.trim_end());
            out.push('\n');
        }
        out.truncate(out.trim_end().len());
        out
    }
    /// Язык ввода сменили: нижнюю строку окна надо написать заново.
    pub fn language(&mut self, mark: &str) {
        let mark = mark.to_uppercase();
        if mark != self.language {
            self.language = mark;
            self.told = (u32::MAX, u32::MAX); // такого не бывает: подсказка перерисуется
        }
    }
    /// Листать: больше нуля — назад, к старым строкам.
    pub fn scroll(&mut self, by: i32) {
        let limit = self.first().saturating_sub(self.oldest());
        self.back = self.back.saturating_add_signed(by).min(limit);
    }
    pub fn page(&mut self, by: i32) {
        self.scroll(by * (self.height / 2) as i32);
    }

    fn touch(&mut self, number: u32, from: usize, to: usize) {
        let row = self.row(number);
        (row.from, row.to) = if row.from >= row.to { (from, to) } else { (row.from.min(from), row.to.max(to)) };
    }
    /// Клетка под курсором.
    fn at(&self) -> usize {
        self.column.min(COLUMNS - 1)
    }
    fn touch_cursor(&mut self) {
        if self.cursor {
            self.touch(self.line, self.at(), self.at() + 1);
        }
    }
    fn clear(&mut self, number: u32, wrapped: bool) {
        *self.row(number) = Row { cells: [EMPTY; COLUMNS], from: 0, to: COLUMNS, wrapped };
    }

    // ---- Печать ----

    fn newline(&mut self, wrapped: bool) {
        self.touch_cursor();
        self.line += 1;
        self.column = 0;
        self.clear(self.line, wrapped);
        self.touch_cursor();
    }
    /// Строка полна, а печатать ещё есть что.
    fn break_line(&mut self) {
        let hang = if self.flow { self.hang } else { 0 };
        let mut tail = Vec::new();
        if self.flow && self.word > hang {
            // Слово началось в этой строке не первым: оно целиком уходит в следующую.
            let (line, word) = (self.line, self.word);
            tail.extend_from_slice(&self.row(line).cells[word..]);
            self.row(line).cells[word..].fill(EMPTY);
            if !tail.is_empty() {
                self.touch(line, word, COLUMNS);
            }
        }
        self.newline(true);
        self.touch_cursor();
        (self.column, self.word) = (hang + tail.len(), hang);
        let line = self.line;
        self.row(line).cells[hang..hang + tail.len()].copy_from_slice(&tail);
        self.touch_cursor();
    }
    fn put(&mut self, letter: u8) {
        if self.column == COLUMNS {
            if self.flow && letter == b' ' {
                self.word = COLUMNS; // пробел на месте переноса не нужен
                return;
            }
            self.break_line();
        }
        if letter == b' ' {
            self.spaces += 1;
            self.word = self.column + 1;
        } else {
            if self.flow && self.spaces >= 2 && self.column <= DEEPEST {
                self.hang = self.column; // после двух пробелов — новая колонка
            }
            self.spaces = 0;
        }
        self.touch_cursor();
        let (line, column, colour) = (self.line, self.column, self.ink);
        self.row(line).cells[column] = Cell { letter, colour };
        self.touch(line, column, column + 1);
        self.column += 1;
        self.touch_cursor();
    }
    fn letter(&mut self, code: u32) {
        match char::from_u32(code) {
            Some('…') => (0..3).for_each(|_| self.put(b'.')),
            letter => self.put(letter.map_or(b'?', cp866)),
        }
    }
    /// Напечатать UTF-8. Понимает \n, \r, \b, \t и пропускает команды ESC [ …
    pub fn write(&mut self, text: &[u8]) {
        if !text.is_empty() {
            self.back = 0; // пишут — показать, что пишут
        }
        self.flow = text.len() > ONE_LETTER;
        for &byte in text {
            match self.half {
                Half::Escape(open) => {
                    // Команда: ESC, [, числа и буква.
                    self.half = if !open && byte != b'[' || open && (b'@'..0x7F).contains(&byte) { Half::Nothing } else { Half::Escape(true) };
                    continue;
                }
                Half::Letter(code, more) if byte & 0xC0 == 0x80 => {
                    let code = code << 6 | u32::from(byte & 0x3F);
                    self.half = if more > 1 { Half::Letter(code, more - 1) } else { Half::Nothing };
                    if more == 1 {
                        self.letter(code);
                    }
                    continue;
                }
                Half::Letter(..) => {
                    self.half = Half::Nothing; // буква оборвалась, а это уже следующая
                    self.put(b'?');
                }
                Half::Nothing => {}
            }
            match byte {
                0xC0.. => {
                    let more = if byte < 0xE0 {
                        1
                    } else if byte < 0xF0 {
                        2
                    } else {
                        3
                    };
                    self.half = Half::Letter(u32::from(byte & (0x3F >> more)), more);
                }
                0x80.. => self.put(b'?'),
                b' '..=b'~' => self.put(byte),
                b'\n' => {
                    self.newline(false);
                    (self.word, self.hang, self.spaces) = (0, 0, 0);
                }
                b'\r' => {
                    self.touch_cursor();
                    (self.column, self.word, self.hang, self.spaces) = (0, 0, 0, 0);
                    self.touch_cursor();
                }
                b'\t' => loop {
                    self.put(b' ');
                    if self.column % 8 == 0 || self.column >= COLUMNS {
                        break;
                    }
                },
                0x08 => {
                    self.touch_cursor();
                    let line = self.line;
                    if self.column > 0 {
                        self.column -= 1;
                    } else if line > 0 && self.row(line).wrapped {
                        (self.line, self.column) = (line - 1, COLUMNS - 1);
                    }
                    self.touch_cursor();
                }
                0x1B => self.half = Half::Escape(false),
                _ => {}
            }
        }
    }

    // ---- Рисунок ----

    /// Цвет клетки — вместе с курсором: у клетки под ним цвета переставлены.
    fn shown(&self, number: u32, column: usize) -> u8 {
        let colour = self.rows[(number % ROWS) as usize].cells[column].colour;
        let here = self.cursor && number % ROWS == self.line % ROWS && column == self.at();
        if here { colour << 4 | colour >> 4 } else { colour }
    }
    /// Следующий кусок строки, который пора перерисовать, одного цвета: откуда он, цвет, буквы. `most` — не длиннее.
    fn piece(&mut self, number: u32, most: usize) -> Option<(usize, u8, Vec<u8>)> {
        let Row { from, to, .. } = *self.row(number);
        if from >= to {
            return None;
        }
        let colour = self.shown(number, from);
        let end = (from..to).take(most).find(|&at| self.shown(number, at) != colour).unwrap_or(to.min(from + most));
        let row = self.row(number);
        row.from = end;
        Some((from, colour, row.cells[from..end].iter().map(|cell| cell.letter).collect()))
    }

    fn hint(&mut self, to: &mut Steps, glyph: i32, line: i32) {
        let (above, below) = (self.top() - self.oldest(), self.back);
        self.told = (above, below);
        let lines = |count: u32| if count == 1 { "line" } else { "lines" };
        let right = match (above, below) {
            (0, 0) => String::from("PgUp, PgDn: scroll"),
            (_, 0) => format!("Page Up: {above} more {} above", lines(above)),
            (0, _) => format!("Page Down: {below} more {} below", lines(below)),
            _ => format!("Page Up: {above} above   Page Down: {below} below"),
        };
        let y = self.height as i32 * line;
        to.fill(Rect::new(0, y, COLUMNS as i32 * glyph, line), HINT_BACK);
        // Слева — язык ввода и клавиши, о которых иначе не узнать. Справа — куда листать; когда там длинно, слева остаётся
        // короткое. Язык — ярко: набранное в консоли исполняется, и раскладку лучше видеть до того, как начал печатать.
        let from = 1 + if self.language.is_empty() { 0 } else { self.language.chars().count() + 2 };
        let keys = "F1: help  Tab: finish  Ctrl+V: paste  Ctrl+Ins: copy";
        let left = if from + keys.len() + 2 + right.len() + 1 <= COLUMNS { keys } else { "F1: help  Tab: finish" };
        to.text(screen::MONO, glyph, y, &self.language, HINT_LOUD);
        to.text(screen::MONO, from as i32 * glyph, y, left, HINT_QUIET);
        let x = (COLUMNS - 1 - right.len()) as i32 * glyph;
        to.text(screen::MONO, x, y, &right, if (above, below) == (0, 0) { HINT_QUIET } else { HINT_LOUD });
    }
    /// Шаги для окна, не больше `room` байтов; `glyph` × `line` — размер клетки в точках. Пусто — экран уже такой, как надо. Собранное
    /// считается нарисованным: не дошло — зовите [`Sheet::forget`]. Окно на строку выше, чем сказано в [`Sheet::fit`]: последняя — подсказка.
    pub fn paint(&mut self, to: &mut Steps, room: usize, glyph: i32, line: i32) {
        const PIECE: usize = 12 + 16 + 3 * COLUMNS; // самый длинный кусок: заливка и текст
        let fresh = !self.open;
        if fresh || self.top() != self.shown_top {
            // Листали или приехала новая строка: на экране всё не на своём месте.
            (self.open, self.shown_top) = (true, self.top());
            (0..self.height).for_each(|i| self.touch(self.shown_top + i, 0, COLUMNS));
        }
        if fresh || self.told != (self.top() - self.oldest(), self.back) {
            self.hint(to, glyph, line);
        }
        for i in 0..self.height {
            while room - to.0.len() >= PIECE {
                let Some((from, colour, letters)) = self.piece(self.shown_top + i, COLUMNS) else { break };
                let (x, y) = (from as i32 * glyph, i as i32 * line);
                to.fill(Rect::new(x, y, letters.len() as i32 * glyph, line), PALETTE[usize::from(colour >> 4 & 15)]);
                let text: String = letters.iter().map(|&letter| unicode(letter)).collect();
                to.text(screen::MONO, x, y, text.trim_end(), PALETTE[usize::from(colour & 15)]);
            }
        }
    }
    /// То же для экрана Evo: шаги приказа TEXT.
    pub fn draw(&mut self, room: usize) -> Vec<u8> {
        let mut to = Vec::new();
        if !self.open {
            to.extend([0, WHITE]);
            (self.open, self.shown_top) = (true, 0);
            // Экран Evo сейчас чист: рисовать надо только то, что отличается от пробела обычным цветом.
            let drawn = |cell: &Cell| cell.letter != b' ' || cell.colour != WHITE;
            for row in &mut self.rows {
                row.from = row.cells.iter().position(drawn).unwrap_or(0);
                row.to = row.cells.iter().rposition(drawn).map_or(0, |last| last + 1);
            }
            self.touch_cursor();
        }
        // Сначала строки, которые видны, а с ними и новая: сдвиг, который её покажет, — последним.
        for i in 0..EVO_ROWS {
            let mut number = self.top() + i;
            if number > self.line && number >= EVO_ROWS {
                number -= EVO_ROWS; // ниже последней — самые старые, их место то же
            }
            if number < self.oldest() {
                continue;
            }
            loop {
                if room - to.len() < 6 {
                    return to;
                }
                let Some((from, colour, letters)) = self.piece(number, room - to.len() - 5) else { break };
                to.extend([1, (number % EVO_ROWS) as u8, from as u8, colour, letters.len() as u8]);
                to.extend(letters);
            }
        }
        if self.top() % EVO_ROWS != self.shown_top && room - to.len() >= 2 {
            self.shown_top = self.top() % EVO_ROWS;
            to.extend([2, self.shown_top as u8]);
        }
        to
    }
}
