//! Модуль форматов AAC и M4A (`abi/codec.h`): программа без единого права. Байты файла ей выдаёт служба formats, отсчёты она отдаёт ей же. Вся связь
//! со службой — в `os::codec`. Здесь — песня целиком: сколько идёт, как её перемотать, что в ней лишнее.
//!
//! Из чего она сложена: `adts.rs` — кадры потоком (файлы `.aac` и радио), `boxes.rs` и `pieces.rs` — кадры в файле M4A, `frame.rs` — что внутри кадра,
//! `lines.rs` — частоты и звук из них, `upper.rs` — верхние частоты HE-AAC, `stereo.rs` — стерео из одного канала в HE-AAC v2.
//! В файлах M4A бывает и другой звук — ALAC, без потерь: его разбирает `alac.rs`, а песню из него собирает `lossless.rs`.
#![no_std]

mod adts;
mod alac;
mod bits;
mod boxes;
mod filters;
mod frame;
#[path = "../../common/letters.rs"]
mod letters;
mod lines;
mod lossless;
#[path = "../../common/mix.rs"]
mod mix;
mod pieces;
mod plan;
mod stereo;
mod tables;
#[path = "../../common/tags.rs"]
mod tags;
mod upper;
#[path = "../../common/waves.rs"]
mod waves;

use adts::Header;
use bits::Bits;
use boxes::Boxes;
use frame::Decoder;
use lines::BLOCK;
use lossless::Lossless;
use os::{
    Error, Result,
    abi::*,
    alloc::{boxed::Box, vec::Vec},
    codec::{Job, Out, Song, Source, Tune},
};
use tables::RATES;

os::program!(main);

fn main() -> Result {
    os::codec::sounds(open)
}

/// Как лежат кадры.
enum Files {
    /// Подряд, у каждого свой заголовок: от `start` до `end`.
    Stream { first: Header, start: u64, end: u64 },
    /// В ящиках, с таблицами размеров.
    Boxes(Box<Boxes>),
}
impl Files {
    fn next(&mut self, source: &mut Source, frame: &mut Vec<u8>) -> Result<bool> {
        match self {
            Files::Stream { first, end, .. } => {
                let Some(header) = adts::near(source, first, *end) else { return source.health().map(|()| false) };
                frame.clear();
                frame.resize(header.size - header.head, 0);
                source.skip(header.head as u64);
                let got = source.read(frame);
                frame[got..].fill(0); // файл оборван посреди кадра
                Ok(true)
            }
            Files::Boxes(boxes) => boxes.next(source, frame),
        }
    }
}

/// Песня: с потерями или без.
enum Any {
    Aac(Box<Aac>),
    Lossless(Box<Lossless>),
}
impl Any {
    fn tune(&mut self) -> &mut dyn Tune {
        match self {
            Any::Aac(song) => &mut **song,
            Any::Lossless(song) => &mut **song,
        }
    }
}
impl Tune for Any {
    fn song(&self) -> Song {
        match self {
            Any::Aac(song) => song.song(),
            Any::Lossless(song) => song.song(),
        }
    }
    fn more(&mut self, source: &mut Source, out: &mut Out) -> Result<bool> {
        self.tune().more(source, out)
    }
    fn seek(&mut self, source: &mut Source, ms: u32) -> Result<u32> {
        self.tune().seek(source, ms)
    }
}

struct Aac {
    song: Song,
    files: Files,
    decoder: Box<Decoder>,
    /// Отсчётов в одном кадре на канал.
    block: u64,
    /// Лишнего в начале; отсчётов в песне без лишних; 0 — неизвестно.
    lead: u64,
    total: u64,
    /// Столько отсчётов ещё выбросить; и столько уже отдали.
    skip: u64,
    given: u64,
    frame: Vec<u8>,
    sound: Vec<f32>,
}
/// Кадр звучит вместе с хвостом прошлого, поэтому после перемотки начинаем раньше. С верхними частотами — намного раньше: их громкость
/// записана разностью с прошлым кадром, а целиком — раз в полсекунды.
const WARM: u64 = 2;
const WARM_UPPER: u64 = 24;

/// Частота и вид AAC из описания в файле M4A: номер частоты и есть ли верхние частоты.
fn config(bytes: &[u8]) -> Result<(usize, bool)> {
    let mut words = Vec::new();
    bits::pack(bytes, &mut words);
    let mut bits = Bits::new(&words, bytes.len());
    let kind = |bits: &mut Bits| match bits.take(5) {
        31 => 32 + bits.take(6),
        kind => kind,
    };
    let rate = |bits: &mut Bits| match bits.take(4) as usize {
        15 => {
            // Своя частота: таблицы — от ближайшей из известных.
            let own = bits.take(24);
            RATES.iter().position(|rate| own * 10 >= rate * 9).unwrap_or(RATES.len() - 1)
        }
        known => known,
    };
    let mut what = kind(&mut bits);
    let number = rate(&mut bits);
    bits.take(4);
    let upper = matches!(what, 5 | 29);
    if upper {
        rate(&mut bits);
        what = kind(&mut bits);
    }
    // Другие виды AAC и кадры по 960 отсчётов в музыке не встречаются.
    if what != 2 || bits.flag() || number >= RATES.len() {
        return Err(Error::NO_OPERATION);
    }
    Ok((number, upper))
}

fn open(_job: &Job, source: &mut Source) -> Result<Any> {
    let mut song = Song::default();
    let (mut files, rate, mut upper) = if !source.live() && Boxes::here(source) {
        let boxes = Boxes::open(source, &mut song)?;
        if boxes.lossless {
            return Ok(Any::Lossless(Box::new(Lossless::open(source, Box::new(boxes), song)?)));
        }
        let (rate, upper) = config(&boxes.config)?;
        (Files::Boxes(Box::new(boxes)), rate, upper)
    } else {
        while tags::id3(source, &mut song).is_some() {} // бывает и две подписи подряд
        let mut end = source.size();
        if !source.live() {
            let begin = source.at();
            if tags::id3_old(source, &mut song) {
                end -= 128;
            }
            source.seek(begin);
        }
        let first = adts::find(source, None, end).ok_or(Error::BAD_VALUE)?;
        (Files::Stream { first, start: source.at(), end }, first.rate, false)
    };
    // Есть ли верхние частоты, в потоке не сказано: видно только по самим кадрам. В первом их ещё может не быть.
    let mut decoder = Box::new(Decoder::new(rate)?);
    let mut frame = Vec::new();
    let mut good = false;
    for _ in 0..4 {
        if !files.next(source, &mut frame)? {
            break;
        }
        good |= decoder.read(&frame).is_ok();
    }
    source.health()?;
    if !good {
        return Err(Error::BAD_VALUE);
    }
    upper = (upper || decoder.upper) && rate >= 6 && rate < 12;
    let channels = decoder.begin(upper);
    let twice = u64::from(upper) + 1;
    if matches!(files, Files::Boxes(_)) {
        song.chip = if upper { "HE-AAC" } else { "AAC" }.into();
    }
    song.rate = RATES[rate] * twice as u32;
    song.channels = channels as u8;
    song.sample = AUDIO_F32 | if channels == 1 { AUDIO_MONO } else { 0 };
    let block = BLOCK as u64 * twice;
    let (mut lead, mut total) = (0, 0);
    match &mut files {
        Files::Stream { start, .. } if source.live() => {
            song.solid = true;
            source.seek(*start);
        }
        Files::Stream { first, start, end } => {
            // Кадры разной величины, а оглавления нет: смотрим несколько мест песни и считаем средний. С диска читается по 16 килобайт, вот их
            // в каждом месте и берём.
            const PLACES: u64 = 10;
            const PIECE: u64 = 15000;
            let (mut bytes, mut frames) = (0, 0);
            for place in 0..PLACES {
                let from = *start + (*end - *start) * place / PLACES;
                source.seek(from);
                if adts::find(source, Some(first), *end).is_none() {
                    continue;
                }
                while source.at() < from + PIECE {
                    let Some(header) = adts::near(source, first, *end) else { break };
                    (bytes, frames) = (bytes + header.size as u64, frames + 1);
                    source.skip(header.size as u64);
                }
            }
            source.seek(*start);
            let time = (*end - *start) * frames / bytes.max(1) * block;
            song.length = (time * 1000 / u64::from(song.rate)) as u32;
            song.bitrate = (bytes * 8 * u64::from(song.rate) / (frames * block).max(1) / 1000) as u32;
        }
        Files::Boxes(boxes) => {
            let whole = boxes.frames() * block;
            let clock = u64::from(boxes.clock.max(1));
            let count = |time: u64| (time * u64::from(song.rate) + clock / 2) / clock;
            lead = count(boxes.lead).min(whole);
            total = boxes.play.map_or(whole, count).min(whole - lead);
            song.length = (total * 1000 / u64::from(song.rate)) as u32;
            song.bitrate = boxes.bitrate;
            boxes.go(source, 0)?;
        }
    }
    Ok(Any::Aac(Box::new(Aac { song, files, decoder, block, lead, total, skip: lead, given: 0, frame, sound: Vec::new() })))
}

impl Tune for Aac {
    fn song(&self) -> Song {
        self.song.clone()
    }
    fn more(&mut self, source: &mut Source, out: &mut Out) -> Result<bool> {
        if self.total > 0 && self.given >= self.total || !self.files.next(source, &mut self.frame)? {
            return Ok(false);
        }
        let channels = usize::from(self.song.channels);
        self.sound.clear();
        if self.decoder.frame(&self.frame, &mut self.sound).is_err() {
            self.sound.clear(); // испорченный кадр — тишина той же длины: песня не сдвинется
        }
        self.sound.resize(self.block as usize * channels, 0.0);
        let drop = self.skip.min(self.block);
        self.skip -= drop;
        let mut count = self.block - drop;
        if self.total > 0 {
            count = count.min(self.total - self.given);
        }
        self.given += count;
        out.float(&self.sound[drop as usize * channels..(drop + count) as usize * channels]);
        Ok(true)
    }
    fn seek(&mut self, source: &mut Source, ms: u32) -> Result<u32> {
        self.decoder.forget();
        let ms = ms.min(self.song.length);
        self.given = u64::from(ms) * u64::from(self.song.rate) / 1000;
        let target = self.given + self.lead;
        let back = (target / self.block).min(if self.decoder.raises() { WARM_UPPER } else { WARM });
        match &mut self.files {
            Files::Stream { first, start, end } => {
                let size = *end - *start;
                let place = size * u64::from(ms) / u64::from(self.song.length.max(1));
                let one = u64::from(self.song.bitrate) * 125 * self.block / u64::from(self.song.rate);
                source.seek(*start + place.saturating_sub(one * back));
                if ms > 0 {
                    adts::find(source, Some(first), *end);
                }
                self.skip = back * self.block;
            }
            Files::Boxes(boxes) => {
                let frame = target / self.block - back;
                boxes.go(source, frame)?;
                self.skip = target - frame * self.block;
            }
        }
        Ok(ms)
    }
}
