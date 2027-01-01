//! Текст CSS → слова: имена, числа, строки, скобки. Правила — из CSS Syntax.
use alloc::{borrow::Cow, string::String};

#[derive(Clone, Debug, PartialEq)]
pub enum Token<'a> {
    Name(Cow<'a, str>),
    /// Имя, сразу за которым открывается скобка: `rgb(`.
    Call(Cow<'a, str>),
    /// `@media`.
    At(Cow<'a, str>),
    /// `#fff`, `#header`.
    Hash(Cow<'a, str>),
    Text(Cow<'a, str>),
    Url(Cow<'a, str>),
    /// Число; `true` — целое.
    Number(f32, bool),
    Percent(f32),
    /// Число с единицей: `12px`.
    Size(f32, Cow<'a, str>),
    Sign(char),
    Space,
    End,
}
#[derive(Clone)]
pub struct Tokens<'a> {
    pub text: &'a str,
    pub at: usize,
}
fn starts_name(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_' || byte >= 0x80
}
fn in_name(byte: u8) -> bool {
    starts_name(byte) || byte.is_ascii_digit() || byte == b'-'
}
fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | 0x0C)
}
/// Степень десяти: таблица точнее и быстрее умножений в цикле.
fn power(ten: i32) -> f64 {
    const TABLE: [f64; 16] = [1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15];
    let size = TABLE[ten.unsigned_abs().min(15) as usize];
    if ten < 0 { 1.0 / size } else { size }
}
impl<'a> Tokens<'a> {
    pub fn new(text: &'a str) -> Tokens<'a> {
        Tokens { text, at: 0 }
    }
    fn byte(&self, ahead: usize) -> u8 {
        self.text.as_bytes().get(self.at + ahead).copied().unwrap_or(0)
    }
    pub fn rest(&self) -> &'a str {
        &self.text[self.at..]
    }
    fn is_name_here(&self) -> bool {
        match (self.byte(0), self.byte(1)) {
            (b'-', b'-') => true,
            (b'-', b'\\') => self.byte(2) != b'\n',
            (b'-', next) => starts_name(next),
            (b'\\', next) => next != b'\n' && next != 0,
            (byte, _) => starts_name(byte),
        }
    }
    fn is_number_here(&self) -> bool {
        let from = matches!(self.byte(0), b'+' | b'-') as usize;
        self.byte(from).is_ascii_digit() || self.byte(from) == b'.' && self.byte(from + 1).is_ascii_digit()
    }
    /// Знак после обратной черты: `\31 ` — это «1», `\:` — двоеточие.
    fn escape(&mut self, to: &mut String) {
        self.at += 1;
        let digits = self.rest().bytes().take(6).take_while(u8::is_ascii_hexdigit).count();
        if digits > 0 {
            let code = u32::from_str_radix(&self.rest()[..digits], 16).unwrap_or(0);
            self.at += digits;
            if self.byte(0) == b'\r' && self.byte(1) == b'\n' {
                self.at += 1;
            }
            if is_space(self.byte(0)) {
                self.at += 1;
            }
            to.push(char::from_u32(code).filter(|_| code != 0).unwrap_or('\u{FFFD}'));
        } else if let Some(letter) = self.rest().chars().next() {
            self.at += letter.len_utf8();
            to.push(letter);
        }
    }
    pub fn name(&mut self) -> Cow<'a, str> {
        let from = self.at;
        while in_name(self.byte(0)) && self.at < self.text.len() {
            self.at += 1;
        }
        if self.byte(0) != b'\\' {
            return Cow::Borrowed(&self.text[from..self.at]);
        }
        let mut name: String = self.text[from..self.at].into();
        loop {
            match self.byte(0) {
                b'\\' if self.byte(1) != b'\n' && self.at + 1 < self.text.len() => self.escape(&mut name),
                byte if in_name(byte) => {
                    let from = self.at;
                    while in_name(self.byte(0)) && self.at < self.text.len() {
                        self.at += 1;
                    }
                    name.push_str(&self.text[from..self.at]);
                }
                _ => return Cow::Owned(name),
            }
        }
    }
    fn number(&mut self) -> Token<'a> {
        let minus = self.byte(0) == b'-';
        self.at += matches!(self.byte(0), b'+' | b'-') as usize;
        let (mut digits, mut ten, mut whole) = (0u64, 0i32, true);
        while self.byte(0).is_ascii_digit() {
            if digits < 1 << 56 { digits = digits * 10 + (self.byte(0) - 48) as u64 } else { ten += 1 }
            self.at += 1;
        }
        if self.byte(0) == b'.' && self.byte(1).is_ascii_digit() {
            whole = false;
            self.at += 1;
            while self.byte(0).is_ascii_digit() {
                if digits < 1 << 56 {
                    digits = digits * 10 + (self.byte(0) - 48) as u64;
                    ten -= 1;
                }
                self.at += 1;
            }
        }
        let signed = matches!(self.byte(1), b'+' | b'-') as usize;
        if matches!(self.byte(0), b'e' | b'E') && self.byte(1 + signed).is_ascii_digit() {
            let minus = self.byte(1) == b'-';
            self.at += 1 + signed;
            let mut power = 0;
            while self.byte(0).is_ascii_digit() {
                power = (power * 10 + (self.byte(0) - 48) as i32).min(999);
                self.at += 1;
            }
            ten += if minus { -power } else { power };
            whole = false;
        }
        let number = (if ten == 0 { digits as f64 } else { digits as f64 * power(ten) }) as f32;
        let number = if minus { -number } else { number };
        if self.byte(0) == b'%' {
            self.at += 1;
            return Token::Percent(number);
        }
        if self.is_name_here() { Token::Size(number, self.name()) } else { Token::Number(number, whole) }
    }
    fn string(&mut self, quote: u8) -> Token<'a> {
        self.at += 1;
        let from = self.at;
        while self.at < self.text.len() && self.byte(0) != quote && self.byte(0) != b'\\' && self.byte(0) != b'\n' {
            self.at += 1;
        }
        if self.byte(0) != b'\\' {
            let text = &self.text[from..self.at];
            self.at += (self.byte(0) == quote) as usize;
            return Token::Text(Cow::Borrowed(text));
        }
        let mut text: String = self.text[from..self.at].into();
        while let Some(letter) = self.rest().chars().next() {
            match letter {
                '\\' if matches!(self.byte(1), b'\n' | b'\r') => self.at += 2,
                '\\' => self.escape(&mut text),
                '\n' => break,
                _ => {
                    self.at += letter.len_utf8();
                    if letter as u32 == quote as u32 {
                        break;
                    }
                    text.push(letter);
                }
            }
        }
        Token::Text(Cow::Owned(text))
    }
    fn url(&mut self) -> Token<'a> {
        while is_space(self.byte(0)) {
            self.at += 1;
        }
        if matches!(self.byte(0), b'"' | b'\'') {
            let Token::Text(text) = self.string(self.byte(0)) else { return Token::End };
            while self.at < self.text.len() && self.byte(0) != b')' {
                self.at += 1;
            }
            self.at = (self.at + 1).min(self.text.len());
            return Token::Url(text);
        }
        let mut url = String::new();
        let from = self.at;
        while self.at < self.text.len() && self.byte(0) != b')' {
            if self.byte(0) == b'\\' {
                if url.is_empty() {
                    url = self.text[from..self.at].into();
                }
                self.escape(&mut url);
            } else {
                let letter = self.rest().chars().next().unwrap_or(' ');
                if !url.is_empty() {
                    url.push(letter);
                }
                self.at += letter.len_utf8();
            }
        }
        let text = &self.text[from..self.at];
        self.at = (self.at + 1).min(self.text.len());
        Token::Url(if url.is_empty() { Cow::Borrowed(text.trim_end()) } else { Cow::Owned(url.trim_end().into()) })
    }
    fn skip_comments(&mut self) {
        while self.byte(0) == b'/' && self.byte(1) == b'*' {
            self.at = self.text[self.at + 2..].find("*/").map_or(self.text.len(), |end| self.at + 2 + end + 2);
        }
    }
    /// Следующее слово; пробелы тоже слово: в селекторах они значат «внутри».
    pub fn next(&mut self) -> Token<'a> {
        self.skip_comments();
        if self.at >= self.text.len() {
            return Token::End;
        }
        let byte = self.byte(0);
        if is_space(byte) {
            while is_space(self.byte(0)) {
                self.at += 1;
                self.skip_comments();
            }
            return Token::Space;
        }
        if self.is_number_here() {
            return self.number();
        }
        if self.is_name_here() {
            let name = self.name();
            if self.byte(0) != b'(' {
                return Token::Name(name);
            }
            self.at += 1;
            return if name.eq_ignore_ascii_case("url") { self.url() } else { Token::Call(name) };
        }
        match byte {
            b'"' | b'\'' => self.string(byte),
            b'#' if in_name(self.byte(1)) || self.byte(1) == b'\\' => {
                self.at += 1;
                Token::Hash(self.name())
            }
            b'@' => {
                self.at += 1;
                if self.is_name_here() { Token::At(self.name()) } else { Token::Sign('@') }
            }
            _ => {
                let sign = self.rest().chars().next().unwrap_or(' ');
                self.at += sign.len_utf8();
                Token::Sign(sign)
            }
        }
    }
    /// Следующее слово без пробелов перед ним.
    pub fn word(&mut self) -> Token<'a> {
        loop {
            let token = self.next();
            if token != Token::Space {
                return token;
            }
        }
    }
    pub fn peek(&self) -> Token<'a> {
        self.clone().word()
    }
    pub fn peek_raw(&self) -> Token<'a> {
        self.clone().next()
    }
    pub fn space(&mut self) {
        while self.peek_raw() == Token::Space {
            self.next();
        }
    }
    /// Съесть знак, если он следующий.
    pub fn eat(&mut self, sign: char) -> bool {
        let mut ahead = self.clone();
        let found = ahead.word() == Token::Sign(sign);
        if found {
            *self = ahead;
        }
        found
    }
    pub fn at_end(&self) -> bool {
        self.peek() == Token::End
    }
    /// Текст до одного из знаков `ends` вне скобок и строк; сам знак остаётся.
    pub fn until(&mut self, ends: &str) -> &'a str {
        let from = self.at;
        let mut deep = 0;
        loop {
            let before = self.at;
            match self.next() {
                Token::End => return &self.text[from..self.at],
                Token::Sign(sign) if deep == 0 && ends.contains(sign) => {
                    self.at = before;
                    return &self.text[from..before];
                }
                Token::Call(_) | Token::Sign('(' | '[' | '{') => deep += 1,
                Token::Sign(')' | ']' | '}') => {
                    if deep == 0 {
                        self.at = before;
                        return &self.text[from..before];
                    }
                    deep -= 1;
                }
                _ => {}
            }
        }
    }
    /// Пропустить пробелы и примечания.
    pub fn lead(&mut self) {
        self.skip_comments();
        while is_space(self.byte(0)) {
            self.at += 1;
            self.skip_comments();
        }
    }
    /// Содержимое скобок: открывающая уже прочитана, закрывающая будет съедена.
    pub fn inside(&mut self) -> &'a str {
        let text = self.until("");
        self.next();
        text
    }
}
