//! Модуль формата (`abi/codec.h`, `abi/formats.h`): программа, которая разбирает один вид файлов — JPEG, PNG, простой текст…
//!
//! У модуля формата нет ни одного права. Байты файла он просит у службы `formats`, результат отдаёт ей же, а она — программе,
//! которая файл открывала. Поэтому здесь нет ни путей, ни дисков: только «дай байты с такого-то места» и «вот что получилось».
//!
//! Всё общение со службой уже написано в этом файле. Модулю остаётся сам разбор:
//!
//! ```ignore
//! os::program!(main);
//! fn main() -> os::Result {
//!     // Картинка: читать из `source`, строки точек отдавать в `fit` — он подгонит их под нужный размер.
//!     os::codec::pictures(|_job, source, fit| my_format::read(source, fit))
//! }
//! ```
//!
//! В описании модуля (`module.txt`) — `kind program`, ни одной строки `right` и одна строка `needs codec.picture 1.0`
//! (у текста — `needs codec.text 1.0`, у звука — `needs codec.sound 1.0`, у архива — `needs codec.archive 1.3`). Что модуль понимает, написано в `format.txt` рядом с ним.
use crate::{Call, Error, Result, Service, abi::*, exchange::word};
use alloc::{string::String, vec, vec::Vec};

pub mod fit;
pub mod pack;
pub mod tune;
mod video;
pub use fit::{Fit, Wish};
pub use pack::{Archive, List, Piece, When, archives};
pub use tune::{Cover, Out, Song, Tune, sounds};
pub use video::{Video, videos};

/// Больше этого за один раз не понадобится ни одному честному файлу.
const MOST: usize = 32 << 20;

/// Столько файла модуль читает за один раз.
const BUFFER: usize = 16384;
/// Столько памяти должно найтись, чтобы взяться за файл: таблицы и буферы разборщик берёт сразу и отказа в них не ждёт.
const START: usize = 256 << 10;

/// Память под `count` значений. Размер назвал чужой файл, поэтому «не хватило» — обычный ответ, а не конец модуля: `NO_MEMORY` — сейчас столько
/// нет (модуль может обойтись меньшим и попробовать ещё раз), `TOO_BIG` — столько не бывает никогда. Последнего она не отдаёт: после крупного
/// куска модулю должно остаться на мелочи (`os::spare`).
pub fn room<T: Clone + Default>(count: usize) -> Result<Vec<T>> {
    if count > MOST / size_of::<T>().max(1) {
        return Err(Error::TOO_BIG);
    }
    let mut list = Vec::new();
    list.try_reserve_exact(count).map_err(|_| Error::NO_MEMORY)?;
    crate::spare(count * size_of::<T>())?;
    list.resize(count, T::default());
    Ok(list)
}
/// Добавить в список, который растёт от чужого файла.
pub fn add<T>(list: &mut Vec<T>, item: T) -> Result {
    if list.len() == list.capacity() {
        list.try_reserve(1).map_err(|_| Error::NO_MEMORY)?;
        crate::spare(list.capacity() * size_of::<T>())?;
    }
    list.push(item);
    Ok(())
}

/// Работа, которую дала служба: один файл.
pub struct Job {
    pub id: u32,
    /// Размер файла, байтов.
    pub size: u64,
    /// Что нужно получить: смысл чисел — в `abi/codec.h`, у каждого вида свой.
    pub arg: [u32; 4],
    /// Какой из форматов модуля: короткое имя из `format.txt`.
    pub format: String,
    /// Имя файла без пути или пусто. Только подсказка: содержимое важнее.
    pub name: String,
}

/// Связь со службой `formats`.
struct Host(Service);
impl Host {
    /// Ждать работу. `None` — работы давно нет или служба начала заново: пора закончиться, память вернётся ОС.
    fn next(&self) -> Result<Option<Job>> {
        loop {
            let job = match self.0.read::<codec_job>(Call::new(CODEC_NEXT)) {
                Ok(job) => job,
                Err(Error::STOPPED | Error::RESTARTED) => return Ok(None),
                Err(why) => return Err(why),
            };
            // Памяти у ОС почти не осталось — отказываемся сразу и вслух: начав, модуль упал бы на первых же таблицах.
            if let Err(why) = crate::fits(START) {
                self.done(job.id, Err(why));
                continue;
            }
            return Ok(Some(Job {
                id: job.id,
                size: u64::from(job.size_high) << 32 | u64::from(job.size_low),
                arg: job.arg,
                format: word(&job.format).into(),
                name: word(&job.name).into(),
            }));
        }
    }
    /// Чем кончилась работа. Службе могло быть уже всё равно (клиент ушёл) — тогда она откажет, и это не беда.
    fn done(&self, job: u32, how: Result) {
        self.drawn(job, how.map(|()| false));
    }
    /// То же о картинке: `true` — вышла только часть её.
    fn drawn(&self, job: u32, how: Result<bool>) {
        let torn = u32::from(how.as_ref().is_ok_and(|torn| *torn));
        let status = how.err().map_or(0, |why| why.code() as u32);
        let _ = self.0.call(Call::new(CODEC_DONE).args([job, status, torn, 0]));
    }
}

/// Файл по порядку, от начала до конца. Байты выдаёт служба: откуда они у неё — с диска, из памяти или из сети, — модулю всё равно.
pub struct Source<'h> {
    host: &'h Host,
    job: u32,
    /// 0 — файл работы, иначе номер своего файла модуля.
    file: u32,
    size: u64,
    buffer: Vec<u8>,
    at: usize,
    have: usize,
    next: u64,
    broken: Option<Error>,
}
impl<'h> Source<'h> {
    fn new(host: &'h Host, job: &Job) -> Source<'h> {
        Source { host, job: job.id, file: 0, size: job.size, buffer: vec![0; BUFFER], at: 0, have: 0, next: 0, broken: None }
    }
    /// Свой файл модуля с этим именем: он лежит в папке модуля или там, где сказано в строке `file` в `format.txt`. А имя с расширением из строки
    /// `beside` — это файл рядом с тем, который открыли. `NOT_FOUND` — его нет.
    pub fn own(&self, name: &str) -> Result<Source<'h>> {
        let [file, low, high, _] = self.host.0.call(Call::new(CODEC_FILE).args([self.job, 0, 0, 0]).send(name.as_bytes()))?.ret;
        Ok(Source { file, size: u64::from(high) << 32 | u64::from(low), buffer: vec![0; BUFFER], at: 0, have: 0, next: 0, broken: None, ..*self })
    }
    pub fn size(&self) -> u64 {
        self.size
    }
    /// Это прямой эфир: конца у него нет, читать можно только по порядку, а вернуться — не дальше `CODEC_BACK`.
    pub fn live(&self) -> bool {
        self.size == u64::MAX
    }
    /// Не отказал ли диск и нужна ли ещё работа.
    pub fn health(&self) -> Result {
        self.broken.map_or(Ok(()), Err)
    }
    fn more(&mut self) -> bool {
        (self.at, self.have) = (0, 0);
        if self.broken.is_some() || self.next >= self.size {
            return false;
        }
        let call = Call::new(CODEC_READ).args([self.job, self.next as u32, (self.next >> 32) as u32, self.file]).receive(&mut self.buffer);
        match self.host.0.call(call) {
            Ok(answer) => self.have = answer.size,
            Err(why) => self.broken = Some(why),
        }
        self.next += self.have as u64;
        self.have > 0
    }
    /// С какого места файла придёт следующий байт.
    pub fn at(&self) -> u64 {
        self.next - (self.have - self.at) as u64
    }
    /// Начало файла, если из него ещё ничего не брали.
    pub fn look(&mut self) -> &[u8] {
        if self.have == 0 {
            self.more();
        }
        &self.buffer[..self.have]
    }
    /// Следующий байт. `None` — файл кончился.
    pub fn get(&mut self) -> Option<u8> {
        if self.at == self.have && !self.more() {
            return None;
        }
        self.at += 1;
        Some(self.buffer[self.at - 1])
    }
    /// Сколько прочитано: меньше просимого, если файл кончился.
    pub fn read(&mut self, to: &mut [u8]) -> usize {
        let mut done = 0;
        while done < to.len() && (self.at < self.have || self.more()) {
            let part = (to.len() - done).min(self.have - self.at);
            to[done..done + part].copy_from_slice(&self.buffer[self.at..self.at + part]);
            self.at += part;
            done += part;
        }
        done
    }
    /// Ровно столько байтов. Столько нет — файл испорчен.
    pub fn exact(&mut self, to: &mut [u8]) -> Result {
        if self.read(to) == to.len() { Ok(()) } else { Err(Error::BAD_VALUE) }
    }
    /// Весь остаток файла, если он не больше предела.
    pub fn rest(&mut self, limit: u64) -> Result<Vec<u8>> {
        if self.size() > limit {
            return Err(Error::TOO_BIG);
        }
        let mut data = room(self.size() as usize)?;
        let got = self.read(&mut data);
        data.truncate(got);
        Ok(data)
    }
    pub fn skip(&mut self, size: u64) {
        let here = (self.have - self.at) as u64;
        if size <= here {
            self.at += size as usize;
        } else {
            self.seek(self.next.saturating_add(size - here));
        }
    }
    /// Перейти к этому байту файла. Если он уже прочитан и лежит в запасе, заново диск не трогаем.
    pub fn seek(&mut self, at: u64) {
        let start = self.next - self.have as u64;
        if (start..=self.next).contains(&at) {
            self.at = (at - start) as usize;
        } else {
            (self.next, self.at, self.have) = (at, 0, 0);
        }
    }
}

/// Работать модулем формата картинок, пока есть работа. `read` разбирает один файл: читает `Source`, строки точек отдаёт в `Fit`.
pub fn pictures(read: impl Fn(&Job, &mut Source, &mut Fit) -> Result) -> Result {
    let host = Host(Service::open("codec.picture")?);
    while let Some(job) = host.next()? {
        let [size, how, under, _] = job.arg;
        let wish = Wish {
            width: (size & 0xFFFF) as usize,
            height: (size >> 16) as usize,
            cover: how == PICTURE_COVER,
            under: [(under >> 16) as u8, (under >> 8) as u8, under as u8],
        };
        let mut source = Source::new(&host, &job);
        let mut fit = Fit::new(&host, job.id, wish);
        let read = read(&job, &mut source, &mut fit);
        // Диск вынули или работу отменили — это не вина картинки: так и говорим.
        let done = source.health().and(read).and_then(|()| fit.done());
        host.drawn(job.id, done);
    }
    Ok(())
}

/// Куда модуль формата текстов складывает прочитанное: UTF-8, куски по порядку.
pub struct Text<'h> {
    host: &'h Host,
    job: u32,
    kept: Vec<u8>,
    full: bool,
}
impl Text<'_> {
    /// В какой кодировке оказался файл: `TEXT_UTF8` и другие. Сказать до первого куска.
    pub fn encoding(&mut self, encoding: u32) -> Result {
        self.host.0.call(Call::new(CODEC_TEXT_HEAD).args([self.job, encoding, 0, 0])).map(drop)
    }
    /// Очередной кусок. `false` — хватит: предел набран, остальной файл можно не читать.
    pub fn put(&mut self, text: &str) -> Result<bool> {
        if !self.full {
            self.kept.extend_from_slice(text.as_bytes());
            if self.kept.len() >= 16384 {
                self.flush()?;
            }
        }
        Ok(!self.full)
    }
    fn flush(&mut self) -> Result {
        if !self.kept.is_empty() && !self.full {
            let answer = self.host.0.call(Call::new(CODEC_TEXT_PUT).args([self.job, 0, 0, 0]).send(&self.kept))?;
            self.full = answer.ret[0] != 0;
        }
        self.kept.clear();
        Ok(())
    }
}

/// Работать модулем формата текстов, пока есть работа. `read` разбирает один файл: читает `Source`, текст в UTF-8 отдаёт в `Text`.
/// Какую кодировку просили — `job.arg[0]`: `TEXT_AUTO` — определить самому.
pub fn texts(read: impl Fn(&Job, &mut Source, &mut Text) -> Result) -> Result {
    let host = Host(Service::open("codec.text")?);
    while let Some(job) = host.next()? {
        let mut source = Source::new(&host, &job);
        let mut text = Text { host: &host, job: job.id, kept: Vec::new(), full: false };
        let read = read(&job, &mut source, &mut text);
        let done = source.health().and(read).and_then(|()| text.flush());
        host.done(job.id, done);
    }
    Ok(())
}
