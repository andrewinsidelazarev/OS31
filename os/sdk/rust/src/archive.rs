//! Архивы: ZIP, RAR, LHA и другие, для которых есть модуль.
//!
//! Читать файлы из архива можно и без этого: `files` показывает его папкой, `/evo/GAMES.ZIP/ELITE/readme.txt`. Здесь — для тех, кому нужен весь
//! архив сразу. `Unpack` раскладывает его по диску, а `Pack` — упаковывает файлы в ZIP. `Archive` — сам архив у службы `formats` (`abi/archive.h`), `Tree` — его оглавление.
//!
//! В описании модуля нужно `wants archive 1.0`; для `Pack` — только `needs files 2.4`.
mod deflate;
mod tree;
mod unpack;
mod zip;

pub use tree::{Node, Tree};
pub use unpack::{Loss, Trouble, Unpack};
pub use zip::Pack;

use crate::{Call, Error, Result, Service, abi::*, codec::room, time::Clock};
use alloc::{string::String, vec::Vec};
use core::{
    sync::atomic::{AtomicU32, Ordering::Relaxed},
    time::Duration,
};

/// Служба форматов держит всего несколько открытых архивов (`ARCHIVE_LIMIT`): столько раз ждём, пока освободится место, и подолгу ли.
const PATIENCE: u32 = 100;
const PAUSE: Duration = Duration::from_millis(50);
/// Сколько потоков этой программы ждут такого места: тогда тот, кто держит архив просто так, отпускает его сразу.
pub static CROWD: AtomicU32 = AtomicU32::new(0);

/// Архив, который открывается сам, когда из него читают.
pub struct Archive {
    path: String,
    link: Option<Service>,
    number: Option<u32>,
    /// Сколько в нём записей и байтов списка. Открыли снова, а числа другие — это уже другой архив.
    size: Option<[u32; 2]>,
}
impl Archive {
    pub fn new(path: &str) -> Archive {
        Archive { path: path.into(), link: None, number: None, size: None }
    }
    /// Открыт ли он сейчас: такой файл нельзя ни стереть, ни переписать.
    pub fn is_open(&self) -> bool {
        self.number.is_some()
    }
    fn open(&mut self) -> Result<u32> {
        if let Some(number) = self.number {
            return Ok(number);
        }
        let mut tries = 0;
        let ret = loop {
            if self.link.is_none() {
                self.link = Some(Service::open("archive")?);
            }
            let Some(link) = &self.link else { return Err(Error::ABSENT) };
            match link.call(Call::new(ARCHIVE_OPEN).send(self.path.as_bytes())) {
                Ok(answer) => break answer.ret,
                // Служба форматов перезапустилась: это весть о прошлом разе.
                Err(Error::RESTARTED) if tries < PATIENCE => {}
                Err(Error::FULL) if tries < PATIENCE => {
                    CROWD.fetch_add(1, Relaxed);
                    crate::sleep(PAUSE);
                    CROWD.fetch_sub(1, Relaxed);
                }
                Err(why) => return Err(why),
            }
            tries += 1;
        };
        let [number, count, bytes, _] = ret;
        self.number = Some(number);
        if *self.size.get_or_insert([count, bytes]) != [count, bytes] {
            self.close();
            return Err(Error::NO_MEDIA);
        }
        Ok(number)
    }
    pub fn close(&mut self) {
        if let (Some(number), Some(link)) = (self.number.take(), &self.link) {
            let _ = link.call(Call::new(ARCHIVE_CLOSE).args([number, 0, 0, 0]));
        }
    }
    /// Оглавление. `ABSENT` — это не архив или он испорчен, `DENIED` — закрыто паролем и оно.
    pub fn tree(&mut self) -> Result<Tree> {
        self.close(); // список отдают один раз
        let number = self.open().map_err(|why| if why == Error::BAD_VALUE { Error::ABSENT } else { why })?;
        let Some([_, bytes]) = self.size else { return Err(Error::ABSENT) };
        let mut list: Vec<u8> = room(bytes as usize)?;
        let mut at = 0;
        while at < list.len() {
            let Some(link) = &self.link else { return Err(Error::ABSENT) };
            let end = list.len().min(at + 32768);
            match link.call(Call::new(ARCHIVE_LIST).args([number, at as u32, 0, 0]).receive(&mut list[at..end]))?.size {
                0 => return Err(Error::IO),
                size => at += size,
            }
        }
        let zone = Clock::open().ok().and_then(|clock| clock.now()).map_or(0, |now| now.zone);
        Tree::new(list, zone)
    }
    /// Байты файла `entry` с места `at`, уже распакованные. 0 — он кончился, и сумма его сошлась: пока её нет, прочитанное может быть и
    /// испорченным. `BAD_VALUE` — файл испорчен.
    pub fn read(&mut self, entry: u32, at: u64, to: &mut [u8]) -> Result<usize> {
        let again = self.number.is_some();
        match self.part(entry, at, to) {
            // Модуль формата упал или служба форматов перезапустилась. Архив ещё могли закрыть и за нас, а диск — исчезнуть и вернуться: Evo сбросили,
            // карту вынули и вставили. Открываем снова, но только раз.
            Err(why @ (Error::BAD_MODULE | Error::TIMEOUT | Error::RESTARTED | Error::STOPPED | Error::BAD_HANDLE | Error::NO_MEDIA)) => {
                self.close();
                if !again {
                    return Err(if why == Error::NO_MEDIA { why } else { Error::BAD_VALUE });
                }
                let got = self.part(entry, at, to);
                got.map_err(|why| {
                    self.close();
                    if matches!(why, Error::BAD_MODULE | Error::TIMEOUT) { Error::BAD_VALUE } else { why }
                })
            }
            done => done,
        }
    }
    fn part(&mut self, entry: u32, at: u64, to: &mut [u8]) -> Result<usize> {
        let number = self.open()?;
        let Some(link) = &self.link else { return Err(Error::ABSENT) };
        link.call(Call::new(ARCHIVE_READ).args([number, entry, at as u32, (at >> 32) as u32]).receive(to)).map(|answer| answer.size)
    }
}
impl Drop for Archive {
    fn drop(&mut self) {
        self.close();
    }
}
