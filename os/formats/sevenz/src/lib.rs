//! Модуль формата 7z (`abi/codec.h`): программа без единого права. Байты архива ей выдаёт служба formats, распакованные файлы она отдаёт ей
//! же. Вся связь со службой — в `os::codec`, оглавление — в `index.rs`, распаковка — в `flow.rs`, а здесь одно соединено с другим.
//!
//! КАК УСТРОЕН 7Z. Файлы склеены в «связки»: всю связку сжимают одним куском, поэтому похожие файлы занимают мало места. Зато последний файл
//! связки не достать, не распаковав все, что стоят в ней раньше. Связка проходит через несколько преобразований подряд — например, LZMA и
//! поправка адресов в программах, — и каждое в `flow.rs` — отдельный поток, который читает из предыдущего.
//!
//! Устройство архива и способов описано в LZMA SDK Игоря Павлова; тот отдан в общественное достояние.
#![no_std]

mod filters;
mod flow;
mod index;
#[path = "../../common/letters.rs"]
#[allow(dead_code)]
mod letters;
mod lzma;
#[path = "../../common/names.rs"]
#[allow(dead_code)]
mod names;

use flow::Flow;
use index::Index;
use os::{
    Error, Result,
    abi::{ARCHIVE_FOLDER, ARCHIVE_LOCKED, ARCHIVE_UNKNOWN},
    alloc::vec::Vec,
    codec::{Archive, Job, List, Piece, Source, When, room},
    crc32::crc32,
};

os::program!(main);

fn main() -> Result {
    os::codec::archives(open)
}

/// Отдаём такими кусками.
const PORTION: usize = 16384;

struct Pack {
    index: Index,
    /// Связка, которую распаковывают: её номер, поток и сколько байтов из него уже вышло. Следующий файл обычно лежит сразу за прошлым.
    now: Option<(usize, Flow, u64)>,
    portion: Vec<u8>,
}

fn open(_: &Job, source: &mut Source, list: &mut List) -> Result<Pack> {
    let mut index = Index::read(source)?;
    let (mut files, mut how) = (core::mem::take(&mut index.files), Ok(()));
    let mut tell = |file: &index::File| -> Result<bool> {
        let Some(path) = names::path(&file.name) else { return Ok(false) };
        let bundle = file.bundle.and_then(|number| index.bundles.get(number as usize));
        let flags = [
            (file.folder, ARCHIVE_FOLDER),
            (bundle.is_some_and(index::Bundle::locked), ARCHIVE_LOCKED),
            (file.link || bundle.is_some_and(|bundle| !bundle.known()), ARCHIVE_UNKNOWN),
        ];
        let flags = flags.iter().filter(|(yes, _)| *yes).fold(0, |all, (_, flag)| all | flag);
        list.add(&path, file.size, file.when.map_or(When::Unknown, When::Exact), flags).map(|()| true)
    };
    files.retain_mut(|file| {
        let keep = how.is_ok()
            && tell(file).unwrap_or_else(|why| {
                how = Err(why);
                false
            });
        file.name = Default::default(); // имя больше не нужно: оно у службы. Место, размер и сумму помним
        keep
    });
    how?;
    index.files = files;
    Ok(Pack { index, now: None, portion: room(PORTION)? })
}

impl Archive for Pack {
    fn whole(&self) -> bool {
        self.index.whole
    }
    fn unpack(&mut self, number: usize, source: &mut Source, out: &mut Piece) -> Result {
        let file = self.index.files.get(number).ok_or(Error::BAD_VALUE)?;
        let Some(bundle) = file.bundle else { return Ok(()) }; // пустой файл: данных у него нет
        let bundle = bundle as usize;
        // Нужное место уже позади — связку начинаем сначала. Прежний поток отпускаем раньше: двум окнам места не хватит.
        let (mut flow, mut at) = match self.now.take() {
            Some((number, flow, at)) if number == bundle && at <= file.from => (flow, at),
            old => {
                drop(old);
                (self.index.bundles[bundle].flow()?, 0)
            }
        };
        let (mut sum, end) = (0, file.from + file.size);
        while at < end {
            // До файла доходим вхолостую: в сжатом куске не перескочить.
            let skip = at < file.from;
            let need = if skip { file.from - at } else { end - at }.min(PORTION as u64) as usize;
            let got = flow.read(source, &mut self.portion[..need])?;
            if got == 0 {
                return Err(Error::BAD_VALUE);
            }
            at += got as u64;
            if skip {
                continue;
            }
            sum = crc32(sum, &self.portion[..got]);
            if !out.put(&self.portion[..got])? {
                self.now = Some((bundle, flow, at));
                return Ok(());
            }
        }
        self.now = Some((bundle, flow, at));
        if file.sum.is_some_and(|known| known != sum) { Err(Error::BAD_VALUE) } else { Ok(()) }
    }
}
