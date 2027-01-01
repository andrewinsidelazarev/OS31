//! Скачать файл по ссылке и положить в папку.
//!
//! ```ignore
//! static GRIP: Grip = Grip::new();                                    // за неё остановит дело другой поток
//! let path = download::fetch(&files, &link, "/usb/Загрузки", &GRIP)?; // где файл лежит теперь
//! ```
//! Качать — минуты, поэтому зовут это из своего потока ([`crate::worker`]). В описании модуля нужно то же, что для [`crate::http`], и `right files.write`.
//!
//! НЕДОКАЧАННОЕ ЗА ГОТОВОЕ НЕ ВЫДАЁТ СЕБЯ. Пока байты идут, файл зовётся `Песня.zip.part`; своё имя он получает, когда пришло всё. Остановили, кончилось
//! место, сервер замолчал навсегда — его больше нет.
//!
//! ОБРЫВ СВЯЗИ — НЕ КОНЕЦ. Ждём и спрашиваем сервер о том, чего ещё нет: «дай с миллионного байта» (`Range`). Но файл на сервере за это время могли заменить,
//! и две половины разных файлов вместе — это мусор. Поэтому вместе с просьбой называем примету прежнего файла (`If-Range`): сервер сверит её сам и, если файл
//! уже другой, пришлёт новый с самого начала. Не дал сервер приметы — начинаем сначала мы.
//!
//! О том, что происходит, человеку рассказывает виджет передачи: одна передача на весь файл, сколько бы раз связь ни рвалась.
use crate::{
    Error, Mutex,
    abi::{FILES_CREATE, FILES_FOR_WRITE, FILES_NEW},
    files::{File, Files},
    http::{self, Reply, Url},
    names::extension,
    net::{Net, Socket, Transfer},
};
use alloc::{format, string::String, sync::Arc, vec, vec::Vec};
use core::{
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

/// Столько сервер может молчать.
const SILENCE: Duration = Duration::from_secs(30);
/// Сколько секунд ждать после обрыва, прежде чем спросить снова. Пришёл хоть байт — считаем обрывы заново.
const PAUSES: [u32; 9] = [1, 2, 5, 10, 20, 30, 60, 120, 180];
/// Столько байтов пишем на диск за раз.
const PIECE: usize = 65536;
/// Длиннее имён не заводим: место нужно ещё папкам, где файл лежит, и нашему «.part».
const NAME_MOST: usize = 100;

/// Что помешало.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Trouble {
    /// Остановил человек.
    Stopped,
    /// Диск: мало места, только чтение, вынули.
    Disk(Error),
    /// До сервера не дошли вовсе: его нет, он молчит, или человек закрыл программе выход в сеть.
    Net(Error),
    /// Связь оборвалась и не вернулась.
    Broken,
    /// Сервер ответил не файлом: 404 — такого нет, 403 — не даёт.
    Answer(u32),
    /// Ссылка защищённая, а сервер отсылает по открытой: там файл мог бы подменить любой на пути.
    Open,
}

/// За неё скачивание останавливают.
pub struct Grip {
    stop: AtomicBool,
    line: Mutex<Option<Arc<Socket>>>,
}
impl Grip {
    #[allow(clippy::new_without_default)]
    pub const fn new() -> Grip {
        Grip { stop: AtomicBool::new(false), line: Mutex::new(None) }
    }
    /// Остановить: ожидание сервера прервётся сразу.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Release);
        if let Some(line) = &*self.line.lock() {
            line.close();
        }
    }
    /// Перед новым делом: прошлая остановка к нему не относится.
    pub fn again(&self) {
        self.stop.store(false, Ordering::Release);
    }
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }
    fn hold(&self, line: &Arc<Socket>) {
        *self.line.lock() = Some(line.clone());
        if self.stopped() {
            line.close(); // остановили в тот самый миг, когда соединение появилось
        }
    }
}

/// То, что уже лежит на диске.
struct Part<'a> {
    file: File<'a>,
    /// Имя, под которым файл встанет на место, и путь, под которым лежит сейчас.
    name: String,
    path: String,
    done: u64,
    /// Весь размер, если сервер его назвал.
    total: Option<u64>,
    /// Примета файла на сервере.
    mark: Option<String>,
    told: Option<Transfer>,
}

/// Скачать `link` в папку `folder`. Ответ — путь готового файла: имя ему дал сервер, а если такое уже есть, к нему добавлено число.
pub fn fetch(files: &Files, link: &Url, folder: &str, grip: &Grip) -> core::result::Result<String, Trouble> {
    let mut part: Option<Part> = None;
    let got = whole(files, link, folder, grip, &mut part);
    *grip.line.lock() = None;
    let Some(part) = part else { return got.and(Err(Trouble::Broken)) };
    let Part { file, name, path, told, .. } = part;
    let done = got.and_then(|_| {
        file.close().map_err(Trouble::Disk)?;
        // Пока качали, такое имя могли занять.
        let place = vacant(folder, &name, |path| files.info_itself(path).is_ok());
        files.patiently(|| files.rename(&path, &place)).map_err(Trouble::Disk)?;
        Ok(place)
    });
    if done.is_err() {
        let _ = files.patiently(|| files.remove(&path));
    }
    if let Some(told) = told {
        if done == Err(Trouble::Stopped) { told.forget() } else { told.end(done.is_ok()) }
    }
    done
}
fn whole<'a>(files: &'a Files, link: &Url, folder: &str, grip: &Grip, part: &mut Option<Part<'a>>) -> core::result::Result<String, Trouble> {
    let mut misses = 0;
    loop {
        let before = part.as_ref().map(|part| part.done);
        let trouble = match attempt(files, link, folder, grip, part) {
            Ok(()) => return Ok(String::new()),
            Err(trouble) => trouble,
        };
        if grip.stopped() {
            return Err(Trouble::Stopped);
        }
        // Сервер нам ещё ни разу не ответил — дело не в обрыве: пусть человек проверит ссылку.
        let Some(part) = part.as_mut() else { return Err(trouble) };
        let Trouble::Net(why) = trouble else { return Err(trouble) };
        if !matches!(why, Error::IO | Error::TIMEOUT | Error::RESTARTED | Error::ABSENT | Error::STOPPED | Error::NOT_FOUND) {
            return Err(trouble); // выход в сеть закрыл человек
        }
        if before.is_none_or(|before| part.done > before) {
            misses = 0;
        }
        let Some(&pause) = PAUSES.get(misses) else { return Err(Trouble::Broken) };
        misses += 1;
        // Ждём понемногу: человек может остановить, а виджет передачи без вестей решил бы, что рассказывать уже некому.
        for _ in 0..pause * 4 {
            if grip.stopped() {
                return Err(Trouble::Stopped);
            }
            part.told.iter_mut().for_each(|told| told.moved(0));
            crate::sleep(Duration::from_millis(250));
        }
    }
}
/// Одно соединение: сколько с него пришло, то и записано.
fn attempt<'a>(files: &'a Files, link: &Url, folder: &str, grip: &Grip, part: &mut Option<Part<'a>>) -> core::result::Result<(), Trouble> {
    let known = part.as_ref().and_then(|part| Some((format!("bytes={}-", part.done), part.mark.clone()?)).filter(|_| part.done > 0));
    let more: Vec<(&str, &str)> = known.iter().flat_map(|(from, mark)| [("Range", from.as_str()), ("If-Range", mark.as_str())]).collect();
    let mut reply = http::get(link, &more, SILENCE, |line| grip.hold(line)).map_err(Trouble::Net)?;
    reply.quiet(); // о скачивании расскажем сами
    if link.secure && !reply.url.secure {
        return Err(Trouble::Open);
    }
    match reply.status {
        200 | 206 => {}
        // Сервер перегружен или его перезапускают: это тоже обрыв, если файл уже шёл.
        408 | 429 | 500..=599 if part.is_some() => return Err(Trouble::Net(Error::IO)),
        // «Такого места в файле нет»: просили дальше конца — значит, файл там уже другой.
        416 if part.is_some() => {
            part.iter_mut().for_each(|part| part.mark = None);
            return Err(Trouble::Net(Error::IO));
        }
        status => return Err(Trouble::Answer(status)),
    }
    let from = if reply.status == 206 { begins(&reply).ok_or(Trouble::Answer(206))? } else { 0 };
    let total = reply.length().map(|left| from + left);
    if part.is_none() {
        *part = Some(begin(files, &reply, folder, total)?);
    }
    let Some(part) = part.as_mut() else { return Err(Trouble::Broken) };
    if reply.status == 206 && from != part.done {
        return Err(Trouble::Answer(206)); // прислали не то место, о котором просили
    }
    if part.done != from {
        part.file.resize(0).map_err(Trouble::Disk)?;
        part.done = 0;
    }
    (part.total, part.mark) = (total, mark(&reply));
    if let Some(told) = &mut part.told {
        told.total(total.unwrap_or(0));
        told.already(from);
    }
    crate::spare(PIECE).map_err(Trouble::Disk)?;
    let mut room = vec![0; PIECE];
    loop {
        let mut have = 0;
        let end = loop {
            match reply.read(&mut room[have..], SILENCE) {
                Ok(0) => break Ok(true),
                Ok(got) => {
                    have += got;
                    part.told.iter_mut().for_each(|told| told.moved(got as u64));
                    if have == room.len() {
                        break Ok(false);
                    }
                }
                Err(why) => break Err(why),
            }
        };
        // Оборвалось — но то, что пришло, наше.
        part.file.write_at(part.done, &room[..have]).map_err(Trouble::Disk)?;
        part.done += have as u64;
        if grip.stopped() {
            return Err(Trouble::Stopped);
        }
        if end.map_err(Trouble::Net)? {
            return Ok(());
        }
    }
}
/// Сервер ответил в первый раз: как назвать файл и есть ли для него место.
fn begin<'a>(files: &'a Files, reply: &Reply, folder: &str, total: Option<u64>) -> core::result::Result<Part<'a>, Trouble> {
    if let Some(total) = total
        && let Ok((_, free)) = files.space(folder)
        && total.div_ceil(1024) > u64::from(free)
    {
        return Err(Trouble::Disk(Error::NO_SPACE));
    }
    let name = decent(&reply.file_name(), &reply.header("content-type").unwrap_or_default(), &reply.url.host);
    // Имя свободно и само, и вместе с «.part»: рядом могут качать другой файл с тем же именем.
    let (place, path, file) = loop {
        let place = vacant(folder, &name, |path| files.info_itself(path).is_ok() || files.info_itself(&format!("{path}.part")).is_ok());
        let path = format!("{place}.part");
        match files.file(&path, FILES_FOR_WRITE | FILES_CREATE | FILES_NEW) {
            Err(Error::EXISTS) => {} // заняли, пока мы смотрели: ищем дальше
            file => break (place, path, file.map_err(Trouble::Disk)?),
        }
    };
    let name: String = crate::names::name(&place).into();
    let told = Net::open().ok().map(|net| {
        let mut told = Transfer::new(&net, true, reply.peer(), &name, total.unwrap_or(0));
        told.host(&reply.url.host);
        told
    });
    Ok(Part { file, name, path, done: 0, total, mark: None, told })
}
/// С какого места файла начинается ответ: `Content-Range: bytes 1000-4999/5000`.
fn begins(reply: &Reply) -> Option<u64> {
    let line = reply.header("content-range")?;
    line.trim().strip_prefix("bytes")?.trim_start().split('-').next()?.trim().parse().ok()
}
/// Примета файла: метка (`ETag`) или время, когда его меняли. Метка с «W/» значит «примерно такой же» — для сборки из половин не годится.
fn mark(reply: &Reply) -> Option<String> {
    let tag = reply.header("etag").filter(|tag| !tag.is_empty() && !tag.starts_with("W/"));
    tag.or_else(|| reply.header("last-modified").filter(|time| !time.is_empty()))
}

/// Имя, которое примет любой диск. Нет имени — зовём файл по серверу, нет расширения — подскажет вид содержимого.
pub fn decent(name: &str, kind: &str, host: &str) -> String {
    let plain: String = name.chars().map(|sign| if sign.is_control() || "\\/:*?\"<>|".contains(sign) { '_' } else { sign }).collect();
    let plain = plain.trim().trim_end_matches(['.', ' ']);
    let plain = if plain.is_empty() { host } else { plain };
    let kind = kind.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    let tail = match kind.as_str() {
        _ if !name.is_empty() && !extension(plain).is_empty() => "",
        "text/html" | "application/xhtml+xml" => "html",
        "text/plain" => "txt",
        "application/zip" => "zip",
        "application/pdf" => "pdf",
        "image/jpeg" => "jpg",
        "image/png" => "png",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/svg+xml" => "svg",
        "audio/mpeg" => "mp3",
        "audio/ogg" | "application/ogg" => "ogg",
        "audio/flac" => "flac",
        "audio/mp4" => "m4a",
        "audio/x-wav" | "audio/wav" => "wav",
        _ => "",
    };
    let whole = if tail.is_empty() { plain.into() } else { format!("{plain}.{tail}") };
    // Длинное имя укорачиваем в середине: расширение остаётся.
    let (stem, tail) = parts(&whole);
    if whole.len() <= NAME_MOST { whole } else { format!("{}{tail}", stem[..stem.floor_char_boundary(NAME_MOST.saturating_sub(tail.len()))].trim_end()) }
}
/// «Песня.pt3» → «Песня» и «.pt3». Хвост длиннее шестнадцати байтов — это не расширение.
fn parts(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(dot) if dot > 0 && name.len() - dot <= 16 => name.split_at(dot),
        _ => (name, ""),
    }
}
/// Первое свободное имя в папке: «Песня.pt3», «Песня (2).pt3»…
fn vacant(folder: &str, name: &str, taken: impl Fn(&str) -> bool) -> String {
    let (stem, tail) = parts(name);
    let folder = folder.trim_end_matches('/');
    let mut path = format!("{folder}/{name}");
    for number in 2.. {
        if !taken(&path) {
            break;
        }
        path = format!("{folder}/{stem} ({number}){tail}");
    }
    path
}
