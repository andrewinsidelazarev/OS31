//! Общее для команд: слова об ошибках, разбор строки, числа и даты словами.
use crate::{line::Console, say};
use core::fmt;
use os::{
    Call, Error, Result, Service,
    alloc::{borrow::Cow, string::String, vec, vec::Vec},
    time::Date,
};

/// Ошибка словами. `None` — слов для неё нет.
pub fn words(error: Error) -> Option<&'static str> {
    Some(match error {
        Error::ABSENT => "this OS has no such service",
        Error::STOPPED => "the service is stopped or turned off",
        Error::RESTARTED => "the service has just been restarted, try again",
        Error::DENIED => "not allowed",
        Error::NOT_FOUND => "not found",
        Error::FULL => "no room left",
        Error::BUSY => "busy, try again later",
        Error::BAD_VALUE => "not valid, check what you typed",
        Error::TIMEOUT => "timed out",
        Error::TOO_BIG => "too long",
        Error::BAD_MODULE => "this is not an application of this OS, or it is damaged",
        Error::NEWER => "it is made for a newer version of this OS",
        Error::NO_MEMORY => "not enough memory",
        Error::EXISTS => "this name is already in use",
        Error::NO_MEDIA => "the disk is not there",
        Error::READ_ONLY => "the disk is read-only",
        Error::NO_SPACE => "the disk is full",
        _ => return None,
    })
}
impl Console {
    pub fn complain(&mut self, error: Error) {
        match words(error) {
            Some(text) => say!(self, "Failed: {text}.\n"),
            None => say!(self, "Failed, error {}.\n", error.code()),
        }
    }
}

/// Первое слово и всё, что после него. В кавычках слово может быть с пробелами.
pub fn word(text: &str) -> (&str, &str) {
    let (text, end) = text.strip_prefix('"').map_or((text, ' '), |inside| (inside, '"'));
    let (word, rest) = text.split_once(end).unwrap_or((text, ""));
    (word, rest.trim_start_matches(' '))
}

/// Байты до нуля.
pub fn until_zero(bytes: &[u8]) -> &[u8] {
    bytes.split(|&byte| byte == 0).next().unwrap_or(bytes)
}
/// Имя из структуры договора: текст с нулём в конце.
pub fn name(bytes: &[u8]) -> Cow<'_, str> {
    String::from_utf8_lossy(until_zero(bytes))
}
/// Вызов, на который служба отвечает словом, не длиннее `room` байтов.
pub fn answer(service: &Service, call: Call, room: usize) -> Result<(String, [u32; 4])> {
    let mut text = vec![0; room];
    let answer = service.call(call.receive(&mut text))?;
    Ok((name(&text[..answer.size]).into_owned(), answer.ret))
}
/// Слова, которые служба перечисляет по номеру, с нуля.
pub fn answers(service: &Service, code: u32, room: usize) -> Vec<String> {
    (0..).map_while(|index| answer(service, Call::new(code).args([index, 0, 0, 0]), room).ok()).map(|(text, _)| text).collect()
}

/// Версия: по байту на число, старшее первым.
pub struct Version(pub u32);
impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.0 >> 16, self.0 >> 8 & 255, self.0 & 255)
    }
}
/// Сколько прошло: секунды — в часы, минуты и секунды.
pub struct Span(pub u32);
impl fmt::Display for Span {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{:02}:{:02}", self.0 / 3600, self.0 / 60 % 60, self.0 % 60)
    }
}
/// Число: год, месяц, день.
pub struct Day(pub u32);
impl fmt::Display for Day {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Date { year, month, day, .. } = Date::of(self.0);
        write!(f, "{year}-{month:02}-{day:02}")
    }
}
/// Адрес IPv4.
pub struct Ip(pub [u8; 4]);
impl fmt::Display for Ip {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [a, b, c, d] = self.0;
        write!(f, "{a}.{b}.{c}.{d}")
    }
}
