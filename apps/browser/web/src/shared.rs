//! То, что у всех страниц браузера общее: печенье (cookies) и записки сайтов (`localStorage`).
use crate::url::Url;
use alloc::{collections::BTreeMap, string::String, vec::Vec};

pub struct Cookie {
    pub name: String,
    pub value: String,
    pub host: String,
    /// Подходит и соседям: `.site.com` видно на `a.site.com`.
    pub wide: bool,
    pub path: String,
    pub secure: bool,
    /// Программам страницы не показывается.
    pub hidden: bool,
    /// Когда устареет, в миллисекундах с 1970 года; 0 — вместе с браузером.
    pub until: f64,
}
/// Записки одного сайта в порядке появления.
#[derive(Default)]
pub struct Store {
    items: Vec<(String, String)>,
}
/// Больше этого один сайт хранить не может.
const STORE_LIMIT: usize = 512 << 10;
impl Store {
    pub fn get(&self, name: &str) -> Option<&str> {
        self.items.iter().find(|item| item.0 == name).map(|item| item.1.as_str())
    }
    pub fn set(&mut self, name: &str, value: &str) -> bool {
        let total: usize = self.items.iter().filter(|item| item.0 != name).map(|item| item.0.len() + item.1.len()).sum();
        if total + name.len() + value.len() > STORE_LIMIT {
            return false;
        }
        match self.items.iter_mut().find(|item| item.0 == name) {
            Some(item) => item.1 = value.into(),
            None => self.items.push((name.into(), value.into())),
        }
        true
    }
    pub fn remove(&mut self, name: &str) -> bool {
        let before = self.items.len();
        self.items.retain(|item| item.0 != name);
        self.items.len() != before
    }
    pub fn names(&self) -> Vec<String> {
        self.items.iter().map(|item| item.0.clone()).collect()
    }
    pub fn clear(&mut self) {
        self.items.clear();
    }
}
#[derive(Default)]
pub struct Shared {
    /// Как браузер называет себя сайтам.
    pub agent: String,
    /// Язык пользователя: `it-IT`.
    pub language: String,
    /// Явный выбор языка для одного сайта до выхода из браузера. Остальные получают язык ОС.
    pub site_language: Option<(String, String)>,
    pub fonts: crate::font::Fonts,
    /// Скопированный текст.
    pub clip: String,
    pub cookies: Vec<Cookie>,
    pub local: BTreeMap<String, Store>,
    pub session: BTreeMap<String, Store>,
}
fn host_fits(cookie: &Cookie, host: &str) -> bool {
    host == cookie.host || cookie.wide && host.strip_suffix(cookie.host.as_str()).is_some_and(|rest| rest.ends_with('.'))
}
impl Shared {
    /// Печенье для этого адреса одной строкой: `a=1; b=2`.
    pub fn cookies_for(&self, url: &Url, script: bool, now: f64) -> String {
        let mut text = String::new();
        for cookie in &self.cookies {
            let path = url.path.starts_with(&cookie.path) && (cookie.path.ends_with('/') || matches!(url.path.as_bytes().get(cookie.path.len()), None | Some(b'/')));
            if !host_fits(cookie, &url.host) || !path || cookie.secure && url.scheme != "https" || cookie.hidden && script || cookie.until != 0.0 && cookie.until < now {
                continue;
            }
            if !text.is_empty() {
                text.push_str("; ");
            }
            if !cookie.name.is_empty() {
                text.push_str(&cookie.name);
                text.push('=');
            }
            text.push_str(&cookie.value);
        }
        text
    }
    /// Принять печенье: строка из заголовка `Set-Cookie` или из `document.cookie = …`. `date` переводит дату в миллисекунды.
    pub fn take_cookie(&mut self, url: &Url, text: &str, script: bool, now: f64, date: &dyn Fn(&str) -> Option<f64>) {
        let mut parts = text.split(';');
        let first = parts.next().unwrap_or("").trim();
        let (name, value) = first.split_once('=').unwrap_or(("", first));
        let folder = url.path.rfind('/').filter(|at| *at > 0).map_or("/", |at| &url.path[..at]);
        let mut cookie = Cookie { name: name.trim().into(), value: value.trim().into(), host: url.host.clone(), wide: false, path: folder.into(), secure: false, hidden: false, until: 0.0 };
        let mut by_age = false;
        for part in parts {
            let (key, value) = part.split_once('=').unwrap_or((part, ""));
            let value = value.trim();
            match key.trim().to_ascii_lowercase().as_str() {
                "domain" if !value.is_empty() => {
                    let host = value.trim_start_matches('.').to_ascii_lowercase();
                    // Сайт может назвать только себя или свой верхний адрес, причём не одно слово вроде `com`.
                    let own = url.host == host || url.host.strip_suffix(host.as_str()).is_some_and(|rest| rest.ends_with('.'));
                    if !own || !host.contains('.') && host != url.host {
                        return;
                    }
                    (cookie.host, cookie.wide) = (host, true);
                }
                "path" if value.starts_with('/') => cookie.path = value.into(),
                "secure" => cookie.secure = true,
                "httponly" => cookie.hidden = true,
                "max-age" => {
                    if let Ok(seconds) = value.parse::<f64>() {
                        by_age = true;
                        cookie.until = if seconds <= 0.0 { 1.0 } else { now + seconds * 1000.0 };
                    }
                }
                "expires" if !by_age => {
                    if let Some(time) = date(value) {
                        cookie.until = time.max(1.0);
                    }
                }
                _ => {}
            }
        }
        if cookie.hidden && script {
            return;
        }
        self.cookies.retain(|old| !(old.name == cookie.name && old.host == cookie.host && old.path == cookie.path));
        if cookie.until == 0.0 || cookie.until > now {
            if self.cookies.len() >= 400 {
                self.cookies.remove(0);
            }
            self.cookies.push(cookie);
        }
    }
}
