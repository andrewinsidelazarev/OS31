//! Связь с ПЛИС Tang: найти её, выбрать скорость, перевести на ядро ОС и подавать ему команды рисования.
//!
//! Контрольной суммы у линии нет, и изредка чтение приходит с ошибкой (`abi/tang.h`). Поэтому всё, от чего что-то зависит, читается
//! дважды, а скорость берётся на ступень ниже той, на которой линия ещё работает.
use crate::flash::SLOT;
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
pub mod core_ts {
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
pub fn nap(ms: u64) {
    sleep(Duration::from_millis(ms));
}

#[derive(Default)]
pub struct Link {
    wire: Option<Service>,
    hz: u32,
    /// Столько слов очередь ещё точно примет.
    credit: usize,
    /// Драйвер от 1.4 может сам проверять очередь между порциями.
    batch: bool,
    /// Номер последней просьбы к BL616.
    number: u32,
    broken: Option<&'static str>,
    /// Команды, которые сейчас уходят: стол отдаёт их сюда и свободен. Память одна и та же, раз за разом.
    pub words: Vec<u32>,
    pub video: bool,
    pub blocks: bool,
}
/// Сколько слов места под команды держим постоянно: больше бывает нужно только в начале, под буквы.
const SPARE_WORDS: usize = 16 * 1024;

impl Link {
    pub const fn new() -> Link {
        Link { wire: None, hz: 0, credit: 0, batch: true, number: 0, broken: None, words: Vec::new(), video: false, blocks: false }
    }

    // ---- Провод ----

    fn call(&self, call: Call) -> Done<[u32; 4]> {
        let wire = self.wire.as_ref().ok_or("this board has no line to it")?;
        wire.call(call).map(|answer| answer.ret).map_err(|_| "the line failed")
    }
    pub fn read<const N: usize>(&self, address: u32) -> Done<[u32; N]> {
        let mut words = [0; N];
        self.call(Call::new(TANG_READ).args([address, 0, 0, 0]).receive(bytes_of_mut(&mut words)))?;
        Ok(words)
    }
    pub fn write(&self, address: u32, words: &[u32]) -> Done {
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

    /// TS-Config → ядро ОС из слота 4: попросить BL616 и дождаться.
    pub fn boot(&mut self) -> Done {
        if self.version() & 0xFFFF < core_ts::OLDEST {
            return Err("its TS-Config core is too old");
        }
        if !self.slot_has_core()? {
            return Err("no OS core in slot 4; to write it: update core");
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
        // Негодное ядро молчит, и секунды через три BL616 возвращает TS-Config. Значит, Tang замолчала, а потом ответила прежним ядром — ждать
        // больше нечего.
        let (timer, mut silent) = (Timer::start(), 0);
        while !timer.passed(15_000) {
            match self.version() >> 24 {
                TANG_CORE_OS => return Ok(()),
                TANG_CORE_TS if silent > 2 => break,
                TANG_CORE_TS => silent = 0,
                _ => silent += 1,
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
        self.video = version & 0xFFFF >= 0x000B;
        self.blocks = version & 0xFFFF >= 0x000C;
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
    /// Команды из `words` — в очередь, сколько бы их ни было.
    pub fn feed(&mut self, video: bool) {
        let mut own = core::mem::take(&mut self.words);
        self.send(&own, video);
        own.clear();
        // Два чередующихся списка команд, каждый кадр AVI обычно больше
        // 64 КБ. После закрытия плоскости сразу вернуть обычный предел.
        own.shrink_to(if video { 3 * SPARE_WORDS } else { SPARE_WORDS });
        self.words = own;
    }
    fn send(&mut self, mut words: &[u32], video: bool) {
        while !words.is_empty() && self.broken.is_none() {
            if video && self.batch && words.len() >= core_os::QUEUE_WORDS && let Some(wire) = &self.wire {
                let part = &words[..words.len().min(TANG_WRITE_WORDS as usize)];
                self.credit = 0;
                match wire.call(Call::new(TANG_QUEUE).send(bytes_of(part))) {
                    Ok(answer) if answer.ret[0] as usize <= part.len() => {
                        let done = answer.ret[0] as usize;
                        if done != 0 {
                            words = &words[done..];
                            continue;
                        }
                        // Очередь заполнена. Ждём обычным способом с проверкой ядра.
                    }
                    Err(os::Error::NO_OPERATION) => self.batch = false,
                    _ => {
                        self.broken = Some("the line failed");
                        return;
                    }
                }
            }
            if self.credit == 0
                && let Err(why) = self.room(words.len().min(128), video)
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
    ///
    /// Тем же чтением проверяем, что в Tang всё ещё ядро ОС: сбросили Evo — Tang сама вернулась в TS-Config, а у неё по этим адресам
    /// другое. Каждое чтение — это вызов драйвера, и отдельные чтения места, личности и снова личности стоили экрану дороже рисования.
    fn room(&mut self, wanted: usize, video: bool) -> Done {
        let (mut last, mut moved) = (0, Timer::start());
        let mut retries = if video { 3 } else { 0 };
        loop {
            // От начала регистров до места в очереди: личность линии, личность ядра, состояние, ещё одно слово, место.
            let look = || self.read::<{ core_os::FREE as usize / 4 + 1 }>(TANG_ID);
            let ([_, one, .., a], [_, two, .., b]) = (look()?, look()?);
            let ours = |version: u32| version >> 24 == TANG_CORE_OS;
            if !ours(one) && !ours(two) && !self.runs(TANG_CORE_OS) {
                return Err("Tang left the OS core");
            }
            if (a | b) >> 10 == 0 && ours(one) && ours(two) {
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
            // Сотня слов часто уходит за время следующего чтения FREE.
            // При долгом ожидании FLIP по-прежнему отдаём процессор.
            if retries > 0 {
                retries -= 1;
            } else {
                nap(1);
            }
        }
        Ok(())
    }
}
