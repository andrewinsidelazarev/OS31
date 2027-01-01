//! Библиотека как диски: `/media`, `/pictures`, `/documents` и `/programs` (`abi/shelf.h`).
//!
//! На дисках файлы лежат, как их положили, а здесь — как их ищут: по исполнителям, альбомам, новые сверху. Файлов на этих дисках нет,
//! вместо каждого — ссылка на настоящий. Дерево короткое: раздел, в нём группы, в группе файлы.
//!
//! ИМЕНА. Папки разделов называются по-английски: путь к песне не должен меняться вместе с языком ОС, а «Файлы» показывают их на
//! языке человека (`modules/common/places.rs`). Песня называется так, как подписана: «Исполнитель - Название.mp3». Два одинаковых имени в одной папке
//! не бывает: второе получает «(2)».
//!
//! СПИСОК ПАПКИ собирается из всей библиотеки, а спрашивают о каждом её файле отдельно, поэтому недавние списки лежат готовыми.
use crate::{
    Shared,
    index::{Index, Item, Row, Tags, Wish},
    themes::THEMES,
};
use core::cmp::Ordering;
use os::{
    abi::*,
    alloc::{collections::BTreeMap, format, string::String, sync::Arc, vec::Vec},
    names::natural,
};

/// Имена дисков: номер по порядку — номер тома в вызовах.
pub const DISKS: [&str; 4] = ["media", "pictures", "documents", "programs"];
/// Новых файлов показываем столько.
const RECENT: usize = LIBRARY_RECENT as usize;
/// Готовых списков держим не больше.
const KEPT: usize = 8;
/// Список папки обновляем не чаще, мкс: пока читаются подписи песен, библиотека меняется по нескольку раз в секунду.
const FRESH: u64 = 1_000_000;

struct Entry {
    name: String,
    /// `None` — папка самой полки.
    link: Option<Arc<Item>>,
    /// Размер, а у папки — сколько в ней файлов: «Файлы» показывают это число рядом с именем. Нуль — говорить не о чем.
    size: u64,
    modified: u32,
}
struct Folder {
    disk: usize,
    path: String,
    change: u32,
    made: u64,
    entries: Vec<Entry>,
}
#[derive(Default)]
pub struct Shelves {
    folders: Vec<Folder>,
}

/// Что лежит в папке.
enum Place<'a> {
    /// Папки с этими именами. `kind` — чьи они; `None` — виды файлов: музыка, видео.
    Sections(Option<u32>, &'static [&'static str]),
    /// Программы по категориям и программы Evo. Какие там папки, видно только по самим программам.
    Programs {
        evo: bool,
        inside: Vec<&'a str>,
    },
    /// Файлы этого вида: все, новые или только приложения, только программы Evo.
    Files {
        kind: u32,
        which: &'a str,
    },
    /// Группы и файлы одной группы.
    Groups {
        kind: u32,
        what: u32,
    },
    Group {
        kind: u32,
        what: u32,
        name: &'a str,
    },
}
fn place(disk: usize, path: &str) -> Option<Place<'_>> {
    let mut parts = path.split('/').filter(|part| !part.is_empty());
    let kind = match disk {
        0 => match parts.next() {
            None => return Some(Place::Sections(None, &["Music", "Video"])),
            Some("Music") => LIBRARY_MUSIC,
            Some("Video") => LIBRARY_VIDEO,
            _ => return None,
        },
        1 => LIBRARY_PICTURES,
        2 => LIBRARY_DOCUMENTS,
        _ => LIBRARY_PROGRAMS,
    };
    let rest: Vec<&str> = parts.collect();
    if let (LIBRARY_PROGRAMS, Some(section @ ("Categories" | "Evo"))) = (kind, rest.first().copied()) {
        return Some(Place::Programs { evo: section == "Evo", inside: rest[1..].into() });
    }
    let at = |number: usize| rest.get(number).copied();
    let (section, name, more) = (at(0), at(1), at(2));
    let sections: &[&str] = match kind {
        LIBRARY_MUSIC => &["Artists", "Albums", "Songs", "Playlists", "Recent", "Folders", "Types"],
        LIBRARY_PROGRAMS => &["Categories", "OS31", "Evo", "Recent", "Folders", "Types"],
        _ => &["All", "Recent", "Folders", "Types"],
    };
    let Some(section) = section else { return Some(Place::Sections(Some(kind), sections)) };
    if more.is_some() || !sections.contains(&section) {
        return None;
    }
    let what = match section {
        "Artists" => LIBRARY_ARTISTS,
        "Albums" => LIBRARY_ALBUMS,
        "Folders" => LIBRARY_FOLDERS,
        "Types" => LIBRARY_TYPES,
        _ if name.is_some() => return None,                                                 // это уже файл, а не папка
        "Playlists" => return Some(Place::Files { kind: LIBRARY_PLAYLISTS, which: "All" }), // не песни, но искать их будут среди музыки
        which => return Some(Place::Files { kind, which }),
    };
    Some(match name {
        None => Place::Groups { kind, what },
        Some(name) => Place::Group { kind, what, name },
    })
}

/// Имя, которое примут и FAT, и Windows: некоторые знаки в именах запрещены.
fn clean(text: &str) -> String {
    let sign = |sign: char| match sign {
        '/' | '\\' | ':' | '|' => '-',
        '"' => '\'',
        '<' => '(',
        '>' => ')',
        '*' | '?' => '_',
        sign => sign,
    };
    let short: String = text.chars().take(100).map(sign).collect();
    // Имя с точкой впереди «Файлы» сочли бы спрятанным.
    String::from(short.trim_matches(|sign: char| sign == '.' || sign.is_whitespace()))
}
/// Имя файла на полке.
fn file_name(item: &Item, with_artist: bool) -> String {
    let title = item.tags.as_deref().map_or("", |tags| &tags.title);
    let Some((_, tail)) = item.name.rsplit_once('.').filter(|_| !title.is_empty()) else { return (&*item.name).into() };
    let (title, artist) = (clean(title), clean(item.tags.as_deref().map_or("", |tags| &tags.artist)));
    let song = u32::from(item.kind) == LIBRARY_MUSIC; // у программы на этом месте категория
    match (title.is_empty(), song && with_artist && !artist.is_empty()) {
        (true, _) => (&*item.name).into(),
        (_, true) => format!("{artist} - {title}.{tail}"),
        _ => format!("{title}.{tail}"),
    }
}
/// Папка песен, у которых исполнитель или альбом не подписан. Она одна и стоит последней.
const NAMELESS: &str = "Unknown";
/// Имя группы; `None` — у неё его нет.
fn group_name(row: &Row, what: u32) -> Option<String> {
    let none = Default::default();
    let tags = row.first.tags.as_deref().unwrap_or(&none);
    let name = match what {
        LIBRARY_ARTISTS => clean(&tags.artist),
        LIBRARY_ALBUMS if tags.album.is_empty() => String::new(),
        LIBRARY_ALBUMS if row.one_artist && !tags.artist.is_empty() => clean(&format!("{} - {}", tags.artist, tags.album)),
        LIBRARY_ALBUMS => clean(&tags.album),
        LIBRARY_TYPES => clean(&row.key.to_uppercase()),
        // Файлы, которые лежат прямо на диске, а не в папке: «(evo)». Скобки — чтобы не спутать с папкой, которую так назвал человек.
        _ => match row.first.folder.rsplit_once('/') {
            Some(("", disk)) => format!("({disk})"),
            Some((_, name)) => name.into(),
            None => String::new(),
        },
    };
    (!name.is_empty()).then_some(name)
}
/// Развести одинаковые имена: большие и маленькие буквы на дисках — одно и то же. Порядок `entries` не случаен, поэтому номер у файла
/// каждый раз один и тот же.
fn apart(entries: &mut [Entry]) {
    let mut seen: BTreeMap<String, u32> = BTreeMap::new();
    for entry in entries {
        let own = entry.name.clone();
        let (stem, tail) = match own.rfind('.') {
            Some(dot) if dot > 0 && entry.link.is_some() => own.split_at(dot),
            _ => (&*own, ""),
        };
        loop {
            let times = seen.entry(entry.name.to_lowercase()).or_insert(0);
            *times += 1;
            if *times == 1 {
                break;
            }
            let number = *times;
            entry.name = format!("{stem} ({number}){tail}");
        }
    }
}

fn rows(index: &Index, kind: u32, what: u32, order: u32, inside: Option<(u32, &str)>) -> Vec<Row> {
    let items: Vec<Arc<Item>> = index.among(kind, what, inside.map_or(0, |(what, _)| what)).cloned().collect();
    Wish { what, order, words: Vec::new(), inside }.rows(&items)
}
/// Группы и ключи их строк, по порядку видимых имён. У папки «без имени» ключа нет.
fn groups(index: &Index, kind: u32, what: u32) -> Vec<(Entry, Option<String>)> {
    let entry = |name: String, modified: u32, count: u32| Entry { name, link: None, size: count.into(), modified };
    let (mut named, mut nameless): (Vec<(Entry, Option<String>)>, Option<(u32, u32)>) = (Vec::new(), None);
    for row in rows(index, kind, what, LIBRARY_BY_NAME, None) {
        match group_name(&row, what) {
            Some(name) => named.push((entry(name, row.modified, row.count), Some(row.key))),
            None => {
                let (modified, count) = nameless.unwrap_or_default();
                nameless = Some((modified.max(row.modified), count + row.count));
            }
        }
    }
    named.sort_by_cached_key(|(entry, _)| Natural(entry.name.to_lowercase()));
    // Имена разводим, поставив папку без имени первой: она остаётся «Unknown», даже если кто-то так и подписался.
    let first = nameless.is_some() as usize;
    if let Some((modified, count)) = nameless {
        named.insert(0, (entry(NAMELESS.into(), modified, count), None));
    }
    let (mut entries, keys): (Vec<Entry>, Vec<Option<String>>) = named.into_iter().unzip();
    apart(&mut entries);
    let mut all: Vec<_> = entries.into_iter().zip(keys).collect();
    all.rotate_left(first);
    all
}
/// Имя, которое сравнивают как человек: «2» раньше, чем «10».
#[derive(PartialEq, Eq)]
struct Natural(String);
impl Ord for Natural {
    fn cmp(&self, other: &Natural) -> Ordering {
        natural(&self.0, &other.0)
    }
}
impl PartialOrd for Natural {
    fn partial_cmp(&self, other: &Natural) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
fn files(rows: Vec<Row>, by_name: bool, name: &dyn Fn(&Item) -> String) -> Vec<Entry> {
    let mut entries: Vec<Entry> =
        rows.into_iter().map(|row| Entry { name: name(&row.first), size: row.first.size, modified: row.first.modified, link: Some(row.first) }).collect();
    // Библиотека ставит песни по названию, а имя здесь начинается с исполнителя: порядок — по тому, что видно.
    if by_name {
        entries.sort_by_cached_key(|entry| Natural(entry.name.to_lowercase()));
    }
    apart(&mut entries);
    entries
}
/// Сколько файлов в разделе. У папок и расширений числа нет: там важно, какие они, а не сколько в них всего.
fn count(index: &Index, kind: Option<u32>, section: &str) -> u64 {
    let kind = kind.unwrap_or(if section == "Music" { LIBRARY_MUSIC } else { LIBRARY_VIDEO });
    let all = || index.items(kind).count() as u64;
    match section {
        "Artists" | "Albums" | "Folders" | "Types" => 0,
        "Playlists" => index.items(LIBRARY_PLAYLISTS).count() as u64,
        "Recent" => all().min(RECENT as u64),
        "OS31" => index.items(kind).filter(|item| item.os31()).count() as u64,
        "Evo" => index.items(kind).filter(|item| !item.os31()).count() as u64,
        _ => all(),
    }
}
/// Имя папки из слова латиницей: «strategy» → «Strategy».
fn capital(word: &str) -> String {
    let mut letters = word.chars();
    letters.next().map_or(String::new(), |first| first.to_uppercase().chain(letters).collect())
}
const EVERY: &str = "All";
/// Программы по категориям, в категории — по жанрам; и программы самой Evo по категориям. Папка появляется, только когда есть что разделить: пока
/// ни у одной игры жанр не назван, в «Играх» лежат сами игры, а не единственная папка «Без жанра».
fn programs(index: &Index, evo: bool, inside: &[&str]) -> Option<Vec<Entry>> {
    let mut all = rows(index, LIBRARY_PROGRAMS, LIBRARY_ITEMS, LIBRARY_BY_NAME, None);
    let files = |rows: Vec<Row>| Some(files(rows, true, &|item| file_name(item, false)));
    if evo {
        all.retain(|row| !row.first.os31());
    }
    let theme = |row: &Row| THEMES.iter().position(|theme| *theme == row.first.theme().0).unwrap_or(THEMES.len() - 1);
    let folder = |name: String, rows: &mut dyn Iterator<Item = &Row>| {
        let (count, modified) = rows.fold((0, 0), |(count, modified), row| (count + 1, row.modified.max(modified)));
        (count > 0).then_some(Entry { name, link: None, size: count, modified })
    };
    let themes: Vec<Entry> =
        THEMES.iter().enumerate().filter_map(|(number, name)| folder(capital(name), &mut all.iter().filter(|row| theme(row) == number))).collect();
    let mut path = inside.iter();
    if evo && themes.len() < 2 {
        return if inside.is_empty() { files(all) } else { None };
    }
    let Some(chosen) = path.next() else {
        let every = folder(EVERY.into(), &mut all.iter()).filter(|_| evo);
        return Some(every.into_iter().chain(themes).collect());
    };
    if !(evo && *chosen == EVERY) {
        let number = THEMES.iter().position(|name| capital(name) == *chosen)?;
        all.retain(|row| theme(row) == number);
    }
    if evo {
        return if path.next().is_none() { files(all) } else { None };
    }
    let mut genres: Vec<String> = all.iter().map(|row| row.first.theme().1.into()).collect();
    genres.sort_by_cached_key(|genre| (genre.is_empty(), Natural(genre.clone()))); // «без жанра» — последней
    genres.dedup();
    if genres.len() < 2 {
        return if path.next().is_none() { files(all) } else { None };
    }
    let name = |genre: &str| if genre.is_empty() { NAMELESS.into() } else { capital(genre) };
    let Some(chosen) = path.next() else {
        let every = folder(EVERY.into(), &mut all.iter());
        return Some(
            every
                .into_iter()
                .chain(genres.iter().filter_map(|genre| folder(name(genre), &mut all.iter().filter(|row| row.first.theme().1 == genre))))
                .collect(),
        );
    };
    if path.next().is_some() {
        return None;
    }
    if *chosen != EVERY {
        let genre = genres.into_iter().find(|genre| name(genre) == *chosen)?;
        all.retain(|row| row.first.theme().1 == genre);
    }
    files(all)
}
fn gather(index: &Index, place: Place) -> Option<Vec<Entry>> {
    Some(match place {
        Place::Sections(kind, names) => {
            names.iter().map(|name| Entry { name: (*name).into(), link: None, size: count(index, kind, name), modified: 0 }).collect()
        }
        Place::Programs { evo, inside } => programs(index, evo, &inside)?,
        Place::Groups { kind, what } => groups(index, kind, what).into_iter().map(|(entry, _)| entry).collect(),
        Place::Group { kind, what, name } => {
            let (_, key) = groups(index, kind, what).into_iter().find(|(entry, _)| entry.name == name)?;
            let Some(key) = key else {
                let mut found = rows(index, kind, LIBRARY_ITEMS, LIBRARY_BY_NAME, None);
                found.retain(|row| {
                    let tag = |tags: &Tags| if what == LIBRARY_ARTISTS { clean(&tags.artist).is_empty() } else { clean(&tags.album).is_empty() };
                    row.first.tags.as_deref().is_none_or(tag)
                });
                return Some(files(found, true, &|item| file_name(item, true)));
            };
            // Внутри исполнителя его имя повторять незачем, а в папке и альбоме порядок держится на именах файлов.
            let title = |item: &Item| match what {
                LIBRARY_ARTISTS => file_name(item, false),
                LIBRARY_TYPES => file_name(item, true), // сюда файлы пришли из разных папок
                _ => (&*item.name).into(),
            };
            files(rows(index, kind, LIBRARY_ITEMS, LIBRARY_BY_NAME, Some((what, &key))), what != LIBRARY_ALBUMS, &title)
        }
        Place::Files { kind, which } => {
            let mut found = rows(index, kind, LIBRARY_ITEMS, if which == "Recent" { LIBRARY_BY_TIME } else { LIBRARY_BY_NAME }, None);
            match which {
                "Recent" => found.truncate(RECENT),
                "OS31" => found.retain(|row| row.first.os31()),
                _ => {}
            }
            files(found, which != "Recent", &|item| file_name(item, true))
        }
    })
}

impl Shelves {
    fn folder(&mut self, shared: &Shared, disk: usize, path: &str) -> Option<&Folder> {
        let place = place(disk, path)?;
        let now = os::clock_us();
        let index = shared.index.lock();
        let old = self.folders.iter().position(|folder| folder.disk == disk && folder.path == path);
        if let Some(old) = old {
            let folder = self.folders.remove(old);
            if folder.change == index.change || now < folder.made + FRESH {
                self.folders.push(folder); // последний — тот, что понадобился только что
                return self.folders.last();
            }
        }
        let entries = gather(&index, place)?;
        if self.folders.len() >= KEPT {
            self.folders.remove(0);
        }
        self.folders.push(Folder { disk, path: path.into(), change: index.change, made: now, entries });
        self.folders.last()
    }
    /// Записи папки, начиная с `from`: сколько поместится в `room` байтов. Ответ — с какой продолжить.
    pub fn list(&mut self, shared: &Shared, disk: usize, path: &str, from: usize, room: usize) -> Option<(Vec<u8>, usize)> {
        let folder = self.folder(shared, disk, path)?;
        let mut out = Vec::new();
        for (at, entry) in folder.entries.iter().enumerate().skip(from) {
            let is_folder = entry.link.as_ref().is_none_or(|item| crate::walk::is_app(&item.name));
            if !os::files::entry(&mut out, room, &entry.name, is_folder, entry.size, entry.modified) {
                return Some((out, at));
            }
        }
        Some((out, 0))
    }
    /// Что стоит по этому пути: `Some(None)` — папка, `Some(Some(путь))` — ссылка.
    pub fn look(&mut self, shared: &Shared, disk: usize, path: &str) -> Option<Option<String>> {
        let (folder, name) = path.rsplit_once('/')?;
        // Папку групп узнаём по её имени в списке; без списка — только разделы.
        let entry = self.folder(shared, disk, folder)?.entries.iter().find(|entry| entry.name == name)?;
        Some(entry.link.as_ref().map(|item| item.path()))
    }
}
