//! Команды `files`, `link`, `unlink` и `journal`.
use crate::{common::*, line::Console, say};
use os::{Call, Error, Result, Service, abi::*, alloc::format, alloc::string::String, files::Files};

pub fn files(c: &mut Console, rest: &str) -> Result {
    let path = Some(word(rest).0).filter(|path| !path.is_empty()).unwrap_or("/");
    let (files, mut empty) = (Files::open()?, true);
    files.each(path, |name, info| {
        empty = false;
        let size = if info.folder {
            String::from("folder")
        } else if info.link {
            String::from("link")
        } else {
            format!("{}", info.size)
        };
        let date = if info.modified == 0 { String::new() } else { format!("{}", Day(info.modified)) };
        let target = if info.link { files.target(&format!("{path}/{name}")).unwrap_or_default() } else { String::new() };
        say!(c, "{size:>12}  {date:<10}  {name}{}{target}\n", if target.is_empty() { "" } else { " -> " });
    })?;
    if empty {
        say!(c, "The folder is empty.\n");
    }
    Ok(())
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
