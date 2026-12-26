//! Долгие дела — в отдельных потоках: стол не должен замирать, пока диск Evo ищет папку или радио слушает эфир.
//!
//! Главный поток кладёт дело в очередь и забирает сделанное: `os::worker`.
use crate::{
    hunt::{self, Step},
    places::{self, Item, app_name},
    play,
    shelf::{App, Place},
    tree::Tree,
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
    net::{Net, netbios_name},
    worker::Worker,
};

pub enum Job {
    /// Что лежит в папке стола. `true` — прочитать заново, даже если диски те же.
    Desktop(String, bool),
    /// Найти приложения на дисках и проверить, на месте ли те, у кого есть ярлык: их пути.
    Apps(Vec<String>),
    /// Открыть файл или папку, как двойным нажатием.
    /// `true` — из «Пуска»: о дискете не спрашивать, как её запускать.
    Open(String, bool),
    /// Узнать, что это за программа, чтобы добавить её в «Пуск» или выбрать, как её запускать.
    Look(String),
    Tune(String),
    /// Запустить. `true` — человек только что разрешил права, о которых оно просит. Группа — куда положить ярлык, если об этом спрашивали.
    Start(App, bool, Option<String>),
    /// Такая же программа есть и в другом месте, там её и помнят. Если оттуда она пропала, значит, переехала сюда.
    Check(Wish, String),
    /// Программы нет там, где она была: нет ли её в другом обычном месте.
    Near(App),
    /// Программа переехала. Остались ли на прежнем месте её записи? Перенести их.
    Records(String, String),
    Carry(String, String),
    /// Показать программу, которая работает всегда: её интерфейс и что в ней открыть.
    Show(&'static str, String),
    Commander,
    Scan,
    Join(String, String),
    Switch(bool),
    /// Кому открыты файлы и по какому адресу.
    Shares,
    /// Спросить сервер, нет ли версии новее.
    Update,
}
/// Что хотят запустить.
#[derive(Clone)]
pub struct Wish {
    pub app: App,
    /// О каких правах приложение просит: пусто — ни о каких или они уже есть.
    pub rights: String,
    /// Игра Evo: то, что она сохранит, пропадёт при сбросе.
    pub lost: bool,
    /// Из «Пуска»: о дискете не спрашивать.
    pub direct: bool,
    /// Уже проверили: это не та, что переехала с другого места.
    pub checked: bool,
}
pub enum Done {
    Desktop(String, Result<Vec<Item>>),
    Apps(Vec<App>, Vec<(String, Place)>),
    /// Эту программу хотят запустить, добавить в «Пуск», выбрать ей параметры.
    Looked(Wish),
    Chosen(App),
    Tuned(Wish),
    Started(App, Option<String>),
    /// Не запустилась: ключ слов и подробность. `None` — передумал сам человек.
    Refused(Option<(&'static str, String)>),
    /// Программы по этому пути нет.
    Absent(String, Place),
    /// Программа переехала: откуда и куда.
    Moved(String, String),
    /// Рядом её нет.
    Lost(App),
    /// На прежнем месте остались записи.
    Records(String, String, bool),
    Hunt(u32, Step),
    /// Не получилось: ключ слов и подробность.
    Failed(&'static str, String),
    Networks(Result<Vec<wifi_network>>),
    /// Вход в сеть: причина неудачи, 0 — вошли.
    Joined(u32),
    /// Доступ к файлам, наш адрес в местной сети и имя NetBIOS.
    Shares([Share; 2], String, String),
    /// Есть новая версия — её имя; пусто — у нас последняя. `None` — спросить не вышло.
    Update(Option<String>),
}
/// Один поток ходит по дискам и запускает программы, другой занят сетью Wi-Fi.
pub static DISKS: Worker<Job, Done> = Worker::new();
pub static AIR: Worker<Job, Done> = Worker::new();

// ---- Диски и программы ----

/// Показывать ли на столе диск самой ОС.
pub static SYSTEM: AtomicBool = AtomicBool::new(false);
static SEEN: Mutex<Option<(String, Vec<Volume>)>> = Mutex::new(None);

pub fn disks(job: Job, tell: &dyn Fn(Done)) {
    for done in at_disks(job) {
        tell(done);
    }
}
fn at_disks(job: Job) -> Vec<Done> {
    match job {
        Job::Desktop(folder, again) => desktop(folder, again).into_iter().collect(),
        Job::Apps(paths) => {
            let Ok(files) = Files::open() else { return vec![Done::Apps(Vec::new(), Vec::new())] };
            let places = paths.into_iter().map(|path| (place(&files, &path), path)).map(|(place, path)| (path, place)).collect();
            vec![Done::Apps(apps(&files).unwrap_or_default(), places)]
        }
        Job::Open(path, direct) => open(path, direct).into_iter().collect(),
        Job::Look(path) => vec![look(&path).map_or_else(|failed| failed, |wish| Done::Chosen(wish.app))],
        Job::Tune(path) => vec![look(&path).map_or_else(|failed| failed, Done::Tuned)],
        Job::Start(app, _, group) if app.evo() != 0 => vec![run_on_evo(&app).map_or_else(Done::Refused, |()| Done::Started(app, group))],
        Job::Start(app, allow, group) => {
            let call = || {
                let programs = Service::open("programs")?;
                if allow {
                    programs.call(Call::new(PROGRAMS_ALLOW).send(&[&app.mark[..], app.path.as_bytes()].concat()))?;
                }
                let mut why = [0; 32];
                programs.call(Call::new(PROGRAMS_START).send(&[app.path.as_bytes(), b"\0"].concat()).receive(&mut why)).map(drop)
            };
            vec![call().map_or_else(|error| Done::Refused(Some(why(error, &app.path))), |()| Done::Started(app.clone(), group))]
        }
        // Игры Evo лежат где угодно, обычных мест у них нет.
        Job::Near(app) if app.evo() != 0 => vec![Done::Lost(app)],
        Job::Near(app) => {
            let near = || {
                let (files, programs) = (Files::open()?, Service::open("programs")?);
                let same = |other: App| hunt::compare(&programs, &app, &other.path).filter(|hit| hit.same).map(|hit| hit.path);
                Ok::<_, Error>(apps(&files)?.into_iter().find_map(same))
            };
            let found = near().unwrap_or(None);
            vec![found.map_or_else(|| Done::Lost(app.clone()), |path| Done::Moved(app.path.clone(), path))]
        }
        Job::Check(wish, before) => {
            let gone = Files::open().is_ok_and(|files| place(&files, &before) == Place::Gone);
            vec![if gone { Done::Moved(before, wish.app.path) } else { Done::Looked(Wish { checked: true, ..wish }) }]
        }
        Job::Records(from, to) => {
            let is = |app: &str| Files::open().is_ok_and(|files| files.info(&records(app)).is_ok_and(|info| info.folder));
            let left = is(&from) && !is(&to);
            vec![Done::Records(from, to, left)]
        }
        Job::Carry(from, to) => match carry(&records(&from), &records(&to)) {
            Ok(()) => vec![Done::Records(from, to, false)],
            Err(error) => vec![Done::Failed("error.records", format!("{} ({error})", records(&from)))],
        },
        Job::Show(interface, what) => {
            let call = || Service::open(interface)?.call(Call::new(APP_OPEN).send(what.as_bytes()).timeout(Duration::from_secs(10))).map(drop);
            // Программа могла как раз закрываться: во второй раз она запустится заново.
            let shown = call().or_else(|error| if error == Error::STOPPED || error == Error::RESTARTED { call() } else { Err(error) });
            shown.err().map(|error| Done::Failed("error.start", format!("{error}"))).into_iter().collect()
        }
        Job::Commander => {
            let call = || Service::open("wc")?.call(Call::new(WC_RUN)).map(drop);
            let why = |error| match error {
                Error::NO_MEDIA => "error.wc.evo",
                Error::NOT_FOUND => "error.wc.file",
                _ => "error.start",
            };
            call().err().map(|error| Done::Failed(why(error), format!("{error}"))).into_iter().collect()
        }
        _ => Vec::new(),
    }
}

/// Новый список значков; `None` — ничего не изменилось. Список дисков спрашивать дёшево, а папку на диске читаем, только когда
/// диски сменились или об этом попросили.
fn desktop(folder: String, again: bool) -> Option<Done> {
    let files = Files::open().ok()?;
    let volumes = places::volumes(&files);
    let mut seen = SEEN.lock();
    if !again && seen.as_ref().is_some_and(|(old, before)| *old == folder && places::same(before, &volumes)) {
        return None;
    }
    let items = if folder == "/" { Ok(places::disks(&volumes, SYSTEM.load(Ordering::Acquire))) } else { places::folder(&files, &folder, false) };
    *seen = Some((folder.clone(), volumes));
    Some(Done::Desktop(folder, items))
}
/// Приложения ищем там, где им и место: в папке APPS каждого диска и в его корне.
fn apps(files: &Files) -> Result<Vec<App>> {
    let programs = Service::open("programs").ok();
    let mut found = Vec::new();
    for volume in files.volumes()? {
        for folder in [format!("/{}/APPS", volume.name), format!("/{}", volume.name)] {
            for (name, info) in files.list(&folder).unwrap_or_default() {
                if info.folder && app_name(&name).is_some() {
                    let path = format!("{folder}/{name}");
                    let about = programs.as_ref().and_then(|programs| about(programs, PROGRAMS_ABOUT, &path).ok()).unwrap_or_default();
                    found.push(App { path, program: word(&about.name).into(), theme: word(&about.theme).into(), mark: about.mark, ..App::default() });
                }
            }
        }
    }
    Ok(found)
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
            Err(Error::NO_MEDIA | Error::NOT_FOUND) if runs(path) => return Some(Done::Absent(path.into(), place(&files, path))),
            Err(error) => return Some(failed(error, path)),
        },
    };
    if runs(&path) && info.folder == app_name(&path).is_some() {
        return Some(look(&path).map_or_else(|failed| failed, |wish| Done::Looked(Wish { direct, ..wish })));
    }
    if info.folder {
        return at_disks(Job::Show("app.files", path)).pop();
    }
    Some(Done::Failed("error.program", path.rsplit('/').next().unwrap_or("").into()))
}
/// Что о приложении говорит служба `programs`: `code` — `PROGRAMS_LOOK` или быстрый `PROGRAMS_ABOUT`.
pub fn about(programs: &Service, code: u32, path: &str) -> Result<programs_about> {
    programs.read(Call::new(code).send(path.as_bytes()))
}
/// Что это за программа и каких прав ей не хватает. Путь — настоящий: на столе могла лежать ссылка.
fn look(path: &str) -> Result<Wish, Done> {
    let wish = |app, rights, lost| Wish { app, rights, lost, direct: false, checked: false };
    let look = || {
        let path = Files::open()?.real(path)?;
        if evorun::kind(&path) != 0 {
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
            return Err(Error::DENIED);
        }
        let asks = if about.answer == PROGRAMS_ASKS { word(&about.rights).into() } else { String::new() };
        let app = App { path, program: word(&about.name).into(), theme: word(&about.theme).into(), mark: about.mark, ..App::default() };
        Ok(Ok(wish(app, asks, false)))
    };
    look().unwrap_or_else(|error| Err(failed(error, path)))
}
/// Запустить игру Evo. Возвращается, когда Evo уже у неё: грузиться она может и десять секунд.
fn run_on_evo(app: &App) -> Result<(), Option<(&'static str, String)>> {
    let evo = Evorun::open().map_err(|error| Some(why(error, &app.path)))?;
    evo.start(&app.path, app.choice).map_err(|trouble| {
        let name = app.path.rsplit('/').next().unwrap_or("");
        (trouble.error != Error::STOPPED).then(|| play::refusal(&trouble, name).unwrap_or_else(|| why(trouble.error, &app.path)))
    })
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
fn on_air(job: Job) -> Vec<Done> {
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
