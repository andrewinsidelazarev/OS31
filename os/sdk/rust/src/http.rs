//! Запросы по HTTP: «дай то, что лежит по такому-то адресу».
//!
//! Адрес — `https://radio.example:8443/live?x=1`: вид соединения, имя сервера, порт и путь на нём. По `http://` всё идёт открыто, через службу
//! `net`; по `https://` — через `tls`: зашифровано, а сервер проверен по сертификату. В описании модуля нужны `needs net 1.1`,
//! `needs tls 1.0` и `right net`.
//!
//! Разговор короткий. Соединяемся, пишем несколько строк — что нужно и у кого — и пустую строку в конце. Сервер отвечает строкой
//! «HTTP/1.1 200 OK», своими строками-пояснениями, пустой строкой и самим содержимым:
//! ```text
//! GET /live HTTP/1.1                        HTTP/1.1 200 OK
//! Host: radio.example                       Content-Type: audio/mpeg
//!                                           …
//! ```
//! Число в ответе: 200 — «вот, держи»; 301, 302 и похожие — «это теперь лежит вон там» (идём туда сами); 404 — «такого нет»; 503 — «не могу».
//! Содержимое читают кусками, [`Reply::read`]: у прямого эфира конца нет, и целиком его не дождаться.
use crate::{
    Error, Result,
    names::extension,
    net::{Address, Net, Socket, Transfer},
    playlist::decoded,
};
use alloc::{format, string::String, string::ToString, sync::Arc, vec, vec::Vec};
use core::time::Duration;

/// Строк-пояснений больше этого не бывает ни у одного честного сервера.
const HEAD_MOST: usize = 16384;
/// Столько раз подряд соглашаемся идти на другой адрес.
const MOVES: usize = 5;

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Url {
    pub secure: bool,
    pub host: String,
    pub port: u16,
    /// Путь на сервере вместе со всем, что после «?». Начинается с «/».
    pub path: String,
}
impl Url {
    /// `None` — это не адрес `http://` или `https://`.
    pub fn parse(text: &str) -> Option<Url> {
        let (scheme, rest) = text.trim().split_once("://")?;
        let secure = scheme.eq_ignore_ascii_case("https");
        if !secure && !scheme.eq_ignore_ascii_case("http") {
            return None;
        }
        let (place, path) = rest.split_at(rest.find(['/', '?', '#']).unwrap_or(rest.len()));
        let place = place.rsplit('@').next().unwrap_or(place); // «имя:пароль@» серверу не отправляем
        let (host, port) = match place.rsplit_once(':') {
            Some((host, port)) => (host, port.parse().ok()?),
            None => (place, if secure { 443 } else { 80 }),
        };
        if host.is_empty() || !host.bytes().all(|sign| sign.is_ascii_alphanumeric() || b"-._".contains(&sign)) {
            return None;
        }
        let path = path.split('#').next().unwrap_or("");
        Some(Url { secure, host: host.to_ascii_lowercase(), port, path: quoted(&if path.starts_with('/') { path.into() } else { format!("/{path}") }) })
    }
    /// Адрес, который сервер назвал относительно этого: полный, от корня сервера или рядом.
    pub fn join(&self, to: &str) -> Option<Url> {
        let to = to.trim();
        if to.contains("://") {
            return Url::parse(to);
        }
        if let Some(rest) = to.strip_prefix("//") {
            return Url::parse(&format!("{}://{rest}", if self.secure { "https" } else { "http" }));
        }
        let folder = self.path.split('?').next().unwrap_or("/").rsplit_once('/').map_or("", |(folder, _)| folder);
        let path = if to.starts_with('/') { to.into() } else { format!("{folder}/{to}") };
        Some(Url { path: quoted(&path), ..self.clone() })
    }
    /// Как сервер зовут в строке `Host`: обычный порт не пишут.
    fn name(&self) -> String {
        if self.port == if self.secure { 443 } else { 80 } { self.host.clone() } else { format!("{}:{}", self.host, self.port) }
    }
}
/// Пробелы, русские буквы и знаки управления в адресе записывают как «%» и два шестнадцатеричных знака на байт. Остальное не трогаем: где
/// нужно, это уже сделал тот, кто адрес писал.
fn quoted(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for byte in path.bytes() {
        if byte.is_ascii_graphic() { out.push(byte as char) } else { out.push_str(&format!("%{byte:02X}")) }
    }
    out
}

/// Сколько ещё байтов содержимого впереди.
enum Left {
    /// Длина названа.
    Count(u64),
    /// Содержимое идёт кусками, и перед каждым — его размер шестнадцатеричным числом (`Transfer-Encoding: chunked`). Число — сколько
    /// осталось от нынешнего куска; `first` — куска ещё не было.
    Chunks {
        left: u64,
        first: bool,
    },
    /// До конца соединения.
    Endless,
    Nothing,
}

/// Ответ сервера: строки-пояснения уже прочитаны, содержимое — впереди.
pub struct Reply {
    /// С какого адреса ответ пришёл на самом деле.
    pub url: Url,
    pub status: u32,
    head: Vec<(String, Vec<u8>)>,
    socket: Arc<Socket>,
    /// Прочитано из соединения, но ещё не отдано.
    ready: Vec<u8>,
    at: usize,
    left: Left,
    tale: Tale,
}

/// Рассказ о скачивании для виджета передачи. О том, что кончилось за полсекунды, не рассказываем вовсе.
struct Tale {
    begun: u64,
    /// Эфир это — тот, кто читает, сказал сам.
    air: Option<bool>,
    done: u64,
    told: Option<Transfer>,
    /// О себе расскажет сам тот, кто качает.
    quiet: bool,
}
impl Drop for Tale {
    fn drop(&mut self) {
        // Программа бросила читать сама: это не обрыв.
        if let Some(told) = self.told.take() {
            told.forget();
        }
    }
}

/// Спросить у сервера `url`. `more` — свои строки запроса: `("Accept", "audio/*")`. `time` — сколько ждать соединения и каждого куска.
///
/// `hold` получает соединение, как только оно появилось: закрыв его ([`Socket::close`]), другой поток прервёт ожидание.
pub fn get(url: &Url, more: &[(&str, &str)], time: Duration, hold: impl Fn(&Arc<Socket>)) -> Result<Reply> {
    // Перевод строки внутри слова начал бы новую строку запроса, а то и второй запрос.
    if more.iter().any(|(name, value)| [name, value].iter().any(|text| text.contains(['\r', '\n', '\0']))) {
        return Err(Error::BAD_VALUE);
    }
    let mut url = url.clone();
    for _ in 0..=MOVES {
        let reply = ask(&url, more, time, &hold)?;
        let there = matches!(reply.status, 301 | 302 | 303 | 307 | 308).then(|| reply.header("location")).flatten();
        match there {
            Some(place) => url = url.join(&place).ok_or(Error::NOT_FOUND)?,
            None => return Ok(reply),
        }
    }
    Err(Error::NOT_FOUND) // серверы шлют друг к другу по кругу
}
fn ask(url: &Url, more: &[(&str, &str)], time: Duration, hold: &impl Fn(&Arc<Socket>)) -> Result<Reply> {
    let net = if url.secure { Net::secure() } else { Net::open() }?;
    let socket = Arc::new(net.tcp()?);
    hold(&socket);
    socket.connect_to(&url.host, url.port, time)?;
    // Accept-Encoding: identity — «не сжимай»: распаковывать нечем. Connection: close — ответил и закрыл соединение.
    let mut text = format!("GET {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: OS31\r\nAccept-Encoding: identity\r\nConnection: close\r\n", url.path, url.name());
    more.iter().for_each(|(name, value)| text.push_str(&format!("{name}: {value}\r\n")));
    socket.send((text + "\r\n").as_bytes(), time)?;
    let mut all = Vec::new();
    let end = loop {
        // Пустая строка — конец пояснений. Старые серверы радио кончают строки одним «\n».
        let end = |mark: &[u8]| all.windows(mark.len()).position(|part| part == mark).map(|at| at + mark.len());
        if let Some(end) = end(b"\r\n\r\n").or_else(|| end(b"\n\n")) {
            break end;
        }
        if all.len() > HEAD_MOST {
            return Err(Error::IO); // это не похоже на ответ HTTP
        }
        let from = all.len();
        all.resize(from + 2048, 0);
        let got = socket.receive(&mut all[from..], time)?;
        all.truncate(from + got);
        if got == 0 {
            return Err(Error::IO);
        }
    };
    let ready = all.split_off(end);
    let mut lines = all.split(|byte| *byte == b'\n').map(|line| line.trim_ascii());
    // «HTTP/1.1 200 OK»; серверы Shoutcast пишут «ICY 200 OK».
    let first = String::from_utf8_lossy(lines.next().unwrap_or_default()).to_string();
    let status = first.split_ascii_whitespace().nth(1).and_then(|number| number.parse().ok()).ok_or(Error::IO)?;
    let head: Vec<(String, Vec<u8>)> = lines
        .filter_map(|line| {
            let colon = line.iter().position(|byte| *byte == b':')?;
            Some((String::from_utf8_lossy(&line[..colon]).trim().to_ascii_lowercase(), line[colon + 1..].trim_ascii().to_vec()))
        })
        .collect();
    let mut reply = Reply {
        url: url.clone(),
        status,
        head,
        socket,
        ready,
        at: 0,
        left: Left::Endless,
        tale: Tale { begun: crate::clock_us(), air: None, done: 0, told: None, quiet: false },
    };
    reply.left = if status == 204 || status == 304 {
        Left::Nothing
    } else if reply.header("transfer-encoding").is_some_and(|kind| kind.eq_ignore_ascii_case("chunked")) {
        Left::Chunks { left: 0, first: true }
    } else {
        reply.header("content-length").and_then(|size| size.parse().ok()).map_or(Left::Endless, Left::Count)
    };
    Ok(reply)
}

impl Reply {
    /// Строка-пояснение по её имени — маленькими буквами. Байты — как прислал сервер: названия станций бывают не в UTF-8.
    pub fn raw(&self, name: &str) -> Option<&[u8]> {
        self.head.iter().find(|(key, _)| key == name).map(|(_, value)| value.as_slice())
    }
    pub fn header(&self, name: &str) -> Option<String> {
        self.raw(name).map(|value| String::from_utf8_lossy(value).into())
    }
    /// Эфир это или файл, лучше всех знает тот, кто читает: пусть и виджет передачи говорит так же. Не сказали — судим по ответу сервера.
    pub fn airs(&mut self, air: bool) {
        self.tale.air = Some(air);
        if let Some(told) = self.tale.told.as_mut().filter(|_| air) {
            told.stream();
        }
    }
    /// Не рассказывать об этом ответе виджету передачи: у дела свой рассказ, один на несколько соединений.
    pub fn quiet(&mut self) {
        self.tale.quiet = true;
    }
    /// Кто нам отвечает.
    pub fn peer(&self) -> Address {
        self.socket.peer().unwrap_or_default()
    }
    /// Это сервер радио: только они пишут строки `icy-name`, `icy-br` и другие такие же.
    pub fn on_air(&self) -> bool {
        self.head.iter().any(|(key, _)| key.starts_with("icy-"))
    }
    /// Сколько байтов в содержимом, если сервер это сказал.
    pub fn length(&self) -> Option<u64> {
        self.header("content-length").and_then(|size| size.parse().ok()).filter(|_| !matches!(self.left, Left::Chunks { .. }))
    }
    /// Как зовут файл, который прислал сервер. Обычно имя стоит в конце адреса, а если адрес — это «/get?id=5», сервер называет его отдельной
    /// строкой: `Content-Disposition: attachment; filename="Song.pt3"`. Русские имена пишут там иначе: `filename*=UTF-8''%D0%9F…`. Здесь только
    /// само имя: папок в нём нет, что бы сервер ни прислал. Пусто — имени нет.
    pub fn file_name(&self) -> String {
        let line = self.header("content-disposition").unwrap_or_default();
        let whole = || parameter(&line, "filename*").and_then(|value| value.splitn(3, '\'').nth(2).map(decoded));
        let said = whole().or_else(|| parameter(&line, "filename")).filter(|name| !extension(name).is_empty());
        let name = said.unwrap_or_else(|| decoded(self.url.path.split('?').next().unwrap_or("")));
        name.rsplit(['/', '\\']).next().unwrap_or("").chars().filter(|sign| !sign.is_control()).collect()
    }
    /// Байты прямо из соединения.
    fn take(&mut self, to: &mut [u8], time: Duration) -> Result<usize> {
        if self.at == self.ready.len() {
            return self.socket.receive(to, time);
        }
        let size = to.len().min(self.ready.len() - self.at);
        to[..size].copy_from_slice(&self.ready[self.at..self.at + size]);
        self.at += size;
        Ok(size)
    }
    /// Строка между кусками.
    fn line(&mut self, time: Duration) -> Result<Vec<u8>> {
        let mut line = Vec::new();
        loop {
            if self.at == self.ready.len() {
                // По одному байту из сети не читаем: берём сколько пришло, остаток полежит у нас.
                let mut piece = vec![0; 2048];
                let got = self.socket.receive(&mut piece, time)?;
                if got == 0 || line.len() > 256 {
                    return Err(Error::IO);
                }
                piece.truncate(got);
                (self.ready, self.at) = (piece, 0);
            }
            let byte = self.ready[self.at];
            self.at += 1;
            if byte == b'\n' {
                return Ok(line.trim_ascii().to_vec());
            }
            line.push(byte);
        }
    }
    /// Содержимое по порядку: сколько пришло, но не больше `to`. Ноль — кончилось. Соединение оборвалось раньше названной длины — `IO`.
    pub fn read(&mut self, to: &mut [u8], time: Duration) -> Result<usize> {
        let got = self.next(to, time);
        match got {
            Ok(0) if !to.is_empty() => self.tale.told.take().into_iter().for_each(|told| told.end(true)),
            Ok(size) => self.tell(size),
            Err(Error::TIMEOUT) => {}
            Err(_) => self.tale.told.take().into_iter().for_each(|told| told.end(false)),
        }
        got
    }
    fn tell(&mut self, size: usize) {
        if self.tale.quiet {
            return;
        }
        if self.tale.told.is_none() {
            if crate::clock_us() - self.tale.begun >= 500_000
                && let Ok(net) = Net::open()
            {
                let path = self.url.path.split('?').next().unwrap_or("");
                let name = path.rsplit('/').next().unwrap_or("");
                let total = if let Left::Count(left) = self.left { self.tale.done + size as u64 + left as u64 } else { 0 };
                let mut told = Transfer::new(&net, true, self.socket.peer().unwrap_or_default(), name, total);
                told.host(&self.url.host);
                told.already(self.tale.done);
                // Звук, у которого нет размера, — это радио: конца у него не будет.
                let kind = self.header("content-type").unwrap_or_default();
                if self.tale.air.unwrap_or(total == 0 && (self.on_air() || kind.starts_with("audio/") || kind == "application/ogg")) {
                    told.stream();
                }
                self.tale.told = Some(told);
            } else {
                self.tale.done += size as u64;
            }
        }
        if let Some(told) = &mut self.tale.told {
            told.moved(size as u64);
        }
    }
    fn next(&mut self, to: &mut [u8], time: Duration) -> Result<usize> {
        if let Left::Chunks { left: 0, first } = self.left {
            if !first {
                self.line(time)?; // пустая строка после куска
            }
            let line = self.line(time)?;
            // После размера через «;» могут стоять пояснения к куску — они не нужны.
            let digits = line.split(|byte| *byte == b';').next().unwrap_or_default().trim_ascii();
            let size = core::str::from_utf8(digits).ok().and_then(|digits| u64::from_str_radix(digits, 16).ok()).ok_or(Error::IO)?;
            self.left = if size == 0 { Left::Nothing } else { Left::Chunks { left: size, first: false } };
        }
        let most = match self.left {
            Left::Count(left) | Left::Chunks { left, .. } => left.min(to.len() as u64) as usize,
            Left::Endless => to.len(),
            Left::Nothing => 0,
        };
        if most == 0 {
            return Ok(0);
        }
        let got = self.take(&mut to[..most], time)?;
        match &mut self.left {
            Left::Count(_) | Left::Chunks { .. } if got == 0 => return Err(Error::IO),
            Left::Count(left) | Left::Chunks { left, .. } => *left -= got as u64,
            _ => {}
        }
        Ok(got)
    }
    /// Всё содержимое, если оно не больше `limit`.
    pub fn whole(&mut self, limit: usize, time: Duration) -> Result<Vec<u8>> {
        let mut all = Vec::new();
        loop {
            let from = all.len();
            if from > limit {
                return Err(Error::TOO_BIG);
            }
            all.resize(from + 4096, 0);
            let got = self.read(&mut all[from..], time)?;
            all.truncate(from + got);
            if got == 0 {
                return Ok(all);
            }
        }
    }
}
/// Значение `key` из строки «attachment; filename="My Song.mp3"; size=5». Имя в кавычках может содержать и точку с запятой.
fn parameter(line: &str, key: &str) -> Option<String> {
    let mut rest = line.split_once(';')?.1;
    loop {
        let (name, value) = rest.split_once('=')?;
        let value = value.trim_start();
        let (value, after) = match value.strip_prefix('"') {
            Some(quoted) => quoted.split_once('"').unwrap_or((quoted, "")),
            None => value.split_at(value.find(';').unwrap_or(value.len())),
        };
        if name.trim_matches([' ', ';']).eq_ignore_ascii_case(key) {
            return Some(value.trim().into());
        }
        rest = after;
    }
}
