//! Поиск программы, которой нет там, где она была: по всем папкам всех дисков, в своём потоке — рабочий стол живёт дальше.
//!
//! Узнаём её по имени, которым она назвала себя сама, или по имени папки. А та же ли это самая программа, говорит отпечаток. Игру Evo —
//! по имени файла или по отпечатку: его могли и переименовать.
use crate::{
    places::app_name,
    shelf::App,
    work::{self, Done},
};
use core::sync::atomic::{AtomicU32, Ordering};
use os::{
    Service,
    abi::*,
    alloc::{format, string::String, vec, vec::Vec},
    evorun::{self, Evorun},
    files::Files,
    worker::Worker,
};

pub static HUNT: Worker<(u32, App), Done> = Worker::new();
/// Номер поиска, который сейчас нужен. Окно закрыли — он другой, и начатое бросаем.
static WANTED: AtomicU32 = AtomicU32::new(0);
/// Глубже не ходим: таких папок у людей не бывает, а испорченный диск может вести по кругу.
const DEEPEST: usize = 24;

pub enum Step {
    /// Смотрим в этой папке.
    At(String),
    Found(Hit),
    Over,
}
/// Находка.
#[derive(Clone, PartialEq)]
pub struct Hit {
    pub path: String,
    /// Та же самая программа; иначе — её другая версия.
    pub same: bool,
    pub version: u32,
}

/// Начать новый поиск. Ответ — его номер.
pub fn start(app: App) -> u32 {
    let number = stop();
    HUNT.give((number, app));
    number
}
/// Бросить начатое. Ответ — номер, под которым начнут следующий.
pub fn stop() -> u32 {
    WANTED.fetch_add(1, Ordering::AcqRel) + 1
}

/// Та ли это программа, что лежит в `path`? `None` — совсем не она.
pub fn compare(programs: &Service, app: &App, path: &str) -> Option<Hit> {
    let about = work::about(programs, PROGRAMS_ABOUT, path).ok()?;
    let folder = app_name(path.rsplit('/').next()?)?.to_lowercase();
    if app.program != work::word(&about.name) && folder != app.name().to_lowercase() {
        return None;
    }
    let mark = work::about(programs, PROGRAMS_LOOK, path).ok()?.mark;
    Some(Hit { path: path.into(), same: mark == app.mark, version: about.version })
}

/// То же об игре Evo.
fn same_file(evo: &Evorun, app: &App, path: &str) -> Option<Hit> {
    let name = |path: &str| path.rsplit('/').next().unwrap_or("").to_lowercase();
    let same = evo.look(path).ok()?.mark == app.mark;
    (same || name(path) == name(&app.path)).then(|| Hit { path: path.into(), same, version: 0 })
}

pub fn hunt((number, app): (u32, App), tell: &dyn Fn(Done)) {
    let tell = |step| tell(Done::Hunt(number, step));
    if let (Ok(files), Ok(programs)) = (Files::open(), Service::open("programs")) {
        let evo = if app.evo() != 0 { Evorun::open().ok() } else { None };
        let wanted = || WANTED.load(Ordering::Acquire) == number;
        let mut told = 0;
        // Папки, в которых ещё не были. Последняя добавленная — первая на очереди: так их в памяти меньше.
        let mut folders: Vec<String> = files.volumes().unwrap_or_default().iter().rev().map(|volume| format!("/{}", volume.name)).collect();
        while let Some(folder) = folders.pop() {
            if !wanted() {
                return;
            }
            let now = os::clock_us();
            if now > told + 100_000 {
                told = now;
                tell(Step::At(folder.clone()));
            }
            let mut inner = vec![];
            for (name, info) in files.list(&folder).unwrap_or_default() {
                let path = format!("{folder}/{name}");
                if info.link {
                    continue; // ссылка ведёт туда, где мы и так побываем
                }
                if let Some(evo) = evo.as_ref().filter(|_| !info.folder && evorun::kind(&name) == app.evo()) {
                    if !wanted() {
                        return; // в одной папке их бывают сотни
                    }
                    if let Some(hit) = same_file(evo, &app, &path) {
                        tell(Step::Found(hit));
                    }
                } else if !info.folder {
                } else if app_name(&name).is_some() {
                    if let Some(hit) = compare(&programs, &app, &path) {
                        tell(Step::Found(hit));
                    }
                } else if path.matches('/').count() < DEEPEST {
                    inner.push(path);
                }
            }
            inner.reverse();
            folders.append(&mut inner);
        }
    }
    tell(Step::Over);
}
