//! Долгие дела — в своём потоке: окно не замирает, пока диск читает файл, а модуль формата разбирает картинку.
use os::{
    Error,
    abi::*,
    alloc::{string::String, vec::Vec},
    files::Files,
    formats::{Formats, Text},
    picture::Picture,
    worker::Worker,
};

/// По весу и времени файла видно, что его заменили другим.
pub type Stamp = (u64, u32);

pub enum Job {
    /// Прочитать файл: картинку — в этот размер, текст — в этой кодировке (`TEXT_AUTO` — определить). `order` — который по счёту
    /// раз просят: ответ на устаревшую просьбу программа отбросит. `less` — мало памяти: можно и мельче.
    /// `known` — таким файл был, когда его читали; не изменился — читать нечего, и ответа не будет.
    Open { order: u32, path: String, encoding: u32, room: (i32, i32), under: u32, less: bool, known: Option<Stamp> },
    /// Какие ещё картинки лежат в папке этого файла.
    Folder { order: u32, path: String },
}
pub enum Done {
    Picture {
        order: u32,
        picture: Picture,
        stamp: Stamp,
    },
    Text {
        order: u32,
        text: Text,
    },
    Failed {
        order: u32,
        why: Error,
    },
    /// Картинки папки по порядку: имя и вес файла, байтов.
    Folder {
        order: u32,
        names: Vec<(String, u64)>,
    },
}
pub static WORK: Worker<Job, Done> = Worker::new();

pub fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("/", |(above, _)| if above.is_empty() { "/" } else { above })
}
pub fn name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or("")
}

/// Прочитать картинку в этот размер. Памяти не дали, а `less` разрешает взять меньше — просим три четверти, половину, четверть:
/// картинка помельче лучше, чем слова «Не хватило памяти». В окне разницу почти не видно, а для полного экрана программа
/// попросит её ещё раз (`Viewer::less`).
fn picture(path: &str, room: (i32, i32), under: u32, less: bool) -> os::Result<Picture> {
    let mut part = 4;
    loop {
        match Picture::inside(path, room.0 * part / 4, room.1 * part / 4, under) {
            Err(Error::NO_MEMORY) if less && part > 1 => part -= 1,
            done => return done,
        }
    }
}

pub fn work(job: Job, tell: &dyn Fn(Done)) {
    match job {
        Job::Open { order, path, encoding, room, under, less, known } => {
            let stamp = Files::open().and_then(|files| files.info(&path)).map_or((0, 0), |info| (info.size, info.modified));
            if known.is_some_and(|known| known == stamp || stamp == (0, 0)) {
                return;
            }
            // Что это за файл, решает служба formats — по содержимому, а не по имени.
            let read = || {
                let kind = Formats::open()?.of_file(&path)?.kind;
                Ok(match kind {
                    FORMATS_PICTURE => Done::Picture { order, picture: picture(&path, room, under, less)?, stamp },
                    FORMATS_TEXT => Done::Text { order, text: Text::open(&path, encoding)? },
                    _ => return Err(Error::NOT_FOUND), // музыку и видео показывают другие программы
                })
            };
            tell(read().unwrap_or_else(|why| Done::Failed { order, why }));
        }
        Job::Folder { order, path } => {
            // Картинки папки — по расширениям, которые знают модули форматов: заглядывать в каждый файл было бы долго.
            let list = || {
                let known: Vec<String> =
                    Formats::open()?.list()?.into_iter().filter(|format| format.kind == FORMATS_PICTURE).flat_map(|format| format.names).collect();
                let mut names: Vec<(String, u64)> =
                    Files::open()?.list(parent(&path))?.into_iter().filter(|(_, info)| !info.folder).map(|(name, info)| (name, info.size)).collect();
                names.retain(|(name, _)| name.rsplit_once('.').is_some_and(|(_, extension)| known.contains(&extension.to_lowercase())));
                names.sort_by_key(|(name, _)| name.to_lowercase());
                Ok::<_, Error>(names)
            };
            tell(Done::Folder { order, names: list().unwrap_or_default() });
        }
    }
}
