//! Кольцо моста (`tang/rtl/os_sdcard.sv`): серию блоков карты ПЛИС ведёт сама.
//!
//! Без кольца каждый блок просят отдельно, и карта между блоками стоит. С кольцом мы один раз говорим, сколько блоков нужно, и мост
//! передаёт их подряд. Такая просьба здесь называется работой. Места в кольце три, по блоку: пока одно занято картой, остальные мы
//! освобождаем или наполняем. Не успели — мост придержит такт карты и подождёт, ничего не потеряется.
//!
//! Обе стороны считают блоки от начала работы: `done` — сколько блоков мост закончил с картой, `passed` — сколько мы забрали или отдали.
//! Разность — сколько мест занято. Номер места — остаток от деления на три.
//!
//! Главная опасность — принять старый блок за новый: в месте, откуда его ещё не вытеснили, он лежит с верной суммой. Поэтому счётчикам
//! верим, только прочитав их дважды одинаково, а просьбу начать работу вслепую не повторяем.
use crate::{
    bridge::{Bridge, Done},
    card::{BLOCK, crc16},
};
use core::time::Duration;
use os::{Call, abi::*, bytes_of};

const ABOUT: u32 = 0x1D * 4;
const WORK: u32 = 0x1E * 4; // читаем — как идёт работа; пишем — начать её или прервать
const TAKEN: u32 = 0x1F * 4; // пишем: сколько блоков работы уже забрали
const INCOMING: u32 = 0x800 * 4; // кольцо чтения
const OUTGOING: u32 = 0xC00 * 4; // кольцо записи

/// «SD», первая версия кольца, три места.
const RINGS: u32 = 0x5344_0103;
const START: u32 = 0x52C0_0000;
const STOP: u32 = 0x5354_4F50;
const TAKE: u32 = 0xAC4B_0000;

const PLACES: u32 = 3;
/// Слов в одном месте: блок и слово с его суммой.
const PLACE: usize = BLOCK / 4 + 1;
/// Больше блоков в одну работу не помещается.
pub const LONGEST: u32 = 255;
/// Сам мост ждёт занятую карту 5 с.
const PATIENCE_US: u64 = 6_000_000;

/// Число и его дополнение: по ним мост узнаёт слово, испорченное линией.
fn pair(number: u32) -> u32 {
    (number ^ 0xFF) << 8 | number
}

/// Работа, которую мост делает по нашей просьбе.
#[derive(Clone, Copy)]
pub struct Job {
    writing: bool,
    size: u32,
    passed: u32,
}
impl Job {
    /// Все блоки забраны или отданы.
    pub fn over(&self) -> bool {
        self.passed == self.size
    }
}

/// Как идёт работа — слово, которое показывает мост.
#[derive(Clone, Copy, PartialEq)]
struct State(u32);
impl State {
    fn done(self) -> u32 {
        self.0 & 0xFF
    }
    fn passed(self) -> u32 {
        self.0 >> 8 & 0xFF
    }
    fn active(self) -> bool {
        self.0 >> 28 & 1 != 0
    }
    /// Речь о нашей работе, и занято не больше мест, чем есть.
    fn fits(self, job: &Job) -> bool {
        let used = if job.writing { job.passed.checked_sub(self.done()) } else { self.done().checked_sub(job.passed) };
        self.0 >> 16 & 0xFF == job.size && (self.0 >> 27 & 1 != 0) == job.writing && used.is_some_and(|used| used <= PLACES)
    }
    /// Карта после блока так и не освободилась.
    fn stuck(self) -> bool {
        self.0 >> 24 & 7 == 6
    }
    /// Почему работа кончилась раньше времени.
    fn why(self) -> &'static str {
        match self.0 >> 24 & 7 {
            1 | 3 => "the card does not give the data",
            2 => "the data arrived damaged",
            4 | 5 => "the card did not take the data",
            6 => "the card stays busy",
            _ => "the card bridge stopped",
        }
    }
}

impl Bridge {
    /// Есть ли у моста кольцо. В прежнем ядре его нет, на этом месте там ноль.
    pub fn rings(&self) -> Done<bool> {
        self.twice(ABOUT).map(|about| about == RINGS)
    }
    fn state(&self) -> Done<State> {
        self.twice(WORK).map(State)
    }

    /// Начать работу. Команду серии карта уже приняла.
    ///
    /// Просьба могла и не дойти. Тогда мост показывает то же, что раньше, — это отказ, а не повод повторить: такое же слово оставила бы и
    /// новая работа, которая успела кончиться, и повтор пропустил бы блоки карты.
    pub fn begin(&self, writing: bool, size: u32) -> Done<Job> {
        let before = self.state()?;
        if before.active() {
            return Err("the card bridge stays busy");
        }
        self.write(WORK, &[START | u32::from(writing) << 16 | pair(size)])?;
        let (job, now) = (Job { writing, size, passed: 0 }, self.state()?);
        if now != before && now.passed() == 0 && now.fits(&job) { Ok(job) } else { Err("the card bridge did not start") }
    }
    /// Следить за счётчиками, пока не станет `enough`. Работа кончилась раньше — отказ.
    fn watch(&self, job: &Job, enough: impl Fn(State) -> bool) -> Done<State> {
        let (start, mut strange) = (os::clock_us(), 0);
        loop {
            let now = self.state()?;
            if !now.fits(job) {
                strange += 1;
                if strange > 3 {
                    return Err("the card bridge is gone");
                }
                continue;
            }
            if enough(now) {
                return Ok(now);
            }
            if !now.active() {
                return Err(now.why());
            }
            if now.passed() != job.passed {
                if job.writing {
                    return Err("the data did not reach the card bridge");
                }
                self.release(job)?; // пропала квитанция: в ней общее число, и повторить её можно
            }
            let spent = os::clock_us() - start;
            if spent > PATIENCE_US {
                return Err("the card bridge stays busy");
            }
            if spent > 2_000 {
                os::sleep(Duration::from_millis(1)); // карта занята: не держать процессор и линию
            }
        }
    }
    /// Сказать мосту, сколько блоков забрано: их места свободны.
    fn release(&self, job: &Job) -> Done {
        self.write(TAKEN, &[TAKE | pair(job.passed)])
    }

    /// Забрать готовые блоки: дождаться хотя бы одного и взять столько, сколько готово и помещается в `to`. Ответ — сколько взято.
    pub fn receive(&self, job: &mut Job, to: &mut [u8]) -> Done<usize> {
        let ready = self.watch(job, |now| now.done() > job.passed)?.done() - job.passed;
        let place = job.passed % PLACES; // за последним местом — снова первое, а окно там кончается: через край за раз не берём
        let count = ready.min(PLACES - place).min((to.len() / BLOCK) as u32) as usize;
        let mut room = [0u32; PLACES as usize * PLACE];
        let words = &mut room[..count * PLACE];
        for _ in 0..3 {
            // Сумма не сошлась — прочитать ещё раз: слово могла испортить линия, а в кольце оно целое, мост его проверил.
            self.load(INCOMING + place * PLACE as u32 * 4, words)?;
            for word in words.iter_mut() {
                *word = word.to_be(); // первый байт карты — старший в слове
            }
            let frames = || bytes_of(&*words).chunks_exact(PLACE * 4);
            if frames().all(|frame| crc16(&frame[..BLOCK + 2]) == 0) {
                for (to, frame) in to.chunks_exact_mut(BLOCK).zip(frames()) {
                    to.copy_from_slice(&frame[..BLOCK]);
                }
                job.passed += count as u32;
                self.release(job)?;
                return Ok(count);
            }
        }
        Err("the data arrived damaged")
    }

    /// Отдать блоки: дождаться места и положить столько, сколько помещается. Ответ — сколько отдано.
    ///
    /// Сумму мост передаёт карте вместе с блоком, не пересчитывая: испортила слово линия — карта такой блок отвергнет.
    pub fn transmit(&self, job: &mut Job, from: &[u8]) -> Done<usize> {
        let now = self.watch(job, |now| now.passed() == job.passed && job.passed - now.done() < PLACES && now.active())?;
        let (free, place) = (PLACES - (job.passed - now.done()), job.passed % PLACES);
        let count = free.min(PLACES - place).min((from.len() / BLOCK) as u32) as usize;
        let mut room = [0u32; PLACES as usize * PLACE];
        let words = &mut room[..count * PLACE];
        for ((frame, block), number) in words.chunks_exact_mut(PLACE).zip(from.chunks_exact(BLOCK)).zip(job.passed..) {
            for (word, four) in frame.iter_mut().zip(block.chunks_exact(4)) {
                *word = u32::from_be_bytes([four[0], four[1], four[2], four[3]]);
            }
            frame[PLACE - 1] = u32::from(crc16(block)) << 16 | pair(number); // по номеру мост видит, что ничего не пропало
        }
        let call = Call::new(TANG_WRITE).args([OUTGOING + place * PLACE as u32 * 4, 1, 0, 0]).send(bytes_of(&*words));
        self.wire.call(call).map_err(|_| "the line to Tang failed")?;
        job.passed += count as u32;
        Ok(count)
    }
    /// Дождаться, пока карта примет всё отданное.
    pub fn complete(&self, job: &Job) -> Done {
        self.watch(job, |now| now.done() == job.size && !now.active()).map(drop)
    }

    /// Прервать работу, если она ещё идёт: начатый блок мост допишет. Ответ — сколько блоков `job` дошло до карты и не застряла ли она на
    /// последнем.
    pub fn cancel(&self, job: Option<&Job>) -> Done<(usize, bool)> {
        let start = os::clock_us();
        loop {
            let now = self.state()?;
            if !now.active() {
                let ours = job.is_some_and(|job| now.fits(job));
                return Ok(if ours { (now.done() as usize, now.stuck()) } else { (0, false) });
            }
            self.write(WORK, &[STOP])?;
            let spent = os::clock_us() - start;
            if spent > PATIENCE_US {
                return Err("the card bridge stays busy");
            }
            if spent > 2_000 {
                os::sleep(Duration::from_millis(1));
            }
        }
    }
}
