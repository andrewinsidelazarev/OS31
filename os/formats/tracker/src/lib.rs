//! Модуль формата «Трекеры» (`abi/codec.h`): MOD, S3M, XM и IT. Программа без единого права: байты файла ей выдаёт служба formats,
//! отсчёты она отдаёт ей же. Связь со службой — в `os::codec`, подписи — в `common/tags.rs`.
//!
//! ТРЕКЕРНАЯ МУЗЫКА — не запись, а ноты вместе с инструментами: файл хранит звук каждого инструмента и таблицы «когда какую ноту им
//! сыграть». Поэтому песня на пять минут занимает сотни килобайт, а играем её мы сами:
//!   `protracker`, `scream`, `fast`, `impulse` — разборщики четырёх форматов: каждый приводит файл к общему виду, `song`;
//!   `scan` — обходит песню заранее: сколько она длится и сколько песен в файле;
//!   `player` со своими `events`, `effects`, `flow`, `voices`, `wave` — решает, какая нота как звучит;
//!   `mixer` и `filter` — делают из записей инструментов звук, `level` — подводит громкость.
//!
//! GENERAL SOUND. Эта звуковая карта Evo играет MOD сама, ей нужен только файл (`card`). Песню мы при этом тоже проходим, но молча: так
//! известно, сколько она идёт, когда кончится и что сейчас на каждой дорожке.
//!
//! ОТКУДА ЭТО. Четыре программы, для которых писали такую музыку, понимали одни и те же эффекты по-разному и с ошибками, и песни на эти
//! ошибки рассчитаны. Собраны их повадки в библиотеке libxmp; этот модуль — её часть libxmp-lite 4.7, переписанная на Rust.
//! Лицензия libxmp (MIT) — в файле LICENSE рядом.
#![no_std]

#[path = "../../common/letters.rs"]
mod letters;
#[path = "../../common/tags.rs"]
mod tags;

mod effects;
mod events;
mod fast;
mod filter;
mod flow;
mod height;
mod impulse;
mod level;
mod load;
mod mixer;
mod player;
mod protracker;
mod scan;
mod scream;
mod song;
mod voices;
mod wave;

use load::Keep;
use os::{
    Error, Result,
    abi::*,
    alloc::vec::Vec,
    codec::{Job, Out, Song, Source, Tune},
};
use player::Player;

os::program!(main);

fn main() -> Result {
    os::codec::sounds(open)
}

/// Короче этого — не песня, а звук для игры или обрывок (кроме самой первой), мс.
const SHORT: f64 = 5000.0;

/// Песню играет General Sound, а мы — её суфлёр.
struct Card {
    /// Размер файла и сколько уже отдано.
    size: u64,
    given: u64,
    /// Пора сказать карте, откуда играть.
    begin: bool,
    /// До какого места песни рассказано, мкс.
    told: u64,
}
struct Tracker {
    player: Player,
    song: Song,
    card: Option<Card>,
    /// Песни файла: номера частей, которые нашёл обход.
    songs: Vec<usize>,
    sound: Vec<f32>,
}

fn open(job: &Job, source: &mut Source) -> Result<Tracker> {
    let fits = general_sound(source);
    let mut module = match read(source, if job.only_about() { Keep::Nothing } else { Keep::All }) {
        // Огромная песня: оставляем от отсчётов по восемь битов из шестнадцати. Шума чуть больше, зато играет.
        Err(error) if error == Error::NO_MEMORY => read(source, Keep::Eight)?,
        other => other?,
    };
    source.health()?;
    module.check()?;
    let card = (fits && job.cards() & EVO_CARD_GS != 0).then(|| Card { size: source.size(), given: 0, begin: true, told: 0 });
    let mut player = Player::new(module, job.rate().min(48000))?;
    player.silent = card.is_some();
    let songs = (0..player.parts.len()).filter(|&part| part == 0 || player.parts[part].length >= SHORT).collect();
    let song = Song { cards: if fits { EVO_CARD_GS } else { 0 }, ..Song::default() };
    let mut tracker = Tracker { player, song, card, songs, sound: Vec::new() };
    tracker.start(job.number().unwrap_or(0))?;
    Ok(tracker)
}
/// Кто написал файл, видно по его началу. У MOD приметы ненадёжные, поэтому он последний.
fn read(source: &mut Source, keep: Keep) -> Result<song::Module> {
    source.seek(0);
    let head = source.look();
    let kind = if head.starts_with(b"IMPM") {
        impulse::open
    } else if head.starts_with(b"Extended Module: ") {
        fast::open
    } else if head.get(44..48) == Some(b"SCRM") {
        scream::open
    } else {
        protracker::open
    };
    kind(source, keep)
}

/// Сыграет ли эту песню General Sound. Её программа понимает только MOD на четыре дорожки с одной из этих меток.
fn general_sound(source: &mut Source) -> bool {
    matches!(source.look().get(1080..1084), Some(b"M.K." | b"M!K!" | b"FLT4" | b"4CHN")) && source.size() < 1 << 24
}

impl Tracker {
    fn start(&mut self, number: u32) -> Result {
        let &part = self.songs.get(number as usize).ok_or(Error::NOT_FOUND)?;
        self.player.part = part;
        self.player.loops = 0;
        let part = self.player.parts[part];
        if !self.player.go(part.entry) {
            return Err(Error::BAD_VALUE);
        }
        let module = &self.player.m;
        self.song = Song {
            rate: self.player.rate,
            sample: AUDIO_F32,
            length: part.length as u32,
            songs: self.songs.len() as u16,
            song: number as u16,
            instruments: module.instruments.len() as u16,
            channels: 2,
            voices: module.tracks.len() as u8,
            chip: module.format.into(),
            title: module.title.clone(),
            cards: self.song.cards,
            ..Song::default()
        };
        if self.card.is_some() {
            // Время в записях — микросекунды; обычный шаг — тик при темпе 125.
            (self.song.rate, self.song.step, self.song.sample, self.song.channels) = (1_000_000, 20_000, 0, 0);
        }
        self.card_begins();
        Ok(())
    }
    /// Песня пойдёт с места, где стоит проигрыватель.
    fn card_begins(&mut self) {
        if let Some(card) = &mut self.card {
            (card.begin, card.told) = (true, (self.player.time * 1000.0) as u64);
        }
    }
}
impl Card {
    /// Следующий кусок файла.
    fn feed(&mut self, source: &mut Source, out: &mut Out) -> Result {
        if self.given == 0 {
            out.module(self.size as u32);
        }
        let mut part = [0; 1536];
        let size = part.len().min((self.size - self.given) as usize);
        source.seek(self.given);
        source.exact(&mut part[..size])?;
        out.module_data(&part[..size]);
        self.given += size as u64;
        Ok(())
    }
}
impl Tune for Tracker {
    fn song(&self) -> Song {
        self.song.clone()
    }
    /// Один тик песни, обычно пятидесятая доля секунды.
    fn more(&mut self, source: &mut Source, out: &mut Out) -> Result<bool> {
        let player = &mut self.player;
        if let Some(card) = &mut self.card {
            if card.given < card.size {
                return card.feed(source, out).map(|()| true);
            }
            if core::mem::take(&mut card.begin) {
                out.module_play(player.order as u8, player.speed as u8, player.tempo as u8);
            }
        }
        if !player.play() || player.loops > 0 {
            return Ok(false);
        }
        // Столбик дорожки — самый громкий из её голосов.
        let mut levels = [0u8; song::TRACKS];
        for voice in player.voices.iter().filter(|voice| voice.channel.is_some()) {
            let level = &mut levels[voice.root % song::TRACKS];
            *level = voice.level.max(*level);
        }
        out.levels(&levels[..player.m.tracks.len()]);
        if let Some(card) = &mut self.card {
            let now = (player.time * 1000.0) as u64;
            out.wait(now.saturating_sub(card.told) as u32);
            card.told = now;
            return Ok(true);
        }
        self.sound.resize(player.sum.len(), 0.0);
        level::set(&player.sum, &mut self.sound);
        out.float(&self.sound);
        Ok(true)
    }
    /// Начало каждого узора известно из обхода: встаём на ближайшее и дальше проходим песню молча.
    fn seek(&mut self, _source: &mut Source, ms: u32) -> Result<u32> {
        let (player, ms) = (&mut self.player, f64::from(ms));
        let mut order = player.parts[player.part].entry;
        for (i, place) in player.places.iter().enumerate() {
            if place.part == Some(player.part) && place.time <= ms && place.time > player.places[order].time {
                order = i;
            }
        }
        player.loops = 0;
        if !player.go(order) {
            return Err(Error::BAD_VALUE);
        }
        if self.card.is_some() {
            let here = player.time as u32;
            self.card_begins(); // карта умеет переходить только на начало узора
            return Ok(here);
        }
        player.silent = true;
        while player.time < ms && player.loops == 0 && player.play() {}
        player.silent = false;
        Ok(player.time as u32)
    }
    fn turn(&mut self, _source: &mut Source, number: u32) -> Result {
        self.start(number)
    }
    fn again(&mut self) {
        if let Some(card) = &mut self.card {
            card.given = 0;
        }
    }
}
