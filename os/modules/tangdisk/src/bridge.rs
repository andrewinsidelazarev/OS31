//! Мост к карте microSD внутри ядра ОС (`tang/shared/rtl/fb_sdspi.sv`, с 29.12.2026 — `tang/rtl/os_sdcard.sv`): регистры и два буфера по
//! ту сторону линии LINK. Новый мост умеет и вести серию блоков сам — об этом `ring.rs`; здесь — то, что есть у обоих.
//!
//! Мост сам передаёт байты карте, ждёт её ответа и принимает блок целиком, поэтому блок обходится в несколько обменов по LINK, а не в
//! полтысячи. Протокол карты он не знает — тот в `card.rs`.
//!
//! Ошибок линия не замечает: одно чтение из десяти тысяч приходит с испорченным словом, а запись никто не подтверждает. Поэтому
//! состояние моста читаем дважды, место в буфере — обратно, а целость блока показывает его собственная сумма CRC16.
use core::time::Duration;
use os::{Call, Service, abi::*, bytes_of, bytes_of_mut};

pub type Done<T = ()> = core::result::Result<T, &'static str>;

// Адреса в байтах: номер слова из os_core.sv, умноженный на 4.
const CTRL: u32 = 0x18 * 4;
const PTR: u32 = 0x19 * 4;
const STAT: u32 = 0x1A * 4; // при чтении; запись сюда же — приказ
const WINDOW: u32 = 0x800 * 4; // пишем — буфер для карты, читаем — её ответ
/// Старшая половина STAT: мост на месте.
const MARK: u32 = 0x5D01;

/// Половина буфера, в словах: пока одна занята блоком, вторая свободна для следующего.
pub const HALF: u32 = 256;
/// Байтов в блоке карты вместе с его суммой.
pub const FRAME: u32 = 514;

#[derive(Clone, Copy, PartialEq)]
pub enum Order {
    /// Передать байты из буфера.
    Send = 0,
    /// Передавать 0xFF: карта в это время отвечает.
    Fill = 1,
    /// Ждать первого байта, который не 0xFF.
    Wait = 2,
    /// То же, а за маркером 0xFE принять блок.
    Block = 3,
    /// Ждать, пока карта не освободится.
    Busy = 4,
}
/// Чем кончился приказ: последний байт карты и дождались ли того, чего ждали.
#[derive(Clone, Copy)]
pub struct Answer {
    pub byte: u8,
    pub late: bool,
}

pub struct Bridge {
    pub wire: Service,
    /// Место в буфере и длина блока, которые мост уже знает.
    aimed: Option<u32>,
}

impl Bridge {
    pub fn new(wire: Service) -> Bridge {
        Bridge { wire, aimed: None }
    }
    /// Забыть, что мост знает: ядро могли загрузить заново.
    pub fn forget(&mut self) {
        self.aimed = None;
    }
    pub fn read<const N: usize>(&self, address: u32) -> Done<[u32; N]> {
        let mut words = [0; N];
        self.load(address, &mut words).map(|()| words)
    }
    /// Прочитать слова подряд. От чтения в мосте ничего не меняется, поэтому после отказа линии его можно повторить.
    pub fn load(&self, address: u32, words: &mut [u32]) -> Done {
        let mut once = || self.wire.call(Call::new(TANG_READ).args([address, 0, 0, 0]).receive(bytes_of_mut(words)));
        once().or_else(|_| once()).map(drop).map_err(|_| "the line to Tang failed")
    }
    /// Прочитать слово, пока два чтения подряд не дадут одно и то же: так испорченное линией не примем за настоящее.
    pub fn twice(&self, address: u32) -> Done<u32> {
        let [mut last] = self.read(address)?;
        for _ in 0..8 {
            let [now] = self.read(address)?;
            if now == last {
                return Ok(now);
            }
            last = now;
        }
        Err("the card bridge gives strange answers")
    }
    pub fn write(&self, address: u32, words: &[u32]) -> Done {
        let call = Call::new(TANG_WRITE).args([address, 0, 0, 0]).send(bytes_of(words));
        self.wire.call(call).map(drop).map_err(|_| "the line to Tang failed")
    }

    /// Работает ли в Tang ядро ОС. В других ядрах мост стоит по другим адресам, и карта там занята их программами.
    pub fn here(&self) -> bool {
        (0..3).any(|_| self.read(TANG_ID).is_ok_and(|[id, version]| id == TANG_ID_VALUE && version >> 24 == TANG_CORE_OS))
    }
    /// Такт моста, кГц.
    pub fn clock(&self) -> Done<u32> {
        for _ in 0..3 {
            let ([a], [b]) = (self.read(CTRL)?, self.read(CTRL)?);
            if a == b && a >> 16 != 0 {
                return Ok((a >> 16) * 10);
            }
        }
        Err("the card bridge reports no clock")
    }
    /// Скорость — такт моста делится на 2 · (divider + 1) — и выбрана ли карта. Делитель 0, самую большую скорость, знает только мост с
    /// кольцом. `probe` — на сколько полутактов моста позже читать ответ карты, 0–3: на большой скорости он заметно опаздывает.
    pub fn control(&self, divider: u32, probe: u32, selected: bool) -> Done {
        let want = probe << 10 | u32::from(divider == 0) << 9 | u32::from(selected) << 8 | divider;
        for _ in 0..3 {
            self.write(CTRL, &[want])?;
            if self.twice(CTRL)? & 0xFFFF == want {
                return Ok(());
            }
        }
        Err("the card bridge does not hear")
    }

    /// С какого слова буфера пойдёт обмен и сколько байтов в блоке.
    pub fn aim(&mut self, word: u32, block: u32) -> Done {
        let want = block << 16 | word;
        if self.aimed != Some(want) {
            self.aimed = None;
            self.write(PTR, &[want])?;
            if self.read(PTR)? != [want] && self.read(PTR)? != [want] {
                return Err("the card bridge does not hear");
            }
            self.aimed = Some(want);
        }
        Ok(())
    }
    /// Отдать приказ и не ждать конца.
    pub fn start(&self, order: Order, bytes: u32) -> Done {
        self.write(STAT, &[(order as u32) << 20 | bytes])
    }
    /// Попросить следующий блок в половину буфера `word`. Сразу видно, начал ли мост: блок идёт не меньше 0,2 мс, и мост обязан быть
    /// занят. Свободен — либо просьба пропала, либо нас надолго отвлекли и блок уже принят: не различить, поэтому это отказ.
    pub fn fetch(&mut self, word: u32, limit: u32) -> Done {
        let want = FRAME << 16 | word;
        self.aimed = Some(want);
        self.write(PTR, &[want, (Order::Block as u32) << 20 | limit])?;
        let [place, state] = self.read(PTR)?;
        if place != want || state >> 16 != MARK || state & 1 == 0 {
            self.aimed = None;
            return Err("the card bridge did not start");
        }
        Ok(())
    }
    /// Дождаться конца приказа.
    pub fn finish(&self) -> Done<Answer> {
        let start = os::clock_us();
        let mut strange = 0;
        loop {
            // Срок — до вопроса: между вопросом и часами процессор могли занять другие, и ответ «занят» успел бы устареть.
            let spent = os::clock_us() - start;
            let [state] = self.read(STAT)?;
            if state >> 16 != MARK {
                strange += 1;
                if strange > 3 {
                    return Err("the card bridge is gone");
                }
            } else if state & 1 == 0 && self.read(STAT)? == [state] {
                return Ok(Answer { byte: (state >> 8) as u8, late: state & 2 != 0 });
            }
            if spent > 2_000_000 {
                return Err("the card bridge stays busy");
            }
            if spent > 2_000 {
                os::sleep(Duration::from_millis(1)); // карта занята: не держать процессор и линию
            }
        }
    }
    pub fn run(&self, order: Order, bytes: u32) -> Done<Answer> {
        self.start(order, bytes)?;
        self.finish()
    }

    /// Положить байты в буфер. Первый байт — старший в слове; за последним — 0xFF.
    ///
    /// Блок уходит двумя обменами. Пропади он весь одним, в буфере остался бы прошлый блок с верной суммой, и карта приняла бы его за
    /// новый. А половина нового с половиной старого с суммой не сойдётся, и карта такое отвергнет.
    pub fn put(&self, word: u32, bytes: &[u8]) -> Done {
        let mut words = [0u32; 130];
        for (to, four) in words.iter_mut().zip(bytes.chunks(4)) {
            let mut whole = [0xFF; 4];
            whole[..four.len()].copy_from_slice(four);
            *to = u32::from_be_bytes(whole);
        }
        let words = &words[..bytes.len().div_ceil(4)];
        let (first, second) = words.split_at(words.len().min(HALF as usize / 4));
        self.write(WINDOW + word * 4, first)?;
        if second.is_empty() { Ok(()) } else { self.write(WINDOW + word * 4 + size_of_val(first) as u32, second) }
    }
    /// Забрать ответ карты.
    pub fn get(&self, word: u32, bytes: &mut [u8]) -> Done {
        let mut words = [0u32; 130];
        self.load(WINDOW + word * 4, &mut words[..bytes.len().div_ceil(4)])?;
        for (four, word) in bytes.chunks_mut(4).zip(words) {
            four.copy_from_slice(&word.to_be_bytes()[..four.len()]);
        }
        Ok(())
    }
}
