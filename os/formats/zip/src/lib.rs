//! Модуль формата ZIP (`abi/codec.h`): программа без единого права. Байты архива ей выдаёт служба formats, распакованные файлы она отдаёт ей
//! же. Вся связь со службой — в `os::codec`, разбор самого ZIP — в `zip.rs`, а здесь одно соединено с другим.
#![no_std]

#[path = "../../common/codes.rs"]
mod codes;
#[path = "../../common/inflate.rs"]
mod inflate;
#[path = "../../common/letters.rs"]
#[allow(dead_code)]
mod letters;
#[path = "../../common/names.rs"]
mod names;
mod zip;

use os::crc32 as crc;
use os::{
    Error, Result,
    abi::{ARCHIVE_FOLDER, ARCHIVE_LOCKED, ARCHIVE_UNKNOWN},
    alloc::vec::Vec,
    codec::{Archive, Job, List, Piece, Source, When, add},
};

os::program!(main);

fn main() -> Result {
    os::codec::archives(open)
}

/// Байты архива с любого места — для `zip.rs`.
fn reader<'s>(source: &'s mut Source<'_>) -> impl FnMut(u64, &mut [u8]) -> Result<usize> + 's {
    |at, to| {
        source.seek(at);
        let got = source.read(to);
        source.health().map(|()| got)
    }
}

/// Открытый архив: где в оглавлении запись каждого файла. Имена и размеры держать незачем: они уже у службы.
struct Zip {
    index: zip::Index,
    places: Vec<u64>,
}

fn open(_: &Job, source: &mut Source, list: &mut List) -> Result<Zip> {
    let size = source.size();
    let mut read = reader(source);
    let index = zip::index(size, &mut read)?;
    let (mut places, mut at) = (Vec::new(), 0);
    while let Some((entry, next)) = zip::entry(&index, at, &mut read)? {
        let name = names::name(&entry.name, entry.utf8, false);
        // Папку от файла отличает только черта в конце имени. Windows порой ставит обратную.
        let folder = name.ends_with(['/', '\\']);
        if let Some(path) = names::path(&name) {
            let when = entry.unix.map_or(When::Dos(entry.dos), When::Exact);
            let flags = [(folder, ARCHIVE_FOLDER), (entry.locked, ARCHIVE_LOCKED), (!matches!(entry.method, 0 | 8), ARCHIVE_UNKNOWN)];
            let flags = flags.iter().filter(|(yes, _)| *yes).fold(0, |all, (_, flag)| all | flag);
            list.add(&path, if folder { 0 } else { entry.size }, when, flags)?;
            add(&mut places, at)?;
        }
        at = next;
    }
    Ok(Zip { index, places })
}
impl Archive for Zip {
    fn unpack(&mut self, number: usize, source: &mut Source, out: &mut Piece) -> Result {
        let mut read = reader(source);
        let place = *self.places.get(number).ok_or(Error::BAD_VALUE)?;
        let (entry, _) = zip::entry(&self.index, place, &mut read)?.ok_or(Error::BAD_VALUE)?;
        zip::unpack(&entry, &mut read, &mut |part| out.put(part))
    }
}
