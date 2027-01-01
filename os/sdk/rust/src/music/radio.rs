//! Музыка по ссылке: поток, который приносит байты из сети в службу форматов.
//!
//! ЧТО ТАМ, ПО ССЫЛКЕ? Файл или радиостанция — а адреса у них одинаковые, и скажет об этом только ответ сервера ([`kind`]). У файла есть размер, у
//! эфира конца нет. ФАЙЛ скачиваем в память службы целиком, на диски ничего не пишем, и дальше это обычная песня: с длиной, перемоткой и
//! следующей за ней. Не помещается — играем на ходу, как эфир, но в конце песня кончается.
//!
//! СТАНЦИЯ — это обычная страница HTTP, у которой нет конца: сервер отвечает «вот, держи» и присылает кадры MP3 или AAC, пока соединение не
//! закроют. Просим у него и подписи (`Icy-MetaData: 1`): тогда через каждые `icy-metaint` байтов звука он вставляет короткий кусок текста, и в
//! нём сказано, что сейчас играет: `StreamTitle='Нора Лето - Берег на двоих';`. Эти куски вынимаем: в звуке им не место. Рядом бывает и адрес
//! обложки: `StreamUrl='http://…/24609.jpg';`. У станций OGG таких кусков нет: название едет внутри самого звука, и узнаёт его модуль
//! формата — мы спрашиваем у службы, не сменилось ли оно.
//!
//! КТО ЧТО ДЕЛАЕТ. Соединение, подписи и байты — здесь, в своём потоке: сеть задумывается на секунды, а проигрыватель должен слушаться сразу.
//! Проигрыватель получает отсюда готовую песню ([`Radio::tuned`]) и читает её, как любую другую. Соединение оборвалось — соединяемся снова и
//! несём байты в ту же песню: пока хватает запаса, этого не слышно.
use super::{About, LONG, Song, picture};
use crate::{
    Bell, Call, Error, Mutex, Result, Service,
    abi::*,
    bytes_of_mut,
    formats::{self, Formats},
    http::{self, Reply, Url},
    names::{extension, name},
    net::Socket,
    playlist, thread,
};
use alloc::{format, string::String, sync::Arc, vec, vec::Vec};
use core::{
    sync::atomic::{AtomicBool, AtomicU32, Ordering},
    time::Duration,
};

/// Столько ждём соединения и каждого куска. Станция, которая молчит дольше, уже не вещает.
const PATIENCE: Duration = Duration::from_secs(12);
/// Начинаем играть, когда принесено столько миллисекунд звука — или прошло `SOON`: на медленной сети дальше ждать незачем.
const FIRST: u64 = 2000;
const SOON: u64 = 3_000_000;
/// Сколько раз подряд соединяться заново: пока ещё ни разу не играло и когда эфир оборвался.
const TRIES: u32 = 2;
const AGAIN: u32 = 9;
/// Форматы, у которых можно играть и поток без начала и конца: у остальных нужен весь файл.
const STREAMS: [&str; 3] = ["mp3", "aac", "ogg"];
/// Файл не больше этого держим и у себя: песню трекера или микросхем открывают заново, когда меняется карта Evo. Больше — это записанный звук,
/// его второй раз не открывают, а вторая копия заняла бы память зря.
const KEEP: u64 = 1 << 20;
/// Наперёд, пока играет другая песня, большие файлы не качаем: память нужна и другим программам.
const AHEAD: u64 = 8 << 20;

/// Что станция говорит о себе и о том, что играет.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Words {
    pub station: String,
    pub title: String,
    pub artist: String,
    /// Обложка песни: адрес картинки или она сама.
    pub art: String,
    pub cover: Option<Arc<Vec<u8>>>,
}
/// Что нашлось по ссылке.
pub enum Caught {
    /// Звук идёт, пока идут байты: станция или файл, который в память целиком не взять.
    Stream(Song),
    /// Файл, и он уже весь у службы. Небольшой есть и у нас: его имя и он сам.
    File(Song, Option<(String, Arc<Vec<u8>>)>),
}
/// Что известно о ссылке, пока песня по ней ещё не открылась.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Coming {
    /// Сервер ещё не ответил.
    Unknown,
    /// Это станция.
    Air,
    /// Это файл, и столько его уже скачано: от 0 до 1.
    File(f32),
}
/// Что искать по ссылке.
#[derive(Clone, PartialEq, Eq)]
pub struct Wish {
    pub url: String,
    /// Которая песня файла и на каких картах Evo её можно играть — как в `Song::open_for`.
    pub song: Option<u32>,
    pub cards: u32,
    /// Песня понадобится потом, а пока играет другая. Станцию наперёд не слушают: это будет `aired`.
    pub ahead: bool,
}
enum Stage {
    Tuning,
    /// Песню можно забрать.
    Ready(Caught),
    Taken,
    /// Наперёд здесь ничего не взять: это станция или слишком большой файл.
    Aired,
    Failed(Error),
}
const UNKNOWN: u32 = u32::MAX;
const AIR: u32 = u32::MAX - 1;
struct Line {
    /// Звоним проигрывателю: есть новости.
    bell: Arc<Bell>,
    quit: AtomicBool,
    /// Будит нас, если пора уходить, пока мы отдыхаем между попытками.
    rest: Bell,
    socket: Mutex<Option<Arc<Socket>>>,
    stage: Mutex<Stage>,
    words: Mutex<(Words, bool)>,
    /// `UNKNOWN`, `AIR` или сколько тысячных долей файла скачано.
    coming: AtomicU32,
}
pub struct Radio {
    line: Arc<Line>,
    thread: thread::Thread<()>,
}
impl Radio {
    pub fn new(wish: Wish, bell: Arc<Bell>) -> Result<Radio> {
        let line = Arc::new(Line {
            bell,
            quit: AtomicBool::new(false),
            rest: Bell::new(),
            socket: Mutex::new(None),
            stage: Mutex::new(Stage::Tuning),
            words: Mutex::new((Words::default(), false)),
            coming: AtomicU32::new(UNKNOWN),
        });
        let ours = line.clone();
        // Работы у потока мало, но опаздывать ей нельзя: не принёс байты вовремя — эфир прервался. Поэтому он чуть ниже самого звука.
        let thread = thread::spawn(24 * 1024, 8, move || run(&ours, &wish))?;
        Ok(Radio { line, thread })
    }
    /// Чем кончился поиск: песня — один раз, отказ — сколько ни спроси. `IO` и `TIMEOUT` — сервер не отвечает, `NOT_FOUND` — такого адреса
    /// нет, `DENIED` — не пускает, остальные — ОС не умеет играть то, что он прислал. `None` — новостей нет.
    pub fn tuned(&self) -> Option<Result<Caught>> {
        let mut stage = self.line.stage.lock();
        match &*stage {
            Stage::Tuning | Stage::Taken | Stage::Aired => None,
            Stage::Failed(why) => Some(Err(*why)),
            Stage::Ready(_) => match core::mem::replace(&mut *stage, Stage::Taken) {
                Stage::Ready(caught) => Some(Ok(caught)),
                _ => None,
            },
        }
    }
    /// Скачивали наперёд, и зря: здесь станция, большой файл или отказ. Когда дойдёт очередь, спросим ещё раз.
    pub fn useless(&self) -> bool {
        matches!(&*self.line.stage.lock(), Stage::Aired | Stage::Failed(_))
    }
    /// Скачивали наперёд, а здесь то, что наперёд не качают.
    pub fn aired(&self) -> bool {
        matches!(&*self.line.stage.lock(), Stage::Aired)
    }
    pub fn ready(&self) -> bool {
        matches!(&*self.line.stage.lock(), Stage::Ready(_))
    }
    pub fn coming(&self) -> Coming {
        match self.line.coming.load(Ordering::Acquire) {
            UNKNOWN => Coming::Unknown,
            AIR => Coming::Air,
            share => Coming::File(share.min(1000) as f32 * 0.001),
        }
    }
    /// Новые подписи, если они сменились с прошлого раза.
    pub fn words(&self) -> Option<Words> {
        let mut words = self.line.words.lock();
        core::mem::take(&mut words.1).then(|| words.0.clone())
    }
    /// Больше не нужно. Поток закончится сам, когда его отпустит сеть; ждать его проигрывателю некогда — ответ нужно сохранить.
    pub fn leave(self) -> thread::Thread<()> {
        self.line.quit.store(true, Ordering::Release);
        self.line.rest.ring();
        if let Some(socket) = self.line.socket.lock().take() {
            socket.close();
        }
        let left = core::mem::replace(&mut *self.line.stage.lock(), Stage::Taken);
        drop(left); // песня, которую так и не забрали, закрывается
        self.thread
    }
}
impl Line {
    fn left(&self) -> bool {
        self.quit.load(Ordering::Acquire)
    }
    fn set(&self, stage: Stage) {
        if !self.left() {
            *self.stage.lock() = stage;
            self.bell.ring();
        }
    }
    fn say(&self, change: impl FnOnce(&mut Words)) {
        let mut words = self.words.lock();
        let mut new = words.0.clone();
        change(&mut new);
        if new != words.0 {
            *words = (new, true);
            drop(words);
            self.bell.ring();
        }
    }
    fn told(&self, coming: u32) {
        if self.coming.swap(coming, Ordering::AcqRel) != coming {
            self.bell.ring();
        }
    }
    /// Спросить сервер. Вместо музыки по адресу может лежать список с её настоящим адресом: идём туда. `from` — с какого байта продолжить файл,
    /// который оборвался: сервер, который так умеет, ответит числом 206.
    fn call(&self, url: &str, from: u64) -> Result<Reply> {
        let mut url = Url::parse(url).ok_or(Error::NOT_FOUND)?;
        let range = format!("bytes={from}-");
        let ask = [("Accept", "audio/*, application/ogg;q=0.9, */*;q=0.5"), ("Icy-MetaData", "1"), ("Range", range.as_str())];
        let ask = &ask[..if from > 0 { 3 } else { 2 }];
        for _ in 0..3 {
            let hold = |socket: &Arc<Socket>| *self.socket.lock() = Some(socket.clone());
            let mut reply = http::get(&url, ask, PATIENCE, hold)?;
            match reply.status {
                200..=299 => {}
                401 | 403 => return Err(Error::DENIED),
                404 | 410 => return Err(Error::NOT_FOUND),
                _ => return Err(Error::IO),
            }
            let mime = reply.header("content-type").unwrap_or_default().to_ascii_lowercase();
            let pls = mime.contains("scpls");
            if !pls && !mime.contains("mpegurl") {
                return Ok(reply);
            }
            let data = reply.whole(65536, PATIENCE)?;
            let text = String::from_utf8_lossy(&data);
            if text.contains("#EXT-X-") {
                return Err(Error::NO_OPERATION); // HLS: эфир нарезан на файлы, и это не поток
            }
            let list = playlist::parse(&text, if pls { "list.pls" } else { "list.m3u" }, &[]);
            let next = list.iter().find(|entry| playlist::is_web(&entry.place)).ok_or(Error::NOT_FOUND)?;
            url = Url::parse(&next.place).ok_or(Error::NOT_FOUND)?;
        }
        Err(Error::NOT_FOUND)
    }
}

/// Что несём.
enum Load {
    /// Прямой эфир.
    Air,
    /// Файл, который играет на ходу: в память его целиком не взять.
    Long,
    /// Файл, который собираем у службы: сколько в нём байтов (0 — неизвестно), его имя и, если он небольшой, он сам.
    Whole(u64, String, Option<Vec<u8>>),
}
/// Песня, в которую несём байты. Сама она уходит проигрывателю, а связь со службой у них общая.
struct Feeder {
    service: Arc<Service>,
    number: u32,
    mime: String,
    load: Load,
    /// Песня ещё у нас: проигрыватель получит её, когда наберётся запас.
    song: Option<Song>,
    known: bool,
    /// Который по счёту рассказ модуля о песне мы уже слышали.
    heard: u32,
    begun: u64,
    fed: u64,
}
impl Feeder {
    fn new(song: Song, mime: String, load: Load) -> Feeder {
        let (service, number, begun) = (song.service.clone(), song.number, crate::clock_us());
        Feeder { service, number, mime, load, song: Some(song), known: false, heard: 0, begun, fed: 0 }
    }
    /// Поток звука: станция или — `air` ложно — длинный файл.
    fn stream(mime: String, air: bool) -> Result<Feeder> {
        Ok(Feeder::new(Song::live(&mime)?, mime, if air { Load::Air } else { Load::Long }))
    }
    /// Файл, который поместится в память целиком.
    fn file(name: String, size: Option<u64>, wish: &Wish) -> Result<Feeder> {
        let size = size.unwrap_or(0);
        let song = Song::bring(&name, size, wish.song, wish.cards)?;
        Ok(Feeder::new(song, String::new(), Load::Whole(size, name, (size <= KEEP).then(Vec::new))))
    }
    fn feed(&mut self, data: &[u8]) -> Result {
        for part in data.chunks(MUSIC_FEED_LIMIT as usize) {
            self.service.call(Call::new(MUSIC_FEED).args([self.number, 0, 0, 0]).send(part).timeout(LONG))?;
            self.fed += part.len() as u64;
        }
        if let Load::Whole(_, _, ours) = &mut self.load {
            *ours = ours.take().filter(|ours| (ours.len() + data.len()) as u64 <= KEEP);
            if let Some(ours) = ours {
                ours.extend_from_slice(data);
            }
        }
        Ok(())
    }
    /// Байты кончились. Файл собран — отдать песню; длинному сказать, что это конец.
    fn end(&mut self) -> Result<Option<Caught>> {
        let Load::Whole(_, name, ours) = &mut self.load else {
            self.service.call(Call::new(MUSIC_FEED).args([self.number, 0, 0, 0]).timeout(LONG))?;
            // Файл оказался короче запаса, которого мы ждали.
            let Some(mut song) = self.song.take() else { return Ok(None) };
            let about: music_about = self.service.read(Call::new(MUSIC_KNOW).args([self.number, 0, 0, 0]).timeout(LONG))?;
            song.about = About::from(&about);
            return Ok(Some(Caught::Stream(song)));
        };
        let (name, ours) = (core::mem::take(name), ours.take());
        let Some(mut song) = self.song.take() else { return Ok(None) };
        song.whole()?;
        Ok(Some(Caught::File(song, ours.map(|ours| (name, Arc::new(ours))))))
    }
    /// Готова ли песня. Модулю, чтобы понять, что это за звук, нужно несколько кадров, поэтому спрашиваем после каждого куска, но подолгу не ждём.
    fn ready(&mut self) -> Result<Option<Song>> {
        let Some(song) = &mut self.song else { return Ok(None) };
        if !self.known {
            let call = Call::new(MUSIC_KNOW).args([self.number, 0, 0, 0]).timeout(Duration::from_millis(30));
            match self.service.read::<music_about>(call) {
                Ok(about) => (song.about, self.known) = (About { live: matches!(self.load, Load::Air), ..About::from(&about) }, true),
                Err(Error::TIMEOUT) => return Ok(None),
                Err(why) => return Err(why),
            }
        }
        // Килобит в секунду — это восьмая часть байта в миллисекунду.
        let enough = self.fed * 8 >= FIRST * u64::from(song.about.bitrate.max(32)) || crate::clock_us() > self.begun + SOON;
        Ok(if enough { self.song.take() } else { None })
    }
    /// Подписи, которые приехали вместе со звуком: название, исполнитель, обложка. `None` — с прошлого раза ничего не сменилось.
    fn signs(&mut self) -> Option<(String, String, Option<Arc<Vec<u8>>>)> {
        if !self.known {
            return None;
        }
        let mut about = music_about::default();
        let ask = Call::new(MUSIC_KNOW).args([self.number, 0, 0, 0]).receive(bytes_of_mut(core::slice::from_mut(&mut about)));
        let told = self.service.call(ask).ok()?.ret[0];
        if core::mem::replace(&mut self.heard, told) == told {
            return None;
        }
        let About { title, artist, picture: size, .. } = About::from(&about);
        let cover = if size > 0 { picture(&self.service, self.number, size).ok().filter(|data| !data.is_empty()).map(Arc::new) } else { None };
        Some(if artist.is_empty() { (parted(&title).1, parted(&title).0, cover) } else { (title, artist, cover) })
    }
}

fn run(line: &Line, wish: &Wish) {
    let mut feeder = None;
    let mut tries = 0;
    loop {
        let before = feeder.as_ref().map_or(0, |feeder: &Feeder| feeder.fed);
        let Err(why) = listen(line, wish, &mut feeder) else { return };
        if line.left() {
            return;
        }
        let after = feeder.as_ref().map_or(0, |feeder| feeder.fed);
        tries = if after > before { 1 } else { tries + 1 };
        // Сеть и занятый сервер ещё могут передумать; чужой формат, отказ и «такого нет» — нет.
        let hope = matches!(why, Error::IO | Error::TIMEOUT | Error::STOPPED);
        if !hope || tries >= if after > 0 { AGAIN } else { TRIES } {
            return line.set(Stage::Failed(why));
        }
        crate::info!("music from the network: {why}, trying again");
        let heard = line.rest.count();
        if !line.left() {
            line.rest.wait(heard, Duration::from_secs(1 << (tries - 1).min(3)));
        }
        if line.left() {
            return;
        }
    }
}
/// Что прислал сервер.
enum Kind {
    Air,
    /// Файл песни, который ОС знает.
    File(formats::About),
    /// Файл, которого по началу и имени не узнать, но вид назвал сервер.
    Long,
}
/// Файл это или эфир. Строки `icy-…` пишут только станции: у иных из них есть и «размер», выдуманный. Нет их, а размер назван — это файл. Размера нет —
/// файл это только тогда, когда эфира в таком формате не бывает.
fn kind(reply: &Reply, name: &str, head: &[u8], silent: bool) -> Result<Kind> {
    let known = Formats::open().and_then(|formats| formats.of_data(name, head)).ok().filter(|about| about.kind == FORMATS_SOUND);
    let sized = reply.length().is_some();
    match known {
        Some(about) if sized || !STREAMS.contains(&about.id.as_str()) => Ok(Kind::File(about)),
        _ if !sized => Ok(Kind::Air),
        _ if silent => Err(Error::BAD_VALUE),
        _ => Ok(Kind::Long),
    }
}
/// Нести файл, пока он не кончится. `head` — его начало: оно уже прочитано.
fn carry(line: &Line, feeder: &mut Feeder, reply: &mut Reply, head: &[u8]) -> Result {
    let mut piece = vec![0; 16384];
    let mut data = head;
    loop {
        feeder.feed(data)?;
        match &feeder.load {
            Load::Whole(size, ..) => line.told((feeder.fed * 1000).checked_div(*size).unwrap_or(0).min(1000) as u32),
            _ => {
                let ready = feeder.ready()?;
                if let Some((title, artist, cover)) = feeder.signs() {
                    line.say(|words| (words.title, words.artist, words.cover) = (title, artist, cover));
                }
                if let Some(song) = ready {
                    line.set(Stage::Ready(Caught::Stream(song)));
                }
            }
        }
        let got = reply.read(&mut piece, PATIENCE)?;
        if line.left() {
            return Err(Error::STOPPED);
        }
        if got == 0 {
            break;
        }
        data = &piece[..got];
    }
    if let Some(caught) = feeder.end()? {
        line.set(Stage::Ready(caught));
    }
    Ok(())
}
/// Качать файл или слушать станцию, пока соединение не оборвётся. Без ошибки кончается только файл.
fn listen(line: &Line, wish: &Wish, feeder: &mut Option<Feeder>) -> Result {
    // Файл оборвался посередине: просим остаток.
    let from = feeder.as_ref().filter(|feeder| !matches!(feeder.load, Load::Air)).map_or(0, |feeder| feeder.fed);
    let mut reply = line.call(&wish.url, from)?;
    if let Some(feeder) = feeder.as_mut().filter(|_| from > 0) {
        if reply.status != 206 {
            skip(&mut reply, from)?;
        }
        return carry(line, feeder, &mut reply, &[]);
    }
    let station = reply.raw("icy-name").map(words).unwrap_or_default();
    line.say(|words| words.station = station);
    let mime = reply.header("content-type").unwrap_or_default();
    let mime = mime.split(';').next().unwrap_or("").trim();
    let silent = mime.is_empty() || mime.eq_ignore_ascii_case("application/octet-stream");
    let mime = String::from(mime);
    // Файл мог оборваться и до первого байта: тогда всё сначала.
    *feeder = feeder.take().filter(|feeder| matches!(feeder.load, Load::Air));
    if feeder.as_ref().is_some_and(|old| !silent && old.mime != mime) {
        return Err(Error::BAD_VALUE); // станция сменила формат посреди песни: начинать нужно заново
    }
    // Начало звука, пока неизвестно, какому модулю его нести.
    let mut start = Vec::new();
    if feeder.is_none() && !reply.on_air() {
        start = vec![0; FORMATS_HEAD as usize];
        let mut done = 0;
        while done < start.len() {
            match reply.read(&mut start[done..], PATIENCE)? {
                0 => break,
                got => done += got,
            }
        }
        start.truncate(done);
        // Сервер мог послать нас туда, где имени уже нет: тогда верим имени из ссылки.
        let mut called = reply.file_name();
        if extension(&called).is_empty() {
            called = playlist::decoded(name(wish.url.split(['?', '#']).next().unwrap_or("")));
        }
        let stream = match kind(&reply, &called, &start, silent)? {
            Kind::Air => None,
            Kind::Long => Some(mime.clone()),
            Kind::File(about) if wish.ahead && reply.length().is_some_and(|size| size > AHEAD) => Some(about.mime),
            // Файл, который не поместился, играем на ходу, если его формат это позволяет.
            Kind::File(about) => match Feeder::file(called, reply.length(), wish) {
                Ok(new) => {
                    line.told(0);
                    reply.airs(false);
                    return carry(line, feeder.insert(new), &mut reply, &start);
                }
                Err(Error::NO_MEMORY | Error::TOO_BIG) if STREAMS.contains(&about.id.as_str()) => Some(about.mime),
                Err(why) => return Err(why),
            },
        };
        if let Some(mime) = stream {
            if wish.ahead {
                line.set(Stage::Aired);
                return Ok(());
            }
            line.told(0);
            reply.airs(false);
            return carry(line, feeder.insert(Feeder::stream(mime, false)?), &mut reply, &start);
        }
    }
    if wish.ahead {
        line.set(Stage::Aired);
        return Ok(());
    }
    line.told(AIR);
    reply.airs(true);
    let step: usize = reply.header("icy-metaint").and_then(|step| step.parse().ok()).unwrap_or(0);
    let mut piece = vec![0; 8192];
    let mut left = step;
    // Начало могли уже прочитать, когда узнавали, не файл ли это. Подписей в нём нет: станция с подписями назвалась бы сама.
    let mut ready = core::mem::take(&mut start);
    loop {
        let most = if step > 0 { left.min(piece.len()) } else { piece.len() };
        let got = if ready.is_empty() { reply.read(&mut piece[..most], PATIENCE)? } else { 0 };
        if got == 0 && ready.is_empty() || line.left() {
            return Err(Error::IO);
        }
        let mut data = if got > 0 { &piece[..got] } else { ready.as_slice() };
        if feeder.is_none() && silent {
            start.extend_from_slice(data);
            data = &start;
        }
        if feeder.is_some() || !silent || start.len() >= SAMPLE {
            let feeder = match feeder {
                Some(feeder) => feeder,
                None => feeder.insert(Feeder::stream(if silent { guess(&start).into() } else { mime.clone() }, true)?),
            };
            feeder.feed(data)?;
            let ready = feeder.ready()?;
            if step == 0
                && let Some((title, artist, cover)) = feeder.signs()
            {
                line.say(|words| (words.title, words.artist, words.cover) = (title, artist, cover));
            }
            if let Some(song) = ready {
                line.set(Stage::Ready(Caught::Stream(song)));
            }
        }
        ready.clear();
        left -= if step > 0 { got } else { 0 };
        if step > 0 && left == 0 {
            left = step;
            if let Some((title, art)) = note(&mut reply)? {
                line.say(|words| ((words.artist, words.title), words.art) = (parted(&title), art));
            }
        }
    }
}
/// Пропустить начало, которое у нас уже есть: сервер прислал файл сначала.
fn skip(reply: &mut Reply, mut size: u64) -> Result {
    let mut piece = vec![0; 16384];
    while size > 0 {
        let most = size.min(piece.len() as u64) as usize;
        match reply.read(&mut piece[..most], PATIENCE)? {
            0 => return Err(Error::BAD_VALUE), // теперь файл короче: это уже другой файл
            got => size -= got as u64,
        }
    }
    Ok(())
}
/// Столько байтов хватает, чтобы узнать формат: это несколько кадров.
const SAMPLE: usize = 4096;
/// Сервер не сказал, что передаёт. Это либо AAC — тогда в начале каждого кадра сказано, где начнётся следующий, и там тоже стоит начало
/// кадра, — либо MP3. OGG виден сразу: с этого слова начинается каждая его страница.
fn guess(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(b"OggS") {
        return "audio/ogg";
    }
    let next = |at: usize| match bytes.get(at..at + 6) {
        Some(&[0xFF, second, _, a, b, c]) if second & 0xF6 == 0xF0 => Some(at + (usize::from(a & 3) << 11 | usize::from(b) << 3 | usize::from(c >> 5))),
        _ => None,
    };
    let frames = |at: usize| next(at).filter(|two| *two > at + 7).and_then(next).filter(|three| *three < bytes.len()).and_then(next).is_some();
    if (0..bytes.len()).any(frames) { "audio/aac" } else { "audio/mpeg" }
}
/// «Исполнитель - Название» — на две части. Черты нет — всё это название.
fn parted(song: &str) -> (String, String) {
    song.split_once(" - ").map_or_else(|| (String::new(), song.trim().into()), |(artist, title)| (artist.trim().into(), title.trim().into()))
}
/// Кусок текста между кусками звука: что играет и адрес обложки. Первый байт — длина, в шестнадцатых долях; ноль — с прошлого раза ничего
/// не сменилось.
fn note(reply: &mut Reply) -> Result<Option<(String, String)>> {
    let mut size = [0];
    fill(reply, &mut size)?;
    let mut text = vec![0; usize::from(size[0]) * 16];
    fill(reply, &mut text)?;
    Ok(title(&text).map(|title| (title, art(&text))))
}
fn fill(reply: &mut Reply, to: &mut [u8]) -> Result {
    let mut done = 0;
    while done < to.len() {
        match reply.read(&mut to[done..], PATIENCE)? {
            0 => return Err(Error::IO),
            got => done += got,
        }
    }
    Ok(())
}
/// То, что стоит в кавычках после `mark`. Внутри названия бывает и апостроф, поэтому конец — это апостроф с точкой с запятой.
fn quote<'a>(text: &'a [u8], mark: &[u8]) -> Option<&'a [u8]> {
    let from = text.windows(mark.len()).position(|part| part == mark)? + mark.len();
    let rest = &text[from..];
    let end = rest.windows(2).position(|part| part == b"';").or_else(|| rest.iter().rposition(|byte| *byte == b'\''))?;
    Some(&rest[..end])
}
fn title(text: &[u8]) -> Option<String> {
    let title = words(quote(text, b"StreamTitle='")?);
    Some(if title.chars().any(char::is_alphanumeric) { title } else { String::new() })
}
/// Адрес обложки. Многие станции пишут сюда адрес своего сайта, поэтому верим только имени картинки.
fn art(text: &[u8]) -> String {
    let url = words(quote(text, b"StreamUrl='").unwrap_or_default());
    let path = url.split(['?', '#']).next().unwrap_or("").to_ascii_lowercase();
    let picture = [".jpg", ".jpeg", ".png", ".webp"].iter().any(|tail| path.ends_with(tail));
    if picture && playlist::is_web(&url) { url } else { String::new() }
}
/// Текст станции. Теперь почти все пишут в UTF-8, но русские станции с давних времён встречаются и в CP1251: там буквы от «А» до «я»
/// стоят подряд с 0xC0.
fn words(bytes: &[u8]) -> String {
    if let Ok(text) = core::str::from_utf8(bytes) {
        return text.trim_matches(|sign: char| sign.is_whitespace() || sign == '\0').into();
    }
    let letters: Vec<char> = bytes
        .iter()
        .map(|&byte| match byte {
            0..=0x7F => byte as char,
            0xA8 => 'Ё',
            0xB8 => 'ё',
            0xAB => '«',
            0xBB => '»',
            0x96 | 0x97 => '–',
            0xC0.. => char::from_u32(0x410 + u32::from(byte) - 0xC0).unwrap_or(' '),
            _ => ' ',
        })
        .collect();
    letters.into_iter().collect::<String>().trim().into()
}
