//! Команды `net`, `find`, `ping`, `arp`, `hostname`: адреса этой платы, чужих серверов и соседей по сети.
use crate::{common::*, line::Console, say};
use os::{
    Call, Error, Result, Service,
    abi::*,
    alloc::{format, string::String, vec::Vec},
    net::{Access, Net},
    settings::Settings,
};

/// Почему служба `net` не пустила саму консоль: такое правило поставил человек.
pub const FORBIDDEN: &str = "you do not let the console there. See: net access";

/// Кто сейчас в сети, с кем и насколько далеко его пускают. `net access PROGRAM home` — сменить.
fn access(c: &mut Console, rest: &str) -> Result {
    let (program, wish) = word(rest);
    let settings = Settings::open()?;
    if !program.is_empty() {
        let Some(access) = WORDS.iter().find(|known| known.0 == wish).map(|known| known.1) else {
            return Ok(say!(c, "Usage: net access PROGRAM internet, or home, or none\n"));
        };
        access.give(&settings, program)?;
        return Ok(say!(c, "{program}: {}.\n", far(access)));
    }
    let mut talks = Net::open()?.talks()?;
    // Дальше дома этим не уйти по их собственному описанию: правила у них нет.
    let mut names: Vec<String> = talks.iter().map(|talk| talk.client.clone()).collect();
    names.extend(settings.list("net.access.")?.iter().filter_map(|one| Access::program(&one.key)));
    names.sort();
    names.dedup();
    talks.retain(|talk| talk.with().is_some());
    for name in &names {
        let mut with: Vec<String> = Vec::new();
        for talk in talks.iter().filter(|talk| talk.client == *name) {
            let line = format!("{} {}", if talk.came { "guest" } else { "talks to" }, talk.with().unwrap_or_default());
            if !with.contains(&line) {
                with.push(line);
            }
        }
        say!(c, "  {name:<16} {:<34} {}\n", far(Access::of(&settings, name)?), with.join(", "));
    }
    if names.is_empty() {
        say!(c, "Nobody is in the network now, and nobody is restricted.\n");
    }
    Ok(say!(c, "Computers may connect to the board only from the home network.\n"))
}
const WORDS: [(&str, Access); 3] = [("internet", Access::Everywhere), ("home", Access::Home), ("none", Access::Nowhere)];
/// Доступ словами.
pub fn far(access: Access) -> &'static str {
    match access {
        Access::Everywhere => "the Internet and the home network",
        Access::Home => "only the home network",
        Access::Nowhere => "no network",
    }
}

pub fn net(c: &mut Console, rest: &str) -> Result {
    match word(rest) {
        ("", _) => {}
        ("access", rest) => return access(c, rest),
        _ => return Ok(say!(c, "Usage: net, net access, net access PROGRAM home\n")),
    }
    let links = Service::open("net")?.all::<net_info>(NET_INFO)?;
    let Some(first) = links.first() else { return Ok(say!(c, "No network adapters.\n")) };
    say!(c, "Host name: {}\n", name(&first.name));
    for link in &links {
        let kind = match until_zero(&link.link) {
            b"link.wifi" => "Wi-Fi".into(),
            b"link.wire" => "Wire".into(),
            _ => name(&link.link),
        };
        let mac = link.mac.map(|byte| format!("{byte:02X}")).join("-"); // по нему плату видно в списке роутера
        let has = |flag| link.flags & flag != 0;
        if !has(NET_ONLINE) {
            say!(c, "{kind}: {}. MAC {mac}\n", if has(NET_LINK) { "connected, no address yet" } else { "not connected" });
            continue;
        }
        let given = if has(NET_AUTOMATIC) { "given by the network" } else { "from settings" };
        say!(c, "{kind}: address {}, {given}{}\n", Ip(link.address), if has(NET_MAIN) { "; main" } else { "" });
        say!(c, "  mask {}, router {}, DNS {}", Ip(link.mask), Ip(link.gateway), Ip(link.dns));
        if link.dns_second[0] != 0 {
            say!(c, " and {}", Ip(link.dns_second));
        }
        say!(c, "\n  MAC {mac}, frames received {}, sent {}, dropped {}\n", link.received, link.sent, link.dropped);
    }
    let settings = Settings::open()?;
    if settings.get("net.proxy.on").is_ok_and(|on| on == "yes") {
        let kind = if settings.get("net.proxy.kind").is_ok_and(|kind| kind == "socks") { "SOCKS5" } else { "HTTP" };
        say!(c, "Proxy server: {}, {kind}\n", settings.get("net.proxy.address").unwrap_or_default());
    }
    Ok(())
}

/// Сеть выключена? Тогда команде, которой она нужна, предложить включить её (решение пользователя 27.12.2026) и подождать,
/// пока плата войдёт в знакомую сеть. Ответ `false` — команду не продолжать: человек отказался или сеть так и не появилась.
///
/// Спрашиваем только тогда, когда Wi-Fi именно выключен. Если он включён, но сети нет, команда пробует сама и сама говорит,
/// что не вышло: адрес `127.0.0.1` и имя `localhost` отвечают и без сети.
pub fn online(c: &mut Console) -> Result<bool> {
    let net = Service::open("net")?;
    let up = |net: &Service| net.all::<net_info>(NET_INFO).is_ok_and(|links| links.iter().any(|link| link.flags & NET_ONLINE != 0));
    if up(&net) {
        return Ok(true);
    }
    let Ok(wifi) = Service::open("wifi") else { return Ok(true) };
    if wifi.call(Call::new(WIFI_STATE)).is_ok_and(|answer| answer.ret[0] != WIFI_OFF) {
        return Ok(true);
    }
    if !c.agree("The network is off. Turn Wi-Fi on? (yes/no): ") {
        return Ok(false);
    }
    wifi.call(Call::new(WIFI_SWITCH).args([1, 0, 0, 0]))?;
    say!(c, "Wi-Fi is on. Waiting for the network...\n");
    for _ in 0..40 {
        os::sleep(core::time::Duration::from_millis(500));
        if up(&net) {
            return Ok(true);
        }
    }
    say!(c, "Still not connected. See: wifi\n");
    Ok(false)
}
/// Адрес по имени или по числам с точками: `example.org`, `192.168.1.1`.
fn address(net: &Service, name: &str) -> core::result::Result<[u8; 4], &'static str> {
    let mut found = [net_address::default()];
    let call = Call::new(NET_FIND).args([15_000, 0, 0, 0]).send(name.as_bytes()).receive(os::bytes_of_mut(&mut found));
    match net.attempt(call) {
        (Ok(_), _) => {
            let [a, b, d, e, ..] = found[0].ip;
            Ok([a, b, d, e])
        }
        (Err(Error::IO), answer) if answer.ret[0] == NET_E_NO_DNS => Err("the network is not connected"),
        (Err(Error::IO), answer) if answer.ret[0] == NET_E_FORBIDDEN => Err(FORBIDDEN),
        (Err(Error::BAD_VALUE), _) => Err("this is not a name of a server"),
        _ => Err("no such name, or the DNS server does not answer"),
    }
}
/// `ping`: четыре пробы, по одной в секунду, как привыкли. О каждой — строка: ответ и время в пути либо «нет ответа».
pub fn ping(c: &mut Console, rest: &str) -> Result {
    let name = rest.split(' ').next().unwrap_or("");
    if name.is_empty() {
        return Ok(say!(c, "Usage: ping NAME or ping ADDRESS. For example: ping 192.168.1.1\n"));
    }
    if !online(c)? {
        return Ok(());
    }
    let net = Service::open("net")?;
    let ip = match address(&net, name) {
        Ok(ip) => ip,
        Err(why) => return Ok(say!(c, "Failed: {why}.\n")),
    };
    say!(c, "Pinging {name} [{}], 32 bytes:\n", Ip(ip));
    let mut to = [net_address::default()];
    to[0].ip[..4].copy_from_slice(&ip);
    to[0].family = 4;
    let (mut times, wait) = (os::alloc::vec::Vec::new(), 2000);
    const PROBES: u32 = 4;
    for probe in 1..=PROBES {
        let started = os::clock_us();
        let call = Call::new(NET_PING).args([wait, probe, 0, 0]).send(os::bytes_of(&to)).timeout(core::time::Duration::from_millis(u64::from(wait) + 1000));
        match net.attempt(call) {
            (Ok(_), answer) => {
                times.push(answer.ret[0]);
                let time = if answer.ret[0] == 0 { String::from("under 1 ms") } else { format!("{} ms", answer.ret[0]) };
                say!(c, "Reply from {}: time {time}, TTL {}\n", Ip(ip), answer.ret[1]);
            }
            (Err(Error::TIMEOUT), _) => say!(c, "No reply in {} s.\n", wait / 1000),
            (Err(Error::IO), answer) if answer.ret[0] == NET_E_FORBIDDEN => return Ok(say!(c, "Failed: {FORBIDDEN}.\n")),
            // Дороги нет: сеть не подключена. Остальные пробы кончатся тем же — не тянем время.
            (Err(Error::IO), _) => return Ok(say!(c, "No way to this address: the network is not connected. See: wifi\n")),
            (Err(why), _) => return Err(why),
        }
        // Между пробами — секунда от начала прошлой: так их и считают, и чужую машину не заваливают.
        let spent = (os::clock_us() - started) / 1000;
        if probe < PROBES && spent < 1000 {
            os::sleep(core::time::Duration::from_millis(1000 - spent));
        }
    }
    let lost = PROBES - times.len() as u32;
    say!(c, "Sent {PROBES}, received {}, lost {lost} ({}%).", times.len(), lost * 100 / PROBES);
    if let (Some(fastest), Some(slowest)) = (times.iter().min(), times.iter().max()) {
        say!(c, " Fastest {fastest} ms, slowest {slowest} ms, average {} ms.", times.iter().sum::<u32>() / times.len() as u32);
    }
    Ok(say!(c, "\n"))
}
/// `arp`: соседи по сети, с которыми плата недавно говорила, — адрес и MAC каждого.
pub fn arp(c: &mut Console, _: &str) -> Result {
    if !online(c)? {
        return Ok(());
    }
    let all = Service::open("net")?.all::<net_neighbour>(NET_NEIGHBOUR)?;
    if all.is_empty() {
        return Ok(say!(c, "Nobody yet: the board has not talked to anyone in this network. Try: ping 192.168.1.1\n"));
    }
    for one in &all {
        let mac = one.mac.map(|byte| format!("{byte:02X}")).join("-");
        say!(c, "{:<16} {mac}\n", format!("{}", Ip(one.ip)));
    }
    Ok(())
}
/// `hostname`: под каким именем плату видно в сети.
pub fn hostname(c: &mut Console, _: &str) -> Result {
    let links = Service::open("net")?.all::<net_info>(NET_INFO)?;
    match links.first() {
        Some(first) => say!(c, "{}\n", name(&first.name)),
        None => say!(c, "No network adapters.\n"),
    }
    Ok(say!(c, "Change it: set net.name NAME\n"))
}

pub fn find(c: &mut Console, rest: &str) -> Result {
    if !rest.is_empty() && !online(c)? {
        return Ok(());
    }
    let mut address = [net_address::default()];
    let call = Call::new(NET_FIND).args([15_000, 0, 0, 0]).send(rest.as_bytes()).receive(os::bytes_of_mut(&mut address));
    let (status, answer) = Service::open("net")?.attempt(call);
    if status == Err(Error::IO) {
        let why = match answer.ret[0] {
            NET_E_NO_DNS => "the network is not connected",
            NET_E_FORBIDDEN => FORBIDDEN,
            _ => "no such name, or the DNS server does not answer",
        };
        return Ok(say!(c, "Failed: {why}.\n"));
    }
    status?;
    let [a, b, d, e, ..] = address[0].ip;
    Ok(say!(c, "{}\n", Ip([a, b, d, e])))
}
