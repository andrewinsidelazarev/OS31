//! Долгие дела — в отдельных потоках: стол не должен замирать, пока диск Evo ищет папку или радио слушает эфир.
//!
//! Главный поток кладёт дело в очередь и забирает сделанное: `os::worker`.
use crate::{
    census::Census,
    hunt::{self, Step},
    interrupt,
    places::{self, Item, app_name},
    play,
    shelf::{App, Place},
    tree::Tree,
    verify::{Doubt, Trouble, Verdict},
    widgets::{SHARES, Share},
};
use core::{
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use os::{
    Call, Error, Mutex, Result, Service,
    abi::*,
    alloc::{format, string::String, vec, vec::Vec},
    bytes_of_mut,
    evorun::{self, Evorun},
    files::{Files, Info, Volume},
    formats::Formats,
    library::Library,
    names::extension,
    net::{Access, Net, netbios_name},
    passport::Passport,
    playlist,
    settings::Settings,
    worker::Worker,
};

pub enum Job {
    /// Что лежит в папке стола. `true` — прочитать заново, даже если диски те же.
    Desktop(String, bool),
    /// Найти приложения на дисках и проверить, на месте ли те, у кого есть ярлык: их пути.
    Apps(Vec<String>),
    /// Узнать у службы `library`, что лежит на дисках. `true` — если обходили давно, пусть обойдёт снова.
    Census(bool),
    /// Открыть файл или папку, как двойным нажатием.
    /// `true` — из «Пуска»: о дискете не спрашивать, как её запускать.
    Open(String, bool),
    /// Узнать, что это за программа, чтобы добавить её в «Пуск» или выбрать, как её запускать.
    Look(String),
    Tune(String),
    Start(Start),
    /// «Открыть с помощью»: приложение и файл. Дальше — как обычный запуск из «Пуска», только с файлом.
    With(String, String),
    /// Такая же программа есть и в другом месте, там её и помнят. Если оттуда она пропала, значит, переехала сюда.
    Check(Wish, String),
    /// Программы нет там, где она была: нет ли её в другом обычном месте. Второе — файл, который ей хотели открыть.
    Near(App, String),
    /// Программа переехала. Остались ли на прежнем месте её записи? Перенести их.
    Records(Move),
    Carry(Move),
    /// Показать программу, которая работает всегда: её интерфейс и что в ней открыть.
    Show(&'static str, String),
    /// Показать в «Файлах», где это лежит.
    Reveal(String),
    /// Пройти ссылки и показать в «Файлах» саму цель.
    Locate(String),
    /// Создать системную папку: путь вида `/sys/SYSTEM31/FORMATS`.
    Folder(String),
    /// `true` — даже если диск Evo не сохранился.
    Commander(bool),
    /// Показать «Музыку» без песни.
    Music,
    Scan,
    Join(String, String),
    Switch(bool),
    /// Кому открыты файлы и по какому адресу.
    Shares,
    /// Спросить сервер, нет ли версии новее.
    Update,
    /// Ядро ОС в Tang: `UPDATE_TANG_SHOW`, `UPDATE_TANG_WRITE` или `UPDATE_TANG_KEEP`.
    Core(u32),
}
/// Переезд программы. Ярлык меняет место последним — когда решено, что будет с её записями: иначе о них больше никто не вспомнил бы.
#[derive(Clone, PartialEq, Debug)]
pub struct Move {
    pub from: String,
    pub to: String,
    /// Файл, который ей хотели открыть: его она получит уже на новом месте. Пусто — просто запускали.
    pub open: String,
}
/// Запуск, на который человек уже согласен.
pub struct Start {
    pub app: App,
    /// Он только что разрешил права, о которых просит программа…
    pub allow: bool,
    /// …и сказал, как далеко пускать её в сеть; `None` — об этом не спрашивали.
    pub access: Option<Access>,
    /// Куда положить ярлык, если об этом спрашивали.
    pub group: Option<String>,
    /// Файл, который программе дали открыть; пусто — никакой.
    pub open: String,
    /// Игру Evo запустить, даже если последнее записанное на диск Evo не сохранилось.
    pub unsaved: bool,
}
/// Что повторить, если человек согласится потерять несохранённое.
pub enum Again {
    Commander,
    Game(Start),
}
/// Запустить программу «Пуска» ещё раз, с тем же файлом.
pub fn again(app: String, open: String) -> Job {
    if open.is_empty() { Job::Open(app, true) } else { Job::With(app, open) }
}
/// Что хотят запустить.
#[derive(Clone)]
pub struct Wish {
    pub app: App,
    /// О каких правах приложение просит: пусто — ни о каких или они уже есть.
    pub rights: String,
    /// Игра Evo: то, что она сохранит, пропадёт при сбросе.
    pub lost: bool,
    /// Она не похожа на ту, что ОС знает под этим именем.
    pub doubt: Option<Doubt>,
    /// …но человек сказал, что запускать всё равно.
    pub sure: bool,
    /// Из «Пуска»: о дискете не спрашивать.
    pub direct: bool,
    /// Уже проверили: это не та, что переехала с другого места.
    pub checked: bool,
    /// Файл, который программе дали открыть («Открыть с помощью»): его путь уйдёт ей параметром запуска. Пусто — просто запуск.
    pub open: String,
}
pub enum Done {
    /// Сохраняем ровно исходный запрос, включая параметры дискеты и предыдущие подтверждения.
    Blocked(Job, files_guard),
    /// Другой запуск уже успел создать плеер, но его окно могло ещё не появиться.
    Video(u32, String),
    /// Этот файл открыть нечем: спросить, какой программой («Открыть с помощью»).
    With(String),
    /// Открыть своей программой: как она себя называет и где лежит её приложение; `None` — его нет на дисках. Путь пуст — просто показать её.
    View {
        path: String,
        name: &'static str,
        app: Option<String>,
    },
    Desktop(String, Result<Vec<Item>>),
    Apps(Vec<App>, Vec<(String, Place)>, Vec<(String, Passport)>),
    /// Что лежит на дисках: числа и список программ.
    Census(Census),
    /// Эту программу хотят запустить, добавить в «Пуск», выбрать ей параметры.
    Looked(Wish),
    Chosen(App),
    Tuned(Wish),
    Started(App, Option<String>),
    /// Не запустилась: ключ слов и подробность. `None` — передумал сам человек.
    Refused(Option<(&'static str, String)>),
    /// Последнее записанное на этот том Evo не сохранилось: запускать ли всё равно.
    Unsaved(Again, String),
    /// Программы по этому пути нет. Последнее — файл, который ей хотели открыть.
    Absent(String, Place, String),
    Moved(Move),
    /// Рядом её нет.
    Lost(App, String),
    /// `true` — на прежнем месте остались записи.
    Records(Move, bool),
    Hunt(u32, Step),
    /// Программу сверили с тем, что выложил автор.
    Verified(String, core::result::Result<Verdict, Trouble>),
    /// Не получилось: ключ слов и подробность.
    Failed(&'static str, String),
    /// Диск занят. Владелец и операция уже выяснены в рабочем потоке.
    DiskBusy(String),
    Networks(Result<Vec<wifi_network>>),
    /// Вход в сеть: причина неудачи, 0 — вошли.
    Joined(u32),
    /// Доступ к файлам, наш адрес в местной сети и имя NetBIOS.
    Shares([Share; 2], String, String),
    /// Есть новая версия — её имя; пусто — у нас последняя. `None` — спросить не вышло.
    Update(Option<String>),
    /// Какое ядро в Tang: `UPDATE_TANG_SAME`…, сколько раз его писали и вышло ли в последний раз. `None` — службе пока не до нас.
    Core(Option<(u32, u32, bool)>),
}
/// Один поток ходит по дискам и запускает программы, другой занят сетью Wi-Fi.
pub static DISKS: Worker<Job, Done> = Worker::new();
pub static AIR: Worker<Job, Done> = Worker::new();

// ---- Диски и программы ----

/// Показывать ли на столе диск самой ОС.
pub static SYSTEM: AtomicBool = AtomicBool::new(false);
/// Что показано на столе: папка, какие были диски и номер перемены библиотеки — от неё зависят значки программ.
static SEEN: Mutex<Option<Seen>> = Mutex::new(None);
struct Seen {
    folder: String,
    volumes: Vec<Volume>,
    /// Номер перемены библиотеки, если на столе лежит программа.
    change: Option<u32>,
    /// Прочитать не вышло: спросим снова, но говорить о той же беде второй раз незачем.
    failed: bool,
}

pub fn disks(job: Job, tell: &dyn Fn(Done)) {
    for done in at_disks(job) {
        tell(done);
    }
}
/// Вызвать на экран программу, которая работает всегда: `code` — APP_OPEN или APP_SHOW, `what` — что в ней открыть.
fn show(interface: &str, code: u32, what: &str) -> Vec<Done> {
    let call = || Service::open(interface)?.call(Call::new(code).send(what.as_bytes()).timeout(Duration::from_secs(10))).map(drop);
    // Программа могла как раз закрываться: во второй раз она запустится заново.
    let shown = call().or_else(|error| if error == Error::STOPPED || error == Error::RESTARTED { call() } else { Err(error) });
    shown.err().map(|error| Done::Failed("error.start", format!("{error}"))).into_iter().collect()
}
fn at_disks(job: Job) -> Vec<Done> {
    match job {
        Job::Desktop(folder, again) => desktop(folder, again).into_iter().collect(),
        Job::Apps(paths) => {
            let Ok(files) = Files::open() else { return vec![Done::Apps(Vec::new(), Vec::new(), Vec::new())] };
            let places: Vec<(String, Place)> = paths.into_iter().map(|path| (place(&files, &path), path)).map(|(place, path)| (path, place)).collect();
            let (found, mut papers) = apps(&files).unwrap_or_default();
            // У ярлыка программа может лежать и в другой папке: спросим и о ней.
            let programs = Service::open("programs").ok();
            let linked = places.iter().filter(|(path, place)| *place == Place::Here && app_name(path).is_some() && !found.iter().any(|app| app.path == *path));
            let more: Vec<_> = linked.filter_map(|(path, _)| Some((path.clone(), Passport::of(programs.as_ref()?, path).ok()?))).collect();
            papers.extend(more);
            vec![Done::Apps(found, places, papers)]
        }
        Job::Census(again) => vec![Done::Census(Census::take(again).unwrap_or_default())],
        // Программу для файлов выбрали в списке программ. Окно у неё одно: открытая выйдет вперёд.
        Job::Open(path, _) if reader(&path).is_some() => vec![Done::View { path: String::new(), name: reader(&path).unwrap_or_default(), app: Some(path) }],
        Job::Open(path, direct) => open(path, direct).into_iter().collect(),
        Job::With(app, file) => {
            let given = |done| match done {
                Done::Looked(wish) => Done::Looked(Wish { open: file.clone(), ..wish }),
                Done::Absent(path, place, _) => Done::Absent(path, place, file.clone()),
                other => other,
            };
            open(app, true).into_iter().map(given).collect()
        }
        Job::Music => {
            vec![Files::open().map_or_else(|error| failed(error, ""), |files| Done::View { path: String::new(), name: "music", app: own(&files, "Music.app") })]
        }
        Job::Look(path) => vec![look(&path, None).map_or_else(|failed| failed, |wish| Done::Chosen(wish.app))],
        Job::Tune(path) => vec![look(&path, None).map_or_else(|failed| failed, Done::Tuned)],
        Job::Start(start) if start.app.evo() != 0 => vec![run_on_evo(start)],
        Job::Start(start) => vec![match begin(&start) {
            Ok(None) => Done::Started(start.app, start.group),
            Ok(Some(pid)) => Done::Video(pid, start.open),
            Err(why) => Done::Refused(Some(why)),
        }],
        // Игры Evo лежат где угодно, обычных мест у них нет.
        Job::Near(app, open) if app.evo() != 0 => vec![Done::Lost(app, open)],
        Job::Near(app, open) => {
            let near = || {
                let (files, programs) = (Files::open()?, Service::open("programs")?);
                let same = |other: App| hunt::compare(&programs, &app, &other.path).filter(|hit| hit.same).map(|hit| hit.path);
                Ok::<_, Error>(apps(&files)?.0.into_iter().find_map(same))
            };
            vec![match near().unwrap_or(None) {
                Some(to) => Done::Moved(Move { from: app.path, to, open }),
                None => Done::Lost(app, open),
            }]
        }
        Job::Check(wish, before) => {
            let gone = Files::open().is_ok_and(|files| place(&files, &before) == Place::Gone);
            vec![if gone { Done::Moved(Move { from: before, to: wish.app.path, open: wish.open }) } else { Done::Looked(Wish { checked: true, ..wish }) }]
        }
        Job::Records(step) => {
            // Папки нет или нет её диска — записей нет. А «не прочлось» — это не «нет»: ярлык остаётся где был, и в другой раз спросим снова.
            let is = |app: &str| match Files::open()?.info(&records(app)) {
                Err(Error::NOT_FOUND | Error::NO_MEDIA) => Ok(false),
                info => info.map(|info| info.folder),
            };
            vec![match is(&step.from).and_then(|old| Ok(old && !is(&step.to)?)) {
                Ok(left) => Done::Records(step, left),
                Err(error) => Done::Failed("error.records", format!("{} ({error})", records(&step.from))),
            }]
        }
        Job::Carry(step) => vec![match carry(&records(&step.from), &records(&step.to)) {
            Ok(()) => Done::Records(step, false),
            Err(error) => Done::Failed("error.records", format!("{} ({error})", records(&step.from))),
        }],
        Job::Show(interface, what) => show(interface, APP_OPEN, &what),
        Job::Reveal(what) => show("app.files", APP_SHOW, &what),
        // FILES_REAL проверяет существование цели. Если ссылку успели заменить обычным файлом, показывать его не надо.
        Job::Locate(path) => match Files::open().and_then(|files| files.real(&path)) {
            Ok(target) if target != path => show("app.files", APP_SHOW, &target),
            Err(error @ (Error::BUSY | Error::NO_MEDIA)) => vec![failed(error, &path)],
            _ => vec![Done::Failed("error.location", path)],
        },
        Job::Folder(path) => {
            // Сначала сама SYSTEM31, потом папка в ней. Уже есть — хорошо.
            let make = |path: &str| match Files::open()?.create_folder(path) {
                Ok(()) | Err(Error::EXISTS) => Ok(()),
                Err(error) => Err(error),
            };
            let made = make(path.rsplit_once('/').map_or("/", |(above, _)| above)).and_then(|()| make(&path));
            made.err().map(|error| Done::Failed("error.folder", format!("{path} ({error})"))).into_iter().collect()
        }
        Job::Commander(sure) => {
            match interrupt::check() {
                Ok(Some(info)) => return vec![Done::Blocked(Job::Commander(sure), info)],
                Err(error) => return vec![failed(error, "")],
                Ok(None) => {}
            }
            let mut disk = 0;
            let mut call = || {
                let (status, answer) = Service::open("wc")?.attempt(Call::new(WC_RUN).args([sure.into(), 0, 0, 0]));
                disk = answer.ret[1];
                status.map(drop)
            };
            let done = call();
            if let Err(error) = done && let Some(info) = interrupt::conflict(error) {
                return vec![Done::Blocked(Job::Commander(sure), info)];
            }
            if done.is_err() && disk != 0 && done != Err(Error::BUSY) {
                return vec![Done::Unsaved(Again::Commander, volume(disk - 1))];
            }
            let why = |error| match error {
                Error::NO_MEDIA => "error.wc.evo",
                Error::NOT_FOUND => "error.wc.file",
                _ => "error.start",
            };
            done.err().map(|error| Done::Failed(why(error), format!("{error}"))).into_iter().collect()
        }
        _ => Vec::new(),
    }
}

/// Номер перемены библиотеки: сменили категорию программы — он другой. Диски из-за этого вопроса она не обходит.
fn change() -> Option<u32> {
    Library::open().and_then(|library| library.state(LIBRARY_PROGRAMS)).ok().map(|state| state.change)
}
/// Новый список значков; `None` — ничего не изменилось. Список дисков спрашивать дёшево, а папку на диске читаем, только когда
/// диски сменились, на столе лежит программа, а в библиотеке что-то переменилось, или об этом попросили.
fn desktop(folder: String, again: bool) -> Option<Done> {
    let files = Files::open().ok()?;
    let volumes = places::volumes(&files);
    let mut seen = SEEN.lock();
    let same = seen.as_ref().is_some_and(|old| {
        old.folder == folder && places::same(&old.volumes, &volumes) && (old.change.is_none() || old.change == change()) //
    });
    let told = same && seen.as_ref().is_some_and(|old| old.failed);
    if !again && same && !told {
        return None;
    }
    let items = if folder == "/" { Ok(places::disks(&volumes, SYSTEM.load(Ordering::Acquire))) } else { places::folder(&files, &folder, false) };
    let items = items.map(|mut items| {
        places::dress(&files, &mut items);
        items
    });
    let programs = items.as_ref().is_ok_and(|items| items.iter().any(Item::runs));
    let failed = items.is_err();
    *seen = Some(Seen { folder: folder.clone(), volumes, change: if programs { change() } else { None }, failed });
    (again || !(failed && told)).then_some(Done::Desktop(folder, items))
}
/// «Просмотр» оболочка открывает файлом, у «Музыки» в «Пуске» своя плитка.
const READERS: [(&str, &str); 2] = [("viewer", "Viewer.app"), ("music", "Music.app")];

/// Имя программы для файлов, если по этому пути лежит одна из них.
fn reader(path: &str) -> Option<&'static str> {
    let own = crate::shelf::system(path);
    READERS.iter().find(|(_, app)| own && path.rsplit('/').next() == Some(*app)).map(|(name, _)| *name)
}
/// Кто какие файлы открывает: расширение и путь программы. Узнаём вместе со списком программ.
static OPENERS: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

/// Программа, которая сама назвалась хозяйкой таких файлов.
fn opener(files: &Files, path: &str) -> Option<String> {
    let (_, tail) = path.rsplit('/').next()?.rsplit_once('.')?;
    let find = || OPENERS.lock().iter().find(|(known, _)| known.eq_ignore_ascii_case(tail)).map(|(_, app)| app.clone());
    // Программу могли удалить или вынуть её диск: тогда о ней пора узнать заново.
    let here = |app: &String| files.info(app).is_ok_and(|info| info.folder);
    find().filter(here).or_else(|| {
        let _ = apps(files);
        find().filter(here)
    })
}
/// Приложения ищем там, где им и место: в папке APPS каждого диска и в его корне. Программы самой ОС лежат в `SYSTEM31/APPS` — на её диске
/// и, может быть, на других: их тоже показываем, кроме тех, что оболочка открывает сама.
fn apps(files: &Files) -> Result<(Vec<App>, Vec<(String, Passport)>)> {
    let programs = Service::open("programs").ok();
    let (mut found, mut all) = (Vec::new(), Vec::new());
    let usual = files.disks()?.into_iter().flat_map(|volume| [format!("/{}/APPS", volume.name), format!("/{}", volume.name)]);
    for folder in usual.chain(files.system_folders("APPS")) {
        let own = crate::shelf::system(&folder);
        for (name, info) in files.list(&folder).unwrap_or_default() {
            if info.folder && app_name(&name).is_some() && !(own && READERS.iter().any(|(_, app)| *app == name)) {
                let path = format!("{folder}/{name}");
                if files.info(&format!("{path}/program.elf")).err() == Some(Error::NOT_FOUND) {
                    continue; // просто папка с похожим именем: запускать в ней нечего
                }
                let papers = programs.as_ref().and_then(|programs| Passport::of(programs, &path).ok()).unwrap_or_default();
                found.push(App { path: path.clone(), program: papers.get("name").into(), theme: papers.get("theme").into(), ..App::default() });
                all.push((path, papers));
            }
        }
    }
    let opens = |(path, papers): &(String, Passport)| {
        papers.get("opens").split([' ', ',']).filter(|tail| !tail.is_empty()).map(|tail| (tail.into(), path.clone())).collect::<Vec<_>>()
    };
    *OPENERS.lock() = all.iter().flat_map(opens).collect();
    Ok((found, all))
}
/// На месте ли программа, у которой есть ярлык.
fn place(files: &Files, path: &str) -> Place {
    let disk = path[1..].split('/').next();
    let here = |volume: &Volume| Some(volume.name.as_str()) == disk && matches!(volume.state, FILES_VOLUME_READY | FILES_VOLUME_UNKNOWN);
    if !files.volumes().unwrap_or_default().iter().any(here) {
        return Place::NoDisk;
    }
    match files.info(path) {
        Err(Error::NO_MEDIA) => Place::NoDisk,
        Err(Error::NOT_FOUND) => Place::Gone,
        _ => Place::Here,
    }
}
/// Файлы, которые внутри — архив ZIP, хотя для человека они не архивы.
const PAPERS: [&str; 10] = ["docx", "xlsx", "pptx", "odt", "ods", "odp", "epub", "apk", "jar", "ipa"];
fn open(path: String, direct: bool) -> Option<Done> {
    let runs = |path: &str| app_name(path).is_some() || evorun::kind(path) != 0;
    let files = match Files::open() {
        Ok(files) => files,
        Err(error) => return Some(failed(error, &path)),
    };
    let info = match path.as_str() {
        "/" => Info { folder: true, link: false, marks: 0, size: 0, modified: 0 },
        path => match files.info(path) {
            Ok(info) => info,
            Err(Error::NO_MEDIA | Error::NOT_FOUND) if runs(path) => return Some(Done::Absent(path.into(), place(&files, path), String::new())),
            Err(Error::BUSY) if evorun::kind(path) != 0 => return Some(open_busy(path, direct)),
            Err(error) => return Some(failed(error, path)),
        },
    };
    let name = || String::from(path.rsplit('/').next().unwrap_or(""));
    // Всё, что лежит в архиве, помечено «только читать».
    let packed = info.marks & FILES_READ_ONLY != 0 && files.archive_of(&path).is_ok_and(|found| found.is_some_and(|(_, inner)| !inner.is_empty()));
    if packed && info.folder && app_name(&path).is_some() {
        return Some(Done::Failed("error.unpack", name())); // своих записей рядом с собой она там не сохранит
    }
    if runs(&path) && info.folder == app_name(&path).is_some() {
        return Some(look(&path, Some(direct)).map_or_else(|failed| failed, |wish| Done::Looked(Wish { direct, ..wish })));
    }
    if info.folder {
        return at_disks(Job::Show("app.files", path)).pop();
    }
    // Программа могла сама сказать в паспорте, какие файлы она открывает: `opens docx rtf`. Её слово важнее догадки по содержимому: RTF внутри — тоже текст.
    if let Some(app) = opener(&files, &path) {
        return at_disks(Job::With(app, path)).pop();
    }
    // Файл открывает «Просмотр», «Музыка» или «Видео». Что это за файл, знает служба formats — по содержимому, а не по
    // имени. Список песен внутри — обычный текст, но открывают его, чтобы слушать.
    let kind = || Formats::open()?.of_file(&path).map(|about| about.kind);
    let kind = if playlist::is_list(&path) { Ok(FORMATS_SOUND) } else { kind() };
    let reader = match kind {
        // Архив — та же папка. А документы Word и книги внутри тоже ZIP, но человеку нужен документ, а не его потроха.
        Ok(FORMATS_ARCHIVE) if !PAPERS.contains(&extension(&path).to_ascii_lowercase().as_str()) => return at_disks(Job::Show("app.files", path)).pop(),
        Err(Error::DENIED) if packed => return Some(Done::Failed("error.locked", name())),
        Err(Error::BAD_VALUE) if packed => return Some(Done::Failed("error.damaged", name())),
        Err(Error::NO_OPERATION) if packed => return Some(Done::Failed("error.method", name())),
        Ok(FORMATS_PICTURE | FORMATS_TEXT) => Some(READERS[0]),
        Ok(FORMATS_SOUND) => Some(READERS[1]),
        Ok(FORMATS_VIDEO) => return Some(Done::View { path, name: "video", app: video_player(&files) }),
        _ => None,
    };
    if let Some((name, app)) = reader {
        return Some(Done::View { path, name, app: own(&files, app) });
    }
    // Готовой программы для такого файла нет: спросим человека, чем его открыть.
    Some(Done::With(path))
}
/// Плеер на карте лежит в SYSTEM31/APPS. При смене карты заново проверяем
/// имя программы. Разрешение на чтение файлов спрашиваем при обычном запуске.
fn video_player(files: &Files) -> Option<String> {
    let programs = Service::open("programs").ok()?;
    files.system_folders("APPS").into_iter().filter(|folder| !folder.starts_with("/sys/")).find_map(|folder| {
        let path = format!("{folder}/Video.app");
        if !files.info(&format!("{path}/program.elf")).is_ok_and(|info| !info.folder) {
            return None;
        }
        let info = about(&programs, PROGRAMS_ABOUT, &path).ok()?;
        (word(&info.name) == "video").then_some(path)
    })
}
/// Где лежит программа самой ОС: папка `SYSTEM31/APPS` есть на её диске и может быть на любом другом.
fn own(files: &Files, app: &str) -> Option<String> {
    let places = files.system_folders("APPS").into_iter().map(|folder| format!("{folder}/{app}"));
    places.into_iter().find(|app| files.info(app).is_ok_and(|info| info.folder))
}
/// Что о приложении говорит служба `programs`: `code` — `PROGRAMS_LOOK` или быстрый `PROGRAMS_ABOUT`.
pub fn about(programs: &Service, code: u32, path: &str) -> Result<programs_about> {
    programs.read(Call::new(code).send(path.as_bytes()))
}
/// Что это за программа и каких прав ей не хватает. Путь — настоящий: на столе могла лежать ссылка.
fn look(path: &str, opening: Option<bool>) -> Result<Wish, Done> {
    let wish = |app, rights, lost| Wish { app, rights, lost, doubt: None, sure: false, direct: false, checked: false, open: String::new() };
    let mut evo = evorun::kind(path) != 0;
    let mut look = || {
        let path = Files::open()?.real(path)?;
        evo = evorun::kind(&path) != 0;
        if evo {
            let about = Evorun::open()?.look(&path)?;
            if let Some(key) = play::trouble(about.problem) {
                return Ok(Err(Done::Failed(key, path.rsplit('/').next().unwrap_or("").into())));
            }
            let lost = evorun::is_disk(about.kind) && about.saves == 0;
            let app = App { program: about.title().into(), theme: "games".into(), mark: about.mark, path, ..App::default() };
            return Ok(Ok(wish(app, String::new(), lost)));
        }
        let about = about(&Service::open("programs")?, PROGRAMS_LOOK, &path)?;
        if about.answer == PROGRAMS_NEVER {
            return Ok(Err(Done::Failed("error.never", word(&about.name).into())));
        }
        let asks = if about.answer == 0 { String::new() } else { word(&about.rights).into() };
        let programs = Service::open("programs")?;
        let papers = Passport::of(&programs, &path).unwrap_or_default();
        let doubt = Doubt::of(&programs, &path, about.answer, &papers);
        let app = App { path, program: word(&about.name).into(), theme: word(&about.theme).into(), mark: about.mark, papers, ..App::default() };
        Ok(Ok(Wish { doubt, ..wish(app, asks, false) }))
    };
    match (look(), opening) {
        (Err(Error::BUSY), Some(direct)) if evo => Err(open_busy(path, direct)),
        (result, _) => result.unwrap_or_else(|error| Err(failed(error, path))),
    }
}
/// Занят сам носитель игры: открыть её для чтения заголовка ещё не удалось.
fn open_busy(path: &str, direct: bool) -> Done {
    match interrupt::conflict(Error::BUSY) {
        Some(info) => Done::Blocked(Job::Open(path.into(), direct), info),
        None => failed(Error::BUSY, path),
    }
}
/// Запустить приложение.
fn begin(start: &Start) -> core::result::Result<Option<u32>, (&'static str, String)> {
    let app = &start.app;
    let programs = Service::open("programs").map_err(|error| why(error, &app.path))?;
    if start.allow {
        consent(&programs, start)?;
    }
    let mut missing = [0; 32];
    // После пути и нуля — параметры запуска: путь файла, который программе дали открыть.
    let order = [app.path.as_bytes(), b"\0", start.open.as_bytes()].concat();
    let (status, answer) = programs.attempt(Call::new(PROGRAMS_START).send(&order).receive(&mut missing));
    if status == Err(Error::EXISTS) && answer.ret[0] != 0 && app.program == "video" {
        return Ok(Some(answer.ret[0]));
    }
    status.map(|_| None).map_err(|error| refusal(error, answer.ret[0], word(&missing[..answer.size]), &app.path))
}
/// Человек решил сразу всё: права и насколько далеко пускать в сеть. Запишутся либо оба решения, либо ни одно. Правило сети — первым: программа не должна
/// успеть выйти дальше, чем ей разрешили.
fn consent(programs: &Service, start: &Start) -> core::result::Result<(), (&'static str, String)> {
    let app = &start.app;
    let rule = || {
        let settings = Settings::open()?;
        let Some(access) = start.access else { return Ok(None) };
        let before = Access::of(&settings, &app.program)?;
        if before != access {
            access.give(&settings, &app.program)?;
        }
        Ok::<_, Error>((before != access).then_some((settings, before)))
    };
    let changed = rule().map_err(|error| ("error.rule", format!("{} ({error})", app.name())))?;
    programs.call(Call::new(PROGRAMS_ALLOW).send(&[&app.mark[..], app.path.as_bytes()].concat())).map(drop).map_err(|error| {
        if let Some((settings, before)) = changed {
            let _ = before.give(&settings, &app.program);
        }
        refusal(error, 0, "", &app.path)
    })
}
/// Почему служба `programs` не запустила: ключ слов и подробность. `number` и `missing` она прикладывает к отказу (`abi/programs.h`).
fn refusal(error: Error, number: u32, missing: &str, path: &str) -> (&'static str, String) {
    let name = path.rsplit('/').next().unwrap_or("");
    match error {
        Error::ABSENT if !missing.is_empty() => ("error.needs", format!("{name}: {missing}")),
        Error::DENIED if number == PROGRAMS_NEVER => ("error.never", format!("{name}: {missing}")),
        // Пока человек решал, файл стал другим: решение было не о нём.
        Error::CHANGED => ("error.changed", name.into()),
        Error::DENIED if number != 0 => ("error.changed", name.into()),
        _ => why(error, path),
    }
}
/// Запустить игру Evo. Возвращается, когда Evo уже у неё: грузиться она может и десять секунд.
fn run_on_evo(start: Start) -> Done {
    let app = &start.app;
    match interrupt::check() {
        Ok(Some(info)) => return Done::Blocked(Job::Start(start), info),
        Err(error) => return Done::Refused(Some(why(error, &app.path))),
        Ok(None) => {}
    }
    let trouble = match Evorun::open().map(|evo| evo.start(&app.path, app.choice, start.unsaved)) {
        Err(error) => return Done::Refused(Some(why(error, &app.path))),
        Ok(Ok(())) => return Done::Started(start.app, start.group),
        Ok(Err(trouble)) => trouble,
    };
    if let Some(info) = interrupt::conflict(trouble.error) {
        return Done::Blocked(Job::Start(start), info);
    }
    if trouble.why == EVORUN_E_DISK && trouble.error != Error::BUSY {
        return Done::Unsaved(Again::Game(start), volume(trouble.detail));
    }
    let name = app.path.rsplit('/').next().unwrap_or("");
    Done::Refused((trouble.error != Error::STOPPED).then(|| play::refusal(&trouble, name).unwrap_or_else(|| why(trouble.error, &app.path))))
}
/// Имя тома по его номеру в списке `files`.
fn volume(number: u32) -> String {
    let volumes = Files::open().and_then(|files| files.volumes()).unwrap_or_default();
    volumes.into_iter().nth(number as usize).map_or_else(|| "evo".into(), |volume| volume.name)
}
/// Папка записей приложения: `data/Имя` рядом с ним. Так её находит и служба `programs`.
fn records(app: &str) -> String {
    let (folder, name) = app.rsplit_once('/').unwrap_or(("", app));
    format!("{folder}/data/{}", app_name(name).unwrap_or(name))
}
/// Перенести папку. На том же диске она просто получает новое место, на другой — копируется, и лишь потом прежняя удаляется.
fn carry(from: &str, to: &str) -> Result {
    let files = Files::open()?;
    let disk = |path: &str| path[1..].split('/').next().map(String::from);
    match files.create_folder(to.rsplit_once('/').map_or("", |(folder, _)| folder)) {
        Err(Error::EXISTS) => {}
        done => done?,
    }
    if disk(from) == disk(to) {
        return files.rename(from, to);
    }
    let (part, mut step) = (format!("{to}.part"), |_: &str, _| true);
    let mut tree = Tree { files: &files, step: &mut step };
    let copied = tree.copy(from, &part).map_err(|(error, _)| error).and_then(|()| files.rename(&part, to));
    if copied.is_err() {
        let _ = tree.remove(&part);
        return copied;
    }
    let _ = tree.remove(from); // не удалилась — не беда: программа уже берёт новую
    Ok(())
}
pub fn word(text: &[u8]) -> &str {
    let end = text.iter().position(|&byte| byte == 0).unwrap_or(text.len());
    core::str::from_utf8(&text[..end]).unwrap_or("?")
}
fn failed(error: Error, path: &str) -> Done {
    if error == Error::BUSY && path.starts_with('/') {
        let lang = Settings::open().and_then(|s| s.get("shell.language")).unwrap_or_default();
        return match os::files::busy_message(path, &lang, false) {
            Some(message) => Done::DiskBusy(message),
            None => Done::Failed("error.busy", path.into()),
        };
    }
    let (key, more) = why(error, path);
    Done::Failed(key, more)
}
/// Почему не вышло: ключ слов и подробность.
fn why(error: Error, path: &str) -> (&'static str, String) {
    let key = match error {
        Error::NO_MEDIA => "error.media",
        Error::NOT_FOUND => "error.lost",
        Error::BAD_MODULE => "error.module",
        Error::NEWER => "error.newer",
        Error::NO_MEMORY => "error.memory",
        Error::DENIED => "error.denied",
        Error::EXISTS => "error.taken",
        _ => "error.start",
    };
    (key, format!("{} ({error})", path.rsplit('/').next().unwrap_or("")))
}

// ---- Wi-Fi ----

pub fn air(job: Job, tell: &dyn Fn(Done)) {
    for done in on_air(job) {
        tell(done);
    }
}
/// Открыт ли доступ к файлам и какой у нас адрес в местной сети.
fn shares() -> Done {
    let one = |(_, interface, _): (&str, &str, &str)| {
        let answer = Service::open(interface).and_then(|share| share.call(Call::new(SHARE_STATE).timeout(Duration::from_secs(2))));
        answer.map_or(Share::default(), |answer| Share { state: answer.ret[0], guests: answer.ret[2] })
    };
    let mut links: Vec<_> = Net::open().map(|net| (0..).map_while(|index| net.link(index)).collect()).unwrap_or_default();
    links.retain(|link| link.flags & NET_ONLINE != 0);
    let main = links.iter().find(|link| link.flags & NET_MAIN != 0).or(links.first());
    let address = main.map_or(String::new(), |link| link.address.map(|byte| format!("{byte}")).join("."));
    // Имя, под которым плату находит Проводник Windows: служба smb отвечает на него, пока доступ открыт.
    let name = main.map_or(String::new(), |link| netbios_name(&link.name));
    Done::Shares(SHARES.map(one), address, name)
}
fn offer() -> Option<String> {
    let mut offer = [update_offer::default()];
    let answer = Service::open("update").and_then(|update| {
        update.call(Call::new(UPDATE_CHECK).receive(bytes_of_mut(&mut offer)).timeout(Duration::from_secs(60))) // долго, но поток свой
    });
    match answer {
        Ok(answer) if answer.ret[0] == 1 => Some(word(&offer[0].version).into()),
        Ok(_) => Some(String::new()),
        Err(_) => None, // нет сети, сервер молчит или выпусков ещё нет: спросим позже
    }
}
fn core(order: u32) -> Vec<Done> {
    if order == UPDATE_TANG_WRITE {
        match interrupt::check() {
            Ok(Some(info)) => return vec![Done::Blocked(Job::Core(order), info)],
            Err(error) => return vec![Done::Failed("core.failed", format!("{error}"))],
            Ok(None) => {}
        }
    }
    let asked = Service::open("update").and_then(|update| update.call(Call::new(UPDATE_TANG).args([order, 0, 0, 0]).timeout(Duration::from_secs(20))));
    match asked {
        Err(error) if order == UPDATE_TANG_WRITE => vec![match interrupt::conflict(error) {
            Some(info) => Done::Blocked(Job::Core(order), info),
            None => Done::Failed("core.failed", format!("{error}")),
        }],
        Ok(_) if order == UPDATE_TANG_WRITE => Vec::new(), // дальше погаснет экран, а чем кончилось, спросим, когда он вернётся
        asked => vec![Done::Core(asked.ok().map(|answer| (answer.ret[0], answer.ret[1], answer.ret[2] != 0)))],
    }
}
fn on_air(job: Job) -> Vec<Done> {
    if let Job::Core(order) = job {
        return core(order);
    }
    if matches!(job, Job::Shares) {
        return vec![shares()];
    }
    if matches!(job, Job::Update) {
        return vec![Done::Update(offer())];
    }
    let Ok(wifi) = Service::open("wifi") else { return vec![Done::Networks(Err(Error::ABSENT))] };
    match job {
        Job::Switch(on) => {
            let _ = wifi.call(Call::new(WIFI_SWITCH).args([u32::from(on), 0, 0, 0]));
            Vec::new()
        }
        Job::Scan => {
            const MOST: usize = 24;
            let mut raw = vec![0; MOST * size_of::<wifi_network>()];
            let heard = wifi.call(Call::new(WIFI_SCAN).receive(&mut raw).timeout(Duration::from_secs(20)));
            let networks = heard.map(|answer| {
                let (each, _) = raw[..answer.size].as_chunks::<{ size_of::<wifi_network>() }>();
                each.iter()
                    .map(|bytes| unsafe { core::ptr::read_unaligned(bytes.as_ptr().cast::<wifi_network>()) })
                    .filter(|network| network.name[0] != 0)
                    .collect()
            });
            vec![Done::Networks(networks)]
        }
        Job::Join(name, password) => {
            let mut why = 0;
            let joined = wifi.call(Call::new(WIFI_JOIN).send([name, password].join("\0").as_bytes()).timeout(Duration::from_secs(45)));
            if joined.is_err() {
                let state = wifi.call(Call::new(WIFI_STATE).timeout(Duration::from_secs(2)));
                why = state.map_or(0, |state| state.ret[1]).max(1);
            }
            vec![Done::Joined(why)]
        }
        _ => Vec::new(),
    }
}
