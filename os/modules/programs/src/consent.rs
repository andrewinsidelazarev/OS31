//! Что разрешил пользователь. Лежит на диске ОС, где приложения писать не могут (`book.rs`).
//!
//! Строка файла: SHA-256 программы, её имя и права, через пробел. Незнакомая или испорченная строка — не разрешение.
use crate::{
    app::About,
    book::{Book, Row},
    hex::{Mark, from_letters, letters},
};
use os::{
    Error, Result,
    alloc::{format, string::String},
    files::Files,
};

/// Больше не помним: самое старое разрешение уходит, и о той программе спросят снова.
const LIMIT: usize = 200;

#[derive(Clone)]
pub struct Consent {
    pub mark: Mark,
    pub name: String,
    pub rights: String,
}
impl Row for Consent {
    fn read(line: &str) -> Option<Consent> {
        let mut parts = line.splitn(3, ' ');
        let (mark, name, rights) = (from_letters(parts.next()?)?, parts.next()?, parts.next()?);
        (!name.is_empty() && !rights.is_empty()).then(|| Consent { mark, name: name.into(), rights: rights.into() })
    }
    fn line(&self) -> String {
        format!("{} {} {}\n", letters(&self.mark), self.name, self.rights)
    }
}

pub struct Consents(Book<Consent>);
impl Consents {
    pub const fn new() -> Consents {
        Consents(Book::new("/sys/programs.txt", "/sys/programs.new"))
    }
    pub fn allowed(&mut self, files: &Files, mark: &Mark, about: &About) -> Result<bool> {
        Ok(about.rights.is_empty() || self.0.rows(files)?.iter().any(|known| known.mark == *mark && known.rights == about.rights()))
    }
    pub fn at(&mut self, files: &Files, index: usize) -> Result<Consent> {
        self.0.rows(files)?.get(index).cloned().ok_or(Error::NOT_FOUND)
    }
    pub fn allow(&mut self, files: &Files, mark: Mark, about: &About) -> Result {
        if self.allowed(files, &mark, about)? {
            return Ok(());
        }
        let mut next = self.0.rows(files)?.clone();
        next.drain(..next.len().saturating_sub(LIMIT - 1));
        next.push(Consent { mark, name: about.name.clone(), rights: about.rights() });
        self.0.save(files, next) // не записали — значит, и не разрешали
    }
    pub fn forget(&mut self, files: &Files, mark: &[u8]) -> Result {
        let mut next = self.0.rows(files)?.clone();
        let at = next.iter().position(|known| known.mark == mark).ok_or(Error::NOT_FOUND)?;
        next.remove(at);
        self.0.save(files, next)
    }
}
