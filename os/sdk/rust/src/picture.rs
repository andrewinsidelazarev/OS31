//! Картинки из файлов: JPEG, PNG, WebP, GIF, BMP, SVG — готовыми точками экрана. Нужны `needs picture 1.0` и `right files`.
use crate::{Call, Result, Service, abi::*};
use alloc::{vec, vec::Vec};
use core::time::Duration;

pub struct Picture {
    pub width: i32,
    pub height: i32,
    /// Точки RGB565, строка за строкой, каждая дополнена до четырёх байтов: `stride` байтов на строку.
    pub pixels: Vec<u8>,
    /// В картинке есть прозрачное: сквозь него виден цвет `under`.
    pub clear: bool,
}
impl Picture {
    /// Прочитать картинку и заполнить ею `width` × `height`, лишнее обрезать поровну. Большая фотография — это секунды: звать из
    /// отдельного потока. `BAD_VALUE` — это не картинка или она испорчена.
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
    fn read(path: &str, width: i32, height: i32, how: u32, under: u32) -> Result<Picture> {
        let service = Service::open("picture")?;
        let call = Call::new(PICTURE_OPEN).args([width as u32 | (height as u32) << 16, how, under, 0]).send(path.as_bytes());
        let [number, size, _, clear] = service.call(call.timeout(Duration::from_secs(120)))?.ret;
        let mut picture = Picture { width: (size & 0xFFFF) as i32, height: (size >> 16) as i32, pixels: Vec::new(), clear: clear != 0 };
        let stride = picture.stride();
        picture.pixels = vec![0; stride * picture.height as usize];
        let mut done = 0;
        for rows in picture.pixels.chunks_mut(32768 / stride * stride) {
            let answer = service.call(Call::new(PICTURE_READ).args([number, done, 0, 0]).receive(rows))?;
            done += answer.ret[0];
        }
        service.call(Call::new(PICTURE_CLOSE).args([number, 0, 0, 0]))?;
        Ok(picture)
    }
}
