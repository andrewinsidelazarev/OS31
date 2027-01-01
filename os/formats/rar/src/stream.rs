//! Файлы из архива. Обычный файл распаковывают сам по себе, а в непрерывном архиве каждый следующий продолжает прошлый: чтобы достать десятый,
//! нужно распаковать первые девять. Поэтому, отдав файл, распаковку не бросаем: следующий начнётся с того места, где она остановилась.
//!
//! UnRAR source code may be used in any software to handle RAR archives without limitations free of charge, but cannot be used to develop RAR
//! (WinRAR) compatible archiver and to re-create RAR compression algorithm, which is proprietary. Distribution of modified UnRAR source code in
//! separate form or as a part of other software is permitted, provided that full text of this paragraph, starting from "UnRAR source code" words,
//! is included in license, or in documentation if license is not available, and in source code comments of resulting package.
use crate::{
    bits::{Input, Place, Read},
    blake::Blake,
    crc::crc32,
    five::Five,
    one::One,
    rar::{self, File, Kind, Link, Method, Version},
    three::Three,
    two::Two,
    window::{LEAST, Out, Window},
};
use os::{
    Error, Result,
    alloc::vec::Vec,
    codec::{add, room},
};

/// Несжатые файлы копируем такими кусками.
const PORTION: usize = 32768;
/// Больше окна не бывает: столько памяти модулю не дадут.
const WIDEST: u64 = 64 << 20;
/// Столько оставляем рядом с окном: на фильтры, на модель и на байты из-за окна.
const BESIDE: usize = 6 << 20;

/// Что помним о каждом файле. Остальное — в его заголовке, он рядом с данными.
struct Entry {
    at: u64,
    packed: u64,
    size: u64,
    /// Длина заголовка: данные сразу за ним.
    head: u32,
    /// Сумма имени: по ней ищут файл, на который ссылается другой.
    name: u32,
    /// Словарь, по 4 КБ.
    reach: u32,
    method: Method,
    /// Продолжает прошлый сжатый.
    solid: bool,
    locked: bool,
    split: bool,
}
impl Entry {
    fn compressed(&self) -> bool {
        self.method != Method::Stored
    }
    /// Почему этот файл не прочесть.
    fn refused(&self) -> Result {
        if self.locked {
            Err(Error::DENIED)
        } else if self.split || self.method == Method::Unknown {
            Err(Error::NO_OPERATION)
        } else {
            Ok(())
        }
    }
}

enum Coder {
    One(One),
    Two(Two),
    Three(Three),
    Five(Five),
}
impl Coder {
    fn new(method: Method) -> Result<Coder> {
        match method {
            Method::One => One::new().map(Coder::One),
            Method::Two => Two::new().map(Coder::Two),
            Method::Three => Three::new().map(Coder::Three),
            Method::Five(_) => Five::new().map(Coder::Five),
            Method::Stored | Method::Unknown => Err(Error::NO_OPERATION),
        }
    }
    fn open(&mut self, method: Method, input: &mut Input, window: &Window) -> Result {
        match (self, method) {
            (Coder::One(one), Method::One) => one.open(input, window),
            (Coder::Two(two), Method::Two) => two.open(input),
            (Coder::Three(three), Method::Three) => three.open(input),
            (Coder::Five(five), Method::Five(far)) => five.open(input, far),
            // Файл продолжает другой, а сжат иначе: так не делает ни один архиватор.
            _ => Err(Error::BAD_VALUE),
        }
    }
    fn run(&mut self, input: &mut Input, window: &mut Window, out: Out) -> Result<bool> {
        match self {
            Coder::One(one) => one.run(input, window, out),
            Coder::Two(two) => two.run(input, window, out),
            Coder::Three(three) => three.run(input, window, out),
            Coder::Five(five) => five.run(input, window, out),
        }
    }
}

/// Файлы, которые продолжают друг друга, распакованные до какого-то места.
struct Stream {
    /// С какого файла всё начинается и какой на очереди.
    start: usize,
    file: usize,
    /// Файл на очереди уже начат и брошен здесь.
    begun: Option<Place>,
    coder: Coder,
    window: Window,
    /// Что понадобится из-за окна, уже известно.
    known: bool,
}
impl Stream {
    fn new(files: &[Entry], start: usize) -> Result<Stream> {
        let (mut total, mut reach) = (0u64, 0u64);
        for file in group(files, start) {
            total = total.saturating_add(file.size);
            reach = reach.max(u64::from(file.reach) << 12);
        }
        let mut size = total.min(reach).min(WIDEST) as usize;
        while size > LEAST && os::fits(size + BESIDE).is_err() {
            size = (size / 4 * 3).max(LEAST);
        }
        Ok(Stream { start, file: start, begun: None, coder: Coder::new(files[start].method)?, window: Window::new(size)?, known: false })
    }
    fn restart(&mut self, files: &[Entry]) -> Result {
        self.coder = Coder::new(files[self.start].method)?;
        (self.file, self.begun) = (self.start, None);
        if self.known { self.window.serve() } else { Ok(self.window.again()) }
    }
    /// Окна не хватило. Пройти всё вхолостую, записать, что понадобится из-за него, и вернуться к началу.
    fn survey(&mut self, files: &[Entry], read: Read) -> Result {
        self.restart(files)?;
        self.window.survey();
        let last = (self.start..files.len()).take_while(|&at| at == self.start || !files[at].compressed() || files[at].solid).last();
        match self.to(files, last.unwrap_or(self.start), read, &mut |_| Ok(true)) {
            // Архив испорчен дальше: до того места всё равно распакуем.
            Ok(()) | Err(Error::BAD_VALUE | Error::DENIED | Error::NO_OPERATION) => {}
            Err(why) => return Err(why),
        }
        self.known = true;
        self.restart(files)
    }
    /// Распаковывать по порядку до файла `number` включительно: его байты — в `out`, чужие никому не нужны.
    fn to(&mut self, files: &[Entry], number: usize, read: Read, out: Out) -> Result {
        while self.file <= number {
            let file = &files[self.file];
            if file.compressed() {
                file.refused()?;
                let mut input = match self.begun.take() {
                    Some(place) => Input::new(&mut *read, place)?,
                    None => {
                        self.window.open(file.size);
                        let mut input = Input::new(&mut *read, Place::new(file.at + u64::from(file.head), file.packed))?;
                        let opened = self.coder.open(file.method, &mut input, &self.window);
                        opened.map_err(|why| input.failed().unwrap_or(why))?;
                        input
                    }
                };
                let to: Out = if self.file == number { &mut *out } else { &mut |_| Ok(true) };
                let mut over = self.coder.run(&mut input, &mut self.window, &mut *to);
                if let Some(why) = input.failed() {
                    return Err(why);
                }
                // Испорчено только то, что идёт после последнего байта: сам файл цел. Верен ли он, скажет сумма.
                if over == Err(Error::BAD_VALUE) && self.window.left() == 0 {
                    over = self.window.flush(to).map(|_| true);
                }
                if !over? {
                    self.begun = Some(input.place());
                    break;
                }
                self.window.close()?;
            }
            self.file += 1;
        }
        Ok(())
    }
}
/// Сжатые файлы, которые продолжают друг друга, начиная с этого.
fn group(files: &[Entry], start: usize) -> impl Iterator<Item = &Entry> {
    let later = files[start + 1..].iter().filter(|file| file.compressed()).take_while(|file| file.solid);
    files[start..=start].iter().chain(later)
}

/// Сумма того, что отдали.
struct Check {
    crc: u32,
    blake: Option<Blake>,
}
impl Check {
    fn add(&mut self, part: &[u8]) {
        match &mut self.blake {
            Some(blake) => blake.add(part),
            None => self.crc = crc32(self.crc, part),
        }
    }
    fn right(self, file: &File) -> bool {
        match self.blake {
            Some(blake) => Some(blake.end()) == file.blake,
            None => file.crc.is_none_or(|crc| crc == self.crc),
        }
    }
}

/// Открытый архив.
pub struct Pack {
    version: Version,
    files: Vec<Entry>,
    /// Номер в оглавлении — номер в `files`: файлы с негодными именами в оглавление не попадают, а распаковывать их всё равно приходится.
    listed: Vec<u32>,
    kept: Option<Stream>,
    /// Группа с этого файла испорчена вот на каком: дальше него не пройти, и каждый раз убеждаться в этом незачем.
    broken: Option<(usize, usize)>,
}
impl Pack {
    /// Прочитать все заголовки. `list` записывает файл в оглавление; `false` — имя не годится.
    pub fn open(read: Read, list: &mut dyn FnMut(&File) -> Result<bool>) -> Result<Pack> {
        let (version, mut at) = rar::begin(&mut *read)?;
        let mut pack = Pack { version, files: Vec::new(), listed: Vec::new(), kept: None, broken: None };
        let (mut main, mut whole, mut before) = (false, false, false);
        loop {
            let block = match rar::block(version, at, &mut *read) {
                Ok(Some(block)) => block,
                Ok(None) => break,
                // Хвост испорчен, а начало цело: показываем то, что прочли.
                Err(Error::BAD_VALUE) if !pack.files.is_empty() => break,
                Err(why) => return Err(why),
            };
            match &block.kind {
                Kind::Main(solid) => (main, whole) = (true, *solid),
                Kind::File(file) => {
                    // Пустой файл распаковывать незачем, что бы ни было сказано о способе.
                    let method = if file.folder || file.size == 0 && block.packed == 0 { Method::Stored } else { file.method };
                    // До RAR 2 о том, что архив непрерывный, говорит только его начало.
                    let solid = if method == Method::One { whole && before } else { file.solid };
                    before |= method != Method::Stored;
                    if list(file)? {
                        add(&mut pack.listed, pack.files.len() as u32)?;
                    }
                    let entry = Entry {
                        at,
                        packed: block.packed,
                        size: file.size,
                        head: (block.data - at) as u32,
                        name: crc32(0, &file.raw),
                        reach: (file.reach >> 12) as u32,
                        method,
                        solid,
                        locked: file.locked,
                        split: file.split,
                    };
                    add(&mut pack.files, entry)?;
                }
                Kind::End => break,
                Kind::Other => {}
            }
            at = block.next;
        }
        // Одна подпись без заголовка — это обрывок, а не пустой архив.
        if main { Ok(pack) } else { Err(Error::BAD_VALUE) }
    }
    /// Есть файлы, которые продолжают друг друга.
    pub fn whole(&self) -> bool {
        self.files.iter().any(|file| file.solid && file.compressed())
    }
    fn header(&self, number: usize, read: Read) -> Result<File> {
        match rar::block(self.version, self.files[number].at, read)?.map(|block| block.kind) {
            Some(Kind::File(file)) => Ok(file),
            _ => Err(Error::BAD_VALUE),
        }
    }
    /// Файл, на который ссылается этот: с таким же именем и раньше него.
    fn same(&self, number: usize, name: &[u8], read: Read) -> Result<(usize, File)> {
        let sum = crc32(0, name);
        for at in (0..number).rev().filter(|&at| self.files[at].name == sum) {
            let file = self.header(at, &mut *read)?;
            if file.raw == name && matches!(file.link, Link::None) {
                return Ok((at, file));
            }
        }
        Err(Error::BAD_VALUE)
    }
    /// Отдать файл с этим номером в оглавлении.
    pub fn unpack(&mut self, number: usize, read: Read, out: Out) -> Result {
        let mut number = *self.listed.get(number).ok_or(Error::BAD_VALUE)? as usize;
        let mut file = self.header(number, &mut *read)?;
        if let Link::Same(name) = &file.link {
            (number, file) = self.same(number, name, &mut *read)?;
        }
        if matches!(file.link, Link::Outside) {
            return Err(Error::NO_OPERATION);
        }
        self.files[number].refused()?;
        let mut check = Check { crc: 0, blake: if file.blake.is_some() { Some(Blake::new()?) } else { None } };
        let mut more = true;
        let to: Out = &mut |part| {
            check.add(part);
            more = out(part)?;
            Ok(more)
        };
        if self.files[number].compressed() {
            self.stream(number, read, to)?
        } else {
            stored(&self.files[number], read, to)?
        }
        if !more || check.right(&file) { Ok(()) } else { Err(Error::BAD_VALUE) }
    }
    fn stream(&mut self, number: usize, read: Read, out: Out) -> Result {
        // Начало — ближайший сжатый файл, который ничего не продолжает. Нет такого — самый первый из сжатых.
        let earlier = (0..=number).rev().filter(|&at| self.files[at].compressed());
        let mut start = number;
        for at in earlier {
            start = at;
            if !self.files[at].solid {
                break;
            }
        }
        if self.broken.is_some_and(|(group, file)| group == start && file < number) {
            return Err(Error::BAD_VALUE);
        }
        let kept = self.kept.take().filter(|kept| kept.start == start);
        let mut stream = match kept {
            Some(kept) => kept,
            None => Stream::new(&self.files, start)?,
        };
        if stream.file > number || stream.file == number && stream.begun.is_some() {
            stream.restart(&self.files)?;
        }
        let done = Self::through(&self.files, &mut stream, number, read, out);
        if done == Err(Error::BAD_VALUE) {
            self.broken = Some((start, stream.file));
        }
        done?;
        let next = self.files[number + 1..].iter().find(|file| file.compressed());
        if stream.known || next.is_some_and(|file| file.solid) {
            self.kept = Some(stream);
        }
        Ok(())
    }
    fn through(files: &[Entry], stream: &mut Stream, number: usize, read: Read, out: Out) -> Result {
        let mut given = 0u64; // файл бывает и больше 4 ГБ, а usize на плате — 32 разряда
        let done = stream.to(files, number, &mut *read, &mut |part| {
            given += part.len() as u64;
            out(part)
        });
        if !stream.window.lack {
            return done;
        }
        stream.survey(files, &mut *read)?;
        // Начало файла читатель уже получил.
        stream.to(files, number, read, &mut |part| {
            let old = given.min(part.len() as u64) as usize;
            given -= old as u64;
            if old == part.len() { Ok(true) } else { out(&part[old..]) }
        })
    }
}
fn stored(file: &Entry, read: Read, out: Out) -> Result {
    if file.packed != file.size {
        return Err(Error::BAD_VALUE);
    }
    let mut block = room::<u8>(PORTION)?;
    let (mut at, mut left) = (file.at + u64::from(file.head), file.size);
    while left != 0 {
        let want = left.min(PORTION as u64) as usize;
        let got = read(at, &mut block[..want])?;
        if got == 0 {
            return Err(Error::BAD_VALUE);
        }
        if !out(&block[..got])? {
            break;
        }
        (at, left) = (at + got as u64, left - got as u64);
    }
    Ok(())
}
