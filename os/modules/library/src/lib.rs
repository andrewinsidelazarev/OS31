//! Служба library: файлы всех дисков одним списком (`abi/library.h`).
//!
//! Главный поток отвечает программам и смотрит, какие диски на месте; обходит диски и читает подписи песен второй поток
//! (`walk.rs`): это минуты, а ответ нужен сразу. Между ними — список под замком (`index.rs`), и держат его оба недолго.
#![no_std]

mod index;
mod shelf;
mod store;
mod themes;
mod walk;

use core::time::Duration;
use index::{Index, Row, Taste, Wish};
use os::{
    Bell, Error, Message, Mutex, Port, Request, Result, Watchers,
    abi::*,
    alloc::{boxed::Box, string::String, sync::Arc, vec, vec::Vec},
    files::Files,
    receive_any,
    settings::{News, Settings},
    thread,
};
use shelf::Shelves;
use themes::Rules;

os::program!(main);

/// Списков, открытых одной программой и всеми сразу.
const LISTS: usize = 8;
const ALL_LISTS: usize = 64;
/// Обходили недавно — новой программе хватит этого, мкс.
const RECENT: u64 = 60_000_000;

pub struct Shared {
    pub index: Mutex<Index>,
    /// Звонит, когда обходчику есть что делать.
    pub bell: Bell,
}
impl Shared {
    pub fn change<T>(&self, what: impl FnOnce(&mut Index) -> T) -> T {
        let mut index = self.index.lock();
        index.change += 1;
        what(&mut index)
    }
    /// Чем занят обходчик.
    pub fn doing(&self, what: u32) {
        if self.index.lock().doing != what {
            self.change(|index| index.doing = what);
        }
    }
}

struct List {
    client: u32,
    number: u32,
    what: u32,
    rows: Vec<Row>,
}
struct Service {
    shared: &'static Shared,
    files: Files,
    lists: Vec<List>,
    last: u32,
    watchers: Watchers,
    /// Когда диски обходили в последний раз; 0 — ещё ни разу.
    walked: u64,
    /// Какую перемену подписчики уже знают.
    told: u32,
    /// Диски библиотеки и порт, через который их читает служба files.
    shelves: Shelves,
    shelf_port: Port,
    /// Служба files перезапускается дольше обычного, и дисков библиотеки пока нет.
    lost: bool,
    settings: Option<(Settings, News)>,
}

/// На каком языке человек читает имена программ.
fn language(settings: &Option<(Settings, News)>) -> String {
    settings.as_ref().and_then(|(settings, _)| settings.get("shell.language").ok()).filter(|mark| !mark.is_empty()).unwrap_or_else(|| "en".into())
}

fn main() -> Result {
    let _door = Port::serve("library")?; // пока порт жив, служба открыта
    let shared: &'static Shared = Box::leak(Box::new(Shared { index: Mutex::new(Index::default()), bell: Bell::new() }));
    let files = Files::open()?;
    let settings = Settings::open().and_then(|settings| News::new(&settings, &["shell.language"]).map(|news| (settings, news))).ok();
    let rules = Rules::load(&files).unwrap_or_else(|why| {
        os::warn!("the categories were not read: {why}");
        Rules::default()
    });
    shared.index.lock().taste = Arc::new(Taste { language: language(&settings), rules });
    let mut walker = walk::Walker::new(shared)?;
    core::mem::forget(thread::spawn(48 * 1024, 3, move || walker.run())?); // работает, пока работает служба
    let mut it = Service {
        shared,
        files,
        lists: Vec::new(),
        last: 0,
        watchers: Watchers::new(),
        walked: 0,
        told: 0,
        shelves: Shelves::default(),
        shelf_port: Port::new()?,
        lost: false,
        settings,
    };
    it.attach();
    let mut buffer = vec![0; 2048];
    const SECOND: u64 = 1_000_000;
    let mut next = 0;
    loop {
        let (quiet, now) = (it.watchers.is_empty() && !it.lost, os::clock_us());
        if quiet {
            next = now + SECOND;
        } else if now >= next {
            // По часам, а не «когда просьбы кончатся»: их может быть много подряд.
            if it.lost {
                it.attach();
            }
            it.look();
            next = os::clock_us() + SECOND;
        }
        let wait = if quiet { os::FOREVER } else { Duration::from_micros(next.saturating_sub(os::clock_us()).max(1000)) };
        let Ok((from, message)) = receive_any(&mut buffer, wait) else { continue };
        if it.settings.as_ref().is_some_and(|(settings, news)| news.hears(settings, from, &message)) {
            it.speak();
            continue;
        }
        match message {
            Message::Request(request, data) if from == it.shelf_port.id() => it.shelf(request, data),
            Message::Request(request, data) => it.answer(request, data),
            // Полку отпустила служба files: она перезапустилась и о нас уже не знает.
            Message::Gone(_) if from == it.shelf_port.id() => it.attach(),
            Message::Gone(client) => {
                it.lists.retain(|list| list.client != client);
                it.watchers.gone(client);
            }
            Message::Event(_) => {}
        }
    }
}

impl Service {
    /// Человек сменил язык: у программ другие имена.
    fn speak(&mut self) {
        let now = language(&self.settings);
        self.shared.change(|index| {
            if index.taste.language != now {
                index.taste = Arc::new(Taste { language: now, rules: index.taste.rules.clone() });
                index.dress();
            }
        });
    }
    /// Человек сказал, что это за программа или чем полна папка (`LIBRARY_THEME`).
    fn theme(&mut self, data: &[u8], all: bool) -> Result<[u32; 4]> {
        let text = core::str::from_utf8(data).map_err(|_| Error::BAD_VALUE)?;
        let (path, theme) = text.split_once('\0').ok_or(Error::BAD_VALUE)?;
        if !theme.is_empty() && themes::split(theme).is_none() || path.contains(['\t', '\n']) || path.ends_with('/') {
            return Err(Error::BAD_VALUE);
        }
        let (volume, place) = path.strip_prefix('/').map(|path| path.split_at(path.find('/').unwrap_or(path.len()))).ok_or(Error::BAD_VALUE)?;
        let taste = {
            let index = self.shared.index.lock();
            let disk = index.volumes.iter().find(|known| known.here && known.name == volume).ok_or(Error::NOT_FOUND)?;
            // При включении правила не прочитались — читаем сейчас, и не вышло опять, значит, не меняем ничего.
            let mut rules = if index.taste.rules.known { index.taste.rules.clone() } else { Rules::load(&self.files)? };
            rules.set(&disk.id, place, theme, all);
            Taste { language: index.taste.language.clone(), rules }
        };
        taste.rules.save(&self.files)?; // не записалось — не меняем и на экране: иначе после включения выбор пропал бы молча
        self.shared.change(|index| {
            index.taste = Arc::new(taste);
            index.dress();
        });
        self.shelves = Shelves::default();
        Ok([0; 4])
    }
    /// Категория программы. Метку диска спрашиваем у службы `files`: сами диски могли ещё ни разу не обходить.
    fn theme_of(&self, data: &[u8]) -> Result<String> {
        let text = core::str::from_utf8(data).map_err(|_| Error::BAD_VALUE)?;
        let (path, own) = text.split_once('\0').ok_or(Error::BAD_VALUE)?;
        let (volume, place) = path.strip_prefix('/').and_then(|path| Some(path.split_at(path.find('/')?))).ok_or(Error::BAD_VALUE)?;
        let disks = walk::present(&self.files).unwrap_or_default();
        let disk = disks.iter().find(|disk| disk.0 == volume).map_or("", |disk| &disk.1);
        Ok(self.shared.index.lock().taste.rules.of(disk, place, own))
    }
    /// Завести диски библиотеки.
    fn attach(&mut self) {
        self.lost = false;
        for _ in 0..5 {
            match self.files.shelf(&shelf::DISKS, &self.shelf_port) {
                Ok(_) => return,
                Err(Error::RESTARTED) => {} // это весть о прошлом разе: теперь служба новая
                Err(Error::ABSENT) => os::sleep(Duration::from_millis(200)),
                Err(why) => {
                    os::warn!("the library disks were not accepted: {why}");
                    return;
                }
            }
        }
        self.lost = true; // службы files всё ещё нет: попробуем через секунду
    }
    /// Служба files спрашивает, что стоит на полке (`abi/shelf.h`). Она ждёт ответа, и самим к ней с этой же полкой обращаться нельзя.
    fn shelf(&mut self, request: Request, data: &[u8]) {
        let [disk, from, ..] = request.arg();
        let path = core::str::from_utf8(data).unwrap_or("");
        if request.code() == SHELF_LIST && from == 0 {
            self.wake(RECENT);
        }
        let (shared, disk) = (self.shared, disk as usize);
        let _ = match request.code() {
            SHELF_LIST => match self.shelves.list(shared, disk, path, from as usize, request.out_size()) {
                Some((out, next)) if !out.is_empty() || next == 0 => request.reply(0, [next as u32, 0, 0, 0], &out),
                Some(_) => request.refuse(Error::TOO_BIG),
                None => request.refuse(Error::NOT_FOUND),
            },
            SHELF_LOOK => match self.shelves.look(shared, disk, path) {
                Some(Some(link)) => request.reply(0, [FILES_IS_LINK, 0, 0, 0], link.as_bytes()),
                Some(None) => request.reply(0, [FILES_IS_FOLDER, 0, 0, 0], &[]),
                None => request.refuse(Error::NOT_FOUND),
            },
            _ => request.refuse(Error::NO_OPERATION),
        };
    }
    /// Раз в секунду, пока у списка есть зрители: не сменились ли диски, не нашлось ли нового.
    fn look(&mut self) {
        let now = walk::present(&self.files);
        let mut index = self.shared.index.lock();
        if walk::notice(now, &mut index) {
            index.doing = LIBRARY_LOOKING;
            self.shared.bell.ring();
        }
        if index.change != self.told {
            self.told = index.change;
            self.watchers.tell(LIBRARY_EV_CHANGED, [index.doing, index.change, 0, 0]);
        }
    }
    /// Кому-то нужен список. `age` — обходили раньше этого, мкс, — пора снова.
    fn wake(&mut self, age: u64) {
        let (now, volumes) = (os::clock_us(), walk::present(&self.files));
        let mut index = self.shared.index.lock();
        let new = walk::notice(volumes, &mut index);
        let old = self.walked == 0 || now - self.walked >= age;
        if old && index.doing != LIBRARY_LOOKING {
            index.volumes.iter_mut().for_each(|volume| volume.stale = true);
        }
        if old {
            self.walked = now;
        }
        if old || new {
            index.doing = LIBRARY_LOOKING; // сразу: иначе программа решила бы, что искать уже кончили и ничего нет
            self.shared.bell.ring();
        }
    }
    fn answer(&mut self, mut request: Request, data: &[u8]) {
        if !request.has_right("files") {
            let _ = request.refuse(Error::DENIED);
            return;
        }
        let ([first, second, ..], client) = (request.arg(), request.client());
        let done = match request.code() {
            LIBRARY_STATE => {
                let index = self.shared.index.lock();
                let unread = index.items(LIBRARY_MUSIC).filter(|item| item.tags.is_none()).count();
                Ok([index.items(first).count() as u32, index.doing, index.change, unread as u32])
            }
            LIBRARY_FIND if request.in_size() > data.len() => Err(Error::TOO_BIG),
            LIBRARY_FIND => self.find(&request, data),
            LIBRARY_ROWS => return self.rows(request, first, second as usize),
            LIBRARY_CLOSE => {
                let before = self.lists.len();
                self.lists.retain(|list| (list.client, list.number) != (client, first));
                if self.lists.len() < before { Ok([0; 4]) } else { Err(Error::NOT_FOUND) }
            }
            LIBRARY_WATCH => self.watchers.add(&mut request).map(|()| {
                self.wake(RECENT);
                [0; 4]
            }),
            LIBRARY_REFRESH => {
                self.wake(0);
                Ok([0; 4])
            }
            LIBRARY_GONE if !request.has_right("files.write") => Err(Error::DENIED),
            LIBRARY_GONE => {
                let path = core::str::from_utf8(data).unwrap_or("");
                self.shared.change(|index| index.gone(path));
                self.shelves = Shelves::default();
                Ok([0; 4])
            }
            LIBRARY_THEME_OF if request.in_size() > data.len() => Err(Error::TOO_BIG),
            LIBRARY_THEME_OF => {
                let _ = match self.theme_of(data) {
                    Ok(theme) => request.reply(0, [0; 4], theme.as_bytes()),
                    Err(why) => request.refuse(why),
                };
                return;
            }
            LIBRARY_THEME if !request.has_right("files.write") => Err(Error::DENIED),
            LIBRARY_THEME if request.in_size() > data.len() => Err(Error::TOO_BIG),
            LIBRARY_THEME => {
                self.wake(u64::MAX); // служба могла ещё не знать, какие диски на месте
                self.theme(data, first == 1)
            }
            _ => Err(Error::NO_OPERATION),
        };
        let _ = match done {
            Ok(ret) => request.reply(0, ret, &[]),
            Err(why) => request.refuse(why),
        };
    }
    fn find(&mut self, request: &Request, data: &[u8]) -> Result<[u32; 4]> {
        let ([kind, what, order, inside], client) = (request.arg(), request.client());
        let text = core::str::from_utf8(data).map_err(|_| Error::BAD_VALUE)?;
        let (words, key) = text.split_once('\0').unwrap_or((text, ""));
        let tagged = |what| matches!(what, LIBRARY_ARTISTS | LIBRARY_ALBUMS);
        if !(LIBRARY_MUSIC..=LIBRARY_PLAYLISTS).contains(&kind)
            || what.max(inside) > LIBRARY_SYSTEMS
            || kind != LIBRARY_PROGRAMS && what.max(inside) > LIBRARY_TYPES
            || order > LIBRARY_BY_TIME
            || kind != LIBRARY_MUSIC && (tagged(what) || tagged(inside))
        {
            return Err(Error::BAD_VALUE);
        }
        if self.lists.len() >= ALL_LISTS || self.lists.iter().filter(|list| list.client == client).count() >= LISTS {
            return Err(Error::FULL);
        }
        self.wake(u64::MAX);
        let (items, change) = {
            let index = self.shared.index.lock();
            (index.among(kind, what, inside).cloned().collect::<Vec<Arc<_>>>(), index.change)
        };
        let words: Vec<String> = words.split_whitespace().map(str::to_lowercase).collect();
        let rows = Wish { what, order, words, inside: (inside != 0).then_some((inside, key)) }.rows(&items);
        self.last = self.last.wrapping_add(1).max(1);
        let count = rows.len() as u32;
        self.lists.push(List { client, number: self.last, what, rows });
        Ok([self.last, count, change, 0])
    }
    fn rows(&self, request: Request, number: u32, from: usize) {
        let list = self.lists.iter().find(|list| (list.client, list.number) == (request.client(), number));
        let Some(list) = list else {
            let _ = request.refuse(Error::NOT_FOUND);
            return;
        };
        let (mut out, room) = (Vec::new(), request.out_size().min(65536));
        let mut next = from;
        while list.rows.get(next).is_some_and(|row| row.put(list.what, &mut out, room)) {
            next += 1;
        }
        let _ = if next == from && from < list.rows.len() {
            request.refuse(Error::TOO_BIG)
        } else {
            request.reply(0, [if next < list.rows.len() { next as u32 } else { 0 }, 0, 0, 0], &out)
        };
    }
}
