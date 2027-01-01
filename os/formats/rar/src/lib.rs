//! Модуль формата RAR (`abi/codec.h`): программа без единого права. Байты архива ей выдаёт служба formats, распакованные файлы она отдаёт ей
//! же. Вся связь со службой — в `os::codec`, заголовки — в `rar.rs`, распаковка — в `stream.rs`, а здесь одно соединено с другим.
//!
//! Распаковка перенесена из UnRAR Александра Рошала; его условия — в файле LICENSE рядом. Они разрешают только распаковывать.
#![no_std]

mod bits;
mod blake;
mod filters;
mod five;
#[path = "../../common/letters.rs"]
#[allow(dead_code)]
mod letters;
#[path = "../../common/names.rs"]
mod names;
mod one;
mod ppmd;
mod rar;
mod stream;
mod three;
mod two;
mod window;

use os::crc32 as crc;
use os::{
    Result,
    abi::{ARCHIVE_FOLDER, ARCHIVE_LOCKED, ARCHIVE_UNKNOWN},
    codec::{Archive, Job, List, Piece, Source},
};
use rar::{Link, Method};

os::program!(main);

fn main() -> Result {
    os::codec::archives(open)
}

/// Байты архива с любого места.
fn reader<'s>(source: &'s mut Source<'_>) -> impl FnMut(u64, &mut [u8]) -> Result<usize> + 's {
    |at, to| {
        source.seek(at);
        let got = source.read(to);
        source.health().map(|()| got)
    }
}

struct Rar(stream::Pack);

fn open(_: &Job, source: &mut Source, list: &mut List) -> Result<Rar> {
    let pack = stream::Pack::open(&mut reader(source), &mut |file| {
        let Some(path) = names::path(&file.name) else { return Ok(false) };
        let unknown = file.split || file.method == Method::Unknown || matches!(file.link, Link::Outside);
        let flags = [(file.folder, ARCHIVE_FOLDER), (file.locked, ARCHIVE_LOCKED), (unknown, ARCHIVE_UNKNOWN)];
        let flags = flags.iter().filter(|(yes, _)| *yes).fold(0, |all, (_, flag)| all | flag);
        list.add(&path, if file.folder { 0 } else { file.size }, file.when, flags).map(|()| true)
    })?;
    Ok(Rar(pack))
}
impl Archive for Rar {
    fn whole(&self) -> bool {
        self.0.whole()
    }
    fn unpack(&mut self, number: usize, source: &mut Source, out: &mut Piece) -> Result {
        self.0.unpack(number, &mut reader(source), &mut |part| out.put(part))
    }
}
