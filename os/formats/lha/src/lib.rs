//! Модуль формата LHA (`abi/codec.h`): программа без единого права. Байты архива ей выдаёт служба formats, распакованные файлы она отдаёт ей
//! же. Вся связь со службой — в `os::codec`, разбор самого LHA — в `lha.rs`, а здесь одно соединено с другим.
#![no_std]

#[path = "../../common/letters.rs"]
#[allow(dead_code)]
mod letters;
mod lha;
#[path = "../../common/names.rs"]
mod names;

use lha::{Head, Time};
use os::{
    Error, Result,
    abi::{ARCHIVE_FOLDER, ARCHIVE_UNKNOWN},
    alloc::vec::Vec,
    codec::{Archive, Job, List, Piece, Source, When, add},
};

os::program!(main);

fn main() -> Result {
    os::codec::archives(open)
}

/// Открытый архив: где заголовок каждого файла.
struct Lha {
    places: Vec<u64>,
}

/// Способы, которые знает `lha.rs`.
fn known(head: &Head) -> bool {
    matches!(&head.method, b"-lh0-" | b"-lz4-" | b"-lh1-" | b"-lh4-" | b"-lh5-" | b"-lh6-" | b"-lh7-" | b"-lhd-")
}

fn open(_: &Job, source: &mut Source, list: &mut List) -> Result<Lha> {
    let mut places = Vec::new();
    loop {
        let at = source.at();
        let head = match lha::head(|to| source.read(to)) {
            Ok(Some(head)) => head,
            Ok(None) => break,
            // Хвост испорчен, а начало цело: показываем то, что прочли. Так бывает с архивами, которые дописывали на дискете.
            Err(Error::BAD_VALUE) if !places.is_empty() => break,
            Err(why) => return Err(why),
        };
        source.health()?;
        let name = head.wide.clone().unwrap_or_else(|| names::name(&head.name, false, head.amiga));
        if let Some(path) = names::path(&name) {
            let when = match head.time {
                Time::Dos(time) => When::Dos(time),
                Time::Unix(time) => When::Exact(time),
            };
            let flags = if head.folder { ARCHIVE_FOLDER } else { 0 } | if known(&head) { 0 } else { ARCHIVE_UNKNOWN };
            list.add(&path, if head.folder { 0 } else { head.size }, when, flags)?;
            add(&mut places, at)?;
        }
        source.skip(head.packed);
    }
    Ok(Lha { places })
}

/// Сжатый файл: ровно столько байтов, сколько сказано в заголовке.
struct Packed<'s, 'h> {
    source: &'s mut Source<'h>,
    left: u64,
}
impl lha::Feed for Packed<'_, '_> {
    fn byte(&mut self) -> Option<u8> {
        self.left = self.left.checked_sub(1)?;
        self.source.get()
    }
}

impl Archive for Lha {
    fn unpack(&mut self, number: usize, source: &mut Source, out: &mut Piece) -> Result {
        source.seek(*self.places.get(number).ok_or(Error::BAD_VALUE)?);
        let head = lha::head(|to| source.read(to))?.ok_or(Error::BAD_VALUE)?;
        let (mut sum, mut more) = (0, true);
        lha::unpack(&head, Packed { source, left: head.packed }, &mut |part| {
            sum = lha::crc16(sum, part);
            more = out.put(part)?;
            Ok(more)
        })?;
        if !more || sum == head.crc { Ok(()) } else { Err(Error::BAD_VALUE) }
    }
}
