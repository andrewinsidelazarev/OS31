//! Файлы: служба `files` (`abi/files.h`). В описании модуля нужно `needs files 2.1`, для ссылок и своих папок `/app` и `/data` — `2.2`.
use crate::{Call, Error, Result, Service, abi::*, exchange::word};
use alloc::{string::String, vec, vec::Vec};

pub struct Files(Service);

/// Что лежит по пути.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Info {
    pub folder: bool,
    /// Это сама символическая ссылка: так её показывают `list` и `info_itself`.
    pub link: bool,
    /// Признаки: `FILES_READ_ONLY`, `FILES_HIDDEN`, `FILES_SYSTEM`.
    pub marks: u32,
    pub size: u64,
    /// Когда изменён: секунды с 1970 года по Гринвичу; 0 — неизвестно.
    pub modified: u32,
}
impl Info {
    fn new(kind: u32, size: u64, modified: u32) -> Info {
        Info { folder: kind & FILES_KIND == FILES_IS_FOLDER, link: kind & FILES_KIND == FILES_IS_LINK, marks: kind & !FILES_KIND, size, modified }
    }
}

/// Том: `/sys`, `/evo` и другие.
#[derive(Clone, Debug)]
pub struct Volume {
    /// Имя без черты.
    pub name: String,
    /// Метка, которую дал пользователь.
    pub label: String,
    /// Название диска.
    pub device: String,
    /// `FILES_VOLUME_READY` и другие.
    pub state: u32,
    /// `FILES_FAT32` и другие.
    pub system: u32,
    pub read_only: bool,
    /// Читает меньше мегабайта в секунду.
    pub slow: bool,
    pub kbytes: u32,
}

/// Как открыть файл: сложить `FILES_FOR_READ`, `FILES_FOR_WRITE`, `FILES_CREATE`, `FILES_NEW`, `FILES_EMPTY`, `FILES_ITSELF`.
pub type How = u32;

fn wide(low: u32, high: u32) -> u64 {
    u64::from(high) << 32 | u64::from(low)
}

impl Files {
    pub fn open() -> Result<Files> {
        Service::open("files").map(Files)
    }
    /// Открыть файл. Закроется сам.
    pub fn file(&self, path: &str, how: How) -> Result<File<'_>> {
        let answer = self.0.call(Call::new(FILES_OPEN).args([how, 0, 0, 0]).send(path.as_bytes()))?;
        Ok(File { files: self, number: answer.ret[0], size: wide(answer.ret[1], answer.ret[2]) })
    }
    /// Прочитать файл целиком.
    pub fn read(&self, path: &str) -> Result<Vec<u8>> {
        let file = self.file(path, FILES_FOR_READ)?;
        let mut data = vec![0; usize::try_from(file.size).map_err(|_| Error::TOO_BIG)?];
        let got = file.read_at(0, &mut data)?;
        data.truncate(got);
        Ok(data)
    }
    pub fn info(&self, path: &str) -> Result<Info> {
        self.look(path, 0)
    }
    /// То же, но если путь кончается ссылкой, рассказать о ней самой, а не о том, на что она указывает.
    pub fn info_itself(&self, path: &str) -> Result<Info> {
        self.look(path, FILES_ITSELF)
    }
    fn look(&self, path: &str, how: How) -> Result<Info> {
        let answer = self.0.call(Call::new(FILES_STAT).args([how, 0, 0, 0]).send(path.as_bytes()))?;
        Ok(Info::new(answer.ret[0], wide(answer.ret[1], answer.ret[2]), answer.ret[3]))
    }
    /// Всё, что лежит в папке.
    pub fn list(&self, path: &str) -> Result<Vec<(String, Info)>> {
        let mut found = Vec::new();
        self.each(path, |name, info| found.push((name.into(), info))).map(|()| found)
    }
    /// То же, но по одному: в папке может быть и больше, чем поместится в памяти.
    pub fn each(&self, path: &str, mut take: impl FnMut(&str, Info)) -> Result {
        let (mut from, mut buffer) = (0, vec![0; 16384]);
        loop {
            let answer = self.0.call(Call::new(FILES_LIST).args([from, 0, 0, 0]).send(path.as_bytes()).receive(&mut buffer))?;
            let mut rest = &buffer[..answer.size];
            // Запись — это files_entry: размер записи, вид, 64-битный размер файла, время, имя с нулём.
            while let Some((head, _)) = rest.split_first_chunk::<16>() {
                let half = |at: usize| u16::from_le_bytes([head[at], head[at + 1]]);
                let whole = |at: usize| u32::from_le_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]);
                let entry = rest.get(..usize::from(half(0))).ok_or(Error::IO)?;
                let name = entry.get(16..).ok_or(Error::IO)?;
                take(word(name), Info::new(u32::from(half(2)), wide(whole(4), whole(8)), whole(12)));
                rest = &rest[entry.len()..];
            }
            from = answer.ret[0];
            if from == 0 {
                return Ok(());
            }
        }
    }
    /// Создать символическую ссылку `path`, которая ведёт в `target`: полный путь или путь от папки самой ссылки. Цели может ещё не быть.
    pub fn link(&self, path: &str, target: &str) -> Result {
        self.0.call(Call::new(FILES_LINK).send([path, target].join("\0").as_bytes())).map(drop)
    }
    /// Тот же путь, но все ссылки уже пройдены.
    pub fn real(&self, path: &str) -> Result<String> {
        self.way(path, 0)
    }
    /// Куда ведёт ссылка — как это записано в ней самой.
    pub fn target(&self, path: &str) -> Result<String> {
        self.way(path, FILES_ITSELF)
    }
    fn way(&self, path: &str, how: How) -> Result<String> {
        let mut text = vec![0; 1024];
        let answer = self.0.call(Call::new(FILES_REAL).args([how, 0, 0, 0]).send(path.as_bytes()).receive(&mut text))?;
        text.truncate(answer.size);
        String::from_utf8(text).map_err(|_| Error::IO)
    }
    /// Удалить файл, ссылку или пустую папку.
    pub fn remove(&self, path: &str) -> Result {
        self.0.call(Call::new(FILES_REMOVE).send(path.as_bytes())).map(drop)
    }
    /// Переименовать. Файл, который уже носит новое имя, заменяется целиком — на этом держится надёжная запись.
    pub fn rename(&self, from: &str, to: &str) -> Result {
        self.0.call(Call::new(FILES_RENAME).send([from, to].join("\0").as_bytes())).map(drop)
    }
    /// Записать, когда файл изменён (секунды с 1970 года) и его признаки. `None` — оставить как есть.
    pub fn set(&self, path: &str, modified: Option<u32>, marks: Option<u32>) -> Result {
        self.put(path, modified, marks, 0)
    }
    /// То же, но у самой ссылки.
    pub fn set_itself(&self, path: &str, modified: Option<u32>, marks: Option<u32>) -> Result {
        self.put(path, modified, marks, FILES_ITSELF)
    }
    fn put(&self, path: &str, modified: Option<u32>, marks: Option<u32>, how: How) -> Result {
        let what = how | if modified.is_some() { FILES_SET_TIME } else { 0 } | if marks.is_some() { FILES_SET_MARKS } else { 0 };
        self.0.call(Call::new(FILES_SET).args([what, modified.unwrap_or(0), marks.unwrap_or(0), 0]).send(path.as_bytes())).map(drop)
    }
    pub fn create_folder(&self, path: &str) -> Result {
        self.0.call(Call::new(FILES_FOLDER).send(path.as_bytes())).map(drop)
    }
    /// Все тома: и те, которые можно открыть, и те, где нет носителя.
    pub fn volumes(&self) -> Result<Vec<Volume>> {
        let mut found = Vec::new();
        loop {
            let mut view = [0; core::mem::size_of::<files_volume>()];
            match self.0.call(Call::new(FILES_VOLUME).args([found.len() as u32, 0, 0, 0]).receive(&mut view)) {
                Err(Error::NOT_FOUND) => return Ok(found),
                Err(error) => return Err(error),
                Ok(_) => {}
            }
            let field = |at: usize| u32::from_le_bytes([view[at], view[at + 1], view[at + 2], view[at + 3]]);
            let text = |from: usize, size: usize| String::from(word(&view[from..from + size]));
            found.push(Volume {
                state: field(0),
                system: field(4),
                read_only: field(8) & FILES_VOLUME_READ_ONLY != 0,
                slow: field(8) & FILES_VOLUME_SLOW != 0,
                kbytes: field(12),
                name: text(16, 32),
                label: text(48, 48),
                device: text(96, 48),
            });
        }
    }
    /// Спросить диск тома, на месте ли носитель. Что вышло, покажет `volumes`.
    pub fn check(&self, volume: &str) -> Result {
        self.0.call(Call::new(FILES_CHECK).send(volume.as_bytes())).map(drop)
    }
    /// Размер тома и свободное место, КБ.
    pub fn space(&self, path: &str) -> Result<(u32, u32)> {
        self.0.call(Call::new(FILES_SPACE).send(path.as_bytes())).map(|answer| (answer.ret[0], answer.ret[1]))
    }
    /// Дождаться, пока всё записанное на том ляжет на носитель.
    pub fn flush(&self, volume: &str) -> Result {
        self.0.call(Call::new(FILES_FLUSH).send(volume.as_bytes())).map(drop)
    }
}

/// Открытый файл.
pub struct File<'a> {
    files: &'a Files,
    number: u32,
    size: u64,
}
impl File<'_> {
    /// Размер в тот миг, когда файл открыли.
    pub fn size(&self) -> u64 {
        self.size
    }
    /// Прочитать со смещения. Прочитано меньше просимого — файл кончился.
    pub fn read_at(&self, offset: u64, buffer: &mut [u8]) -> Result<usize> {
        self.files.0.call(self.at(FILES_READ, offset).receive(buffer)).map(|answer| answer.size)
    }
    /// Записать всё со смещения.
    pub fn write_at(&self, offset: u64, data: &[u8]) -> Result {
        let answer = self.files.0.call(self.at(FILES_WRITE, offset).send(data))?;
        if answer.ret[0] as usize == data.len() { Ok(()) } else { Err(Error::IO) }
    }
    /// Где файл лежит на диске: первый блок и сколько их подряд, а ещё размер блока. Нужно право `disk`, а файл открыт только для чтения.
    pub fn pieces(&self) -> Result<(Vec<(u32, u32)>, u32)> {
        let (mut found, mut raw) = (Vec::new(), vec![0; 4096]);
        loop {
            let from = found.len() as u32;
            let answer = self.files.0.call(Call::new(FILES_WHERE).args([self.number, from, 0, 0]).receive(&mut raw))?;
            let word = |half: &[u8]| u32::from_le_bytes([half[0], half[1], half[2], half[3]]);
            found.extend(raw[..answer.size].as_chunks::<8>().0.iter().map(|piece| (word(&piece[..4]), word(&piece[4..]))));
            if answer.ret[0] == 0 {
                return Ok((found, answer.ret[1]));
            }
        }
    }
    pub fn resize(&self, size: u64) -> Result {
        self.files.0.call(self.at(FILES_RESIZE, size)).map(drop)
    }
    /// Дождаться, пока записанное ляжет на диск.
    pub fn sync(&self) -> Result {
        self.files.0.call(self.at(FILES_SYNC, 0)).map(drop)
    }
    /// Закрыть и узнать, всё ли записалось. `drop` тоже закрывает, но об ошибке сказать не может.
    pub fn close(self) -> Result {
        let done = self.files.0.call(self.at(FILES_CLOSE, 0)).map(drop);
        core::mem::forget(self);
        done
    }
    fn at(&self, code: u32, offset: u64) -> Call<'static> {
        Call::new(code).args([self.number, offset as u32, (offset >> 32) as u32, 0])
    }
}
impl Drop for File<'_> {
    fn drop(&mut self) {
        let _ = self.files.0.call(self.at(FILES_CLOSE, 0));
    }
}
