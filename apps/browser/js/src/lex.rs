//! Чтение слов программы: имена, числа, строки, знаки действий.
//!
//! Исходный текст остаётся в памяти как пришёл, в UTF-8: из него функции компилируются по мере надобности. Место в тексте — номер байта.
use crate::{
    Vm,
    strings::{Chars, Hash, Text},
    value::Value,
};
use alloc::{boxed::Box, format, string::String, vec::Vec};
use core::{
    marker::PhantomData,
    ops::{Range, RangeFrom},
};

/// Ошибка разбора: место и слова.
pub struct Fail {
    pub at: usize,
    pub why: String,
}
impl Fail {
    #[cold]
    #[inline(never)]
    pub fn new(at: usize, why: String) -> Box<Fail> {
        Box::new(Fail { at, why })
    }
}
/// Ошибка лежит в стороне: тогда удачный ответ, а он бывает почти всегда, помещается в регистры процессора.
pub type Parsed<T> = core::result::Result<T, Box<Fail>>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[rustfmt::skip]
pub enum T {
    End, Name, Private, Int, Num, Big, Str, Tick,
    // знаки
    LBrace, RBrace, LParen, RParen, LBracket, RBracket, Dot, Dots, Semi, Comma, Question, Colon, Arrow, OptDot,
    Lt, Gt, Le, Ge, EqEq, NotEq, Eqq, NotEqq, Plus, Minus, Star, Slash, Percent, Pow, Inc, Dec, Shl, Sar, Shr, And, Or, Xor, Not, Tilde,
    AndAnd, OrOr, Nullish, Assign, AddTo, SubTo, MulTo, DivTo, ModTo, PowTo, ShlTo, SarTo, ShrTo, AndTo, OrTo, XorTo, AndAndTo, OrOrTo, NullishTo,
    // слова
    Break, Case, Catch, Class, Const, Continue, Debugger, Default, Delete, Do, Else, Export, Extends, False, Finally, For, Function, If,
    Import, In, Instanceof, New, Null, Return, Super, Switch, This, Throw, True, Try, Typeof, Var, Void, While, With, Enum,
}
impl T {
    /// Слово языка, которое после точки — обычное имя: `promise.catch`.
    pub fn is_word(self) -> bool {
        self as u8 >= T::Break as u8
    }
}

#[derive(Clone, Copy)]
pub struct Token {
    pub kind: T,
    /// Имя или строка — значением; у целого числа — само число.
    pub value: Value,
    pub number: f64,
    pub from: usize,
    pub to: usize,
    /// Перед словом был перевод строки: от этого зависит, где кончается команда без точки с запятой.
    pub line: bool,
    /// Имя записано через `\u…`: словом языка такое не считается. У строки — были обратные косые.
    pub escaped: bool,
}
pub const START: Token = Token { kind: T::End, value: Value::UNDEF, number: 0.0, from: 0, to: 0, line: false, escaped: false };

/// Текст, который читает разборщик: весь скрипт или только одна его функция. Места в нём и тогда считаются от начала скрипта.
#[derive(Clone, Copy)]
pub struct Source<'a> {
    /// Где начинался бы текст, если бы он был здесь целиком.
    zero: *const u8,
    end: usize,
    life: PhantomData<&'a [u8]>,
}
impl<'a> Source<'a> {
    /// `from` — место первого байта `text` в скрипте.
    pub fn new(text: &'a [u8], from: usize) -> Source<'a> {
        Source { zero: text.as_ptr().wrapping_sub(from), end: from + text.len(), life: PhantomData }
    }
    #[inline(always)]
    pub fn get(&self, at: usize) -> Option<&'a u8> {
        // SAFETY: разборщик начинает с `from` и назад за это место не ходит.
        if at < self.end { Some(unsafe { &*self.zero.wrapping_add(at) }) } else { None }
    }
    pub fn len(&self) -> usize {
        self.end
    }
    pub fn is_empty(&self) -> bool {
        self.end == 0
    }
}
impl core::ops::Index<usize> for Source<'_> {
    type Output = u8;
    #[inline(always)]
    fn index(&self, at: usize) -> &u8 {
        match self.get(at) {
            Some(byte) => byte,
            None => panic!("past the end of the script"),
        }
    }
}
impl core::ops::Index<Range<usize>> for Source<'_> {
    type Output = [u8];
    #[inline(always)]
    fn index(&self, part: Range<usize>) -> &[u8] {
        assert!(part.start <= part.end && part.end <= self.end);
        // SAFETY: проверено строкой выше, а начало — см. `get`.
        unsafe { core::slice::from_raw_parts(self.zero.wrapping_add(part.start), part.end - part.start) }
    }
}
impl core::ops::Index<RangeFrom<usize>> for Source<'_> {
    type Output = [u8];
    fn index(&self, part: RangeFrom<usize>) -> &[u8] {
        &self[part.start..self.end]
    }
}

pub struct Lexer<'a> {
    pub text: Source<'a>,
    pub at: usize,
}

/// Байты, из которых состоят имена на латинице. Таблица быстрее, чем сравнивать каждый байт со всеми промежутками.
static IN_NAME: [bool; 256] = {
    let (mut table, mut at) = ([false; 256], 0);
    while at < 128 {
        table[at] = (at as u8).is_ascii_alphanumeric() || at == b'$' as usize || at == b'_' as usize;
        at += 1;
    }
    table
};
fn starts_name(code: u32) -> bool {
    code < 128 && (code as u8).is_ascii_alphabetic() || code == 36 || code == 95 || code >= 128 && crate::regex::in_name(code, true)
}
fn continues_name(code: u32) -> bool {
    if code < 128 { IN_NAME[code as usize] } else { crate::regex::in_name(code, false) }
}
/// Знак UTF-8, начинающийся с байта `at`: код и длина.
pub fn decode(text: Source, at: usize) -> (u32, usize) {
    let first = text[at] as u32;
    let next = |step: usize| text.get(at + step).map_or(0, |byte| (*byte & 0x3F) as u32);
    match first {
        0..0x80 => (first, 1),
        0xC0..0xE0 => ((first & 0x1F) << 6 | next(1), 2),
        0xE0..0xF0 => ((first & 0x0F) << 12 | next(1) << 6 | next(2), 3),
        0xF0..0xF8 => ((first & 7) << 18 | next(1) << 12 | next(2) << 6 | next(3), 4),
        _ => (0xFFFD, 1),
    }
}

impl Lexer<'_> {
    #[inline(always)]
    fn peek(&self, step: usize) -> u8 {
        self.text.get(self.at + step).copied().unwrap_or(0)
    }
    fn fail<X>(&self, at: usize, why: &str) -> Parsed<X> {
        Err(Fail::new(at, why.into()))
    }
    /// Пропустить пробелы и примечания. Ответ: был ли перевод строки.
    fn skip(&mut self) -> Parsed<bool> {
        let mut line = false;
        loop {
            match self.peek(0) {
                b' ' | b'\t' | 0x0B | 0x0C => self.at += 1,
                b'\n' | b'\r' => {
                    line = true;
                    self.at += 1;
                }
                b'/' if self.peek(1) == b'/' => self.skip_line(),
                b'/' if self.peek(1) == b'*' => {
                    let from = self.at;
                    self.at += 2;
                    while !(self.peek(0) == b'*' && self.peek(1) == b'/') {
                        if self.at >= self.text.len() {
                            return self.fail(from, "Unterminated comment");
                        }
                        line |= self.peek(0) == b'\n';
                        self.at += 1;
                    }
                    self.at += 2;
                }
                // Примечания из времён, когда скрипты прятали от старых браузеров.
                b'<' if self.text[self.at..].starts_with(b"<!--") => self.skip_line(),
                b'-' if line && self.text[self.at..].starts_with(b"-->") => self.skip_line(),
                0xC2 if self.peek(1) == 0xA0 => self.at += 2,
                0xE2 if self.peek(1) == 0x80 && matches!(self.peek(2), 0xA8 | 0xA9) => {
                    line = true;
                    self.at += 3;
                }
                0xE2 if self.peek(1) == 0x80 && matches!(self.peek(2), 0x80..=0x8A | 0xAF) => self.at += 3,
                0xEF if self.peek(1) == 0xBB && self.peek(2) == 0xBF => self.at += 3,
                0xE3 if self.peek(1) == 0x80 && self.peek(2) == 0x80 => self.at += 3,
                _ => return Ok(line),
            }
        }
    }
    pub fn skip_line(&mut self) {
        while self.at < self.text.len() && !matches!(self.text[self.at], b'\n' | b'\r') {
            self.at += 1;
        }
    }
    /// Прочитать следующее слово. Оно пишется прямо туда, где будет нужно: лишних копий нет.
    pub fn next(&mut self, vm: &mut Vm, token: &mut Token) -> Parsed<()> {
        // Чаще всего слова стоят вплотную: в сжатых скриптах пробелы и примечания убраны.
        let line = if self.peek(0) > b'/' && self.peek(0) < 128 && self.peek(0) != b'<' { false } else { self.skip()? };
        let from = self.at;
        (token.kind, token.line, token.from, token.escaped) = (T::End, line, from, false);
        if from >= self.text.len() {
            token.to = from;
            return Ok(());
        }
        let first = self.text[from];
        token.kind = match first {
            b'a'..=b'z' | b'A'..=b'Z' | b'$' | b'_' | b'\\' | 128.. => {
                self.word(vm, token)?;
                if token.escaped { T::Name } else { word_kind(&self.text[from..self.at]) }
            }
            b'0'..=b'9' => self.number(vm, token)?,
            b'.' if self.peek(1).is_ascii_digit() => self.number(vm, token)?,
            b'"' | b'\'' => {
                self.string(vm, first, token)?;
                T::Str
            }
            b'#' => {
                self.at += 1;
                self.word(vm, token)?;
                let name = format!("#{}", vm.key_text(token.value));
                token.value = vm.name(&name);
                T::Private
            }
            _ => self.sign(first)?,
        };
        token.to = self.at;
        Ok(())
    }
    fn word(&mut self, vm: &mut Vm, token: &mut Token) -> Parsed<()> {
        let from = self.at;
        // Число, по которому имя ищут в таблице, считается за тот же проход.
        let mut hash = Hash::NEW;
        while let Some(byte) = self.text.get(self.at)
            && IN_NAME[*byte as usize]
        {
            hash.add(*byte as u32);
            self.at += 1;
        }
        let next = self.peek(0);
        if next < 128 && next != b'\\' {
            if from == self.at {
                return self.fail(from, "Invalid or unexpected token");
            }
            token.value = vm.atom_with(Chars::Narrow(&self.text[from..self.at]), hash.done());
            return Ok(());
        }
        let mut name = Text::new();
        name.push_chars(Chars::Narrow(&self.text[from..self.at]));
        while self.at < self.text.len() {
            let start = self.at;
            let code = if self.text[start] == b'\\' {
                self.at += 1;
                if self.peek(0) != b'u' {
                    return self.fail(start, "Invalid Unicode escape sequence");
                }
                self.at += 1;
                token.escaped = true;
                self.unicode()?
            } else {
                let (code, size) = decode(self.text, start);
                self.at += size;
                code
            };
            if !(if name.is_empty() { starts_name(code) } else { continues_name(code) }) {
                if name.is_empty() {
                    return self.fail(start, "Invalid or unexpected token");
                }
                self.at = start;
                break;
            }
            name.push_point(code);
        }
        token.value = vm.atom_of(name.chars());
        Ok(())
    }
    /// То, что после `\u`: четыре цифры или `{…}`.
    fn unicode(&mut self) -> Parsed<u32> {
        let from = self.at;
        let mut code = 0u32;
        if self.peek(0) == b'{' {
            self.at += 1;
            while self.peek(0) != b'}' {
                let Some(digit) = (self.peek(0) as char).to_digit(16) else { return self.fail(from, "Invalid Unicode escape sequence") };
                code = code << 4 | digit;
                self.at += 1;
                if code > 0x10FFFF {
                    return self.fail(from, "Undefined Unicode code-point");
                }
            }
            self.at += 1;
            return Ok(code);
        }
        for _ in 0..4 {
            let Some(digit) = (self.peek(0) as char).to_digit(16) else { return self.fail(from, "Invalid Unicode escape sequence") };
            code = code << 4 | digit;
            self.at += 1;
        }
        Ok(code)
    }
    fn number(&mut self, vm: &mut Vm, token: &mut Token) -> Parsed<T> {
        let from = self.at;
        // Короткое целое — почти все числа в программах.
        let (mut whole, mut at) = (0, from);
        while let Some(digit @ b'0'..=b'9') = self.text.get(at)
            && at - from < 9
        {
            whole = whole * 10 + (*digit - b'0') as i32;
            at += 1;
        }
        let next = self.text.get(at).copied().unwrap_or(0);
        if at > from && (self.text[from] != b'0' || at == from + 1) && next != b'.' && !IN_NAME[next as usize] && next < 128 {
            self.at = at;
            token.value = Value::int(whole);
            return Ok(T::Int);
        }
        let base = match (self.text[from], self.peek(1) | 32) {
            (b'0', b'x') => 16,
            (b'0', b'o') => 8,
            (b'0', b'b') => 2,
            _ => 10,
        };
        let mut digits = String::new();
        if base != 10 {
            self.at += 2;
            while (self.peek(0) as char).is_digit(base) || self.peek(0) == b'_' {
                if self.peek(0) != b'_' {
                    digits.push(self.peek(0) as char);
                }
                self.at += 1;
            }
            if digits.is_empty() {
                return self.fail(from, "Invalid or unexpected token");
            }
            if self.peek(0) == b'n' {
                self.at += 1;
                let text = format!("{}{digits}", ["0b", "0o", "0x"][(base as usize / 8).min(2)]);
                token.value = vm.name(&text);
                return Ok(T::Big);
            }
            token.number = digits.chars().fold(0.0, |sum, digit| sum * base as f64 + digit.to_digit(base).unwrap_or(0) as f64);
            return Ok(self.whole(token));
        }
        let mut plain = true;
        while self.peek(0).is_ascii_digit() || self.peek(0) == b'_' {
            self.at += 1;
        }
        if self.peek(0) == b'n' {
            digits.extend(self.text[from..self.at].iter().filter(|byte| **byte != b'_').map(|byte| *byte as char));
            self.at += 1;
            token.value = vm.name(&digits);
            return Ok(T::Big);
        }
        // Старая восьмеричная запись: 017 — это 15, но 019 — девятнадцать.
        if self.text[from] == b'0' && self.at > from + 1 && self.text[from..self.at].iter().all(|byte| (b'0'..b'8').contains(byte)) {
            token.number = self.text[from..self.at].iter().fold(0.0, |sum, digit| sum * 8.0 + (*digit - 48) as f64);
            return Ok(self.whole(token));
        }
        if self.peek(0) == b'.' {
            plain = false;
            self.at += 1;
            while self.peek(0).is_ascii_digit() || self.peek(0) == b'_' {
                self.at += 1;
            }
        }
        if self.peek(0) | 32 == b'e' && (self.peek(1).is_ascii_digit() || matches!(self.peek(1), b'+' | b'-') && self.peek(2).is_ascii_digit()) {
            plain = false;
            self.at += 2;
            while self.peek(0).is_ascii_digit() {
                self.at += 1;
            }
        }
        if starts_name(self.peek(0) as u32) && self.peek(0) < 128 {
            return self.fail(self.at, "Invalid or unexpected token");
        }
        if plain && self.at - from < 10 {
            token.number = self.text[from..self.at].iter().filter(|byte| **byte != b'_').fold(0, |sum, digit| sum * 10 + (*digit - 48) as i32) as f64;
        } else {
            digits.extend(self.text[from..self.at].iter().filter(|byte| **byte != b'_').map(|byte| *byte as char));
            token.number = digits.parse().unwrap_or(f64::NAN);
        }
        Ok(self.whole(token))
    }
    fn whole(&self, token: &mut Token) -> T {
        let whole = token.number as i32;
        if whole as f64 == token.number && whole <= crate::value::INT_MAX {
            token.value = Value::int(whole);
            return T::Int;
        }
        T::Num
    }
    fn string(&mut self, vm: &mut Vm, quote: u8, token: &mut Token) -> Parsed<()> {
        self.at += 1;
        let from = self.at;
        // Чаще всего в строке только обычные знаки: тогда она берётся одним куском.
        while self.at < self.text.len() && !matches!(self.text[self.at], b'\\' | b'\n' | 128..) && self.text[self.at] != quote {
            self.at += 1;
        }
        if self.peek(0) == quote && self.at < self.text.len() {
            token.value = vm.atom_of(Chars::Narrow(&self.text[from..self.at]));
            self.at += 1;
            return Ok(());
        }
        let mut text = Text::new();
        // Бывают строки и по мегабайту: место под них берём сразу, посчитав знаки до закрывающей кавычки.
        let rest = &self.text[from..];
        let rest = &rest[..rest[self.at - from..].iter().position(|byte| *byte == quote).unwrap_or(0) + self.at - from];
        text.expect(rest.iter().filter(|byte| **byte & 0xC0 != 0x80).count(), rest.iter().any(|byte| *byte > 0xC3));
        text.push_chars(Chars::Narrow(&self.text[from..self.at]));
        loop {
            if self.at >= self.text.len() || self.text[self.at] == b'\n' {
                return self.fail(from - 1, "Invalid or unexpected token");
            }
            let byte = self.text[self.at];
            if byte == quote {
                self.at += 1;
                break;
            }
            if byte == b'\\' {
                token.escaped = true;
                self.escape(&mut text)?;
                continue;
            }
            let (code, size) = decode(self.text, self.at);
            self.at += size;
            text.push_point(code);
        }
        if text.is_lost() {
            return self.fail(from - 1, "Invalid string length");
        }
        token.value = vm.atom_of(text.chars());
        Ok(())
    }
    /// Знак, записанный через обратную косую.
    fn escape(&mut self, text: &mut Text) -> Parsed<()> {
        let from = self.at;
        self.at += 1;
        if self.at >= self.text.len() {
            return self.fail(from, "Invalid or unexpected token");
        }
        let (code, size) = decode(self.text, self.at);
        self.at += size;
        let code = match code as u8 {
            _ if code == 0x2028 || code == 0x2029 => return Ok(()),
            _ if code > 127 => code,
            b'n' => 10,
            b't' => 9,
            b'r' => 13,
            b'b' => 8,
            b'v' => 11,
            b'f' => 12,
            b'\r' => {
                if self.peek(0) == b'\n' {
                    self.at += 1;
                }
                return Ok(());
            }
            b'\n' => return Ok(()),
            b'x' => {
                let (high, low) = ((self.peek(0) as char).to_digit(16), (self.peek(1) as char).to_digit(16));
                let (Some(high), Some(low)) = (high, low) else { return self.fail(from, "Invalid hexadecimal escape sequence") };
                self.at += 2;
                high << 4 | low
            }
            b'u' => self.unicode()?,
            b'0'..=b'7' => {
                let mut number = code - 48;
                while number < 32 && (b'0'..b'8').contains(&self.peek(0)) {
                    number = number * 8 + (self.peek(0) - 48) as u32;
                    self.at += 1;
                }
                number
            }
            _ => code,
        };
        text.push_point(code);
        Ok(())
    }
    /// Кусок строки в обратных кавычках: до `${` или до конца. Ответ: готовый текст (или «ничего», если в нём ошибка), как он
    /// записан, и кончилась ли вся строка.
    pub fn template(&mut self, vm: &mut Vm) -> Parsed<(Value, Value, bool)> {
        let from = self.at;
        let (mut text, mut raw, mut good) = (Text::new(), Text::new(), true);
        loop {
            if self.at >= self.text.len() {
                return self.fail(from, "Unterminated template literal");
            }
            let end = match self.text[self.at] {
                b'`' => true,
                b'$' if self.peek(1) == b'{' => false,
                b'\\' => {
                    let start = self.at;
                    if self.escape(&mut text).is_err() {
                        good = false;
                    }
                    self.at = self.at.max(start + 2);
                    let mut at = start;
                    while at < self.at {
                        let (code, size) = decode(self.text, at);
                        raw.push_point(code);
                        at += size;
                    }
                    continue;
                }
                b'\r' => {
                    self.at += if self.peek(1) == b'\n' { 2 } else { 1 };
                    text.push(10);
                    raw.push(10);
                    continue;
                }
                _ => {
                    let (code, size) = decode(self.text, self.at);
                    self.at += size;
                    text.push_point(code);
                    raw.push_point(code);
                    continue;
                }
            };
            self.at += if end { 1 } else { 2 };
            let cooked = if good { vm.atom_of(text.chars()) } else { Value::UNDEF };
            return Ok((cooked, vm.atom_of(raw.chars()), end));
        }
    }
    /// Регулярное выражение. Косая черта — ещё и деление, поэтому о нём просит разборщик, когда ждёт значение.
    pub fn regex(&mut self, vm: &mut Vm, from: usize) -> Parsed<(Value, Value)> {
        self.at = from + 1;
        let mut in_class = false;
        loop {
            match self.peek(0) {
                0 | b'\n' if self.at >= self.text.len() || self.peek(0) == b'\n' => {
                    return self.fail(from, "Invalid regular expression: missing /");
                }
                b'\\' => self.at += 1,
                b'[' => in_class = true,
                b']' => in_class = false,
                b'/' if !in_class => break,
                _ => {}
            }
            self.at += 1;
        }
        let source = core::str::from_utf8(&self.text[from + 1..self.at]).unwrap_or("");
        let source = vm.name(source);
        self.at += 1;
        let start = self.at;
        while self.peek(0).is_ascii_alphanumeric() {
            self.at += 1;
        }
        let flags = vm.atom_of(Chars::Narrow(&self.text[start..self.at]));
        Ok((source, flags))
    }
    #[rustfmt::skip]
    fn sign(&mut self, first: u8) -> Parsed<T> {
        let (b, c, d) = (self.peek(1), self.peek(2), self.peek(3));
        let (kind, size) = match first {
            b'{' => (T::LBrace, 1), b'}' => (T::RBrace, 1), b'(' => (T::LParen, 1), b')' => (T::RParen, 1),
            b'[' => (T::LBracket, 1), b']' => (T::RBracket, 1), b';' => (T::Semi, 1), b',' => (T::Comma, 1), b':' => (T::Colon, 1),
            b'~' => (T::Tilde, 1), b'`' => (T::Tick, 1),
            b'.' => if b == b'.' && c == b'.' { (T::Dots, 3) } else { (T::Dot, 1) },
            b'?' => if b == b'?' { if c == b'=' { (T::NullishTo, 3) } else { (T::Nullish, 2) } }
                    else if b == b'.' && !c.is_ascii_digit() { (T::OptDot, 2) } else { (T::Question, 1) },
            b'<' => if b == b'<' { if c == b'=' { (T::ShlTo, 3) } else { (T::Shl, 2) } } else if b == b'=' { (T::Le, 2) } else { (T::Lt, 1) },
            b'>' => if b == b'>' {
                        if c == b'>' { if d == b'=' { (T::ShrTo, 4) } else { (T::Shr, 3) } }
                        else if c == b'=' { (T::SarTo, 3) } else { (T::Sar, 2) }
                    } else if b == b'=' { (T::Ge, 2) } else { (T::Gt, 1) },
            b'=' => if b == b'=' { if c == b'=' { (T::Eqq, 3) } else { (T::EqEq, 2) } } else if b == b'>' { (T::Arrow, 2) } else { (T::Assign, 1) },
            b'!' => if b == b'=' { if c == b'=' { (T::NotEqq, 3) } else { (T::NotEq, 2) } } else { (T::Not, 1) },
            b'+' => if b == b'+' { (T::Inc, 2) } else if b == b'=' { (T::AddTo, 2) } else { (T::Plus, 1) },
            b'-' => if b == b'-' { (T::Dec, 2) } else if b == b'=' { (T::SubTo, 2) } else { (T::Minus, 1) },
            b'*' => if b == b'*' { if c == b'=' { (T::PowTo, 3) } else { (T::Pow, 2) } } else if b == b'=' { (T::MulTo, 2) } else { (T::Star, 1) },
            b'/' => if b == b'=' { (T::DivTo, 2) } else { (T::Slash, 1) },
            b'%' => if b == b'=' { (T::ModTo, 2) } else { (T::Percent, 1) },
            b'&' => if b == b'&' { if c == b'=' { (T::AndAndTo, 3) } else { (T::AndAnd, 2) } } else if b == b'=' { (T::AndTo, 2) } else { (T::And, 1) },
            b'|' => if b == b'|' { if c == b'=' { (T::OrOrTo, 3) } else { (T::OrOr, 2) } } else if b == b'=' { (T::OrTo, 2) } else { (T::Or, 1) },
            b'^' => if b == b'=' { (T::XorTo, 2) } else { (T::Xor, 1) },
            _ => return self.fail(self.at, "Invalid or unexpected token"),
        };
        self.at += size;
        Ok(kind)
    }
}
#[rustfmt::skip]
fn word_kind(word: &[u8]) -> T {
    // Почти все слова — имена: их видно по длине и первой букве.
    if word.len() < 2 || word.len() > 10 || !(b'b'..=b'w').contains(&word[0]) || !word[1].is_ascii_lowercase() {
        return T::Name;
    }
    match word {
        b"break" => T::Break, b"case" => T::Case, b"catch" => T::Catch, b"class" => T::Class, b"const" => T::Const, b"continue" => T::Continue,
        b"debugger" => T::Debugger, b"default" => T::Default, b"delete" => T::Delete, b"do" => T::Do, b"else" => T::Else, b"export" => T::Export,
        b"extends" => T::Extends, b"false" => T::False, b"finally" => T::Finally, b"for" => T::For, b"function" => T::Function, b"if" => T::If,
        b"import" => T::Import, b"in" => T::In, b"instanceof" => T::Instanceof, b"new" => T::New, b"null" => T::Null, b"return" => T::Return,
        b"super" => T::Super, b"switch" => T::Switch, b"this" => T::This, b"throw" => T::Throw, b"true" => T::True, b"try" => T::Try,
        b"typeof" => T::Typeof, b"var" => T::Var, b"void" => T::Void, b"while" => T::While, b"with" => T::With, b"enum" => T::Enum,
        _ => T::Name,
    }
}
/// Номер строки для сообщения об ошибке.
pub fn line_of(text: &[u8], at: usize) -> (usize, usize) {
    let before = &text[..at.min(text.len())];
    let start = before.iter().rposition(|byte| *byte == b'\n').map_or(0, |place| place + 1);
    (before.iter().filter(|byte| **byte == b'\n').count() + 1, at - start + 1)
}
pub type Names = Vec<Value>;
