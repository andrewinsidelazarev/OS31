//! Системный кэш: копии приложений с медленных дисков на диске побыстрее.
//!
//! НУЖНА ЛИ КОПИЯ. Да, если диск приложения медленный (`FILES_VOLUME_SLOW`), само оно не крошечное, а рядом есть быстрый диск, где
//! хватает места. Диск самой ОС не годится: flash изнашивается от записи. Нет такого диска — нет и кэша, и всё работает как прежде.
//!
//! НА КАКОМ ДИСКЕ. На одном: какой выбрал человек в «Настройках», а не выбирал — первый по имени из быстрых. Выбранный диск вынули — кэш
//! ждёт его, а приложения работают без копий. Выбрали другой — копии с прежнего переносятся или, если человек так решил, делаются заново;
//! с прежнего диска они в любом случае убираются, а где ещё не убраны, помнит настройка `programs.cache.left`.
//!
//! ГДЕ. `<том>/SYSTEM31/CACHE/<имя>-<метка>/`: в папке `app` — само приложение, в файле `index` — опись, с которой копия сделана. Опись
//! пишется последней. Копия годится, только если опись точно такая, какой её составили бы сейчас: те же файлы, их размеры и время.
//! Приложение обновили, карту сменили, копирование прервали — опись не сойдётся, и копия больше не нужна.
//!
//! ЧЬЯ ОНА. Кэш лежит на обычном диске: туда пишет и компьютер, и любая программа, которой разрешили менять файлы. Поэтому след каждой описи (её SHA-256)
//! служба помнит на диске самой ОС, в `/sys/copies.txt`. Опись не та — копия не наша, что бы в ней ни лежало. А опись называет SHA-256 самой программы, так что
//! и программу в копии подменить нельзя.
//!
//! НЕ МЕШАТЬ. Копируем после запуска, самым неспешным потоком и с паузами: медленный диск свободен хотя бы три четверти времени. А пока
//! читается другое приложение, копирование стоит.
use crate::{
    app::settled,
    book::{Book, Row},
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
    settings::Settings,
    time::Clock,
};

const HEAD: &str = "VDAC4 OS application copy 1\n";
const HOME: &str = "SYSTEM31/CACHE";
/// Столько последних копий помним. Забытую ОС просто сделает заново.
const KNOWN: usize = 200;
/// Меньше этого прочтётся и так.
const SMALL: u64 = 256 * 1024;
const FILES: usize = 1000;
const DEPTH: usize = 8;
const PART: usize = 64 * 1024;
/// Время последнего запуска отмечаем не чаще раза в час: лишние записи диску ни к чему.
const HOUR: u32 = 3600;
/// Настройка: диск, который выбрал для кэша человек.
const CHOICE: &str = "programs.cache";
/// Настройка: диски, с которых кэш ушёл, а копии ещё не убраны. Имена через пробел.
const LEFT: &str = "programs.cache.left";

pub struct Cache {
    files: &'static Files,
    orders: Mutex<VecDeque<Order>>,
    count: AtomicU32,
    busy: AtomicBool,
    /// Сколько раз выбирали диск. Сменилось посреди копирования — копия делается уже не туда, и продолжать незачем.
    turn: AtomicU32,
    /// Сколько копий осталось перенести на новый диск.
    moving: AtomicU32,
    /// Копии, которые сделали мы.
    ours: Mutex<Book<Ours>>,
}

/// Дело для неспешного потока.
enum Order {
    /// Сделать приложению копию, если она ему нужна: его путь и SHA-256 запущенной программы.
    Copy(String, Mark),
    /// Кэш теперь на другом диске: перенести туда готовые копии.
    Move,
    /// То же, но без переноса: только убрать прежние.
    Leave,
}

/// Как копировать: который по счёту выбор диска сейчас в силе и во сколько раз дольше отдыхать, чем читать.
#[derive(Clone, Copy)]
struct Pace {
    turn: u32,
    rest: u64,
}

/// Копия, которую сделала сама служба: след описи и папка копии.
#[derive(Clone, PartialEq)]
struct Ours {
    mark: Mark,
    folder: String,
}
impl Ours {
    fn of(path: &str, index: &[u8]) -> Ours {
        Ours { mark: sha256(&[index]), folder: path.rsplit('/').next().unwrap_or("").into() }
    }
}
impl Row for Ours {
    fn read(line: &str) -> Option<Ours> {
        let (mark, folder) = line.split_once(' ')?;
        Some(Ours { mark: from_letters(mark)?, folder: folder.into() })
    }
    fn line(&self) -> String {
        format!("{} {}\n", letters(&self.mark), self.folder)
    }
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
fn setting(key: &str) -> String {
    Settings::open().and_then(|settings| settings.get(key)).unwrap_or_default()
}
fn remember(key: &str, value: &str) -> Result {
    let settings = Settings::open()?;
    match if value.is_empty() { settings.remove(key) } else { settings.set(key, value) } {
        Err(Error::NOT_FOUND) => Ok(()),
        other => other,
    }
}

impl List {
    /// `None` — такое приложение в кэш не годится: у файла неизвестно время, их слишком много или папки слишком глубоки.
    fn read(files: &Files, bundle: &str) -> Result<Option<List>> {
        let (mut list, mut folders) = (List { text: String::new(), parts: Vec::new(), bytes: 0 }, vec![(String::new(), 0)]);
        while let Some((folder, depth)) = folders.pop() {
            let mut inside = files.list(&format!("{bundle}{folder}"))?;
            inside.sort_by(|a, b| a.0.cmp(&b.0));
            for (name, info) in inside {
                // Записи пользователя остаются в самой программе на карте. Файл data и вложенные папки data — ресурсы.
                if depth == 0 && info.folder && name.eq_ignore_ascii_case("data") && !bundle.starts_with(crate::app::OWN_APPS) {
                    continue;
                }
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
    /// Сколько места займёт копия. Файл занимает на диске целое число кусков: добавим по 32 КБ на каждый.
    fn room(&self) -> u64 {
        self.bytes + self.parts.len() as u64 * 32 * 1024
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
    /// Опись готовой копии `index` — о том, что лежит в самой копии (`self`)? Тогда её SHA-256 программы. Время ссылок не сверяем: у ссылки в
    /// копии оно своё.
    fn whole(&self, index: &str) -> Option<Mark> {
        let (mark, rest) = index.strip_prefix(HEAD)?.split_once('\n')?.1.split_once('\n')?;
        let there = rest.strip_suffix("end\n")?;
        let link = |line: &str| line.starts_with("L ").then(|| line.splitn(4, ' ').nth(3).map(String::from)).flatten();
        let same = |(a, b): (&str, &str)| a == b || link(a).is_some_and(|path| link(b) == Some(path));
        (there.lines().count() == self.text.lines().count() && there.lines().zip(self.text.lines()).all(same)).then(|| from_letters(mark))?
    }
}

impl Cache {
    pub fn new(files: &'static Files) -> Cache {
        let (orders, zero) = (Mutex::new(VecDeque::new()), || AtomicU32::new(0));
        let ours = Mutex::new(Book::new("/sys/copies.txt", "/sys/copies.new"));
        Cache { files, orders, ours, count: zero(), busy: AtomicBool::new(false), turn: zero(), moving: zero() }
    }
    /// Эту опись писали мы. Список не прочёлся — значит, поручиться не можем.
    fn is_known(&self, path: &str, index: &[u8]) -> bool {
        self.ours.lock().rows(self.files).is_ok_and(|rows| rows.contains(&Ours::of(path, index)))
    }
    fn note(&self, path: &str, index: &[u8]) -> Result {
        let (mut book, one) = (self.ours.lock(), Ours::of(path, index));
        let mut next = book.rows(self.files)?.clone();
        if next.last() == Some(&one) {
            return Ok(());
        }
        next.retain(|other| other.folder != one.folder);
        next.drain(..next.len().saturating_sub(KNOWN - 1));
        next.push(one);
        book.save(self.files, next)
    }

    // ---- Для загрузчика ----

    /// Годная копия этого приложения.
    pub fn find(&self, bundle: &str) -> Option<(Hold, Mark)> {
        let volume = self.home_for(bundle)?; // чаще всего её нет: диск не медленный или копии держать негде
        let list = List::read(self.files, bundle).ok()??;
        let hold = Hold::new(&place(&volume.name, bundle)); // раньше, чем смотреть: иначе её могли бы удалить прямо сейчас
        let index = format!("{}/index", hold.path());
        let text = self.files.read(&index).ok()?;
        let mark = list.matches(bundle, &text).filter(|_| self.is_known(hold.path(), &text))?;
        self.used(&index);
        Some((hold, mark))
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
        let mut orders = self.orders.lock();
        if orders.len() < 4 && !orders.iter().any(|other| matches!(other, Order::Copy(path, _) if *path == bundle)) {
            orders.push_back(Order::Copy(bundle, mark));
            drop(orders);
            self.ring();
        }
    }
    fn ring(&self) {
        self.count.fetch_add(1, SeqCst);
        let _ = os::wake(&self.count, 1);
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

    /// Где лежать копии этого приложения. `None` — кэш ему не нужен или негде его держать.
    fn home_for(&self, bundle: &str) -> Option<Volume> {
        let own = volume_of(bundle);
        let slow = self.files.volumes().is_ok_and(|all| all.iter().any(|volume| volume.name.eq_ignore_ascii_case(own) && volume.slow));
        if slow { self.home() } else { None }
    }
    /// Диск, где живёт кэш. Выбранного сейчас нет — `None`: на другой диск кэш сам не переезжает.
    fn home(&self) -> Option<Volume> {
        let chosen = setting(CHOICE);
        self.quick().into_iter().find(|volume| chosen.is_empty() || volume.name == chosen)
    }
    /// Диски, которые годятся для копий: быстрые, и писать на них можно. По порядку имён: какой из них первый, не зависит от того, какой
    /// раньше вставили.
    fn quick(&self) -> Vec<Volume> {
        let Ok(mut all) = self.files.volumes() else { return Vec::new() };
        if all.iter().any(|volume| volume.state == FILES_VOLUME_UNKNOWN) {
            for volume in all.iter().filter(|volume| volume.state == FILES_VOLUME_UNKNOWN) {
                let _ = self.files.check(&format!("/{}", volume.name)); // диск ещё не читали: какой он, неизвестно
            }
            all = self.files.volumes().unwrap_or_default();
        }
        all.retain(|volume| volume.state == FILES_VOLUME_READY && !volume.slow && !volume.read_only && volume.name != "sys");
        all.sort_by(|one, other| one.name.cmp(&other.name));
        all
    }
    /// Человеку: папка кэша на диске с этим номером по порядку и четыре числа ответа `PROGRAMS_CACHE`. Выбранный диск, которого сейчас нет, —
    /// последний в списке.
    pub fn show(&self, number: usize) -> Option<(String, [u32; 4])> {
        let (chosen, all) = (setting(CHOICE), self.quick());
        let folder = |name: &str| format!("/{name}/{HOME}");
        let Some(volume) = all.get(number) else {
            let away = number == all.len() && !chosen.is_empty() && !all.iter().any(|volume| volume.name == chosen);
            return away.then(|| (folder(&chosen), [0, 0, PROGRAMS_CACHE_HOME | PROGRAMS_CACHE_AWAY, 0]));
        };
        let copies = self.copies(&volume.name);
        let bytes: u64 = copies.iter().map(|(_, path)| self.size(path)).sum();
        let home = if chosen.is_empty() { number == 0 } else { volume.name == chosen };
        let (mark, moving) = if home { (PROGRAMS_CACHE_HOME, self.moving.load(SeqCst)) } else { (0, 0) };
        Some((folder(&volume.name), [bytes.div_ceil(1024).try_into().unwrap_or(u32::MAX), copies.len() as u32, mark, moving]))
    }
    /// Человек выбрал для кэша другой диск. `take` — перенести туда готовые копии.
    pub fn choose(&self, name: &str, take: bool) -> Result {
        if !self.quick().iter().any(|volume| volume.name == name) {
            return Err(Error::NOT_FOUND);
        }
        let chosen = setting(CHOICE);
        let before = if chosen.is_empty() { self.home().map(|volume| volume.name) } else { Some(chosen) };
        if before.as_deref() == Some(name) {
            return remember(CHOICE, name); // кэш и так здесь; теперь это сказано прямо
        }
        self.make_folder(&format!("/{name}/{HOME}"))?;
        // Сперва записать, откуда убирать, потом — где кэш теперь. Выключат плату между этими записями — кэш останется, где был.
        let mut left = self.left();
        left.extend(before);
        left.retain(|disk| disk != name);
        left.sort();
        left.dedup();
        remember(LEFT, &left.join(" "))?;
        remember(CHOICE, name)?;
        os::info!("the application cache is on /{name} now");
        self.turn.fetch_add(1, SeqCst); // копия, которая делается сейчас, уже не нужна
        self.moving.store(take.into(), SeqCst); // сколько их, поток сочтёт сам
        self.orders.lock().push_front(if take { Order::Move } else { Order::Leave });
        self.ring();
        Ok(())
    }
    fn left(&self) -> Vec<String> {
        setting(LEFT).split_whitespace().map(String::from).collect()
    }
    /// Убрать копии с дисков, откуда кэш ушёл. Копия работающего приложения остаётся до следующего раза, как и диск, которого сейчас нет.
    fn tidy(&self) {
        let left = self.left();
        if left.is_empty() {
            return;
        }
        let (home, ready) = (setting(CHOICE), self.quick());
        let mut still = left.clone();
        still.retain(|disk| {
            let here = ready.iter().any(|volume| volume.name == *disk);
            *disk != home && (!here || self.copies(disk).iter().filter(|(_, path)| !self.remove(path)).count() > 0)
        });
        if still != left {
            let _ = remember(LEFT, &still.join(" "));
        }
    }
    /// Сколько байтов в копии. Размеры всех файлов уже записаны в описи; у недоделанной копии её нет — тогда обходим саму папку.
    fn size(&self, path: &str) -> u64 {
        let index = self.files.read(&format!("{path}/index")).unwrap_or_default();
        let text = core::str::from_utf8(&index).unwrap_or("");
        if text.len() > HEAD.len() {
            return text.lines().filter_map(|line| line.strip_prefix("F ")?.split(' ').next()?.parse::<u64>().ok()).sum();
        }
        List::read(self.files, path).ok().flatten().map_or(0, |list| list.bytes)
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
    /// Папку с таким файлом сделали мы. Остальное в SYSTEM31/CACHE — чужое.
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
            let order = self.orders.lock().pop_front();
            match order {
                None => {
                    let _ = os::wait(&self.count, seen, FOREVER);
                    continue;
                }
                Some(Order::Copy(bundle, mark)) => match self.copy(&bundle, &mark) {
                    Ok(Some(path)) => os::info!("{bundle} will start faster: its copy is in {path}"),
                    Ok(None) => {}
                    Err(why) if hidden(why) => {}
                    Err(why) => os::warn!("{bundle} was not copied for faster starts: {why}"),
                },
                Some(Order::Move) => self.take_along(),
                Some(Order::Leave) => {}
            }
            self.tidy();
        }
    }
    /// Перенести готовые копии с прежних дисков на новый: сперва те, что запускали недавно. Не вышло с одной — её сделают заново.
    fn take_along(&self) {
        let (turn, left) = (self.turn.load(SeqCst), self.left());
        let mut copies: Vec<_> = left.iter().flat_map(|disk| self.copies(disk)).collect();
        copies.sort();
        if let Some(home) = self.home() {
            while let Some((_, path)) = copies.pop() {
                if self.turn.load(SeqCst) != turn {
                    return; // человек уже выбрал другой диск: счёт теперь ведёт следующее дело
                }
                self.moving.store(copies.len() as u32 + 1, SeqCst);
                match self.carry(&path, &home.name, Pace { turn, rest: 1 }) {
                    Err(why) if !hidden(why) => os::warn!("the copy in {path} was not moved: {why}"),
                    _ => {}
                }
            }
        }
        if self.turn.load(SeqCst) == turn {
            self.moving.store(0, SeqCst);
        }
    }
    fn carry(&self, from: &str, volume: &str, pace: Pace) -> Result {
        let _hold = Hold::new(from);
        let index = String::from_utf8(self.files.read(&format!("{from}/index"))?).map_err(|_| Error::BAD_VALUE)?;
        let app = format!("{from}/app");
        let Some(list) = List::read(self.files, &app)? else { return Ok(()) };
        // Недоделанная, испорченная или не наша: такая не нужна и там.
        let Some(mark) = list.whole(&index).filter(|_| self.is_known(from, index.as_bytes())) else { return Ok(()) };
        let to = format!("/{volume}/{HOME}/{}", from.rsplit('/').next().unwrap_or(""));
        let ((total, free), need) = (self.files.space(&format!("/{volume}"))?, (list.room() / 1024) as u32);
        if need > total / 4 || free < need + total / 10 || !self.remove(&to) {
            return Ok(()); // те же пределы, что и у новой копии. Выгонять ради неё перенесённые раньше незачем: они свежее
        }
        self.fill(&to, &app, &mark, &list, &index, pace).map(drop)
    }
    fn copy(&self, bundle: &str, mark: &Mark) -> Result<Option<String>> {
        let pace = Pace { turn: self.turn.load(SeqCst), rest: 3 };
        let Some(volume) = self.home_for(bundle) else { return Ok(None) };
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
        let path = place(&volume.name, bundle);
        if self.files.read(&format!("{path}/index")).is_ok_and(|index| list.matches(bundle, &index).as_ref() == Some(mark) && self.is_known(&path, &index)) {
            return Ok(None); // уже есть: две просьбы подряд
        }
        if !self.remove(&path) || !self.make_room(&volume.name, list.room(), &path)? {
            return Ok(None); // прежняя копия ещё нужна работающему приложению или мало места
        }
        let good = self.fill(&path, bundle, mark, &list, &list.index(bundle, mark), pace)?;
        Ok(good.then_some(path))
    }
    fn folder(&self, path: &str) -> Result {
        match self.files.create_folder(path) {
            Err(Error::EXISTS) => Ok(()),
            other => other,
        }
    }
    /// Папка со всеми, что над ней: /usb/SYSTEM31, /usb/SYSTEM31/CACHE и так далее.
    fn make_folder(&self, path: &str) -> Result {
        let mut ends = path.match_indices('/').skip(2).map(|(at, _)| at).chain([path.len()]);
        ends.try_for_each(|end| self.folder(&path[..end]))
    }
    /// Сделать копию приложения `bundle`; `index` — её опись. `false` — пока копировали, приложение изменилось. Не вышло — недоделанного
    /// не останется.
    fn fill(&self, path: &str, bundle: &str, mark: &Mark, list: &List, index: &str, pace: Pace) -> Result<bool> {
        let hold = Hold::new(path); // пока копия делается, «Очистить» её не тронет
        let done = self.fill_folder(path, bundle, mark, list, index, pace);
        drop(hold);
        if !matches!(done, Ok(true)) {
            self.remove(path);
        }
        done
    }
    fn fill_folder(&self, path: &str, bundle: &str, mark: &Mark, list: &List, text: &str, pace: Pace) -> Result<bool> {
        let (index, folder) = (format!("{path}/index"), |path: &str| self.folder(path));
        self.make_folder(path)?;
        self.write(&index, HEAD.as_bytes())?; // прервут — видно, что это наше и недоделано
        folder(&format!("{path}/app"))?;
        for part in &list.parts {
            let (from, to) = (format!("{bundle}{}", part.path), format!("{path}/app{}", part.path));
            match part.kind {
                Kind::Folder => folder(&to)?,
                Kind::Link => self.files.link(&to, &self.files.target(&from)?)?,
                Kind::File(size) => {
                    let sum = self.copy_file(&from, &to, size, part.path == "/program.elf", pace)?;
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
        self.note(path, text.as_bytes())?;
        let new = format!("{path}/index.new");
        self.write(&new, text.as_bytes())?;
        self.files.replace(&new, &index)?;
        Ok(true)
    }
    fn write(&self, path: &str, data: &[u8]) -> Result {
        let file = self.files.file(path, FILES_FOR_WRITE | FILES_CREATE | FILES_EMPTY)?;
        file.write_at(0, data)?;
        file.close()
    }
    /// Скопировать файл с паузами. `check` — вернуть SHA-256 того, что записали.
    fn copy_file(&self, from: &str, to: &str, size: u64, check: bool, pace: Pace) -> Result<Option<Mark>> {
        let (input, output) = (self.files.file(from, FILES_FOR_READ)?, self.files.file(to, FILES_FOR_WRITE | FILES_CREATE | FILES_EMPTY)?);
        let (mut buffer, mut at) = (vec![0; PART], 0);
        while at < size {
            while self.busy.load(SeqCst) {
                os::sleep(Duration::from_millis(50));
            }
            if self.turn.load(SeqCst) != pace.turn {
                return Err(Error::STOPPED); // кэш переехал на другой диск
            }
            let start = clock_us();
            let got = input.read_at(at, &mut buffer)?;
            let spent = clock_us() - start;
            if got == 0 {
                return Err(Error::CHANGED);
            }
            output.write_at(at, &buffer[..got])?;
            at += got as u64;
            os::sleep(Duration::from_micros(spent * pace.rest));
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
