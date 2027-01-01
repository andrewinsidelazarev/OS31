//! Найденное — в файле `SYSTEM31/CACHE/library.txt`: после включения список готов сразу, а не когда обойдутся все диски.
//!
//! Файл — это кэш: его можно удалить в любой миг. Папки `SYSTEM31/CACHE` нет — служба её не создаёт, а помнит найденное до выключения.
//! Строка — запись, поля в ней разделены табуляцией: `v` — диск, `f` — папка, `i` — файл в этой папке, `p` — программа с паспортом, `m` — песня с подписями.
use crate::index::{Index, Item, Tags, Volume};
use core::fmt::Write;
use os::{
    Mutex, Result,
    abi::*,
    alloc::{format, string::String, sync::Arc, vec::Vec},
    files::Files,
    info,
    settings::Settings,
};

/// Номер меняется, когда о песнях стало известно больше прежнего: тогда их подписи надо прочитать заново.
const HEAD: &str = "library 3";
/// Дисков, которых сейчас нет, помним не больше.
const GUESTS: usize = 8;

/// Где лежит кэш: на том диске, который человек выбрал для системного кэша (`abi/programs.h`), а не выбирал — на первом, где есть такая
/// папка. Диск самой ОС — в последнюю очередь: её flash служит дольше, если на неё не писать.
fn place(files: &Files) -> Option<String> {
    let home = Settings::open().and_then(|settings| settings.get("programs.cache")).unwrap_or_default();
    let mut folders = files.system_folders("CACHE");
    folders.sort_by_key(|path| (path[1..].split('/').next() != Some(&home), path.starts_with("/sys/")));
    folders.into_iter().next().map(|folder| format!("{folder}/library.txt"))
}
/// Куда записали в прошлый раз. Кэш переехал — файл на прежнем диске больше не нужен.
static LAST: Mutex<String> = Mutex::new(String::new());

pub fn load(files: &Files) -> Vec<Volume> {
    let text = place(files).and_then(|path| files.read(&path).ok()).and_then(|data| String::from_utf8(data).ok()).unwrap_or_default();
    parse(&text).unwrap_or_default()
}
/// Ошибка в одной строке — файл испорчен, и верить остальному нельзя.
fn parse(text: &str) -> Option<Vec<Volume>> {
    let mut lines = text.lines();
    if lines.next()? != HEAD {
        return None;
    }
    let (mut volumes, mut folder) = (Vec::<Volume>::new(), Arc::from(""));
    for line in lines {
        let mut fields = line.split('\t');
        let mut next = || fields.next();
        match next()? {
            "v" => volumes.push(Volume { name: next()?.into(), id: next()?.into(), here: false, stale: true, items: Vec::new() }),
            "f" => folder = Arc::from(next()?),
            mark => {
                let (kind, size, modified, name) = (next()?.parse().ok()?, next()?.parse().ok()?, next()?.parse().ok()?, next()?);
                let tags = match mark {
                    "m" => {
                        let length = next()?.parse().ok()?;
                        let mut text = || next().map(String::from);
                        Some(Arc::new(Tags { length, title: text()?, artist: text()?, album: text()?, year: text()? }))
                    }
                    "p" => Some(Arc::new(Tags { album: next()?.into(), ..Tags::default() })),
                    _ => (kind != LIBRARY_MUSIC).then(Arc::default),
                };
                volumes.last_mut()?.items.push(Arc::new(Item::new(kind, &folder, name, size, modified, tags)));
            }
        }
    }
    Some(volumes)
}

pub fn save(files: &Files, index: &Mutex<Index>) {
    let Some(path) = place(files) else { return };
    // Записи не меняются, поэтому под замком берём только ссылки на них.
    let volumes: Vec<(String, String, Vec<Arc<Item>>)> = {
        let index = index.lock();
        let guests = index.volumes.iter().filter(|volume| !volume.here).count();
        let (mut skip, mut list) = (guests.saturating_sub(GUESTS), Vec::new());
        for volume in &index.volumes {
            if !volume.here && skip > 0 {
                skip -= 1; // самые давние
                continue;
            }
            list.push((volume.name.clone(), volume.id.clone(), volume.items.clone()));
        }
        list
    };
    match write(files, &path, &volumes) {
        Err(why) => info!("{path} was not written: {why}"),
        Ok(()) => {
            let before = core::mem::replace(&mut *LAST.lock(), path.clone());
            if !before.is_empty() && before != path {
                let _ = files.remove(&before);
            }
        }
    }
}
fn write(files: &Files, path: &str, volumes: &[(String, String, Vec<Arc<Item>>)]) -> Result {
    let draft = format!("{path}.new");
    let file = files.file(&draft, FILES_FOR_WRITE | FILES_CREATE | FILES_EMPTY)?;
    let (mut text, mut at) = (format!("{HEAD}\n"), 0);
    let mut flush = |text: &mut String, least: usize| -> Result {
        if text.len() > least {
            file.write_at(at, text.as_bytes())?;
            at += text.len() as u64;
            text.clear();
        }
        Ok(())
    };
    for (name, id, items) in volumes {
        let _ = writeln!(text, "v\t{name}\t{id}");
        let mut folder = "";
        for item in items.iter().filter(|item| !item.name.contains(['\t', '\n']) && !item.folder.contains(['\t', '\n'])) {
            if folder != &*item.folder {
                folder = &item.folder;
                let _ = writeln!(text, "f\t{folder}");
            }
            let tags = item.tags.as_ref().filter(|_| u32::from(item.kind) == LIBRARY_MUSIC);
            let papers = if u32::from(item.kind) == LIBRARY_PROGRAMS { item.papers() } else { "" };
            let mark = if tags.is_some() { "m" } else { if papers.is_empty() { "i" } else { "p" } };
            let _ = write!(text, "{mark}\t{}\t{}\t{}\t{}", item.kind, item.size, item.modified, item.name);
            if !papers.is_empty() {
                let _ = write!(text, "\t{papers}");
            }
            if let Some(tags) = tags {
                let _ = write!(text, "\t{}\t{}\t{}\t{}\t{}", tags.length, tags.title, tags.artist, tags.album, tags.year);
            }
            text.push('\n');
            flush(&mut text, 32768)?;
        }
    }
    flush(&mut text, 0)?;
    file.close()?;
    files.replace(&draft, path)
}
