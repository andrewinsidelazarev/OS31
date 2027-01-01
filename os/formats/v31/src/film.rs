//! Один декодер для службы форматов, прямого чтения и потока.
use super::{Source, blocks, layer3};
use os::{Error, Result, abi::VIDEO_HEADER, alloc::{boxed::Box, vec::Vec}, video::About};

const DELAY: u64 = 1105;
const SAMPLES: u64 = 2000;
const FRAME: u64 = 1152;
const MP3: usize = 384; // MPEG-1 Layer III, 48 кГц, 128 кбит/с

fn half(data: &[u8], at: usize) -> u16 {
    u16::from_le_bytes(data[at..at + 2].try_into().unwrap())
}
fn word(data: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(data[at..at + 4].try_into().unwrap())
}
fn long(data: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(data[at..at + 8].try_into().unwrap())
}

/// Сколько полных кадров MP3 уже пришло к началу видеокадра.
fn blocks(number: u32) -> u64 {
    if number == 0 { 0 } else { (u64::from(number) * SAMPLES + DELAY).div_ceil(FRAME) }
}

pub struct Film {
    pub about: About,
    index: u64,
    next: u32,
    picture: blocks::Picture,
    decoder: Option<Box<layer3::Decoder>>,
    samples: Vec<f32>,
}

pub fn open(source: &mut Source) -> Result<Film> {
    let mut head = [0; VIDEO_HEADER as usize];
    source.exact(&mut head)?;
    let (width, height) = (half(&head, 8), half(&head, 10));
    let (frames, rate, delay, index) = (word(&head, 12), word(&head, 16), half(&head, 20), long(&head, 24));
    if !head.starts_with(b"V31\x1a") || half(&head, 4) != 1 || half(&head, 6) != 24 || &head[22..24] != b"B4"
        || !(4..=512).contains(&width) || !(4..=384).contains(&height) || (width | height) % 4 != 0 || frames == 0
        || !matches!((rate, delay), (0, 0) | (48000, 1105)) {
        return Err(Error::BAD_VALUE);
    }
    if !source.live() && (index < 32 + 16 * u64::from(frames)
        || index.checked_add(8 + 8 * u64::from(frames)) != Some(source.size())) {
        return Err(Error::NOT_FOUND);
    }
    Ok(Film {
        about: About { frames, ticks: 24, scale: 1, rate }, index, next: 0,
        picture: blocks::Picture::new(width, height)?, samples: Vec::new(),
        decoder: (rate != 0).then(|| Box::new(layer3::Decoder::new())),
    })
}

struct Packet {
    image: usize,
    sound: usize,
}

impl Film {
    fn locate(&self, source: &mut Source, number: u32) -> Result {
        if source.live() {
            return Err(Error::NO_OPERATION);
        }
        let mut data = [0; 8];
        source.seek(self.index);
        source.exact(&mut data)?;
        if !data.starts_with(b"IX31") || word(&data, 4) != self.about.frames {
            return Err(Error::NOT_FOUND);
        }
        source.seek(self.index + 8 + u64::from(number) * 8);
        source.exact(&mut data)?;
        let at = long(&data, 0);
        if !(32..=self.index - 16).contains(&at) {
            return Err(Error::BAD_VALUE);
        }
        source.seek(at);
        Ok(())
    }

    fn header(&self, source: &mut Source, number: u32) -> Result<Packet> {
        let mut head = [0; 16];
        source.exact(&mut head)?;
        let image = word(&head, 8) as usize;
        let sound = half(&head, 12) as usize;
        let back = u32::from(half(&head, 14));
        let expected = if self.decoder.is_some() { (blocks(number + 1) - blocks(number)) as usize * MP3 } else { 0 };
        if !head.starts_with(b"FR31") || word(&head, 4) != number || back != number % 24
            || image == 0 && back == 0 || image > self.picture.limit() || sound != expected {
            return Err(Error::BAD_VALUE);
        }
        if !source.live() {
            let end = source.at().checked_add((image + sound) as u64).ok_or(Error::BAD_VALUE)?;
            if end > self.index || (end == self.index) != (number + 1 == self.about.frames) {
                return Err(Error::BAD_VALUE);
            }
        }
        Ok(Packet { image, sound })
    }
}

impl Film {
    pub fn packet(&mut self, source: &mut Source, number: u32, packet: &mut Vec<u8>) -> Result<u32> {
        // При переходе двух предыдущих видеокадров хватает для восстановления фильтров MP3.
        // В V31 кадры Layer III независимы (reservoir=0).
        let key = number - number % 24;
        let mut audio_from = number;
        if number != self.next {
            if self.decoder.is_some() {
                audio_from = number.saturating_sub(2);
            }
            self.next = key.min(audio_from);
            self.locate(source, self.next)?;
            self.samples.clear();
            if let Some(decoder) = &mut self.decoder {
                decoder.forget();
            }
        }
        let base = blocks(audio_from) * FRAME - (self.samples.len() / 2) as u64;
        for at in self.next..=number {
            let part = self.header(source, at)?;
            if at < audio_from {
                source.skip(part.sound as u64);
            } else if let Some(decoder) = &mut self.decoder {
                let mut data = [0; MP3];
                let stereo48 = layer3::Header::read(&[0xFF, 0xFB, 0x94, 0]).unwrap();
                for _ in 0..part.sound / MP3 {
                    source.exact(&mut data)?;
                    let header = layer3::Header::read(&data).ok_or(Error::BAD_VALUE)?;
                    if !header.same(&stereo48) || header.size() != MP3
                        || !decoder.frame(&header, &data, &mut self.samples) {
                        return Err(Error::BAD_VALUE);
                    }
                }
            }
            if at < key {
                source.skip(part.image as u64);
            } else {
                self.picture.update(source, part.image, at == key)?;
            }
        }
        packet.try_reserve(self.picture.pixels.len() * 4 + self.about.sound_bytes(number)).map_err(|_| Error::NO_MEMORY)?;
        if self.decoder.is_some() {
            let from = (self.about.sample(number) + DELAY - base) as usize * 2;
            let end = from + SAMPLES as usize * 2;
            packet.extend_from_slice(os::bytes_of(self.samples.get(from..end).ok_or(Error::BAD_VALUE)?));
            self.samples.drain(..end);
        }
        packet.extend_from_slice(os::bytes_of(&self.picture.pixels));
        self.next = number + 1;
        Ok(self.picture.size())
    }
}
