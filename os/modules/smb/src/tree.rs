//! Кто что открыл — у всех клиентов сразу.
//!
//! Windows открывает один и тот же файл по нескольку раз: раз — узнать дату, другой — прочесть значок, третий — читать
//! подряд. Служба `files` даёт открыть файл одному писателю или нескольким читателям, поэтому здесь на каждый путь — один
//! узел (`Node`), а в нём самое большее один настоящий открытый файл, общий для всех, кто его открыл.
//!
//! ССЫЛКИ. Символическую ссылку клиент видит такой, как она лежит на диске, — файлом XSym. macOS и Linux узнают его и покажут ссылкой,
//! а Windows — файлом. Поэтому, удаляя папку, никто не зайдёт по ссылке и не удалит то, на что она указывает.
//!
//! ЗАМКИ. Сначала — таблица (`TABLE`), потом данные узла; наоборот нельзя. Чтение и запись держат только свой узел:
//! долгая запись одного клиента не мешает другим открывать файлы.
use crate::{outbox::Later, share::is_system, watch, wire::*};
use os::{
    Error, Mutex,
    abi::*,
    alloc::{string::String, sync::Arc, vec::Vec},
    files::{File, Files, Info},
};

pub const READ_DATA: u32 = 1; // у папки это «читать список»
pub const WRITE_DATA: u32 = 2;
pub const APPEND: u32 = 4;
pub const EXECUTE: u32 = 0x20;
pub const DELETE: u32 = 0x1_0000;
/// Всё, что меняет файл или папку.
pub const CHANGES: u32 = WRITE_DATA | APPEND | 0x10 | 0x40 | 0x100 | DELETE | 0xC_0000;
pub const EVERYTHING: u32 = 0x1F_01FF;
pub const ONLY_READ: u32 = 0x12_00A9;

/// Файл или папка, которые кто-то открыл.
pub struct Node {
    pub folder: bool,
    data: Mutex<Data>,
}
struct Data {
    path: String,
    info: Info,
    file: Option<File<'static>>,
    writable: bool,
    /// Сколько байтов уже есть на диске. Проводник, копируя, сперва объявляет размер, а потом шлёт данные. Дописать
    /// объявленное нулями сразу — значит записать файл дважды, поэтому хвоста на диске нет, пока он не понадобится.
    real: u64,
    locks: Vec<Lock>,
    waiting: Vec<Waiting>,
}
#[derive(Clone, Copy)]
struct Lock {
    open: u64,
    from: u64,
    size: u64,
    alone: bool,
}
impl Lock {
    fn meets(&self, from: u64, size: u64) -> bool {
        size > 0 && self.size > 0 && self.from < from.saturating_add(size) && from < self.from.saturating_add(self.size)
    }
}
/// Клиент согласен ждать, пока место в файле освободят.
struct Waiting {
    wanted: Vec<Lock>,
    later: Later,
}

struct Entry {
    key: String,
    node: Arc<Node>,
    opens: Vec<Who>,
    /// Удалить, когда закроет последний.
    doomed: bool,
}
struct Who {
    id: u64,
    access: u32,
    share: u32,
}
impl Who {
    /// Мешает ли `other` этому: просит того, чем этот не делится.
    fn minds(&self, other: &Who) -> bool {
        const PAIRS: [(u32, u32); 3] = [(READ_DATA | EXECUTE, 1), (WRITE_DATA | APPEND, 2), (DELETE, 4)];
        let active = PAIRS.iter().any(|(access, _)| self.access & access != 0); // смотрит только свойства — ничему не мешает
        active && PAIRS.iter().any(|&(access, share)| other.access & access != 0 && self.share & share == 0)
    }
}

static TABLE: Mutex<Vec<Entry>> = Mutex::new(Vec::new());

/// Большие и малые буквы в именах FAT — одно и то же.
pub fn key_of(path: &str) -> String {
    path.chars().flat_map(char::to_lowercase).collect()
}
fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(folder, _)| folder)
}

impl Data {
    /// Настоящий файл, открытый хотя бы так, как нужно.
    fn file(&mut self, files: &'static Files, write: bool) -> Done<&File<'static>> {
        if self.file.is_none() || write && !self.writable {
            self.file = None; // читателя закрыть раньше, чем открыть писателя
            let file = files.file(&self.path, FILES_ITSELF | FILES_FOR_READ | if write { FILES_FOR_WRITE } else { 0 }).map_err(status_of)?;
            (self.real, self.writable) = (file.size(), write);
            self.info.size = self.real;
            self.file = Some(file);
        }
        self.file.as_ref().ok_or(UNEXPECTED_IO_ERROR)
    }
    /// Дописать нулями хвост, который объявили, но так и не прислали.
    fn settle(&mut self) -> Done {
        if let Some(file) = &self.file
            && self.real < self.info.size
        {
            file.resize(self.info.size).map_err(status_of)?;
            self.real = self.info.size;
        }
        Ok(())
    }
    fn close(&mut self) -> Done {
        self.file.take().map_or(Ok(()), |file| file.close()).map_err(status_of)
    }
    fn locked(&self, open: u64, from: u64, size: u64, write: bool) -> Done {
        let stops = |lock: &Lock| (lock.alone || write) && lock.meets(from, size) && !(lock.open == open && lock.alone);
        if self.locks.iter().any(stops) { Err(FILE_LOCK_CONFLICT) } else { Ok(()) }
    }
    fn take(&mut self, wanted: &[Lock]) -> bool {
        let stops = |want: &Lock| self.locks.iter().any(|lock| (lock.alone || want.alone) && lock.meets(want.from, want.size));
        let free = !wanted.iter().any(stops);
        if free {
            self.locks.extend_from_slice(wanted);
        }
        free
    }
    /// Место освободилось: может, теперь хватит тем, кто ждёт.
    fn serve_waiting(&mut self) {
        for waiting in core::mem::take(&mut self.waiting) {
            if self.take(&waiting.wanted) { waiting.later.answer(SUCCESS, &[4, 0, 0, 0]) } else { self.waiting.push(waiting) }
        }
    }
}

/// Работа с открытым файлом.
impl Node {
    pub fn path(&self) -> String {
        self.data.lock().path.clone()
    }
    /// Имя и размер — для рассказа о передаче. Размер 0 — записывают, а сколько будет всего, не сказали.
    pub fn title(&self, comes: bool) -> (String, u64) {
        let data = self.data.lock();
        let size = if comes && data.real >= data.info.size { 0 } else { data.info.size };
        (data.path.rsplit('/').next().unwrap_or("").into(), size)
    }
    pub fn info(&self) -> Info {
        self.data.lock().info.clone()
    }
    pub fn read(&self, files: &'static Files, open: u64, at: u64, to: &mut [u8]) -> Done<usize> {
        let mut data = self.data.lock();
        data.locked(open, at, to.len() as u64, false)?;
        data.file(files, false)?;
        let size = data.info.size;
        if at >= size && !to.is_empty() {
            return Err(END_OF_FILE);
        }
        let count = (size - at.min(size)).min(to.len() as u64) as usize;
        let ready = (data.real - at.min(data.real)).min(count as u64) as usize; // дальше — объявленное, но не присланное: нули
        let mut done = 0;
        while done < ready {
            match data.file(files, false)?.read_at(at + done as u64, &mut to[done..ready]).map_err(status_of)? {
                0 => return Err(UNEXPECTED_IO_ERROR),
                got => done += got,
            }
        }
        to[ready..count].fill(0);
        Ok(count)
    }
    pub fn write(&self, files: &'static Files, open: u64, at: u64, from: &[u8], now: u32) -> Done {
        let mut data = self.data.lock();
        data.locked(open, at, from.len() as u64, true)?;
        let end = at.checked_add(from.len() as u64).ok_or(INVALID_PARAMETER)?;
        data.file(files, true)?.write_at(at, from).map_err(status_of)?;
        data.real = data.real.max(end);
        data.info.size = data.info.size.max(data.real);
        data.info.modified = now;
        Ok(())
    }
    /// Новый размер. Больше прежнего — пока только запоминаем, но место проверяем: пусть копирование откажет сразу.
    pub fn resize(&self, files: &'static Files, size: u64, now: u32) -> Done {
        let mut data = self.data.lock();
        data.file(files, true)?;
        if size < data.real {
            data.file(files, true)?.resize(size).map_err(status_of)?;
            data.real = size;
        } else {
            let (_, free) = files.space(&data.path).map_err(status_of)?;
            if size - data.real > u64::from(free) * 1024 {
                return Err(DISK_FULL);
            }
        }
        (data.info.size, data.info.modified) = (size, now);
        Ok(())
    }
    pub fn sync(&self) -> Done {
        let mut data = self.data.lock();
        if !data.writable {
            return Ok(());
        }
        data.settle()?;
        data.file.as_ref().map_or(Ok(()), File::sync).map_err(status_of)
    }
    pub fn set(&self, files: &'static Files, modified: Option<u32>, marks: Option<u32>) -> Done {
        let mut data = self.data.lock();
        match files.set_itself(&data.path, modified, marks) {
            Err(Error::NO_OPERATION) | Ok(()) => {}
            Err(why) => return Err(status_of(why)),
        }
        (data.info.modified, data.info.marks) = (modified.unwrap_or(data.info.modified), marks.unwrap_or(data.info.marks));
        Ok(())
    }

    /// Запереть места в файле. Заняты — `Err(later)`: решать, ждать ли, тому, кто спросил.
    pub fn lock(&self, open: u64, places: &[(u64, u64, bool)]) -> Done {
        let wanted: Vec<Lock> = places.iter().map(|&(from, size, alone)| Lock { open, from, size, alone }).collect();
        if self.data.lock().take(&wanted) { Ok(()) } else { Err(LOCK_NOT_GRANTED) }
    }
    pub fn lock_later(&self, open: u64, places: &[(u64, u64, bool)], later: Later) {
        let mut data = self.data.lock();
        data.waiting.push(Waiting { wanted: places.iter().map(|&(from, size, alone)| Lock { open, from, size, alone }).collect(), later });
        data.serve_waiting(); // место могли освободить только что
    }
    pub fn unlock(&self, open: u64, from: u64, size: u64) -> Done {
        let mut data = self.data.lock();
        let at = data.locks.iter().position(|lock| (lock.open, lock.from, lock.size) == (open, from, size)).ok_or(RANGE_NOT_LOCKED)?;
        data.locks.remove(at);
        data.serve_waiting();
        Ok(())
    }
    /// Клиент передумал ждать.
    pub fn cancel(&self, which: impl Fn(&Later) -> bool) {
        let mut data = self.data.lock();
        for waiting in core::mem::take(&mut data.waiting) {
            if which(&waiting.later) { waiting.later.answer(CANCELLED, &[]) } else { data.waiting.push(waiting) }
        }
    }
}

// ---- Открыть, закрыть, переименовать, удалить ----

pub struct Wanted<'a> {
    pub path: &'a str,
    pub id: u64,
    pub access: u32,
    pub share: u32,
    /// Что делать, если файл есть и если его нет: SUPERSEDE 0, OPEN 1, CREATE 2, OPEN_IF 3, OVERWRITE 4, OVERWRITE_IF 5.
    pub disposition: u32,
    /// Нужна именно папка или именно файл.
    pub folder: Option<bool>,
    pub marks: u32,
    pub delete_on_close: bool,
}
pub const OPENED: u32 = 1;
pub const CREATED: u32 = 2;

/// Открыть или создать. Возвращает узел и что произошло.
pub fn open(files: &'static Files, want: &Wanted, now: u32) -> Done<(Arc<Node>, u32)> {
    let key = key_of(want.path);
    let read_only = is_system(want.path.trim_start_matches('/').split('/').next().unwrap_or(""));
    let mut table = TABLE.lock();
    let known = table.iter().position(|entry| entry.key == key);
    let me = Who { id: want.id, access: want.access, share: want.share };
    let found = match known {
        Some(at) if table[at].doomed => return Err(DELETE_PENDING),
        Some(at) => Some(table[at].node.info()),
        None => match files.info_itself(want.path) {
            Ok(info) => Some(info),
            Err(Error::NOT_FOUND) => None,
            Err(why) => return Err(status_of(why)),
        },
    };
    let Some(info) = found else {
        if matches!(want.disposition, 1 | 4) || read_only {
            // Нет самого файла или даже папки, где он должен лежать? Windows это различает.
            let folder = parent(want.path);
            let there = folder.is_empty() || files.info(folder).is_ok_and(|info| info.folder);
            return Err(if !there {
                OBJECT_PATH_NOT_FOUND
            } else if read_only && !matches!(want.disposition, 1 | 4) {
                ACCESS_DENIED
            } else {
                OBJECT_NAME_NOT_FOUND
            });
        }
        return create(files, want, me, key, &mut table, now);
    };
    match want.disposition {
        2 => return Err(OBJECT_NAME_COLLISION),
        0 | 4 | 5 if info.folder => return Err(if want.folder == Some(true) { INVALID_PARAMETER } else { FILE_IS_A_DIRECTORY }),
        _ => {}
    }
    match want.folder {
        Some(true) if !info.folder => return Err(NOT_A_DIRECTORY),
        Some(false) if info.folder => return Err(FILE_IS_A_DIRECTORY),
        _ => {}
    }
    let empty = matches!(want.disposition, 0 | 4 | 5);
    let writes = want.access & (WRITE_DATA | APPEND) != 0;
    if read_only && (empty || want.access & CHANGES != 0) || info.marks & FILES_READ_ONLY != 0 && !info.folder && (empty || writes) {
        return Err(ACCESS_DENIED);
    }
    if want.delete_on_close && info.marks & FILES_READ_ONLY != 0 {
        return Err(CANNOT_DELETE);
    }
    if let Some(at) = known
        && table[at].opens.iter().any(|other| other.minds(&me) || me.minds(other))
    {
        return Err(SHARING_VIOLATION);
    }
    let node = match known {
        Some(at) => table[at].node.clone(),
        None => new_node(want.path, info),
    };
    if !node.folder && (empty || want.access & (READ_DATA | EXECUTE | WRITE_DATA | APPEND) != 0) {
        // Открыть настоящий файл прямо сейчас: занят он или носитель вынут — клиент должен узнать об этом отсюда.
        let mut data = node.data.lock();
        data.file(files, empty || writes)?;
        if empty {
            data.file(files, true)?.resize(0).map_err(status_of)?;
            (data.real, data.info.size, data.info.modified) = (0, 0, now);
        }
    }
    match known {
        Some(at) => table[at].opens.push(me),
        None => table.push(Entry { key, node: node.clone(), opens: [me].into(), doomed: false }),
    }
    Ok((
        node,
        match want.disposition {
            0 => 0,
            4 | 5 => 3,
            _ => OPENED,
        },
    ))
}

fn new_node(path: &str, info: Info) -> Arc<Node> {
    let data = Data { path: path.into(), real: info.size, info, file: None, writable: false, locks: Vec::new(), waiting: Vec::new() };
    Arc::new(Node { folder: data.info.folder, data: Mutex::new(data) })
}

fn create(files: &'static Files, want: &Wanted, me: Who, key: String, table: &mut Vec<Entry>, now: u32) -> Done<(Arc<Node>, u32)> {
    let folder = want.folder == Some(true);
    let info = Info { folder, link: false, marks: want.marks, size: 0, modified: now };
    let node = new_node(want.path, info);
    let missing = |why| if why == Error::NOT_FOUND { OBJECT_PATH_NOT_FOUND } else { status_of(why) };
    if folder {
        files.create_folder(want.path).map_err(missing)?;
    } else {
        let file = files.file(want.path, FILES_ITSELF | FILES_FOR_READ | FILES_FOR_WRITE | FILES_NEW).map_err(missing)?;
        if want.access & (READ_DATA | EXECUTE | WRITE_DATA | APPEND) != 0 {
            let mut data = node.data.lock();
            (data.file, data.writable) = (Some(file), true);
        }
    }
    if want.marks != 0 {
        let _ = files.set_itself(want.path, None, Some(want.marks)); // признаки — украшение: файл уже создан
    }
    table.push(Entry { key, node: node.clone(), opens: [me].into(), doomed: false });
    watch::tell(&[(watch::ADDED, want.path, folder)]);
    Ok((node, CREATED))
}

/// Закрыть. `whole` — клиент закрыл сам, а не пропал: объявленный, но не присланный хвост дописать нулями.
pub fn close(files: &'static Files, node: &Arc<Node>, id: u64, delete: bool, whole: bool) -> Done {
    // Дописывать хвост долго, поэтому делаем это, пока таблица свободна. Файлу, который сейчас удалят, хвост не нужен.
    let last = |entry: &Entry| Arc::ptr_eq(&entry.node, node) && (entry.doomed || delete) && entry.opens.len() == 1;
    let mut result = Ok(());
    if whole && !TABLE.lock().iter().any(last) {
        result = node.data.lock().settle();
    }
    let mut table = TABLE.lock();
    let Some(at) = table.iter().position(|entry| Arc::ptr_eq(&entry.node, node)) else { return Err(FILE_CLOSED) };
    let entry = &mut table[at];
    entry.opens.retain(|open| open.id != id);
    entry.doomed |= delete;
    let mut data = node.data.lock();
    data.locks.retain(|lock| lock.open != id);
    for waiting in core::mem::take(&mut data.waiting) {
        if waiting.wanted.iter().any(|lock| lock.open == id) { waiting.later.answer(RANGE_NOT_LOCKED, &[]) } else { data.waiting.push(waiting) }
    }
    data.serve_waiting();
    if !entry.opens.iter().any(|open| open.access & (READ_DATA | EXECUTE | WRITE_DATA | APPEND) != 0) {
        let changed = data.file.is_some() && data.writable;
        result = result.and(data.close());
        if changed && !entry.doomed {
            watch::tell(&[(watch::MODIFIED, &data.path, false)]);
        }
    }
    if entry.opens.is_empty() {
        if entry.doomed {
            match files.remove(&data.path) {
                Ok(()) => watch::tell(&[(watch::REMOVED, &data.path, node.folder)]),
                Err(why) => {
                    os::warn!("{} was not deleted: {why}", data.path);
                    result = result.and(Err(status_of(why)));
                }
            }
        }
        drop(data);
        table.swap_remove(at);
    }
    result
}

pub fn doomed(node: &Arc<Node>) -> bool {
    TABLE.lock().iter().any(|entry| Arc::ptr_eq(&entry.node, node) && entry.doomed)
}
/// Удалить, когда закроет последний, — или передумать.
pub fn doom(files: &'static Files, node: &Arc<Node>, yes: bool) -> Done {
    let mut table = TABLE.lock();
    let entry = table.iter_mut().find(|entry| Arc::ptr_eq(&entry.node, node)).ok_or(FILE_CLOSED)?;
    if yes {
        let data = node.data.lock();
        if data.info.marks & FILES_READ_ONLY != 0 || data.path.matches('/').count() < 2 {
            return Err(CANNOT_DELETE); // только для чтения или сам том
        }
        if node.folder && !files.list(&data.path).map_err(status_of)?.is_empty() {
            return Err(DIRECTORY_NOT_EMPTY);
        }
    }
    entry.doomed = yes;
    drop(table);
    if yes {
        watch::doomed(node);
    }
    Ok(())
}

pub fn rename(files: &'static Files, node: &Arc<Node>, to: &str, replace: bool) -> Done {
    let mut table = TABLE.lock();
    let at = table.iter().position(|entry| Arc::ptr_eq(&entry.node, node)).ok_or(FILE_CLOSED)?;
    let (old_key, new_key) = (table[at].key.clone(), key_of(to));
    let from = node.path();
    if from == to {
        return Ok(());
    }
    if from.matches('/').count() < 2 || new_key.starts_with(&(old_key.clone() + "/")) {
        return Err(ACCESS_DENIED); // сам том или папка внутрь самой себя
    }
    if new_key != old_key {
        match files.info_itself(to) {
            Ok(_) if !replace => return Err(OBJECT_NAME_COLLISION),
            Ok(info) if info.folder || info.marks & FILES_READ_ONLY != 0 || table.iter().any(|entry| entry.key == new_key) => return Err(ACCESS_DENIED),
            Ok(_) | Err(Error::NOT_FOUND) => {}
            Err(why) => return Err(status_of(why)),
        }
    }
    // Служба files открытый файл не переименует: закрыть, переименовать; понадобится — откроется снова.
    let mut data = node.data.lock();
    data.settle()?;
    data.close()?;
    // Ярлык поверх своего же файла не кладём: файла бы не стало. Узнать в нём ярлык можно только теперь, когда он закрыт.
    if new_key != old_key && files.leads_to(&from, to) {
        return Err(ACCESS_DENIED);
    }
    files.rename(&from, to).map_err(|why| if why == Error::NOT_FOUND { OBJECT_PATH_NOT_FOUND } else { status_of(why) })?;
    data.path = to.into();
    drop(data);
    table[at].key = new_key.clone();
    if node.folder {
        // Всё, что открыто внутри папки, переехало вместе с ней.
        for entry in table.iter_mut() {
            if let Some(rest) = entry.key.strip_prefix(&old_key).filter(|rest| rest.starts_with('/')) {
                entry.key = new_key.clone() + rest;
                let mut data = entry.node.data.lock();
                data.path = String::from(to) + &data.path[from.len()..];
            }
        }
    }
    if parent(&from) == parent(to) {
        watch::tell(&[(watch::OLD_NAME, &from, node.folder), (watch::NEW_NAME, to, node.folder)]);
    } else {
        watch::tell(&[(watch::REMOVED, &from, node.folder), (watch::ADDED, to, node.folder)]);
    }
    Ok(())
}

/// Список папки. Про файлы, которые сейчас пишут, здесь знают больше, чем диск.
pub fn list(files: &'static Files, folder: &str) -> Done<Vec<(String, Info)>> {
    let mut found = files.list(folder).map_err(status_of)?;
    let key = key_of(folder);
    for entry in TABLE.lock().iter() {
        if let Some((above, name)) = entry.key.rsplit_once('/')
            && above == key
            && !entry.node.folder
            && let Some(place) = found.iter_mut().find(|(other, _)| key_of(other) == name)
        {
            place.1 = entry.node.info();
        }
    }
    Ok(found)
}
