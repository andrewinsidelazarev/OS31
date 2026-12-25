//! Который час: служба `clock` (`abi/clock.h`), и перевод секунд в число и обратно. В описании модуля нужно `wants clock 1.0`.
use crate::{Call, Port, Result, Service, abi::*};
use core::time::Duration;

pub struct Clock(Service);

/// Сейчас.
#[derive(Clone, Copy, Debug)]
pub struct Now {
    /// Секунды с 1970 года по Гринвичу.
    pub seconds: u32,
    pub microseconds: u32,
    /// Местное время минус Гринвич, секунды.
    pub zone: i32,
    /// Откуда ОС его знает: `CLOCK_FROM_EVO`, `CLOCK_FROM_NETWORK`, `CLOCK_FROM_USER`.
    pub source: u32,
}

impl Clock {
    pub fn open() -> Result<Clock> {
        Service::open("clock").map(Clock)
    }
    /// Время поставили или сменился пояс — в порт придёт `CLOCK_CHANGED`.
    pub fn watch(&self, port: &Port) -> Result {
        self.0.watch(CLOCK_WATCH, &[], port)
    }
    /// `None` — времени ОС ещё не знает.
    pub fn now(&self) -> Option<Now> {
        let ret = self.0.call(Call::new(CLOCK_GET).timeout(Duration::from_secs(1))).ok()?.ret;
        (ret[3] != CLOCK_UNKNOWN).then(|| Now { seconds: ret[0], microseconds: ret[1], zone: ret[2] as i32 * 60, source: ret[3] })
    }
}

/// Число и время без пояса.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Date {
    pub year: u32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

const DAY: u32 = 86400;

/// Дни от 1 января 1970 года. Год начинается с марта: тогда лишний день февраля — последний в году.
fn days(year: u32, month: u32, day: u32) -> u32 {
    let (year, month) = if month < 3 { (year - 1, month + 12) } else { (year, month) };
    year * 365 + year / 4 - year / 100 + year / 400 + (month * 153 - 457) / 5 + day - 719_469
}

impl Date {
    /// Из секунд с 1970 года.
    pub fn of(seconds: u32) -> Date {
        let (whole, rest) = (seconds / DAY, seconds % DAY);
        let (mut year, mut month) = (1970 + whole / 366, 12);
        while days(year + 1, 1, 1) <= whole {
            year += 1;
        }
        while days(year, month, 1) > whole {
            month -= 1;
        }
        Date { year, month, day: whole - days(year, month, 1) + 1, hour: rest / 3600, minute: rest / 60 % 60, second: rest % 60 }
    }
    /// Обратно; `None` — такого числа не бывает, или оно раньше 1970 года, или позже февраля 2106-го.
    pub fn seconds(self) -> Option<u32> {
        let Date { year, month, day, hour, minute, second } = self;
        if !(1970..=2106).contains(&year) || !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 || second > 60 {
            return None;
        }
        let whole = u64::from(days(year, month, day)) * u64::from(DAY) + u64::from(hour * 3600 + minute * 60 + second);
        let seconds = u32::try_from(whole).ok()?;
        (Date::of(seconds).day == day || second == 60).then_some(seconds) // 31 февраля стало бы мартом
    }
}
