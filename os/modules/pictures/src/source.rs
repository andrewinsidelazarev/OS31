//! Файл по порядку, от начала до конца.
use crate::room;
use os::{
    Error, Result,
    abi::FILES_FOR_READ,
    alloc::{vec, vec::Vec},
    files::{File, Files},
};

pub struct Source<'f> {
    file: File<'f>,
    buffer: Vec<u8>,
    at: usize,
    have: usize,
    next: u64,
    broken: Option<Error>,
}
impl<'f> Source<'f> {
    pub fn open(files: &'f Files, path: &str) -> Result<Source<'f>> {
        Ok(Source { file: files.file(path, FILES_FOR_READ)?, buffer: vec![0; 16384], at: 0, have: 0, next: 0, broken: None })
    }
    pub fn size(&self) -> u64 {
        self.file.size()
    }
    /// Не отказал ли диск.
    pub fn health(&self) -> Result {
        self.broken.map_or(Ok(()), Err)
    }
    fn more(&mut self) -> bool {
        (self.at, self.have) = (0, 0);
        if self.broken.is_some() || self.next >= self.size() {
            return false;
        }
        match self.file.read_at(self.next, &mut self.buffer) {
            Ok(got) => self.have = got,
            Err(why) => self.broken = Some(why),
        }
        self.next += self.have as u64;
        self.have > 0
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
    pub fn seek(&mut self, at: u64) {
        (self.next, self.at, self.have) = (at, 0, 0);
    }
}
