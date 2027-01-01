//! Модуль формата MP3 (`abi/codec.h`): программа без единого права. Байты файла ей выдаёт служба formats, отсчёты она отдаёт ей же. Вся
//! связь со службой — в `os::codec`, подписи — в `common/tags.rs`, разбор кадра — в `layer3.rs`. Здесь — всё, что вокруг кадров: где они в
//! файле, сколько идёт песня, как её перемотать.
//!
//! ФАЙЛ — это кадры подряд, без оглавления: каждый сам говорит свой размер. Впереди обычно подпись ID3v2, в конце — ID3v1. Если скорость
//! в песне меняется, первый кадр бывает не звуком, а справкой: сколько всего кадров и где в файле каждая сотая доля песни (Xing, VBRI).
//! Там же LAME пишет, сколько лишнего кодер добавил в начале и в конце: без этого между песнями одного альбома слышна пауза.
//!
//! ПРЯМОЙ ЭФИР радио — те же кадры, только без начала и конца: слушать начинают с середины кадра, а длины и подписей в конце нет.
#![no_std]

mod layer3;
#[path = "../../common/letters.rs"]
mod letters;
mod tables;
#[path = "../../common/tags.rs"]
mod tags;

use layer3::{Decoder, Header};
use os::{
    Error, Result,
    abi::*,
    alloc::{boxed::Box, vec, vec::Vec},
    codec::{Job, Out, Song, Source, Tune},
};

os::program!(main);

fn main() -> Result {
    os::codec::sounds(open)
}

/// Сам разборщик опаздывает на столько отсчётов: столько же добавляет к началу любой кодер.
const LATE: u32 = 529;

struct Mp3 {
    song: Song,
    /// Появляется с первым кадром: таблицы в нём считаются заново, а чтобы только узнать о песне, они не нужны.
    decoder: Option<Box<Decoder>>,
    first: Header,
    /// Где в файле начинаются и кончаются кадры со звуком.
    start: u64,
    end: u64,
    /// Справка из первого кадра: где каждая сотая доля песни, в долях от 256.
    places: Option<Box<[u8; 100]>>,
    /// Отсчётов в песне без лишних; 0 — неизвестно.
    total: u64,
    /// Лишнего в начале, отсчётов.
    lead: u32,
    /// Столько отсчётов ещё выбросить; и столько уже отдали.
    skip: u32,
    given: u64,
    /// Столько первых кадров после перемотки не играть: разборщик ещё разгоняется.
    warm: u32,
    frame: Vec<u8>,
    sound: Vec<f32>,
}

fn number(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0, |sum, byte| sum << 8 | u32::from(*byte))
}

/// Найти ближайший кадр. `like` — на что он должен быть похож. Одному заголовку верить нельзя: такие же байты бывают и внутри данных,
/// поэтому следом за кадром должен стоять ещё один. `source` остаётся на начале кадра.
fn find(source: &mut Source, like: Option<&Header>, end: u64) -> Option<Header> {
    let fits = |bytes: &[u8]| Header::read(bytes).filter(|header| like.is_none_or(|like| like.same(header)));
    let mut four = [0; 4];
    if source.read(&mut four) < 4 {
        return None;
    }
    loop {
        let here = source.at() - 4;
        if here + 4 > end {
            return None;
        }
        if let Some(header) = fits(&four) {
            let next = here + header.size() as u64;
            let mut after = [0; 4];
            source.seek(next);
            // Последний кадр файла: за ним уже ничего нет.
            if next + 4 > end || (source.read(&mut after) == 4 && Header::read(&after).is_some_and(|after| after.same(&header))) {
                source.seek(here);
                return Some(header);
            }
            source.seek(here + 4);
        }
        four.rotate_left(1);
        four[3] = source.get()?;
    }
}

fn open(_job: &Job, source: &mut Source) -> Result<Mp3> {
    let mut song = Song::default();
    while tags::id3(source, &mut song).is_some() {} // бывает и две подписи подряд
    let mut end = source.size();
    if !source.live() {
        let begin = source.at();
        if tags::id3_old(source, &mut song) {
            end -= 128;
        }
        source.seek(begin);
    }
    let first = find(source, None, end).ok_or(Error::BAD_VALUE)?;
    let mut start = source.at();
    let mut frame = vec![0; first.size()];
    source.read(&mut frame);

    let (mut frames, mut places, mut lead, mut extra) = (0, None, 0, 0);
    let info = 4 + first.side();
    match frame.get(info..info + 4) {
        Some(b"Xing" | b"Info") => {
            let flags = number(frame.get(info + 4..info + 8).unwrap_or(&[]));
            let mut at = info + 8;
            if flags & 1 != 0 {
                frames = number(frame.get(at..at + 4).unwrap_or(&[]));
                at += 4;
            }
            at += if flags & 2 != 0 { 4 } else { 0 };
            if flags & 4 != 0 {
                places = frame.get(at..at + 100).and_then(|places| <[u8; 100]>::try_from(places).ok()).map(Box::new);
                at += 100;
            }
            at += if flags & 8 != 0 { 4 } else { 0 };
            // Дальше — запись кодера: имя, а через 21 байт — по двенадцать битов о лишнем в начале и в конце.
            if let Some(&[a, b, c]) = frame.get(at + 21..at + 24).filter(|_| frame[at] != 0) {
                (lead, extra) = (u32::from(a) << 4 | u32::from(b >> 4), u32::from(b & 15) << 8 | u32::from(c));
                (lead, extra) = (lead + LATE, extra.saturating_sub(LATE));
            }
            start += first.size() as u64; // справка — не звук
        }
        _ if frame.get(36..40) == Some(b"VBRI") => {
            frames = number(frame.get(50..54).unwrap_or(&[]));
            start += first.size() as u64;
        }
        _ => {}
    }
    (song.rate, song.channels) = (first.rate(), first.channels() as u8);
    song.sample = AUDIO_F32 | if first.channels() == 1 { AUDIO_MONO } else { 0 };
    if source.live() {
        (song.bitrate, song.solid) = (first.bitrate, true);
        source.health()?;
        source.seek(start);
        return Ok(Mp3 { song, decoder: None, first, start, end, places: None, total: 0, lead: 0, skip: 0, given: 0, warm: 1, frame, sound: Vec::new() });
    }
    let size = end - start;
    let whole = if frames > 0 {
        u64::from(frames) * first.frames() as u64
    } else {
        // Справки нет: скорость, скорее всего, одна на всю песню.
        size * 8 / u64::from(first.bitrate) * u64::from(first.rate()) / 1000
    };
    let total = whole.saturating_sub(u64::from(lead) + u64::from(extra));
    song.length = (total * 1000 / u64::from(first.rate())) as u32;
    song.bitrate = if frames > 0 { (size * 8 * u64::from(first.rate()) / whole.max(1) / 1000) as u32 } else { first.bitrate };
    source.health()?;
    source.seek(start);
    let total = if frames > 0 { total } else { 0 };
    Ok(Mp3 { song, decoder: None, first, start, end, places, total, lead, skip: lead, given: 0, warm: 0, frame, sound: Vec::new() })
}

impl Tune for Mp3 {
    fn song(&self) -> Song {
        self.song.clone()
    }
    fn more(&mut self, source: &mut Source, out: &mut Out) -> Result<bool> {
        let channels = self.first.channels();
        if self.total > 0 && self.given >= self.total {
            return Ok(false);
        }
        // Обычно следующий кадр стоит сразу за этим. Если нет — между ними мусор: ищем дальше.
        let here = source.at();
        let mut four = [0; 4];
        let near = here + 4 <= self.end && source.read(&mut four) == 4;
        source.seek(here);
        let header = match Header::read(&four).filter(|header| near && header.same(&self.first)) {
            Some(header) => header,
            None => match find(source, Some(&self.first), self.end) {
                Some(header) => header,
                None => return source.health().map(|()| false),
            },
        };
        self.frame.resize(header.size(), 0);
        let got = source.read(&mut self.frame);
        self.frame[got..].fill(0); // файл оборван посреди кадра
        self.sound.clear();
        let good = self.decoder.get_or_insert_with(|| Box::new(Decoder::new())).frame(&header, &self.frame, &mut self.sound);
        if self.warm > 0 {
            // После перемотки первые кадры неполны: их данные начинались в кадрах, которых мы не читали.
            self.warm = if good { self.warm - 1 } else { self.warm };
            return Ok(true);
        }
        let drop = (self.skip as usize).min(header.frames());
        self.skip -= drop as u32;
        let mut count = header.frames() - drop;
        if self.total > 0 {
            count = (self.total - self.given).min(count as u64) as usize;
        }
        self.given += count as u64;
        out.float(&self.sound[drop * channels..(drop + count) * channels]);
        Ok(true)
    }
    fn seek(&mut self, source: &mut Source, ms: u32) -> Result<u32> {
        let rate = u64::from(self.first.rate());
        if let Some(decoder) = &mut self.decoder {
            decoder.forget();
        }
        if ms == 0 {
            source.seek(self.start);
            (self.skip, self.given, self.warm) = (self.lead, 0, 0);
            return Ok(0);
        }
        let length = self.song.length.max(1);
        let ms = ms.min(length);
        let size = self.end - self.start;
        let place = match &self.places {
            // Между сотыми долями — по прямой.
            Some(places) => {
                let share = u64::from(ms) * 100 * 256 / u64::from(length);
                let (at, rest) = ((share >> 8) as usize, share & 255);
                let mark = |at: usize| places.get(at).map_or(256, |mark| u64::from(*mark));
                size * (mark(at) * 256 + mark(at + 1).saturating_sub(mark(at)) * rest) / 65536
            }
            None => size * u64::from(ms) / u64::from(length),
        };
        // Начинаем на несколько кадров раньше: пока накопится запас битов, пройдёт столько же.
        let one = u64::from(self.song.bitrate) * 125 * self.first.frames() as u64 / rate;
        source.seek(self.start + place.saturating_sub(one * 2));
        (self.skip, self.given, self.warm) = (0, u64::from(ms) * rate / 1000, 2);
        Ok(ms)
    }
}
