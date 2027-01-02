//! Картинки страницы: из файла — в точки экрана.
//!
//! Страница говорит, какая картинка и какого размера ей нужна, а разбирает JPEG, PNG и WebP служба ОС `picture`. Большая картинка — это
//! секунды, поэтому просит её отдельный поток, а страница тем временем живёт.
//!
//! ВТОРОЙ РАЗ ТУ ЖЕ РАБОТУ НЕ ДЕЛАЕМ. Готовые точки кладём на диск (`cache::keep_dots`), и когда картинка снова понадобится такого же размера —
//! страницу открыли ещё раз или память пришлось отдать, — читаем их оттуда. Пишем в последнюю очередь: сначала показать, потом хранить.
//!
//! picture 1.4 пишет RGB565 и маску прозрачности прямо в общий блок пула.
//! Для прежней службы сохраняется совместимый расчёт по чёрному и белому фону.
use os::{
    Error, Result,
    alloc::{
        sync::{Arc, Weak},
        vec::Vec,
    },
    picture::Picture,
    worker::Worker,
};
use web::{
    paint::{image::Wish, ink::Dots, pool::{Pool,Block}, serial},
    pictures::File,
};

type Target = (Pool, Option<Block<u16>>);
enum Job {
    Draw { round: u32, wish: Wish, file: File, target: Target },
    /// Положить готовое на диск. Держит картинку страница, а мы только помним о ней: не нужна странице — не нужна и нам.
    Keep(u64, Weak<Dots>),
}
pub struct Done {
    /// Для какой по счёту страницы это делалось: номера картинок у страниц свои.
    pub round: u32,
    pub wish: Wish,
    pub dots: Option<Arc<Dots>>,
    pub retry: bool,
    /// Под каким номером лежит файл этой картинки, если готовое стоит положить рядом. 0 — не стоит.
    pub keep: u64,
}
static WORK: Worker<Job, Done> = Worker::new();

pub fn start() -> Result {
    WORK.start(|job, tell| {
        let (round, wish, file, (pool, recycled)) = match job {
            Job::Draw { round, wish, file, target } => (round, wish, file, target),
            Job::Keep(number, dots) => return crate::cache::keep_dots(number, &dots),
        };
        let retry = core::cell::Cell::new(false);
        let draw = |file: &[u8], mut spare: Option<Block<u16>>| {
            let planned = wish.for_file(file);
            // Такой размер определяется самим файлом и пределом пула, а не
            // случайным остатком памяти. При возврате читаем его с карты.
            let mut size = planned.preferred(crate::engine::room());
            if let Some(ref block) = spare {
                if size.width as usize * size.height as usize != block.len() { spare = None }
            }
            // Память занята временно во время рисования или работы JS. Не помечаем
            // картинку как битую из-за одного неудачного замера между двумя полосами.
            // Дать рисованию освободить временные буферы до уменьшения.
            let mut waits = 0;
            loop {
                match unpack(file, size, &pool, spare.take()) {
                    Ok(dots) => {
                        if size != wish {
                            os::info!("picture scaled: {}x{} to {}x{}, {} KB free", wish.width, wish.height, size.width, size.height, crate::engine::room() >> 10);
                        }
                        retry.set(size != planned);
                        return Some(dots);
                    }
                    Err(Error::NO_MEMORY) if size == planned && waits < 3 && size.need(false) > 1 << 20 => {
                        waits += 1;
                        os::sleep(core::time::Duration::from_millis(100));
                    }
                    Err(Error::NO_MEMORY) if let Some(less) = size.half() => size = less,
                    Err(why) => {
                        // Повторит сама страница, не задерживая соседние заявки.
                        retry.set(matches!(why, Error::NO_MEMORY | Error::BUSY));
                        os::warn!("a picture {}x{} is not shown: {:?}", wish.width, wish.height, why);
                        return None;
                    }
                }
            }
        };
        let ready = |number, size: Wish| {
            let bytes = size.width as usize * size.height as usize * 2 + size.mask_bytes();
            let room = crate::engine::room();
            if room < bytes + js::LAST || size.preferred(room) != size { return None }
            crate::cache::dots(&pool, number, size.width, size.height)
        };
        let mut expected = wish;
        let (dots, keep) = match &file {
            File::Here(file) => (draw(file, recycled), 0),
            File::Section(read) => (read().and_then(|bytes| draw(&bytes, recycled)), 0),
            File::Kept(number) => match ready(*number, wish) {
                Some(dots) => (Some(dots), 0),
                None => match crate::cache::body(*number) {
                    None => (None, 0),
                    Some(bytes) => {
                        expected = wish.for_file(&bytes);
                        match (expected != wish).then(|| ready(*number, expected)).flatten() {
                            Some(dots) => (Some(dots), 0),
                            None => (draw(&bytes, recycled), *number),
                        }
                    }
                }
            },
        };
        // Уменьшенную из-за нехватки памяти не храним: в другой раз место может найтись.
        let keep = if dots.as_ref().is_some_and(|dots| dots.width == expected.width as usize && dots.height == expected.height as usize) { keep } else { 0 };
        if wish.need(false) >= 128 << 10 && let Some(d) = &dots {
            os::info!("raster {}x{} got {}x{} bytes {}",wish.width,wish.height,d.width,d.height,d.bytes());
        }
        let dots = dots.map(|mut d| {
            d.serial = d.raster_mark();
            Arc::new(d)
        });
        tell(Done { round, wish, dots, keep, retry: retry.get() });
        crate::engine::BELL.ring();
    })
}
pub fn give(round: u32, wish: Wish, file: File, target: Target) {
    WORK.give(Job::Draw { round, wish, file, target });
}
/// Положить готовую картинку на диск, когда дойдут руки.
pub fn keep(number: u64, dots: &Arc<Dots>) {
    WORK.give(Job::Keep(number, Arc::downgrade(dots)));
}
pub fn take() -> Vec<Done> {
    WORK.take()
}
fn unpack(file: &[u8], wish: Wish, pool: &Pool, spare: Option<Block<u16>>) -> Result<Dots> {
    let (wide, high) = (wish.width as i32, wish.height as i32);
    let count = wish.width as usize * wish.height as usize;
    let mut spare = spare;
    let webp = file.starts_with(b"RIFF") && file.get(8..12) == Some(b"WEBP");
    let png = file.starts_with(b"\x89PNG\r\n\x1a\n");
    if webp || png {
        let mask = wish.mask_bytes();
        let wanted = count * 2 + mask;
        let reserve = if wanted >= 80 << 10 { 3 * js::LAST } else { js::LAST + (16 << 10) };
        drop(spare.take());
        if crate::engine::room() < wanted + reserve { return Err(Error::NO_MEMORY) }
        let words = count + mask.div_ceil(2);
        let mut dots = pool.block::<u16>(words).ok_or(Error::NO_MEMORY)?;
        dots.fill_zero(words);
        let started = os::clock_us();
        let bits = if mask == count { 8 } else { 4 };
        match Picture::alpha_into(file,wide,high,bits,os::bytes_of_mut(&mut dots)) {
            Ok((clear,torn)) => {
                // У непрозрачного рисунка маска не нужна ни при прокрутке,
                // ни в кэше. Не пытаемся перемещать блок на пике памяти.
                if !clear { dots.truncate(count) }
                if torn { os::warn!("partial raster {}x{}",wide,high); }
                if wanted >= 128 << 10 {
                    os::info!("direct RGB+A{} {}x{} {} ms",bits,wide,high,(os::clock_us()-started)/1000);
                }
                return Ok(Dots {serial:serial(),width:wide as usize,height:high as usize,stride:wide as usize,dots,solid:None})
            }
            Err(Error::NO_OPERATION) => (),
            Err(e) => return Err(e),
        }
    }
    let take = |under| match Picture::from_data(file, wide, high, true, under) {
        Ok(picture) if (picture.width, picture.height) != (wide, high) => Err(Error::BAD_VALUE),
        done => done,
    };
    // Места должно хватить с запасом: лучше не показать картинку, чем уронить программу.
    crate::engine::spare(if spare.is_some() { count * 2 } else { wish.need(false) })?;
    let mut dots = spare.map(Block::recycle).or_else(|| pool.block::<u16>(count)).ok_or(Error::NO_MEMORY)?;
    let black = take(0)?;
    for dot in points(&black) { dots.push(dot) }
    let clear = black.clear;
    drop(black);
    let mut solid = None;
    if clear {
        let mask = wish.mask_bytes();
        crate::engine::spare(count * 2 + mask)?;
        let white = take(0xFF_FFFF)?;
        let mut parts = pool.block::<u8>(mask).ok_or(Error::NO_MEMORY)?;
        for (i,(dot, bright)) in dots.iter_mut().zip(points(&white)).enumerate() {
            // Зелёного у точки больше всего битов — шесть: по нему и считаем.
            let gone = u32::from(bright >> 5 & 63).saturating_sub(u32::from(*dot >> 5 & 63));
            let part = 63 - gone.min(63);
            // На чёрном прозрачная точка темнее, чем в файле: возвращаем ей её цвет.
            if part != 0 && part != 63 {
                let own = |value: u16, most: u32| (u32::from(value) * 63 / part).min(most) as u16;
                *dot = own(*dot >> 11, 31) << 11 | own(*dot >> 5 & 63, 63) << 5 | own(*dot & 31, 31);
            }
            if mask == count {
                parts.push((part * 255 / 63) as u8);
            } else {
                let a = ((part * 15 + 31) / 63) as u8;
                if i & 1 == 0 { parts.push(a) } else { parts[i/2] |= a << 4 }
            }
        }
        solid = Some(parts);
    }
    let (width, height) = (wish.width as usize, wish.height as usize);
    Ok(Dots { serial: serial(), width, height, stride: width, dots, solid })
}
/// Точки без добавок в конце строк.
fn points(picture: &Picture) -> impl Iterator<Item = u16> {
    let row = picture.width as usize * 2;
    picture.pixels.chunks_exact(picture.stride()).flat_map(move |line| line[..row].as_chunks::<2>().0).map(|two| u16::from_le_bytes(*two))
}
