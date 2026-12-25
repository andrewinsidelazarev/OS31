//! Служба pictures: картинка из файла — готовыми точками (`abi/picture.h`).
//!
//! | файл | что в нём |
//! |---|---|
//! | `source` | чтение файла по порядку |
//! | `fit` | подгонка под нужный размер и цвета экрана |
//! | `codes` | разряды и коды Хаффмана: общее у PNG, GIF и WebP |
//! | `jpeg`, `png`, `gif`, `bmp`, `webp`, `svg` | каждый разбирает свой вид файла |
//!
//! Файл мог сделать кто угодно, и разборщик чужих файлов — самое опасное место любой ОС. Поэтому он живёт в своей службе: сломает его
//! испорченная картинка — ядро запустит службу заново, а окна, стол и остальное этого не заметят.
#![no_std]

mod bmp;
mod codes;
mod fit;
mod gif;
mod jpeg;
mod png;
mod source;
mod svg;
mod webp;

use fit::{Fit, Picture, Wish};
use os::{
    Error, Message, Port, Request, Result,
    abi::*,
    alloc::{vec, vec::Vec},
    files::Files,
};
use source::Source;

os::program!(main);

struct Ready {
    client: u32,
    number: u32,
    picture: Picture,
}

/// Больше этого за один раз не понадобится ни одной честной картинке.
const MOST: usize = 32 << 20;

/// Память под `count` значений. Размер назвал чужой файл, поэтому «не хватило» — обычный ответ, а не конец службы.
fn room<T: Clone + Default>(count: usize) -> Result<Vec<T>> {
    if count > MOST / size_of::<T>() {
        return Err(Error::TOO_BIG);
    }
    let mut list = Vec::new();
    list.try_reserve_exact(count).map_err(|_| Error::TOO_BIG)?;
    list.resize(count, T::default());
    Ok(list)
}
/// Добавить в список, который растёт от чужого файла.
fn add<T>(list: &mut Vec<T>, item: T) -> Result {
    if list.len() == list.capacity() {
        list.try_reserve(1).map_err(|_| Error::TOO_BIG)?;
    }
    list.push(item);
    Ok(())
}

fn read(files: &Files, path: &str, wish: Wish) -> Result<Picture> {
    let mut source = Source::open(files, path)?;
    let mut fit = Fit::new(wish);
    let mut turn = 1;
    let head = source.look();
    let read = match head {
        _ if head.len() < 16 => Err(Error::BAD_VALUE),
        [0xFF, 0xD8, ..] => jpeg::read(&mut source, &mut fit, &mut turn),
        [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1A, b'\n', ..] => png::read(&mut source, &mut fit),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => webp::read(&mut source, &mut fit),
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => gif::read(&mut source, &mut fit),
        [b'B', b'M', ..] => bmp::read(&mut source, &mut fit),
        _ if svg::is(head) => svg::read(&mut source, &mut fit),
        _ => Err(Error::BAD_VALUE),
    };
    source.health()?; // диск вынули: это не вина картинки
    read?;
    fit.done().turned(turn)
}

fn open(files: &Files, shelf: &mut [Option<Ready>], last: &mut u32, request: Request, path: &[u8]) -> Result {
    let [size, how, under, _] = request.arg();
    let wish = Wish {
        width: (size & 0xFFFF) as usize,
        height: (size >> 16) as usize,
        cover: how == PICTURE_COVER,
        under: [(under >> 16) as u8, (under >> 8) as u8, under as u8],
    };
    let done = (|| {
        if !request.has_right("files") {
            return Err(Error::DENIED);
        }
        let path = core::str::from_utf8(path).map_err(|_| Error::BAD_VALUE)?;
        let one_side = (wish.width == 0) != (wish.height == 0);
        if path.is_empty() || request.in_size() > path.len() || how > PICTURE_COVER || one_side || wish.width > 4096 || wish.height > 4096 {
            return Err(Error::BAD_VALUE);
        }
        let place = shelf.iter_mut().find(|p| p.is_none()).ok_or(Error::FULL)?;
        *last = last.wrapping_add(1).max(1);
        let picture = read(files, path, wish)?;
        let told = [*last, (picture.width | picture.height << 16) as u32, (picture.source.0 | picture.source.1 << 16) as u32, u32::from(picture.clear)];
        *place = Some(Ready { client: request.client(), number: *last, picture });
        Ok(told)
    })();
    match done {
        Ok(told) => request.reply(0, told, &[]),
        Err(why) => request.refuse(why),
    }
}

fn answer(files: &Files, shelf: &mut [Option<Ready>], last: &mut u32, request: Request, data: &[u8]) -> Result {
    let [number, first, ..] = request.arg();
    if request.code() == PICTURE_OPEN {
        return open(files, shelf, last, request, data);
    }
    let mine = shelf.iter_mut().find(|p| p.as_ref().is_some_and(|p| p.client == request.client() && p.number == number));
    match (request.code(), mine) {
        (PICTURE_READ, Some(Some(ready))) if (first as usize) < ready.picture.height => {
            let (line, p) = (ready.picture.stride(), &ready.picture);
            let rows = (request.out_size() / line).min(p.height - first as usize);
            request.reply(0, [rows as u32, 0, 0, 0], &p.pixels[first as usize * line..][..rows * line])
        }
        (PICTURE_CLOSE, Some(place)) => {
            *place = None;
            request.reply(0, [0; 4], &[])
        }
        (PICTURE_READ | PICTURE_CLOSE, _) => request.refuse(Error::BAD_VALUE),
        _ => request.refuse(Error::NO_OPERATION),
    }
}

fn main() -> Result {
    let files = Files::open()?;
    let door = Port::serve("picture")?;
    let mut shelf: [Option<Ready>; PICTURE_LIMIT as usize] = Default::default();
    let mut last = 0;
    let mut path = vec![0; 1024];
    loop {
        match door.receive(&mut path, os::FOREVER) {
            Ok(Message::Request(request, data)) => match answer(&files, &mut shelf, &mut last, request, data) {
                Ok(()) | Err(Error::BAD_HANDLE) => {} // клиент не дождался и ушёл
                Err(why) => os::warn!("an answer was not sent: {why}"),
            },
            Ok(Message::Gone(client)) => shelf.iter_mut().filter(|p| p.as_ref().is_some_and(|p| p.client == client)).for_each(|p| *p = None),
            Ok(Message::Event(_)) => {}
            Err(why) => return Err(why),
        }
    }
}
