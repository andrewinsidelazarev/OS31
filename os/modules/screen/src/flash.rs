//! Микросхема flash платы Tang: ядро ОС в её слоте 4.
//!
//! **Дорога.** Сам S31 до этой микросхемы не достаёт: её выводы — у ПЛИС. Но пока в ПЛИС ядро TS-Config, есть мост: буфер на 64 байта и приказ
//! «передай во flash столько-то байтов из буфера, а потом прими столько-то». Команды самой flash — прочитать, стереть, записать — собираем
//! здесь.
//!
//! **Как она устроена.** Записать можно только ноль поверх единицы. Единицы возвращает стирание, а стирается сразу блок в 64 КБ. Пишут
//! страницами по 256 байтов. И то и другое длится долго, и всё это время микросхема отвечает только на один вопрос — готова ли она.
//!
//! **Линия ошибается.** Контрольной суммы у линии к Tang нет. Поэтому буфер моста перед каждым приказом читаем обратно: испорченный адрес
//! стёр бы чужое. А записанный блок сверяем целиком; не сошёлся — стираем и пишем заново.
//!
//! **Питание может пропасть.** BL616 грузит в ПЛИС то, что найдёт в слоте. Первая страница ядра, по которой его узнают, стирается первой, а
//! пишется последней. Поэтому недописанное ядро выглядит как пустой слот, и ОС честно скажет, что ядра там нет.
use crate::link::{Done, Link, Timer, core_ts, nap};
use os::{
    abi::{SCREEN_SLOT_PIECE, SCREEN_SLOT_PLACES, SCREEN_SLOT_STEP},
    alloc::{vec, vec::Vec},
};

/// Слот 4: где он и какого размера. Рядом лежат другие ядра и настройки TS-Config: мимо него не пишем никогда.
pub const SLOT: u32 = 4 * 0x10_0000;
pub const ROOM: usize = 0x10_0000;
/// Стирается сразу столько.
pub const BLOCK: usize = 0x1_0000;
/// Пишется за раз не больше.
const PAGE: usize = 256;
/// Буфер моста.
const BUFFER: usize = 64;
/// Столько читаем и сверяем за раз.
const PIECE: usize = 4096;

// Команды flash.
const PROGRAM: u8 = 0x02;
const READ: u8 = 0x03;
const STATUS: u8 = 0x05;
const ENABLE: u8 = 0x06;
const ERASE: u8 = 0xD8;

const SILENT: &str = "the flash of Tang does not answer";
const WRONG: &str = "the flash of Tang does not keep what is written";

/// Синхрослово и номер микросхемы: с них начинается ядро для этой ПЛИС.
const SYNC: [u8; 10] = [0xA5, 0xC3, 0x06, 0, 0, 0, 0, 0, 0x08, 0x1B];
/// «После сброса грузить слот 0»: иначе из ядра ОС Tang не вернулась бы в TS-Config.
const RETURN: [u8; 8] = [0xD2, 0, 0xFF, 0xFF, 0, 0, 0, 0];
/// Метка в конце файла: «VD4» и личность ядра. 0x10 — ядро ОС.
const MARK: [u8; 8] = [0x0A, 0, 0, 0, b'V', b'D', b'4', 0x10];

fn holds(data: &[u8], what: &[u8]) -> bool {
    data.windows(what.len()).any(|part| part == what)
}
/// Похоже ли это на начало ядра для нашей ПЛИС.
pub fn begins(slot: &[u8]) -> bool {
    holds(&slot[..slot.len().min(80)], &SYNC)
}
/// Целое ли это ядро ОС для нашей ПЛИС.
pub fn is_os_core(image: &[u8]) -> bool {
    let end = image.iter().rposition(|&byte| byte != 0xFF).map_or(0, |last| last + 1);
    let (head, tail) = (&image[..end.min(128)], &image[end.saturating_sub(64)..end]);
    image.len() <= ROOM && end > PAGE && begins(image) && holds(head, &RETURN) && holds(tail, &MARK)
}
/// Контрольная сумма CRC-32, такая же, как в архивах ZIP.
fn crc32(data: &[u8]) -> u32 {
    let shift = |crc: u32, _| if crc & 1 != 0 { crc >> 1 ^ 0xEDB8_8320 } else { crc >> 1 };
    !data.iter().fold(!0, |crc, &byte| (0..8).fold(crc ^ u32::from(byte), shift))
}
/// Образцы слота (`SCREEN_SLOT`): по ним узнают, какое в нём ядро, не читая его целиком.
pub type Samples = [u32; SCREEN_SLOT_PLACES as usize];
/// Команда с адресом: старший байт первым.
fn order(command: u8, address: u32) -> [u8; 4] {
    let [_, a, b, c] = address.to_be_bytes();
    [command, a, b, c]
}

impl Link {
    /// Приказ мосту: передать flash эти байты и принять от неё `receive` байтов, и тех и других не больше 64. `keep` — разговор с ней
    /// продолжится следующим приказом.
    fn bridge(&self, send: &[u8], receive: usize, keep: bool) -> Done<[u8; BUFFER]> {
        if !send.is_empty() {
            let mut words = [0; BUFFER / 4];
            for (word, four) in words.iter_mut().zip(send.chunks(4)) {
                *word = four.iter().zip([24, 16, 8, 0]).fold(0, |word, (&byte, shift)| word | u32::from(byte) << shift);
            }
            let words = &words[..send.len().div_ceil(4)];
            let landed = || -> Done<bool> {
                self.write(core_ts::FLASH_BUFFER, words)?;
                Ok(self.read::<{ BUFFER / 4 }>(core_ts::FLASH_BUFFER)?[..words.len()] == *words)
            };
            if !(0..5).any(|_| landed() == Ok(true)) {
                return Err(SILENT);
            }
        }
        self.write(core_ts::FLASH_COMMAND, &[send.len() as u32 | (receive as u32) << 8 | u32::from(keep) << 16])?;
        // Готов ли мост: занят — разряд 0, всегда единица — разряд 1, «разговор продолжится» — разряд 3, старший байт — нули.
        let done = 2 | u32::from(keep) << 3;
        let timer = Timer::start();
        loop {
            let late = timer.passed(50); // сначала время, потом вопрос: нас могли надолго отвлечь, а мост давно закончил
            if self.read(core_ts::FLASH_STATUS).is_ok_and(|[state]| state & 0xFF00_000B == done) {
                break;
            }
            if late {
                return Err(SILENT);
            }
        }
        let mut bytes = [0; BUFFER];
        if receive != 0 {
            let words: [u32; BUFFER / 4] = self.read(core_ts::FLASH_BUFFER)?;
            bytes.as_chunks_mut().0.iter_mut().zip(words).for_each(|(to, word)| *to = word.to_be_bytes());
        }
        Ok(bytes)
    }
    /// Повторить, если не вышло. Перед каждым разом кончаем прежний разговор с flash: он мог оборваться на середине.
    fn again<T>(&self, times: usize, job: impl Fn() -> Done<T>) -> Done<T> {
        let mut last = Err(SILENT);
        for _ in 0..times {
            last = self.bridge(&[], 0, false).and_then(|_| job());
            if last.is_ok() {
                break;
            }
        }
        last
    }
    fn once(&self, address: u32, to: &mut [u8]) -> Done {
        self.bridge(&order(READ, address), 0, true)?;
        let mut left = to.len();
        for part in to.chunks_mut(BUFFER) {
            left -= part.len();
            let size = part.len();
            part.copy_from_slice(&self.bridge(&[], size, left != 0)?[..size]);
        }
        Ok(())
    }
    /// Прочитать кусок слота. Каждые 4 КБ — дважды одинаково: испорченное на линии дважды одинаковым не бывает.
    pub fn slot(&self, from: usize, to: &mut [u8]) -> Done {
        let mut twin = vec![0; PIECE];
        for (number, piece) in to.chunks_mut(PIECE).enumerate() {
            let (address, twin) = (SLOT + (from + number * PIECE) as u32, &mut twin[..piece.len()]);
            let (mut same, mut tries) = (false, 0);
            while !same {
                tries += 1;
                if tries > 6 {
                    return Err(SILENT);
                }
                same = self.bridge(&[], 0, false).is_ok() && self.once(address, piece).is_ok() && self.once(address, twin).is_ok() && piece == twin;
            }
        }
        Ok(())
    }
    /// Взять образцы слота.
    pub fn samples(&self) -> Done<Samples> {
        let mut sums = Samples::default();
        for (place, sum) in sums.iter_mut().enumerate() {
            let mut piece = [0; SCREEN_SLOT_PIECE as usize];
            self.slot(place * SCREEN_SLOT_STEP as usize, &mut piece)?;
            *sum = crc32(&piece);
        }
        Ok(sums)
    }
    /// Похоже ли то, что лежит в слоте, на ядро для этой ПЛИС. Пустой слот оставил бы Tang без картинки.
    pub fn slot_has_core(&self) -> Done<bool> {
        let mut head = [0; 80];
        self.slot(0, &mut head)?;
        Ok(begins(&head))
    }

    /// Дождаться, пока flash закончит начатое.
    fn settled(&self, ms: u64) -> Done {
        let timer = Timer::start();
        for turn in 0.. {
            let late = timer.passed(ms);
            if self.bridge(&[STATUS], 1, false)?[0] & 1 == 0 {
                return Ok(());
            }
            if late {
                break;
            }
            if turn > 8 {
                nap(1); // это стирание: оно длится доли секунды
            }
        }
        Err(SILENT)
    }
    fn erase(&self, address: u32) -> Done {
        self.bridge(&[ENABLE], 0, false)?;
        self.bridge(&order(ERASE, address), 0, false)?;
        self.settled(5000)
    }
    /// Записать страницу. Команда с адресом и начало страницы уходят одним буфером, остальное — следующими.
    fn page(&self, address: u32, data: &[u8]) -> Done {
        self.bridge(&[ENABLE], 0, false)?;
        let (first, rest) = data.split_at(data.len().min(BUFFER - 4));
        let mut start = [0; BUFFER];
        start[..4].copy_from_slice(&order(PROGRAM, address));
        start[4..4 + first.len()].copy_from_slice(first);
        self.bridge(&start[..4 + first.len()], 0, !rest.is_empty())?;
        let mut left = rest.len();
        for part in rest.chunks(BUFFER) {
            left -= part.len();
            self.bridge(part, 0, left != 0)?;
        }
        self.settled(100)
    }
    /// Записать страницы этого куска и сверить. Место уже стёрто, поэтому страницу из одних единиц писать незачем.
    fn fill(&self, from: usize, data: &[u8]) -> Done {
        for (number, page) in data.chunks(PAGE).enumerate() {
            if page.iter().any(|&byte| byte != 0xFF) {
                self.page(SLOT + (from + number * PAGE) as u32, page)?;
            }
        }
        let mut back = vec![0; data.len()];
        self.slot(from, &mut back)?;
        if back == data { Ok(()) } else { Err(WRONG) }
    }
    /// Стереть один блок слота и записать в него его часть ядра. В нулевом блоке первую страницу оставляем пустой: её запишет
    /// [`Link::crown`].
    pub fn store(&self, image: &[u8], block: usize) -> Done {
        let from = block * BLOCK;
        assert!(from < image.len() && image.len() <= ROOM);
        let mut part: Vec<u8> = image[from..image.len().min(from + BLOCK)].to_vec();
        if block == 0 {
            part[..PAGE].fill(0xFF);
        }
        self.again(3, || {
            self.erase(SLOT + from as u32)?;
            self.fill(from, &part)
        })
    }
    /// Записать первую страницу: с этой минуты в слоте снова есть ядро. Не вышло — слот останется пустым.
    pub fn crown(&self, image: &[u8]) -> Done {
        let done = self.fill(0, &image[..PAGE]).or_else(|_| {
            self.store(image, 0)?;
            self.fill(0, &image[..PAGE])
        });
        if done.is_err() {
            let _ = self.again(3, || self.erase(SLOT));
        }
        done
    }
}
