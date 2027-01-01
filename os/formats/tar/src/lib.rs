//! Модуль форматов TAR и GZ (`abi/codec.h`): программа без единого права. Байты архива ей выдаёт служба formats, распакованные файлы она отдаёт
//! ей же. Вся связь со службой — в `os::codec`, заголовки TAR — в `tar.rs`, сжатый поток — в `gz.rs`, а здесь одно соединено с другим.
//!
//! Это пара из мира Unix. TAR складывает файлы друг за другом и ничего не сжимает. GZ сжимает один поток байтов и не знает, что в нём. Поэтому
//! папку сначала складывают в TAR, а его сжимают целиком: `игры.tar.gz` или, короче, `игры.tgz`. А бывает и просто сжатый файл: `письмо.txt.gz`.
//! Для человека всё это архивы, и снаружи разницы нет.
#![no_std]

#[path = "../../common/codes.rs"]
mod codes;
mod gz;
#[path = "../../common/inflate.rs"]
#[allow(dead_code)]
mod inflate;
#[path = "../../common/letters.rs"]
#[allow(dead_code)]
mod letters;
#[path = "../../common/names.rs"]
mod names;
mod tar;

use gz::Flow;
use os::{
    Error, Result,
    abi::{ARCHIVE_FOLDER, ARCHIVE_UNKNOWN},
    alloc::{string::String, vec::Vec},
    codec::{Archive, Job, List, Piece, Source, When, add, room},
};
use tar::{Read, What};

os::program!(main);

fn main() -> Result {
    os::codec::archives(open)
}

/// Байты TAR: они лежат в файле как есть или появляются по мере распаковки.
enum Bytes {
    Plain,
    Packed(Flow),
}
/// Чтение с любого места: из файла — сразу, из сжатого потока — распаковав всё, что стоит раньше.
struct Reader<'a, 's, 'h> {
    bytes: &'a mut Bytes,
    source: &'s mut Source<'h>,
}
impl Read for Reader<'_, '_, '_> {
    fn read(&mut self, at: u64, to: &mut [u8]) -> Result<usize> {
        let got = match self.bytes {
            Bytes::Plain => {
                self.source.seek(at);
                self.source.read(to)
            }
            Bytes::Packed(flow) => flow.read(self.source, at, to)?,
        };
        self.source.health().map(|()| got)
    }
}

struct Tar {
    bytes: Bytes,
    /// Где лежит каждый файл и сколько в нём байтов.
    places: Vec<(u64, u64)>,
    /// Не TAR, а один сжатый файл.
    single: bool,
}

fn open(job: &Job, source: &mut Source, list: &mut List) -> Result<Tar> {
    let mut start = [0; 2];
    let packed = source.read(&mut start) == 2 && start == [0x1F, 0x8B];
    source.health()?;
    let mut bytes = if packed { Bytes::Packed(Flow::new()?) } else { Bytes::Plain };
    let mut reader = Reader { bytes: &mut bytes, source };
    if packed && !tar::here(&mut reader)? {
        return one(job, source, list, bytes);
    }
    let (mut places, mut at) = (Vec::<(u64, u64)>::new(), 0);
    loop {
        let entry = match tar::entry(&mut reader, &mut at) {
            Ok(Some(entry)) => entry,
            Ok(None) => break,
            // Хвост испорчен или не докачан, а начало цело: показываем то, что прочли.
            Err(Error::BAD_VALUE) if !places.is_empty() => break,
            Err(why) => return Err(why),
        };
        let Some(path) = names::path(&names::name(&entry.name, entry.utf8, false)) else { continue };
        let when = if entry.time == 0 { When::Unknown } else { When::Exact(entry.time) };
        match entry.what {
            What::Folder => list.add(&path, 0, when, ARCHIVE_FOLDER)?,
            What::File => list.add(&path, entry.size, when, 0)?,
            What::Other => list.add(&path, 0, when, ARCHIVE_UNKNOWN)?,
        }
        add(&mut places, (entry.from, entry.size))?;
    }
    // Файл назвали сжатым, а он не сжат, и TAR это тоже не похоже: одни нули в начале — ещё не пустой архив.
    if places.is_empty() && !packed && job.format == "gz" {
        return Err(Error::BAD_VALUE);
    }
    Ok(Tar { bytes, places, single: false })
}
/// Просто сжатый файл. Как он звался, иногда записано внутри; нет — это имя самого архива без «.gz».
fn one(job: &Job, source: &mut Source, list: &mut List, mut bytes: Bytes) -> Result<Tar> {
    let Bytes::Packed(flow) = &mut bytes else { return Err(Error::BAD_VALUE) };
    let own = job.name.rsplit_once('.').filter(|(start, end)| !start.is_empty() && end.eq_ignore_ascii_case("gz")).map(|(start, _)| String::from(start));
    let inside = Some(names::name(&flow.name, false, false)).filter(|name| !name.is_empty());
    // Файл могли переименовать после сжатия — человек знает его под новым именем, и оно важнее.
    let path = own.or(inside).and_then(|name| names::path(&name)).unwrap_or_else(|| "file".into());
    let size = match (source.size() <= SMALL).then(|| length(flow, source)) {
        Some(Ok(size)) => size,
        // Диск отказал — это не про файл.
        Some(Err(why)) if why != Error::BAD_VALUE => return Err(why),
        _ => told(source)?,
    };
    list.add(&path, size, if flow.time == 0 { When::Unknown } else { When::Exact(flow.time) }, 0)?;
    let mut places = Vec::new();
    add(&mut places, (0, size))?;
    Ok(Tar { bytes, places, single: true })
}

/// До такого размера сжатый файл проходим целиком ещё при открытии: только так размер известен точно.
const SMALL: u64 = 4 << 20;
/// Сколько байтов во всём потоке.
fn length(flow: &mut Flow, source: &mut Source) -> Result<u64> {
    let (mut block, mut size) = (room::<u8>(PIECE)?, 0);
    loop {
        let got = flow.read(source, size, &mut block)?;
        size += got as u64;
        if got < block.len() {
            return source.health().map(|()| size);
        }
    }
}
/// Размер из последних четырёх байтов файла: он верен, если поток в файле один и после него ничего нет, — так почти всегда.
fn told(source: &mut Source) -> Result<u64> {
    let mut tail = [0; 4];
    source.seek(source.size().checked_sub(4).ok_or(Error::BAD_VALUE)?);
    source.exact(&mut tail)?;
    Ok(u64::from(u32::from_le_bytes(tail)))
}

impl Archive for Tar {
    fn whole(&self) -> bool {
        matches!(self.bytes, Bytes::Packed(_)) && self.places.len() > 1
    }
    fn unpack(&mut self, number: usize, source: &mut Source, out: &mut Piece) -> Result {
        let (from, size) = *self.places.get(number).ok_or(Error::BAD_VALUE)?;
        let mut reader = Reader { bytes: &mut self.bytes, source };
        let (mut block, mut at) = (room::<u8>(PIECE)?, 0);
        while at < size {
            let part = (size - at).min(PIECE as u64) as usize;
            let got = reader.read(from + at, &mut block[..part])?;
            if got == 0 {
                return Err(Error::BAD_VALUE); // архив оборван
            }
            if !out.put(&block[..got])? {
                return Ok(());
            }
            at += got as u64;
        }
        // У одиночного файла после байтов стоит сумма: сверить её — это дочитать поток до конца. Лишнее в нём — тоже не то, что сжимали.
        if self.single && reader.read(from + at, &mut block[..1])? != 0 {
            return Err(Error::BAD_VALUE);
        }
        Ok(())
    }
}
const PIECE: usize = 32768;
