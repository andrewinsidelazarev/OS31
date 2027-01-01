//! Картинки из файлов — готовыми точками экрана: JPEG, PNG, WebP, GIF, BMP, SVG и всё, для чего на дисках есть модуль формата.
//! Нужны `needs picture 1.2` и `right files`; для картинки из памяти (`from_data`) права не нужны.
use crate::{Call, Error, Result, Service, abi::*};
use alloc::vec::Vec;
use core::time::Duration;

/// Столько миллисекунд модуль ничего не читает — значит, разбирает картинку. Меньше бывает и между двумя кусками файла.
const THINKS: u32 = 700;
/// Какую долю файла, который сейчас открывают [`Picture::inside`] или [`Picture::cover`], служба уже прочитала, в процентах. Спрашивают из
/// другого потока: тот ещё ждёт картинку. Второе — файл прочитан весь, и теперь модуль его разбирает. Не открываем — `None`.
/// Нужно `needs picture 1.3`.
pub fn share(path: &str) -> Option<(u32, bool)> {
    let answer = Service::open("picture").ok()?.call(Call::new(PICTURE_SHARE).send(path.as_bytes()).timeout(Duration::from_millis(50))).ok()?;
    Some((answer.ret[0].min(1000) / 10, answer.ret[1] > THINKS))
}

pub struct Picture {
    pub width: i32,
    pub height: i32,
    /// Точки RGB565, строка за строкой, каждая дополнена до четырёх байтов: `stride` байтов на строку.
    pub pixels: Vec<u8>,
    /// В картинке есть прозрачное: сквозь него виден цвет `under`.
    pub clear: bool,
    /// Файл оборван или испорчен: это только часть картинки.
    pub torn: bool,
    /// Сколько точек было в файле: ширина и высота.
    pub source: (i32, i32),
}
impl Picture {
    /// Место под картинку, точки пока чёрные. Памяти может не хватить — экранная картинка занимает почти два мегабайта, — и это отказ
    /// `NO_MEMORY`, а не повод упасть.
    pub fn empty(width: i32, height: i32, clear: bool, source: (i32, i32)) -> Result<Picture> {
        let mut picture = Picture { width, height, pixels: Vec::new(), clear, torn: false, source };
        let size = picture.stride() * height as usize;
        picture.pixels.try_reserve_exact(size).map_err(|_| Error::NO_MEMORY)?;
        crate::spare(size)?;
        picture.pixels.resize(size, 0);
        Ok(picture)
    }
    /// Прочитать картинку и заполнить ею `width` × `height`, лишнее обрезать поровну. Большая фотография — это секунды: звать из
    /// отдельного потока. `BAD_VALUE` — это не картинка или она испорчена; `NO_MEMORY` и `TOO_BIG` — не хватило памяти нам или модулю.
    pub fn cover(path: &str, width: i32, height: i32, under: u32) -> Result<Picture> {
        Self::read(path, width, height, PICTURE_COVER, under)
    }
    /// Прочитать картинку целиком так, чтобы она поместилась в `width` × `height`. Маленькая остаётся маленькой, кроме SVG.
    pub fn inside(path: &str, width: i32, height: i32, under: u32) -> Result<Picture> {
        Self::read(path, width, height, PICTURE_INSIDE, under)
    }
    pub fn stride(&self) -> usize {
        (self.width as usize * 2).next_multiple_of(4)
    }
    /// То же, но картинка не на диске, а в памяти: `data` — файл целиком. `cover` — заполнить всё место, иначе поместить целиком.
    /// Право `files` не нужно: так картинки открывает браузер.
    pub fn from_data(data: &[u8], width: i32, height: i32, cover: bool, under: u32) -> Result<Picture> {
        Self::take(PICTURE_DATA, data, width, height, if cover { PICTURE_COVER } else { PICTURE_INSIDE }, under)
    }
    /// Заполнить весь размер за один проход. Сначала RGB565 без выравнивания и умножения на альфу,
    /// далее непрозрачность A8 или A4 (младшая половина первой, непрерывно через границы строк).
    /// Ответ — (есть прозрачность, файл оборван). Старая служба или модуль без маски вернёт NO_OPERATION.
    pub fn alpha_into(data: &[u8], width: i32, height: i32, bits: u32, target: &mut [u8]) -> Result<(bool, bool)> {
        if !(1..=4096).contains(&width) || !(1..=4096).contains(&height) || !matches!(bits, 4 | 8) {
            return Err(Error::BAD_VALUE);
        }
        let count = width as usize * height as usize;
        let bytes = 2 * count + if bits == 4 { count.div_ceil(2) } else { count };
        let target = target.get_mut(..bytes).ok_or(Error::TOO_BIG)?;
        let dimensions = width as u32 | (height as u32) << 16;
        let call = Call::new(PICTURE_DATA_ALPHA).args([dimensions, PICTURE_COVER, 0, bits]).send(data).receive(target);
        let [id, size, _, marks] = Service::open("picture")?.call(call.timeout(Duration::from_secs(120)))?.ret;
        if id != 0 || size != dimensions {
            return Err(Error::BAD_VALUE);
        }
        Ok((marks & 1 != 0, marks & 2 != 0))
    }
    /// Скруглить углы готовой картинки: точка угла тем ближе к цвету `rim`, чем меньше её осталось внутри круга. Долю считаем по сетке 4 × 4.
    pub fn round(&mut self, radius: i32, rim: u32) {
        let (width, height, line) = (self.width, self.height, self.stride());
        let rim = [rim >> 19 & 31, rim >> 10 & 63, rim >> 3 & 31];
        for y in 0..radius {
            for x in 0..radius {
                let inside = (0..16).filter(|dot| {
                    // Расстояние до центра круга в восьмых долях точки.
                    let (dx, dy) = (radius * 8 - (x * 8 + dot % 4 * 2 + 1), radius * 8 - (y * 8 + dot / 4 * 2 + 1));
                    dx * dx + dy * dy <= radius * radius * 64
                });
                let part = inside.count() as u32;
                for (x, y) in [(x, y), (width - 1 - x, y), (x, height - 1 - y), (width - 1 - x, height - 1 - y)] {
                    let at = y as usize * line + x as usize * 2;
                    let Some(bytes) = self.pixels.get_mut(at..at + 2) else { continue };
                    let dot = u32::from(u16::from_le_bytes([bytes[0], bytes[1]]));
                    let mix = |own: u32, rim: u32| (own * part + rim * (16 - part) + 8) / 16;
                    let dot = mix(dot >> 11, rim[0]) << 11 | mix(dot >> 5 & 63, rim[1]) << 5 | mix(dot & 31, rim[2]);
                    bytes.copy_from_slice(&(dot as u16).to_le_bytes());
                }
            }
        }
    }
    fn read(path: &str, width: i32, height: i32, how: u32, under: u32) -> Result<Picture> {
        Self::take(PICTURE_OPEN, path.as_bytes(), width, height, how, under)
    }
    fn take(code: u32, what: &[u8], width: i32, height: i32, how: u32, under: u32) -> Result<Picture> {
        if width <= 0 || height <= 0 {
            return Err(Error::BAD_VALUE);
        }
        // Место берём сразу, под самую большую картинку, какая может выйти: служба кладёт строки прямо в него, и второй копии
        // нет ни у неё, ни у модуля формата. Вышла меньше — лишнее тут же возвращается ядру.
        let mut picture = Picture::empty(width, height, false, (0, 0))?;
        let call = Call::new(code).args([width as u32 | (height as u32) << 16, how, under, 0]).send(what).receive(&mut picture.pixels);
        let [_, size, source, marks] = Service::open("picture")?.call(call.timeout(Duration::from_secs(120)))?.ret;
        let pair = |both: u32| ((both & 0xFFFF) as i32, (both >> 16) as i32);
        ((picture.width, picture.height), picture.source, picture.clear) = (pair(size), pair(source), marks & 1 != 0);
        picture.torn = marks & 2 != 0;
        picture.pixels.truncate(picture.stride() * picture.height as usize);
        picture.pixels.shrink_to_fit();
        Ok(picture)
    }
}
