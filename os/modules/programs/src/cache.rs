//! Системный кэш: копии приложений с медленных дисков на диске побыстрее.
//!
//! НУЖНА ЛИ КОПИЯ. Да, если диск приложения медленный (`FILES_VOLUME_SLOW`), само оно не крошечное, а рядом есть быстрый диск, где
//! хватает места. Диск самой ОС не годится: flash изнашивается от записи. Нет такого диска — нет и кэша, и всё работает как прежде.
//!
//! ГДЕ. `<том>/SYSTEM/CACHE/<имя>-<метка>/`: в папке `app` — само приложение, в файле `index` — опись, с которой копия сделана. Опись
//! пишется последней. Копия годится, только если опись точно такая, какой её составили бы сейчас: те же файлы, их размеры и время.
//! Приложение обновили, карту сменили, копирование прервали — опись не сойдётся, и копия больше не нужна.
//!
//! НЕ МЕШАТЬ. Копируем после запуска, самым неспешным потоком и с паузами: медленный диск свободен хотя бы три четверти времени. А пока
//! читается другое приложение, копирование стоит.
use crate::{
    app::settled,
    hex::{Mark, from_letters, letters},
    running::Hold,
    sha256::sha256,
};
use core::{
    fmt::Write,
    sync::atomic::{AtomicBool, AtomicU32, Ordering::SeqCst},
    time::Duration,
};
use os::{
    Error, FOREVER, Mutex, Result,
    abi::*,
    alloc::{collections::VecDeque, format, string::String, vec, vec::Vec},
    clock_us,
    files::{Files, Volume},
    time::Clock,
};

const HEAD: &str = "VDAC4 OS application copy 1\n";
const HOME: &str = "SYSTEM/CACHE";
/// Меньше этого прочтётся и так.
const SMALL: u64 = 256 * 1024;
const FILES: usize = 1000;
const DEPTH: usize = 8;
const PART: usize = 64 * 1024;
/// Время последнего запуска отмечаем не чаще раза в час: лишние записи диску ни к чему.
const HOUR: u32 = 3600;

pub struct Cache {
    files: &'static Files,
    /// Каким приложениям, может быть, нужна копия: путь и SHA-256 запущенной программы.
    wishes: Mutex<VecDeque<(String, Mark)>>,
    count: AtomicU32,
    busy: AtomicBool,
}

/// Опись приложения.
#[derive(PartialEq, Eq)]
struct List {
    text: String,
    parts: Vec<Part>,
    bytes: u64,
}
#[derive(PartialEq, Eq)]
struct Part {
    path: String, // «/res/a.txt» от папки приложения
    kind: Kind,
    modified: u32,
}
#[derive(PartialEq, Eq, Clone, Copy)]
enum Kind {
    Folder,
    File(u64),
    Link,
}

fn volume_of(path: &str) -> &str {
    path[1..].split('/').next().unwrap_or("")
}
fn hidden(why: Error) -> bool {
    matches!(why, Error::NO_MEDIA | Error::NO_SPACE | Error::STOPPED | Error::RESTARTED)
}

impl List {
    /// `None` — такое приложение в кэш не годится: у файла неизвестно время, их слишком много или папки слишком глубоки.
    fn read(files: &Files, bundle: &str) -> Result<Option<List>> {
        let (mut list, mut folders) = (List { text: String::new(), parts: Vec::new(), bytes: 0 }, vec![(String::new(), 0)]);
        while let Some((folder, depth)) = folders.pop() {
            let mut inside = files.list(&format!("{bundle}{folder}"))?;
            inside.sort_by(|a, b| a.0.cmp(&b.0));
            for (name, info) in inside {
                let path = format!("{folder}/{name}");
                let kind = if info.folder {
                    Kind::Folder
                } else if info.link {
                    Kind::Link
                } else {
                    Kind::File(info.size)
                };
                if list.parts.len() == FILES || depth == DEPTH || (info.modified == 0 && !info.folder) {
                    return Ok(None);
                }
                let _ = match kind {
                    Kind::Folder => writeln!(list.text, "D {path}"),
                    _ => writeln!(list.text, "{} {} {} {path}", if info.link { 'L' } else { 'F' }, info.size, info.modified),
                };
                if info.folder {
                    folders.push((path.clone(), depth + 1));
                } else {
                    list.bytes += info.size;
                }
                list.parts.push(Part { path, kind, modified: info.modified });
            }
        }
        Ok(Some(list))
    }
    fn index(&self, bundle: &str, mark: &Mark) -> String {
        format!("{HEAD}{}\n{}\n{}end\n", small(bundle), letters(mark), self.text)
    }
    /// Копия сделана ровно с этого? Тогда её SHA-256 программы.
    fn matches(&self, bundle: &str, index: &[u8]) -> Option<Mark> {
        let index = core::str::from_utf8(index).ok()?;
        let mark = from_letters(index.strip_prefix(HEAD)?.split_once('\n')?.1.get(..64)?)?;
        (self.index(bundle, &mark) == index).then_some(mark)
    }
}

impl Cache {
    pub fn new(files: &'static Files) -> Cache {
        Cache { files, wishes: Mutex::new(VecDeque::new()), count: AtomicU32::new(0), busy: AtomicBool::new(false) }
    }

    // ---- Для загрузчика ----

    /// Годная копия этого приложения.
    pub fn find(&self, bundle: &str) -> Option<(Hold, Mark)> {
        let volumes = self.volumes(bundle);
        if volumes.is_empty() {
            return None; // чаще всего так: диск не медленный или копировать некуда
        }
        let list = List::read(self.files, bundle).ok()??;
        volumes.iter().find_map(|volume| {
            let hold = Hold::new(&place(&volume.name, bundle)); // раньше, чем смотреть: иначе её могли бы удалить прямо сейчас
            let index = format!("{}/index", hold.path());
            let mark = list.matches(bundle, &self.files.read(&index).ok()?)?;
            self.used(&index);
            Some((hold, mark))
        })
    }
    /// Копия оказалась не той.
    pub fn spoiled(&self, hold: Hold) {
        let path = String::from(hold.path());
        drop(hold);
        os::warn!("the copy in {path} is damaged");
        self.remove(&path);
    }
    /// Приложение запустили с медленного диска: может быть, стоит сделать копию.
    pub fn wish(&self, bundle: String, mark: Mark) {
        let mut wishes = self.wishes.lock();
        if wishes.len() < 4 && !wishes.iter().any(|other| other.0 == bundle) {
            wishes.push_back((bundle, mark));
            drop(wishes);
            self.count.fetch_add(1, SeqCst);
            let _ = os::wake(&self.count, 1);
        }
    }
    /// Загрузчик читает диск: копирование подождёт.
    pub fn busy(&self, yes: bool) {
        self.busy.store(yes, SeqCst);
    }
    /// Отметить время запуска: по нему видно, какая копия нужна меньше других.
    fn used(&self, index: &str) {
        let Some(now) = Clock::open().ok().and_then(|clock| clock.now()) else { return };
        if self.files.info(index).is_ok_and(|info| now.seconds.abs_diff(info.modified) > HOUR) {
            let _ = self.files.set(index, Some(now.seconds), None);
        }
    }

    // ---- Диски ----

    /// Где может лежать копия. Пусто — кэш этому приложению не нужен или негде его держать.
    fn volumes(&self, bundle: &str) -> Vec<Volume> {
        let Ok(mut all) = self.files.volumes() else { return Vec::new() };
        let own = volume_of(bundle);
        if !all.iter().any(|volume| volume.name.eq_ignore_ascii_case(own) && volume.slow) {
            return Vec::new();
        }
        if all.iter().any(|volume| volume.state == FILES_VOLUME_UNKNOWN) {
            for volume in all.iter().filter(|volume| volume.state == FILES_VOLUME_UNKNOWN) {
                let _ = self.files.check(&format!("/{}", volume.name)); // диск ещё не читали: какой он, неизвестно
            }
            all = self.files.volumes().unwrap_or_default();
        }
        all.retain(|volume| volume.state == FILES_VOLUME_READY && !volume.slow && !volume.read_only && volume.name != "sys");
        all
    }
    /// Освободить место: сперва недоделанные копии, потом те, что дольше всех не запускали.
    fn make_room(&self, volume: &str, bytes: u64, mine: &str) -> Result<bool> {
        let need = (bytes / 1024) as u32;
        loop {
            let (total, free) = self.files.space(&format!("/{volume}"))?;
            if need > total / 4 {
                return Ok(false);
            }
            if free >= need + total / 10 {
                return Ok(true); // десятую часть диска кэш не занимает никогда
            }
            let mut old = self.copies(volume);
            old.retain(|(_, path)| path != mine);
            old.sort();
            if !old.iter().any(|(_, path)| self.remove(path)) {
                return Ok(false);
            }
        }
    }
    /// Копии на этом диске: когда приложение запускали в последний раз и где копия.
    fn copies(&self, volume: &str) -> Vec<(u32, String)> {
        let home = format!("/{volume}/{HOME}");
        let folders = self.files.list(&home).unwrap_or_default().into_iter().filter(|(_, info)| info.folder);
        let copy = |(name, _)| {
            let path = format!("{home}/{name}");
            let index = format!("{path}/index");
            self.is_ours(&index).then(|| self.files.info(&index).ok().map(|info| (info.modified, path)))?
        };
        folders.filter_map(copy).collect()
    }
    /// Человек попросил убрать все копии. Ответ — сколько килобайтов освободилось.
    pub fn clean(&self) -> u32 {
        let volumes = self.files.volumes().unwrap_or_default();
        let ready = volumes.iter().filter(|volume| volume.state == FILES_VOLUME_READY && !volume.read_only && volume.name != "sys");
        ready.map(|volume| self.clean_volume(&volume.name)).fold(0, u32::saturating_add)
    }
    fn clean_volume(&self, volume: &str) -> u32 {
        let free = || self.files.space(&format!("/{volume}")).map_or(0, |(_, free)| free);
        let before = free();
        let gone = self.copies(volume).iter().filter(|(_, path)| self.remove(path)).count();
        if gone > 0 { free().saturating_sub(before) } else { 0 }
    }
    /// Папку с таким файлом сделали мы. Остальное в SYSTEM/CACHE — чужое.
    fn is_ours(&self, index: &str) -> bool {
        let mut head = [0; HEAD.len()];
        self.files.file(index, FILES_FOR_READ).and_then(|file| file.read_at(0, &mut head)).is_ok_and(|got| head[..got] == *HEAD.as_bytes())
    }
    /// Удалить копию, если она сейчас не нужна. Первой — опись: без неё копия уже не копия.
    fn remove(&self, path: &str) -> bool {
        let mut gone = false;
        Hold::if_free(path, || gone = matches!(self.files.remove(&format!("{path}/index")), Ok(()) | Err(Error::NOT_FOUND)));
        gone && self.remove_tree(path).is_ok()
    }
    fn remove_tree(&self, top: &str) -> Result {
        let mut folders = vec![(String::from(top), false)];
        while let Some((folder, emptied)) = folders.pop() {
            if emptied {
                self.files.remove(&folder)?;
                continue;
            }
            let inside = match self.files.list(&folder) {
                Err(Error::NOT_FOUND) => continue,
                other => other?,
            };
            folders.push((folder.clone(), true));
            for (name, info) in inside {
                let path = format!("{folder}/{name}");
                if info.folder { folders.push((path, false)) } else { self.files.remove(&path)? }
            }
        }
        Ok(())
    }

    // ---- Копирование ----

    pub fn work(&self) {
        loop {
            let seen = self.count.load(SeqCst);
            let Some((bundle, mark)) = self.wishes.lock().pop_front() else {
                let _ = os::wait(&self.count, seen, FOREVER);
                continue;
            };
            match self.copy(&bundle, &mark) {
                Ok(Some(path)) => os::info!("{bundle} will start faster: its copy is in {path}"),
                Ok(None) => {}
                Err(why) if hidden(why) => {}
                Err(why) => os::warn!("{bundle} was not copied for faster starts: {why}"),
            }
        }
    }
    fn copy(&self, bundle: &str, mark: &Mark) -> Result<Option<String>> {
        let volumes = self.volumes(bundle);
        if volumes.is_empty() {
            return Ok(None);
        }
        let Some(mut list) = List::read(self.files, bundle)? else { return Ok(None) };
        // Приложение, может быть, как раз сейчас кладут на диск. Подождём, пока время всех файлов станет чуть старше: иначе следующая
        // правка его не изменит, и копия навсегда останется с прежним файлом.
        for turn in 0.. {
            if list.parts.iter().all(|part| part.kind == Kind::Folder || settled(part.modified)) {
                break;
            }
            if turn == 10 {
                return Ok(None);
            }
            os::sleep(Duration::from_secs(4));
            let Some(now) = List::read(self.files, bundle)? else { return Ok(None) };
            list = now;
        }
        if list.bytes < SMALL {
            return Ok(None);
        }
        // Файл занимает на диске целое число кусков: добавим по 32 КБ на каждый.
        let room = list.bytes + list.parts.len() as u64 * 32 * 1024;
        for volume in volumes {
            let path = place(&volume.name, bundle);
            if self.files.read(&format!("{path}/index")).is_ok_and(|index| list.matches(bundle, &index).as_ref() == Some(mark)) {
                return Ok(None); // уже есть: две просьбы подряд
            }
            if !self.remove(&path) || !self.make_room(&volume.name, room, &path)? {
                continue; // прежняя копия ещё нужна работающему приложению или мало места
            }
            let done = self.fill(&path, bundle, mark, &list);
            if !matches!(done, Ok(true)) {
                self.remove(&path);
            }
            return done.map(|good| good.then_some(path));
        }
        Ok(None)
    }
    /// Сделать копию. `false` — пока копировали, приложение изменилось.
    fn fill(&self, path: &str, bundle: &str, mark: &Mark, list: &List) -> Result<bool> {
        let index = format!("{path}/index");
        let folder = |path: &str| match self.files.create_folder(path) {
            Err(Error::EXISTS) => Ok(()),
            other => other,
        };
        let (at, mut made) = (path.match_indices('/').skip(2).map(|(at, _)| at), Ok(()));
        for end in at.chain([path.len()]) {
            made = made.and(folder(&path[..end])); // /usb/SYSTEM, /usb/SYSTEM/CACHE и сама папка копии
        }
        made?;
        self.write(&index, HEAD.as_bytes())?; // прервут — видно, что это наше и недоделано
        folder(&format!("{path}/app"))?;
        for part in &list.parts {
            let (from, to) = (format!("{bundle}{}", part.path), format!("{path}/app{}", part.path));
            match part.kind {
                Kind::Folder => folder(&to)?,
                Kind::Link => self.files.link(&to, &self.files.target(&from)?)?,
                Kind::File(size) => {
                    let sum = self.copy_file(&from, &to, size, part.path == "/program.elf")?;
                    if sum.is_some_and(|sum| sum != *mark) {
                        return Ok(false);
                    }
                    self.files.set(&to, Some(part.modified), None)?;
                }
            }
        }
        if List::read(self.files, bundle)?.as_ref() != Some(list) {
            return Ok(false);
        }
        self.files.flush(&format!("/{}", volume_of(path)))?; // сперва всё остальное, потом опись
        let new = format!("{path}/index.new");
        self.write(&new, list.index(bundle, mark).as_bytes())?;
        self.files.rename(&new, &index)?;
        Ok(true)
    }
    fn write(&self, path: &str, data: &[u8]) -> Result {
        let file = self.files.file(path, FILES_FOR_WRITE | FILES_CREATE | FILES_EMPTY)?;
        file.write_at(0, data)?;
        file.close()
    }
    /// Скопировать файл с паузами. `check` — вернуть SHA-256 того, что записали.
    fn copy_file(&self, from: &str, to: &str, size: u64, check: bool) -> Result<Option<Mark>> {
        let (input, output) = (self.files.file(from, FILES_FOR_READ)?, self.files.file(to, FILES_FOR_WRITE | FILES_CREATE | FILES_EMPTY)?);
        let (mut buffer, mut at) = (vec![0; PART], 0);
        while at < size {
            while self.busy.load(SeqCst) {
                os::sleep(Duration::from_millis(50));
            }
            let start = clock_us();
            let got = input.read_at(at, &mut buffer)?;
            let spent = clock_us() - start;
            if got == 0 {
                return Err(Error::CHANGED);
            }
            output.write_at(at, &buffer[..got])?;
            at += got as u64;
            os::sleep(Duration::from_micros(spent * 3));
        }
        output.close()?;
        if !check {
            return Ok(None);
        }
        let image = self.files.read(to)?;
        Ok(Some(sha256(&[&image])))
    }
}

/// На FAT32 и exFAT большие и малые буквы — одно и то же: копия у «Hello.app» и «HELLO.APP» одна.
fn small(bundle: &str) -> String {
    bundle.chars().flat_map(char::to_lowercase).collect()
}
/// Папка копии. Метка — начало SHA-256 пути: два приложения с одним именем лежат врозь.
fn place(volume: &str, bundle: &str) -> String {
    let small = small(bundle);
    let name = small.rsplit('/').next().unwrap_or("").strip_suffix(".app").unwrap_or("app");
    let short: String = name.chars().take(40).collect();
    format!("/{volume}/{HOME}/{short}-{}", &letters(&sha256(&[small.as_bytes()]))[..8])
}
