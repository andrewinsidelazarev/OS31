//! Всё, что ходит на диски: прочитать папку, скопировать, перенести, удалить. Работает в своём потоке, окно при этом не замирает.
use crate::{
    category::{self, Category},
    places::{self, Item},
    tree::{self, Tree},
};
use core::{
    mem::take,
    sync::atomic::{AtomicBool, AtomicU32, Ordering},
};
use os::{
    Error, Mutex, Result,
    abi::*,
    alloc::{format, string::String, vec::Vec},
    archive::{Loss, Pack, Unpack},
    download::{self, Grip},
    files::{Files, Info, Volume},
    formats::Formats,
    http::Url,
    library::{self, Library, Row, Wish},
    names::extension,
    settings::Settings,
    worker::Worker,
};

pub static DISKS: Worker<Job, Done> = Worker::new();
/// Который по счёту поиск идёт в каждой панели. Панель ушла в другую папку или начала новый поиск — число выросло, и прежний
/// поиск, заметив это, останавливается: его результаты уже не нужны.
pub static FIND: [AtomicU32; 2] = [AtomicU32::new(0), AtomicU32::new(0)];
/// Больше найденного не показываем: в таком списке уже ничего не отыскать — лучше уточнить, что ищут.
const FOUND_MOST: usize = 2000;
/// Человек нажал «Отмена»: бросить начатое.
pub static STOP: AtomicBool = AtomicBool::new(false);
/// Показывать и спрятанные файлы.
pub static HIDDEN: AtomicBool = AtomicBool::new(false);
/// Показывать ли диск самой ОС.
pub static SYSTEM: AtomicBool = AtomicBool::new(false);
/// Архивы, оглавление которых уже прочитано, пока человек отвечает, заменять ли файлы: читать его второй раз — это снова ждать.
static KEPT: Mutex<Vec<Unpack>> = Mutex::new(Vec::new());
/// Человек передумал.
pub fn forget() {
    let kept = take(&mut *KEPT.lock());
    drop(kept);
}

/// Загрузки по ссылкам. У них свой поток: качают минутами, а папками тем временем пользуются дальше.
pub static NET: Worker<Fetch, Fetched> = Worker::new();
static GRIP: Grip = Grip::new();
/// Номера загрузок: последняя заказанная и последняя, от которой отказались вместе со всеми, что стояли перед ней.
static ASKED: AtomicU32 = AtomicU32::new(0);
static LEFT: AtomicU32 = AtomicU32::new(0);
pub struct Fetch {
    link: Url,
    folder: String,
    number: u32,
}
/// Где файл теперь лежит или что помешало: ключ слов и подробность.
pub struct Fetched(pub core::result::Result<String, Trouble>);

/// Скачать файл по ссылке в папку. Загрузки идут по одной, в том порядке, в каком их просили.
pub fn get(link: Url, folder: &str) {
    let number = ASKED.fetch_add(1, Ordering::AcqRel) + 1;
    NET.give(Fetch { link, folder: folder.into(), number });
}
/// Бросить все загрузки: и ту, что идёт, и те, что ждут.
pub fn leave() {
    LEFT.store(ASKED.load(Ordering::Acquire), Ordering::Release);
    GRIP.stop();
}
pub fn fetch(job: Fetch, tell: &dyn Fn(Fetched)) {
    let left = || job.number <= LEFT.load(Ordering::Acquire);
    GRIP.again();
    if left() {
        return; // передумали раньше, чем дошла очередь
    }
    let done = Files::open().map_err(download::Trouble::Disk).and_then(|files| download::fetch(&files, &job.link, &job.folder, &GRIP));
    let host = || job.link.host.clone();
    tell(Fetched(done.map_err(|trouble| match trouble {
        download::Trouble::Stopped => ("", String::new()),
        download::Trouble::Disk(error) => (why(error), host()),
        download::Trouble::Net(error) if !matches!(error, Error::IO | Error::TIMEOUT | Error::ABSENT | Error::STOPPED | Error::RESTARTED) => {
            ("error.closed", host())
        }
        download::Trouble::Net(_) => ("error.server", host()),
        download::Trouble::Broken => ("error.broken", host()),
        download::Trouble::Answer(404 | 410) => ("error.nofile", host()),
        download::Trouble::Answer(401 | 403) => ("error.login", host()),
        download::Trouble::Answer(status) => ("error.answer", format!("{} · {status}", host())),
        download::Trouble::Open => ("error.open", host()),
    })));
}

/// Копирование или перенос.
#[derive(Clone)]
pub struct Copy {
    pub from: Vec<String>,
    /// В какую папку.
    pub to: String,
    pub moving: bool,
    /// Что делать, если такое имя там уже есть: `None` — спросить.
    pub replace: Option<bool>,
    /// Не копировать, а положить ссылки (ярлыки) на эти файлы и папки: сами они остаются на месте.
    pub link: bool,
    /// `from` — архивы: разложить в `to` всё, что в них есть.
    pub unpack: bool,
}
/// Копируют то, что здесь и лежит: ярлык — туда, где сам файл, песню из библиотеки — в её же папку.
const HERE: &str = "error.here";
/// На месте `to` уже что-то лежит, и его собираются заменить на `from`. Можно ли? Нельзя, если это оно само и есть: ярлык, положенный поверх своего
/// файла, стёр бы его, а вёл бы на самого себя. И нельзя заменить ярлыком папку, внутри которой лежит то, на что он поведёт.
fn clash(files: &Files, link: bool, from: &str, to: &str) -> Option<&'static str> {
    let to = files.place(to).ok()?;
    let real = files.real(from).ok()?.to_lowercase(); // ярлык в никуда: терять нечего
    if real == to {
        return Some(HERE);
    }
    let link = link || !places::on_shelf(from) && files.info_itself(from).is_ok_and(|info| info.link);
    (link && real.starts_with(&format!("{to}/"))).then_some("error.around")
}
#[derive(Clone, Copy, PartialEq)]
pub enum Visit {
    Go,
    Back,
    /// Открыть папку, где лежит конечная цель ссылки, и встать на цель.
    Locate,
}

pub enum Job {
    CheckDisk(String),
    /// Узнать, в какой категории программа или программы папки: путь и имя; записать, что выбрал человек.
    Category(String, String),
    Sort(Category),
    /// Прочитать папку для панели. `select` — на каком имени потом стоять.
    List {
        panel: usize,
        /// Который это вопрос панели; у тихой сверки — ноль.
        turn: u32,
        path: String,
        select: Option<String>,
        way: Visit,
        /// Папку только сверяют с тем, что уже показано.
        quiet: bool,
    },
    Volumes,
    Copy(Copy),
    Delete(Vec<String>),
    /// Новая папка: путь.
    Folder(String),
    Rename(String, String),
    /// Упаковать всё это в такой файл ZIP.
    Pack(Vec<String>, String),
    /// Найти файлы и папки по имени в папке `root` и во всех вложенных. `masks` — что набрал человек; `turn` — номер поиска.
    Find {
        panel: usize,
        root: String,
        masks: String,
        turn: u32,
    },
}
pub struct Listed {
    pub panel: usize,
    /// На какой вопрос это ответ: `Panel::turn`. У тихой сверки — ноль.
    pub turn: u32,
    pub path: String,
    pub select: Option<String>,
    pub back: bool,
    pub quiet: bool,
    /// При отказе — ключ слов и, если удалось узнать, кто занял диск.
    pub items: core::result::Result<Vec<Item>, (&'static str, Option<String>)>,
    pub read_only: bool,
    /// Папка лежит в архиве: настоящий путь самого архива.
    pub archive: Option<String>,
    /// Какие расширения бывают у архивов, с которыми ОС справится.
    pub archives: Vec<String>,
    /// Свободно на диске, КБ.
    pub free: Option<u32>,
    /// Это диск библиотеки, и она ещё обходит настоящие диски: в папке прибавится.
    pub looking: bool,
}
/// Имена, которые там, куда копируют, уже заняты.
#[derive(Clone, Default)]
pub struct Same {
    pub files: usize,
    pub folders: usize,
    /// Одно из этих имён. У файлов из архива его нет — пустая строка.
    pub name: String,
}
pub enum Done {
    Listed(Listed),
    /// Что известно о программе или папке: спросить человека, куда её положить.
    Category(Category),
    /// Не вышло: ключ слов и имя.
    Failed(&'static str, String),
    Volumes(Vec<Volume>),
    /// Что в той папке уже есть: заменить или оставить?
    Exists(Copy, Same),
    /// Что делается сейчас и сколько сделано, байты.
    Progress(String, u64, u64),
    /// Поиск нашёл ещё несколько имён; `over` — поиск кончен. `short` — но найдено не всё: ключ слов, почему.
    Found {
        panel: usize,
        turn: u32,
        items: Vec<Item>,
        over: bool,
        short: Option<&'static str>,
    },
    /// Кончено. Ошибка — ключ слов и на чём споткнулись. `String` — на каком имени стоять.
    Finished(core::result::Result<Option<String>, Trouble>),
}

pub fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(folder, _)| if folder.is_empty() { "/" } else { folder })
}
pub fn name_of(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or("")
}
fn volume_of(path: &str) -> &str {
    path[1.min(path.len())..].split('/').next().unwrap_or("")
}
pub fn why(error: Error) -> &'static str {
    match error {
        Error::NO_SPACE => "error.space",
        Error::READ_ONLY => "error.readonly",
        Error::DENIED => "error.denied",
        Error::NO_MEDIA => "error.media",
        Error::NOT_FOUND => "error.lost",
        Error::EXISTS => "error.exists",
        Error::BAD_VALUE => "error.name",
        Error::BUSY => "error.busy",
        _ => "error.io",
    }
}

pub fn work(job: Job, tell: &dyn Fn(Done)) {
    let files = match Files::open() {
        Ok(files) => files,
        Err(error) => return tell(Done::Finished(Err((why(error), String::new())))),
    };
    match job {
        Job::Volumes => tell(Done::Volumes(places::volumes(&files))),
        Job::CheckDisk(path) => {
            // Открываем только встроенную программу. Она покажет выбранный том и сама спросит перед исправлением.
            let order = format!("/sys/SYSTEM31/APPS/CheckDisk.app\0{path}");
            if let Err(error) = os::Service::open("programs").and_then(|service| service.call(os::Call::new(PROGRAMS_START).send(order.as_bytes()))) {
                tell(Done::Failed(why(error), "CheckDisk.app".into()));
            }
        }
        Job::Category(path, name) => tell(match category::look(&files, &path, &name) {
            Ok(known) => Done::Category(known),
            Err(Error::NOT_FOUND) => Done::Failed("error.nocategory", name),
            Err(Error::BUSY) => Done::Failed("error.library", name),
            Err(error) => Done::Failed(why(error), name),
        }),
        Job::Sort(chosen) => {
            if let Err(error) = category::say(&chosen) {
                tell(Done::Failed(why(error), chosen.name));
            }
        }
        Job::List { panel, turn, .. } if turn != 0 && turn != FIND[panel].load(Ordering::Acquire) => {} // спросили уже о другом
        Job::List { panel, turn, mut path, mut select, way, quiet } => {
            let volumes = places::volumes(&files);
            let back = way == Visit::Back;
            let locate = way == Visit::Locate;
            let items = (|| {
                if locate {
                    let target = files.real(&path)?;
                    path = parent(&target).into();
                    select = (target != "/").then(|| name_of(&target).into());
                }
                let hidden = HIDDEN.load(Ordering::Acquire);
                let mut items = if path == "/" {
                    places::disks(&volumes, SYSTEM.load(Ordering::Acquire) || locate && select.as_deref() == Some("sys"))
                } else {
                    places::folder(&files, &path, hidden || locate)?
                };
                if locate && let Some(wanted) = &mut select {
                    // Ссылка может отличаться регистром от имени на FAT. Не ставим курсор на соседний файл, если цель уже исчезла.
                    let lower = wanted.to_lowercase();
                    let actual = items.iter().find(|item| name_of(&item.path) == wanted)
                        .or_else(|| items.iter().find(|item| name_of(&item.path).to_lowercase() == lower))
                        .ok_or(Error::NOT_FOUND)?;
                    *wanted = name_of(&actual.path).into();
                    if !hidden && path != "/" {
                        items.retain(|item| item.name == *wanted || item.info.marks & FILES_HIDDEN == 0 && !item.name.starts_with('.'));
                    }
                }
                Ok(items)
            })();
            let within = if path == "/" { None } else { files.archive_of(&path).ok().flatten() };
            let items = items.map_err(|error| {
                if error == Error::BUSY && !quiet {
                    let lang = Settings::open().and_then(|s| s.get("shell.language")).unwrap_or_default();
                    return ("error.occupied", os::files::busy_message(&path, &lang, false));
                }
                let key = if within.is_some() { why_archive(error, within.as_ref().is_some_and(|(_, inner)| !inner.is_empty())) } else { why(error) };
                (key, None)
            });
            let items = items.map(|mut items| {
                places::dress(&files, &mut items);
                items
            });
            // На диске ОС — её собственные файлы и настройки: здесь, как по FTP и SMB, его можно только читать.
            // И в архив класть нечего: он только показан папкой.
            let read_only = path == "/"
                || within.is_some()
                || volume_of(&path) == "sys"
                || volumes.iter().any(|volume| volume.name == volume_of(&path) && volume.read_only);
            let looking = places::on_shelf(&path) && Library::open().and_then(|library| library.state(0)).is_ok_and(|state| state.doing == LIBRARY_LOOKING);
            let (archive, archives) = (within.map(|(archive, _)| archive), if read_only { Vec::new() } else { archives() });
            let mut listed = Listed { panel, turn, select, back, quiet, items, read_only, free: None, looking, archive, archives, path };
            // Свободное место на большом диске Evo считается секунды: сначала показать папку.
            let quick = volumes.iter().any(|volume| volume.name == volume_of(&listed.path) && !volume.slow && !volume.read_only);
            if quick && listed.items.is_ok() && listed.archive.is_none() {
                listed.free = files.space(&listed.path).ok().map(|(_, free)| free);
            }
            tell(Done::Listed(listed));
        }
        Job::Find { panel, root, masks, turn } if !in_library(&root).is_empty() => {
            let (items, short) = match of_library(&root, &masks) {
                Ok(items) => {
                    let many = items.len() == FOUND_MOST;
                    (items, many.then_some("found.many"))
                }
                Err(_) => (Vec::new(), Some("found.library")),
            };
            tell(Done::Found { panel, turn, items, over: true, short });
        }
        Job::Find { panel, root, masks, turn } => {
            let masks = crate::panel::masks(&masks);
            let hidden = HIDDEN.load(Ordering::Acquire);
            // Папки, в которые ещё предстоит зайти, лежат стопкой: глубина дерева на диске не тратит стек потока.
            let mut folders = Vec::from([(root.clone(), 0)]);
            let (mut found, mut short) = (0, None);
            while let Some((folder, depth)) = folders.pop() {
                if FIND[panel].load(Ordering::Acquire) != turn {
                    return; // этот поиск уже никому не нужен
                }
                let Ok(items) = places::folder(&files, &folder, hidden) else {
                    short = Some("found.unread"); // «ничего не найдено» было бы неправдой: туда мы не заглянули
                    continue;
                };
                let mut batch = Vec::new();
                for item in items {
                    // В ссылки не заходим: ссылка на папку выше увела бы поиск по кругу.
                    if item.info.folder && !item.info.link && depth < 24 {
                        folders.push((item.path.clone(), depth + 1));
                    }
                    let name: Vec<char> = item.name.to_lowercase().chars().collect();
                    if masks.iter().any(|mask| crate::panel::fits(mask, &name)) {
                        // В списке найденного имя — это путь от папки, где искали: видно, где что лежит.
                        let shown = item.path[root.len()..].trim_start_matches('/').into();
                        batch.push(Item { name: shown, ..item });
                    }
                }
                found += batch.len();
                if !batch.is_empty() {
                    tell(Done::Found { panel, turn, items: batch, over: false, short: None });
                }
                if found >= FOUND_MOST {
                    short = Some("found.many");
                    break;
                }
            }
            tell(Done::Found { panel, turn, items: Vec::new(), over: true, short });
        }
        Job::Folder(path) => tell(Done::Finished(match files.create_folder(&path) {
            Ok(()) => Ok(Some(name_of(&path).into())),
            Err(error) => Err((why(error), name_of(&path).into())),
        })),
        Job::Rename(from, to) => {
            // Служба заменила бы файл с таким именем молча. Другой регистр букв — то же имя.
            let taken = from.to_lowercase() != to.to_lowercase() && files.info_itself(&to).is_ok();
            let done = if taken { Err(Error::EXISTS) } else { files.patiently(|| files.rename(&from, &to)) };
            tell(Done::Finished(done.map(|()| Some(name_of(&to).into())).map_err(|error| (why(error), name_of(&to).into()))));
        }
        Job::Delete(paths) => {
            let mut way = Way { files: &files, tell, done: 0, total: 0, last: 0 };
            let library = Library::open().ok();
            let done = paths.iter().try_for_each(|path| {
                way.remove(path)?;
                // Библиотека узнала бы об этом сама, но позже, а человек ждёт, что удалённое пропадёт из неё сразу.
                let _ = library.as_ref().map(|library| library.gone(path));
                Ok(())
            });
            tell(Done::Finished(finish(done, None)));
        }
        Job::Pack(from, to) => {
            let mut way = Way { files: &files, tell, done: 0, total: 0, last: 0 };
            let done = way.pack(&from, &to);
            tell(Done::Finished(finish(done, Some(name_of(&to).into()))));
        }
        Job::Copy(copy) => {
            let kept = take(&mut *KEPT.lock());
            let (plain, packs) = match sort_out(&files, &copy, kept) {
                Ok(both) => both,
                Err(trouble) => return tell(Done::Finished(Err(trouble))),
            };
            if copy.replace.is_none() {
                let mut same = Same { files: packs.iter().map(Unpack::old).sum(), ..Same::default() };
                let mut here = 0;
                for from in plain.iter().filter(|from| parent(from) != copy.to) {
                    let to = format!("{}/{}", copy.to, name_of(from));
                    match files.info_itself(&to) {
                        Ok(info) => {
                            match clash(&files, copy.link, from, &to) {
                                Some(HERE) => {
                                    here += 1;
                                    continue; // менять нечего, и спрашивать о нём незачем
                                }
                                Some(key) => return tell(Done::Finished(Err((key, name_of(from).into())))),
                                None => {}
                            }
                            *if info.folder { &mut same.folders } else { &mut same.files } += 1;
                            same.name = name_of(from).into();
                        }
                        Err(Error::NOT_FOUND | Error::ABSENT) => {}
                        // Диск не ответил — это ещё не значит, что место свободно.
                        Err(error) => return tell(Done::Finished(Err((why(error), name_of(from).into())))),
                    }
                }
                if here > 0 && here == plain.len() && packs.is_empty() {
                    return tell(Done::Finished(Err((HERE, name_of(plain[0]).into()))));
                }
                if same.files + same.folders > 0 {
                    *KEPT.lock() = packs;
                    return tell(Done::Exists(copy, same));
                }
            }
            let mut way = Way { files: &files, tell, done: 0, total: 0, last: 0 };
            let done = way.all(&copy, &plain, packs);
            // Распаковали в новую папку — встаём на неё, а «сюда» — остаёмся на самом архиве.
            let select = copy.from.first().map(|from| if copy.unpack && parent(from) != copy.to { &copy.to } else { from });
            tell(Done::Finished(finish(done, select.map(|path| name_of(path).into()))));
        }
    }
}

/// Что искать в библиотеке, если ищут на её диске: на нём самом или в разделе («Все песни», «Недавние»). Внутри исполнителя, альбома
/// или папки ищут как обычно — по именам в ней. Пусто — это не библиотека.
fn in_library(root: &str) -> &'static [u32] {
    let parts: Vec<&str> = root.split('/').skip(1).collect();
    match parts.as_slice() {
        ["media"] => &[LIBRARY_MUSIC, LIBRARY_PLAYLISTS, LIBRARY_VIDEO],
        ["media", "Music"] => &[LIBRARY_MUSIC, LIBRARY_PLAYLISTS],
        ["media", "Music", "Playlists"] => &[LIBRARY_PLAYLISTS],
        ["media", "Music", _] => &[LIBRARY_MUSIC],
        ["media", "Video"] | ["media", "Video", _] => &[LIBRARY_VIDEO],
        ["pictures"] | ["pictures", _] => &[LIBRARY_PICTURES],
        ["documents"] | ["documents", _] => &[LIBRARY_DOCUMENTS],
        ["programs"] | ["programs", _] => &[LIBRARY_PROGRAMS],
        _ => &[],
    }
}
/// Найти в библиотеке: по названию, исполнителю, альбому и имени файла, а с `*` и `?` — только по имени файла. Диски при этом никто не
/// обходит, ответ готов сразу. Пути у найденного настоящие. Искать начали внутри раздела — в нём и ищем: в «Недавних» старое не находится,
/// среди программ OS31 нет игр Evo.
fn of_library(root: &str, query: &str) -> Result<Vec<Item>> {
    let (kinds, library) = (in_library(root), Library::open()?);
    let section = root.split('/').next_back().unwrap_or("");
    let mut recent = None;
    if section == "Recent" {
        let (list, mut paths) = (library.find(&Wish { kind: kinds[0], what: LIBRARY_ITEMS, order: LIBRARY_BY_TIME, ..Wish::default() })?, Vec::new());
        while paths.len() < list.count.min(LIBRARY_RECENT as usize) {
            let rows = list.rows(paths.len(), 65536)?;
            if rows.is_empty() {
                break;
            }
            paths.extend(rows.into_iter().map(|row| row.path));
        }
        paths.truncate(LIBRARY_RECENT as usize);
        recent = Some(paths);
    }
    let here = |row: &Row| recent.as_ref().is_none_or(|paths| paths.contains(&row.path));
    let inside = match section {
        "OS31" => Some((LIBRARY_SYSTEMS, "os31".into())),
        "Evo" => Some((LIBRARY_SYSTEMS, "evo".into())),
        _ => None,
    };
    let masks = if query.contains(['*', '?']) { crate::panel::masks(query) } else { Vec::new() };
    let words = if masks.is_empty() { query.into() } else { String::new() };
    let mut found = Vec::new();
    for &kind in kinds {
        let list: library::List = library.find(&Wish { kind, what: LIBRARY_ITEMS, words: words.clone(), inside: inside.clone(), ..Wish::default() })?;
        let mut from = 0;
        while from < list.count && found.len() < FOUND_MOST {
            let rows = list.rows(from, 65536)?;
            if rows.is_empty() {
                break;
            }
            from += rows.len();
            found.extend(rows.into_iter().filter(|row| {
                let name: Vec<char> = name_of(&row.path).to_lowercase().chars().collect();
                here(row) && (masks.is_empty() || masks.iter().any(|mask| crate::panel::fits(mask, &name)))
            }));
        }
    }
    found.truncate(FOUND_MOST);
    let mut found: Vec<Item> = found.into_iter().map(shown).collect();
    places::dress(&Files::open()?, &mut found);
    Ok(found)
}
/// Песню человек узнаёт по подписи, остальное — по имени файла.
fn shown(row: Row) -> Item {
    let file = name_of(&row.path);
    let folder = places::app_name(file).is_some();
    let name = if row.kind == LIBRARY_MUSIC && !row.artist.is_empty() { format!("{} - {}.{}", row.artist, row.title, extension(file)) } else { file.into() };
    Item { name, info: Info { folder, link: false, marks: 0, size: row.size, modified: row.modified }, volume: false, own: "", path: row.path }
}

/// Беда библиотеки архивов — нашими словами. Остановил сам человек — говорить не о чем.
fn said(error: Error, name: String) -> Trouble {
    if error == Error::STOPPED { ("", String::new()) } else { (why(error), name) }
}
/// Почему архив не открылся папкой или не распаковался. `nested` — он сам лежит в другом архиве.
fn why_archive(error: Error, nested: bool) -> &'static str {
    match error {
        Error::BAD_VALUE | Error::ABSENT if nested => "error.nested",
        Error::BAD_VALUE | Error::ABSENT => "error.archive",
        Error::DENIED => "error.locked",
        Error::NO_OPERATION => "error.method",
        Error::TOO_BIG | Error::NO_MEMORY => "error.crowd",
        Error::FULL => "error.busy",
        error => why(error),
    }
}
/// Расширения архивов, для которых есть модули.
fn archives() -> Vec<String> {
    let all = Formats::open().and_then(|formats| formats.list()).unwrap_or_default();
    all.into_iter().filter(|about| about.kind == FORMATS_ARCHIVE).flat_map(|about| about.names).collect()
}
/// Что из `copy.from` лежит на дисках, а что — в архивах. Из архива файлы берут не по одному, а все вместе и по порядку: так быстрее в сотни раз.
fn sort_out<'c>(files: &Files, copy: &'c Copy, kept: Vec<Unpack>) -> core::result::Result<(Vec<&'c str>, Vec<Unpack>), Trouble> {
    let (mut plain, mut packs) = (Vec::new(), Vec::<(String, Vec<(String, String)>)>::new());
    // Отмеченное обычно из одной папки: спрашиваем о ней один раз.
    let mut folder: Option<(&str, Option<(String, String)>)> = None;
    for from in &copy.from {
        if copy.unpack {
            let real = files.real(from).map_err(|error| (why(error), name_of(from).into()))?;
            packs.push((real, Vec::from([(String::new(), copy.to.clone())])));
            continue;
        }
        let here = parent(from);
        if folder.as_ref().is_none_or(|(path, _)| *path != here) {
            folder = Some((here, if copy.link || here == "/" { None } else { files.archive_of(here).ok().flatten() }));
        }
        let Some((_, Some((archive, inner)))) = &folder else {
            plain.push(from.as_str());
            continue;
        };
        let wish = (format!("{inner}/{}", name_of(from)), format!("{}/{}", copy.to, name_of(from)));
        match packs.iter_mut().find(|(path, _)| path == archive) {
            Some((_, wishes)) => wishes.push(wish),
            None => packs.push((archive.clone(), Vec::from([wish]))),
        }
    }
    if copy.replace.is_some() && kept.len() == packs.len() {
        return Ok((plain, kept));
    }
    let open = |(path, wishes): (String, Vec<_>)| Unpack::new(files, &path, &wishes).map_err(|error| (why_archive(error, false), name_of(&path).into()));
    Ok((plain, packs.into_iter().map(open).collect::<core::result::Result<_, Trouble>>()?))
}

/// Почему не вышло: ключ слов и на чём споткнулись. Пустой ключ — человек сам всё отменил.
type Trouble = (&'static str, String);
fn finish(done: core::result::Result<(), Trouble>, select: Option<String>) -> core::result::Result<Option<String>, Trouble> {
    match done {
        Err(trouble) if !trouble.0.is_empty() => Err(trouble),
        _ => Ok(select),
    }
}

/// Одно большое дело: где мы сейчас.
struct Way<'a> {
    files: &'a Files,
    tell: &'a dyn Fn(Done),
    done: u64,
    total: u64,
    last: u64,
}
impl Way<'_> {
    fn step(&mut self, name: &str) -> core::result::Result<(), Trouble> {
        if STOP.load(Ordering::Acquire) {
            return Err(("", String::new()));
        }
        let now = os::clock_us();
        if now > self.last + 100_000 {
            self.last = now;
            (self.tell)(Done::Progress(name.into(), self.done, self.total));
        }
        Ok(())
    }
    fn size(&self, path: &str) -> u64 {
        match self.files.info_itself(path) {
            Ok(info) if info.link => 0,
            Ok(info) if !info.folder => info.size,
            Ok(_) => self
                .files
                .list(path)
                .unwrap_or_default()
                .iter()
                .map(|(name, info)| if info.folder { self.size(&format!("{path}/{name}")) } else { info.size })
                .sum(),
            Err(_) => 0,
        }
    }
    fn all(&mut self, copy: &Copy, plain: &[&str], mut packs: Vec<Unpack>) -> core::result::Result<(), Trouble> {
        if copy.replace == Some(false) {
            packs.iter_mut().for_each(Unpack::keep);
        }
        // Ссылка ничего не весит: считать объём незачем.
        self.total = if copy.link { 0 } else { plain.iter().map(|from| self.size(from)).sum::<u64>() + packs.iter().map(Unpack::size).sum::<u64>() };
        // Найденное поиском лежит в разных папках, и имена могут совпасть. Второму «readme.txt» — своё имя: иначе он стёр бы первый.
        let mut given: Vec<String> = Vec::new();
        let folder = format!("{}/", self.files.real(&copy.to).unwrap_or_else(|_| copy.to.clone()).to_lowercase());
        for &from in plain {
            let name = name_of(from);
            // Папку — в неё саму? В пути к ней может быть и ссылка, поэтому сверяем настоящие места. Но сначала смотрим, есть ли там вообще такое имя.
            if folder.contains(&format!("/{}/", name.to_lowercase())) && self.files.place(from).is_ok_and(|from| folder.starts_with(&format!("{from}/"))) {
                return Err(("error.inside", name.into()));
            }
            let mut to = format!("{}/{name}", copy.to);
            if parent(from) == copy.to {
                if copy.moving {
                    continue;
                }
                to = self.free_name(&to);
            } else if given.contains(&to.to_lowercase()) {
                to = self.free_name(&to);
            } else if copy.replace == Some(false) && self.files.info_itself(&to).is_ok() {
                self.done += self.size(from);
                continue;
            }
            given.push(to.to_lowercase());
            // Прежнее на этом месте человек велел заменить. Но не то самое, что мы копируем или на что поведёт ссылка.
            let fresh = self.files.info_itself(&to).is_err();
            match if fresh { None } else { clash(self.files, copy.link, from, &to) } {
                Some(HERE) => {
                    self.done += self.size(from);
                    continue;
                }
                Some(key) => return Err((key, name.into())),
                None => {}
            }
            if copy.link {
                self.step(name)?;
                self.tree(|tree| tree.link(&to, from))?;
                continue;
            }
            if copy.moving && volume_of(from) == volume_of(&to) && (fresh || self.files.info_itself(from).is_ok_and(|info| !info.folder)) {
                self.step(name)?;
                self.files.patiently(|| self.files.rename(from, &to)).map_err(|error| (why(error), String::from(name)))?;
                continue;
            }
            if copy.moving { self.tree(|tree| tree.carry(from, &to))? } else { self.copy(from, &to)? }
        }
        // Испорченный файл остальным не помеха: скажем о нём, когда всё закончим.
        let mut lost = Ok(());
        for pack in packs {
            let loss = self.unpack(pack)?;
            if let (Some((error, name)), true) = (loss.first, lost.is_ok()) {
                let key = match (error, loss.all) {
                    (error, true) => why_archive(error, false),
                    (Error::DENIED, _) => "error.part.locked",
                    (Error::NO_OPERATION, _) => "error.part.method",
                    _ => "error.part",
                };
                lost = Err((key, if loss.count > 1 { format!("{name} (+{})", loss.count - 1) } else { name }));
            }
        }
        lost
    }
    fn unpack(&mut self, pack: Unpack) -> core::result::Result<Loss, Trouble> {
        let files = self.files;
        pack.run(files, &mut |name, bytes| self.count(name, bytes)).map_err(|(error, name)| said(error, name))
    }
    fn pack(&mut self, from: &[String], to: &str) -> core::result::Result<(), Trouble> {
        let (files, trouble) = (self.files, |(error, name): (Error, String)| match error {
            Error::TOO_BIG => ("error.big", name),
            Error::FULL => ("error.many", name),
            error => said(error, name),
        });
        // Имя занять могли, пока человек печатал, и чужой файл ради архива не трогаем.
        if files.info_itself(to).is_ok() {
            return Err((why(Error::EXISTS), name_of(to).into()));
        }
        let pack = Pack::new(files, from).map_err(trouble)?;
        self.total = pack.size();
        pack.run(files, to, &mut |name, bytes| self.count(name, bytes)).map_err(trouble)
    }
    /// Ещё столько-то байтов. Ответ — продолжать ли.
    fn count(&mut self, name: &str, bytes: u64) -> bool {
        self.done += bytes;
        self.step(name).is_ok()
    }
    /// «Письмо.txt» → «Письмо (2).txt».
    fn free_name(&self, path: &str) -> String {
        let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
        let (stem, tail) = match name.rfind('.') {
            Some(dot) if dot > 0 => name.split_at(dot),
            _ => (name, ""),
        };
        (2..).map(|number| format!("{folder}/{stem} ({number}){tail}")).find(|path| self.files.info_itself(path).is_err()).unwrap_or_default()
    }
    fn copy(&mut self, from: &str, to: &str) -> core::result::Result<(), Trouble> {
        self.tree(|tree| tree.copy(from, to))
    }
    fn remove(&mut self, path: &str) -> core::result::Result<(), Trouble> {
        self.tree(|tree| tree.remove(path))
    }
    fn tree(&mut self, work: impl FnOnce(&mut Tree) -> core::result::Result<(), tree::Trouble>) -> core::result::Result<(), Trouble> {
        let files = self.files;
        let mut step = |name: &str, copied: u64| {
            self.done += copied;
            self.step(name).is_ok()
        };
        work(&mut Tree { files, step: &mut step }).map_err(|(error, name)| if error == Error::STOPPED { ("", String::new()) } else { (why(error), name) })
    }
}
