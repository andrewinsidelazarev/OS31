//! Музыка и звуки из файлов (`abi/music.h`): MP3, FLAC, OGG, WAV и всё, для чего на дисках есть модуль формата.
//!
//! [`Player`] — готовый проигрыватель: ему говорят, что играть, а читает, играет и считает время он сам, в своём потоке. Поэтому окно
//! программы не замирает, пока диск ищет файл. [`Song`] — одна песня: отсчёты берёт программа. [`about`] — только подписи.
//!
//! Музыку микросхем проигрыватель сыграет и на звуковой карте Evo, если ему это разрешить: [`Player::cards`].
//!
//! Интернет-радио — такая же песня, только `From::Net`: адрес станции. Для него нужны ещё `needs music 1.1`, `wants net 1.1`, `wants tls 1.0` и
//! `right net`. Длины и перемотки у эфира нет, а пауза его закрывает: пока человек молчит, станция ушла вперёд, и дальше играет уже она.
//!
//! В описании модуля нужно `needs music 1.0`, для проигрывателя ещё `needs audio 1.1` (с 1.3 работает нормализатор), для карт `wants evo.sound 1.1`, для файлов —
//! `right files`; играть из памяти можно без прав: так звуки открывает браузер.
//!
//! ```ignore
//! let player = Player::new("Радуга")?;
//! player.open(Order { id: 1, from: From::File("/evo/rainbow.mp3".into()), ..Default::default() });
//! player.next(Some(Order { id: 2, … }));      // за ней без паузы пойдёт эта
//! let now = player.state();                   // что звучит и на каком месте
//! ```
use crate::{Call, Error, Result, Service, abi::*, bytes_of_mut, exchange::word};
use alloc::{string::String, sync::Arc, vec, vec::Vec};
use core::time::Duration;

pub mod artwork;
mod player;
mod radio;
mod sink;
pub use player::{Order, Phase, Player, State};
pub use radio::Coming;

/// Что известно о песне. Чего в файле не сказано — ноль или пусто.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct About {
    /// Кадров в секунду; у записей для карты Evo — единиц времени в секунде, а `step` — сколько их в обычном шаге песни.
    pub rate: u32,
    pub step: u32,
    /// Вид отсчётов, как в `AUDIO_OPEN`; 0 — это записи для карты.
    pub sample: u32,
    /// Сколько идёт, мс; 0 — неизвестно.
    pub length: u32,
    /// Килобитов в секунду.
    pub bitrate: u32,
    /// Байтов в обложке.
    pub picture: u32,
    /// Какая карта Evo её сыграла бы: `EVO_CARD_...`; 0 — никакая.
    pub cards: u32,
    pub can_seek: bool,
    /// Громкость этой песни подбирает сам модуль формата. Остальные ровняет служба `audio`, а включает и то и другое [`Player::even`].
    pub can_level: bool,
    /// Прямой эфир: длины нет и не будет. В `album` — имя станции.
    pub live: bool,
    /// Сколько песен в файле и которая эта, с нуля.
    pub songs: u32,
    pub song: u32,
    pub instruments: u32,
    /// Каналов у записи и голосов у музыки микросхем: одно из двух — ноль.
    pub channels: u32,
    pub voices: u32,
    pub bits: u32,
    /// Короткое имя формата, имя для человека, для чего написана.
    pub format: String,
    pub name: String,
    pub chip: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub year: String,
    /// Адрес картинки к этой песне, если его назвала станция радио.
    pub art: String,
}
impl About {
    /// Это файл для General Sound: карта держит его у себя, и второй раз его не присылают.
    fn module(&self) -> bool {
        self.sample == 0 && self.cards == EVO_CARD_GS
    }
}
impl core::convert::From<&music_about> for About {
    fn from(about: &music_about) -> About {
        About {
            rate: about.rate,
            step: about.step,
            sample: about.sample.into(),
            length: about.length,
            bitrate: about.bitrate,
            picture: about.picture,
            cards: about.cards,
            can_seek: u32::from(about.flags) & MUSIC_CAN_SEEK != 0,
            can_level: u32::from(about.flags) & MUSIC_CAN_LEVEL != 0,
            live: false,
            songs: about.songs.into(),
            song: about.song.into(),
            instruments: about.instruments.into(),
            channels: about.channels.into(),
            voices: about.voices.into(),
            bits: about.bits.into(),
            format: word(&about.format).into(),
            name: word(&about.name).into(),
            chip: word(&about.chip).into(),
            title: word(&about.title).into(),
            artist: word(&about.artist).into(),
            album: word(&about.album).into(),
            year: word(&about.year).into(),
            art: String::new(),
        }
    }
}

/// Откуда песня: с диска, из памяти или из интернета. По ссылке бывает и файл, и прямой эфир; играть их умеет только [`Player`].
#[derive(Clone)]
pub enum From {
    File(String),
    /// Имя файла и он сам. По имени узнаю́т старые форматы, у которых в начале файла нет приметы.
    Memory(String, Arc<Vec<u8>>),
    Net(String),
}

/// Записи для микросхем просим, только если играть их есть на чём.
fn mode(cards: u32) -> u32 {
    if cards == 0 { MUSIC_PCM } else { MUSIC_CHIPS }
}
/// Диск мог заснуть, а в большом файле подпись ищут долго.
const LONG: Duration = Duration::from_secs(120);

/// Открытая песня.
pub struct Song {
    service: Arc<Service>,
    number: u32,
    pub about: About,
}
impl Song {
    /// `song` — которая песня файла, с нуля; `None` — главная. `BAD_VALUE` — это не музыка, `ABSENT` — модулей форматов нет ни на одном диске.
    pub fn open(from: &From, song: Option<u32>) -> Result<Song> {
        Song::open_for(from, song, 0)
    }
    /// То же, но если песню может сыграть одна из карт Evo `cards` (`EVO_CARD_...`), придут не отсчёты, а записи для неё: `about.sample` — ноль.
    pub fn open_for(from: &From, song: Option<u32>, cards: u32) -> Result<Song> {
        let path = match from {
            From::File(path) => path,
            From::Memory(name, data) => {
                let mut bringing = Song::bring(name, data.len() as u64, song, cards)?;
                data.chunks(MUSIC_FEED_LIMIT as usize).try_for_each(|part| bringing.feed(part))?;
                bringing.whole()?;
                return Ok(bringing);
            }
            From::Net(_) => return Err(Error::NO_OPERATION),
        };
        let service = Arc::new(Service::open("music")?);
        let about: music_about =
            service.read(Call::new(MUSIC_OPEN).args([mode(cards), 0, cards, song.unwrap_or(MUSIC_MAIN)]).send(path.as_bytes()).timeout(LONG))?;
        Ok(Song { service, number: about.number, about: About::from(&about) })
    }
    /// Место под файл, который мы принесём сами ([`feed`](Self::feed), потом [`whole`](Self::whole)): он будет лежать только у службы. `size` — сколько в
    /// нём байтов, 0 — неизвестно. `NO_MEMORY`, `TOO_BIG` — столько не поместится.
    fn bring(name: &str, size: u64, song: Option<u32>, cards: u32) -> Result<Song> {
        let size = u32::try_from(size).map_err(|_| Error::TOO_BIG)?;
        let service = Arc::new(Service::open("music")?);
        let call = Call::new(MUSIC_BRING).args([mode(cards), size, cards, song.unwrap_or(MUSIC_MAIN)]).send(name.as_bytes());
        let number = service.call(call)?.ret[0];
        Ok(Song { service, number, about: About::default() })
    }
    /// Следующий кусок — файла или эфира, не больше `MUSIC_FEED_LIMIT`. Пустой — это всё.
    fn feed(&self, part: &[u8]) -> Result {
        self.service.call(Call::new(MUSIC_FEED).args([self.number, 0, 0, 0]).send(part).timeout(LONG)).map(|_| ())
    }
    /// Файл принесён весь: дождаться, пока модуль его разберёт.
    fn whole(&mut self) -> Result {
        self.feed(&[])?;
        let about: music_about = self.service.read(Call::new(MUSIC_KNOW).args([self.number, 0, 0, 0]).timeout(LONG))?;
        self.about = About::from(&about);
        Ok(())
    }
    /// Прямой эфир с таким видом данных. Подробностей ещё нет: их узнают из первых байтов.
    fn live(mime: &str) -> Result<Song> {
        let service = Arc::new(Service::open("music")?);
        let number = service.call(Call::new(MUSIC_LIVE).args([MUSIC_PCM, 0, 0, 0]).send(mime.as_bytes()).timeout(LONG))?.ret[0];
        Ok(Song { service, number, about: About { live: true, ..About::default() } })
    }
    /// Отсчёты эфира, если они появятся за это время. `None` — пока нечего отдать.
    fn read_soon(&self, to: &mut [u8], time: Duration) -> Result<Option<usize>> {
        match self.service.call(Call::new(MUSIC_READ).args([self.number, 0, 0, 0]).receive(to).timeout(time)) {
            Ok(answer) => Ok(Some(answer.ret[0] as usize)),
            Err(Error::TIMEOUT) => Ok(None),
            Err(why) => Err(why),
        }
    }
    /// Следующие отсчёты. Ноль — песня кончилась.
    pub fn read(&self, to: &mut [u8]) -> Result<usize> {
        let answer = self.service.call(Call::new(MUSIC_READ).args([self.number, 0, 0, 0]).receive(to).timeout(LONG))?;
        Ok(answer.ret[0] as usize)
    }
    /// Перейти на эту миллисекунду. Ответ — куда попали.
    pub fn seek(&self, ms: u32) -> Result<u32> {
        self.service.call(Call::new(MUSIC_SEEK).args([self.number, ms, 0, 0]).timeout(LONG)).map(|answer| answer.ret[0])
    }
    /// Перейти на эту миллисекунду и дальше ровнять громкость песни (`true`: так она и открывается) или играть как есть. Можно, если стоит
    /// [`About::can_level`]. Ответ — куда попали.
    pub fn even(&self, on: bool, ms: u32) -> Result<u32> {
        self.service.call(Call::new(MUSIC_EVEN).args([self.number, ms, on.into(), 0]).timeout(LONG)).map(|answer| answer.ret[0])
    }
    /// Другая песня того же файла.
    pub fn turn(&mut self, song: u32) -> Result {
        let about: music_about = self.service.read(Call::new(MUSIC_SONG).args([self.number, song, 0, 0]).timeout(LONG))?;
        self.about = About::from(&about);
        Ok(())
    }
    /// Громкость голосов по времени: что накопилось с прошлого раза.
    pub fn levels(&self) -> Result<Vec<music_levels>> {
        const PART: usize = 64;
        let mut list = Vec::new();
        loop {
            let from = list.len();
            list.resize(from + PART, music_levels::default());
            let answer = self.service.call(Call::new(MUSIC_LEVELS).args([self.number, 0, 0, 0]).receive(bytes_of_mut(&mut list[from..])))?;
            let got = PART.min(answer.ret[0] as usize);
            list.truncate(from + got);
            if got < PART {
                return Ok(list);
            }
        }
    }
    /// Обложка: файл картинки, как он лежит в песне. Точки из него даёт `Picture::from_data`.
    pub fn picture(&self) -> Result<Vec<u8>> {
        picture(&self.service, self.number, self.about.picture)
    }
}
fn picture(service: &Service, song: u32, size: u32) -> Result<Vec<u8>> {
    let mut data = vec![0; size as usize];
    let mut done = 0;
    while done < data.len() {
        let got = service.call(Call::new(MUSIC_PICTURE).args([song, done as u32, 0, 0]).receive(&mut data[done..]))?.ret[0] as usize;
        if got == 0 {
            break;
        }
        done += got;
    }
    data.truncate(done);
    Ok(data)
}
impl Drop for Song {
    fn drop(&mut self) {
        let _ = self.service.call(Call::new(MUSIC_CLOSE).args([self.number, 0, 0, 0]));
    }
}
/// Столько миллисекунд модуль ничего не читает — значит, считает. Меньше бывает и между двумя кусками файла.
const THINKS: u32 = 700;
/// Какую долю файла, который мы сейчас открываем, служба уже прочитала: от 0 до 1. Спрашивают из другого потока: [`Song::open`] ещё не
/// вернулся. Второе — файл прочитан, и теперь модуль считает звук: музыку двух SID он считает секундами. Не открываем — `None`.
pub fn share(path: &str) -> Option<(f32, bool)> {
    let answer = Service::open("music").ok()?.call(Call::new(MUSIC_SHARE).send(path.as_bytes()).timeout(Duration::from_millis(50))).ok()?;
    Some((answer.ret[0].min(1000) as f32 * 0.001, answer.ret[1] > THINKS))
}
/// Узнать о песне, не играя её. Нужно право `files`.
pub fn about(path: &str) -> Result<About> {
    let service = Service::open("music")?;
    service
        .read::<music_about>(Call::new(MUSIC_OPEN).args([MUSIC_ABOUT, 0, 0, MUSIC_MAIN]).send(path.as_bytes()).timeout(LONG))
        .map(|about| About::from(&about))
}
