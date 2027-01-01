//! Служба clock: время ОС. Договор — в `abi/clock.h`.
//!
//! Время хранится как поправка к счётчику микросекунд ядра: он идёт сам и назад не ходит. Служба перезапустилась — поправка потеряна, и
//! источники, увидев это, ставят время заново.
#![no_std]

mod zone;

use core::time::Duration;
use os::{Error, FOREVER, Message, Port, Request, Result, Watchers, abi::*, settings::Settings, warn};
use zone::{PLACES, Zone};

os::program!(main);

struct Clock {
    settings: Settings,
    /// Время Unix минус счётчик ядра, мкс.
    shift: i64,
    /// `CLOCK_UNKNOWN` — времени ещё нет.
    source: u32,
    zone: Zone,
    /// Минуты пояса, о которых все знают.
    told: i64,
    watchers: Watchers,
}

impl Clock {
    /// Мкс с 1970 года по Гринвичу; 0 — неизвестно.
    fn now(&self) -> i64 {
        if self.source == CLOCK_UNKNOWN { 0 } else { os::clock_us() as i64 + self.shift }
    }
    fn minutes(&self) -> i64 {
        self.zone.minutes(self.now() / 1_000_000)
    }
    fn tell(&self, what: u32) {
        self.watchers.tell(CLOCK_CHANGED, [self.source, what, 0, 0]);
    }
    /// Стрелки пора перевести? Сказать всем, почему.
    fn look(&mut self, why: u32) {
        let fresh = self.minutes();
        if fresh != self.told {
            self.told = fresh;
            self.tell(why);
        }
    }
    /// Прочитать настройки.
    fn choose(&mut self) {
        match self.settings.get("clock.zone") {
            Err(_) => self.zone = Zone::default(),
            Ok(text) => match Zone::read(&text) {
                Some(zone) => self.zone = zone,
                None => warn!("clock.zone is not understood: {text}"),
            },
        }
        if self.settings.get("clock.summer").is_ok_and(|summer| summer == "no") {
            self.zone = self.zone.without_summer();
        }
        self.look(CLOCK_ZONE);
    }

    fn serve(&mut self, request: &mut Request) -> Result<([u32; 4], &'static str)> {
        let arg = request.arg();
        match request.code() {
            CLOCK_GET => {
                let time = self.now();
                Ok(([(time / 1_000_000) as u32, (time % 1_000_000) as u32, self.minutes() as u32, self.source], ""))
            }
            CLOCK_SET => {
                let from = arg[2] & !(CLOCK_LOCAL | CLOCK_ASKED);
                let time = if arg[2] & CLOCK_LOCAL != 0 { self.zone.utc(arg[0].into()) } else { arg[0].into() };
                if !request.has_right("clock") {
                    return Err(Error::DENIED);
                }
                if !(CLOCK_EARLIEST.into()..=u32::MAX.into()).contains(&time) || arg[1] > 999_999 || !(CLOCK_FROM_EVO..=CLOCK_FROM_USER).contains(&from) {
                    return Err(Error::BAD_VALUE);
                }
                if from < self.source && arg[2] & CLOCK_ASKED == 0 {
                    return Err(Error::DENIED);
                }
                self.shift = time * 1_000_000 + i64::from(arg[1]) - os::clock_us() as i64;
                self.source = from;
                self.told = self.minutes();
                self.tell(CLOCK_TIME);
                Ok(([0; 4], ""))
            }
            CLOCK_WATCH => self.watchers.add(request).map(|()| ([0; 4], "")),
            CLOCK_PLACE => {
                let (name, rule) = PLACES.get(arg[0] as usize).ok_or(Error::NOT_FOUND)?;
                let zone = Zone::read(rule).unwrap_or_default();
                Ok(([zone.minutes(self.now() / 1_000_000) as u32, zone.changes().into(), 0, 0], name))
            }
            _ => Err(Error::NO_OPERATION),
        }
    }
}

fn main() -> Result {
    let settings = Settings::open()?;
    let (calls, changes) = (Port::serve("clock")?, Port::new()?);
    let _ = settings.watch("clock.", &changes);
    let mut clock = Clock { settings, shift: 0, source: CLOCK_UNKNOWN, zone: Zone::default(), told: 0, watchers: Watchers::new() };
    clock.choose();
    loop {
        let got = os::receive_any(&mut [], if clock.zone.changes() { Duration::from_secs(60) } else { FOREVER });
        clock.look(CLOCK_SUMMER); // и при каждом вызове: спрашивают часто — минута тишины могла бы и не наступить
        match got {
            Ok((port, message)) if port == changes.id() => {
                if let Message::Gone(_) = message {
                    let _ = clock.settings.watch("clock.", &changes); // служба настроек перезапустилась
                }
                clock.choose();
            }
            Ok((port, Message::Request(mut request, _))) if port == calls.id() => {
                let _ = match clock.serve(&mut request) {
                    Ok((ret, name)) => request.reply(0, ret, name.as_bytes()),
                    Err(why) => request.refuse(why),
                };
            }
            Ok((_, Message::Gone(client))) => clock.watchers.gone(client),
            _ => {}
        }
    }
}
