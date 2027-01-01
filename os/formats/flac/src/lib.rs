//! Модуль формата FLAC (`abi/codec.h`, устав — RFC 9639): программа без единого права. Байты файла ей выдаёт служба formats, отсчёты она
//! отдаёт ей же. Связь со службой — в `os::codec`, подписи — в `common/tags.rs`, разбор кадра — в `frame.rs`.
//!
//! ФАЙЛ: слово `fLaC`, куски с описанием — частота, подписи, обложка, таблица мест, — а дальше кадры подряд. Размера своего кадр не говорит:
//! следующий начинается там, где кончился этот. Зато в начале каждого стоит номер его первого отсчёта и контрольная сумма: поэтому кадр можно
//! найти с любого места файла, а перемотка попадает в названный отсчёт точно.
#![no_std]

mod frame;
#[path = "../../common/letters.rs"]
mod letters;
#[path = "../../common/mix.rs"]
mod mix;
#[path = "../../common/tags.rs"]
mod tags;

use frame::{Blocks, Header, Stream};
use os::{
    Error, Result,
    abi::*,
    alloc::{vec, vec::Vec},
    codec::{Cover, Job, Out, Song, Source, Tune},
};

os::program!(main);

fn main() -> Result {
    os::codec::sounds(open)
}

struct Flac {
    song: Song,
    stream: Stream,
    /// Где в файле первый кадр.
    start: u64,
    /// Таблица мест: отсчёт и байт от первого кадра.
    places: Vec<(u64, u64)>,
    /// Который отсчёт сейчас отдавать.
    at: u64,
    blocks: Blocks,
    small: Vec<i16>,
    big: Vec<i32>,
}

fn number(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0, |sum, byte| sum << 8 | u64::from(*byte))
}

/// Подписи: чем сделан файл, потом строки `ИМЯ=Значение`. Длины здесь, в отличие от всего остального, — младшим байтом вперёд.
fn names(source: &mut Source, size: u64, song: &mut Song) {
    let end = source.at() + size;
    let long = |source: &mut Source| {
        let mut four = [0; 4];
        source.read(&mut four);
        u64::from(u32::from_le_bytes(four))
    };
    let maker = long(source);
    source.skip(maker);
    let count = long(source);
    let mut line = vec![0; 1024];
    for _ in 0..count {
        if source.at() + 4 > end {
            break;
        }
        let size = long(source);
        let next = source.at().saturating_add(size);
        if next > end {
            break;
        }
        let got = source.read(&mut line[..size.min(1024) as usize]);
        tags::vorbis(&line[..got], song);
        source.seek(next);
    }
}

fn open(_job: &Job, source: &mut Source) -> Result<Flac> {
    let mut song = Song::default();
    let mut other = Song::default(); // ID3 во FLAC — самодеятельность: её подписи берём, только если своих нет
    while tags::id3(source, &mut other).is_some() {}
    let mut word = [0; 4];
    source.exact(&mut word)?;
    if &word != b"fLaC" {
        return Err(Error::BAD_VALUE);
    }
    let mut stream = None;
    let mut total = 0;
    let mut places = Vec::new();
    let mut face = false;
    loop {
        let mut head = [0; 4];
        source.exact(&mut head)?;
        let (kind, size) = (head[0] & 0x7F, number(&head[1..]));
        let begin = source.at();
        match kind {
            0 => {
                let mut text = [0; 34];
                source.exact(&mut text)?;
                // Частота — 20 битов, каналы — 3, биты отсчёта — 5, всего отсчётов — 36.
                let packed = number(&text[10..18]);
                let one = Stream {
                    rate: (packed >> 44) as u32,
                    channels: (packed >> 41 & 7) as usize + 1,
                    bits: (packed >> 36 & 31) as u32 + 1,
                    block: number(&text[2..4]) as u32,
                };
                if one.rate == 0 || one.bits < 4 {
                    return Err(Error::BAD_VALUE);
                }
                total = packed & 0xF_FFFF_FFFF;
                stream = Some(one);
            }
            3 => {
                let mut point = [0; 18];
                for _ in 0..size / 18 {
                    source.exact(&mut point)?;
                    let at = number(&point[..8]);
                    if at != u64::MAX {
                        os::codec::add(&mut places, (at, number(&point[8..16])))?; // остальные — место про запас
                    }
                }
            }
            4 => names(source, size, &mut song),
            6 => {
                let mut text = [0; 512];
                let got = source.read(&mut text[..size.min(512) as usize]);
                if let Some((what, from, long)) = tags::flac_picture(&text[..got]).filter(|(_, from, long)| from.saturating_add(*long) as u64 <= size && !face)
                {
                    song.cover = Cover::Place(begin + from as u64, long);
                    face = what == 3; // лицо альбома важнее остальных картинок
                }
            }
            127 => return Err(Error::BAD_VALUE),
            _ => {}
        }
        source.seek(begin + size);
        if head[0] & 0x80 != 0 {
            break;
        }
    }
    let stream = stream.ok_or(Error::BAD_VALUE)?;
    for (own, other) in [(&mut song.title, other.title), (&mut song.artist, other.artist), (&mut song.album, other.album), (&mut song.year, other.year)] {
        if own.is_empty() {
            *own = other;
        }
    }
    if matches!(song.cover, Cover::None) {
        song.cover = other.cover;
    }
    let start = source.at();
    let size = source.size().saturating_sub(start);
    if total == 0 {
        // Длина не записана: такое бывает, если музыку сжимали на ходу. Её скажет номер последнего кадра.
        source.seek(source.size().saturating_sub(65536).max(start));
        while let Some(header) = frame::find(source, &stream, source.size()) {
            total = header.at + u64::from(header.size);
            source.skip(1);
        }
    }
    source.health()?;
    source.seek(start);
    // Кадр обязан найтись: иначе это не музыка.
    if frame::find(source, &stream, source.size()).is_none() {
        source.health()?;
        return Err(Error::BAD_VALUE);
    }
    source.seek(start);
    (song.rate, song.channels, song.bits) = (stream.rate, stream.channels as u8, stream.bits as u8);
    song.sample = if stream.bits <= 16 { AUDIO_S16 } else { AUDIO_S32 } | if stream.channels == 1 { AUDIO_MONO } else { 0 };
    song.length = (total * 1000 / u64::from(stream.rate)) as u32;
    song.bitrate = (size * 8 * u64::from(stream.rate) / total.max(1) / 1000) as u32;
    Ok(Flac { song, stream, start, places, at: 0, blocks: Blocks::default(), small: Vec::new(), big: Vec::new() })
}

impl Flac {
    /// Кадр `header` разобран: отдать его отсчёты начиная с `from`.
    fn give(&mut self, header: &Header, from: usize, out: &mut Out) {
        let up = 32 - header.bits; // выравниваем по старшему биту: полная громкость — всё число
        let count = header.size as usize - from;
        let channels = self.stream.channels;
        let small = self.stream.bits <= 16;
        self.big.clear();
        match channels {
            1 => self.big.extend(self.blocks.channel(0)[from..].iter().map(|value| value << up)),
            2 => {
                self.big.extend(self.blocks.channel(0)[from..].iter().zip(&self.blocks.channel(1)[from..]).flat_map(|(left, right)| [left << up, right << up]))
            }
            _ => {
                let mut one = [0.0; 8];
                for at in from..from + count {
                    for (channel, value) in one[..channels].iter_mut().enumerate() {
                        *value = (self.blocks.channel(channel)[at] << up) as f32 / 2_147_483_648.0;
                    }
                    self.big.extend(mix::two(&one[..channels]).map(|value| (value * 2_147_483_647.0) as i32));
                }
            }
        }
        if small {
            self.small.clear();
            self.small.extend(self.big.iter().map(|value| (value >> 16) as i16));
            out.pcm16(&self.small);
        } else {
            out.pcm32(&self.big);
        }
    }
}

impl Tune for Flac {
    fn song(&self) -> Song {
        self.song.clone()
    }
    fn more(&mut self, source: &mut Source, out: &mut Out) -> Result<bool> {
        let here = source.at();
        let Some(header) = frame::find(source, &self.stream, source.size()) else { return source.health().map(|()| false) };
        let begin = source.at();
        if !self.blocks.read(source, &header) {
            source.health()?;
            // Кадр испорчен. Следующий ищем сразу за его началом, а не там, где разбор сбился; вместо этого — тишина.
            source.seek(begin + 1);
            self.blocks.silence(&header);
        }
        let end = header.at + u64::from(header.size);
        if end <= self.at {
            return Ok(true); // ещё не дошли до названного места
        }
        if header.at > self.at && here != begin {
            // Пропал целый кадр: молчим столько же, чтобы песня не сдвинулась.
            let quiet = (header.at - self.at).min(u64::from(self.stream.rate)) as usize * if self.stream.channels == 1 { 1 } else { 2 };
            if self.stream.bits <= 16 { out.pcm16(&vec![0; quiet]) } else { out.pcm32(&vec![0; quiet]) }
        }
        let from = self.at.saturating_sub(header.at) as usize;
        self.give(&header, from, out);
        self.at = end;
        Ok(true)
    }
    /// Делим файл пополам, пока не окажемся рядом: каждый найденный кадр говорит, который он. Последние несколько кадров разбираем и
    /// выбрасываем до нужного отсчёта, поэтому попадаем точно.
    fn seek(&mut self, source: &mut Source, ms: u32) -> Result<u32> {
        let ms = if self.song.length > 0 { ms.min(self.song.length) } else { ms };
        self.at = u64::from(ms) * u64::from(self.stream.rate) / 1000;
        let (mut low, mut high) = (self.start, source.size());
        for (at, place) in &self.places {
            let place = self.start.saturating_add(*place);
            if *at <= self.at && place < high {
                low = low.max(place)
            } else if *at > self.at && place > low {
                high = high.min(place)
            }
        }
        while high - low > 32768 {
            let middle = low + (high - low) / 2;
            source.seek(middle);
            match frame::find(source, &self.stream, high) {
                Some(header) if header.at <= self.at => low = source.at(),
                _ => high = middle,
            }
            source.health()?;
        }
        source.seek(low);
        Ok(ms)
    }
}
