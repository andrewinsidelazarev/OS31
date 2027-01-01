//! Адреса страниц: разбор, сложение с адресом текущей страницы, запись обратно.
use alloc::{format, string::String, vec::Vec};

/// Адрес одной строкой и границы его частей:
///
/// ```text
/// https://user:pass@host:8080/path/file?query#hash
///      ^            ^   ^    ^         ^     ^
/// ```
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Url {
    pub scheme: String,
    pub user: String,
    pub password: String,
    pub host: String,
    pub port: Option<u16>,
    /// Схема незнакомая, но после неё стоит `//`, и дальше узел: `app://settings/wifi`.
    pub slashes: bool,
    /// С косой черты; у `data:`, `about:`, `javascript:` — всё, что после двоеточия.
    pub path: String,
    /// Без знака вопроса и без решётки. `None` — самого знака нет.
    pub query: Option<String>,
    pub hash: Option<String>,
}
fn usual_port(scheme: &str) -> Option<u16> {
    match scheme {
        "http" | "ws" => Some(80),
        "https" | "wss" => Some(443),
        "ftp" => Some(21),
        _ => None,
    }
}
fn special(scheme: &str) -> bool {
    matches!(scheme, "http" | "https" | "ws" | "wss" | "ftp" | "file")
}
/// Записать запрещённые в адресе знаки через проценты: пробел — `%20`, «я» — `%D1%8F`.
pub fn encode(text: &str, forbidden: impl Fn(u8) -> bool) -> String {
    let mut result = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte <= 0x20 || byte >= 0x7F || forbidden(byte) {
            result.push_str(&format!("%{byte:02X}"));
        } else {
            result.push(byte as char);
        }
    }
    result
}
/// Обратно: `%D1%8F` → «я». `plus` — плюс значит пробел, как в данных форм.
pub fn decode(text: &str, plus: bool) -> String {
    String::from_utf8(unescape(text, plus)).unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned())
}
pub fn decode_bytes(text: &str) -> Vec<u8> {
    unescape(text, false)
}
const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
/// Base64: каждые три байта — четыре буквы.
pub fn to_base64(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for part in bytes.chunks(3) {
        let bits = part.iter().enumerate().fold(0u32, |sum, (at, byte)| sum | (*byte as u32) << (16 - 8 * at));
        for at in 0..4 {
            text.push(if at <= part.len() { LETTERS[(bits >> (18 - 6 * at) & 63) as usize] as char } else { '=' });
        }
    }
    text
}
/// Обратно. `None` — это не Base64.
pub fn from_base64(text: &[u8]) -> Option<Vec<u8>> {
    let mut result = Vec::with_capacity(text.len() / 4 * 3);
    let (mut bits, mut count) = (0u32, 0);
    let text = text.iter().filter(|byte| !byte.is_ascii_whitespace());
    let mut ended = false;
    for byte in text {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => {
                ended = true;
                continue;
            }
            _ => return None,
        };
        if ended {
            return None;
        }
        bits = bits << 6 | value as u32;
        count += 6;
        if count >= 8 {
            count -= 8;
            result.push((bits >> count) as u8);
        }
    }
    if count == 6 { None } else { Some(result) }
}
fn unescape(text: &str, plus: bool) -> Vec<u8> {
    let (bytes, mut result) = (text.as_bytes(), Vec::with_capacity(text.len()));
    let digit = |at: usize| bytes.get(at).and_then(|byte| (*byte as char).to_digit(16));
    let mut at = 0;
    while at < bytes.len() {
        match (bytes[at], digit(at + 1), digit(at + 2)) {
            (b'%', Some(high), Some(low)) => {
                result.push((high * 16 + low) as u8);
                at += 2;
            }
            (b'+', ..) if plus => result.push(b' '),
            (byte, ..) => result.push(byte),
        }
        at += 1;
    }
    result
}
/// Значение для данных формы: пробел — плюс, буквы и цифры как есть.
pub fn encode_form(text: &str) -> String {
    encode(text, |byte| !(byte.is_ascii_alphanumeric() || b"*-._".contains(&byte))).replace("%20", "+")
}
fn scheme_end(text: &str) -> Option<usize> {
    let end = text.find(':')?;
    let name = &text.as_bytes()[..end];
    let good = name.first()?.is_ascii_alphabetic() && name.iter().all(|byte| byte.is_ascii_alphanumeric() || b"+-.".contains(byte));
    good.then_some(end)
}
/// Убрать `.` и `..` из пути.
fn tidy(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    let mut rest = path.strip_prefix('/').unwrap_or(path).split('/').peekable();
    while let Some(part) = rest.next() {
        let last = rest.peek().is_none();
        match part {
            "." | "%2e" | "%2E" => {
                if last {
                    parts.push("");
                }
            }
            ".." | "%2e%2e" | "%2E%2E" => {
                parts.pop();
                if last {
                    parts.push("");
                }
            }
            _ => parts.push(part),
        }
    }
    let mut result = String::with_capacity(path.len());
    for part in &parts {
        result.push('/');
        result.push_str(part);
    }
    if result.is_empty() {
        result.push('/');
    }
    result
}
fn encode_path(path: &str) -> String {
    encode(path, |byte| b"\"<>`{}^".contains(&byte))
}
fn encode_query(query: &str) -> String {
    encode(query, |byte| b"\"<>'".contains(&byte))
}
fn encode_hash(hash: &str) -> String {
    encode(hash, |byte| b"\"<>`".contains(&byte))
}
/// Адрес узла числами. Писать его разрешено по-разному: `127.0.0.1`, `127.1` и `0x7f.1` — одно и то же, поэтому приводим к первому виду,
/// иначе один узел показался бы странице двумя разными. Последняя часть занимает все байты, которых не назвали.
fn read_numbers(text: &str) -> Option<String> {
    let read = |part: &str| match part.strip_prefix("0x") {
        Some("") => Some(0),
        Some(rest) => u32::from_str_radix(rest, 16).ok(),
        None if part.len() > 1 && part.starts_with('0') => u32::from_str_radix(part, 8).ok(),
        None => part.parse().ok(),
    };
    let mut parts = Vec::new();
    for part in text.split('.') {
        parts.push(read(part).filter(|_| !part.starts_with('+'))?);
    }
    let last = parts.pop()?;
    if parts.len() > 3 || parts.iter().any(|part| *part > 255) || u64::from(last) >= 1 << (8 * (4 - parts.len())) {
        return None;
    }
    let all = parts.iter().enumerate().fold(last, |all, (at, part)| all | part << (8 * (3 - at)));
    let [a, b, c, d] = all.to_be_bytes();
    Some(format!("{a}.{b}.{c}.{d}"))
}
/// Имя узла: маленькими буквами, а нелатинское — в записи `xn--…`.
fn read_host(text: &str) -> Option<String> {
    if let Some(rest) = text.strip_prefix('[') {
        // Адрес IPv6 — в самом коротком виде: `[2001:DB8:0:0::1]` — это `[2001:db8::1]`.
        let parts = rest.strip_suffix(']')?.parse::<core::net::Ipv6Addr>().ok()?.segments();
        if parts[..5] == [0; 5] && parts[5] == 0xFFFF {
            return Some(format!("[::ffff:{:x}:{:x}]", parts[6], parts[7])); // стандартная запись была бы с точками, а в адресах страниц — нет
        }
        return Some(format!("[{}]", core::net::Ipv6Addr::from(parts)));
    }
    let text = decode(text, false).to_lowercase();
    if text.is_empty() || text.contains([' ', '#', '%', '/', '?', '@', '\\', '<', '>', '^', '|']) {
        return None;
    }
    if text.is_ascii() {
        // Последнее слово — число: значит, и всё остальное должно быть числами.
        let whole = text.strip_suffix('.').unwrap_or(&text);
        let last = whole.rsplit('.').next().unwrap_or("");
        let number = !last.is_empty() && last.bytes().all(|byte| byte.is_ascii_digit()) || last.strip_prefix("0x").is_some_and(|rest| rest.bytes().all(|byte| byte.is_ascii_hexdigit()));
        return if number { read_numbers(whole) } else { Some(text) };
    }
    let parts: Vec<String> = text.split(['.', '。']).map(|part| if part.is_ascii() { part.into() } else { format!("xn--{}", punycode(part)) }).collect();
    Some(parts.join("."))
}
/// Запись любых букв латиницей и цифрами (RFC 3492): так имена узлов хранит DNS.
fn punycode(text: &str) -> String {
    let points: Vec<u32> = text.chars().map(|letter| letter as u32).collect();
    let mut result: String = text.chars().filter(char::is_ascii).collect();
    let simple = result.len() as u32;
    if simple > 0 {
        result.push('-');
    }
    let (mut limit, mut delta, mut bias, mut done) = (128u32, 0u32, 72u32, simple);
    while (done as usize) < points.len() {
        let next = points.iter().copied().filter(|point| *point >= limit).min().unwrap_or(limit);
        delta += (next - limit) * (done + 1);
        limit = next;
        for point in &points {
            if *point < limit {
                delta += 1;
            }
            if *point == limit {
                let (mut rest, mut place) = (delta, 36);
                loop {
                    let edge = if place <= bias { 1 } else { (place - bias).min(26) };
                    let digit = if rest < edge { rest } else { edge + (rest - edge) % (36 - edge) };
                    result.push(char::from_digit(if digit < 26 { digit + 10 } else { digit - 26 }, 36).unwrap_or('0'));
                    if rest < edge {
                        break;
                    }
                    rest = (rest - edge) / (36 - edge);
                    place += 36;
                }
                // Подстройка под то, насколько далеко стоят буквы друг от друга.
                let mut size = if done == simple { delta / 700 } else { delta / 2 };
                size += size / (done + 1);
                let mut steps = 0;
                while size > 455 {
                    size /= 35;
                    steps += 36;
                }
                bias = steps + 36 * size / (size + 38);
                delta = 0;
                done += 1;
            }
        }
        delta += 1;
        limit += 1;
    }
    result
}
impl Url {
    /// Разобрать адрес. `base` — адрес страницы: от него отсчитываются неполные.
    pub fn parse(text: &str, base: Option<&Url>) -> Option<Url> {
        let text: String = text.trim_matches(|letter: char| letter <= ' ').chars().filter(|letter| !matches!(letter, '\t' | '\n' | '\r')).collect();
        let (text, hash) = match text.split_once('#') {
            Some((text, hash)) => (text.into(), Some(encode_hash(hash))),
            None => (text, None),
        };
        if let Some(end) = scheme_end(&text) {
            let scheme = text[..end].to_ascii_lowercase();
            let rest = &text[end + 1..];
            let same = base.is_some_and(|base| base.scheme == scheme);
            if !special(&scheme) {
                let (path, query) = match rest.split_once('?') {
                    Some((path, query)) if scheme != "data" && scheme != "javascript" => (path, Some(query.into())),
                    _ => (rest, None),
                };
                let mut url = Url { scheme, query, hash, ..Url::default() };
                if let Some(rest) = path.strip_prefix("//") {
                    let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
                    (url.slashes, url.host, url.path) = (true, host.into(), if path.is_empty() { String::new() } else { tidy(&encode_path(path)) });
                } else {
                    url.path = if path.starts_with('/') { tidy(&encode_path(path)) } else { path.into() };
                }
                return Some(url);
            }
            if scheme == "file" || !same || rest.starts_with(['/', '\\']) && rest[1..].starts_with(['/', '\\']) {
                return Url::with_host(&scheme, rest.trim_start_matches(['/', '\\']), hash);
            }
            return Url::relative(rest, base?, hash);
        }
        Url::relative(&text, base?, hash)
    }
    fn with_host(scheme: &str, rest: &str, hash: Option<String>) -> Option<Url> {
        let mut url = Url { scheme: scheme.into(), hash, ..Url::default() };
        let end = rest.find(['/', '\\', '?']).unwrap_or(rest.len());
        let (place, tail) = rest.split_at(end);
        if scheme == "file" {
            url.set_tail(rest);
            return Some(url);
        }
        let host = match place.rsplit_once('@') {
            Some((who, host)) => {
                let (user, password) = who.split_once(':').unwrap_or((who, ""));
                url.user = encode(user, |byte| b"/:;=@[]^|\"<>`{}?#".contains(&byte));
                url.password = encode(password, |byte| b"/:;=@[]^|\"<>`{}?#".contains(&byte));
                host
            }
            None => place,
        };
        let host = match host.rsplit_once(':') {
            Some((host, port)) if !port.contains(']') => {
                if !port.is_empty() {
                    url.port = Some(port.parse().ok()?).filter(|port| usual_port(scheme) != Some(*port));
                }
                host
            }
            _ => host,
        };
        url.host = read_host(host)?;
        url.set_tail(tail);
        Some(url)
    }
    fn set_tail(&mut self, tail: &str) {
        let (path, query) = match tail.split_once('?') {
            Some((path, query)) => (path, Some(encode_query(query))),
            None => (tail, None),
        };
        self.path = tidy(&encode_path(&path.replace('\\', "/")));
        self.query = query;
    }
    fn relative(text: &str, base: &Url, hash: Option<String>) -> Option<Url> {
        if !special(&base.scheme) && !base.slashes && !base.path.starts_with('/') {
            return text.is_empty().then(|| Url { hash, ..base.clone() });
        }
        if text.starts_with(['/', '\\']) && text[1..].starts_with(['/', '\\']) {
            if !special(&base.scheme) {
                return Url::parse(&format!("{}:{text}", base.scheme), None).map(|url| Url { hash, ..url });
            }
            return Url::with_host(&base.scheme, &text[2..], hash);
        }
        let mut url = Url { hash, ..base.clone() };
        if text.starts_with(['/', '\\']) {
            url.set_tail(text);
        } else if let Some(query) = text.strip_prefix('?') {
            url.query = Some(encode_query(query));
        } else if !text.is_empty() {
            let folder = &base.path[..base.path.rfind('/').map_or(0, |at| at + 1)];
            url.set_tail(&format!("{folder}{text}"));
        }
        Some(url)
    }
    /// Схема, узел и порт: по ним браузер решает, свои это данные или чужие.
    pub fn origin(&self) -> String {
        match self.scheme.as_str() {
            "http" | "https" | "ws" | "wss" | "ftp" => format!("{}://{}", self.scheme, self.host_port()),
            _ => "null".into(),
        }
    }
    pub fn host_port(&self) -> String {
        match self.port {
            Some(port) => format!("{}:{port}", self.host),
            None => self.host.clone(),
        }
    }
    pub fn text(&self) -> String {
        let mut text = self.without_hash();
        if let Some(hash) = &self.hash {
            text.push('#');
            text.push_str(hash);
        }
        text
    }
    pub fn without_hash(&self) -> String {
        let mut text = format!("{}:", self.scheme);
        if special(&self.scheme) || self.slashes {
            text.push_str("//");
            if !self.user.is_empty() || !self.password.is_empty() {
                text.push_str(&self.user);
                if !self.password.is_empty() {
                    text.push(':');
                    text.push_str(&self.password);
                }
                text.push('@');
            }
            text.push_str(&self.host_port());
        }
        text.push_str(&self.path);
        if let Some(query) = &self.query {
            text.push('?');
            text.push_str(query);
        }
        text
    }
    /// Поменять одну часть, как это делают `location.hash = …` и свойства объекта URL.
    pub fn set(&mut self, part: &str, value: &str) {
        match part {
            "protocol" => {
                let scheme = value.trim_end_matches(':').to_ascii_lowercase();
                if special(&scheme) == special(&self.scheme) && !scheme.is_empty() {
                    self.scheme = scheme;
                    self.port = self.port.filter(|port| usual_port(&self.scheme) != Some(*port));
                }
            }
            "username" => self.user = encode(value, |byte| b"/:;=@[]^|\"<>`{}?#".contains(&byte)),
            "password" => self.password = encode(value, |byte| b"/:;=@[]^|\"<>`{}?#".contains(&byte)),
            "host" | "hostname" if special(&self.scheme) => {
                let (host, port) = value.split_once(':').unwrap_or((value, ""));
                if let Some(host) = read_host(host) {
                    self.host = host;
                    if part == "host" && !port.is_empty() {
                        self.set("port", port);
                    }
                }
            }
            "port" => self.port = value.parse().ok().filter(|port| usual_port(&self.scheme) != Some(*port)),
            "pathname" if special(&self.scheme) => self.path = tidy(&encode(&value.replace('\\', "/"), |byte| b"\"<>`{}^?#".contains(&byte))),
            "search" => {
                let query = value.strip_prefix('?').unwrap_or(value);
                self.query = if query.is_empty() { None } else { Some(encode(query, |byte| b"\"<>'#".contains(&byte))) };
            }
            "hash" => {
                let hash = value.strip_prefix('#').unwrap_or(value);
                self.hash = if hash.is_empty() { None } else { Some(encode_hash(hash)) };
            }
            _ => {}
        }
    }
    pub fn get(&self, part: &str) -> String {
        let marked = |mark: char, text: &Option<String>| text.as_ref().filter(|text| !text.is_empty()).map_or(String::new(), |text| format!("{mark}{text}"));
        match part {
            "protocol" => format!("{}:", self.scheme),
            "username" => self.user.clone(),
            "password" => self.password.clone(),
            "host" => self.host_port(),
            "hostname" => self.host.clone(),
            "port" => self.port.map_or(String::new(), |port| format!("{port}")),
            "pathname" => self.path.clone(),
            "search" => marked('?', &self.query),
            "hash" => marked('#', &self.hash),
            "origin" => self.origin(),
            _ => self.text(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins_with_the_page_address() {
        let base = Url::parse("https://zxart.ee/eng/software/?a=1#top", None).unwrap();
        for (text, want) in [
            ("../music/", "https://zxart.ee/eng/music/"),
            ("/js/main.js", "https://zxart.ee/js/main.js"),
            ("//cdn.org/x y", "https://cdn.org/x%20y"),
            ("?b=2", "https://zxart.ee/eng/software/?b=2"),
            ("#end", "https://zxart.ee/eng/software/?a=1#end"),
            ("", "https://zxart.ee/eng/software/?a=1"),
            ("./a/./b/../c", "https://zxart.ee/eng/software/a/c"),
            ("HTTP://Example.COM:80", "http://example.com/"),
            ("http://пример.рф/я?ю", "http://xn--e1afmkfd.xn--p1ai/%D1%8F?%D1%8E"),
            ("data:text/html,<b>?x", "data:text/html,<b>?x"),
            ("http://0x7f.1/a", "http://127.0.0.1/a"),
            ("http://010.0.0.1.:80", "http://8.0.0.1/"),
            ("http://1.2.3", "http://1.2.0.3/"),
            ("http://a.1b/", "http://a.1b/"),
            ("http://[2001:DB8:0:0::1]:8080/", "http://[2001:db8::1]:8080/"),
            ("http://[::ffff:1.2.3.4]/", "http://[::ffff:102:304]/"),
            ("mailto:a@b.c", "mailto:a@b.c"),
            ("x:/a/../b", "x:/b"),
            ("app://settings/wifi?x#y", "app://settings/wifi?x#y"),
            ("/zximages/id=1;zoom=1/", "https://zxart.ee/zximages/id=1;zoom=1/"),
        ] {
            assert_eq!(Url::parse(text, Some(&base)).unwrap().text(), want, "{text}");
        }
        assert!(Url::parse("nothing", None).is_none());
        for bad in ["http://", "http://1.2.3.4.5/", "http://1.2.3.256/", "http://a.0x1/", "http://[1::2::3]/", "http://[::1/"] {
            assert!(Url::parse(bad, None).is_none(), "{bad}");
        }
        assert_eq!(decode("%D1%8F+%zz", true), "я %zz");
        assert_eq!(encode_form("a b&я"), "a+b%26%D1%8F");
    }
}
