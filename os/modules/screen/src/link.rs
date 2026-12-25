//! Связь с ПЛИС Tang: найти её, выбрать скорость, перевести на ядро ОС и подавать ему команды рисования.
//!
//! Контрольной суммы у линии нет, и изредка чтение приходит с ошибкой (`abi/tang.h`). Поэтому всё, от чего что-то зависит, читается
//! дважды, а скорость берётся на ступень ниже той, на которой линия ещё работает.
use core::time::Duration;
use os::{
    Call, Service,
    abi::*,
    alloc::{
        format,
        string::{String, ToString},
        vec::Vec,
    },
    bytes_of, bytes_of_mut, clock_us, sleep,
};

/// Не вышло — почему, по-английски.
pub type Done<T = ()> = os::Result<T, &'static str>;

// ---- Регистры, адреса в байтах ----

/// Ядро ОС (`tang/rtl/os_core.sv`).
mod core_os {
    pub const STATUS: u32 = 0x08;
    pub const FREE: u32 = 0x10;
    pub const MODE: u32 = 0x40;
    pub const CONTROL: u32 = 0x44;
    pub const LEAVE: u32 = 0xF0;
    pub const QUEUE: u32 = 0x40000;
    pub const QUEUE_WORDS: usize = 512;
    pub const OLDEST: u32 = 0x0009;
    // Разряды STATUS.
    pub const MEMORY_READY: u32 = 1;
    pub const IDLE: u32 = 2;
    pub const BROKEN: u32 = 8 | 16; // неверная команда, переполненная очередь
    pub const LEAVE_MAGIC: u32 = 0x424F_4F54;
}
/// TS-Config (`ts_fb_core.sv`): мост к своей flash и ящик, через который ESP просит BL616.
mod core_ts {
    pub const ANSWER: u32 = 0x30;
    pub const PAGE: u32 = 0x34;
    pub const BOX: u32 = 0x200;
    pub const FLASH_COMMAND: u32 = 0x48;
    pub const FLASH_STATUS: u32 = 0x4C;
    pub const FLASH_BUFFER: u32 = 0x80;
    pub const OLDEST: u32 = 0x0108;
    // Просьба «загрузить ядро» и ответ на неё.
    pub const ORDER: u32 = 0xB709_0000;
    pub const ANSWER_MAGIC: u32 = 0xC2;
    pub const LOADING: u32 = 0x10;
}
/// Слот 4 во flash Tang.
const SLOT: u32 = 4 * 0x10_0000;

const SPEEDS: [u32; 6] = [40_000_000, 26_666_667, 20_000_000, 13_333_333, 10_000_000, 5_000_000];
const FIRST_SPEED: u32 = 1_000_000;

pub struct Timer(u64);
impl Timer {
    pub fn start() -> Timer {
        Timer(clock_us())
    }
    pub fn passed(&self, ms: u64) -> bool {
        clock_us() - self.0 >= ms * 1000
    }
}
fn nap(ms: u64) {
    sleep(Duration::from_millis(ms));
}

#[derive(Default)]
pub struct Link {
    wire: Option<Service>,
    hz: u32,
    /// Столько слов очередь ещё точно примет.
    credit: usize,
    /// Номер последней просьбы к BL616.
    number: u32,
    broken: Option<&'static str>,
}

impl Link {
    pub const fn new() -> Link {
        Link { wire: None, hz: 0, credit: 0, number: 0, broken: None }
    }

    // ---- Провод ----

    fn call(&self, call: Call) -> Done<[u32; 4]> {
        let wire = self.wire.as_ref().ok_or("this board has no line to it")?;
        wire.call(call).map(|answer| answer.ret).map_err(|_| "the line failed")
    }
    fn read<const N: usize>(&self, address: u32) -> Done<[u32; N]> {
        let mut words = [0; N];
        self.call(Call::new(TANG_READ).args([address, 0, 0, 0]).receive(bytes_of_mut(&mut words)))?;
        Ok(words)
    }
    fn write(&self, address: u32, words: &[u32]) -> Done {
        self.call(Call::new(TANG_WRITE).args([address, 0, 0, 0]).send(bytes_of(words))).map(drop)
    }
    /// Одно слово, прочитанное дважды одинаково.
    fn sure(&self, address: u32) -> Done<u32> {
        for _ in 0..8 {
            if let (Ok([a]), Ok([b])) = (self.read(address), self.read(address))
                && a == b
            {
                return Ok(a);
            }
        }
        Err("the line failed")
    }
    fn clock(&mut self, hz: u32, extra: u32) -> Done {
        self.hz = self.call(Call::new(TANG_CLOCK).args([hz, extra, 0, 0]))?[0];
        Ok(())
    }
    /// Верна ли линия: записать случайное число и прочитать его одним словом и в конце блока из шестнадцати.
    fn sound(&self, rounds: u32, version: u32) -> bool {
        (0..rounds).all(|_| {
            let mut sent = [0];
            let _ = os::random(bytes_of_mut(&mut sent));
            let same = || -> Done<bool> {
                self.write(TANG_SCRATCH, &sent)?;
                let (back, block) = (self.read(TANG_SCRATCH)?, self.read::<16>(TANG_ID)?);
                Ok(back == sent && block[..2] == [TANG_ID_VALUE, version] && block[15] == sent[0])
            };
            same() == Ok(true)
        })
    }
    /// Самая высокая скорость, начиная с этой, на которой сошлось всё.
    fn pick(&mut self, version: u32, from: usize) -> Option<usize> {
        (from..SPEEDS.len()).find(|&i| (0..=2).any(|extra| self.clock(SPEEDS[i], extra).is_ok() && self.sound(50, version) && self.sound(400, version)))
    }

    /// Tang отвечает, скорость линии выбрана. Нет — почему; если дело в проводах, названы выводы модуля.
    pub fn find(&mut self) -> Result<(), String> {
        if self.wire.is_none() {
            self.wire = Service::open("tang.link").ok();
        }
        let [powered, torn, some, rest] = self.call(Call::new(TANG_POWERED))?;
        let numbers = some.to_le_bytes().into_iter().chain(rest.to_le_bytes());
        let mut torn: Vec<u8> = numbers.enumerate().filter(|(i, _)| torn >> i & 1 != 0).map(|(_, number)| number).collect();
        torn.sort_unstable();
        let torn = torn.iter().map(u8::to_string).collect::<Vec<_>>().join(", ");
        if powered == 0 {
            return Err(if torn.is_empty() { "no power".into() } else { format!("no contact on module pins: {torn}") });
        }
        self.clock(FIRST_SPEED, 0)?;
        let id = self.sure(TANG_ID);
        if id != Ok(TANG_ID_VALUE) {
            return Err(match id {
                _ if !torn.is_empty() => format!("no contact on module pins: {torn}"),
                Ok(u32::MAX) => "the wires have contact, but its core does not answer".into(),
                Ok(id) => format!("wrong answer {id:08X}"),
                Err(why) => why.into(),
            });
        }
        let version = self.version();
        // Работаем на ступень ниже предельной: на пределе изредка проскакивает ошибка.
        let best = self.pick(version, 0).ok_or("the line is not reliable at any speed")?;
        if self.pick(version, best + 1).is_none() {
            self.pick(version, best);
        }
        Ok(())
    }
    /// Личность и версия ядра, 0 — не ответило.
    pub fn version(&self) -> u32 {
        self.sure(TANG_VERSION).unwrap_or(0)
    }
    pub fn runs(&self, core: u32) -> bool {
        self.version() >> 24 == core
    }
    pub fn khz(&self) -> u32 {
        self.hz / 1000
    }

    // ---- Переход на ядро ОС ----

    /// Мост TS-Config к flash Tang: послать слова (в них байты, старший первый) или принять 64 байта. `keep` — разговор продолжится.
    fn bridge(&self, send: Option<u32>, keep: bool) -> Done<[u8; 64]> {
        const TROUBLE: &str = "its flash is not readable";
        if let Some(word) = send {
            self.write(core_ts::FLASH_BUFFER, &[word])?;
            if self.read(core_ts::FLASH_BUFFER)? != [word] {
                return Err(TROUBLE);
            }
        }
        let size = if send.is_some() { 4 } else { 64 << 8 };
        self.write(core_ts::FLASH_COMMAND, &[size | u32::from(keep) << 16])?;
        let timer = Timer::start();
        while self.read::<1>(core_ts::FLASH_STATUS)?[0] & 1 != 0 {
            if timer.passed(50) {
                return Err(TROUBLE);
            }
        }
        let mut bytes = [0; 64];
        if send.is_none() {
            let words: [u32; 16] = self.read(core_ts::FLASH_BUFFER)?;
            bytes.as_chunks_mut().0.iter_mut().zip(words).for_each(|(to, word)| *to = word.to_be_bytes());
        }
        Ok(bytes)
    }
    /// TS-Config → ядро ОС из слота 4: попросить BL616 и дождаться.
    pub fn boot(&mut self) -> Done {
        if self.version() & 0xFFFF < core_ts::OLDEST {
            return Err("its TS-Config core is too old");
        }
        // Есть ли в слоте 4 ядро: синхрослово и номер микросхемы. Пустой слот оставил бы Tang без картинки.
        const SYNC: [u8; 10] = [0xA5, 0xC3, 0x06, 0, 0, 0, 0, 0, 0x08, 0x1B];
        const READ: u32 = 0x03 << 24;
        self.bridge(Some(READ | SLOT), true)?;
        let head = [self.bridge(None, true)?, self.bridge(None, false)?].concat();
        if !head.windows(SYNC.len()).take(64).any(|part| part == SYNC) {
            return Err("no OS core in slot 4");
        }

        self.number = self.number % 0xFFFF + 1;
        self.write(core_ts::PAGE, &[0])?;
        self.write(core_ts::BOX + 4, &[SLOT])?;
        self.write(core_ts::BOX, &[core_ts::ORDER | self.number])?;
        // Ответ может и не дойти: ПЛИС уже перезагружается. Тогда скажет личность нового ядра.
        let timer = Timer::start();
        while !timer.passed(1000) {
            if let Ok(answer) = self.sure(core_ts::ANSWER)
                && (answer >> 24, answer & 0xFFFF) == (core_ts::ANSWER_MAGIC, self.number)
            {
                if answer >> 16 & 0xFF != core_ts::LOADING {
                    return Err("BL616 refused to load the OS core");
                }
                break;
            }
            nap(5);
        }
        let timer = Timer::start();
        while !timer.passed(15_000) {
            if self.runs(TANG_CORE_OS) {
                return Ok(());
            }
            nap(50);
        }
        Err("the OS core did not start")
    }
    /// Ядро ОС работает: память готова, ускоритель — с чистого листа.
    pub fn start(&mut self) -> Done {
        let version = self.version();
        if version >> 24 != TANG_CORE_OS {
            return Err("another core is running");
        }
        if version & 0xFFFF < core_os::OLDEST {
            return Err("the OS core is too old");
        }
        let timer = Timer::start();
        while !self.sure(core_os::STATUS).is_ok_and(|state| state & core_os::MEMORY_READY != 0) {
            if timer.passed(3000) {
                return Err("the memory of Tang is not ready");
            }
            nap(10);
        }
        self.write(core_os::CONTROL, &[3])?; // очередь пуста, ошибка и признаки сняты
        nap(2);
        (self.credit, self.broken) = (0, None);
        Ok(())
    }
    /// Вернуть Tang в TS-Config.
    pub fn leave(&self) {
        if self.runs(TANG_CORE_OS) {
            let _ = self.write(core_os::LEAVE, &[core_os::LEAVE_MAGIC]);
        }
    }
    /// Кадров в секунду и размер картинки, %.
    pub fn mode(&self, hz: u32, size: u32) -> bool {
        let size = match size {
            100 => 0,
            95 => 1,
            _ => 2,
        };
        let word = u32::from(hz == 60) | size << 1;
        self.write(core_os::MODE, &[word]).is_ok() && self.sure(core_os::MODE).is_ok_and(|back| back & 7 == word)
    }
    /// В Tang всё ещё ядро ОС, и ускоритель не встал.
    pub fn healthy(&self) -> bool {
        self.runs(TANG_CORE_OS) && self.sure(core_os::STATUS).is_ok_and(|state| state & core_os::BROKEN == 0)
    }

    // ---- Очередь команд ----

    /// Ускоритель исполнил всё, что ему послали.
    pub fn idle(&self) -> bool {
        self.read(core_os::STATUS).is_ok_and(|[state]| state & core_os::IDLE != 0 && state >> 24 == 0)
    }
    /// Что-то из посланного пропало: рисовать заново с самого начала. И почему.
    pub fn broken(&self) -> Option<&'static str> {
        self.broken
    }
    /// Слова команд — в очередь, сколько бы их ни было.
    pub fn feed(&mut self, mut words: &[u32]) {
        while !words.is_empty() && self.broken.is_none() {
            if self.credit == 0
                && let Err(why) = self.room(words.len().min(128))
            {
                self.broken = Some(why);
                return;
            }
            let (part, rest) = words.split_at(words.len().min(self.credit));
            self.broken = self.write(core_os::QUEUE, part).err();
            self.credit -= part.len();
            words = rest;
        }
    }
    /// Дождаться места хотя бы под столько слов. Место ядро отдаёт кодом Грея. Читаем дважды и берём меньшее: между чтениями оно только
    /// растёт, значит, меньшее из двух верных — верное, а испорченное большим не обманет. Старшие разряды — всегда нули.
    fn room(&mut self, wanted: usize) -> Done {
        let (mut last, mut moved) = (0, Timer::start());
        loop {
            let ([a], [b]) = (self.read(core_os::FREE)?, self.read(core_os::FREE)?);
            if (a | b) >> 10 == 0 {
                let from_gray = |code: u32| [1, 2, 4, 8].iter().fold(code, |code, shift| code ^ code >> shift);
                let free = from_gray(a).min(from_gray(b)) as usize;
                self.credit = if free > core_os::QUEUE_WORDS { 0 } else { free };
            }
            if self.credit >= wanted {
                break;
            }
            if self.credit != last {
                (last, moved) = (self.credit, Timer::start());
            }
            if moved.passed(100) && !self.healthy() {
                return Err("the accelerator stopped");
            }
            if moved.passed(2000) {
                return Err("the accelerator hangs");
            }
            nap(1);
        }
        // Сбросили Evo — Tang сама вернулась в TS-Config, а у неё по этим адресам другое. Проверить, прежде чем писать.
        if self.runs(TANG_CORE_OS) { Ok(()) } else { Err("Tang left the OS core") }
    }
}
