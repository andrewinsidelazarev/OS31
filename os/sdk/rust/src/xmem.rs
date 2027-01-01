//! Внешняя память для временных данных. В описании программы достаточно `wants xmem 1.0`.
//! Храните здесь только то, что можно восстановить. При смене сеанса драйвера блок может пропасть.
//!
//! ```ignore
//! use os::xmem::{Memory, PAGE};
//! let memory = Memory::open()?;
//! let pages = memory.alloc(2)?;
//! pages.write(PAGE - 2, b"abcd")?;
//! let mut data = [0; 4];
//! pages.read(PAGE - 2, &mut data)?;
//! ```
use crate::{Call, Error, Result, Service, abi::*};
use core::{cell::Cell, ops::Range, time::Duration};

fn request<'a>(code: u32, timeout: Option<Duration>) -> Call<'a> {
    let call = Call::new(code);
    if let Some(time) = timeout { call.timeout(time) } else { call }
}

/// Размер логической страницы в байтах у всех драйверов.
pub const PAGE: usize = XMEM_PAGE as usize;

/// Связь со службой `xmem` для получения одного блока страниц.
pub struct Memory {
    service: Service,
    timeout: Option<Duration>,
    driver: u32,
}

/// Состояние на момент запроса. Пока программа решает, сколько взять, свободных страниц может стать меньше.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Info {
    /// Сколько страниц доступно приложениям, включая уже занятые.
    pub total: usize,
    pub free: usize,
    pub page_size: usize,
    pub session: u32,
}

impl Info {
    fn from_reply([total, free, page_size, session]: [u32; 4]) -> Result<Self> {
        if page_size != XMEM_PAGE || free > total {
            return Err(Error::IO);
        }
        Ok(Info { total: total as usize, free: free as usize, page_size: page_size as usize, session })
    }
}

impl Memory {
    /// По умолчанию драйвер выбирает служба.
    pub fn open() -> Result<Self> {
        Service::open("xmem").map(|service| Self { service, driver: XMEM_AUTO, timeout: None })
    }

    /// Ограничение ожидания одного вызова, включая получение блока, каждую
    /// страницу и возврат. По умолчанию ждём без ограничения. После тайм-аута
    /// обмена блок больше не используется, поскольку запись могла пройти частично.
    #[must_use]
    pub fn with_timeout(mut self, time: Duration) -> Self {
        self.timeout = Some(time);
        self
    }

    /// Запрашивать память у конкретного драйвера (`abi::XMEM_EVO`, `abi::XMEM_SPRAM`).
    /// Ноль возвращает автоматический выбор.
    #[must_use]
    pub fn with_driver(mut self, driver: u32) -> Self {
        self.driver = driver;
        self
    }

    pub fn info(&self) -> Result<Info> {
        Info::from_reply(self.service.call(request(XMEM_INFO, self.timeout).args([0, self.driver, 0, 0]))?.ret)
    }

    /// Карта памяти выбранного драйвера. Возвращает состояние на момент снимка и длину карты в байтах, по одному на страницу.
    /// Биты 0–5 описывают назначение, бит 6 означает доступность в сеансе, бит 7 — выдачу клиенту.
    pub fn map(&self, out: &mut [u8]) -> Result<(Info, usize)> {
        if out.len() > u32::MAX as usize {
            return Err(Error::TOO_BIG);
        }
        let answer = self.service.call(request(XMEM_MAP, self.timeout).args([0, self.driver, 0, 0]).receive(out))?;
        Ok((Info::from_reply(answer.ret)?, answer.size))
    }

    /// Взять сразу `count` страниц. Блок забирает связь себе, для следующего откройте новую.
    /// Так каждый блок получит собственное извещение о перезапуске службы.
    pub fn alloc(self, count: usize) -> Result<Pages> {
        if count == 0 {
            return Err(Error::BAD_VALUE);
        }
        let bytes = count.checked_mul(PAGE).ok_or(Error::TOO_BIG)?;
        let count = u32::try_from(count).map_err(|_| Error::TOO_BIG)?;
        let [handle, session, driver, _] = self.service.call(request(XMEM_ALLOC, self.timeout).args([count, self.driver, 0, 0]))?.ret;
        Ok(Pages { service: self.service, handle: Cell::new(Some(handle)), session, driver, bytes, timeout: self.timeout })
    }
}

/// Блок страниц. При выходе из области видимости возвращается службе.
///
/// Смещения в байтах от начала блока. Один вызов может пересечь границы страниц.
/// Если служба отказала в середине, начало уже могло быть прочитано или записано.
/// При отзыве блока придёт `BAD_HANDLE`, при перезапуске службы — `RESTARTED`.
#[must_use]
pub struct Pages {
    service: Service,
    timeout: Option<Duration>,
    handle: Cell<Option<u32>>,
    session: u32,
    driver: u32,
    bytes: usize,
}

impl Pages {
    /// Сколько байтов было выдано.
    pub fn len(&self) -> usize {
        self.bytes
    }

    /// Сеанс драйвера, в котором выдали страницы.
    pub fn session(&self) -> u32 {
        self.session
    }

    /// Драйвер, выдавший этот блок, в том числе при автоматическом выборе.
    pub fn driver(&self) -> u32 {
        self.driver
    }

    /// Прочитать ровно `to.len()` байтов. Короткий ответ — ошибка.
    pub fn read(&self, offset: usize, to: &mut [u8]) -> Result {
        self.parts(offset, to.len(), |arg, range| {
            let part = &mut to[range];
            let answer = self.service.call(request(XMEM_READ, self.timeout).args(arg).receive(part))?;
            if answer.size == part.len() { Ok(()) } else { Err(Error::IO) }
        })
    }

    /// Записать все байты из `from`, в том числе в середину страницы.
    pub fn write(&self, offset: usize, from: &[u8]) -> Result {
        self.parts(offset, from.len(), |arg, range| self.service.call(request(XMEM_WRITE, self.timeout).args(arg).send(&from[range])).map(drop))
    }

    fn parts(&self, offset: usize, size: usize, mut send: impl FnMut([u32; 4], Range<usize>) -> Result) -> Result {
        let handle = self.handle.get().ok_or(Error::BAD_HANDLE)?;
        // Проверяем весь диапазон заранее, чтобы выход за конец не оставлял половину записи.
        if offset.checked_add(size).is_none_or(|end| end > self.bytes) {
            return Err(Error::BAD_VALUE);
        }
        let mut done = 0;
        while done < size {
            let at = offset + done;
            let skip = at % PAGE;
            let next = done + (PAGE - skip).min(size - done);
            let result = send([handle, (at / PAGE) as u32, skip as u32, 0], done..next);
            if matches!(result, Err(Error::BAD_HANDLE | Error::RESTARTED)) || self.timeout.is_some() && result == Err(Error::TIMEOUT) {
                // Ядро сообщает о перезапуске один раз. Старый номер нельзя посылать даже из Drop.
                // После тайм-аута закрытие связи вернёт страницы через Message::Gone.
                self.handle.set(None);
            }
            result?;
            done = next;
        }
        Ok(())
    }

    /// Вернуть блок и узнать результат. Автоматический возврат об ошибке сообщить не может.
    pub fn free(self) -> Result {
        self.release()
    }

    fn release(&self) -> Result {
        let handle = self.handle.take().ok_or(Error::BAD_HANDLE)?;
        self.service.call(request(XMEM_FREE, self.timeout).args([handle, 0, 0, 0])).map(drop)
    }
}

impl Drop for Pages {
    fn drop(&mut self) {
        let _ = self.release();
    }
}
