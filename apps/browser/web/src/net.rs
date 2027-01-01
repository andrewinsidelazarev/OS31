//! Запросы страницы к сети. Сам браузер в сеть не ходит: он составляет запросы, а программа приносит ответы.
use crate::{shared::Shared, url::Url};
use alloc::{boxed::Box, format, string::String, vec::Vec};

/// Кто ждёт ответа.
pub enum Purpose {
    /// Сама страница: ответа ждёт вкладка.
    Page,
    Script(crate::dom::Id),
    /// Модуль: номер файла в `modules::Modules`.
    Module(u32),
    Sheet(crate::dom::Id),
    /// Таблица из `@import`: чья она и которая по счёту.
    Import(crate::dom::Id, usize),
    /// Картинка с этим номером.
    Picture(u32),
    /// Запрос программы; её функция ждёт ответа.
    Program(js::value::Value),
    /// Вопрос чужому сайту, можно ли прислать ему этот запрос.
    Ask(Box<Request>),
}
/// Что за файл просят. По этому программа решает, хранить ли ответ на диске и в какой папке.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Kind {
    /// Сама страница и ответы программам: такое каждый раз берут у сайта.
    #[default]
    Other,
    Style,
    Script,
    Picture,
}
impl Purpose {
    pub fn kind(&self) -> Kind {
        match self {
            Purpose::Sheet(_) | Purpose::Import(..) => Kind::Style,
            Purpose::Script(_) | Purpose::Module(_) => Kind::Script,
            Purpose::Picture(_) => Kind::Picture,
            Purpose::Page | Purpose::Program(_) | Purpose::Ask(_) => Kind::Other,
        }
    }
}
pub struct Request {
    pub id: u32,
    pub url: Url,
    pub method: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub purpose: Purpose,
    /// Отдавать ли сайту его печенье.
    pub cookies: bool,
    /// Сайт страницы, если запрос послала программа: чужой сайт должен явно разрешить чтение ответа.
    pub origin: Option<String>,
    pub hops: u8,
    /// Повторы запроса картинки при временной нехватке памяти.
    pub picture_retries: u8,
}
#[derive(Default)]
pub struct Answer {
    /// 0 — ответа нет: сеть недоступна, адрес не найден, соединение оборвалось.
    pub status: u16,
    pub reason: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// Под каким номером программа хранит содержимое на диске: см. `System::kept`. 0 — не хранит.
    pub kept: u64,
    /// Память понадобилась, и `body` пришлось отпустить: столько байтов ждут на диске.
    pub away: usize,
    /// Временная нехватка памяти при приёме, в отличие от превышения предела размера файла.
    pub no_memory: bool,
}
impl Answer {
    pub fn private(&self) -> bool {
        self.headers.iter().any(|(name, values)| {
            name.eq_ignore_ascii_case("cache-control") && values.split(',').any(|v| {
                let key = v.split('=').next().unwrap_or("").trim();
                key.eq_ignore_ascii_case("no-store") || key.eq_ignore_ascii_case("private")
            }) || name.eq_ignore_ascii_case("vary") && values.split(',').any(|v| {
                let key = v.trim();
                key == "*" || key.eq_ignore_ascii_case("cookie") || key.eq_ignore_ascii_case("authorization")
            })
        })
    }
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|header| header.0.eq_ignore_ascii_case(name)).map(|header| header.1.as_str())
    }
}
/// Что делать с ответом.
pub enum Next {
    /// Отдать тому, кто ждал.
    Give,
    /// Адрес другой: запрос поправлен, послать ещё раз.
    Again,
    Fail,
}
impl Request {
    pub fn new(url: Url, purpose: Purpose) -> Request {
        Request { id: 0, url, method: "GET".into(), headers: Vec::new(), body: Vec::new(), purpose, cookies: true, origin: None, hops: 0, picture_retries: 0 }
    }
    /// Функция программы, которая ждёт ответа.
    pub fn program(&self) -> Option<js::value::Value> {
        match &self.purpose {
            Purpose::Program(run) => Some(*run),
            Purpose::Ask(inner) => inner.program(),
            _ => None,
        }
    }
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|header| header.0.eq_ignore_ascii_case(name)).map(|header| header.1.as_str())
    }
    pub fn set(&mut self, name: &str, value: &str) {
        self.headers.retain(|header| !header.0.eq_ignore_ascii_case(name));
        self.headers.push((name.into(), value.into()));
    }
    /// Другой сайт спросил бы разрешения, а не просто картинку или форму?
    pub fn needs_asking(&self) -> bool {
        let simple_type = |value: &str| ["application/x-www-form-urlencoded", "multipart/form-data", "text/plain"].iter().any(|kind| value.to_ascii_lowercase().starts_with(kind));
        !matches!(self.method.as_str(), "GET" | "HEAD" | "POST")
            || self.headers.iter().any(|(name, value)| match name.to_ascii_lowercase().as_str() {
                "accept" | "accept-language" | "content-language" => false,
                "content-type" => !simple_type(value),
                _ => true,
            })
    }
}
impl Shared {
    /// Дописать то, что браузер посылает с каждым запросом. `page` — адрес страницы.
    pub fn prepare(&self, request: &mut Request, page: Option<&Url>, now: f64) {
        request.headers.retain(|header| !["cookie", "host", "user-agent", "referer", "origin", "accept-language"].contains(&header.0.to_ascii_lowercase().as_str()));
        if request.header("accept").is_none() {
            let accept = match request.purpose {
                Purpose::Picture(_) => "image/webp,image/svg+xml,image/png,image/jpeg,image/gif,*/*;q=0.5",
                Purpose::Sheet(_) | Purpose::Import(..) => "text/css,*/*;q=0.1",
                _ => "*/*",
            };
            request.headers.push(("Accept".into(), accept.into()));
        }
        request.headers.push(("Accept-Language".into(), self.languages(&request.url)));
        request.headers.push(("User-Agent".into(), self.agent.clone()));
        if let Some(page) = page {
            let same = page.origin() == request.url.origin();
            // Чужому сайту говорим только, с какого сайта пришли, а не с какой страницы.
            let from = if same { page.without_hash() } else { format!("{}/", page.origin()) };
            if page.scheme != "https" || request.url.scheme == "https" {
                request.headers.push(("Referer".into(), from));
            }
        }
        if let Some(origin) = &request.origin
            && (request.url.origin() != *origin || !matches!(request.method.as_str(), "GET" | "HEAD"))
        {
            request.headers.push(("Origin".into(), origin.clone()));
        }
        if request.cookies {
            let cookies = self.cookies_for(&request.url, false, now);
            if !cookies.is_empty() {
                request.headers.push(("Cookie".into(), cookies));
            }
        }
    }
    /// Разобрать ответ: запомнить печенье, пойти по новому адресу, проверить разрешение чужого сайта.
    pub fn check(&mut self, request: &mut Request, answer: &Answer, now: f64) -> Next {
        if request.cookies {
            for (_, value) in answer.headers.iter().filter(|header| header.0.eq_ignore_ascii_case("set-cookie")) {
                self.take_cookie(&request.url, value, false, now, &js::std::date::parse_http);
            }
        }
        if matches!(answer.status, 301 | 302 | 303 | 307 | 308)
            && let Some(to) = answer.header("location")
        {
            request.hops += 1;
            let Some(mut url) = Url::parse(to, Some(&request.url)) else { return Next::Fail };
            if request.hops > 12 || !matches!(url.scheme.as_str(), "http" | "https") {
                return Next::Fail;
            }
            if url.hash.is_none() {
                url.hash = request.url.hash.clone();
            }
            request.url = url;
            if answer.status == 303 && request.method != "HEAD" || matches!(answer.status, 301 | 302) && request.method == "POST" {
                request.method = "GET".into();
                request.body.clear();
                request.headers.retain(|header| !header.0.eq_ignore_ascii_case("content-type"));
            }
            return Next::Again;
        }
        if let Some(origin) = &request.origin
            && request.url.origin() != *origin
        {
            let allowed = answer.header("access-control-allow-origin").map(str::trim);
            if !(allowed == Some("*") && !request.cookies || allowed == Some(origin) && (!request.cookies || answer.header("access-control-allow-credentials").is_some_and(|value| value.trim() == "true"))) {
                return Next::Fail;
            }
        }
        Next::Give
    }
    pub fn language_for(&self, url: &Url) -> &str {
        match &self.site_language {
            Some((site, code)) if *site == url.origin() => code,
            _ => &self.language,
        }
    }
    fn languages(&self, url: &Url) -> String {
        let lang = self.language_for(url);
        match lang.split_once('-') {
            Some(("en", _)) => format!("{lang},en;q=0.9"),
            Some((short, _)) => format!("{lang},{short};q=0.9,en;q=0.7"),
            None if lang == "en" => "en".into(),
            None => format!("{lang},en;q=0.7"),
        }
    }
}
