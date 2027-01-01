//! Паспорт программы: что она рассказывает о себе человеку — имена, теги для поиска, жанр, автор, лицензия, адреса. Автор пишет его в `module.txt`
//! рядом с остальным описанием, а читает его служба `programs` (`PROGRAMS_PASSPORT`). В описании модуля нужно `needs programs 1.4` и `right programs`.
//!
//! ИМЕНА. `title` — главное, на языке автора. Если оно не из одних латинских букв, рядом обязательно стоит `title.en`: иначе в английской ОС
//! программу не прочесть и не найти. Имена на других языках — `title.it` и так далее.
use crate::{
    Call, Error, Result, Service,
    abi::*,
    http::Url,
    icons::{self, Icon},
};
use alloc::{string::String, vec, vec::Vec};

/// Темы в том порядке, в каком их группы стоят в «Пуске». Имена придумала служба `programs`, последняя — для тех, у кого темы нет.
pub const THEMES: [(&str, Icon); 8] = [
    ("games", &icons::GAME),
    ("media", &icons::MUSIC),
    ("pictures", &icons::PICTURE),
    ("internet", &icons::GLOBE),
    ("documents", &icons::TEXT),
    ("tools", &icons::TUNE),
    ("demo", &icons::MOVIE),
    (OTHER, &icons::PLAY),
];
pub const OTHER: &str = "other";
/// Значок темы. Незнакомая группа — своя, её придумал человек.
pub fn theme_icon(theme: &str) -> Icon {
    THEMES.iter().find(|(known, _)| *known == theme).map_or(&icons::APPS, |(_, icon)| *icon)
}

/// Значок программы. Корпус говорит, где она работает: окно — здесь, в OS31, корпус с клавишами — на самой Evo; знак внутри — её категория.
/// Незнакомая категория — как «Остальное».
pub fn app_icon(theme: &str, evo: bool) -> Icon {
    let (own, other): (Icon, Icon) = match theme {
        "games" => (&icons::APP_GAMES, &icons::EVO_GAMES),
        "media" => (&icons::APP_MEDIA, &icons::EVO_MEDIA),
        "pictures" => (&icons::APP_PICTURES, &icons::EVO_PICTURES),
        "internet" => (&icons::APP_INTERNET, &icons::EVO_INTERNET),
        "documents" => (&icons::APP_DOCUMENTS, &icons::EVO_DOCUMENTS),
        "tools" => (&icons::APP_TOOLS, &icons::EVO_TOOLS),
        "demo" => (&icons::APP_DEMO, &icons::EVO_DEMO),
        _ => (&icons::APP_OTHER, &icons::EVO_OTHER),
    };
    if evo { other } else { own }
}

#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct Passport {
    lines: Vec<(String, String)>,
}
impl Passport {
    /// Спросить службу `programs`. `path` — путь приложения, `/evo/GAMES/Hello.app`.
    pub fn of(programs: &Service, path: &str) -> Result<Passport> {
        let mut text = vec![0; PROGRAMS_PASSPORT_SIZE as usize];
        let answer = programs.call(Call::new(PROGRAMS_PASSPORT).send(path.as_bytes()).receive(&mut text))?;
        text.truncate(answer.size);
        String::from_utf8(text).map(|text| Passport::parse(&text)).map_err(|_| Error::IO)
    }
    pub fn parse(text: &str) -> Passport {
        let lines = text.lines().filter_map(|line| line.split_once(' ')).map(|(key, value)| (key, value.trim())).filter(|(_, value)| !value.is_empty());
        Passport { lines: lines.map(|(key, value)| (key.into(), value.into())).collect() }
    }
    /// Что написано под этим ключом; пусто — ничего.
    pub fn get(&self, key: &str) -> &str {
        self.lines.iter().find(|(known, _)| known == key).map_or("", |(_, value)| value)
    }
    /// Имя для человека, который читает на языке `mark` («ru»). Нет в паспорте ни одного имени — пусто.
    pub fn title(&self, mark: &str) -> &str {
        let own = self.lines.iter().find(|(key, _)| key.strip_prefix("title.") == Some(mark)).map_or("", |(_, value)| value);
        let (main, english) = (self.get("title"), self.get("title.en"));
        match () {
            _ if !own.is_empty() => own,
            _ if english.is_empty() || mark != "en" && readable(main, mark) => main,
            _ => english,
        }
    }
    /// Собственный знак программы: строка `icon music` — значок `app_music` из набора ОС. Нет её — `None`.
    pub fn own_icon(&self) -> Option<Icon> {
        Some(self.get("icon")).filter(|name| !name.is_empty()).and_then(|name| icons::named(&alloc::format!("app_{name}")))
    }
    /// Значок программы: собственный, а нет его — по категории.
    pub fn icon(&self) -> Icon {
        self.own_icon().unwrap_or_else(|| app_icon(self.get("theme"), false))
    }
    /// Все строки: ключ и значение.
    pub fn lines(&self) -> impl Iterator<Item = (&str, &str)> {
        self.lines.iter().map(|(key, value)| (key.as_str(), value.as_str()))
    }
    /// Имена и теги одной строкой: в ней ищут то, что набрал человек.
    pub fn words(&self) -> String {
        self.titles().chain(self.tags()).collect::<Vec<_>>().join("\n")
    }
    /// Все имена, на всех языках.
    pub fn titles(&self) -> impl Iterator<Item = &str> {
        self.lines.iter().filter(|(key, _)| key == "title" || key.starts_with("title.")).map(|(_, title)| title.as_str())
    }
    /// Слова, по которым программу ищут: «терминал», «terminal».
    pub fn tags(&self) -> impl Iterator<Item = &str> {
        let lines = self.lines.iter().filter(|(key, _)| key == "tags" || key.starts_with("tags."));
        lines.flat_map(|(_, tags)| tags.split(',')).map(str::trim).filter(|tag| !tag.is_empty())
    }
}
/// Чьё это место в сети: сервер и первая папка адреса — `github.com/author`. У новой версии программы адрес обычно другой, ведь в нём её номер, а место прежнее;
/// у чужой программы другое место, даже если сервер тот же. Папок нет — хватит сервера, а если файл назван после «?», как в облаках, важен весь адрес.
pub fn place(link: &str) -> String {
    let Some(url) = Url::parse(link) else { return link.into() };
    let host = url.host.to_ascii_lowercase();
    let path = url.path.split('?').next().unwrap_or("");
    let mut folders = path.trim_start_matches('/').split('/');
    match (folders.next(), folders.next()) {
        (Some(first), Some(_)) => host + "/" + first,
        _ if url.path.contains('?') => host + &url.path,
        _ => host,
    }
}
/// Прочтёт ли это имя тот, кто читает на языке `mark`: латиницу знают все, кириллицу — кто выбрал русский.
fn readable(title: &str, mark: &str) -> bool {
    let known = |letter: char| matches!(letter, '\u{0}'..='\u{24F}') || mark == "ru" && matches!(letter, '\u{400}'..='\u{4FF}');
    title.chars().filter(|letter| letter.is_alphabetic()).all(known)
}
