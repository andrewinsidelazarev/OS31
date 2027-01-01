//! Распакованные байты одного файла.
//!
//! Сжатый файл читается только подряд, а программам нужно по-разному: посмотреть начало, прыгнуть в конец за подписями песни, вернуться. Поэтому файл
//! поменьше остаётся в памяти целиком, пока он открыт, и по нему ходят как угодно. От большого держим окно: последние байты и немного вперёд. Кому нужно
//! место раньше окна, тот ждёт, пока файл распакуется с начала ещё раз, — иначе никак.
//!
//! СУММА. Цел ли файл, видно только в самом конце, когда сошлась его сумма. Последние байты отдаём после неё: так испорченный файл не выдаст себя за
//! целый — тот, кто его копирует, получит ошибку, а не полный размер и чужие байты внутри.
use os::{Error, Result, alloc::vec::Vec};

/// Файлы не больше этого держим целиком.
pub const SMALL: u64 = 4 << 20;
/// Окно большого файла и сколько распаковываем вперёд, пока программа занята прошлым куском.
const WINDOW: usize = 256 << 10;
const AHEAD: u64 = 64 << 10;

pub struct Flow {
    /// Номера, под которыми файл открыт: целый на всех один.
    pub numbers: Vec<u32>,
    /// Который он в архиве.
    pub entry: u32,
    pub size: u64,
    pub whole: bool,
    data: Vec<u8>,
    /// Какое место файла — первый байт `data`.
    at: u64,
    /// Докуда байты уже просили.
    goal: u64,
    checked: bool,
    failed: Option<Error>,
}
impl Flow {
    pub fn new(entry: u32, size: u64) -> Result<Flow> {
        let whole = size <= SMALL && os::fits(size as usize).is_ok();
        let mut data = Vec::new();
        data.try_reserve_exact(if whole { size as usize } else { WINDOW }).map_err(|_| Error::NO_MEMORY)?;
        os::fits(0)?;
        Ok(Flow { numbers: Vec::new(), entry, size, whole, data, at: 0, goal: 0, checked: size == 0, failed: None })
    }
    fn end(&self) -> u64 {
        self.at + self.data.len() as u64
    }
    fn again(&mut self, at: u64) {
        self.data.clear();
        (self.at, self.goal, self.checked) = (at, at, self.size == 0);
    }
    /// Байты с места `at`, не больше `room`. `None` — их ещё нет.
    pub fn take(&mut self, at: u64, room: usize) -> Result<Option<&[u8]>> {
        if let Some(why) = self.failed.take() {
            self.again(0); // отказать мог и диск, на миг: спросят ещё раз — начнём сначала
            return Err(why);
        }
        if at >= self.size || room == 0 {
            return Ok(Some(&[]));
        }
        if !self.whole && (at < self.at || at > self.end() + AHEAD) {
            self.again(at);
        }
        let end = self.end();
        self.goal = self.goal.max(self.size.min(at + room as u64));
        if at >= end || end == self.size && !self.checked {
            return Ok(None);
        }
        let part = &self.data[(at - self.at) as usize..];
        Ok(Some(&part[..part.len().min(room)]))
    }
    /// С какого места распаковывать дальше. В самом конце это ещё один вызов: сошлась ли сумма.
    pub fn wish(&self) -> Option<u64> {
        let end = self.end();
        let enough = self.failed.is_some() || self.checked || self.goal == 0 || !self.whole && end >= self.goal + AHEAD;
        (!enough).then_some(end)
    }
    /// Весь файл уже распакован.
    pub fn done(&self) -> bool {
        self.checked
    }
    /// Пришли байты с места `at`; пусто — файл кончился, и сумма его верна.
    pub fn put(&mut self, at: u64, bytes: Result<&[u8]>) {
        if at != self.end() || self.failed.is_some() {
            return; // пока их распаковывали, понадобилось другое место
        }
        match bytes {
            Err(why) => self.failed = Some(why),
            Ok([]) if at == self.size => self.checked = true,
            // Короче или длиннее, чем обещало оглавление.
            Ok(bytes) if bytes.is_empty() || bytes.len() as u64 > self.size - at => self.failed = Some(Error::BAD_VALUE),
            Ok(bytes) => {
                if !self.whole && self.data.len() + bytes.len() > WINDOW {
                    // Половина окна — уже прочитанное: вперёд мы уходим не так далеко.
                    let old = (self.data.len() + bytes.len() - WINDOW).max(WINDOW / 2).min(self.data.len());
                    self.data.drain(..old);
                    self.at += old as u64;
                }
                self.data.extend_from_slice(bytes);
            }
        }
    }
}
