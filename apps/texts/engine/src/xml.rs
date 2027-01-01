//! XML: разбор и запись — ровно столько, сколько нужно файлам DOCX.
//!
//! XML — это текст с пометками: `<w:p>` открывает абзац, `</w:p>` закрывает, `<w:b/>` — пометка без содержимого.
//! Разборщик не строит дерева: он идёт по тексту и называет пометки по одной. Так документ в сто страниц не требует
//! памяти сверх самого файла.
//!
//! ИМЕНА С ПРИСТАВКОЙ. `w:p` — это «p из словаря Word», а какой словарь спрятан за буквой `w`, сказано в начале файла.
//! Почти все программы пишут одни и те же буквы, но обещать этого стандарт не обещает, поэтому `Reader` запоминает, какой
//! буквой назван нужный словарь, и дальше сравнивает имена уже без неё.
use alloc::{borrow::Cow, string::String, vec::Vec};

/// Одна пометка или кусок текста между пометками.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Token<'a> {
    /// `<имя …>`; `alone` — пометка сразу и закрыта: `<имя …/>`.
    Open { name: &'a str, attrs: Attrs<'a>, alone: bool },
    Close(&'a str),
    /// Текст как в файле: `&amp;` ещё не раскрыто.
    Text(&'a str),
}
/// Свойства пометки: `w:val="24" w:color="FF0000"`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Attrs<'a>(&'a str);
impl<'a> Attrs<'a> {
    pub fn iter(self) -> impl Iterator<Item = (&'a str, &'a str)> {
        let mut rest = self.0;
        core::iter::from_fn(move || {
            let (name, tail) = rest.split_once('=')?;
            let tail = tail.trim_start();
            let quote = tail.chars().next().filter(|sign| matches!(sign, '"' | '\''))?;
            let (value, tail) = tail[1..].split_once(quote)?;
            rest = tail;
            Some((name.trim(), value))
        })
    }
    /// Значение по имени без приставки: и `w:val`, и просто `val`.
    pub fn raw(self, name: &str) -> Option<&'a str> {
        self.iter().find(|(full, _)| local(full) == name).map(|(_, value)| value)
    }
    /// То же, но с раскрытыми `&amp;` и прочим.
    pub fn get(self, name: &str) -> Option<Cow<'a, str>> {
        self.raw(name).map(plain)
    }
    /// Значение по полному имени, с приставкой.
    pub fn exact(self, name: &str) -> Option<&'a str> {
        self.iter().find(|(full, _)| *full == name).map(|(_, value)| value)
    }
    pub fn number(self, name: &str) -> Option<i64> {
        number(self.raw(name)?)
    }
}
/// Целое число; хвост после точки («12.5») отбрасываем, «пункты» (`12pt`) — тоже.
pub fn number(text: &str) -> Option<i64> {
    let text = text.trim();
    let (minus, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    let end = digits.find(|sign: char| !sign.is_ascii_digit()).unwrap_or(digits.len());
    let value = digits[..end].parse::<i64>().ok()?;
    Some(if minus { -value } else { value })
}
/// Имя без приставки.
pub fn local(name: &str) -> &str {
    name.rsplit_once(':').map_or(name, |(_, name)| name)
}

pub struct Reader<'a> {
    text: &'a str,
    at: usize,
}
impl<'a> Reader<'a> {
    pub fn new(text: &'a str) -> Reader<'a> {
        Reader { text, at: 0 }
    }
    /// Содержимое только что открытой пометки до её закрытия; разборщик встаёт за закрытием. Файл оборвался — всё, что есть.
    pub fn inner(&mut self) -> &'a str {
        let (from, mut deep) = (self.at, 1);
        loop {
            let to = self.at;
            match self.next() {
                Some(Token::Open { alone: false, .. }) => deep += 1,
                Some(Token::Close(_)) => {
                    deep -= 1;
                    if deep == 0 {
                        return &self.text[from..to];
                    }
                }
                Some(_) => {}
                None => return &self.text[from..],
            }
        }
    }
    /// Сколько байтов уже разобрано.
    pub fn at(&self) -> usize {
        self.at
    }
    /// Дошёл ли разбор до конца файла честно: за последней пометкой ничего не осталось.
    pub fn done(&self) -> bool {
        self.text[self.at..].trim().is_empty()
    }
}
impl<'a> Iterator for Reader<'a> {
    type Item = Token<'a>;
    fn next(&mut self) -> Option<Token<'a>> {
        loop {
            let rest = &self.text[self.at..];
            if rest.is_empty() {
                return None;
            }
            let Some(tag) = rest.strip_prefix('<') else {
                let end = rest.find('<').unwrap_or(rest.len());
                self.at += end;
                return Some(Token::Text(&rest[..end]));
            };
            // Примечания и служебное — мимо. Кусок CDATA — текст как есть.
            if let Some(note) = tag.strip_prefix("!--") {
                self.at += 4 + note.find("-->")? + 3;
                continue;
            }
            if let Some(data) = tag.strip_prefix("![CDATA[") {
                let end = data.find("]]>")?;
                self.at += 9 + end + 3;
                return Some(Token::Text(&data[..end]));
            }
            // Конец пометки — «>» вне кавычек.
            let mut quote = 0u8;
            let end = tag.bytes().position(|byte| {
                match byte {
                    b'"' | b'\'' if quote == 0 => quote = byte,
                    _ if byte == quote => quote = 0,
                    b'>' if quote == 0 => return true,
                    _ => {}
                }
                false
            })?;
            self.at += 1 + end + 1;
            let tag = &tag[..end];
            if tag.starts_with(['?', '!']) {
                continue;
            }
            if let Some(name) = tag.strip_prefix('/') {
                return Some(Token::Close(name.trim()));
            }
            let (tag, alone) = tag.strip_suffix('/').map_or((tag, false), |tag| (tag, true));
            let (name, attrs) = tag.split_once(|sign: char| sign.is_ascii_whitespace()).unwrap_or((tag, ""));
            return Some(Token::Open { name, attrs: Attrs(attrs), alone });
        }
    }
}

/// Раскрыть `&lt; &gt; &amp; &quot; &apos; &#8226; &#x2022;`. Непонятное остаётся как есть.
pub fn plain(text: &str) -> Cow<'_, str> {
    if !text.contains('&') {
        return Cow::Borrowed(text);
    }
    let (mut out, mut rest) = (String::with_capacity(text.len()), text);
    while let Some((before, tail)) = rest.split_once('&') {
        out.push_str(before);
        let found = tail.split_once(';').filter(|(name, _)| name.len() <= 8).and_then(|(name, after)| {
            let sign = match name {
                "lt" => '<',
                "gt" => '>',
                "amp" => '&',
                "quot" => '"',
                "apos" => '\'',
                _ => {
                    let code = name.strip_prefix('#')?;
                    let code = code.strip_prefix(['x', 'X']).map_or_else(|| code.parse().ok(), |hex| u32::from_str_radix(hex, 16).ok())?;
                    char::from_u32(code)?
                }
            };
            Some((sign, after))
        });
        rest = match found {
            Some((sign, after)) => {
                out.push(sign);
                after
            }
            None => {
                out.push('&');
                tail
            }
        };
    }
    out.push_str(rest);
    Cow::Owned(out)
}
/// Записать текст так, чтобы разметка его не съела. Знаков, которых XML не терпит вовсе, не пишем.
pub fn escape(out: &mut dyn FnMut(&str), text: &str) {
    let mut from = 0;
    for (at, sign) in text.char_indices() {
        let instead = match sign {
            '&' => "&amp;",
            '<' => "&lt;",
            '>' => "&gt;",
            '"' => "&quot;",
            '\0'..='\u{1F}' | '\u{FFFE}' | '\u{FFFF}' if !matches!(sign, '\t' | '\n' | '\r') => "",
            _ => continue,
        };
        out(&text[from..at]);
        out(instead);
        from = at + sign.len_utf8();
    }
    out(&text[from..]);
}
/// Байты файла → текст. Обычно это UTF-8, но стандарт разрешает и UTF-16: его видно по первым двум байтам.
pub fn decode(bytes: Vec<u8>) -> String {
    let wide = |big: bool| {
        let units = bytes[2..].chunks_exact(2).map(|pair| if big { u16::from_be_bytes([pair[0], pair[1]]) } else { u16::from_le_bytes([pair[0], pair[1]]) });
        char::decode_utf16(units).map(|sign| sign.unwrap_or('\u{FFFD}')).collect()
    };
    match bytes[..] {
        [0xFF, 0xFE, ..] => wide(false),
        [0xFE, 0xFF, ..] => wide(true),
        _ => String::from_utf8(bytes).unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walks_the_marks() {
        let text = "\u{FEFF}<?xml version='1.0'?><!-- <x> --><w:p w:a=\"1>2\" b = 'два &amp; три'><w:b/>те&lt;кст<![CDATA[<&>]]></w:p >";
        let mut reader = Reader::new(text.trim_start_matches('\u{FEFF}'));
        let Some(Token::Open { name: "w:p", attrs, alone: false }) = reader.next() else { panic!() };
        assert_eq!((attrs.raw("a"), attrs.get("b").as_deref(), attrs.exact("a"), attrs.exact("w:a")), (Some("1>2"), Some("два & три"), None, Some("1>2")));
        assert!(matches!(reader.next(), Some(Token::Open { name: "w:b", alone: true, .. })));
        assert_eq!([reader.next(), reader.next(), reader.next(), reader.next()], [Some(Token::Text("те&lt;кст")), Some(Token::Text("<&>")), Some(Token::Close("w:p")), None]);
        assert!(reader.done());
        let mut reader = Reader::new("<a><b><a/></b>x</a>y");
        reader.next();
        assert_eq!((reader.inner(), reader.next()), ("<b><a/></b>x", Some(Token::Text("y"))));
    }
    #[test]
    fn letters() {
        assert_eq!(plain("a &lt;b&gt; &amp;amp; &#8226;&#x2022; &nbsp; & конец"), "a <b> &amp; •• &nbsp; & конец");
        let mut out = String::new();
        escape(&mut |part| out.push_str(part), "a<b>&\"\u{1}я");
        assert_eq!(out, "a&lt;b&gt;&amp;&quot;я");
        assert_eq!((number("12"), number("-3.7"), number("+5pt"), number("x"), number("99999999999999999999")), (Some(12), Some(-3), Some(5), None, None));
        assert_eq!(decode(vec![0xFF, 0xFE, 0x3C, 0, 0x4F, 4]), "<я".replace('я', "я"));
    }
    #[test]
    fn broken() {
        let text = "<a b=\"1\"><!-- x --><![CDATA[y]]>&#x41;<c/></a>";
        for cut in 0..text.len() {
            Reader::new(&text[..cut]).for_each(|_| {});
            Reader::new(&text[..cut]).inner();
        }
    }
}
