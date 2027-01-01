//! Модуль формата архивов: ZIP, LHA… (`abi/codec.h`, `abi/archive.h`).
//!
//! Архив открыт долго, а нужны из него то один файл, то другой. Поэтому у модуля два дела: прочитать оглавление и отдать файл с таким-то
//! номером. Когда какой файл понадобится, решает служба.
//!
//! ```ignore
//! struct Mine { places: Vec<u64> }
//! impl Archive for Mine {
//!     fn unpack(&mut self, number: usize, source: &mut Source, out: &mut Piece) -> os::Result { … }
//! }
//! fn main() -> os::Result {
//!     os::codec::archives(|_job, source, list| { list.add("папка/файл.txt", size, When::Unknown, 0)?; Ok(Mine { places }) })
//! }
//! ```
use super::{Host, Job, Source};
use crate::{Call, Error, Result, Service, abi::*, time::Date};
use alloc::{vec, vec::Vec};

/// Когда файл менялся.
#[derive(Clone, Copy)]
pub enum When {
    Unknown,
    /// Секунды с 1970 года по Гринвичу.
    Exact(u32),
    /// Число и время, как их пишет DOS: в старших шестнадцати разрядах — число. Время местное.
    Dos(u32),
}
impl When {
    /// Секунды и признак для `archive_entry`.
    fn told(self) -> (u32, u32) {
        match self {
            When::Unknown => (0, 0),
            When::Exact(seconds) => (seconds, 0),
            When::Dos(dos) => {
                let part = |from: u32, bits: u32| dos >> from & ((1 << bits) - 1);
                let date =
                    Date { year: 1980 + part(25, 7), month: part(21, 4), day: part(16, 5), hour: part(11, 5), minute: part(5, 6), second: part(0, 5) * 2 };
                // Архиваторы, которым время не назвали, пишут нули или самую раннюю дату DOS.
                date.seconds().filter(|_| dos > 0x21_0000).map_or((0, 0), |seconds| (seconds, ARCHIVE_LOCAL_TIME))
            }
        }
    }
}

/// Оглавление архива по порядку.
pub struct List<'h> {
    host: &'h Host,
    job: u32,
    kept: Vec<u8>,
}
impl List<'_> {
    /// Ещё одна запись. `path` — путь через черту, без черты по краям и без «..». Папка — `ARCHIVE_FOLDER` в `flags`.
    pub fn add(&mut self, path: &str, size: u64, when: When, flags: u32) -> Result {
        let (time, local) = when.told();
        let long = u16::try_from(path.len()).map_err(|_| Error::BAD_VALUE)?;
        for number in [size as u32, (size >> 32) as u32, time] {
            self.kept.extend(number.to_le_bytes());
        }
        self.kept.extend(((flags | local) as u16).to_le_bytes());
        self.kept.extend(long.to_le_bytes());
        self.kept.extend(path.as_bytes());
        self.kept.resize(self.kept.len().next_multiple_of(4), 0);
        if self.kept.len() < 16384 { Ok(()) } else { self.flush() }
    }
    fn flush(&mut self) -> Result {
        if !self.kept.is_empty() {
            self.host.0.call(Call::new(CODEC_ARCHIVE_LIST).args([self.job, 0, 0, 0]).send(&self.kept))?;
            self.kept.clear();
        }
        Ok(())
    }
}

/// Куда отдавать распакованное: куски файла по порядку.
pub struct Piece<'h> {
    host: &'h Host,
    job: u32,
    enough: bool,
}
impl Piece<'_> {
    /// `false` — хватит, остальное не нужно: распаковку можно бросить и вернуть `Ok`.
    pub fn put(&mut self, data: &[u8]) -> Result<bool> {
        for part in data.chunks(CODEC_ARCHIVE_LIMIT as usize) {
            if self.enough {
                break;
            }
            self.enough = self.host.0.call(Call::new(CODEC_ARCHIVE_PUT).args([self.job, 0, 0, 0]).send(part))?.ret[0] != 0;
        }
        Ok(!self.enough)
    }
}

/// Открытый архив.
pub trait Archive {
    /// Файлы сжаты одним куском: чтобы достать последний, нужно распаковать все.
    fn whole(&self) -> bool {
        false
    }
    /// Отдать файл с этим номером — по порядку записей в оглавлении, с нуля. Дошли до конца — сумма должна сойтись: не сошлась — `BAD_VALUE`.
    fn unpack(&mut self, number: usize, source: &mut Source, out: &mut Piece) -> Result;
}

/// Работать модулем формата архивов, пока есть работа. `open` читает оглавление и называет записи; из того, что он вернёт, потом берут файлы.
pub fn archives<A: Archive>(open: impl Fn(&Job, &mut Source, &mut List) -> Result<A>) -> Result {
    let host = Host(Service::open("codec.archive")?);
    while let Some(job) = host.next()? {
        let mut source = Source::new(&host, &job);
        let mut list = List { host: &host, job: job.id, kept: vec![] };
        let opened = open(&job, &mut source, &mut list);
        let opened = source.health().and(opened).and_then(|archive| list.flush().map(|()| archive));
        drop(list);
        host.done(job.id, opened.and_then(|archive| serve(&host, &job, &mut source, archive)));
    }
    Ok(())
}
/// Отдавать файлы, пока архив не закроют.
fn serve<A: Archive>(host: &Host, job: &Job, source: &mut Source, mut archive: A) -> Result {
    host.0.call(Call::new(CODEC_ARCHIVE_HEAD).args([job.id, if archive.whole() { ARCHIVE_WHOLE } else { 0 }, 0, 0]))?;
    let mut how = Ok(());
    loop {
        let status = how.err().map_or(0, |why: Error| why.code() as u32);
        // Отказ значит, что архив закрыли.
        let Ok(answer) = host.0.call(Call::new(CODEC_ARCHIVE_WAIT).args([job.id, status, 0, 0])) else { return Ok(()) };
        source.broken = None; // диск мог и ответить снова
        let done = archive.unpack(answer.ret[0] as usize, source, &mut Piece { host, job: job.id, enough: false });
        how = source.health().and(done);
    }
}
