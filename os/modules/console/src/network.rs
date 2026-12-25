//! Команды `net` и `find`: адреса этой платы и чужих серверов.
use crate::{common::*, line::Console, say};
use os::{Call, Error, Result, Service, abi::*, alloc::format, settings::Settings};

pub fn net(c: &mut Console, _: &str) -> Result {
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

pub fn find(c: &mut Console, rest: &str) -> Result {
    let mut address = [net_address::default()];
    let call = Call::new(NET_FIND).args([15_000, 0, 0, 0]).send(rest.as_bytes()).receive(os::bytes_of_mut(&mut address));
    let (status, answer) = Service::open("net")?.attempt(call);
    if status == Err(Error::IO) {
        let why = if answer.ret[0] == NET_E_NO_DNS { "the network is not connected" } else { "no such name, or the DNS server does not answer" };
        return Ok(say!(c, "Failed: {why}.\n"));
    }
    status?;
    let [a, b, d, e, ..] = address[0].ip;
    Ok(say!(c, "{}\n", Ip([a, b, d, e])))
}
