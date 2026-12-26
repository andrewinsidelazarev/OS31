//! Диски и папки, как их видит человек: значок, имя, порядок. Общее для рабочего стола и «Файлов».
//!
//! Словам программы нужны ключи `disk.sys`, `disk.evo`, `disk.part` и `disk.tang`, а описанию модуля — `wants evo 1.1`.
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
/// Диск, на котором лежит том `path`, и номер раздела, если он не первый: `/evo-nemo1-p2` — это `/evo-nemo1` и 2.
fn disk_and_part(path: &str) -> (&str, Option<&str>) {
    match path.rsplit_once("-p") {
        Some((disk, part)) if part.parse::<u32>().is_ok() => (disk, Some(part)),
        _ => (path, None),
    }
}
/// Который это диск Evo.
fn evo_disk(disk: &str) -> Option<u32> {
    Some(match disk {
        "/evo" => BOOT.load(Ordering::Acquire),
        "/evo-sd1" => EVO_SD,
        "/evo-sd2" => EVO_SD2,
        "/evo-nemo1" => EVO_NEMO_MASTER,
        "/evo-nemo2" => EVO_NEMO_SLAVE,
        "/evo-smuc1" => EVO_SMUC_MASTER,
        "/evo-smuc2" => EVO_SMUC_SLAVE,
        _ => return None,
    })
}
pub fn disk_icon(path: &str) -> Icon {
    let (disk, _) = disk_and_part(path);
    match evo_disk(disk) {
        Some(EVO_SD | EVO_SD2) => &icons::SD,
        Some(_) => &icons::HDD,
        None if disk == "/sys" => &icons::CHIP,
        None if disk.starts_with("/usb") => &icons::USB,
        None => &icons::SD,
    }
}
/// Как назвать диск: `path` — его путь, `/evo`. Свои диски Evo и Tang зовутся тем, что они есть, жёсткие — так, как их зовут на самой
/// Evo, на любом языке. Метка говорит об остальных: их приносят и уносят.
pub fn disk_title(words: &Words, path: &str, label: &str) -> String {
    let (disk, part) = disk_and_part(path);
    let title = match (disk, evo_disk(disk)) {
        ("/sys", _) => words.say("disk.sys").into(),
        ("/tang", _) => words.say("disk.tang").into(),
        (_, Some(EVO_NEMO_MASTER)) => "Nemo HDD Master".into(),
        (_, Some(EVO_NEMO_SLAVE)) => "Nemo HDD Slave".into(),
        (_, Some(EVO_SMUC_MASTER)) => "SMUC HDD Master".into(),
        (_, Some(EVO_SMUC_SLAVE)) => "SMUC HDD Slave".into(),
        (_, Some(EVO_SD2)) => format!("{} 2", words.say("disk.evo")),
        (_, Some(_)) => String::from(words.say("disk.evo")),
        _ if !label.is_empty() => return label.into(),
        _ => disk[1..].into(),
    };
    match part {
        Some(part) => format!("{title}, {} {part}", words.say("disk.part")),
        None => title,
    }
}

/// Диски, которые можно открыть. `system` — и диск самой ОС: человеку он ни к чему, поэтому обычно его не видно.
///
/// Показываем только те, что служба `files` прочитала (`FILES_VOLUME_READY`). До 26.12.2026 сюда попадал и диск, на
/// который ещё никто не смотрел (`FILES_VOLUME_UNKNOWN`), — а это мог быть диск, которого нет вовсе: у Evo шесть мест
/// для дисков, и значки получали все шесть. Теперь дисковые службы сами проверяют свои диски, едва отдав их, так
/// что «ещё не смотрели» длится доли секунды, и значка в это время нет: появится, когда диск найдётся.
pub fn disks(volumes: &[Volume], system: bool) -> Vec<Item> {
    let here = |volume: &&Volume| volume.state == FILES_VOLUME_READY && (system || volume.name != "sys");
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
