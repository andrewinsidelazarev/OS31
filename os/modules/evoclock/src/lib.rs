//! Служба evoclock: часы Evo и время ОС.
//!
//! Evo на связи — её время становится временем ОС. Пришло более точное, из сети или от человека, — оно записывается в часы Evo, если
//! разошлось с ними больше чем на секунду: следующее включение начнётся с верного. И то и другое человек может выключить: настройки
//! `evoclock.read` и `evoclock.write`, `no`.
//!
//! Часы Evo показывают местное время — их ставят в TS-BIOS по часам на стене. Время ОС — по Гринвичу. Летнего времени часы Evo не знают:
//! настал день перевода — стрелки переводит эта служба. Если плата в этот день была выключена, она переводит их при следующем включении: на
//! сколько минут от Гринвича часы Evo отстоят, записано в настройке `evoclock.zone`.
#![no_std]

mod chip;

use core::time::Duration;
use os::{Call, Error, Message, Port, Result, Service, abi::*, alloc::format, evo::Evo, info, settings::Settings, time::Date, warn};

os::program!(main);

struct EvoClock {
    evo: Evo,
    clock: Service,
    /// Брать время у Evo; ставить часы Evo.
    read: bool,
    write: bool,
    /// Летнее время началось или кончилось, а стрелки Evo ещё прежние.
    summer: bool,
    /// Часы Evo после включения ещё не читали.
    first: bool,
    /// Что записано в `evoclock.zone`.
    kept: Option<i32>,
    /// О каждой беде — одна строка в журнале, а не строка в минуту.
    said: &'static str,
}
impl EvoClock {
    fn choose(&mut self, settings: &Settings) {
        let allowed = |key| !settings.get(key).is_ok_and(|value| value == "no");
        (self.read, self.write) = (allowed("evoclock.read"), allowed("evoclock.write"));
    }
    fn report(&mut self, line: &'static str) {
        if !line.is_empty() && line != self.said {
            warn!("Evo clock: {line}");
        }
        self.said = line;
    }
    /// Сверить часы: у ОС время точнее — поставить часы Evo, иначе взять время у них. Секунда разницы — не разница.
    fn agree(&mut self, settings: &Settings) {
        if !self.read && !self.write {
            return;
        }
        let shows = chip::read(&self.evo);
        if let Err(why) = shows
            && why.0 != EVO_E_CLOCK
        {
            return self.report(why.text());
        }
        // Местное время ОС: в нём живут часы Evo.
        let Ok(answer) = self.clock.call(Call::new(CLOCK_GET)) else { return };
        let [seconds, microseconds, zone, source] = answer.ret;
        let local = seconds.wrapping_add(zone.wrapping_mul(60)); // пояс со знаком: минус при сложении работает сам
        if source != CLOCK_UNKNOWN && shows.is_ok_and(|shows| shows.abs_diff(local) <= 1) {
            self.summer = false;
            self.remember(settings);
            return self.report("");
        }
        if source > CLOCK_FROM_EVO || self.summer {
            if self.write {
                chip::wait_second(microseconds);
                let set = chip::set(&self.evo, local + 1);
                self.report(set.map_or_else(|why| why.text(), |()| ""));
                if set.is_ok() {
                    self.summer = false;
                    self.remember(settings);
                    info!("Evo clock set");
                }
            }
            return;
        }
        match shows {
            Err(why) => self.report(why.text()),
            Ok(shows) if self.read => match self.clock.call(Call::new(CLOCK_SET).args([shows, 0, CLOCK_FROM_EVO | CLOCK_LOCAL, 0])) {
                Ok(_) => {
                    self.report("");
                    if core::mem::take(&mut self.first) && self.missed(shows) {
                        // Время ОС уже верное, и о нём придёт событие: тогда переведутся и стрелки Evo.
                        self.summer = true;
                        return info!("summer time changed while the power was off: the Evo clock will be moved");
                    }
                    self.remember(settings);
                    let Date { year, month, day, hour, minute, second } = Date::of(shows);
                    info!("time from the Evo clock: {year}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}");
                }
                Err(Error::BAD_VALUE) => self.report(os::evo::Refusal(EVO_E_CLOCK).text()),
                Err(_) => {}
            },
            Ok(_) => {}
        }
    }
    /// На сколько минут сейчас отличается от Гринвича местное время.
    fn zone(&self) -> Option<i32> {
        let answer = self.clock.call(Call::new(CLOCK_GET)).ok()?;
        (answer.ret[3] != CLOCK_UNKNOWN).then_some(answer.ret[2] as i32)
    }
    /// Часы Evo и время ОС согласны: записать, по какому поясу. Пишем, только когда он стал другим.
    fn remember(&mut self, settings: &Settings) {
        let zone = self.zone();
        if zone.is_some() && zone != self.kept && zone.is_some_and(|zone| settings.set("evoclock.zone", &format!("{zone}")).is_ok()) {
            self.kept = zone;
        }
    }
    /// Часы Evo шли без нас и показывают час, который был до перевода? Тогда время ОС — по прежнему поясу. Другая разница, не час, — это сменили
    /// город, и часы на стене верны.
    fn missed(&self, shows: u32) -> bool {
        let Some((kept, zone)) = self.kept.zip(self.zone()) else { return false };
        let late = self.write && (kept - zone).abs() == 60;
        late && self.clock.call(Call::new(CLOCK_SET).args([shows.wrapping_sub((kept * 60) as u32), 0, CLOCK_FROM_EVO, 0])).is_ok()
    }
}

fn main() -> Result {
    let (settings, evo, clock) = (Settings::open()?, Evo::open()?, Service::open("clock")?);
    let (changes, sessions, ticks) = (Port::new()?, Port::new()?, Port::new()?);
    let watch_clock = |clock: &Service| clock.watch(CLOCK_WATCH, &[], &ticks);
    let _ = settings.watch("evoclock.", &changes);
    let _ = evo.watch(&sessions);
    let _ = watch_clock(&clock);
    let kept = settings.get("evoclock.zone").ok().and_then(|zone| zone.parse().ok());
    let mut it = EvoClock { evo, clock, read: true, write: true, summer: false, first: true, kept, said: "" };
    it.choose(&settings);
    loop {
        if it.evo.session().number != 0 {
            it.agree(&settings);
        }
        // Событие любой из служб — повод сверить часы, и раз в минуту — тоже: ход у них разный. Это один приказ.
        let mut wait = Duration::from_secs(60);
        while let Ok((port, message)) = os::receive_any(&mut [], wait) {
            wait = Duration::ZERO;
            let _ = match message {
                // Служба перезапустилась и не знает, что мы ждём её событий.
                Message::Gone(_) if port == changes.id() => settings.watch("evoclock.", &changes),
                Message::Gone(_) if port == sessions.id() => it.evo.watch(&sessions),
                Message::Gone(_) => watch_clock(&it.clock),
                Message::Event(event) if port == ticks.id() => {
                    it.summer |= event.code == CLOCK_CHANGED && event.arg[1] == CLOCK_SUMMER;
                    if event.code == CLOCK_CHANGED && event.arg[1] == CLOCK_ZONE {
                        it.remember(&settings); // пояс выбрал человек: это не перевод стрелок, даже если разница — час
                    }
                    Ok(())
                }
                _ => Ok(()),
            };
            if port == changes.id() {
                it.choose(&settings);
            }
        }
    }
}
