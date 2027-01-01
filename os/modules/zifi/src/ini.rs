//! Правка `zifi.ini` на месте: меняются только значения своих ключей. Порядок строк, комментарии, кодировка, концы строк и чужие
//! ключи остаются как были. Читают этот файл прошивка ESP32-S3 (`Firmware/src/config.cpp`) и программы Evo, поэтому правила — её:
//! строка — `ключ: значение`, комментарий начинается с `;` или `#`, из повторов ключа действует последний, а крайние пробелы
//! значения сохраняются, только если оно в кавычках.
use core::ops::{Deref, DerefMut};
use os::{alloc::vec::Vec, wipe};

/// Столько файла читает прошивка S3, столько букв в строке и столько ключей.
pub const LIMIT: usize = 1024;
const LINE: usize = 159;
const KEYS: usize = 16;

/// Почему значение туда не записать.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Refusal {
    /// Буквы, которых в этом файле не передать: кавычка в начале, перевод строки.
    Letters,
    /// Файл, строка или число ключей больше, чем читает прошивка S3.
    Size,
}

/// Одна строка файла. Все места — от начала файла.
struct Line {
    start: usize,
    /// Конец строки без `\r` и `\n`.
    end: usize,
    /// Первая буква ключа, его конец и начало значения (после двоеточия и пробелов).
    key: usize,
    key_end: usize,
    value: usize,
    comment: bool,
}
fn blank(byte: &u8) -> bool {
    matches!(byte, b' ' | b'\t')
}
fn eol(byte: &u8) -> bool {
    matches!(byte, b'\r' | b'\n')
}

/// Текст, в котором есть пароль Wi-Fi: ненужный больше, он стирается из памяти. Вырастая, `Vec` переезжает, а прежнее место
/// остаётся как было. Поэтому там, где текст правят, места сразу с запасом: см. `Ini::new`.
pub struct Secret(pub Vec<u8>);
impl Drop for Secret {
    fn drop(&mut self) {
        self.0.resize(self.0.capacity(), 0); // за концом текста могло остаться то, что в нём было раньше
        wipe(&mut self.0);
    }
}
impl Deref for Secret {
    type Target = Vec<u8>;
    fn deref(&self) -> &Vec<u8> {
        &self.0
    }
}
impl DerefMut for Secret {
    fn deref_mut(&mut self) -> &mut Vec<u8> {
        &mut self.0
    }
}

pub struct Ini(Secret);

impl Ini {
    /// Файл не длиннее `LIMIT`, и одно значение (настройка — до килобайта) его удвоит, не больше: дальше правка кончается отказом.
    pub fn new(text: &[u8]) -> Ini {
        let mut own = Vec::with_capacity(4 * LIMIT);
        own.extend_from_slice(text);
        Ini(Secret(own))
    }
    pub fn text(&self) -> &[u8] {
        &self.0
    }
    /// Строки вида `ключ: значение`, и закомментированные тоже.
    fn lines(&self) -> Vec<Line> {
        let (text, mut found) = (&self.0, Vec::new());
        let mut start = if text.starts_with(b"\xEF\xBB\xBF") { 3 } else { 0 };
        while start < text.len() {
            let end = text[start..].iter().position(eol).map_or(text.len(), |at| start + at);
            let line = &text[start..end];
            let skip = |from: usize| line[from..].iter().position(|byte| !blank(byte)).map_or(line.len(), |at| from + at);
            let mut key = skip(0);
            let comment = matches!(line.get(key), Some(b';' | b'#'));
            if comment {
                key = skip(key + line[key..].iter().take_while(|byte| matches!(byte, b';' | b'#')).count());
            }
            if let Some(colon) = line[key..].iter().position(|&byte| byte == b':').map(|at| key + at) {
                let key_end = colon - line[key..colon].iter().rev().take_while(|byte| blank(byte)).count();
                if key_end > key {
                    found.push(Line { start, end, key: start + key, key_end: start + key_end, value: start + skip(colon + 1), comment });
                }
            }
            start = end + text[end..].iter().take_while(|byte| eol(byte)).count();
        }
        found
    }
    fn is(&self, line: &Line, keys: &[&str]) -> bool {
        keys.iter().any(|key| self.0[line.key..line.key_end].eq_ignore_ascii_case(key.as_bytes()))
    }
    /// Записать значение. `keys` — имена одного и того же ключа: первое пишут, если в файле нет ни одного. `None` — ключ не нужен:
    /// его строки становятся комментарием. `number` — значение здесь число, и за ним в строке может стоять комментарий.
    pub fn set(&mut self, keys: &[&str], value: Option<&str>, number: bool) -> Result<(), Refusal> {
        let lines = self.lines();
        let mut own = lines.iter().filter(|line| self.is(line, keys));
        let Some(value) = value else {
            let starts: Vec<usize> = own.filter(|line| !line.comment).map(|line| line.key).collect();
            for start in starts.into_iter().rev() {
                self.0.insert(start, b';');
            }
            return self.fits();
        };
        // Действует последняя строка с ключом. Её нет — вернуть закомментированную: такую, где «;» стоит перед самым ключом, ведь
        // «; time: пояс в часах» — это пояснение. Нет и такой — дописать в конец.
        let off = |line: &&Line| line.comment && self.0[line.key - 1] == b';';
        let place = own.clone().rfind(|line| !line.comment).or_else(|| own.rfind(off));
        let Some(line) = place else {
            if value.is_empty() {
                return Ok(()); // чего в файле нет, то и так пусто
            }
            let end = if self.0.windows(2).any(|two| two == b"\r\n") { "\r\n" } else { "\n" };
            if self.0.last().is_some_and(|byte| !eol(byte)) {
                self.0.extend_from_slice(end.as_bytes());
            }
            for part in [keys[0].as_bytes(), b": ", &quoted(value, false)?, end.as_bytes()] {
                self.0.extend_from_slice(part);
            }
            return self.fits();
        };
        let (old, tail) = split(&self.0[line.value..line.end], number);
        let count = |text: &[u8]| core::str::from_utf8(text).ok().and_then(|text| text.trim_start_matches('+').parse::<i32>().ok());
        if number && !line.comment && count(old).is_some() && count(old) == count(value.as_bytes()) {
            return Ok(()); // «+2» и «2» — одно и то же
        }
        let new = quoted(value, old.first() == Some(&b'"'))?;
        let fresh = Secret([&self.0[line.key..line.value], &new, tail].concat());
        let place = if line.comment { line.start } else { line.key }..line.end;
        self.0.splice(place, fresh.iter().copied());
        self.fits()
    }
    /// Прочтёт ли такой файл прошивка S3.
    fn fits(&self) -> Result<(), Refusal> {
        let (lines, mut keys) = (self.lines(), Vec::<&[u8]>::new());
        for line in lines.iter().filter(|line| !line.comment) {
            let key = &self.0[line.key..line.key_end];
            if !keys.iter().any(|known| known.eq_ignore_ascii_case(key)) {
                keys.push(key);
            }
        }
        let good = self.0.len() <= LIMIT && keys.len() <= KEYS && lines.iter().all(|line| line.end - line.start <= LINE);
        if good { Ok(()) } else { Err(Refusal::Size) }
    }
}
/// Прежнее значение и то, что стоит за ним: у числа и у значения в кавычках там бывает комментарий.
fn split(old: &[u8], number: bool) -> (&[u8], &[u8]) {
    if old.first() == Some(&b'"') {
        let end = old[1..].iter().position(|&byte| byte == b'"').map_or(old.len(), |at| at + 2);
        return old.split_at(end);
    }
    let end = old.len() - old.iter().rev().take_while(|byte| blank(byte)).count();
    let digits = if number { old.iter().take_while(|byte| byte.is_ascii_digit() || matches!(byte, b'-' | b'+')).count() } else { 0 };
    old.split_at(if digits > 0 { digits } else { end })
}
/// Значение так, как его прочтут обратно.
fn quoted(value: &str, quotes: bool) -> Result<Secret, Refusal> {
    let edges = value.starts_with([' ', '\t']) || value.ends_with([' ', '\t']);
    if value.contains(['\r', '\n', '\0']) || value.starts_with('"') || (edges && value.contains('"')) {
        return Err(Refusal::Letters);
    }
    let quotes = edges || (quotes && !value.contains('"'));
    Ok(Secret(if quotes { [b"\"", value.as_bytes(), b"\""].concat() } else { value.as_bytes().to_vec() }))
}
