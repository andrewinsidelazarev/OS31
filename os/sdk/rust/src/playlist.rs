//! Списки песен: файлы `.m3u`, `.m3u8` и `.pls`.
//!
//! Такой файл — обычный текст: по строке на песню. Самой музыки в нём нет, только сказано, где она лежит: на диске или в интернете —
//! так записывают радиостанции.
//!
//! ```text
//! #EXTM3U                                          [playlist]
//! #EXTINF:215,Нора Лето - Берег на двоих           File1=Волны\01 Берег.mp3
//! Волны\01 Берег.mp3                               Title1=Нора Лето - Берег на двоих
//! https://radio.example/live                       Length1=215
//! ```
//!
//! Слева M3U: строка с решёткой — пометка о песне, которая названа следующей строкой. Справа PLS: у каждой песни номер. В описании
//! модуля нужны `needs text 1.0`, `needs files 2.0` и `right files`.
use crate::{
    Result,
    abi::*,
    files::Files,
    formats::Text,
    names::{extension, name, parent},
};
use alloc::{collections::BTreeMap, format, string::String, vec::Vec};

/// Расширения имён таких файлов.
pub const NAMES: &[&str] = &["m3u", "m3u8", "pls"];

/// Это список песен? Судим по имени: внутри — обычный текст, и приметы у него может не быть.
pub fn is_list(path: &str) -> bool {
    NAMES.iter().any(|name| extension(path).eq_ignore_ascii_case(name))
}
/// Песня из интернета, а не с диска.
pub fn is_web(place: &str) -> bool {
    ["http://", "https://"].iter().any(|start| place.get(..start.len()).is_some_and(|head| head.eq_ignore_ascii_case(start)))
}
/// Станция это или файл — если судить по одному адресу. У файла в конце стоит имя с расширением: «…/song.pt3»; у станции его обычно нет:
/// «…/live». Наверняка скажет только сервер.
pub fn is_station(place: &str) -> bool {
    /// Это не файлы песен, а страницы и списки: за ними может быть что угодно.
    const PAGES: &[&str] = &["php", "asp", "aspx", "cgi", "htm", "html", "jsp", "m3u", "m3u8", "pls", "asx", "xspf"];
    let Some((_, rest)) = place.split_once("://").filter(|_| is_web(place)) else { return false };
    let path = rest.split(['?', '#']).next().unwrap_or("");
    let tail = path.rsplit_once('/').map_or("", |(_, name)| extension(name)).to_ascii_lowercase();
    let word = (2..=4).contains(&tail.len()) && tail.bytes().all(|sign| sign.is_ascii_alphanumeric()) && tail.bytes().any(|sign| sign.is_ascii_alphabetic());
    !word || PAGES.contains(&tail.as_str())
}

/// Как назвать песню, если в ней самой названия нет: файл — по имени, станцию — по адресу без «https://».
pub fn called(place: &str) -> &str {
    if is_web(place) { place.split_once("://").map_or(place, |(_, rest)| rest.trim_end_matches('/')) } else { name(place) }
}

#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Entry {
    /// Путь файла в ОС или адрес в интернете.
    pub place: String,
    /// Как песня названа в списке; пусто — никак.
    pub title: String,
    /// Секунды; 0 — неизвестно.
    pub length: u32,
}

/// Прочитать список. Кодировку определит модуль текста: старые списки бывают и в CP1251.
pub fn read(path: &str) -> Result<Vec<Entry>> {
    let Text { mut text, more, .. } = Text::open(path, TEXT_AUTO)?;
    if more {
        text.truncate(text.rfind('\n').unwrap_or(0)); // прочитано только начало, и последняя строка — половина чьего-то пути
    }
    let files = Files::open()?;
    let disks: Vec<String> = files.volumes()?.into_iter().map(|disk| disk.name).collect();
    let mut list = parse(&text, path, &disks);
    // Некоторые плееры пишут имена файлов как в адресах сайтов: «My%20Song.mp3». Но процент бывает и в настоящем имени.
    for entry in list.iter_mut().filter(|entry| !is_web(&entry.place) && entry.place.contains('%')) {
        if files.info(&entry.place).is_err() {
            entry.place = decoded(&entry.place);
        }
    }
    Ok(list)
}

/// Разобрать текст списка. `path` — где лежит сам список: места песен в нём пишут от его папки. `disks` — имена дисков ОС.
pub fn parse(text: &str, path: &str, disks: &[String]) -> Vec<Entry> {
    let lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
    if extension(path).eq_ignore_ascii_case("pls") {
        return numbered(lines, path, disks);
    }
    let (mut list, mut note) = (Vec::new(), Entry::default());
    for line in lines {
        if let Some(about) = line.strip_prefix("#EXTINF:") {
            // «215,Название» или «-1 tvg-logo="…",Название»: длина — до первого знака, который не цифра, название — после запятой.
            let (length, title) = about.split_at(comma(about).unwrap_or(about.len()));
            let digits = length.trim_start().split(|sign: char| !sign.is_ascii_digit()).next().unwrap_or("");
            note = Entry { place: String::new(), title: plain(title.trim_start_matches(',').trim()), length: digits.parse().unwrap_or(0) };
        } else if !line.starts_with('#')
            && let Some(place) = place(line, path, disks)
        {
            list.push(Entry { place, ..core::mem::take(&mut note) });
        }
    }
    list
}
/// Запятая, после которой идёт название: та, что не внутри кавычек.
fn comma(text: &str) -> Option<usize> {
    let mut quoted = false;
    text.char_indices()
        .find(|(_, sign)| {
            quoted ^= *sign == '"';
            *sign == ',' && !quoted
        })
        .map(|(at, _)| at)
}
fn numbered<'a>(lines: impl Iterator<Item = &'a str>, path: &str, disks: &[String]) -> Vec<Entry> {
    let mut list: BTreeMap<u32, Entry> = BTreeMap::new();
    for (key, value) in lines.filter_map(|line| line.split_once('=')) {
        let word = key.trim().to_ascii_lowercase();
        let name = word.trim_end_matches(|sign: char| sign.is_ascii_digit());
        let Ok(number) = word[name.len()..].parse() else { continue };
        let value = value.trim();
        match name {
            "file" => list.entry(number).or_default().place = place(value, path, disks).unwrap_or_default(),
            "title" => list.entry(number).or_default().title = plain(value),
            "length" => list.entry(number).or_default().length = value.parse().unwrap_or(0),
            _ => {}
        }
    }
    list.into_values().filter(|entry| !entry.place.is_empty()).collect()
}

/// Место песни — путём ОС. `None` — это место не файл и не страница: `rtsp://`, `mms://` и другое, чего ОС не умеет.
fn place(line: &str, path: &str, disks: &[String]) -> Option<String> {
    if is_web(line) {
        return Some(line.into());
    }
    let line = line.strip_prefix("file://").map_or_else(|| line.into(), decoded);
    if line.contains("://") {
        return None;
    }
    let line = line.replace('\\', "/");
    // Буква диска Windows («D:/Музыка/…») здесь ничего не значит: считаем от корня того диска, где лежит список.
    let line = match line.trim_start_matches('/').split_once(":/") {
        Some((letter, rest)) if letter.len() == 1 => format!("/{rest}"),
        _ => line,
    };
    let disk = path[1..].split('/').next().unwrap_or("");
    let whole = match line.strip_prefix('/') {
        Some(rest) if disks.iter().any(|disk| rest.split('/').next() == Some(disk)) => line,
        Some(rest) => format!("/{disk}/{rest}"),
        None => format!("{}/{line}", parent(path)),
    };
    // «.» — эта же папка, «..» — папка над ней.
    let mut parts: Vec<&str> = Vec::new();
    for part in whole.split('/').filter(|part| !part.is_empty() && *part != ".") {
        if part != ".." {
            parts.push(part);
        } else if parts.len() > 1 {
            parts.pop();
        }
    }
    (parts.len() > 1).then(|| format!("/{}", parts.join("/")))
}
/// «My%20Song» → «My Song»: в адресах вместо пробелов и русских букв стоят номера байтов.
pub(crate) fn decoded(text: &str) -> String {
    let (bytes, mut out, mut at) = (text.as_bytes(), Vec::new(), 0);
    while at < bytes.len() {
        let code = (bytes[at] == b'%').then(|| text.get(at + 1..at + 3)).flatten().and_then(|code| u8::from_str_radix(code, 16).ok());
        out.push(code.unwrap_or(bytes[at]));
        at += if code.is_some() { 3 } else { 1 };
    }
    String::from_utf8(out).unwrap_or_else(|_| text.into())
}
/// Названия часто берут прямо со страницы сайта, а там знаки «&», «"» и «'» записывают словами: «Rock &amp; Roll», «Don&#039;t». Возвращаем их.
fn plain(text: &str) -> String {
    /// Длиннее таких слов не бывает: дальше «&» — просто знак.
    const LONGEST: usize = 10;
    let (mut out, mut rest) = (String::new(), text);
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let word = rest.find(';').filter(|end| *end <= LONGEST).map(|end| &rest[1..end]);
        let sign = word.and_then(|word| match word {
            "amp" => Some('&'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "nbsp" => Some(' '),
            _ => {
                let number = word.strip_prefix('#')?;
                let code = match number.strip_prefix(['x', 'X']) {
                    Some(number) => u32::from_str_radix(number, 16),
                    None => number.parse(),
                };
                char::from_u32(code.ok()?).filter(|sign| !sign.is_control())
            }
        });
        out.push(sign.unwrap_or('&'));
        rest = &rest[if sign.is_some() { word.map_or(1, |word| word.len() + 2) } else { 1 }..];
    }
    out + rest
}
