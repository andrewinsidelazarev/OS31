//! Команды `files`, `link`, `unlink` и `journal`.
use crate::{common::*, line::Console, say};
use os::{
    Call, Error, Result, Service,
    abi::*,
    alloc::{format, string::String, vec::Vec},
    files::{Files, Info},
    time::Clock,
};

/// Столько имён ставим по порядку. Консоль — маленькая служба, и папка на десятки тысяч файлов в её память не войдёт.
const SORTED: usize = 2000;

/// При просмотре папки чужой открытый файл не мешает. Проверке и формату нужен весь диск.
pub fn busy(c: &mut Console, path: &str, include_open: bool) {
    if let Some(message) = os::files::busy_message(path, "en", include_open) {
        say!(c, "{message}\n");
    } else if include_open {
        say!(c, "The disk is busy. Close open files on it and try again.\n");
    } else {
        say!(c, "The disk is busy. Try again later.\n");
    }
}

pub fn files(c: &mut Console, rest: &str) -> Result {
    let path = Some(word(rest).0).filter(|path| !path.is_empty()).unwrap_or("/");
    // Время файлов диск хранит по Гринвичу, а человек живёт по местному: вечером это уже разные числа.
    let zone = Clock::open().ok().and_then(|clock| clock.now()).map_or(0, |now| now.zone);
    let files = Files::open()?;
    let mut found: Vec<(String, Info)> = Vec::new();
    let result = files.each(path, |name, info| {
        if found.len() < SORTED {
            found.push((name.into(), info));
        } else {
            if found.len() == SORTED {
                show(c, &files, path, zone, &mut found);
                say!(c, "The folder is large, the rest goes in the order of the disk:\n");
                found.push((String::new(), info.clone())); // место занято: второй раз начало не покажем
            }
            line(c, &files, path, zone, name, &info);
        }
    });
    if let Err(Error::BUSY) = result {
        return Ok(busy(c, path, false));
    }
    result?;
    if found.is_empty() {
        say!(c, "The folder is empty.\n");
    }
    if found.len() <= SORTED {
        show(c, &files, path, zone, &mut found);
    }
    Ok(())
}
/// Сначала папки, потом файлы, те и другие по алфавиту — как в «Файлах». На диске они лежат в том порядке, в каком их записали.
/// Порядок полок задала библиотека: его не трогаем.
fn show(c: &mut Console, files: &Files, path: &str, zone: i32, found: &mut [(String, Info)]) {
    if !matches!(path.split('/').nth(1), Some("media" | "pictures" | "documents" | "programs" | "")) {
        found.sort_by_cached_key(|(name, info)| (!info.folder, name.to_lowercase()));
    }
    for (name, info) in found {
        line(c, files, path, zone, name, info);
    }
}
fn line(c: &mut Console, files: &Files, path: &str, zone: i32, name: &str, info: &Info) {
    let size = if info.folder {
        String::from("folder")
    } else if info.link {
        String::from("link")
    } else {
        format!("{}", info.size)
    };
    let date = if info.modified == 0 { String::new() } else { format!("{}", Day(info.modified.saturating_add_signed(zone))) };
    let target = if info.link { files.target(&format!("{path}/{name}")).unwrap_or_default() } else { String::new() };
    say!(c, "{size:>12}  {date:<10}  {name}{}{target}\n", if target.is_empty() { "" } else { " -> " });
}

pub fn link(c: &mut Console, rest: &str) -> Result {
    let (path, rest) = word(rest);
    let to = word(rest).0;
    if path.is_empty() {
        return Ok(say!(c, "Usage: link NEW-PATH TARGET, link PATH: where it leads\n"));
    }
    let files = Files::open()?;
    if to.is_empty() {
        match files.target(path) {
            Err(Error::BAD_VALUE) => say!(c, "This is not a link.\n"),
            target => say!(c, "{}\n", target?),
        }
        return Ok(());
    }
    files.link(path, to)?;
    Ok(say!(c, "{}\n", if files.info(path).is_ok() { "Done." } else { "Done, but there is nothing at its target now." }))
}
pub fn unlink(c: &mut Console, rest: &str) -> Result {
    let path = word(rest).0;
    if path.is_empty() {
        return Ok(say!(c, "Usage: unlink PATH\n"));
    }
    let files = Files::open()?;
    match files.target(path) {
        Err(Error::BAD_VALUE) => return Ok(say!(c, "This is not a link, so it stays.\n")), // файлы и папки эта команда не удаляет
        target => target?,
    };
    files.remove(path)?;
    Ok(say!(c, "The link is removed. What it led to stays.\n"))
}

// ---- Журналы ----
// Сохраняет и стирает их служба lastlog (`abi/lastlog.h`): у неё есть право писать на диск ОС. Читать файлы может любой.

fn record(number: u32) -> String {
    LASTLOG_PATH.replace("%u", &format!("{number}"))
}
/// Что сохранено: от каждой записи — первая строка, где сказано, когда она сделана.
fn records(c: &mut Console) -> Result {
    let (files, mut empty) = (Files::open()?, true);
    for number in 1..=LASTLOG_COUNT {
        let file = match files.file(&record(number), FILES_FOR_READ) {
            Err(Error::NOT_FOUND) => continue,
            file => file?,
        };
        let mut start = [0; 200];
        let size = file.read_at(0, &mut start)?;
        say!(c, "  {number}  {}\n", String::from_utf8_lossy(&start[..size]).lines().next().unwrap_or(""));
        empty = false;
    }
    Ok(say!(c, "{}\n", if empty { "Nothing is saved." } else { "The newest is 1. Read one: journal NUMBER" }))
}
pub fn journal(c: &mut Console, rest: &str) -> Result {
    let order = match rest {
        "" => return records(c),
        "save" => LASTLOG_SAVE,
        "forget" => LASTLOG_FORGET,
        number => {
            let Some(number) = number.parse().ok().filter(|number| (1..=LASTLOG_COUNT).contains(number)) else {
                return Ok(say!(c, "journal: what is saved; journal NUMBER: read it; journal save: save now; journal forget: remove all\n"));
            };
            match Files::open()?.read(&record(number)) {
                Err(Error::NOT_FOUND) => say!(c, "No such record. The list: journal\n"),
                text => c.print(&String::from_utf8_lossy(&text?)),
            }
            return Ok(());
        }
    };
    Service::open("lastlog")?.call(Call::new(order))?;
    Ok(say!(c, "{}\n", if order == LASTLOG_SAVE { "Saved." } else { "Done." }))
}
