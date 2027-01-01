//! Открытый архив (`abi/archive.h`): его оглавление и труба, по которой файл из него идёт от модуля к программе.
//!
//! ```text
//!   модуль ──CODEC_ARCHIVE_PUT──▶ [ один кусок запаса ] ──ARCHIVE_READ──▶ программа
//!          ◀──номер файла (ответ на CODEC_ARCHIVE_WAIT)── программе понадобился другой файл или место раньше
//! ```
//! ЗАПАС — ОДИН КУСОК. Пока программа пишет его на диск, модуль распаковывает следующий: в плате два ядра, и работа идёт на обоих. Больше держать
//! незачем: программа, которой нужен весь файл, заберёт его, а брошенный файл не займёт много памяти.
//!
//! ПЕРЕХОД НАЗАД. Сжатый файл читается только с начала, поэтому ради места, которое уже прошли, модуль начинает его заново, а мы
//! выбрасываем лишнее. Так же выбрасываем то, что стоит до нужного места.
use os::{Error, Request, Result, abi::*, alloc::vec::Vec};

/// Одна запись списка вместе с путём, байтов.
fn step(entry: &[u8]) -> Option<usize> {
    let name = usize::from(u16::from_le_bytes([*entry.get(14)?, *entry.get(15)?]));
    Some((size_of::<archive_entry>() + name).next_multiple_of(4))
}

#[derive(Default)]
pub struct Pack {
    /// Оглавление, каким его прислал модуль. Отдали программе — забываем.
    list: Vec<u8>,
    count: u32,
    /// Какой файл сейчас идёт.
    entry: Option<u32>,
    /// Файл, о котором модуль ещё не слышал.
    order: Option<u32>,
    /// Запас: готовые байты, с какого из них они ещё нужны и какое это место файла.
    ready: Vec<u8>,
    from: usize,
    at: u64,
    /// Кусок, которому пока нет места.
    put: Option<Request>,
    /// Модуль ждёт, какой файл понадобится. Чем кончился прошлый — в `end`.
    wait: Option<Request>,
    end: Option<Result>,
    /// Программа ждёт байтов.
    read: Option<Request>,
    /// Модуля больше нет: закончился сам или сломался.
    over: Option<Error>,
}

impl Pack {
    /// Модуль стоит, потому что ждёт нас, а не думает слишком долго.
    pub fn holds(&self) -> bool {
        self.put.is_some() || self.wait.is_some()
    }

    // ---- Модуль ----

    /// Кусок оглавления. Пути пришли из чужого архива: проверяем, что ни один не выведет из папки, где их покажут.
    pub fn add(&mut self, request: &Request, data: &[u8]) -> Result {
        let (from, size) = (self.list.len(), request.in_size());
        self.list.try_reserve(size).map_err(|_| Error::NO_MEMORY)?;
        os::spare(size)?;
        self.list.resize(from + size, 0);
        if !super::take(request, data, &mut self.list[from..]) {
            return Err(Error::BAD_VALUE);
        }
        let mut rest = &self.list[from..];
        while !rest.is_empty() {
            let one = step(rest).and_then(|step| rest.get(..step)).ok_or(Error::BAD_VALUE)?;
            let head = size_of::<archive_entry>();
            let name = core::str::from_utf8(&one[head..head + usize::from(u16::from_le_bytes([one[14], one[15]]))]).map_err(|_| Error::BAD_VALUE)?;
            if name.split('/').any(|part| matches!(part, "" | "." | "..")) || name.contains(['\0', '\\']) {
                return Err(Error::BAD_VALUE);
            }
            if self.count == ARCHIVE_ENTRIES {
                return Err(Error::TOO_BIG);
            }
            self.count += 1;
            rest = &rest[one.len()..];
        }
        Ok(())
    }
    /// Оглавление всё: сколько в нём записей и байтов.
    pub fn told(&self) -> [u32; 2] {
        [self.count, self.list.len() as u32]
    }
    /// Очередной кусок файла.
    pub fn put(&mut self, request: Request) {
        if request.in_size() == 0 || request.in_size() > CODEC_ARCHIVE_LIMIT as usize || self.entry.is_none() {
            let _ = request.refuse(Error::BAD_VALUE);
            return;
        }
        self.put = Some(request);
        self.pump();
    }
    /// Файл кончился, `how` — чем. Модуль ждёт следующего.
    pub fn wait(&mut self, request: Request, how: Result) {
        (self.wait, self.end) = (Some(request), Some(how));
        self.pump();
    }
    /// Модуля больше нет.
    pub fn over(&mut self, why: Error) {
        self.over = Some(why);
        (self.put, self.wait) = (None, None);
        self.pump();
    }

    // ---- Программа ----

    pub fn list(&mut self, request: Request) {
        let from = (request.arg()[1] as usize).min(self.list.len());
        let part = &self.list[from..];
        let part = &part[..part.len().min(request.out_size())];
        let end = from + part.len() == self.list.len();
        if request.reply(0, [part.len() as u32, 0, 0, 0], part).is_ok() && end {
            self.list = Vec::new();
        }
    }
    pub fn read(&mut self, request: Request) {
        let [_, entry, low, high] = request.arg();
        if entry >= self.count || request.out_size() == 0 || self.read.as_ref().is_some_and(|old| !old.given_up()) {
            let _ = request.refuse(Error::BAD_VALUE);
            return;
        }
        if self.entry != Some(entry) || (u64::from(high) << 32 | u64::from(low)) < self.at {
            (self.entry, self.order) = (Some(entry), Some(entry));
            self.ready.clear();
            (self.from, self.at) = (0, 0);
        }
        self.read = Some(request);
        self.pump();
    }
    /// Программа закрыла архив или ушла: все, кто ждёт, больше не ждут. Модуль по отказу поймёт, что работа не нужна.
    pub fn close(&mut self) {
        for one in [self.put.take(), self.wait.take(), self.read.take()].into_iter().flatten() {
            let _ = one.refuse(Error::STOPPED);
        }
    }
    /// Раз в секунду: программа могла не дождаться и уйти.
    pub fn tick(&mut self) {
        self.read.take_if(|read| read.given_up());
    }

    /// Протолкнуть всё, что можно: номер файла — модулю, его кусок — в запас, запас — программе.
    fn pump(&mut self) {
        if let Some(entry) = self.order {
            // Модуль занят прежним файлом: на его кусок отвечаем «хватит», и он придёт за номером.
            if let Some(put) = self.put.take() {
                let _ = put.reply(0, [1, 0, 0, 0], &[]);
            }
            match self.wait.take() {
                Some(wait) => {
                    (self.order, self.end) = (None, None);
                    let _ = wait.reply(0, [entry, 0, 0, 0], &[]);
                }
                None => {
                    if let Some(why) = self.over {
                        self.read.take().map(|read| read.refuse(why));
                    }
                    return;
                }
            }
        }
        loop {
            if let Some(read) = &self.read {
                let [_, _, low, high] = read.arg();
                let skip = (u64::from(high) << 32 | u64::from(low)).saturating_sub(self.at).min((self.ready.len() - self.from) as u64);
                self.at += skip;
                self.from += skip as usize;
            }
            if self.from < self.ready.len() {
                let Some(read) = self.read.take() else { return };
                let part = &self.ready[self.from..];
                let part = &part[..part.len().min(read.out_size())];
                let size = part.len();
                // Программа могла уйти, не дождавшись: тогда байты остаются для её следующего вызова.
                if read.reply(0, [size as u32, 0, 0, 0], part).is_ok() {
                    self.from += size;
                    self.at += size as u64;
                }
            } else if let Some(put) = self.put.take() {
                // Место под кусок берём один раз и дальше только переписываем.
                self.ready.clear();
                self.from = 0;
                let size = put.in_size();
                if self.ready.try_reserve(size).is_err() {
                    let _ = put.refuse(Error::NO_MEMORY);
                    continue;
                }
                self.ready.resize(size, 0);
                let taken = super::take(&put, &[], &mut self.ready);
                if !taken {
                    self.ready.clear();
                }
                let _ = if taken { put.reply(0, [0; 4], &[]) } else { put.refuse(Error::BAD_VALUE) };
            } else {
                let how = match (self.over, self.end) {
                    (Some(why), _) => Err(why),
                    (None, Some(how)) => how,
                    (None, None) => return,
                };
                let Some(read) = self.read.take() else { return };
                let _ = match how {
                    Ok(()) => read.reply(0, [0; 4], &[]),
                    Err(why) => {
                        // Диск мог отказать на миг: спросят снова — начнём файл заново.
                        self.entry = None;
                        read.refuse(why)
                    }
                };
                return;
            }
        }
    }
}
