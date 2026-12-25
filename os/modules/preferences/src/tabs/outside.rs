//! Сеть, дата и время.
use crate::{
    facts::{dotted, word},
    page::{Act, Chip, Dialog, Page},
    work::Job,
};
use os::{
    abi::*,
    alloc::{format, string::String, vec, vec::Vec},
    icons::{self, Icon},
    time::Date,
};

fn wave(signal: i32) -> Icon {
    match signal {
        -59..=0 => &icons::WIFI3,
        -72..=-60 => &icons::WIFI2,
        _ => &icons::WIFI1,
    }
}
fn strong(signal: i32) -> &'static str {
    match signal {
        -59..=0 => "signal.good",
        -72..=-60 => "signal.middle",
        _ => "signal.weak",
    }
}
/// Адаптер, через который идёт дорога наружу.
pub fn main_link(links: &[net_info]) -> Option<&net_info> {
    links.iter().find(|link| link.flags & NET_MAIN != 0).or_else(|| links.iter().find(|link| link.flags & NET_ONLINE != 0))
}

pub fn network(p: &mut Page) {
    let (words, facts) = (p.words, p.facts);
    match &facts.wifi {
        None => p.note("wifi.absent", words.say("wifi.absent?").into()).trouble = true,
        Some(wifi) => {
            let on = wifi.state != WIFI_OFF;
            let row = p.switch("wifi.on", on, Act::Do(Job::WifiSwitch(!on)));
            row.about = match wifi.state {
                WIFI_OFF => words.say("wifi.is.off").into(),
                WIFI_JOINED => {
                    format!(
                        "{} {} · {} ({} dBm) · {} {}",
                        words.say("wifi.joined"),
                        wifi.name,
                        words.say(strong(wifi.signal)),
                        wifi.signal,
                        words.say("channel"),
                        wifi.channel
                    )
                }
                WIFI_JOINING => format!("{} {}", words.say("wifi.joining"), wifi.name),
                WIFI_SEARCHING => words.say("wifi.searching").into(),
                _ => words.say("wifi.alone").into(),
            };
            if on {
                let busy = facts.busy.contains(&"scan");
                p.head_with(
                    "wifi.list",
                    vec![
                        Chip::new(words.say(if busy { "wifi.scan" } else { "wifi.again" }), Act::Do(Job::Scan)),
                        Chip::main(words.say("wifi.hidden"), Act::Dialog(Dialog::Hidden)),
                    ],
                );
                let heard = facts.heard.as_deref().unwrap_or_default();
                let is = |network: &wifi_network, flag: u32| u32::from(network.flags) & flag != 0;
                for network in heard.iter().filter(|network| network.name[0] != 0) {
                    let name = word(&network.name);
                    let (known, current) = (wifi.known.contains(&name), is(network, WIFI_CURRENT) || (wifi.state == WIFI_JOINED && wifi.name == name));
                    let mut chips = Vec::new();
                    if current || network.security == 5 {
                        // Уже в ней. Или это сеть с входом по имени и паролю организации: так ОС входить не умеет.
                    } else if network.security == 0 || known {
                        chips.push(Chip::main(words.say("wifi.join"), Act::Do(Job::Join(name.clone(), String::new()))));
                    } else {
                        chips.push(Chip::main(words.say("wifi.join"), Act::Dialog(Dialog::Join(name.clone()))));
                    }
                    if known {
                        chips.push(Chip::danger(words.say("forget"), Act::Dialog(Dialog::Ask("ask.wifi", name.clone(), Job::Forget(name.clone())))));
                    }
                    let locked = words.say(match network.security {
                        0 => "wifi.open",
                        5 => "wifi.company",
                        _ => "wifi.locked",
                    });
                    let signal = words.say(strong(network.signal.into()));
                    let state = if current { words.say("wifi.here") } else { if known { words.say("wifi.known") } else { locked } };
                    p.item(wave(network.signal.into()), &name, format!("{state} · {signal}"), chips).good = current;
                }
                // Знакомая сеть, которой здесь не слышно: её тоже можно забыть.
                for name in wifi.known.iter().filter(|name| !heard.iter().any(|network| word(&network.name) == **name)) {
                    let forget = Chip::danger(words.say("forget"), Act::Dialog(Dialog::Ask("ask.wifi", name.clone(), Job::Forget(name.clone()))));
                    p.item(&icons::WIFI0, name, words.say("wifi.far").into(), vec![forget]);
                }
            }
        }
    }

    p.head("net.address");
    let main = main_link(&facts.links);
    let own = facts.has("net.wifi.address");
    let row = p.segments(
        "net.way",
        vec![
            Chip::new(words.say("net.auto"), if own { Act::Risky("net.wifi.address", None) } else { Act::Set("net.wifi.address", None) }).on(!own),
            Chip::new(words.say("net.hand"), Act::Dialog(Dialog::Address)).on(own),
        ],
    );
    if let Some(link) = main {
        row.about = format!(
            "{} {}\n{} {} · DNS {}\nMAC {}",
            words.say("net.mine"),
            dotted(link.address),
            words.say("net.router"),
            dotted(link.gateway),
            dotted(link.dns),
            link.mac.map(|byte| format!("{byte:02X}")).join("-")
        );
    }
    p.field("net.name", "net.name", os::abi::OS_HOST);

    p.head("share");
    for (which, (id, prefix, start)) in [("share.smb", "smb", r"\\"), ("share.ftp", "ftp", "ftp://")].into_iter().enumerate() {
        let share = &facts.shares[which];
        let on = facts.has(&format!("{prefix}.password"));
        let act = if on { Act::Do(Job::Share(which, String::new(), String::new())) } else { Act::Dialog(Dialog::Share(which)) };
        let row = p.switch(id, on, act);
        if on {
            row.about = match (share.state, main) {
                (SHARE_WAITS, _) => words.say("share.waits").into(),
                (_, None) => words.say("share.nonet").into(),
                (_, Some(link)) => format!("{start}{} · {} {}", dotted(link.address), words.say("share.user"), facts.get(&format!("{prefix}.user"))),
            };
            for [address, seconds, entered] in &share.guests {
                let about = if *entered == 0 { words.say("guest.asked").into() } else { format!("{} {}", seconds / 60, words.say("minutes")) };
                p.item(&icons::COMPUTER, &dotted(address.to_le_bytes()), about, Vec::new());
            }
        }
    }

    p.head("proxy");
    p.yes("proxy.on", "net.proxy.on", false);
    if facts.get("net.proxy.on") == "yes" {
        p.choice("proxy.kind", "net.proxy.kind", "http", &[("HTTP", "http"), ("SOCKS5", "socks")]);
        // Пустое поле здесь и значит «не нужно»: отдельной ссылки «Вернуть обычное» им не надо.
        p.field("proxy.address", "net.proxy.address", "192.168.1.5:3128").usual = None;
        p.field("proxy.user", "net.proxy.user", words.say("proxy.nobody")).usual = None;
        let hint = words.say(if facts.has("net.proxy.password") { "secret.set" } else { "proxy.nobody" });
        if let crate::page::Control::Field { secret, .. } = &mut p.field("proxy.password", "net.proxy.password", hint).control {
            *secret = true;
        }
        p.field("proxy.except", "net.proxy.except", "example.org *.lan").usual = None;
    }
}

/// Часы и минуты так, как привык человек.
pub fn clock_text(date: &Date, twelve: bool) -> String {
    if !twelve {
        return format!("{}:{:02}", date.hour, date.minute);
    }
    format!("{}:{:02} {}", (date.hour + 11) % 12 + 1, date.minute, if date.hour < 12 { "AM" } else { "PM" })
}
/// На сколько часов этот пояс впереди Гринвича.
pub fn zone_text(zone: i32) -> String {
    let (sign, zone) = (if zone < 0 { '-' } else { '+' }, zone.abs());
    if zone % 60 == 0 { format!("UTC{sign}{}", zone / 60) } else { format!("UTC{sign}{}:{:02}", zone / 60, zone % 60) }
}
pub const SERVERS: [&str; 4] = ["pool.ntp.org", "time.google.com", "time.cloudflare.com", "time.windows.com"];

pub fn time(p: &mut Page) {
    let (words, facts) = (p.words, p.facts);
    let twelve = facts.get("clock.hours") == "12";
    let row = p.chips("time.now", vec![Chip::new(words.say("time.hand"), Act::Dialog(Dialog::Time))]);
    let local = |seconds: u32, zone: i32| Date::of(seconds.wrapping_add_signed(zone));
    row.about = match facts.now {
        Some(now) => {
            let date = local(now.seconds, now.zone);
            let from = words.say(["time.from.none", "time.from.evo", "time.from.net", "time.from.user"].get(now.source as usize).unwrap_or(&"time.from.none"));
            format!("{}, {:02}.{:02}.{} · {from}", clock_text(&date, twelve), date.day, date.month, date.year)
        }
        None => words.say("time.none").into(),
    };

    p.head("zone");
    let city = facts.get("clock.zone");
    let found = facts.cities.iter().find(|one| one.name == city);
    let row = p.chips("zone.city", vec![Chip::main(words.say("choose"), Act::Dialog(Dialog::City))]);
    if !city.is_empty() {
        row.about = found.map_or_else(|| city.into(), |one| format!("{} · {}", one.name, zone_text(one.zone)));
    }
    if found.is_none_or(|one| one.summer) {
        p.yes("zone.summer", "clock.summer", true);
    }

    p.head("internet");
    p.yes("internet.on", "nettime.on", true);
    let (state, when, server) = &facts.internet;
    let busy = facts.busy.contains(&"sync");
    let row = p.chips("internet.sync", vec![Chip::new(words.say(if busy { "sync.busy" } else { "sync.do" }), Act::Do(Job::Sync))]);
    if *when != 0 {
        let date = local(*when, facts.now.map_or(0, |now| now.zone));
        row.about = format!("{} {}, {:02}.{:02} · {server}", words.say("sync.last"), clock_text(&date, twelve), date.day, date.month);
    } else if *state == NETTIME_SILENT {
        (row.about, row.trouble) = (words.say("time.silent").into(), true);
    }
    let now = p.now("nettime.server", SERVERS[0]);
    let mut chips: Vec<_> = SERVERS.iter().map(|one| Chip::new(one, Act::Set("nettime.server", Some((*one).into()))).on(*one == now)).collect();
    let own = !SERVERS.contains(&now.as_str());
    chips.push(Chip::new(if own { &now } else { words.say("server.own") }, Act::Dialog(Dialog::Server)).on(own));
    p.segments("internet.server", chips);

    p.head("evoclock");
    p.yes("evoclock.read", "evoclock.read", true);
    p.yes("evoclock.write", "evoclock.write", true);

    p.head("time.look");
    p.choice("time.hours", "clock.hours", "24", &[("hours.24", "24"), ("hours.12", "12")]);
    p.choice("time.week", "clock.week", "monday", &[("day1", "monday"), ("day7", "sunday"), ("day6", "saturday")]);
}
