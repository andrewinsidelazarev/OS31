//! Диски и файлы для окон «Открыть» и «Сохранить как»: что где лежит и как это назвать.
//!
//! ОТДЕЛЬНЫЙ ПОТОК. Папка на карте Evo читается и секунду, и дольше. Если ждать её в главном потоке, окно всё это время
//! не отвечало бы ни на клавиши, ни на мышь. Поэтому диски спрашивает рабочий поток (`DISKS`), а окно забирает готовое.
//!
//! НАЗВАНИЯ дисков — те же, что в «Файлах» и на рабочем столе ОС (`modules/common/places.rs` в исходниках OS31): человек
//! не должен гадать, что «Карта Evo» там и здесь — одно и то же.
use os::{
    Error, Result,
    abi::*,
    alloc::{format, string::String, vec::Vec},
    evo::Evo,
    files::{Files, Info, Volume},
    icons::{self, Icon},
    words::Words,
    worker::Worker,
};

/// Дело для рабочего потока.
pub enum Job {
    /// Какие есть диски.
    Disks,
    /// Что лежит в папке.
    List(String),
    /// Создать папку.
    Make(String),
}
pub enum Done {
    /// Диски и с какого из своих загрузилась Evo: он зовётся `/evo`.
    Disks(Vec<Volume>, u32),
    Listed(String, Result<Vec<Item>>),
    Made(String, Result),
}
pub static DISKS: Worker<Job, Done> = Worker::new();

#[derive(Clone)]
pub struct Item {
    pub name: String,
    pub info: Info,
}

pub fn work(job: Job, tell: &dyn Fn(Done)) {
    let files = Files::open();
    let with = |work: &dyn Fn(&Files) -> Result<Vec<Item>>| files.as_ref().map_err(|why| *why).and_then(work);
    tell(match job {
        Job::Disks => {
            let found = files.as_ref().ok().and_then(|files| files.volumes().ok()).unwrap_or_default();
            Done::Disks(found, Evo::open().map_or(EVO_SD, |evo| evo.session().boot_device))
        }
        Job::List(path) => {
            let found = with(&|files| list(files, &path));
            Done::Listed(path, found)
        }
        Job::Make(path) => {
            let made = with(&|files| files.create_folder(&path).map(|()| Vec::new())).map(drop);
            Done::Made(path, made)
        }
    });
}
/// Содержимое папки: сначала папки, потом файлы, по алфавиту; спрятанного нет — как в «Файлах».
fn list(files: &Files, path: &str) -> Result<Vec<Item>> {
    let shelf = on_shelf(path);
    let mut found: Vec<Item> = Vec::new();
    for (name, info) in files.list(path)? {
        if name.starts_with('.') || info.marks & (FILES_HIDDEN | FILES_SYSTEM) != 0 {
            continue;
        }
        // Ссылка показывается тем, на что она ведёт. На полке «Документы» ссылка — каждый файл, и спрашивать о тысяче
        // по одному долго: там сойдёт и сама ссылка, без размера.
        let info = if info.link && !shelf { files.info(&format!("{path}/{name}")) } else { Ok(info) };
        if let Ok(info) = info {
            found.push(Item { name, info });
        }
    }
    if !shelf {
        found.sort_by_cached_key(|item| (!item.info.folder, item.name.to_lowercase()));
    }
    Ok(found)
}
/// Полка «Документы»: не диск, а список документов со всех дисков, его ведёт служба `library`.
pub fn on_shelf(path: &str) -> bool {
    path == "/documents" || path.starts_with("/documents/")
}

/// Диск в левой половине окна.
#[derive(Clone, PartialEq)]
pub struct Disk {
    /// `/evo`
    pub path: String,
    pub title: String,
    /// Писать на него нельзя.
    pub locked: bool,
}
/// Диски, которые можно показать человеку. `saving` — выбираем, куда сохранить: полка для этого не годится.
pub fn disks(words: &Words, volumes: &[Volume], boot: u32, saving: bool) -> Vec<Disk> {
    let real = volumes.iter().filter(|one| one.state == FILES_VOLUME_READY && !one.shelf && one.name != "sys");
    let shelf = volumes.iter().filter(|one| one.state == FILES_VOLUME_READY && one.shelf && one.name == "documents" && !saving);
    real.chain(shelf).map(|one| Disk { path: format!("/{}", one.name), title: title(words, one, boot), locked: one.read_only }).collect()
}
/// `/evo-nemo1-p2` — это второй раздел диска `evo-nemo1`.
fn part(name: &str) -> (&str, Option<&str>) {
    match name.rsplit_once("-p") {
        Some((disk, part)) if part.parse::<u32>().is_ok() => (disk, Some(part)),
        _ => (name, None),
    }
}
fn title(words: &Words, volume: &Volume, boot: u32) -> String {
    let (disk, part) = part(&volume.name);
    let device = match disk {
        "evo" => Some(boot),
        "evo-sd1" => Some(EVO_SD),
        "evo-sd2" => Some(EVO_SD2),
        "evo-nemo1" => Some(EVO_NEMO_MASTER),
        "evo-nemo2" => Some(EVO_NEMO_SLAVE),
        "evo-smuc1" => Some(EVO_SMUC_MASTER),
        "evo-smuc2" => Some(EVO_SMUC_SLAVE),
        _ => None,
    };
    let title: String = match (disk, device) {
        ("tang", _) => words.say("disk.tang").into(),
        ("documents", _) => words.say("disk.documents").into(),
        (_, Some(EVO_NEMO_MASTER)) => "Nemo HDD Master".into(),
        (_, Some(EVO_NEMO_SLAVE)) => "Nemo HDD Slave".into(),
        (_, Some(EVO_SMUC_MASTER)) => "SMUC HDD Master".into(),
        (_, Some(EVO_SMUC_SLAVE)) => "SMUC HDD Slave".into(),
        (_, Some(EVO_SD2)) => format!("{} 2", words.say("disk.evo")),
        (_, Some(_)) => words.say("disk.evo").into(),
        _ if !volume.label.is_empty() => volume.label.clone(), // флешка: её знают по метке
        _ => disk.into(),
    };
    match part {
        Some(part) => format!("{title}, {} {part}", words.say("disk.part")),
        None => title,
    }
}
pub fn icon(path: &str) -> Icon {
    let disk = part(path.trim_start_matches('/')).0;
    match disk {
        "documents" => icons::TEXT,
        _ if disk.starts_with("usb") => icons::USB,
        _ if disk.starts_with("evo-nemo") || disk.starts_with("evo-smuc") => icons::HDD,
        _ => icons::SD,
    }
}
/// Имя папки. На полке разделы лежат под английскими именами: путь не должен меняться вместе с языком ОС.
pub fn folder_title<'a>(words: &Words, path: &str, name: &'a str) -> &'a str
where
    'static: 'a,
{
    match name {
        _ if !on_shelf(path) => name,
        "Recent" => words.say("shelf.recent"),
        "Folders" => words.say("shelf.folders"),
        "Types" => words.say("shelf.types"),
        _ => name,
    }
}

/// Файлы, в которых простой текст: их и показывает «Простой текст».
const TEXTS: [&str; 46] = [
    "txt", "ini", "md", "log", "cfg", "conf", "csv", "tsv", "bat", "cmd", "sh", "ps1", "asm", "a80", "z80", "inc", "s", "c", "h", "cpp", "hpp", "rs", "py", "js", "css", "json", "xml",
    "html", "htm", "svg", "yml", "yaml", "toml", "reg", "lst", "nfo", "diz", "me", "m3u", "m3u8", "cue", "srt", "tex", "v", "sv", "vhd",
];
pub fn is_text(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, tail)| TEXTS.iter().any(|one| tail.eq_ignore_ascii_case(one)))
}
/// Всё, что программа открывает: и простой текст, и документы.
pub fn is_ours(name: &str) -> bool {
    is_text(name) || name.rsplit_once('.').is_some_and(|(_, tail)| ["docx", "rtf"].iter().any(|one| tail.eq_ignore_ascii_case(one)))
}
/// Почему папка или файл не открылись — ключ слов.
pub fn reason(why: Error) -> &'static str {
    match why {
        Error::NO_MEDIA => "no.media",
        Error::NOT_FOUND => "no.folder",
        Error::READ_ONLY => "disk.locked",
        Error::NO_SPACE => "disk.full",
        Error::NO_MEMORY | Error::TOO_BIG => "memory",
        Error::EXISTS => "exists",
        _ => "disk.failed",
    }
}
