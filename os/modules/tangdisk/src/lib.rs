//! Служба tangdisk: карта microSD модуля Tang — диск ОС, том `/tang`.
//!
//! До карты ESP добирается через ядро, которое работает в Tang: мост к карте есть в ядре ОС. Загрузили в Tang другое ядро — карта
//! занята его программой: том пропадает, а с ядром ОС возвращается сам. Файлов служба не знает: она отдаёт секторы службе `files`.
//!
//! Потоков два. Главный отвечает на вызовы `files`. Второй следит, на месте ли ядро и карта, и сообщает об этом той же `files`. Делал бы
//! это главный — он ждал бы её, пока она ждёт от него секторов.
#![no_std]

mod bridge;
mod card;
mod ring;

use bridge::Bridge;
use card::{BLOCK, Card};
use core::{
    sync::atomic::{AtomicU32, Ordering},
    time::Duration,
};
use os::{
    Bell, Call, Error, Message, Mutex, Port, Request, Result, Service,
    abi::*,
    alloc::{boxed::Box, format, string::String, vec, vec::Vec},
    bytes_of_mut, info, thread, warn,
};

os::program!(main);

/// Том: `/tang`.
const NAME: &str = "tang";
/// Столько блоков за один обмен с картой.
const PORTION: usize = 64;
/// Без дела столько — закрыть серию: карте незачем стоять посреди неё.
const REST: Duration = Duration::from_millis(200);
/// Как часто смотреть, на месте ли ядро и карта, и как часто звать карту, которой не было.
const LOOK: Duration = Duration::from_secs(1);
const CALL: u32 = 5;

struct Disk {
    card: Mutex<Card>,
    /// Который это носитель по счёту: `files` по нему видит, что карту сменили.
    media: AtomicU32,
    /// Картой пользовались с прошлого взгляда: раз отвечает — проверять незачем.
    used: AtomicU32,
    /// Карта пропала или ушёл клиент — может быть, это служба `files`.
    news: Bell,
}

// ---- Главный поток: секторы ----

/// Клиент работает с тем носителем, о котором спросил `BLOCK_INFO`.
struct Client {
    number: u32,
    media: u32,
}

impl Disk {
    fn answer(&self, request: Request, clients: &mut Vec<Client>, buffer: &mut [u8]) -> Result {
        let mut card = self.card.lock();
        if card.ready() && !card.here() {
            card.forget(); // в Tang загрузили другое ядро
        }
        let media = self.media.load(Ordering::Acquire);
        if request.code() == BLOCK_INFO && card.ready() && card.check().is_ok() {
            clients.retain(|client| client.number != request.client());
            clients.push(Client { number: request.client(), media });
            let about = [BLOCK as u32, card.sectors, BLOCK as u32, BLOCK_FLAG_REMOVABLE | media << BLOCK_MEDIA_SHIFT];
            return request.reply(0, about, card.name().as_bytes());
        }
        let known = clients.iter().any(|client| client.number == request.client() && client.media == media);
        if request.code() == BLOCK_INFO || !known || !card.ready() {
            self.news.ring();
            return request.refuse(Error::NO_MEDIA);
        }
        self.used.store(1, Ordering::Release);
        let done = match request.code() {
            BLOCK_READ => read(&mut card, &request, buffer),
            BLOCK_WRITE => write(&mut card, &request, buffer),
            BLOCK_SYNC => card.sync().map_err(|why| fault(&card, None, why)),
            _ => Err(Error::NO_OPERATION),
        };
        if !card.ready() {
            self.news.ring();
        }
        match done {
            Ok(()) => request.reply(0, [0; 4], &[]),
            Err(why) => request.refuse(why),
        }
    }
}
/// Отказ карты: строка в журнал и ошибка для клиента.
fn fault(card: &Card, block: Option<u32>, why: &'static str) -> Error {
    if !card.ready() {
        return Error::NO_MEDIA;
    }
    match block {
        Some(block) => warn!("microSD in Tang, block {block}: {why}"),
        None => warn!("microSD in Tang: {why}"),
    }
    Error::IO
}
fn inside(card: &Card, block: u32, count: usize) -> Result {
    if u64::from(block) + count as u64 <= u64::from(card.sectors) { Ok(()) } else { Err(Error::BAD_VALUE) }
}
fn read(card: &mut Card, request: &Request, buffer: &mut [u8]) -> Result {
    let [block, offset, ..] = request.arg();
    let (mut block, mut skip) = (block.saturating_add(offset / BLOCK as u32), offset as usize % BLOCK);
    let (mut done, size) = (0, request.out_size());
    while done < size {
        let count = (skip + size - done).div_ceil(BLOCK).min(PORTION);
        inside(card, block, count)?;
        let data = &mut buffer[..count * BLOCK];
        card.read(block, data).map_err(|why| fault(card, Some(block), why))?;
        let part = (data.len() - skip).min(size - done);
        request.store(done, &data[skip..skip + part])?;
        done += part;
        block += count as u32;
        skip = 0;
    }
    Ok(())
}
fn write(card: &mut Card, request: &Request, buffer: &mut [u8]) -> Result {
    let ([mut block, offset, ..], size) = (request.arg(), request.in_size());
    if offset != 0 || size == 0 || !size.is_multiple_of(BLOCK) {
        return Err(Error::BAD_VALUE);
    }
    inside(card, block, size / BLOCK)?;
    let mut done = 0;
    while done < size {
        let data = &mut buffer[..(size - done).min(PORTION * BLOCK)];
        if request.fetch(done, data)? != data.len() {
            return Err(Error::BAD_VALUE);
        }
        card.write(block, data).map_err(|why| fault(card, Some(block), why))?;
        done += data.len();
        block += (data.len() / BLOCK) as u32;
    }
    Ok(())
}

// ---- Второй поток: ядро, карта и служба files ----

struct Follower {
    disk: &'static Disk,
    port: &'static Port,
    files: Service,
    /// Наш диск у службы `files`: его номер и с каким носителем мы его отдали.
    volume: Option<(u32, u32)>,
    /// Почему карты нет: одна причина — одна строка в журнале.
    said: &'static str,
    /// Сколько взглядов ещё не звать карту.
    pause: u32,
}
impl Follower {
    /// Можно ли с картой работать. Нет её — позвать.
    fn card(&mut self) -> bool {
        let mut card = self.disk.card.lock();
        if !card.here() {
            card.forget();
            (self.pause, self.said) = (0, "");
            return false;
        }
        if card.ready() && (self.disk.used.swap(0, Ordering::AcqRel) != 0 || card.check().is_ok()) {
            return true;
        }
        card.forget();
        if self.pause > 0 {
            self.pause -= 1;
            return false;
        }
        match card.open() {
            Ok(()) => {
                let next = self.disk.media.load(Ordering::Acquire) % 0xFFFF + 1; // в ответе — 16 разрядов, и ноль там не номер
                self.disk.media.store(next, Ordering::Release);
                let why = card.reason();
                let why = if why.is_empty() { String::new() } else { format!(": {why}") };
                info!("microSD in Tang: \"{}\", {} MB, {} MHz{why}", card.name(), card.sectors / 2048, card.megahertz());
                self.said = "";
                true
            }
            Err(why) => {
                if why != self.said {
                    info!("microSD in Tang: {why}");
                }
                (self.said, self.pause) = (why, CALL - 1);
                false
            }
        }
    }
    /// Диск появился, пропал или стал другим — сказать службе `files`. Замок карты в это время отпущен: `files` сразу спросит о ней.
    fn tell(&mut self, here: bool) {
        let mut first = [files_volume::default()];
        // Перезапущенная служба files о нас не знает, а познакомится этим вызовом.
        if self.files.call(Call::new(FILES_VOLUME).receive(bytes_of_mut(&mut first))).is_err_and(|why| why == Error::RESTARTED) {
            self.volume = None;
        }
        let media = self.disk.media.load(Ordering::Acquire);
        if let Some((number, given)) = self.volume
            && !(here && given == media)
        {
            let _ = self.files.call(Call::new(FILES_DETACH).args([number, 0, 0, 0]));
            self.volume = None;
        }
        if here && self.volume.is_none() {
            match self.files.call(Call::new(FILES_ATTACH).send(NAME.as_bytes()).events_to(self.port)) {
                Ok(answer) => self.volume = Some((answer.ret[0], media)),
                Err(Error::RESTARTED) => self.disk.news.ring(),
                Err(why) => warn!("microSD in Tang: the volume was not accepted: {why}"),
            }
        }
    }
}

fn main() -> Result {
    let card = Card::new(Bridge::new(Service::open("tang.link")?));
    let disk: &'static Disk = Box::leak(Box::new(Disk { card: Mutex::new(card), media: AtomicU32::new(0), used: AtomicU32::new(0), news: Bell::new() }));
    let port: &'static Port = Box::leak(Box::new(Port::new()?));
    let mut follower = Follower { disk, port, files: Service::open("files")?, volume: None, said: "", pause: 0 };
    let _follower = thread::spawn(12 * 1024, 6, move || {
        loop {
            let heard = disk.news.count();
            let here = follower.card();
            follower.tell(here);
            disk.news.wait(heard, LOOK);
        }
    })?;
    let (mut clients, mut buffer) = (Vec::new(), vec![0; PORTION * BLOCK]);
    loop {
        let wait = if disk.card.lock().busy() { REST } else { Duration::MAX };
        match port.receive(&mut [], wait) {
            Ok(Message::Request(request, _)) => {
                let _ = disk.answer(request, &mut clients, &mut buffer);
            }
            Ok(Message::Gone(number)) => {
                clients.retain(|client| client.number != number);
                disk.news.ring();
            }
            Ok(Message::Event(_)) => {}
            Err(Error::TIMEOUT) => disk.card.lock().rest(),
            Err(why) => return Err(why),
        }
    }
}
