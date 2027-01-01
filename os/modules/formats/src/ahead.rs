//! Песня, прочитанная с диска заранее.
//!
//! ```text
//!   диск ──по 32 КБ, пока никто ничего не просит──▶ [ запас: до мегабайта файла ] ──CODEC_READ──▶ модуль ──▶ [ секунда звука ] ──▶ программа
//! ```
//! ЗАЧЕМ. Песне FLAC нужно около ста килобайтов файла в секунду, а жёсткий диск Evo отдаёт полтораста — и то, если больше его никто не
//! просит. Но рядом читают обложку, теги соседних песен, папку в «Файлах», и на это время песне достаётся половина. Секунды готового
//! звука (`song.rs`) хватало ненадолго, и песня запиналась (31.12.2026). Мегабайт сжатого файла — это ещё десять секунд, а места он занимает
//! столько же, сколько пять секунд готового звука.
//!
//! КТО. Пополняет запас поток из `reader.rs`, а отдаёт его сама служба, под замком. Отдавай его тот же поток, он не мог бы этого
//! сделать, пока сам ждёт диска, — а ради такого ожидания запас и нужен.
//!
//! КОГДА. Только когда файл читают подряд. Иной разборщик сначала ходит по всему файлу — в конец, в середину, — и читать наперёд
//! было бы нечего: угадать, куда он пойдёт, нельзя.
use os::{
    alloc::{
        collections::VecDeque,
        sync::{Arc, Weak},
        vec::Vec,
    },
    files::File,
};

/// Столько байтов файла держим наперёд.
const MOST: usize = 1 << 20;
/// А столько — даже если памяти в системе мало или диск нужен другим: секунды полторы песни.
const LEAST: usize = 128 << 10;
/// Столько читаем за один раз. Модуль, которому понадобилось другое место файла, ждёт, пока это чтение кончится: на диске Evo — пятую долю секунды.
const STEP: usize = 32 << 10;
/// Памяти свободно меньше — запас не растёт. Прежний при этом уходит сам: модуль его забирает, а новый не приходит.
const ROOMY: usize = 4 << 20;

pub struct Ahead {
    /// Держим не сам файл: песню закрыли — должен закрыться и он, иначе его нельзя будет ни удалить, ни переименовать.
    file: Weak<File<'static>>,
    /// С какого байта файла начинается запас. Пуст он — здесь стоит место сразу за последним куском, который взял модуль.
    from: u64,
    /// Модуль уже взял кусок, который кончается в `from`; а потом пришёл за следующим туда же, то есть читает подряд.
    begun: bool,
    steady: bool,
    parts: VecDeque<Vec<u8>>,
    /// Сколько байтов первой части уже отдали, и сколько во всех частях осталось.
    given: usize,
    size: usize,
    /// Дальше читать нечего: файл кончился или диск отказал. Об отказе модуль узнает, когда дойдёт до этого места сам.
    done: bool,
}
impl Ahead {
    pub fn new(file: &Arc<File<'static>>) -> Ahead {
        Ahead::at(u64::MAX, Arc::downgrade(file)) // до первой просьбы никакое место не «следующее»
    }
    fn at(from: u64, file: Weak<File<'static>>) -> Ahead {
        Ahead { file, from, begun: false, steady: false, parts: VecDeque::new(), given: 0, size: 0, done: false }
    }
    pub fn of(&self, file: &Arc<File<'static>>) -> bool {
        core::ptr::eq(self.file.as_ptr(), Arc::as_ptr(file))
    }
    /// Отдельный запрос на новое смещение должен пройти точным чтением.
    pub fn sequential(&self) -> bool {
        self.steady
    }
    /// Песню закрыли.
    pub fn over(&self) -> bool {
        self.file.strong_count() == 0
    }
    /// С какого места читать дальше.
    fn end(&self) -> u64 {
        self.from + self.size as u64
    }

    /// Модуль просит байты с места `offset`. Ответ — сколько их нашлось в запасе. Ноль — читать с диска, а потом сказать об этом [`Ahead::read`].
    pub fn take(&mut self, offset: u64, room: &mut [u8]) -> usize {
        match offset.checked_sub(self.from) {
            Some(0) => self.steady = self.begun,
            Some(skip) if skip < self.size as u64 => self.give(skip as usize, None), // кусочек, который ему не нужен
            _ => *self = Ahead::at(offset, core::mem::take(&mut self.file)),
        }
        let got = room.len().min(self.size);
        self.give(got, Some(room));
        got
    }
    /// Отдать начало запаса, `count` байтов: в `room` или никуда. Столько в нём есть.
    fn give(&mut self, count: usize, mut room: Option<&mut [u8]>) {
        let mut done = 0;
        while let Some(part) = self.parts.front().filter(|_| done < count) {
            let piece = &part[self.given..][..(part.len() - self.given).min(count - done)];
            if let Some(room) = &mut room {
                room[done..][..piece.len()].copy_from_slice(piece);
            }
            (done, self.given) = (done + piece.len(), self.given + piece.len());
            if self.given == part.len() {
                self.given = 0;
                self.parts.pop_front();
            }
        }
        (self.from, self.size) = (self.from + done as u64, self.size - done);
    }
    /// Запаса не было, и модуль получает `got` байтов с места `offset` прямо с диска.
    pub fn read(&mut self, offset: u64, got: usize) {
        if offset == self.from {
            (self.from, self.begun, self.done) = (offset + got as u64, true, got == 0);
        }
    }

    /// Какой песне и с какого места пора читать дальше: той, у которой запаса меньше. `calm` — памяти в системе много, и другие диска
    /// сейчас не ждут.
    pub fn next(songs: &[Ahead], calm: bool) -> Option<(Arc<File<'static>>, u64)> {
        let wants = songs.iter().filter(|one| one.steady && !one.done && one.size < if calm { MOST } else { LEAST });
        wants.min_by_key(|one| one.size).and_then(|one| Some((one.file.upgrade()?, one.end())))
    }
    /// С места `offset` прочитали ещё кусок; пустой — дальше ничего нет. Пока его читали, песню могли перемотать: тогда он уже ни к чему.
    pub fn add(&mut self, offset: u64, part: Vec<u8>) {
        if offset != self.end() {
            return;
        }
        // Нет памяти даже на это — обойдёмся тем, что есть: дальше модуль опять читает с диска сам, и запас попробуем снова.
        self.done = part.is_empty() || self.parts.try_reserve(1).is_err();
        if !self.done {
            self.size += part.len();
            self.parts.push_back(part);
        }
    }
}
/// Прочитать кусок файла для запаса. Не вышло — пустой.
pub fn part(file: &File, offset: u64) -> Vec<u8> {
    let mut part = Vec::new();
    if part.try_reserve_exact(STEP).is_ok() {
        part.resize(STEP, 0);
        let got = file.read_fast_at(offset, &mut part).unwrap_or(0);
        part.truncate(got);
    }
    part
}

/// Много ли в системе свободной памяти.
pub fn roomy() -> bool {
    os::memory().is_ok_and(|memory| memory.pages_free as usize * memory.page_size as usize >= ROOMY)
}
