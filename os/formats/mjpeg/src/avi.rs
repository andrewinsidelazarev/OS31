//! Одна реализация для плеера и службы форматов.
use super::{Source, index, track::Track};
use os::{Error, Result, abi::VIDEO_PACKET, alloc::vec::Vec, video::About};

// В AVI от FTViewConvert нет метки пропуска начальных отсчётов libmp3lame.
// Задержка кодера (576) и декодера (529) одинаково учитывается и при перемотке.
const LAME_DELAY: u64 = 576 + 529;

pub struct Avi {
    pub about: About,
    #[allow(dead_code)]
    pub media: Option<(u64, u64)>,
    pictures: Vec<u32>,
    track: Sound,
}

enum Sound {
    Silent,
    Mp3(Track),
    Pcm { offsets: Vec<u32>, ends: Vec<u32> },
}

pub fn open(source: &mut Source) -> Result<Avi> {
    let (about, pictures, audio, media) = index::read(source)?;
    let track = if about.rate == 0 {
        Sound::Silent
    } else if let Some(ends) = audio.ends {
        Sound::Pcm { offsets: audio.offsets, ends }
    } else {
        let track = Track::new(source, audio.offsets, false)?;
        if track.rate() != about.rate {
            return Err(Error::BAD_VALUE);
        }
        Sound::Mp3(track)
    };
    Ok(Avi { about, media, pictures, track })
}

impl Avi {
    pub fn frame(&mut self, source: &mut Source, number: u32, packet: &mut Vec<u8>) -> Result<u32> {
        let offset = u64::from(self.pictures[number as usize]);
        let mut read = false;
        let mut picture = |source: &mut Source, before: u64, packet: &mut Vec<u8>| {
            if read || offset >= before {
                return Ok(());
            }
            source.seek(offset - 8);
            let mut chunk = [0; 8];
            source.exact(&mut chunk)?;
            let len = index::word(&chunk[4..]) as usize;
            if !matches!(&chunk[..4], b"00dc" | b"00db") || len < 4 {
                return Err(Error::BAD_VALUE);
            }
            if len > VIDEO_PACKET as usize - packet.len() {
                return Err(Error::TOO_BIG);
            }
            packet.try_reserve(len).map_err(|_| Error::NO_MEMORY)?;
            let at = packet.len();
            packet.resize(at + len, 0);
            source.exact(&mut packet[at..])?;
            if !packet[at..].starts_with(&[0xFF, 0xD8]) {
                return Err(Error::BAD_VALUE);
            }
            read = true;
            Ok(())
        };
        match &mut self.track {
            Sound::Silent => {}
            Sound::Mp3(track) => track.sound(source, self.about, number, LAME_DELAY, packet, &mut picture)?,
            Sound::Pcm { offsets, ends } => {
                let mut from = self.about.sample(number);
                let size = self.about.sound_bytes(number);
                packet.try_reserve(size).map_err(|_| Error::NO_MEMORY)?;
                packet.resize(size, 0);
                let mut to = 0;
                let mut block = ends.partition_point(|&end| u64::from(end) <= from);
                let mut samples = [0u8; 1024];
                while to < size && block < ends.len() {
                    let at = u64::from(offsets[block]);
                    picture(source, at, packet)?;
                    let start = if block == 0 { 0 } else { ends[block - 1] };
                    source.seek(at - 8);
                    let mut head = [0; 8];
                    source.exact(&mut head)?;
                    if &head[..4] != b"01wb" || index::word(&head[4..]) != ends[block] - start {
                        return Err(Error::BAD_VALUE);
                    }
                    source.seek(at + from - u64::from(start));
                    while to < size && from < u64::from(ends[block]) {
                        let n = samples.len().min((size - to) / 8).min((u64::from(ends[block]) - from) as usize);
                        source.exact(&mut samples[..n])?;
                        for &v in &samples[..n] {
                            let b = ((f32::from(v) - 128.0) / 128.0).to_le_bytes();
                            packet[to..to + 4].copy_from_slice(&b);
                            packet[to + 4..to + 8].copy_from_slice(&b);
                            to += 8;
                        }
                        from += n as u64;
                    }
                    block += 1;
                }
            }
        }
        picture(source, u64::MAX, packet)?;
        Ok(0)
    }
}
