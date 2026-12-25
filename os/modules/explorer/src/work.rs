//! Всё, что ходит на диски: прочитать папку, скопировать, перенести, удалить. Работает в своём потоке, окно при этом не замирает.
use crate::{
    places::{self, Item},
    tree::{self, Tree},
};
use core::sync::atomic::{AtomicBool, Ordering};
use os::{
    Error, Result,
    alloc::{format, string::String, vec::Vec},
    files::{Files, Volume},
    worker::Worker,
};

pub static DISKS: Worker<Job, Done> = Worker::new();
/// Человек нажал «Отмена»: бросить начатое.
pub static STOP: AtomicBool = AtomicBool::new(false);
/// Показывать и спрятанные файлы.
pub static HIDDEN: AtomicBool = AtomicBool::new(false);
/// Показывать ли диск самой ОС.
pub static SYSTEM: AtomicBool = AtomicBool::new(false);

/// Копирование или перенос.
#[derive(Clone)]
pub struct Copy {
    pub from: Vec<String>,
    /// В какую папку.
    pub to: String,
    pub moving: bool,
    /// Что делать, если такое имя там уже есть: `None` — спросить.
    pub replace: Option<bool>,
}
pub enum Job {
    /// Прочитать папку для панели. `select` — на каком имени потом стоять.
    List {
        panel: usize,
        path: String,
        select: Option<String>,
        back: bool,
    },
    Volumes,
    Copy(Copy),
    Delete(Vec<String>),
    /// Новая папка: путь.
    Folder(String),
    Rename(String, String),
}
pub struct Listed {
    pub panel: usize,
    pub path: String,
    pub select: Option<String>,
    pub back: bool,
    pub items: Result<Vec<Item>>,
    pub read_only: bool,
    /// Свободно на диске, КБ.
    pub free: Option<u32>,
}
pub enum Done {
    Listed(Listed),
    Volumes(Vec<Volume>),
    /// Столько имён в той папке уже есть: заменить или оставить?
    Exists(Copy, usize),
    /// Что делается сейчас и сколько сделано, байты.
    Progress(String, u64, u64),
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
        Job::List { panel, path, select, back } => {
            let volumes = places::volumes(&files);
            let items = if path == "/" {
                Ok(places::disks(&volumes, SYSTEM.load(Ordering::Acquire)))
            } else {
                places::folder(&files, &path, HIDDEN.load(Ordering::Acquire))
            };
            // На диске ОС — её собственные файлы и настройки: здесь, как по FTP и SMB, его можно только читать.
            let read_only = path == "/" || volume_of(&path) == "sys" || volumes.iter().any(|volume| volume.name == volume_of(&path) && volume.read_only);
            let mut listed = Listed { panel, select, back, items, read_only, free: None, path };
            // Свободное место на большом диске Evo считается секунды: сначала показать папку.
            let quick = volumes.iter().any(|volume| volume.name == volume_of(&listed.path) && !volume.slow && !volume.read_only);
            if quick && listed.items.is_ok() {
                listed.free = files.space(&listed.path).ok().map(|(_, free)| free);
            }
            tell(Done::Listed(listed));
        }
        Job::Folder(path) => tell(Done::Finished(match files.create_folder(&path) {
            Ok(()) => Ok(Some(name_of(&path).into())),
            Err(error) => Err((why(error), name_of(&path).into())),
        })),
        Job::Rename(from, to) => {
            // Служба заменила бы файл с таким именем молча. Другой регистр букв — то же имя.
            let taken = from.to_lowercase() != to.to_lowercase() && files.info_itself(&to).is_ok();
            let done = if taken { Err(Error::EXISTS) } else { files.rename(&from, &to) };
            tell(Done::Finished(done.map(|()| Some(name_of(&to).into())).map_err(|error| (why(error), name_of(&to).into()))));
        }
        Job::Delete(paths) => {
            STOP.store(false, Ordering::Release);
            let mut way = Way { files: &files, tell, done: 0, total: 0, last: 0 };
            let done = paths.iter().try_for_each(|path| way.remove(path));
            tell(Done::Finished(finish(done, None)));
        }
        Job::Copy(copy) => {
            STOP.store(false, Ordering::Release);
            if copy.replace.is_none() {
                let same =
                    copy.from.iter().filter(|from| parent(from) != copy.to && files.info_itself(&format!("{}/{}", copy.to, name_of(from))).is_ok()).count();
                if same > 0 {
                    return tell(Done::Exists(copy, same));
                }
            }
            let mut way = Way { files: &files, tell, done: 0, total: 0, last: 0 };
            let done = way.all(&copy);
            tell(Done::Finished(finish(done, copy.from.first().map(|from| name_of(from).into()))));
        }
    }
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
    fn all(&mut self, copy: &Copy) -> core::result::Result<(), Trouble> {
        self.total = copy.from.iter().map(|from| self.size(from)).sum();
        for from in &copy.from {
            let name = name_of(from);
            if format!("{}/", copy.to).starts_with(&format!("{from}/")) {
                return Err(("error.inside", name.into()));
            }
            let mut to = format!("{}/{name}", copy.to);
            if parent(from) == copy.to {
                if copy.moving {
                    continue;
                }
                to = self.free_name(&to);
            } else if copy.replace == Some(false) && self.files.info_itself(&to).is_ok() {
                self.done += self.size(from);
                continue;
            }
            let fresh = self.files.info_itself(&to).is_err();
            if copy.moving && volume_of(from) == volume_of(&to) && (fresh || self.files.info_itself(from).is_ok_and(|info| !info.folder)) {
                self.step(name)?;
                self.files.rename(from, &to).map_err(|error| (why(error), String::from(name)))?;
                continue;
            }
            self.copy(from, &to)?;
            if copy.moving {
                self.remove(from)?;
            }
        }
        Ok(())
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
