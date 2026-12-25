//! Диски и папки, как их видит человек: значок, имя, порядок. Общее для рабочего стола и «Файлов».
//!
//! Словам программы нужны ключи `disk.sys`, `disk.evo` и `disk.part`, а описанию модуля — `wants evo 1.1`.
use core::sync::atomic::{AtomicU32, Ordering};
use os::{
    Result,
    abi::*,
    alloc::{format, string::String, vec::Vec},
    evo::Evo,
    evorun,
    files::{Files, Info, Volume},
    icons::{self, Icon},
    screen::icon_of,
    words::Words,
};

/// Файл, папка или диск.
#[derive(Clone, PartialEq)]
pub struct Item {
    pub path: String,
    pub name: String,
    pub info: Info,
    /// Это диск; `name` у него — метка, которую дал человек.
    pub volume: bool,
}
impl Item {
    /// Папка, которая на самом деле приложение.
    pub fn app(&self) -> Option<&str> {
        app_name(&self.name).filter(|_| self.info.folder && !self.volume)
    }
    /// Программа: приложение или файл самой Evo — SPG, hobeta, дискета.
    pub fn runs(&self) -> bool {
        self.app().is_some() || !self.info.folder && evorun::kind(&self.name) != 0
    }
    /// Картинка, которую ОС умеет показать.
    pub fn picture(&self) -> bool {
        let tail = self.name.rsplit_once('.').map_or("", |(_, tail)| tail);
        !self.info.folder && ["jpg", "jpeg", "png", "webp", "gif", "bmp", "svg"].iter().any(|kind| tail.eq_ignore_ascii_case(kind))
    }
    pub fn icon(&self) -> Icon {
        match self.path.as_str() {
            path if self.volume => disk_icon(path),
            _ if self.app().is_some() => &icons::PLAY,
            _ => icon_of(&self.name, self.info.folder),
        }
    }
    pub fn title(&self, words: &Words) -> String {
        match self.app() {
            _ if self.volume => disk_title(words, &self.path, &self.name),
            Some(name) => name.into(),
            None => self.name.clone(),
        }
    }
}
/// Имя приложения без `.app`.
pub fn app_name(name: &str) -> Option<&str> {
    let (name, tail) = name.split_at_checked(name.len().checked_sub(4)?)?;
    (tail.eq_ignore_ascii_case(".app") && !name.is_empty()).then_some(name)
}

/// С какого своего диска загрузилась Evo — `EVO_SD` и другие. Он и есть `/evo`, а карта это или жёсткий диск, по пути не видно.
static BOOT: AtomicU32 = AtomicU32::new(EVO_SD);

/// Все диски. Заодно узнаёт, который из дисков Evo загрузочный. Именно в этом порядке: `/evo` уже в списке — значит, Evo
/// точно на связи и ответ верный.
pub fn volumes(files: &Files) -> Vec<Volume> {
    let found = files.volumes().unwrap_or_default();
    let session = Evo::open().map(|evo| evo.session()).unwrap_or_default();
    if session.number != 0 {
        BOOT.store(session.boot_device, Ordering::Release);
    }
    found
}
/// Диск Evo, на котором лежит том `path`, и номер раздела, если он не первый: `/evo-nemo1-p2` — это Nemo Master и 2.
fn evo_disk(path: &str) -> Option<(u32, Option<&str>)> {
    let (disk, part) = match path.rsplit_once("-p") {
        Some((disk, part)) if part.parse::<u32>().is_ok() => (disk, Some(part)),
        _ => (path, None),
    };
    let names = [("/evo-sd1", EVO_SD), ("/evo-sd2", EVO_SD2), ("/evo-nemo1", EVO_NEMO_MASTER), ("/evo-nemo2", EVO_NEMO_SLAVE)];
    let more = [("/evo", BOOT.load(Ordering::Acquire)), ("/evo-smuc1", EVO_SMUC_MASTER), ("/evo-smuc2", EVO_SMUC_SLAVE)];
    names.iter().chain(&more).find(|(name, _)| *name == disk).map(|(_, device)| (*device, part))
}
pub fn disk_icon(path: &str) -> Icon {
    match evo_disk(path) {
        Some((EVO_SD | EVO_SD2, _)) => &icons::SD,
        Some(_) => &icons::HDD,
        None if path == "/sys" => &icons::CHIP,
        None if path.starts_with("/usb") => &icons::USB,
        None => &icons::SD,
    }
}
/// Как назвать диск: `path` — его путь, `/evo`. Жёсткие диски Evo называются так, как их зовут на самой Evo, на любом языке.
pub fn disk_title(words: &Words, path: &str, label: &str) -> String {
    if path == "/sys" {
        return words.say("disk.sys").into();
    }
    if !label.is_empty() {
        return label.into();
    }
    let Some((device, part)) = evo_disk(path) else { return path[1..].into() };
    let title = match device {
        EVO_NEMO_MASTER => "Nemo HDD Master".into(),
        EVO_NEMO_SLAVE => "Nemo HDD Slave".into(),
        EVO_SMUC_MASTER => "SMUC HDD Master".into(),
        EVO_SMUC_SLAVE => "SMUC HDD Slave".into(),
        EVO_SD2 => format!("{} 2", words.say("disk.evo")),
        _ => String::from(words.say("disk.evo")),
    };
    part.map_or(title.clone(), |part| format!("{title}, {} {part}", words.say("disk.part")))
}

/// Диски, которые можно открыть. `system` — и диск самой ОС: человеку он ни к чему, поэтому обычно его не видно.
pub fn disks(volumes: &[Volume], system: bool) -> Vec<Item> {
    let here = |volume: &&Volume| (volume.state == FILES_VOLUME_READY || volume.state == FILES_VOLUME_UNKNOWN) && (system || volume.name != "sys");
    let info = Info { folder: true, link: false, marks: 0, size: 0, modified: 0 };
    volumes.iter().filter(here).map(|volume| Item { path: format!("/{}", volume.name), name: volume.label.clone(), info: info.clone(), volume: true }).collect()
}
/// Содержимое папки: сначала папки, потом файлы, по алфавиту. `hidden` — и спрятанное тоже.
pub fn folder(files: &Files, path: &str, hidden: bool) -> Result<Vec<Item>> {
    let mut found = files.list(path)?;
    found.retain(|(name, info)| hidden || (info.marks & FILES_HIDDEN == 0 && !name.starts_with('.')));
    found.sort_by_cached_key(|(name, info)| (!info.folder, name.to_lowercase()));
    Ok(found.into_iter().map(|(name, info)| Item { path: format!("{path}/{name}"), name, info, volume: false }).collect())
}
pub fn same(a: &[Volume], b: &[Volume]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.name == b.name && a.state == b.state && a.label == b.label)
}
