//! Список на диске самой ОС: разрешения, происхождение программ, копии в кэше. Строка файла — одна запись.
//!
//! НЕ ПРОЧЛОСЬ — НЕ ЗНАЧИТ «ПУСТО». Файла нет — список пуст: ОС новая. А любая другая ошибка — это отказ тому, кто спросил, и в следующий раз список
//! читается снова. Счесть его пустым нельзя: первая же новая запись стёрла бы на диске все прежние решения человека.
use os::{
    Error, Result,
    abi::*,
    alloc::{string::String, vec::Vec},
    files::Files,
};

pub trait Row: Sized {
    /// Незнакомая или испорченная строка — `None`: одна такая не портит остальных.
    fn read(line: &str) -> Option<Self>;
    /// Вместе с концом строки.
    fn line(&self) -> String;
}

pub struct Book<T> {
    path: &'static str,
    /// Сюда пишется новый список. Отключат питание посередине — останется прежний.
    new: &'static str,
    rows: Option<Vec<T>>,
}
impl<T: Row> Book<T> {
    pub const fn new(path: &'static str, new: &'static str) -> Book<T> {
        Book { path, new, rows: None }
    }
    pub fn rows(&mut self, files: &Files) -> Result<&Vec<T>> {
        if self.rows.is_none() {
            let raw = match files.read(self.path) {
                Err(Error::NOT_FOUND) => Vec::new(),
                other => other.inspect_err(|why| os::warn!("{} was not read: {why}", self.path))?,
            };
            self.rows = Some(raw.split(|&byte| byte == b'\n').filter_map(|line| T::read(core::str::from_utf8(line).ok()?)).collect());
        }
        self.rows.as_ref().ok_or(Error::IO)
    }
    /// Записать новый список и только потом запомнить его. Не записалось — в силе прежний.
    pub fn save(&mut self, files: &Files, rows: Vec<T>) -> Result {
        let text: String = rows.iter().map(|row| row.line()).collect();
        let file = files.file(self.new, FILES_FOR_WRITE | FILES_CREATE | FILES_EMPTY)?;
        file.write_at(0, text.as_bytes())?;
        file.close()?;
        files.replace(self.new, self.path)?;
        self.rows = Some(rows);
        Ok(())
    }
}
