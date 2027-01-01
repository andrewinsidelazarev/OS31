//! Команда `get`: скачать файл по ссылке в папку. Качают минутами, поэтому дело идёт в своём потоке, а консоль сразу ждёт следующую команду.
//!
//! Сколько уже пришло, на экране ОС показывает виджет передачи. Чем дело кончилось, говорит `get` без слов — и журнал.
use crate::{common::*, line::Console, network::FORBIDDEN, say};
use os::{
    Error, Mutex, Result,
    alloc::{format, string::String},
    download::{self, Grip, Trouble},
    files::Files,
    http::Url,
    worker::Worker,
};

static GET: Worker<(Url, String), ()> = Worker::new();
static GRIP: Grip = Grip::new();
/// Чем кончилось прошлое скачивание: готовая строка для человека.
static LAST: Mutex<String> = Mutex::new(String::new());

const USAGE: &str = "Usage: get LINK FOLDER. For example: get https://example.org/song.mp3 /usb/Music\nHow is it going: get. Stop it: get stop\n";

/// Дело кончилось, а его поток ещё держит память — отдать. Зовётся перед каждой командой.
pub fn tidy() {
    let _ = GET.take();
}

pub fn get(c: &mut Console, rest: &str) -> Result {
    let (link, rest) = word(rest);
    let folder = word(rest).0;
    match (link, folder) {
        ("", _) if GET.busy() => return Ok(say!(c, "Downloading now. Stop it: get stop\n")),
        ("", _) => {
            let last = LAST.lock().clone();
            return Ok(if last.is_empty() { say!(c, "{USAGE}") } else { say!(c, "{last}\n") });
        }
        ("stop", "") if !GET.busy() => return Ok(say!(c, "Nothing is being downloaded.\n")),
        ("stop", "") => {
            GRIP.stop();
            return Ok(say!(c, "Stopped. What has already come is removed.\n"));
        }
        _ => {}
    }
    let Some(url) = Url::parse(link) else {
        return Ok(say!(c, "\"{link}\" is not a link. It begins with https:// or http://\n"));
    };
    if folder.is_empty() {
        return Ok(say!(c, "Into which folder? For example: get {link} /usb/Music\nThe disks: files\n"));
    }
    if GET.busy() {
        return Ok(say!(c, "Another file is being downloaded now. How is it going: get. Stop it: get stop\n"));
    }
    match Files::open()?.info(folder) {
        Ok(info) if info.folder => {}
        Ok(_) => return Ok(say!(c, "{folder} is a file, not a folder.\n")),
        Err(Error::NOT_FOUND) => return Ok(say!(c, "There is no folder {folder}. The disks: files\n")),
        Err(why) => return Err(why),
    }
    GRIP.again();
    LAST.lock().clear();
    GET.start(fetch)?;
    let folder = if folder.len() > 1 { folder.trim_end_matches('/') } else { folder };
    GET.give((url, String::from(folder)));
    Ok(say!(c, "Downloading. How is it going: get. Stop it: get stop\n"))
}

fn fetch((link, folder): (Url, String), _: &dyn Fn(())) {
    let done = Files::open().map_err(Trouble::Disk).and_then(|files| download::fetch(&files, &link, &folder, &GRIP));
    let host = &link.host;
    let last = match done {
        Ok(path) => format!("Downloaded: {path}"),
        Err(Trouble::Stopped) => String::from("The last download was stopped."),
        Err(why) => format!(
            "Failed: {}.",
            match why {
                Trouble::Disk(error) => words(error).map_or_else(|| format!("the disk does not take it, error {}", error.code()), String::from),
                Trouble::Net(why) if why.barred().is_some() => String::from(FORBIDDEN),
                Trouble::Net(_) => format!("{host} does not answer"),
                Trouble::Broken => format!("the connection to {host} was lost and did not come back"),
                Trouble::Answer(404 | 410) => format!("{host} has no such file"),
                Trouble::Answer(401 | 403) => format!("{host} does not give this file without signing in"),
                Trouble::Answer(status) => format!("{host} answered {status}"),
                Trouble::Open | Trouble::Stopped => format!("{host} sends to an address that is not secure"),
            }
        ),
    };
    // Куда легло и откуда — в журнал: пользуются консолью и издалека, где виджета не видно. Самой ссылки в нём нет: в ней бывает и ключ.
    os::info!("get: {last}");
    *LAST.lock() = last;
}
