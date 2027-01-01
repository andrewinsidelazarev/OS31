//! Кадры и звук по номеру кадра (`abi/video.h`). Источник — модуль формата на диске.
use crate::{Call, Error, Result, Service, abi::*};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct About {
    pub frames: u32,
    /// За scale секунд сменится ticks кадров.
    pub ticks: u32,
    pub scale: u32,
    /// Отсчётов в секунду на канал, ноль у немого фильма.
    pub rate: u32,
}
impl About {
    pub fn valid(self) -> bool {
        self.frames > 0 && (1..=65535).contains(&self.scale) && (self.scale..=65535.min(120 * self.scale)).contains(&self.ticks)
            && (self.rate == 0 || (4000..=192000).contains(&self.rate) && self.sample(1) < u64::from(AUDIO_WRITE_LIMIT / 8))
    }
    /// Начало кадра в звуке. Округляем общее время, иначе на 44 100 Гц при 24 кадрах/с каждый раз терялось бы пол-отсчёта.
    pub fn sample(self, frame: u32) -> u64 {
        self.units(frame, self.rate)
    }
    pub fn units(self, frame: u32, per_second: u32) -> u64 {
        let time = u64::from(frame) * u64::from(self.scale);
        let ticks = u64::from(self.ticks);
        time / ticks * u64::from(per_second) + time % ticks * u64::from(per_second) / ticks
    }
    pub fn sound_bytes(self, frame: u32) -> usize {
        (self.sample(frame + 1) - self.sample(frame)) as usize * 8
    }
}

pub struct Movie {
    service: Service,
    number: u32,
    pub about: About,
}
impl Movie {
    pub fn open(path: &str) -> Result<Self> {
        Self::begin(VIDEO_OPEN, path.as_bytes())
    }
    /// Заголовок V31. Читать с нуля, а оставшиеся байты подавать вызовами feed из другого потока.
    pub fn stream(header: &[u8; VIDEO_HEADER as usize]) -> Result<Self> {
        Self::begin(VIDEO_STREAM, header)
    }
    fn begin(code: u32, data: &[u8]) -> Result<Self> {
        let service = Service::open("video")?;
        let [number, frames, fps, rate] = service.call(Call::new(code).send(data))?.ret;
        Ok(Movie { service, number, about: About { frames, ticks: fps & 65535, scale: fps >> 16, rate } })
    }
    /// До 32 КБ за раз, пустой кусок — конец. Если буфер полон, вызов ждёт читателя.
    pub fn feed(&self, bytes: &[u8]) -> Result {
        self.service.call(Call::new(VIDEO_FEED).args([self.number, 0, 0, 0]).send(bytes)).map(drop)
    }
    /// Звук для AUDIO_WRITE и файл картинки для Picture::from_data. Буфер один на весь показ.
    pub fn read<'a>(&self, frame: u32, buffer: &'a mut [u8]) -> Result<(&'a [u8], &'a [u8], u32)> {
        self.packet(frame, buffer, false)
    }
    /// При коротком запасе звука не копировать картинку между процессами. Старые службы
    /// могли вернуть картинку в любом случае, поэтому и им оставляем полный буфер.
    pub fn packet<'a>(&self, frame: u32, buffer: &'a mut [u8], sound_only: bool) -> Result<(&'a [u8], &'a [u8], u32)> {
        let answer = self.service.call(Call::new(VIDEO_READ).args([self.number, frame, u32::from(sound_only), 0]).receive(buffer))?;
        let [audio, image, ..] = answer.ret;
        let size = (audio as usize).checked_add(image as usize).ok_or(Error::BAD_VALUE)?;
        let packet = buffer.get(..size).ok_or(Error::BAD_VALUE)?;
        let (audio, image) = packet.split_at(audio as usize);
        Ok((audio, image, answer.ret[2]))
    }
}
impl Drop for Movie {
    fn drop(&mut self) {
        let _ = self.service.call(Call::new(VIDEO_CLOSE).args([self.number, 0, 0, 0]));
    }
}
