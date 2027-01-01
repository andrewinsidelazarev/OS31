//! Архив ZIP прямо из сети: приложение — папка, поэтому выкладывают его архивом. Нужен из него один файл, `program.elf`, а картинки и звуки могут занимать
//! сколько угодно, поэтому архив целиком в памяти не держим: читаем файл за файлом, ненужные пропускаем.
use crate::{
    codes::{Bits, Feed},
    inflate::inflate,
};
use core::time::Duration;
use os::{Error, Request, Result, abi::*, alloc::string::String, alloc::vec, alloc::vec::Vec, http::Reply};

/// Байты, которые шлёт сервер.
pub struct Stream<'r> {
    reply: Reply,
    /// Кто ждёт ответа: ушёл — и скачивать незачем.
    request: &'r Request,
    silence: Duration,
    ready: Vec<u8>,
    at: usize,
    /// Столько байтов ещё можно взять: у файла в архиве есть конец, а у потока за ним — следующий файл.
    left: u64,
    trouble: Option<Error>,
}
impl Feed for &mut Stream<'_> {
    fn byte(&mut self) -> Option<u8> {
        if self.left == 0 || self.at == self.ready.len() && !self.more() {
            return None;
        }
        self.left -= 1;
        self.at += 1;
        Some(self.ready[self.at - 1])
    }
}
impl<'r> Stream<'r> {
    pub fn new(reply: Reply, request: &'r Request, silence: Duration) -> Stream<'r> {
        Stream { reply, request, silence, ready: Vec::new(), at: 0, left: u64::MAX, trouble: None }
    }
    /// Принять ещё кусок. `false` — всё или ошибка: какая, скажет `sound`.
    fn more(&mut self) -> bool {
        if self.trouble.is_none() && self.request.given_up() {
            self.trouble = Some(Error::STOPPED);
        }
        if self.trouble.is_some() {
            return false;
        }
        self.ready.resize(16 * 1024, 0);
        self.at = 0;
        let got = self.reply.read(&mut self.ready, self.silence).unwrap_or_else(|why| {
            self.trouble = Some(why);
            0
        });
        self.ready.truncate(got);
        got > 0
    }
    /// Не оборвалась ли связь.
    fn sound(&self) -> Result {
        self.trouble.map_or(Ok(()), Err)
    }
    /// Ровно `count` байтов; `None` — столько уже нет.
    fn take(&mut self, count: usize) -> Result<Option<Vec<u8>>> {
        let mut out = vec![0; count];
        let mut from = self;
        for place in &mut out {
            match from.byte() {
                Some(byte) => *place = byte,
                None => return from.sound().map(|()| None),
            }
        }
        Ok(Some(out))
    }
    /// Начало потока, не забирая его: по нему видно, что прислали.
    pub fn starts(&mut self, with: &[u8]) -> Result<bool> {
        if self.at == self.ready.len() {
            self.more();
        }
        self.sound()?;
        Ok(self.ready[self.at..].starts_with(with))
    }
    /// Всё до конца. `None` — больше, чем бывает программа.
    pub fn rest(&mut self) -> Result<Option<Vec<u8>>> {
        let mut out = Vec::new();
        loop {
            if self.at == self.ready.len() && !self.more() {
                return self.sound().map(|()| Some(out));
            }
            if out.len() + self.ready.len() > PROGRAMS_FILE_LIMIT as usize {
                return Ok(None);
            }
            out.try_reserve(self.ready.len()).map_err(|_| Error::NO_MEMORY)?;
            out.extend_from_slice(&self.ready[self.at..]);
            self.at = self.ready.len();
        }
    }
    /// Следующая программа архива. `None` — больше нет или архив не читается: сверять тогда не с чем.
    pub fn program(&mut self) -> Result<Option<Vec<u8>>> {
        loop {
            self.left = u64::MAX;
            let Some(head) = self.take(30)?.filter(|head| head.starts_with(b"PK\x03\x04")) else { return Ok(None) };
            let half = |at: usize| u16::from_le_bytes([head[at], head[at + 1]]);
            let word = |at: usize| u32::from_le_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]);
            let (flags, method, packed) = (half(6), half(8), word(18));
            let Some(name) = self.take(usize::from(half(26)))? else { return Ok(None) };
            if self.take(usize::from(half(28)))?.is_none() || flags & 1 != 0 {
                return Ok(None); // оборван или под паролем
            }
            let name = String::from_utf8_lossy(&name).replace('\\', "/").to_ascii_lowercase();
            // Архиватор, который пишет на ходу, ставит размер после файла. Где такой файл кончается, знает только распаковщик.
            let blind = flags & 8 != 0 && packed == 0;
            self.left = if blind { u64::MAX } else { u64::from(packed) };
            let mut out = Vec::new();
            if name == "program.elf" || name.ends_with(".app/program.elf") {
                match method {
                    0 if !blind => out = self.take(self.left.min(u64::from(PROGRAMS_FILE_LIMIT)) as usize)?.unwrap_or_default(),
                    8 => inflate(&mut Bits::new(&mut *self), |byte| {
                        let fits = out.len() < PROGRAMS_FILE_LIMIT as usize && (out.len() < out.capacity() || out.try_reserve(64 * 1024).is_ok());
                        if fits {
                            out.push(byte);
                        }
                        fits
                    })?,
                    _ => return Ok(None),
                }
                self.sound()?;
                return Ok(Some(out));
            }
            if blind {
                return Ok(None);
            }
            // Пропустить ненужное: целыми кусками, а не по байту.
            while self.left > 0 {
                if self.at == self.ready.len() && !self.more() {
                    return self.sound().map(|()| None);
                }
                let skip = self.left.min((self.ready.len() - self.at) as u64);
                self.left -= skip;
                self.at += skip as usize;
            }
        }
    }
}
