//! Шрифты из сети: рабочий поток, который их качает, и счёт того, что качается.
//!
//! РЕШЕНИЕ ПОЛЬЗОВАТЕЛЯ (30.12.2026). С системой едут только свободные шрифты, а любой другой человек скачивает сам. Поэтому
//! ничего не качается без просьбы, а чужой шрифт — ещё и без согласия с его лицензией (спрашивает `lib.rs`).
//!
//! НАДЁЖНОСТЬ. Файл ложится рядом с окончанием `.new`, и по дороге считается его сумма SHA-256. Имя `.ttf` он получит, только
//! когда пришли ВСЕ начертания и все суммы сошлись с каталогом: оборвалась связь, вынули карту, сбросили Evo — на карте не
//! останется ни половины файла, ни гарнитуры без курсива.
//!
//! МЕСТО. Та же папка, где шрифты уже лежат: `SYSTEM31/FONTS`. На диск самой ОС (`/sys`) не пишем: это flash, она
//! изнашивается.
use engine::{
    cabinet,
    catalog::{Item, Offer},
    sums::Sha256,
};
use os::{
    Error, Mutex, Result,
    abi::*,
    alloc::{format, string::String, sync::Arc, vec, vec::Vec},
    files::Files,
    http,
    net::{Net, Socket},
    worker::Worker,
};
use core::time::Duration;

/// Столько ждём соединения и каждого следующего куска.
const TIME: Duration = Duration::from_secs(15);
/// Кусок, которым пишем на карту и двигаем полоску.
const PIECE: usize = 32 << 10;
/// Столько места займёт распакованный пакет шрифтов.
const UNPACKED: usize = 4 << 20;

/// Просьба рабочему потоку.
pub struct Order {
    number: u32,
    offer: Offer,
}
pub enum Done {
    /// Сколько байтов уже пришло.
    Got(u32, u32),
    /// Всё на карте: пути файлов.
    Ready(u32, Vec<String>),
    Failed(u32, &'static str),
}
static NET: Worker<Order, Done> = Worker::new();
/// Отменённые просьбы и соединение, по которому качается нынешняя: закрыли его — ожидание кончилось.
static STOP: Mutex<(Vec<u32>, Option<(u32, Arc<Socket>)>)> = Mutex::new((Vec::new(), None));

fn stopped(number: u32) -> bool {
    STOP.lock().0.contains(&number)
}

// ---- Рабочий поток ----

fn work(order: Order, tell: &dyn Fn(Done)) {
    let number = order.number;
    let mut fresh = Vec::new();
    let done = match Files::open() {
        Ok(files) => {
            let done = whole(&files, &order, &mut fresh, tell);
            if done.is_err() {
                // Недокачанному на карте не место.
                for path in &fresh {
                    let _ = files.remove(&format!("{path}.new"));
                }
            }
            done
        }
        Err(_) => Err("net.disk"),
    };
    let mut stop = STOP.lock();
    stop.0.retain(|one| *one != number);
    stop.1 = None;
    drop(stop);
    tell(match done {
        Ok(()) => Done::Ready(number, fresh),
        Err(why) => Done::Failed(number, why),
    });
}
/// Скачать всё, что нужно одной гарнитуре. `fresh` — какие файлы начаты (без `.new`).
fn whole(files: &Files, order: &Order, fresh: &mut Vec<String>, tell: &dyn Fn(Done)) -> Result<(), &'static str> {
    let offer = &order.offer;
    let folder = place(files, if offer.packed { offer.size() * 3 } else { offer.size() })?;
    let mut before = 0;
    for item in &offer.items {
        let told = |got: u32| tell(Done::Got(order.number, before + got));
        if offer.packed {
            // Архив распаковывается из памяти: и он сам, и то, что из него вышло, какое-то время лежат в ней вместе.
            os::fits(item.size as usize + UNPACKED).map_err(|_| "net.memory")?;
            let mut bytes = Vec::with_capacity(item.size as usize);
            load(order.number, item, &told, &mut |_, piece| {
                bytes.extend_from_slice(piece);
                Ok(())
            })?;
            let cabinet = cabinet::open(&bytes, UNPACKED).ok_or("net.wrong")?;
            drop(bytes);
            for (name, font) in cabinet.files().filter(|(name, _)| name.to_lowercase().ends_with(".ttf")) {
                fresh.push(vacant(files, &folder, name));
                let file = files.file(&format!("{}.new", fresh[fresh.len() - 1]), FILES_FOR_WRITE | FILES_CREATE | FILES_EMPTY).map_err(disk)?;
                for (number, piece) in font.chunks(PIECE).enumerate() {
                    file.write_at((number * PIECE) as u64, piece).map_err(disk)?;
                }
                file.sync().and_then(|()| file.close()).map_err(disk)?;
            }
        } else {
            fresh.push(vacant(files, &folder, item.name()));
            let file = files.file(&format!("{}.new", fresh[fresh.len() - 1]), FILES_FOR_WRITE | FILES_CREATE | FILES_EMPTY).map_err(disk)?;
            load(order.number, item, &told, &mut |at, piece| file.write_at(at, piece).map(drop).map_err(disk))?;
            file.sync().and_then(|()| file.close()).map_err(disk)?;
        }
        before += item.size;
    }
    if fresh.is_empty() {
        return Err("net.wrong"); // в пакете не нашлось ни одного шрифта
    }
    fresh.iter().try_for_each(|path| files.rename(&format!("{path}.new"), path)).map_err(disk)
}
/// Почему не легло на карту. Слова короткие: они стоят на узкой плашке, а подробности — в подсказке к ней.
fn disk(why: Error) -> &'static str {
    match why {
        Error::NO_MEMORY => "net.memory",
        Error::NO_SPACE => "net.full",
        Error::READ_ONLY | Error::DENIED => "net.card",
        _ => "net.disk",
    }
}
/// Папка для шрифтов на томе, где хватит места: сначала там, где шрифты уже лежат, потом — где есть папка системы.
fn place(files: &Files, need: u32) -> Result<String, &'static str> {
    let folder = |path: &str| files.info(path).is_ok_and(|info| info.folder);
    let mut found: Vec<(u32, String)> = files
        .volumes()
        .unwrap_or_default()
        .into_iter()
        .filter(|one| one.state == FILES_VOLUME_READY && !one.shelf && !one.read_only && one.name != "sys")
        .map(|one| {
            let root = format!("/{}/SYSTEM31", one.name);
            (if folder(&format!("{root}/FONTS")) { 0 } else if folder(&root) { 1 } else { 2 }, root)
        })
        .collect();
    if found.is_empty() {
        return Err("net.card");
    }
    found.sort_by_key(|(rank, _)| *rank);
    let room = |root: &str| files.space(root.trim_end_matches("/SYSTEM31")).is_ok_and(|(_, free)| u64::from(free) * 1024 > u64::from(need) + (1 << 20));
    let (_, root) = found.iter().find(|(_, root)| room(root)).ok_or("net.full")?;
    let path = format!("{root}/FONTS");
    for path in [root.as_str(), &path] {
        if !folder(path) {
            files.create_folder(path).map_err(disk)?;
        }
    }
    Ok(path)
}
/// Свободное имя: чужой файл с таким же именем не трогаем.
fn vacant(files: &Files, folder: &str, name: &str) -> String {
    let (stem, tail) = name.rsplit_once('.').unwrap_or((name, "ttf"));
    let mut path = format!("{folder}/{name}");
    for number in 2.. {
        if files.info(&path).is_err() {
            break;
        }
        path = format!("{folder}/{stem}-{number}.{tail}");
    }
    path
}
/// Скачать один файл. Куски отдаются по порядку: место в файле и байты.
fn load(number: u32, item: &Item, told: &dyn Fn(u32), take: &mut dyn FnMut(u64, &[u8]) -> Result<(), &'static str>) -> Result<(), &'static str> {
    let url = http::Url::parse(&item.address).ok_or("net.wrong")?;
    let hold = |socket: &Arc<Socket>| STOP.lock().1 = Some((number, socket.clone()));
    if stopped(number) {
        return Err("stopped");
    }
    let mut reply = http::get(&url, &[], TIME, hold).map_err(|_| if online() { "net.silent" } else { "net.none" })?;
    if reply.status != 200 {
        return Err("net.gone");
    }
    let (mut buffer, mut kept, mut at, mut sha) = (vec![0; PIECE], 0, 0, Sha256::new());
    loop {
        let got = reply.read(&mut buffer[kept..], TIME).map_err(|_| if online() { "net.broken" } else { "net.none" })?;
        if stopped(number) {
            return Err("stopped");
        }
        kept += got;
        if at + kept > item.size as usize {
            return Err("net.wrong");
        }
        if got == 0 || kept == PIECE {
            sha.add(&buffer[..kept]);
            take(at as u64, &buffer[..kept])?;
            (at, kept) = (at + kept, 0);
            told(at as u32);
        }
        if got == 0 {
            break;
        }
    }
    if at == item.size as usize && sha.sum() == item.sum { Ok(()) } else { Err("net.wrong") }
}
/// Есть ли сеть вообще: «нет сети» и «сервер молчит» — разные беды, и делать при них надо разное.
fn online() -> bool {
    Net::open().is_ok_and(|net| (0..4).filter_map(|number| net.link(number)).any(|link| link.flags & NET_ONLINE != 0))
}

// ---- Счёт для главного потока ----

/// Одна гарнитура, которую попросили скачать.
pub struct Load {
    number: u32,
    pub offer: Offer,
    got: u32,
    /// Не вышло: ключ слов, почему. Строка остаётся, пока человек не решит — повторить или убрать.
    pub trouble: Option<&'static str>,
}
impl Load {
    pub fn percent(&self) -> u32 {
        (u64::from(self.got) * 100 / u64::from(self.offer.size().max(1))) as u32
    }
}
#[derive(Default)]
pub struct Loads {
    pub list: Vec<Load>,
    last: u32,
    started: bool,
}
impl Loads {
    /// Скачать. Уже качается — ничего не делаем; не вышло в прошлый раз — начинаем снова.
    pub fn begin(&mut self, offer: Offer) {
        if self.of(&offer.family).is_some_and(|load| load.trouble.is_none()) {
            return;
        }
        self.drop(&offer.family);
        // Поток заводим, когда он впервые понадобился: большинству документов хватает своих шрифтов.
        if !self.started {
            self.started = NET.start(work).is_ok();
        }
        self.last += 1;
        self.list.push(Load { number: self.last, offer: offer.clone(), got: 0, trouble: (!self.started).then_some("net.memory") });
        if self.started {
            NET.give(Order { number: self.last, offer });
        }
    }
    pub fn of(&self, family: &str) -> Option<&Load> {
        self.list.iter().find(|load| load.offer.family.eq_ignore_ascii_case(family))
    }
    /// Отменить или убрать неудавшееся.
    pub fn drop(&mut self, family: &str) {
        let Some(at) = self.list.iter().position(|load| load.offer.family.eq_ignore_ascii_case(family)) else { return };
        let load = self.list.remove(at);
        if load.trouble.is_none() {
            let mut stop = STOP.lock();
            stop.0.push(load.number);
            if let Some((_, socket)) = stop.1.as_ref().filter(|(number, _)| *number == load.number) {
                socket.close();
            }
        }
    }
    /// Что переменилось. Ответ: переменилось ли что-нибудь и какие гарнитуры готовы — имя и файлы.
    pub fn take(&mut self) -> (bool, Vec<(String, Vec<String>)>) {
        let (mut moved, mut ready) = (false, Vec::new());
        for done in if self.started { NET.take() } else { Vec::new() } {
            let (Done::Got(number, _) | Done::Ready(number, _) | Done::Failed(number, _)) = &done;
            // Отменили в тот миг, когда всё уже скачалось: файлы на карте, и шрифт просто появится в списке.
            let Some(at) = self.list.iter().position(|load| load.number == *number) else {
                if let Done::Ready(_, files) = done {
                    ready.push((String::new(), files));
                }
                continue;
            };
            moved = true;
            match done {
                Done::Got(_, got) => self.list[at].got = got,
                Done::Failed(_, why) => self.list[at].trouble = Some(why),
                Done::Ready(_, files) => ready.push((self.list.remove(at).offer.family, files)),
            }
        }
        (moved, ready)
    }
    /// Программа закрывается: бросить всё и дать потоку убрать недокачанное с карты.
    pub fn stop(&mut self) {
        while let Some(family) = self.list.first().map(|load| load.offer.family.clone()) {
            self.drop(&family);
        }
        for _ in 0..100 {
            if !self.busy() {
                break;
            }
            os::sleep(Duration::from_millis(20));
            NET.take();
        }
    }
    /// Что-то ещё качается: заглядывать надо чаще.
    pub fn busy(&self) -> bool {
        self.started && NET.busy()
    }
}
