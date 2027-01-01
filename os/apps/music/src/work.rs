//! Долгие дела — в своих потоках: окно не замирает, пока диск ищет файлы. Потоков несколько, чтобы дела не ждали друг друга: `WORK` — то, чего человек
//! ждёт сейчас; `ART` — обложка: диска ей чаще всего не нужно, и ждать, пока он покажет папку, она не должна; `FAR` — обложка из сети: её ищут
//! секунды, и только если своей у песни нет; `SHELF` — поиск в библиотеке; `LOOK` — подписи и миниатюры строк, их много, и они могут
//! подождать. Последний, `CARDS`, почти всегда спит: карты в Evo ищут один раз, но секунд десять.
use crate::{
    depth,
    queue::{Fresh, Tags, recorded},
};
use core::sync::atomic::{AtomicU32, Ordering};
use os::{
    Error, Mutex, Result,
    abi::*,
    alloc::{collections::BTreeSet, format, string::String, sync::Arc, vec::Vec},
    files::Files,
    formats::Formats,
    library::{Library, List, Row, Wish},
    music::{self, From, Song, artwork},
    names::{extension, natural, parent},
    net::Net,
    picture::Picture,
    playlist,
    sound::{self, EvoCards},
    worker::Worker,
};

pub enum Job {
    /// Какие ещё песни лежат в папке этого файла.
    Folder(String),
    /// Песни, которые записаны в этом файле-списке: `.m3u`, `.pls`. `all` — они заменят очередь.
    /// `turn` — который по счёту это выбор человека: пока список читают, он мог включить другое.
    List { path: String, play: bool, all: bool, turn: u32 },
    /// Все песни из этих строк библиотеки. `all` — весь список, и он заменит очередь.
    Songs { wishes: Vec<Wish>, play: bool, all: bool, turn: u32 },
    /// Файлы из буфера обмена.
    Paste(Vec<String>),
}
pub enum Done {
    /// `path` — о какой песне спрашивали, `real` — где она на самом деле: открыть могли и с диска библиотеки, где лежат ссылки.
    Folder {
        path: String,
        real: String,
        songs: Vec<String>,
    },
    Songs {
        songs: Vec<Fresh>,
        play: bool,
        all: bool,
        turn: u32,
    },
}
pub enum Art {
    /// Обложка: файл картинки из песни или, если его нет, картинка из её папки. `rim` — цвет вокруг круглых углов, `order` — которая по
    /// счёту просьба: ответ на устаревшую отбросят.
    Cover { order: u32, data: Option<Arc<Vec<u8>>>, path: String, side: i32, rim: u32 },
    /// Пластинка в конверте вместо обложки — для светлой темы: сторона и цвет за круглыми углами.
    Record { side: i32, corner: u32 },
    /// Та же обложка маленькой, без круглых углов: для виджета на столе. `face` — для какой песни (`Music::face`).
    Badge { face: u32, data: Option<Arc<Vec<u8>>>, path: String },
}
pub enum Drawn {
    Cover { order: u32, picture: Option<Picture> },
    Record(Option<Picture>),
    Badge { face: u32, picture: Option<Picture> },
}
/// Обложка из сети: адрес, который назвала станция, а не назвала — исполнитель и название. Не нашлась — ответа не будет.
pub struct Far {
    pub face: u32,
    pub art: String,
    pub names: Option<(String, String)>,
    pub want: Want,
}
pub enum Want {
    Cover { order: u32, side: i32, rim: u32 },
    Badge,
}
/// Какая песня сейчас: искать обложку для прежней уже незачем.
pub static FACE: AtomicU32 = AtomicU32::new(0);
/// Поиск в библиотеке. `order` — который по счёту: ответ на устаревшую просьбу отбросят. `near` — какая строка была наверху или выбрана: её
/// ищем в новом списке, чтобы он не прыгал под рукой.
pub struct Find {
    pub order: u32,
    pub wish: Wish,
    pub near: Option<(usize, String)>,
}
pub struct Found {
    pub order: u32,
    pub list: Result<List>,
    /// На каком месте строка `near` теперь.
    pub near: Option<usize>,
    pub state: os::library::State,
}
pub enum Look {
    Tags {
        id: u32,
        path: String,
    },
    Thumb {
        path: String,
        side: i32,
        paper: u32,
    },
    /// Песня не играет: узнать почему. `ready` — какие диски были готовы, когда спрашивали в прошлый раз: те же и сейчас — ответа не будет, ничего
    /// не изменилось. `sounded` — песня уже звучала.
    Why {
        id: u32,
        path: String,
        why: Error,
        sounded: bool,
        ready: Option<String>,
        /// Чего не хватило в прошлый раз, если это звуки: `fault.rom`, `fault.bank`.
        lacks: &'static str,
    },
}
pub enum Seen {
    Tags {
        id: u32,
        tags: Option<Tags>,
    },
    Thumb {
        path: String,
        picture: Option<Picture>,
    },
    /// `back` — всё, чего песне не хватало, на месте: можно пробовать ещё раз. `cards` — какие карты Evo её сыграли бы.
    Why {
        id: u32,
        key: &'static str,
        ready: String,
        back: bool,
        cards: u32,
    },
}
pub static WORK: Worker<Job, Done> = Worker::new();
pub static ART: Worker<Art, Drawn> = Worker::new();
pub static FAR: Worker<Far, Drawn> = Worker::new();
pub static SHELF: Worker<Find, Found> = Worker::new();
pub static LOOK: Worker<Look, Seen> = Worker::new();
/// Какие звуковые карты стоят в Evo. Ответ `None` — она не на связи.
pub static CARDS: Worker<(), Option<EvoCards>> = Worker::new();

pub fn cards(_: (), tell: &dyn Fn(Option<EvoCards>)) {
    tell(sound::cards().ok());
}

/// Расширения музыки, которые знают модули форматов. Заглядывать в каждый файл папки было бы долго.
fn known() -> Result<BTreeSet<String>> {
    Ok(Formats::open()?.list()?.into_iter().filter(|format| format.kind == FORMATS_SOUND).flat_map(|format| format.names).collect())
}
/// Песни папки по порядку.
fn songs(folder: &str) -> Result<Vec<String>> {
    let (known, files) = (known()?, Files::open()?);
    let mut names: Vec<(String, String)> = files
        .list(folder)?
        .into_iter()
        .filter(|(name, info)| !info.folder && known.contains(&extension(name).to_lowercase()))
        .map(|(name, _)| (name.to_lowercase(), name))
        .collect();
    // На диске библиотеки порядок уже есть: в «Недавних» новые — первыми. Но лежат там ссылки, и имена у них сегодняшние: запоминаем,
    // где песня на самом деле.
    let shelf = files.on_shelf(folder);
    if !shelf {
        names.sort_by(|a, b| natural(&a.0, &b.0));
    }
    let whole = |name: String| format!("{}/{name}", folder.trim_end_matches('/'));
    Ok(names.into_iter().map(|(_, name)| whole(name)).map(|path| if shelf { files.real(&path).unwrap_or(path) } else { path }).collect())
}
pub fn fresh(row: &Row) -> Fresh {
    let tags = (!row.unread).then(|| Tags { title: row.title.clone(), artist: row.artist.clone(), length: row.length, cards: None });
    Fresh { path: row.path.clone(), tags }
}
fn plain(path: String) -> Fresh {
    Fresh { path, tags: None }
}
/// Станции, адреса которых есть в этом тексте.
pub fn stations(text: &str) -> Vec<Fresh> {
    text.split_whitespace().filter(|word| playlist::is_web(word)).map(|word| Fresh { path: word.into(), tags: Some(Tags::default()) }).collect()
}
/// Песни файла-списка с названиями, какие в нём записаны. Подписи файлов прочитаются потом из них самих: они вернее. Длину файла поэтому не берём
/// (без неё очередь знает, что в файл ещё не заглядывали), а у песни из интернета, кроме записанного в списке, ничего нет.
fn listed(path: &str) -> Result<Vec<Fresh>> {
    let song = |entry: playlist::Entry| {
        let web = playlist::is_web(&entry.place);
        let tags = (web || !entry.title.is_empty()).then(|| Tags { title: entry.title, length: if web { entry.length } else { 0 }, ..Tags::default() });
        Fresh { path: entry.place, tags }
    };
    Ok(playlist::read(path)?.into_iter().map(song).collect())
}
/// То же среди других песен: список, который не прочитался, остальным не помеха, но и не пропадает молча — встаёт в очередь сам, с причиной.
fn told(path: &str) -> Vec<Fresh> {
    listed(path).unwrap_or_else(|_| Vec::from([plain(path.into())]))
}

pub fn work(job: Job, tell: &dyn Fn(Done)) {
    match job {
        Job::Folder(path) => {
            let songs = songs(parent(&path)).unwrap_or_default();
            let real = Files::open().map_or_else(|_| path.clone(), |files| files.from_shelf(path.clone()));
            tell(Done::Folder { path, real, songs })
        }
        Job::List { path, play, all, turn } => {
            let mut songs = listed(&path).unwrap_or_default();
            if songs.is_empty() {
                songs.push(plain(path)); // в очередь встаёт сам список: он не сыграет, и человек увидит почему
            }
            tell(Done::Songs { songs, play, all, turn });
        }
        Job::Songs { wishes, play, all, turn } => {
            let gather = || {
                let library = Library::open()?;
                let mut songs: Vec<Fresh> = Vec::new();
                // Просят и песни, и списки: песня, которая есть и там и там, встаёт в очередь один раз. Просят одни списки — играют, как записаны.
                let mut known: Option<BTreeSet<String>> = None;
                for wish in &wishes {
                    for row in library.find(wish)?.all()? {
                        if row.kind == LIBRARY_PLAYLISTS {
                            let known = known.get_or_insert_with(|| songs.iter().map(|song| song.path.to_lowercase()).collect());
                            songs.extend(told(&row.path).into_iter().filter(|song| known.is_empty() || known.insert(song.path.to_lowercase())));
                        } else {
                            songs.push(fresh(&row));
                        }
                    }
                }
                Ok::<_, Error>(songs)
            };
            tell(Done::Songs { songs: gather().unwrap_or_default(), play, all, turn });
        }
        Job::Paste(paths) => {
            let gather = || {
                let (files, known, mut all) = (Files::open()?, known()?, Vec::new());
                for path in paths {
                    // Чего нет или что не прочиталось, встаёт в очередь само: человек увидит, что именно, а остальное добавится.
                    if files.info(&path).is_ok_and(|info| info.folder) {
                        all.extend(songs(&path)?.into_iter().map(plain));
                    } else if playlist::is_list(&path) {
                        all.extend(told(&path));
                    } else if known.contains(&extension(&path).to_lowercase()) {
                        all.push(plain(path));
                    }
                }
                Ok::<_, Error>(all)
            };
            tell(Done::Songs { songs: gather().unwrap_or_default(), play: false, all: false, turn: 0 });
        }
    }
}

pub fn find(job: Find, tell: &dyn Fn(Found)) {
    let look = || {
        let library = Library::open()?;
        let list = library.find(&job.wish)?;
        let state = library.state(LIBRARY_MUSIC).unwrap_or_default();
        // Пока диски обходятся, список растёт. Прежняя строка ушла недалеко: ищем её вокруг старого места всё шире.
        let near = job.near.as_ref().and_then(|(at, key)| {
            let (from, end) = (at.saturating_sub(64), (at + 1024).min(list.count));
            let mut row = from;
            while row < end {
                let rows = list.rows(row, 32768).ok().filter(|rows| !rows.is_empty())?;
                if let Some(found) = rows.iter().position(|one| *key == one.key || *key == one.path) {
                    return Some(row + found);
                }
                row += rows.len();
            }
            None
        });
        Ok((list, near, state))
    };
    tell(match look() {
        Ok((list, near, state)) => Found { order: job.order, list: Ok(list), near, state },
        Err(why) => Found { order: job.order, list: Err(why), near: None, state: Default::default() },
    });
}

pub fn look(job: Look, tell: &dyn Fn(Seen)) {
    tell(match job {
        Look::Tags { id, path } => {
            let tags =
                music::about(&path).ok().map(|about| Tags { title: about.title, artist: about.artist, length: about.length / 1000, cards: Some(about.cards) });
            Seen::Tags { id, tags }
        }
        Look::Thumb { path, side, paper } => {
            let own = || {
                let song = Song::open(&From::File(path.clone()), None).ok().filter(|song| song.about.picture > 0)?;
                Picture::from_data(&song.picture().ok()?, side, side, true, paper).ok()
            };
            // Открыть песню MOD — значит прочитать её целиком, а обложек в таких не бывает.
            let mut picture = recorded(&path).then(own).flatten().or_else(|| beside(&path, side, paper));
            if let Some(picture) = &mut picture {
                picture.round(5, paper);
            }
            Seen::Thumb { path, picture }
        }
        Look::Why { id, path, why, .. } if playlist::is_web(&path) => {
            let online = Net::open().ok().and_then(|net| net.link(0)).is_some_and(|link| link.flags & NET_ONLINE != 0);
            let key = match why {
                _ if why.barred().is_some() => "fault.barred",
                Error::NOT_FOUND => "fault.nowhere",
                Error::DENIED => "fault.denied",
                _ if !online => "fault.net",
                Error::IO | Error::TIMEOUT | Error::STOPPED => "fault.silent",
                Error::NO_MEMORY | Error::TOO_BIG => "fault.memory",
                Error::BAD_MODULE => "fault.module",
                // Модулю не нашлось его звуков: музыке OPL4 — ПЗУ, а MIDI — банка.
                Error::NO_MEDIA if ["mwm", "mfm", "vgm", "vgz"].contains(&extension(&path).to_lowercase().as_str()) => "fault.rom",
                Error::NO_MEDIA => "fault.bank",
                _ => "fault.format",
            };
            Seen::Why { id, key, ready: String::new(), back: false, cards: 0 }
        }
        Look::Why { id, path, why, sounded, ready, lacks } => {
            let disks: Vec<String> = Files::open().and_then(|files| files.disks()).unwrap_or_default().into_iter().map(|volume| volume.name).collect();
            let now = disks.join(" ");
            // Не хватало звуков — они могли появиться и на том же диске: файл положил человек или скачала ОС.
            let come = match lacks {
                "fault.rom" => sounds("yrw801.rom"),
                "fault.bank" => sounds(".sf2"),
                _ => false,
            };
            if !come && ready.as_ref() == Some(&now) {
                return;
            }
            // Файла нет — диск вынули или файл убрали. Файл на месте — дело в нём самом или в том, что формат ОС не знаком.
            let there = Files::open().and_then(|files| files.info(&path));
            let here = |disk: &str| disks.iter().any(|one| one == disk) || Files::open().is_ok_and(|files| files.on_shelf(&path));
            let (mut back, mut cards) = (false, 0);
            let key = match there {
                Err(_) if !here(path.split('/').nth(1).unwrap_or("")) => "fault.disk",
                Err(Error::NOT_FOUND) => "fault.gone",
                Err(_) => "fault.read",
                Ok(_) if playlist::is_list(&path) => "fault.list",
                // Так отвечают двое: диск, который пропал посреди песни, — а сейчас он снова здесь, — и модуль, которому не нашлось его звуков:
                // MIDI — банка, OPL4 — ПЗУ или набора, который лежит рядом с песней.
                Ok(_) if why == Error::NO_MEDIA => {
                    let about = music::about(&path).unwrap_or_default();
                    cards = about.cards;
                    let rom = || sounds("yrw801.rom");
                    // Песня со своим набором карте не по силам. Набор рядом есть, а играть нечем — значит, это чужой набор или не хватает ПЗУ.
                    let kit = about.format == "mwm" && cards == 0 && (rom() || !Files::open().is_ok_and(|files| holds(&files, parent(&path), ".mwk")));
                    let (key, here) = match about.format.as_str() {
                        _ if cards & EVO_CARD_MIDI != 0 => ("fault.bank", sounds(".sf2")),
                        _ if kit => ("fault.kit", false),
                        "mwm" | "mfm" | "vgm" => ("fault.rom", rom()),
                        _ => ("fault.read", true),
                    };
                    back = here;
                    key
                }
                // В прошлый раз не было самого диска, или песня уже звучала, а потом не прочиталась: ошибка была о диске, а не о песне.
                Ok(_) if ready.is_some() || sounded && matches!(why, Error::NOT_FOUND | Error::ABSENT | Error::IO | Error::TIMEOUT) => {
                    back = true;
                    "fault.read"
                }
                Ok(_) if matches!(why, Error::IO | Error::TIMEOUT) => "fault.read",
                Ok(_) if matches!(why, Error::NOT_FOUND | Error::ABSENT) => "fault.format",
                Ok(_) if matches!(why, Error::NO_MEMORY | Error::TOO_BIG) => "fault.memory",
                Ok(_) if why == Error::BAD_MODULE => "fault.module",
                Ok(_) => "fault.broken",
            };
            // Диск числится готовым, а не читается: ждать, пока изменится список дисков, нельзя — он может и не измениться.
            Seen::Why { id, key, ready: if key == "fault.read" { "?".into() } else { now }, back, cards }
        }
    });
}

/// Есть ли на каком-нибудь диске в папке для банков файл, имя которого кончается так.
fn sounds(end: &str) -> bool {
    let Ok(files) = Files::open() else { return false };
    files.system_folders("SOUNDFONTS").iter().any(|folder| holds(&files, folder, end))
}
fn holds(files: &Files, folder: &str, end: &str) -> bool {
    files.list(folder).is_ok_and(|all| all.iter().any(|(name, info)| !info.folder && name.to_ascii_lowercase().ends_with(end)))
}

/// Обложка песни: из неё самой, а нет — картинка из её папки. `under` — цвет под прозрачным.
pub fn art(art: Art, tell: &dyn Fn(Drawn)) {
    tell(match art {
        Art::Cover { order, data, path, side, rim } => Drawn::Cover { order, picture: cover(data, &path, side, rim).map(|picture| rounded(picture, rim)) },
        Art::Record { side, corner } => Drawn::Record(depth::record(side, corner).ok()),
        Art::Badge { face, data, path } => Drawn::Badge { face, picture: cover(data, &path, SHELL_COVER_SIDE as i32, 0) },
    });
}
fn rounded(mut picture: Picture, rim: u32) -> Picture {
    picture.round(8, rim);
    picture
}
pub fn far(far: Far, tell: &dyn Fn(Drawn)) {
    /// Что искали в последний раз и что нашли: обложка нужна и окну, и виджету, и снова — при другом размере окна или другой теме.
    static LAST: Mutex<Option<(String, Option<Arc<Vec<u8>>>)>> = Mutex::new(None);
    if far.face != FACE.load(Ordering::Acquire) {
        return;
    }
    let (artist, title) = far.names.unwrap_or_default();
    let key = format!("{}\n{artist}\n{title}", far.art);
    let known = LAST.lock().as_ref().filter(|(last, _)| *last == key).map(|(_, found)| found.clone());
    let found = known.unwrap_or_else(|| {
        let named = if far.art.is_empty() { Err(Error::NOT_FOUND) } else { artwork::fetch(&far.art) };
        let found = named.or_else(|_| artwork::find(&artist, &title));
        // До справочника не дошли — в другой раз спросим снова; записи в нём нет — спрашивать больше незачем.
        let sure = matches!(found, Ok(_) | Err(Error::NOT_FOUND));
        let found = found.ok().map(Arc::new);
        if sure {
            *LAST.lock() = Some((key, found.clone()));
        }
        found
    });
    let Some(data) = found else { return };
    let made = |side, under| Picture::from_data(&data, side, side, true, under).ok();
    match far.want {
        Want::Cover { order, side, rim } => made(side, rim).into_iter().for_each(|picture| tell(Drawn::Cover { order, picture: Some(rounded(picture, rim)) })),
        Want::Badge => made(SHELL_COVER_SIDE as i32, 0).into_iter().for_each(|picture| tell(Drawn::Badge { face: far.face, picture: Some(picture) })),
    }
}
fn cover(data: Option<Arc<Vec<u8>>>, path: &str, side: i32, under: u32) -> Option<Picture> {
    let own = data.and_then(|data| Picture::from_data(&data, side, side, true, under).ok());
    own.or_else(|| if playlist::is_web(path) { None } else { beside(path, side, under) })
}
/// Картинка рядом с песней: многие кладут обложку альбома файлом в его папку.
fn beside(path: &str, side: i32, under: u32) -> Option<Picture> {
    /// Последняя папка и что в ней нашлось: у песен одного альбома она одна, и искать двенадцать раз незачем.
    static LAST: Mutex<Option<(String, Option<String>)>> = Mutex::new(None);
    let path = &Files::open().ok()?.from_shelf(path.into()); // картинка лежит рядом с самой песней, а не со ссылкой на неё
    let folder = parent(path);
    let known = LAST.lock().as_ref().filter(|(last, _)| last == folder).map(|(_, found)| found.clone());
    let found = match known {
        Some(found) => found,
        None => {
            let names = ["cover", "folder", "front", "album", "albumart"];
            let mut best: Option<(usize, String)> = None;
            let _ = Files::open().ok()?.each(folder, |name, info| {
                let low = name.to_lowercase();
                let Some((stem, tail)) = low.rsplit_once('.') else { return };
                let rank = names.iter().position(|known| *known == stem).filter(|_| !info.folder && ["jpg", "jpeg", "png", "webp"].contains(&tail));
                if let Some(rank) = rank.filter(|rank| best.as_ref().is_none_or(|(old, _)| rank < old)) {
                    best = Some((rank, format!("{folder}/{name}")));
                }
            });
            let found = best.map(|(_, path)| path);
            *LAST.lock() = Some((folder.into(), found.clone()));
            found
        }
    };
    Picture::cover(&found?, side, side, under).ok()
}
