//! Команда `time`: который час, город, по которому его считать, и сверка с интернетом.
use crate::{common::*, line::Console, say};
use core::time::Duration;
use os::{
    Call, Error, Result, Service,
    abi::*,
    alloc::{string::String, vec::Vec},
    settings::Settings,
    time::Date,
};

/// Города, из которых можно выбрать.
pub fn cities() -> Vec<String> {
    Service::open("clock").map(|clock| answers(&clock, CLOCK_PLACE, 40)).unwrap_or_default()
}

fn show(c: &mut Console) -> Result {
    let [seconds, _, zone, source] = Service::open("clock")?.call(Call::new(CLOCK_GET))?.ret;
    let zone = zone as i32;
    let city = Settings::open()?.get("clock.zone").ok();
    if source == CLOCK_UNKNOWN {
        say!(c, "The OS does not know the time yet.\n");
    } else {
        let now = seconds.wrapping_add_signed(zone * 60);
        let Date { hour, minute, second, .. } = Date::of(now);
        say!(c, "{} {hour:02}:{minute:02}:{second:02}, ", Day(now));
        // Пояс бывает и числом минут: тогда города нет.
        if let Some(city) = city.as_ref().filter(|city| city.starts_with(|first: char| first.is_ascii_alphabetic())) {
            say!(c, "{city}, ");
        }
        let source = ["", "Evo clock", "network", "user"].get(source as usize).unwrap_or(&"?");
        say!(c, "UTC{}{}:{:02}. Set by: {source}.\n", if zone < 0 { '-' } else { '+' }, zone.abs() / 60, zone.abs() % 60);
    }
    internet(c);
    if city.is_none() {
        say!(c, "Your city is not chosen, so this is the time of Greenwich. Choose it: time zone\n");
    }
    Ok(())
}

/// Одной строкой: сверяются ли часы с интернетом и когда это было.
fn internet(c: &mut Console) {
    let mut server = [0; 128];
    let Ok(service) = Service::open("nettime") else { return };
    let Ok(answer) = service.call(Call::new(NETTIME_STATE).receive(&mut server)) else { return };
    let server = name(&server[..answer.size]);
    match (answer.ret[0], answer.ret[1]) {
        (NETTIME_OFF, _) => say!(c, "The OS does not take the time from the internet. Turn on: time internet on\n"),
        (NETTIME_SILENT, _) => say!(c, "The time servers on the internet do not answer.\n"),
        (_, 0) => {}
        (_, when) => {
            let zone = Service::open("clock").and_then(|clock| clock.call(Call::new(CLOCK_GET))).map_or(0, |answer| answer.ret[2] as i32);
            let when = when.wrapping_add_signed(zone * 60);
            let Date { hour, minute, .. } = Date::of(when);
            say!(c, "Checked with {server}: {} {hour:02}:{minute:02}.\n", Day(when));
        }
    }
}

/// `time sync`: сверить сейчас.
fn sync(c: &mut Console) -> Result {
    match Service::open("nettime")?.call(Call::new(NETTIME_SYNC)) {
        Err(Error::ABSENT) => return Ok(say!(c, "The network is not connected.\n")),
        Err(Error::IO) => return Ok(say!(c, "The time servers on the internet do not answer.\n")),
        other => other?,
    };
    show(c)
}

pub fn time(c: &mut Console, rest: &str) -> Result {
    let (order, wanted) = word(rest);
    match order {
        "" => return show(c),
        "sync" => return sync(c),
        "internet" if matches!(wanted, "on" | "off") => {
            Settings::open()?.set("nettime.on", if wanted == "on" { "yes" } else { "no" })?;
            os::sleep(Duration::from_millis(200));
            return show(c);
        }
        "zone" => {}
        _ => return Ok(say!(c, "Usage: time, time sync, time internet on, time internet off, time zone, time zone CITY\n")),
    }
    let cities = cities();
    if wanted.is_empty() {
        for line in cities.chunks(5) {
            line.iter().for_each(|city| say!(c, "{city:<15}"));
            say!(c, "\n");
        }
        return Ok(say!(c, "Choose the nearest city with the same time as yours: time zone Rome\n"));
    }
    let Some(city) = cities.iter().find(|city| city.eq_ignore_ascii_case(wanted)) else {
        return Ok(say!(c, "There is no \"{wanted}\" in the list. See it: time zone\n"));
    };
    Settings::open()?.set("clock.zone", city)?;
    os::sleep(Duration::from_millis(200)); // о новой настройке служба часов узнаёт из события
    show(c)
}
