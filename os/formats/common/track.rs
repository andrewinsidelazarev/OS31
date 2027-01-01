//! Дорожка MP3 фильма. Тот же декодер Layer III, что у песен. Индекс указывает
//! на начала кадров MP3, поэтому переменный битрейт не влияет на перемотку.
use super::{Source, layer3::{Decoder, Header}};
use os::{Error, Result, alloc::{boxed::Box, vec::Vec}, video::About};

pub struct Track {
    offsets: Vec<u32>,
    header: Header,
    decoder: Box<Decoder>,
    current: Option<usize>,
    block: Vec<f32>,
    /// У TGV звук лежит отдельно. Берём сразу несколько секунд, чтобы не гонять диск туда и обратно на каждом кадре.
    separate: bool,
    start: u64,
    cache: Vec<u8>,
}

impl Track {
    pub fn new(source: &mut Source, offsets: Vec<u32>, separate: bool) -> Result<Self> {
        source.seek(u64::from(*offsets.first().ok_or(Error::BAD_VALUE)?));
        let mut four = [0; 4];
        source.exact(&mut four)?;
        let header = Header::read(&four).ok_or(Error::BAD_VALUE)?;
        Ok(Self {
            offsets, header, decoder: Box::new(Decoder::new()), current: None, block: Vec::new(),
            separate, start: 0, cache: Vec::new(),
        })
    }

    pub fn rate(&self) -> u32 {
        self.header.rate()
    }

    fn decode(&mut self, source: &mut Source, number: usize) -> Result {
        let offset = u64::from(self.offsets[number]);
        let mut bytes = [0; 2048];
        let data = if self.separate {
            if offset < self.start || offset + 2048 > self.start + self.cache.len() as u64 {
                self.start = offset;
                self.cache.resize(32768, 0);
                source.seek(offset);
                let got = source.read(&mut self.cache);
                self.cache.truncate(got);
            }
            &self.cache[(offset - self.start) as usize..]
        } else {
            // FTViewConvert пишет один MP3-кадр в каждый звуковой чанк AVI.
            source.seek(offset.checked_sub(8).ok_or(Error::BAD_VALUE)?);
            let mut chunk = [0; 8];
            source.exact(&mut chunk)?;
            let len = u32::from_le_bytes(chunk[4..].try_into().unwrap()) as usize;
            if &chunk[..4] != b"01wb" || len > bytes.len() {
                return Err(Error::BAD_VALUE);
            }
            source.exact(&mut bytes[..len])?;
            &bytes[..len]
        };
        let head = Header::read(data).filter(|head| self.header.same(head)).ok_or(Error::BAD_VALUE)?;
        if !self.separate && head.size() != data.len() {
            return Err(Error::BAD_VALUE);
        }
        let frame = data.get(..head.size()).ok_or(Error::BAD_VALUE)?;
        self.block.clear();
        // В начале после перехода декодер ещё набирает запас прошлых байтов.
        self.decoder.frame(&head, frame, &mut self.block);
        self.current = Some(number);
        Ok(())
    }

    /// Отсчёты одного видеокадра. На границе кадров кусок уже декодирован и лежит в block.
    /// У AVI и звук, и картинка перемежаются: забираем картинку по пути, пока диск рядом.
    pub fn sound(&mut self, source: &mut Source, about: About, number: u32, delay: u64, packet: &mut Vec<u8>,
                 mut image: impl FnMut(&mut Source, u64, &mut Vec<u8>) -> Result) -> Result {
        let size = about.sound_bytes(number);
        packet.resize(size, 0);
        let mut sample = about.sample(number) + delay;
        let step = self.header.frames() as u64;
        let channels = self.header.channels();
        let mut done = 0;
        while done < size {
            if sample / step >= self.offsets.len() as u64 {
                break; // дорожка короче фильма
            }
            let at = (sample / step) as usize;
            if self.current != Some(at) {
                let first = if self.current == at.checked_sub(1) {
                    at
                } else {
                    self.decoder.forget();
                    at.saturating_sub(12)
                };
                for index in first..=at {
                    image(source, u64::from(self.offsets[index]), packet)?;
                    self.decode(source, index)?;
                }
            }
            let count = ((step - sample % step) as usize).min((size - done) / 8);
            let from = (sample % step) as usize * channels;
            let block = &self.block[from..from + count * channels];
            let out = &mut packet[done..done + count * 8];
            if channels == 2 {
                out.copy_from_slice(os::bytes_of(block));
            } else {
                for (pair, one) in out.chunks_exact_mut(8).zip(block) {
                    pair[..4].copy_from_slice(&one.to_le_bytes());
                    pair[4..].copy_from_slice(&one.to_le_bytes());
                }
            }
            done += count * 8;
            sample += count as u64;
        }
        Ok(())
    }
}
