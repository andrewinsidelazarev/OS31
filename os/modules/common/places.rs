//! Диски и папки, как их видит человек: значок, имя, порядок. Общее для рабочего стола и «Файлов».
//!
//! Словам программы нужны ключи `disk.…` и `shelf.…`, а описанию модуля — `wants evo 1.1`, для значков программ — ещё `wants library 1.4` и
//! `wants programs 1.4`.
use core::sync::atomic::{AtomicU32, Ordering};
use os::{
    Result, Service,
    abi::*,
    alloc::{format, string::String, vec::Vec},
    evo::Evo,
    evorun,
    files::{Files, Info, Volume},
    icons::{self, Icon},
    library::Library,
    passport::{self, Passport},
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
    /// Программа: под каким именем известен её значок (`icons::named`). Пусто — ещё не спрашивали (`dress`).
    pub own: &'static str,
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
            "/programs/OS31" => &icons::OS31_SET,
            "/programs/Evo" => &icons::EVO_SET,
            _ if !self.own.is_empty() => icons::named(self.own).unwrap_or(&icons::APP_OTHER),
            _ if self.app().is_some() => &icons::APP_OTHER,
            // Дискета без категории остаётся дискетой, а SPG и $C — всегда программы.
            _ if self.runs() && !evorun::is_disk(evorun::kind(&self.name)) => &icons::EVO_OTHER,
            _ => icon_of(&self.name, self.info.folder),
        }
    }
    pub fn title(&self, words: &Words) -> String {
        match self.app() {
            _ if self.volume => disk_title(words, &self.path, &self.name),
            Some(name) => name.into(),
            None => shelf_name(words, &self.path).unwrap_or_else(|| self.name.clone()),
        }
    }
}
/// Узнать значки программ среди `items`: у приложения свой знак или категория из паспорта, но слово человека важнее. Диски не обходятся — читается
/// только начало самих приложений.
pub fn dress(files: &Files, items: &mut [Item]) {
    if !items.iter().any(Item::runs) {
        return;
    }
    let (library, programs) = (Library::open().ok(), Service::open("programs").ok());
    for item in items.iter_mut().filter(|item| item.runs()) {
        // В библиотеке и у ссылок настоящий путь другой.
        let far = item.info.link || on_shelf(&item.path);
        let Ok(path) = (if far { files.real(&item.path) } else { Ok(item.path.clone()) }) else { continue };
        let app = item.app().is_some();
        let papers = programs.as_ref().filter(|_| app).and_then(|programs| Passport::of(programs, &path).ok()).unwrap_or_default();
        let said = library.as_ref().and_then(|library| library.theme_of(&path, papers.get("theme")).ok()).unwrap_or_else(|| papers.get("theme").into());
        let theme = said.split('/').next().unwrap_or("");
        let plain = matches!(theme, "" | passport::OTHER) && evorun::is_disk(evorun::kind(&path));
        let icon = papers.own_icon().unwrap_or_else(|| passport::app_icon(theme, !app));
        item.own = if plain { "" } else { icons::name_of(icon).unwrap_or("") };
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
        None if disk == "/media" => &icons::MUSIC,
        None if disk == "/pictures" => &icons::PICTURE,
        None if disk == "/documents" => &icons::TEXT,
        None if disk == "/programs" => &icons::PLAY,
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
        ("/media", _) => words.say("disk.media").into(),
        ("/pictures", _) => words.say("disk.pictures").into(),
        ("/documents", _) => words.say("disk.documents").into(),
        ("/programs", _) => words.say("disk.programs").into(),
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

/// Как назвать папку на диске библиотеки. На самом диске разделы зовутся по-английски: путь не должен меняться вместе с языком ОС.
/// `None` — у папки своё имя: исполнитель, альбом или папка настоящего диска.
pub fn shelf_name(words: &Words, path: &str) -> Option<String> {
    let mut parts = path.split('/').skip(1);
    let top = match parts.next()? {
        "media" => 1, // первая папка здесь — вид: музыка или видео
        "pictures" | "documents" | "programs" => 0,
        _ => return None,
    };
    let parts: Vec<&str> = parts.collect();
    let (name, before) = parts.split_last()?;
    if let (Some(section @ ("Categories" | "Evo")), true) = (before.first().copied(), path.starts_with("/programs/")) {
        // Категории и жанры зовутся словами латиницей: `Strategy` — это `genres.strategy`.
        let word = name.to_lowercase();
        let key = match (*name, before.len(), section) {
            ("All", ..) => String::from("shelf.every"),
            ("Unknown", 2, _) => "shelf.nogenre".into(),
            (_, 1, _) => format!("theme.{word}"),
            (_, 2, "Categories") => format!("genres.{word}"),
            _ => return None,
        };
        return words.maybe(&key).map(String::from);
    }
    // «(evo)» — файлы, которые лежат прямо на диске.
    if before.len() == top + 1
        && before[top] == "Folders"
        && let Some(disk) = name.strip_prefix('(').and_then(|name| name.strip_suffix(')'))
    {
        return Some(disk_title(words, &format!("/{disk}"), ""));
    }
    let key = match (*name, before.len()) {
        ("Music", 0) if top == 1 => "shelf.music",
        ("Video", 0) if top == 1 => "shelf.video",
        ("Unknown", depth) if depth == top + 1 && matches!(before[top], "Artists" | "Albums") => "shelf.unknown",
        (section, depth) if depth == top => match section {
            "Artists" => "shelf.artists",
            "Albums" => "shelf.albums",
            "Songs" => "shelf.songs",
            "Playlists" => "shelf.playlists",
            "All" => "shelf.all",
            "Recent" => "shelf.recent",
            "Folders" => "shelf.folders",
            "Types" => "shelf.types",
            "Categories" => "shelf.categories",
            "OS31" => "shelf.os31",
            "Evo" => "shelf.evo",
            _ => return None,
        },
        _ => return None,
    };
    Some(words.say(key).into())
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
    // Диски библиотеки — после настоящих.
    let (real, shelves): (Vec<_>, Vec<_>) = volumes.iter().filter(here).partition(|volume| !volume.shelf);
    real.into_iter()
        .chain(shelves)
        .map(|volume| Item { path: format!("/{}", volume.name), name: volume.label.clone(), info: info.clone(), volume: true, own: "" })
        .collect()
}
/// Это диск библиотеки или папка на нём: вместо файлов там ссылки на файлы других дисков (`abi/shelf.h`).
pub fn on_shelf(path: &str) -> bool {
    matches!(path.split('/').nth(1), Some("media" | "pictures" | "documents" | "programs"))
}
/// Содержимое папки: сначала папки, потом файлы, по алфавиту. `hidden` — и спрятанное тоже. На дисках библиотеки порядок её собственный:
/// в «Недавних» новое — сверху.
pub fn folder(files: &Files, path: &str, hidden: bool) -> Result<Vec<Item>> {
    let mut found = files.list(path)?;
    found.retain(|(name, info)| hidden || (info.marks & FILES_HIDDEN == 0 && !name.starts_with('.')));
    if !on_shelf(path) {
        found.sort_by_cached_key(|(name, info)| (!info.folder, name.to_lowercase()));
    }
    Ok(found.into_iter().map(|(name, info)| Item { path: format!("{path}/{name}"), name, info, volume: false, own: "" }).collect())
}
pub fn same(a: &[Volume], b: &[Volume]) -> bool {
    let about = |volume: &Volume| (volume.state, volume.system, volume.kbytes, volume.read_only);
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.name == b.name && a.label == b.label && about(a) == about(b))
}
