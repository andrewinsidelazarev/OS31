//! Песня без потерь (ALAC) из файла M4A: сколько идёт, как её перемотать, как отдать отсчёты. Разбор кадра — в `alac.rs`.
use crate::{
    alac::{Config, Decoder},
    bits::{self, Bits},
    boxes::Boxes,
    mix,
};
use os::{
    Result,
    abi::*,
    alloc::{boxed::Box, vec::Vec},
    codec::{Out, Song, Source, Tune},
};

pub struct Lossless {
    song: Song,
    boxes: Box<Boxes>,
    decoder: Decoder,
    /// Отсчётов в песне; столько ещё выбросить и столько уже отдали.
    lead: u64,
    total: u64,
    skip: u64,
    given: u64,
    frame: Vec<u8>,
    words: Vec<u32>,
    small: Vec<i16>,
    big: Vec<i32>,
}
/// В ALAC каналы стоят не так, как в WAV: сначала центр, а низкие частоты — последними. Откуда брать каждый канал в порядке WAV:
/// левый, правый, центр, низкие, задние и боковые. Одинокий задний центр слышен с обеих сторон.
const ORDER: [&[usize]; 9] =
    [&[], &[0], &[0, 1], &[1, 2, 0], &[1, 2, 0, 3, 3], &[1, 2, 0, 3, 4], &[1, 2, 0, 5, 3, 4], &[1, 2, 0, 6, 3, 4, 5, 5], &[3, 4, 0, 7, 5, 6, 1, 2]];

impl Lossless {
    pub fn open(source: &mut Source, mut boxes: Box<Boxes>, mut song: Song) -> Result<Lossless> {
        let config = Config::read(&boxes.config)?;
        let decoder = Decoder::new(config)?;
        let whole = boxes.frames() * config.block as u64;
        let clock = u64::from(boxes.clock.max(1));
        let count = |time: u64| (time * u64::from(config.rate) + clock / 2) / clock;
        // Последний кадр короче остальных: сколько в нём отсчётов, по числу кадров не узнать, зато длину знает сам файл.
        let whole = if boxes.time > 0 { count(boxes.time).min(whole) } else { whole };
        let lead = count(boxes.lead).min(whole);
        let total = boxes.play.map_or(whole, count).min(whole - lead);
        song.chip = "ALAC".into();
        (song.rate, song.channels, song.bits) = (config.rate, config.channels as u8, config.bits as u8);
        song.sample = if config.bits <= 16 { AUDIO_S16 } else { AUDIO_S32 } | if config.channels == 1 { AUDIO_MONO } else { 0 };
        song.length = (total * 1000 / u64::from(config.rate)) as u32;
        song.bitrate = (source.size() * 8 * u64::from(config.rate) / total.max(1) / 1000) as u32;
        boxes.go(source, 0)?;
        Ok(Lossless { song, boxes, decoder, lead, total, skip: lead, given: 0, frame: Vec::new(), words: Vec::new(), small: Vec::new(), big: Vec::new() })
    }
    /// Отдать отсчёты разобранного кадра.
    fn give(&mut self, from: usize, to: usize, out: &mut Out) {
        let Config { bits, channels, .. } = self.decoder.config;
        let up = 32 - bits; // выравниваем по старшему биту: полная громкость — всё число
        let channel = |number: usize| &self.decoder.channel(number)[from..to];
        // Обычный звук — 16 битов: ему широкие числа ни к чему.
        if bits == 16 && channels <= 2 {
            self.small.clear();
            match channels {
                1 => self.small.extend(channel(0).iter().map(|value| *value as i16)),
                _ => self.small.extend(channel(0).iter().zip(channel(1)).flat_map(|(left, right)| [*left as i16, *right as i16])),
            }
            return out.pcm16(&self.small);
        }
        self.big.clear();
        match channels {
            1 => self.big.extend(channel(0).iter().map(|value| value << up)),
            2 => self.big.extend(channel(0).iter().zip(channel(1)).flat_map(|(left, right)| [left << up, right << up])),
            _ => {
                let order = ORDER[channels];
                let mut one = [0.0; 8];
                for at in from..to {
                    for (value, number) in one.iter_mut().zip(order) {
                        *value = (self.decoder.channel(*number)[at] << up) as f32 / 2_147_483_648.0;
                    }
                    self.big.extend(mix::two(&one[..order.len()]).map(|value| (value * 2_147_483_647.0) as i32));
                }
            }
        }
        if bits == 16 {
            self.small.clear();
            self.small.extend(self.big.iter().map(|value| (value >> 16) as i16));
            out.pcm16(&self.small);
        } else {
            out.pcm32(&self.big);
        }
    }
}

impl Tune for Lossless {
    fn song(&self) -> Song {
        self.song.clone()
    }
    fn more(&mut self, source: &mut Source, out: &mut Out) -> Result<bool> {
        if self.given >= self.total || !self.boxes.next(source, &mut self.frame)? {
            return Ok(false);
        }
        bits::pack(&self.frame, &mut self.words);
        let block = self.decoder.config.block;
        // Испорченный кадр — тишина той же длины: песня не сдвинется.
        let size = self.decoder.read(&mut Bits::new(&self.words, self.frame.len())).unwrap_or_else(|_| {
            self.decoder.quiet();
            block
        });
        let drop = self.skip.min(size as u64);
        self.skip -= drop;
        let count = (size as u64 - drop).min(self.total - self.given);
        self.given += count;
        self.give(drop as usize, (drop + count) as usize, out);
        Ok(true)
    }
    /// Кадры друг от друга не зависят, и в каждом, кроме последнего, отсчётов поровну: попадаем точно.
    fn seek(&mut self, source: &mut Source, ms: u32) -> Result<u32> {
        let ms = ms.min(self.song.length);
        self.given = u64::from(ms) * u64::from(self.song.rate) / 1000;
        let (target, block) = (self.given + self.lead, self.decoder.config.block as u64);
        self.boxes.go(source, target / block)?;
        self.skip = target % block;
        Ok(ms)
    }
}
