//! Чтение файлов в стороне от самой службы.
//!
//! Диск отвечает не сразу: 64 КБ с карты Evo — это четверть секунды. Читай их сама служба, всё это время она никого бы не слышала,
//! а через неё идёт звук. Кто-то открывает большую песню — и прерывается та, которую сейчас слушают. Поэтому ждут диска
//! отдельные потоки. Замок службы (`Shared`) такой поток берёт, только когда байты уже у него.
//!
//! Песню, которую играют, поток читает ещё и наперёд — пока никто ни о чём не просит (`ahead.rs`).
//!
//! Стек и буфер потока — 96 КБ. Те, что нужны каждый день, ждут просьб всегда, а чтец архивов заводится под первую просьбу и без дела уходит.
use os::{
    Bell, Error, Mutex, Request, Result,
    abi::{FILES_FOR_READ, FILES_OUTSIDE, FORMATS_ARCHIVE, FORMATS_HEAD},
    alloc::{boxed::Box, collections::VecDeque, string::String, sync::Arc, vec, vec::Vec},
    files::{File, Files},
    thread::{self, Thread},
};

use crate::{
    Shared,
    ahead::{self, Ahead},
};
use core::{
    sync::atomic::{AtomicU32, Ordering::Relaxed},
    time::Duration,
};

/// Сколько просьб, кроме чтения песен, сейчас ждёт диска. Пока они есть, запас песни растёт только до самого нужного: обложка появится
/// раньше.
static OTHERS: AtomicU32 = AtomicU32::new(0);
/// Как часто смотреть, не закрыли ли песню: от неё остался запас.
const LOOK: Duration = Duration::from_secs(1);

/// Файл и его начало: по нему узнают формат.
pub type Opened = Result<(File<'static>, Vec<u8>)>;

enum Wish {
    /// Программа просит открыть файл. `kind` — чего она ждёт: картинку, текст, звук; `None` — только узнать формат.
    Open { request: Request, path: String, kind: Option<u32> },
    /// Модулю нужен кусок файла. Файл держит и просьба: работа могла уже кончиться. `song` — это песня, которую играют.
    Read { request: Request, file: Arc<File<'static>>, offset: u64, song: bool },
}
impl Wish {
    fn song(&self) -> bool {
        matches!(self, Wish::Read { song: true, .. })
    }
}
#[derive(Default)]
struct Queue {
    wishes: VecDeque<Wish>,
    /// Поток работает или ждёт просьбы. Меняется только вместе с очередью, под одним замком: иначе просьба, положенная в миг, когда поток уходит,
    /// осталась бы лежать.
    alive: bool,
}
pub struct Reader {
    files: &'static Files,
    /// Столько поток ждёт следующей просьбы; `FOREVER` — всегда.
    stays: Duration,
    queue: Mutex<Queue>,
    /// Песни, которые сейчас играют, и что из них прочитано наперёд.
    songs: Mutex<Vec<Ahead>>,
    bell: Bell,
    service: Mutex<Option<Shared>>,
    thread: Mutex<Option<Thread<()>>>,
}
impl Reader {
    pub fn new(files: &'static Files, stays: Duration) -> &'static Reader {
        Box::leak(Box::new(Reader {
            files,
            stays,
            queue: Mutex::new(Queue::default()),
            songs: Mutex::new(Vec::new()),
            bell: Bell::new(),
            service: Mutex::new(None),
            thread: Mutex::new(None),
        }))
    }
    pub fn start(&'static self, service: Shared) -> Result {
        *self.service.lock() = Some(service);
        if self.stays == os::FOREVER { self.hire() } else { Ok(()) }
    }
    /// Потока нет — завести. Стека ему столько же, сколько самой службе: он доводит открытие файла до конца. Зовёт только главный поток.
    fn hire(&'static self) -> Result {
        let Some(service) = *self.service.lock() else { return Err(Error::ABSENT) };
        if core::mem::replace(&mut self.queue.lock().alive, true) {
            return Ok(());
        }
        let mut thread = self.thread.lock();
        *thread = None; // прежний уже попрощался и вот-вот кончится: дождаться его — мгновение
        *thread = Some(thread::spawn(32 * 1024, 6, move || self.work(service)).inspect_err(|_| self.queue.lock().alive = false)?);
        Ok(())
    }
    pub fn open(&'static self, request: Request, path: &str, kind: Option<u32>) {
        self.give(Wish::Open { request, path: path.into(), kind });
    }
    /// `room` — место, через которое отдать байты из запаса.
    pub fn read(&'static self, request: Request, file: &Arc<File<'static>>, offset: u64, song: bool, room: &mut [u8]) {
        let size = request.out_size().min(room.len());
        match if song { self.stock(file, offset, &mut room[..size]) } else { 0 } {
            0 => self.give(Wish::Read { request, file: file.clone(), offset, song }),
            got => {
                let _ = request.reply(0, [got as u32, 0, 0, 0], &room[..got]);
                self.bell.ring(); // в запасе появилось место
            }
        }
    }
    /// Взять кусок песни из запаса. Ноль — его там нет.
    fn stock(&self, file: &Arc<File<'static>>, offset: u64, room: &mut [u8]) -> usize {
        let mut songs = self.songs.lock();
        if !songs.iter().any(|one| one.of(file)) {
            songs.push(Ahead::new(file));
        }
        songs.iter_mut().find(|one| one.of(file)).map_or(0, |one| one.take(offset, room))
    }
    /// Никто ни о чём не просит — самое время прочитать кусок песни наперёд. `None` — песен сейчас нет, `false` — читать пока не нужно.
    fn ahead(&self) -> Option<bool> {
        let next = {
            let mut songs = self.songs.lock();
            songs.retain(|one| !one.over());
            if songs.is_empty() {
                return None;
            }
            Ahead::next(&songs, OTHERS.load(Relaxed) == 0 && ahead::roomy())
        };
        let Some((file, offset)) = next else { return Some(false) };
        let part = ahead::part(&file, offset); // без замка: служба тем временем отдаёт то, что есть
        if let Some(one) = self.songs.lock().iter_mut().find(|one| one.of(&file)) {
            one.add(offset, part);
        }
        Some(true)
    }
    fn give(&'static self, wish: Wish) {
        OTHERS.fetch_add(u32::from(!wish.song()), Relaxed);
        self.queue.lock().wishes.push_back(wish);
        self.bell.ring();
        if let Err(why) = self.hire() {
            for wish in core::mem::take(&mut self.queue.lock().wishes) {
                OTHERS.fetch_sub(u32::from(!wish.song()), Relaxed);
                let (Wish::Open { request, .. } | Wish::Read { request, .. }) = wish;
                let _ = request.refuse(why);
            }
        }
    }
    fn work(&self, service: Shared) {
        let mut room = vec![0; 65536];
        loop {
            let heard = self.bell.count();
            let wish = self.queue.lock().wishes.pop_front();
            let song = wish.as_ref().is_none_or(Wish::song);
            let _ = match wish {
                None => {
                    match self.ahead() {
                        None => {}
                        Some(more) => {
                            if !more {
                                self.bell.wait(heard, LOOK);
                            }
                            continue;
                        }
                    }
                    self.bell.wait(heard, self.stays);
                    let mut queue = self.queue.lock();
                    if self.bell.count() == heard && queue.wishes.is_empty() && self.stays != os::FOREVER {
                        queue.alive = false;
                        return;
                    }
                    continue;
                }
                Some(Wish::Open { request, path, kind }) => {
                    let opened = self.begin(&path, kind);
                    service.lock().opened(request, &path, kind, opened);
                    Ok(())
                }
                Some(Wish::Read { request, file, offset, song }) => {
                    let size = request.out_size().min(room.len());
                    // Пока просьба ждала, этот кусок мог прийти в запас.
                    let done = match if song { self.stock(&file, offset, &mut room[..size]) } else { 0 } {
                        0 => {
                            // Если запас закончился, продолжаем читать тем же
                            // способом. После перемотки первый запрос точный.
                            let fast = song && self.songs.lock().iter().any(|one| one.of(&file) && one.sequential());
                            let done = if fast {
                                file.read_fast_at(offset, &mut room[..size])
                            } else {
                                file.read_at(offset, &mut room[..size])
                            };
                            if let Some(one) = self.songs.lock().iter_mut().find(|one| song && one.of(&file)) {
                                one.read(offset, *done.as_ref().unwrap_or(&0));
                            }
                            done
                        }
                        got => Ok(got),
                    };
                    drop(file); // до ответа: получив его, программа вправе удалить или переименовать этот файл
                    match done {
                        Ok(got) => request.reply(0, [got as u32, 0, 0, 0], &room[..got]),
                        Err(Error::NO_OPERATION) => request.refuse(Error::IO),
                        Err(why) => request.refuse(why),
                    }
                }
            };
            OTHERS.fetch_sub(u32::from(!song), Relaxed);
        }
    }
    fn begin(&self, path: &str, kind: Option<u32>) -> Opened {
        // Архив внутри архива пришлось бы читать через нас же, а этот поток занят им самим: ждали бы вечно.
        let how = if kind == Some(FORMATS_ARCHIVE) { FILES_FOR_READ | FILES_OUTSIDE } else { FILES_FOR_READ };
        let file = self.files.file(path, how)?;
        let mut head = vec![0; FORMATS_HEAD as usize];
        let got = file.read_at(0, &mut head)?;
        head.truncate(got);
        Ok((file, head))
    }
}
