//! Откуда программы взялись: память самой ОС о каждой, которую уже запускали.
//!
//! ЗАЧЕМ. В паспорте программы есть адрес, откуда её скачивают, и по нему можно сверить, целый ли файл. Но заражённая программа принесла бы в паспорте
//! свой адрес, и сверка сошлась бы. Поэтому ОС помнит адрес с тех пор, как программу первый раз запустили или разрешили, — у себя, на диске, куда
//! программам хода нет, — и сверяет с ним.
//!
//! ЧТО ОНА ЗАМЕЧАЕТ. Программа с тем же именем пришла из другого места — `PROGRAMS_MOVED`. Место — это сервер и владелец (`os::passport::place`), а не весь
//! адрес: в нём обычно стоит номер версии, и он меняется с каждым выпуском. Версия и сборка прежние, а файл другой — `PROGRAMS_ALTERED`: у
//! новой сборки номер всегда свой, значит, файл изменил кто-то после автора или его испортила карта. То же, если номер сборки был, а теперь его
//! нет: сам он не пропадает. В обоих случаях решает человек.
//!
//! ЧЕГО ОНА НЕ ЗАМЕТИТ. Версию, сборку и адрес программа пишет о себе сама, и умелая подделка назовётся новой версией. Наверняка узнать автора можно только по
//! подписи.
//!
//! Строка файла — поля через табуляцию: имя, версия, сборка, SHA-256, адрес, репозиторий, автор и место для открытого ключа автора — подписей пока ни у
//! кого нет. Молча ОС не забывает никого.
use crate::{
    app::App,
    book::{Book, Row},
    hex::{Mark, from_letters, letters},
};
use os::{
    Result,
    abi::*,
    alloc::{format, string::String, vec::Vec},
    files::Files,
    passport::place,
};

#[derive(Clone, PartialEq)]
pub struct Origin {
    pub name: String,
    pub version: String,
    pub build: String,
    pub mark: Mark,
    pub link: String,
    pub repository: String,
    pub author: String,
    key: String,
}
impl Origin {
    pub fn of(app: &App) -> Origin {
        let get = |key: &str| field(&app.papers, key).into();
        Origin {
            name: app.about.name.clone(),
            version: get("version"),
            build: get("build"),
            mark: app.mark,
            link: get("download"),
            repository: get("repository"),
            author: get("author"),
            key: String::new(),
        }
    }
    /// То же для клиента, строками «ключ значение».
    pub fn text(&self) -> String {
        let rows = [
            ("name", &self.name),
            ("version", &self.version),
            ("build", &self.build),
            ("download", &self.link),
            ("repository", &self.repository),
            ("author", &self.author),
        ];
        rows.iter().filter(|(_, value)| !value.is_empty()).map(|(key, value)| format!("{key} {value}\n")).collect()
    }
}
impl Row for Origin {
    fn read(line: &str) -> Option<Origin> {
        let parts: Vec<&str> = line.split('\t').collect();
        let &[name, version, build, mark, link, repository, author, key, ..] = &parts[..] else { return None };
        let own = |text: &str| String::from(text);
        Some(Origin {
            name: own(name),
            version: own(version),
            build: own(build),
            mark: from_letters(mark)?,
            link: own(link),
            repository: own(repository),
            author: own(author),
            key: own(key),
        })
    }
    fn line(&self) -> String {
        [&self.name, &self.version, &self.build, &letters(&self.mark), &self.link, &self.repository, &self.author, &self.key].map(String::as_str).join("\t")
            + "\n"
    }
}
/// Строка паспорта по ключу; нет её — пусто.
pub fn field<'t>(papers: &'t str, key: &str) -> &'t str {
    papers.lines().find_map(|line| line.strip_prefix(key)?.strip_prefix(' ')).unwrap_or("")
}

pub struct Origins(Book<Origin>);
impl Origins {
    pub const fn new() -> Origins {
        Origins(Book::new("/sys/origins.txt", "/sys/origins.new"))
    }
    pub fn of(&mut self, files: &Files, name: &str) -> Result<Option<Origin>> {
        Ok(self.0.rows(files)?.iter().find(|known| known.name == name).cloned())
    }
    /// По какому адресу сверять и помнит ли его ОС. Место прежнее — верим адресу самой программы: он точнее, в нём её версия. Другое — только тому,
    /// что помним.
    pub fn link(&mut self, files: &Files, papers: &str) -> Result<(String, bool)> {
        let own = field(papers, "download");
        let known = self.of(files, field(papers, "name"))?.map(|known| known.link).filter(|link| !link.is_empty());
        Ok(match known {
            Some(known) if place(&known) != place(own) => (known, true),
            known => (own.into(), known.is_some()),
        })
    }
    /// 0, `PROGRAMS_MOVED` или `PROGRAMS_ALTERED`.
    pub fn doubt(&mut self, files: &Files, app: &App) -> Result<u32> {
        let (Some(known), now) = (self.of(files, &app.about.name)?, Origin::of(app)) else { return Ok(0) };
        let same_build = known.version == now.version && !known.build.is_empty() && (now.build.is_empty() || now.build == known.build);
        // Адреса раньше не было, а в новой версии появился — это не повод для вопроса; пропасть он сам не может.
        Ok(if !known.link.is_empty() && place(&known.link) != place(&now.link) {
            PROGRAMS_MOVED
        } else if same_build && known.mark != now.mark {
            PROGRAMS_ALTERED
        } else {
            0
        })
    }
    /// Запомнить программу такой, какой её запустили или разрешили. На диск пишем, только когда есть что.
    pub fn remember(&mut self, files: &Files, now: Origin) -> Result {
        let mut next = self.0.rows(files)?.clone();
        match next.iter_mut().find(|known| known.name == now.name) {
            Some(known) if *known == now => return Ok(()),
            Some(known) => *known = now,
            None => next.push(now),
        }
        self.0.save(files, next)
    }
}
