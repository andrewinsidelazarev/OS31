//! Команда `wifi`.
use crate::{common::*, line::Console, say};
use core::time::Duration;
use os::{
    Call, Error, Result, Service,
    abi::*,
    alloc::{vec, vec::Vec},
    bytes_of_mut,
};

fn why(why: u32) -> &'static str {
    match why {
        WIFI_WHY_ABSENT => "no such network in range",
        WIFI_WHY_PASSWORD => "wrong password",
        WIFI_WHY_SECURITY => "this kind of security is not supported",
        WIFI_WHY_REFUSED => "refused by the access point",
        WIFI_WHY_LOST => "connection lost",
        WIFI_WHY_NO_ANSWER => "the access point does not answer",
        _ => "",
    }
}
fn strength(signal: i32) -> &'static str {
    match signal {
        -60.. => "strong",
        -72.. => "fair",
        -82.. => "weak",
        _ => "very weak",
    }
}

fn state(c: &mut Console, wifi: &Service) -> Result {
    let (name, [state, failed, signal, channel]) = answer(wifi, Call::new(WIFI_STATE), WIFI_NAME_SIZE as usize)?;
    match state {
        WIFI_OFF => return Ok(say!(c, "Wi-Fi is off. Turn it on: wifi on\n")),
        WIFI_ALONE => return Ok(say!(c, "No known networks. Join one: wifi join\n")),
        WIFI_JOINING => return Ok(say!(c, "Joining \"{name}\".\n")),
        WIFI_SEARCHING => say!(c, "Looking for known networks{}{}.\n", if failed == 0 { "" } else { ". Last time: " }, why(failed)),
        _ => say!(c, "Joined \"{name}\". Signal {} dBm, {}. Channel {channel}.\n", signal as i32, strength(signal as i32)),
    }
    let known: Vec<_> = answers(wifi, WIFI_KNOWN, WIFI_NAME_SIZE as usize).iter().map(|name| os::alloc::format!(" \"{name}\"")).collect();
    say!(c, "Known networks:{}\n", known.join(","));
    Ok(())
}

fn scan(c: &mut Console, wifi: &Service) -> Result<Vec<wifi_network>> {
    say!(c, "Scanning…\n");
    let mut seen = vec![wifi_network::default(); 64];
    let count = wifi.call(Call::new(WIFI_SCAN).receive(bytes_of_mut(&mut seen)))?.ret[0];
    seen.truncate(count as usize);
    if seen.is_empty() {
        say!(c, "No networks in range.\n");
    }
    for (i, network) in seen.iter().enumerate() {
        let security = ["open", "WEP", "WPA", "WPA2", "WPA3", "enterprise"].get(usize::from(network.security)).unwrap_or(&"?");
        let ours = match u32::from(network.flags) {
            flags if flags & WIFI_CURRENT != 0 => ", joined",
            flags if flags & WIFI_KNOWN_NETWORK != 0 => ", known",
            _ => "",
        };
        say!(c, "{:3}  {:<32} {:4} dBm  {security}{ours}\n", i + 1, name(&network.name), network.signal);
    }
    Ok(seen)
}

/// Вошли — дождаться и адреса: без него сеть ещё бесполезна.
fn wait_address(c: &mut Console) -> Result {
    let net = Service::open("net")?;
    for _ in 0..100 {
        let ours = |info: &net_info| until_zero(&info.link) == b"link.wifi" && info.flags & NET_ONLINE != 0;
        if let Some(info) = net.all(NET_INFO)?.iter().find(|info| ours(info)) {
            return Ok(say!(c, "Address: {}\n", Ip(info.address)));
        }
        os::sleep(Duration::from_millis(200));
    }
    Ok(say!(c, "The network has not given an address yet. Check later: net\n"))
}

fn join(c: &mut Console, wifi: &Service, name: &str) -> Result {
    let (mut seen, mut chosen) = (Vec::new(), name.as_bytes().to_vec());
    if name.is_empty() {
        seen = scan(c, wifi)?;
        let Some(typed) = c.ask("Network number or name: ").filter(|typed| !typed.is_empty()) else { return Ok(()) };
        let numbered = typed.parse::<usize>().ok().and_then(|number| seen.get(number.checked_sub(1)?));
        chosen = numbered.map_or(typed.into_bytes(), |network| until_zero(&network.name).to_vec());
    }
    // Пароль не нужен, только если открыты все точки с этим именем.
    let mut same = seen.iter().filter(|network| until_zero(&network.name) == chosen).peekable();
    let open = same.peek().is_some() && same.all(|network| network.security == 0);
    let password = if open { None } else { Some(c.password("Password (empty for an open network): ")) };
    let password = match &password {
        Some(None) => return Ok(()), // передумал
        Some(Some(typed)) => typed,
        None => "",
    };
    if chosen.len() >= WIFI_NAME_SIZE as usize || password.len() >= WIFI_PASSWORD_SIZE as usize {
        return Err(Error::TOO_BIG);
    }
    say!(c, "Joining \"{}\"…\n", os::alloc::string::String::from_utf8_lossy(&chosen));
    let mut order = [&chosen[..], password.as_bytes()].join(&0);
    let (status, answer) = wifi.attempt(Call::new(WIFI_JOIN).send(&order));
    os::wipe(&mut order);
    if status == Err(Error::IO) {
        return Ok(say!(c, "Failed: {}.\n", why(answer.ret[0])));
    }
    status?;
    say!(c, "Connected. The network and its password are saved.\n");
    match wait_address(c) {
        Err(Error::ABSENT) => Ok(()), // в этой ОС нет службы сети
        done => done,
    }
}

pub fn wifi(c: &mut Console, rest: &str) -> Result {
    let (order, name) = word(rest);
    let wifi = Service::open("wifi")?;
    match order {
        "" => return state(c, &wifi),
        "scan" => return scan(c, &wifi).map(drop),
        "join" => return join(c, &wifi, name),
        "forget" => wifi.call(Call::new(WIFI_FORGET).send(name.as_bytes()))?,
        "on" | "off" => wifi.call(Call::new(WIFI_SWITCH).args([u32::from(order == "on"), 0, 0, 0]))?,
        _ => return Ok(say!(c, "Usage: wifi, wifi scan, wifi join, wifi forget NAME, wifi on, wifi off\n")),
    };
    Ok(say!(c, "Done.\n"))
}
