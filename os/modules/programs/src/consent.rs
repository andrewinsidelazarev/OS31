//! Что разрешил пользователь. Лежит на диске ОС, где приложения писать не могут.
//!
//! Строка файла: SHA-256 программы, её имя и права, через пробел. Незнакомая или испорченная строка — не разрешение.
use crate::{
    app::About,
    hex::{Mark, from_letters, letters},
};
use os::{
    Error, Result,
    abi::*,
    alloc::{format, string::String, vec::Vec},
    files::Files,
};

const PATH: &str = "/sys/programs.txt";
const NEW: &str = "/sys/programs.new";
/// Больше не помним: самое старое разрешение уходит, и о той программе спросят снова.
const LIMIT: usize = 200;

pub struct Consent {
    pub mark: Mark,
    pub name: String,
    pub rights: String,
}
pub struct Consents(Vec<Consent>);

fn line(text: &str) -> Option<Consent> {
    let mut parts = text.splitn(3, ' ');
    let (mark, name, rights) = (from_letters(parts.next()?)?, parts.next()?, parts.next()?);
    (!name.is_empty() && !rights.is_empty()).then(|| Consent { mark, name: name.into(), rights: rights.into() })
}

impl Consents {
    pub fn load(files: &Files) -> Consents {
        let text = files.read(PATH).unwrap_or_default();
        Consents(core::str::from_utf8(&text).unwrap_or("").lines().filter_map(line).collect())
    }
    pub fn allowed(&self, mark: &Mark, about: &About) -> bool {
        about.rights.is_empty() || self.0.iter().any(|known| known.mark == *mark && known.rights == about.rights())
    }
    pub fn at(&self, index: usize) -> Option<&Consent> {
        self.0.get(index)
    }
    pub fn allow(&mut self, files: &Files, mark: Mark, about: &About) -> Result {
        if self.allowed(&mark, about) {
            return Ok(());
        }
        let mut next: Vec<Consent> = core::mem::take(&mut self.0);
        let old = next.len().saturating_sub(LIMIT - 1);
        let gone: Vec<Consent> = next.drain(..old).collect();
        next.push(Consent { mark, name: about.name.clone(), rights: about.rights() });
        let saved = save(files, &next);
        if saved.is_err() {
            next.pop(); // не записали — значит, и не разрешали
            next.splice(0..0, gone);
        }
        self.0 = next;
        saved
    }
    pub fn forget(&mut self, files: &Files, mark: &[u8]) -> Result {
        let at = self.0.iter().position(|known| known.mark == mark).ok_or(Error::NOT_FOUND)?;
        let old = self.0.remove(at);
        let saved = save(files, &self.0);
        if saved.is_err() {
            self.0.insert(at, old);
        }
        saved
    }
}

/// Записать рядом и подменить: отключат питание посередине — останется прежний файл.
fn save(files: &Files, list: &[Consent]) -> Result {
    let text: String = list.iter().map(|one| format!("{} {} {}\n", letters(&one.mark), one.name, one.rights)).collect();
    let file = files.file(NEW, FILES_FOR_WRITE | FILES_CREATE | FILES_EMPTY)?;
    file.write_at(0, text.as_bytes())?;
    file.close()?;
    files.rename(NEW, PATH)
}
