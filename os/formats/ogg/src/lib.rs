//! Модуль формата OGG Vorbis (`abi/codec.h`): программа без единого права. Байты файла ей выдаёт служба formats, отсчёты она отдаёт ей же.
//! Связь со службой — в `os::codec`, страницы файла — в `pages.rs`, разбор звука — в `vorbis.rs`, преобразование частот — в `common/waves.rs`.
//!
//! Здесь — песня целиком: подписи и обложка, сколько она идёт, как её перемотать. Главное число — «сколько отсчётов сыграно»: оно стоит на
//! каждой странице, и по нему видно, где мы. По нему же узнаётся лишнее: музыка поделена на блоки, и кодер дополняет первый и последний.
//!
//! В прямом эфире песни идут одна за другой, у каждой — свои три первых пакета и свои подписи. Начала песни, на которую попали, у нас нет:
//! станция присылает её первые пакеты, а за ними — сразу то, что звучит сейчас.
#![no_std]

#[path = "../../common/letters.rs"]
mod letters;
#[path = "../../common/mix.rs"]
mod mix;
mod pages;
#[path = "../../common/tags.rs"]
mod tags;
mod vorbis;
#[path = "../../common/waves.rs"]
mod waves;

use os::{
    Error, Result,
    abi::*,
    alloc::vec::Vec,
    codec::{Cover, Job, Out, Song, Source, Tune},
};
use pages::Pages;
use vorbis::Decoder;

os::program!(main);

fn main() -> Result {
    os::codec::sounds(open)
}

struct Ogg {
    song: Song,
    pages: Pages,
    /// Чьи страницы читаем: после конца песни `pages` ждёт уже следующую.
    owner: Option<u32>,
    decoder: Decoder,
    /// Где в файле первая страница со звуком.
    start: u64,
    /// Который отсчёт был бы первым в файле. Меньше нуля — столько надо выбросить; больше — файл отрезан от чего-то большего.
    origin: i64,
    /// Который отсчёт отдавать следующим: всё, что раньше, выбрасываем.
    wanted: i64,
    /// Который отсчёт пойдёт следующим. После перемотки неизвестно, пока страница не скажет.
    at: Option<i64>,
    /// Началась следующая песня эфира: её подписи уже в `song`.
    renewed: bool,
    packet: Vec<u8>,
    sound: Vec<f32>,
    both: Vec<f32>,
}

/// Картинка в подписях записана буквами: по шесть битов в каждой.
fn letters_to_bytes(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    if out.try_reserve_exact(text.len() / 4 * 3 + 3).is_err() {
        return out;
    }
    let (mut kept, mut count) = (0u32, 0);
    for letter in text {
        let six = match letter {
            b'A'..=b'Z' => letter - b'A',
            b'a'..=b'z' => letter - b'a' + 26,
            b'0'..=b'9' => letter - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        };
        (kept, count) = (kept << 6 | u32::from(six), count + 6);
        if count >= 8 {
            count -= 8;
            out.push((kept >> count) as u8);
        }
    }
    out
}

/// Подписи: чем сделан файл, потом строки `ИМЯ=Значение`. Обложка — одна из них.
fn names(packet: &[u8], song: &mut Song) {
    // После имени кодера стоит число строк; нам хватит того, что они кончатся.
    let rest = packet.get(7..).unwrap_or(&[]);
    let maker = rest.first_chunk().map_or(0, |size| u32::from_le_bytes(*size) as usize);
    let mut rest = maker.checked_add(8).and_then(|from| rest.get(from..)).unwrap_or(&[]);
    let mut face = false;
    while let Some((line, after)) = rest.split_first_chunk().and_then(|(size, after)| after.split_at_checked(u32::from_le_bytes(*size) as usize)) {
        rest = after;
        const PICTURE: &[u8] = b"METADATA_BLOCK_PICTURE=";
        if line.len() > PICTURE.len() && line[..PICTURE.len()].eq_ignore_ascii_case(PICTURE) {
            let mut data = letters_to_bytes(&line[PICTURE.len()..]);
            if let Some((what, from, size)) = tags::flac_picture(&data).filter(|(_, from, size)| from.saturating_add(*size) <= data.len() && !face) {
                data.truncate(from + size);
                data.drain(..from);
                song.cover = Cover::Data(data);
                face = what == 3; // лицо альбома важнее остальных картинок
            }
        } else {
            tags::vorbis(line, song);
        }
    }
}

/// Три первых пакета: описание, подписи, устройство кодов. Первый уже прочитан.
fn prepare(pages: &mut Pages, source: &mut Source, packet: &mut Vec<u8>, song: Option<&mut Song>) -> Result<Decoder> {
    let mut decoder = Decoder::new(packet)?;
    pages.packet(source, packet)?.ok_or(Error::BAD_VALUE)?;
    if let Some(song) = song.filter(|_| packet.starts_with(b"\x03vorbis")) {
        names(packet, song);
    }
    pages.packet(source, packet)?.ok_or(Error::BAD_VALUE)?;
    decoder.setup(packet)?;
    Ok(decoder)
}

fn open(_job: &Job, source: &mut Source) -> Result<Ogg> {
    let mut song = Song::default();
    let (mut pages, mut packet) = (Pages::default(), Vec::new());
    pages.live = source.live();
    if pages.packet(source, &mut packet)?.is_none() {
        source.health()?;
        return Err(Error::BAD_VALUE);
    }
    let mut decoder = prepare(&mut pages, source, &mut packet, Some(&mut song))?;
    let bitrate = decoder.bitrate;
    let start = source.at();
    (song.rate, song.channels) = (decoder.rate, decoder.channels as u8);
    song.sample = AUDIO_F32 | if decoder.channels == 1 { AUDIO_MONO } else { 0 };
    if source.live() {
        source.health()?;
        (song.bitrate, song.solid) = (bitrate / 1000, true);
        // `at` неизвестно: на какой отсчёт песни мы попали, скажет первая же страница.
        return Ok(Ogg {
            song,
            pages,
            owner: None,
            decoder,
            start,
            origin: 0,
            wanted: 0,
            at: None,
            renewed: false,
            packet,
            sound: Vec::new(),
            both: Vec::new(),
        });
    }

    // Первая страница говорит, сколько сыграно к её концу, а размеры блоков — сколько в ней на самом деле.
    let mut origin = 0;
    if pages.next(source, u64::MAX) && pages.played >= 0 && !pages.over() {
        origin = pages.played - decoder.count(pages.starts());
    }
    // Сколько всего — скажет последняя страница. Они не больше 64 килобайт, а обычно около четырёх.
    let mut played = pages.played.max(0);
    let size = source.size();
    for back in [32768, 1 << 17, 1 << 20] {
        source.seek(size.saturating_sub(back).max(start));
        let mut found = false;
        while pages.next(source, u64::MAX) {
            if pages.played >= 0 {
                (played, found) = (pages.played, true);
            }
        }
        if found || back >= size {
            break;
        }
    }
    source.health()?;
    source.seek(start);
    pages.forget();
    decoder.forget();
    let total = (played - origin.max(0)).max(0).cast_unsigned();
    song.length = (total * 1000 / u64::from(song.rate)) as u32;
    song.bitrate = if total > 0 { ((size - start) * 8 * u64::from(song.rate) / total / 1000) as u32 } else { bitrate / 1000 };
    let owner = pages.owner;
    Ok(Ogg { song, pages, owner, decoder, start, origin, wanted: origin.max(0), at: Some(origin), renewed: false, packet, sound: Vec::new(), both: Vec::new() })
}

impl Tune for Ogg {
    fn song(&self) -> Song {
        self.song.clone()
    }
    fn more(&mut self, source: &mut Source, out: &mut Out) -> Result<bool> {
        let Some(packet) = self.pages.packet(source, &mut self.packet)? else { return source.health().map(|()| false) };
        if packet.first {
            // В том же файле началась другая песня. Частоту и каналы посреди игры не сменить: такую не играем.
            let mut words = Song::default();
            let Ok(next) = prepare(&mut self.pages, source, &mut self.packet, source.live().then_some(&mut words)) else {
                return source.health().map(|()| false);
            };
            if (next.rate, next.channels) != (self.decoder.rate, self.decoder.channels) {
                return Ok(false);
            }
            if source.live() {
                let Song { title, artist, album, year, cover, .. } = words;
                self.song = Song { title, artist, album, year, cover, ..self.song.clone() };
                self.renewed = true;
            }
            self.decoder = next;
            (self.owner, self.start, self.origin) = (self.pages.owner, source.at(), 0);
            (self.at, self.wanted) = (Some(0), 0);
            return Ok(true);
        }
        let count = self.decoder.packet(&self.packet, &mut self.sound) as i64;
        let Some(at) = self.at else {
            self.at = packet.played; // где мы, стало известно только сейчас
            return Ok(true);
        };
        let mut end = at + count;
        if let Some(played) = packet.played {
            if packet.last {
                end = end.min(played.max(at)); // последний блок дополнен до целого
            }
            self.at = Some(played);
        } else {
            self.at = Some(end);
        }
        let from = (self.wanted - at).clamp(0, count);
        let sound = &self.sound[from as usize * self.decoder.channels..(end - at).max(from) as usize * self.decoder.channels];
        self.wanted = self.wanted.max(end);
        if self.decoder.channels <= 2 {
            out.float(sound);
        } else {
            // Порядок каналов здесь свой: левый, центр, правый, задние, низкие частоты.
            let order: &[usize] = [&[0, 2, 1][..], &[0, 1, 2, 3], &[0, 2, 1, 3, 4], &[0, 2, 1, 5, 3, 4], &[0, 2, 1, 6, 5, 3, 4], &[0, 2, 1, 7, 5, 6, 3, 4]]
                [self.decoder.channels - 3];
            let mut one = [0.0; 8];
            self.both.clear();
            for frame in sound.chunks_exact(order.len()) {
                for (to, from) in one.iter_mut().zip(order) {
                    *to = frame[*from];
                }
                self.both.extend(mix::two(&one[..order.len()]));
            }
            out.float(&self.both);
        }
        Ok(true)
    }
    fn renewed(&mut self) -> bool {
        core::mem::take(&mut self.renewed)
    }
    /// Делим файл пополам: каждая страница говорит, сколько сыграно к её концу. Начинаем чуть раньше нужного места и выбрасываем лишнее,
    /// поэтому попадаем точно.
    fn seek(&mut self, source: &mut Source, ms: u32) -> Result<u32> {
        let ms = ms.min(self.song.length);
        self.wanted = self.origin.max(0) + (u64::from(ms) * u64::from(self.song.rate) / 1000).cast_signed();
        self.pages.owner = self.owner;
        self.decoder.forget();
        let (mut low, mut high) = (self.start, source.size());
        while high - low > 65536 {
            let middle = low + (high - low) / 2;
            source.seek(middle);
            let found = self.pages.next(source, high);
            source.health()?;
            if found && self.pages.played <= self.wanted { low = self.pages.begin } else { high = middle }
        }
        // Нужны две страницы, которые кончаются раньше: первый пакет второй мог начаться на первой.
        let mut last = [None, None];
        source.seek(low);
        while self.pages.next(source, u64::MAX) && self.pages.played <= self.wanted {
            last = [last[1], Some(self.pages.begin)];
        }
        source.health()?;
        let begin = match last {
            [Some(begin), Some(_)] => begin,
            [None, Some(begin)] if low > self.start => begin,
            _ => self.start,
        };
        source.seek(begin);
        self.pages.forget();
        self.at = if begin == self.start { Some(self.origin) } else { None };
        Ok(ms)
    }
}
