//! На локальном диске AVI и V31 используют общие со службой форматов
//! декодеры. Отдельный поток читает сжатые данные, пока предыдущий пакет
//! разбирается. Индекс и заголовки читаются с проверкой.
use os::{Call, Error, Mutex, Result, Service, abi::*, alloc::{sync::Arc, vec::Vec}, video::{About, Movie}};

#[path = "../../../formats/v31/src/blocks.rs"]
mod blocks;
#[path = "../../../formats/v31/src/film.rs"]
mod film;
#[path = "../../../formats/mp3/src/layer3.rs"]
mod layer3;
#[path = "../../../formats/mjpeg/src/index.rs"]
mod index;
#[path = "../../../formats/mjpeg/src/avi.rs"]
mod avi;
#[path = "../../../formats/common/track.rs"]
mod track;

pub enum Input {
    General(Movie),
    Local(Mutex<(film::Film, Source)>),
    Avi(Mutex<(avi::Avi, Source)>),
}

impl Input {
    pub fn open(path: &str) -> Result<Self> {
        if path.rsplit_once('.').is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("v31"))
            && let Ok(mut source) = Source::open(path)
            && let Ok(film) = film::open(&mut source)
        {
            source.start(32, source.length - (8 + u64::from(film.about.frames) * 8));
            return Ok(Self::Local(Mutex::new((film, source))));
        }
        if path.rsplit_once('.').is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("avi"))
            && let Ok(mut source) = Source::open(path)
            && let Ok(film) = avi::open(&mut source)
            && film.about.valid()
            && let Some((first, end)) = film.media
        {
            source.start(first, end);
            return Ok(Self::Avi(Mutex::new((film, source))));
        }
        Movie::open(path).map(Self::General)
    }

    pub fn buffered(&self) -> bool {
        match self {
            Self::General(_) => true,
            Self::Local(state) => state.lock().1.ready(),
            Self::Avi(state) => state.lock().1.ready(),
        }
    }

    pub fn about(&self) -> About {
        match self {
            Self::General(movie) => movie.about,
            Self::Local(state) => state.lock().0.about,
            Self::Avi(state) => state.lock().0.about,
        }
    }

    pub fn packet(&self, number: u32, bytes: &mut Vec<u8>, only: bool) -> Result<(usize, usize, u32)> {
        match self {
            Self::General(movie) => movie.packet(number, bytes, only)
                .map(|(sound, image, size)| (sound.len(), image.len(), size)),
            Self::Avi(state) => {
                let (film, source) = &mut *state.lock();
                if number >= film.about.frames { return Err(Error::BAD_VALUE) }
                bytes.clear();
                film.frame(source, number, bytes)?;
                let audio = film.about.sound_bytes(number);
                let len = bytes.len().checked_sub(audio).ok_or(Error::BAD_VALUE)?;
                Ok((audio, len, 0))
            }
            Self::Local(state) => {
                let (film, source) = &mut *state.lock();
                if number >= film.about.frames { return Err(Error::BAD_VALUE) }
                bytes.clear();
                let size = film.packet(source, number, bytes)?;
                let audio = film.about.sound_bytes(number);
                let len = bytes.len().checked_sub(audio).ok_or(Error::BAD_VALUE)?;
                Ok((audio, len, size))
            }
        }
    }
}

// Дескриптор принадлежит потоку чтения до завершения последнего запроса,
// в том числе если окно уже переключилось на другой ролик.
pub struct Source {
    files: Arc<Service>,
    reader: Option<crate::prefetch::Reader>,
    handle: u32,
    length: u64,
    pos: u64,
    buffer: Vec<u8>,
    base: u64,
    valid: usize,
}

impl Source {
    fn open(path: &str) -> Result<Self> {
        let files = Arc::new(Service::open("files")?);
        let buffer = os::codec::room(30 * 1024)?; // четыре порции Nemo по 15 секторов
        let [handle, lo, hi, _] = files.call(Call::new(FILES_OPEN).args([FILES_FOR_READ, 0, 0, 0]).send(path.as_bytes()))?.ret;
        Ok(Self { files, handle, length: u64::from(lo) | u64::from(hi) << 32,
                  pos: 0, buffer, base: 0, valid: 0, reader: None })
    }

    fn start(&mut self, first: u64, end: u64) {
        if first >= end || end > self.length { return }
        // Иначе каждые 30 КиБ начинаются и заканчиваются неполным
        // сектором и дважды требуют обращения к кэшу точного чтения.
        let aligned = first.next_multiple_of(512);
        if aligned < end {
            self.reader = crate::prefetch::Reader::start(self.files.clone(), self.handle, aligned, end).ok();
        }
    }
    fn ready(&self) -> bool { self.reader.as_ref().is_none_or(|r| r.ready()) }
    fn read(&mut self, to: &mut [u8]) -> usize {
        let n = self.length.saturating_sub(self.pos).min(to.len() as u64) as usize;
        if self.exact(&mut to[..n]).is_ok() { n } else { 0 }
    }

    fn live(&self) -> bool { false }
    fn size(&self) -> u64 { self.length }
    fn at(&self) -> u64 { self.pos }
    fn skip(&mut self, count: u64) { self.pos = self.pos.saturating_add(count) }
    fn seek(&mut self, at: u64) { self.pos = at }
    fn exact(&mut self, mut to: &mut [u8]) -> Result {
        if self.length.saturating_sub(self.pos) < to.len() as u64 { return Err(Error::BAD_VALUE) }
        while !to.is_empty() {
            if let Some(reader) = &self.reader {
                let n = reader.copy(self.pos, to);
                if n != 0 {
                    self.pos += n as u64;
                    to = &mut to[n..];
                    continue;
                }
            }
            if self.pos.wrapping_sub(self.base) >= self.valid as u64 {
                let args = [self.handle, self.pos as u32, (self.pos >> 32) as u32, FILES_READ_EXACT];
                let limit = self.reader.as_ref().map_or(self.buffer.len(), |r| r.direct_limit(self.pos, self.buffer.len()));
                self.valid = self.files.call(Call::new(FILES_READ).args(args).receive(&mut self.buffer[..limit]))?.size;
                if self.valid == 0 || self.valid > self.buffer.len() { return Err(Error::IO) }
                self.base = self.pos;
            }
            let at = (self.pos - self.base) as usize;
            let n = to.len().min(self.valid - at);
            to[..n].copy_from_slice(&self.buffer[at..at + n]);
            to = &mut to[n..];
            self.pos += n as u64;
        }
        Ok(())
    }
}

impl Drop for Source {
    fn drop(&mut self) {
        drop(self.reader.take());
        let _ = self.files.call(Call::new(FILES_CLOSE).args([self.handle, 0, 0, 0]));
    }
}
