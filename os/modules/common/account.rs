//! Доступ к файлам платы по FTP и SMB: открыть, закрыть, сменить имя и пароль, забыть их.
//!
//! Делают это в трёх местах — на плашке сети, в «Настройках» и командой `share`, — а правило у всех одно, поэтому оно здесь. ЗАКРЫТЬ — значит только закрыть:
//! имя и пароль ОС помнит, и открыть снова можно одним нажатием. Стирает их отдельное дело, ЗАБЫТЬ.
//!
//! Настройки службы (`smb.…` или `ftp.…`): `user`, `password` (тайная) и `open`: `no` — закрыто, нет её — открыто, если есть имя и пароль.
#![allow(dead_code)] // каждому из трёх мест нужно не всё
use os::{Error, Result, alloc::format, settings::Settings};

/// Настройки одной службы: `smb` или `ftp`.
pub struct Account<'a>(pub &'a Settings, pub &'a str);

impl Account<'_> {
    fn clear(&self, what: &str) -> Result {
        match self.0.remove(&format!("{}.{what}", self.1)) {
            Err(Error::NOT_FOUND) => Ok(()),
            done => done,
        }
    }
    /// Есть ли и имя, и пароль. Самого пароля чужому не прочесть, но что он есть, в списке настроек видно.
    pub fn known(&self) -> bool {
        let start = format!("{}.", self.1);
        let all = self.0.list(&start).unwrap_or_default();
        let has = |what: &str| all.iter().any(|one| one.key[start.len()..] == *what && (one.secret || !one.value.is_empty()));
        has("user") && has("password")
    }
    /// Открыть с прежними именем и паролем.
    pub fn open(&self) -> Result {
        self.clear("open")
    }
    /// Закрыть. Имя и пароль остаются.
    pub fn close(&self) -> Result {
        self.0.set(&format!("{}.open", self.1), "no")
    }
    /// Новые имя и пароль — и открыть.
    pub fn set(&self, user: &str, password: &str) -> Result {
        // Прежний пароль — первым долой: иначе был бы миг, когда новое имя подходит к старому паролю.
        self.clear("password")?;
        self.0.set(&format!("{}.user", self.1), user)?;
        self.clear("open")?;
        self.0.set_secret(&format!("{}.password", self.1), password)
    }
    /// Забыть имя и пароль. Доступ при этом закрывается: без них открывать его некому.
    pub fn forget(&self) -> Result {
        self.clear("password")?;
        self.clear("user")?;
        self.clear("open")
    }
}
