//! Запрос к серверу в интернете: «дай страницу по такому-то адресу». Это протокол HTTP, а идёт он через службу `tls` — то
//! есть зашифрован, и сервер проверен по сертификату (вместе это называют HTTPS).
//!
//! Разговор короткий. Мы соединяемся, пишем несколько строк — что нужно и у кого, — и пустую строку в конце:
//! ```text
//! GET /v1/forecast?latitude=46.07 HTTP/1.1
//! Host: api.open-meteo.com
//! Connection: close
//! ```
//! Сервер отвечает строкой «HTTP/1.1 200 OK» (200 — «вот, держи»; 404 — «такого нет»; 503 — «не могу, занят»), своими
//! строками-пояснениями, пустой строкой и самим ответом. Длину ответа он называет заранее (`Content-Length`) или шлёт его
//! кусками, перед каждым — его размер (`Transfer-Encoding: chunked`); встречается и то и другое.
use core::fmt;
use core::time::Duration;
use os::{
    Error,
    alloc::{format, string::String, vec, vec::Vec},
    net::Net,
};

/// Сколько ждать соединения и каждого куска ответа, и сколько — всего ответа.
const STEP: Duration = Duration::from_secs(12);
const WHOLE: u64 = 30_000;
/// Ответ длиннее нам не нужен: самый большой из настоящих — 40 КБ.
const LIMIT: usize = 256 * 1024;

/// Почему ответа нет.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Trouble {
    /// Не соединились или соединение оборвалось.
    Link(Error),
    /// Сервер ответил отказом: его число.
    Refused(u32),
    /// Ответ не разобрать.
    Strange,
}
impl fmt::Display for Trouble {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Trouble::Link(error) => write!(f, "no connection ({error})"),
            Trouble::Refused(status) => write!(f, "the server said {status}"),
            Trouble::Strange => write!(f, "the answer is not understood"),
        }
    }
}

/// Спросить у сервера `host` то, что лежит по адресу `path`. Ответ — тело без строк-пояснений.
pub fn get(host: &str, path: &str) -> Result<Vec<u8>, Trouble> {
    let deadline = os::clock_us() / 1000 + WHOLE;
    let socket = Net::secure().and_then(|net| net.tcp()).map_err(Trouble::Link)?;
    socket.connect_to(host, 443, STEP).map_err(Trouble::Link)?;
    // Accept-Encoding: identity — «не сжимай»: распаковывать нам нечем. Connection: close — ответил и закрыл соединение.
    let ask = format!(
        "GET {path} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: OS31\r\nAccept: application/json\r\nAccept-Encoding: identity\r\nConnection: close\r\n\r\n"
    );
    socket.send(ask.as_bytes(), STEP).map_err(Trouble::Link)?;
    let mut all = Vec::new();
    let mut piece = vec![0; 4096];
    loop {
        if let Some(body) = whole(&all)? {
            return Ok(body);
        }
        if all.len() > LIMIT || os::clock_us() / 1000 > deadline {
            return Err(Trouble::Strange);
        }
        match socket.receive(&mut piece, STEP) {
            // Сервер закрыл соединение: всё, что есть, — это и есть ответ, если длину он не называл.
            Ok(0) => return closed(&all),
            Ok(got) => all.extend_from_slice(&piece[..got]),
            Err(error) => return Err(Trouble::Link(error)),
        }
    }
}

/// Где кончаются строки-пояснения: место первого байта тела.
fn body_start(all: &[u8]) -> Option<usize> {
    all.windows(4).position(|four| four == b"\r\n\r\n").map(|at| at + 4)
}
/// Число из первой строки ответа: «HTTP/1.1 200 OK» → 200.
fn status(all: &[u8]) -> Result<u32, Trouble> {
    let line = all.split(|&byte| byte == b'\r').next().unwrap_or_default();
    let number = core::str::from_utf8(line).ok().and_then(|line| line.split(' ').nth(1)).and_then(|number| number.parse().ok());
    match number {
        Some(200) => Ok(200),
        Some(other) => Err(Trouble::Refused(other)),
        None => Err(Trouble::Strange),
    }
}
/// Значение строки-пояснения по её имени; большие и маленькие буквы в имени не различаются.
fn header<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.split("\r\n").filter_map(|line| line.split_once(':')).find(|(key, _)| key.trim().eq_ignore_ascii_case(name)).map(|(_, value)| value.trim())
}
/// Ответ уже пришёл целиком? Тогда вот его тело. `None` — ждать ещё.
fn whole(all: &[u8]) -> Result<Option<Vec<u8>>, Trouble> {
    let Some(start) = body_start(all) else { return Ok(None) };
    status(all)?;
    let head = core::str::from_utf8(&all[..start]).map_err(|_| Trouble::Strange)?;
    let body = &all[start..];
    if header(head, "transfer-encoding").is_some_and(|kind| kind.eq_ignore_ascii_case("chunked")) {
        return Ok(chunks(body));
    }
    match header(head, "content-length").map(str::parse::<usize>) {
        Some(Ok(size)) if size > LIMIT => Err(Trouble::Strange),
        Some(Ok(size)) => Ok((body.len() >= size).then(|| body[..size].to_vec())),
        Some(Err(_)) => Err(Trouble::Strange),
        None => Ok(None), // длина не названа: ответ кончится вместе с соединением
    }
}
/// Соединение закрыто. Длину сервер не называл — тело всё, что пришло; называл, а пришло меньше — ответ оборван.
fn closed(all: &[u8]) -> Result<Vec<u8>, Trouble> {
    let start = body_start(all).ok_or(Trouble::Link(Error::IO))?;
    status(all)?;
    let head = core::str::from_utf8(&all[..start]).map_err(|_| Trouble::Strange)?;
    if header(head, "transfer-encoding").is_some() || header(head, "content-length").is_some() {
        return Err(Trouble::Link(Error::IO));
    }
    Ok(all[start..].to_vec())
}
/// Собрать тело из кусков: строка с размером куска шестнадцатеричным числом, сам кусок, пустая строка — и так до куска
/// размером ноль. `None` — последний кусок ещё не пришёл.
fn chunks(mut rest: &[u8]) -> Option<Vec<u8>> {
    let mut body = Vec::new();
    loop {
        let end = rest.windows(2).position(|two| two == b"\r\n")?;
        // После размера через «;» могут стоять пояснения к куску — они нам не нужны.
        let digits = core::str::from_utf8(&rest[..end]).ok()?.split(';').next()?.trim();
        let size = usize::from_str_radix(digits, 16).ok()?;
        rest = &rest[end + 2..];
        if size == 0 {
            return Some(body);
        }
        if rest.len() < size + 2 {
            return None;
        }
        body.extend_from_slice(&rest[..size]);
        rest = &rest[size + 2..];
    }
}

/// Записать текст так, как его можно поставить в адрес: буквы, цифры и четыре знака остаются, всё остальное — «%» и два
/// шестнадцатеричных знака на байт. «Рим» → `%D0%A0%D0%B8%D0%BC`.
pub fn quoted(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}
