//! Текст: строки файла, их раскладка по рядам окна и поиск.
//!
//! СТРОКА — как в файле. РЯД — то, что помещается в одну линию окна: длинная строка при переносе занимает несколько рядов.
use os::alloc::{string::String, vec::Vec};

/// Ряд: какой кусок какой строки в нём и сколько точек он занимает.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Row {
    pub line: usize,
    pub from: usize,
    pub to: usize,
    pub width: i32,
}
/// Найденное: строка и байты в ней.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Hit {
    pub line: usize,
    pub from: usize,
    pub to: usize,
}

pub struct Doc {
    pub lines: Vec<String>,
    /// В какой кодировке был файл: `TEXT_UTF8` и другие.
    pub encoding: u32,
    /// Файл длиннее: это только его начало.
    pub more: bool,
    pub rows: Vec<Row>,
    /// Самый длинный ряд, точек: по нему — горизонтальная прокрутка, когда перенос выключен.
    pub widest: i32,
}

/// Табуляция — до следующей границы четырёх знаков.
fn untab(line: &str) -> String {
    let mut out = String::new();
    let mut column = 0;
    for sign in line.chars() {
        if sign == '\t' {
            let spaces = 4 - column % 4;
            (0..spaces).for_each(|_| out.push(' '));
            column += spaces;
        } else {
            out.push(sign);
            column += 1;
        }
    }
    out
}
fn lower(sign: char) -> char {
    sign.to_lowercase().next().unwrap_or(sign)
}

impl Doc {
    pub fn new(text: &str, encoding: u32, more: bool) -> Doc {
        // Последний перевод строки закрывает строку, а не начинает новую пустую.
        let text = text.strip_suffix('\n').unwrap_or(text);
        Doc { lines: text.split('\n').map(untab).collect(), encoding, more, rows: Vec::new(), widest: 0 }
    }
    /// Разложить строки по рядам. `room` — ширина места под текст; `None` — перенос выключен: строка — один ряд.
    /// Переносим по последнему пробелу; слово длиннее ряда режем по целым знакам.
    pub fn layout(&mut self, width: &mut dyn FnMut(char) -> i32, room: Option<i32>) {
        self.rows.clear();
        self.widest = 0;
        for (line, text) in self.lines.iter().enumerate() {
            let (mut from, mut used) = (0, 0);
            // Где кончился последний пробел ряда и сколько точек ряд занимал вместе с ним.
            let mut space: Option<(usize, i32)> = None;
            for (at, sign) in text.char_indices() {
                let wide = width(sign);
                if room.is_some_and(|room| used + wide > room) && at > from {
                    let (cut, taken) = space.filter(|(cut, _)| *cut > from).unwrap_or((at, used));
                    self.rows.push(Row { line, from, to: cut, width: taken });
                    (from, used, space) = (cut, used - taken, None);
                }
                used += wide;
                if sign == ' ' {
                    space = Some((at + 1, used));
                }
            }
            self.rows.push(Row { line, from, to: text.len(), width: used });
        }
        self.widest = self.rows.iter().map(|row| row.width).max().unwrap_or(0);
    }
    /// В каком ряду лежит это место строки.
    pub fn row_of(&self, line: usize, at: usize) -> usize {
        let first = self.rows.partition_point(|row| row.line < line);
        let inside = self.rows[first..].iter().take_while(|row| row.line == line).take_while(|row| row.to <= at && row.to < self.lines[line].len()).count();
        (first + inside).min(self.rows.len().saturating_sub(1))
    }
    /// Найти все вхождения, не различая большие и маленькие буквы. Ищем в строках файла, а не в рядах: слово, которое
    /// перенос разрезал пополам, тоже найдётся.
    pub fn find(&self, query: &str) -> Vec<Hit> {
        let wanted: Vec<char> = query.chars().map(lower).collect();
        let mut hits = Vec::new();
        if wanted.is_empty() {
            return hits;
        }
        for (line, text) in self.lines.iter().enumerate() {
            let mut done = 0;
            while hits.len() < MOST
                && let Some((from, to)) = next(&text[done..], &wanted)
            {
                hits.push(Hit { line, from: done + from, to: done + to });
                done += to;
            }
        }
        hits
    }
}
/// Больше совпадений не запоминаем: счётчик скажет «10000+».
pub const MOST: usize = 10_000;
/// Первое вхождение: откуда и докуда. Сравниваем на месте: копия строки знак за знаком заняла бы в восемь раз больше самой строки.
fn next(text: &str, wanted: &[char]) -> Option<(usize, usize)> {
    text.char_indices().find_map(|(from, _)| {
        let mut signs = text[from..].char_indices();
        wanted.iter().all(|&one| signs.next().is_some_and(|(_, sign)| lower(sign) == one)).then(|| (from, from + signs.offset()))
    })
}
