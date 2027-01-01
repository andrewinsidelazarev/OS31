//! Команды `tls` и `trust`: защищённые соединения и сертификаты, которым верит ОС.
use crate::{common::*, line::*, say};
use os::{
    Call, Error, Result, Service,
    abi::*,
    alloc::{format, string::String, vec, vec::Vec},
    files::Files,
};

/// Самый большой сертификат, байтов.
const LARGEST: usize = 32 * 1024;

fn why_text(why: u32) -> &'static str {
    match why {
        NET_E_REFUSED => "the server does not accept connections on this port",
        NET_E_RESET => "the server dropped the connection",
        NET_E_LOST => "the server does not answer",
        NET_E_NO_WAY | NET_E_NO_DNS => "the network is not connected or does not answer",
        NET_E_NO_NAME => "no such name",
        NET_E_FORBIDDEN => crate::network::FORBIDDEN,
        NET_E_PROXY => "the proxy server does not answer or refuses. See: net",
        TLS_E_NO_TIME => "the OS does not know the time yet, so certificate dates cannot be checked",
        TLS_E_NOT_TRUSTED => "the certificate is signed by someone the OS does not trust",
        TLS_E_EXPIRED => "the certificate has expired",
        TLS_E_TOO_EARLY => "the certificate is not valid yet. Check the clock: time",
        TLS_E_OTHER_NAME => "the certificate belongs to another server",
        TLS_E_BAD_CERTIFICATE => "the certificate is unusable: weak signature or key, or not meant for servers",
        TLS_E_REFUSED => "the server refused",
        TLS_E_NO_COMMON => "the server does not speak TLS 1.2 or 1.3",
        TLS_E_SPOILED => "data was damaged on the way",
        TLS_E_CUT => "the connection was cut",
        _ => "connection error",
    }
}

fn until(seconds: u32) -> String {
    if seconds == u32::MAX { String::from("forever") } else { format!("{}", Day(seconds)) }
}
fn whose<'a>(name: &'a str) -> &'a str {
    if name.is_empty() { "(no name)" } else { name }
}
fn show(c: &mut Console, certificate: &tls_certificate) {
    let (owner, issuer) = (name(&certificate.name), name(&certificate.issuer));
    say!(c, "  Issued to:   {}\n", whose(&owner));
    say!(c, "  Signed by:   {}\n", if owner == issuer { "itself" } else { whose(&issuer) });
    say!(c, "  Valid:       {} to {}\n", until(certificate.from), until(certificate.until));
    let half = |bytes: &[u8]| bytes.iter().map(|byte| format!("{byte:02X}")).collect::<Vec<_>>().join(":");
    let (first, second) = certificate.print.split_at(16);
    say!(c, "  Fingerprint: {}\n               {}\n", half(first), half(second));
}
fn look(tls: &Service, text: &[u8]) -> Result<tls_certificate> {
    tls.read(Call::new(TLS_LOOK).send(text))
}

// ---- Соединение ----

/// «сервер» или «сервер:порт».
fn server_port(text: &str) -> Option<(&str, u32)> {
    let (name, port) = text.split_once(':').map_or((text, Some(443)), |(name, port)| (name, port.parse().ok()));
    port.filter(|port| (1..0x10000).contains(port) && !name.is_empty()).map(|port| (name, port))
}
/// Разговор с сервером. `why` — почему он не вышел; ноль — вышел. Закроется сам.
struct Talk<'a> {
    tls: &'a Service,
    number: u32,
    why: u32,
}
impl Drop for Talk<'_> {
    fn drop(&mut self) {
        let _ = self.tls.call(Call::new(NET_CLOSE).args([self.number, 0, 0, 0]));
    }
}
impl<'a> Talk<'a> {
    /// Соединиться. Сервер или ОС отказались — об этом сказано, а разговор открыт: у него можно спросить сертификат.
    fn start(c: &mut Console, tls: &'a Service, name: &str, port: u32) -> Result<Talk<'a>> {
        let mut talk = Talk { tls, number: tls.call(Call::new(NET_OPEN).args([NET_TCP, 0, 0, 0]))?.ret[0], why: 0 };
        let (status, answer) = tls.attempt(Call::new(NET_CONNECT_TO).args([talk.number, 45_000, port, 0]).send(name.as_bytes()));
        if status == Err(Error::IO) {
            let [why, alert, ..] = answer.ret;
            talk.why = why;
            say!(c, "Failed: {}.\n", why_text(why));
            if why == TLS_E_REFUSED {
                say!(c, "TLS alert number: {alert}.\n");
            }
        } else {
            status?;
        }
        Ok(talk)
    }
    /// Сертификат, который показал сервер: сам он и что в нём.
    fn presented(&self) -> Result<(Vec<u8>, tls_certificate)> {
        let mut text = vec![0; LARGEST];
        let size = self.tls.call(Call::new(TLS_PRESENTED).args([self.number, 0, 0, 0]).receive(&mut text))?.ret[0];
        text.truncate(size as usize);
        let certificate = look(self.tls, &text)?;
        Ok((text, certificate))
    }
    /// Дело только в сертификате: ему можно поверить самому.
    fn distrusted(&self) -> bool {
        (TLS_E_NOT_TRUSTED..=TLS_E_BAD_CERTIFICATE).contains(&self.why)
    }
}

pub fn tls(c: &mut Console, rest: &str) -> Result {
    let Some((server, port)) = server_port(rest) else { return Ok(say!(c, "Usage: tls SERVER or tls SERVER:PORT\n")) };
    if !crate::network::online(c)? {
        return Ok(());
    }
    let tls = Service::open("tls")?;
    let talk = Talk::start(c, &tls, server, port)?;
    if talk.why == 0
        && let Ok(info) = tls.read::<tls_info>(Call::new(TLS_INFO).args([talk.number, 0, 0, 0]))
    {
        let resumed = if info.resumed == 0 { "" } else { ", resumed" };
        say!(c, "Secure: TLS 1.{}, {}, took {} ms{resumed}.\n", (info.version & 255) - 1, name(&info.suite_name), info.took_ms);
    }
    if let Ok((_, certificate)) = talk.presented() {
        show(c, &certificate);
    }
    if talk.distrusted() {
        say!(c, "If this server is yours, trust it: trust add {server}\n");
    }
    Ok(())
}

// ---- Добавить ----

/// `host` — для какого сервера; пусто — для всех, кого этот сертификат подписал.
fn trust_it(c: &mut Console, tls: &Service, host: &str, text: &[u8]) -> Result {
    tls.call(Call::new(TLS_TRUST).send(&[host.as_bytes(), text].join(&0)))?;
    if host.is_empty() {
        return Ok(say!(c, "Done. The OS trusts everyone it signed.\n"));
    }
    Ok(say!(c, "Done. The OS trusts this certificate for {host}.\n"))
}
fn add_from_server(c: &mut Console, tls: &Service, text: &str) -> Result {
    let (server, port) = server_port(text).ok_or(Error::BAD_VALUE)?;
    let talk = Talk::start(c, tls, server, port)?;
    if talk.why == 0 {
        return Ok(say!(c, "The certificate is fine: the OS already trusts this server.\n"));
    }
    if talk.distrusted()
        && let Ok((text, certificate)) = talk.presented()
    {
        say!(c, "The server shows:\n");
        show(c, &certificate);
        say!(c, "Compare the fingerprint with the one shown by the device itself: the certificate could have been replaced on the way.\n");
        if c.agree("Trust this certificate for this server? (yes/no): ") {
            return trust_it(c, tls, server, &text);
        }
        say!(c, "Nothing changed.\n");
    }
    Ok(())
}
fn read_file(path: &str) -> Result<Vec<u8>> {
    let files = Files::open()?;
    let file = files.file(path, FILES_FOR_READ)?;
    if file.size() > LARGEST as u64 {
        return Err(Error::TOO_BIG);
    }
    let mut text = vec![0; file.size() as usize];
    let size = file.read_at(0, &mut text)?;
    text.truncate(size);
    Ok(text)
}
/// Сертификат, вставленный текстом. `None` — передумали.
fn paste(c: &mut Console) -> Result<Option<Vec<u8>>> {
    say!(c, "Paste the certificate, from the BEGIN line to the END line. Esc to cancel.\n");
    let mut text = Vec::new();
    while let Some(line) = c.paste() {
        text.extend_from_slice(line.as_bytes());
        text.push(b'\n');
        if text.len() > LARGEST {
            return Err(Error::TOO_BIG);
        }
        if line.contains("-----END ") {
            return Ok(Some(text));
        }
    }
    Ok(None)
}
fn add_from_text(c: &mut Console, tls: &Service, path: &str) -> Result {
    let text = if path.is_empty() { paste(c)? } else { Some(read_file(path)?) };
    let nothing = |c: &mut Console| Ok(say!(c, "Nothing changed.\n"));
    let Some(text) = text else { return nothing(c) };
    let certificate = match look(tls, &text) {
        Err(Error::BAD_VALUE) => return Ok(say!(c, "This is not a certificate, or there are several of them.\n")),
        certificate => certificate?,
    };
    show(c, &certificate);
    let center = certificate.flags & TLS_CENTER != 0;
    if center {
        say!(c, "This is an authority. Name a server to trust it only there, or leave empty to trust everyone it signed.\n");
    } else {
        say!(c, "It cannot sign others, so it can be trusted for one server only.\n");
    }
    let Some(server) = c.ask("Server name or address: ").filter(|server| center || !server.is_empty()) else { return nothing(c) };
    if c.agree("Trust it? (yes/no): ") { trust_it(c, tls, &server, &text) } else { nothing(c) }
}

// ---- Список ----

fn list(c: &mut Console, tls: &Service, all: bool) -> Result {
    let (mut centers, mut off) = (0, 0);
    for (i, one) in tls.all::<tls_certificate>(TLS_LIST)?.iter().enumerate() {
        let (own, turned_off) = (one.flags & TLS_OWN != 0, one.flags & TLS_OFF != 0);
        centers += u32::from(!own);
        off += u32::from(turned_off);
        if !(all || own || turned_off) {
            continue;
        }
        say!(c, "{:3}  {:<48}  until {}", i + 1, whose(&name(&one.name)), until(one.until));
        if turned_off {
            say!(c, "  turned off");
        }
        let host = name(&one.host);
        match (own, &*host) {
            (true, "") => say!(c, "  your authority"),
            (true, host) => say!(c, "  only for {host}"),
            _ => {}
        }
        say!(c, "\n");
    }
    Ok(say!(c, "Built-in authorities: {centers}, turned off: {off}.{}\n", if all { "" } else { " All of them: trust all" }))
}
/// Сертификат по номеру из списка. `None` — нет такого, и об этом сказано.
fn by_number(c: &mut Console, tls: &Service, number: &str) -> Result<Option<tls_certificate>> {
    let index = number.parse::<u32>().ok().and_then(|number| number.checked_sub(1));
    let found = index.map_or(Err(Error::NOT_FOUND), |index| tls.read(Call::new(TLS_LIST).args([index, 0, 0, 0])));
    if found.is_err_and(|why| why == Error::NOT_FOUND) {
        say!(c, "Give a number from the list: trust or trust all\n");
        return Ok(None);
    }
    found.map(Some)
}
fn forget(c: &mut Console, tls: &Service, number: &str) -> Result {
    let Some(one) = by_number(c, tls, number)? else { return Ok(()) };
    tls.call(Call::new(TLS_DISTRUST).send(&[until_zero(&one.host), &one.print[..]].join(&0)))?;
    let whose = name(&one.name);
    if one.flags & TLS_OWN != 0 {
        return Ok(say!(c, "Forgotten: {whose}\n"));
    }
    Ok(say!(c, "Turned off: {whose}\nBring it back: trust return {number}\n"))
}
fn restore(c: &mut Console, tls: &Service, number: &str) -> Result {
    let mut print = Vec::new(); // пусто — вернуть все
    if number != "all" {
        let Some(one) = by_number(c, tls, number)? else { return Ok(()) };
        print.extend(one.print);
    }
    match tls.call(Call::new(TLS_RESTORE).send(&print)) {
        Err(Error::NOT_FOUND) => say!(c, "It is not a built-in one: it cannot be turned off, only forgotten.\n"),
        done => {
            done?;
            say!(c, "Done.\n");
        }
    }
    Ok(())
}

pub fn trust(c: &mut Console, rest: &str) -> Result {
    let (order, what) = word(rest);
    let tls = Service::open("tls")?;
    match order {
        "" | "all" => list(c, &tls, order == "all"),
        "add" if what.is_empty() || what.starts_with('/') => add_from_text(c, &tls, what),
        "add" => add_from_server(c, &tls, what),
        "show" => {
            if let Some(one) = by_number(c, &tls, what)? {
                show(c, &one);
            }
            Ok(())
        }
        "remove" => forget(c, &tls, what),
        "return" => restore(c, &tls, what),
        _ => {
            say!(c, "Usage: trust, trust all, trust add SERVER, trust add FILE, trust add, ");
            Ok(say!(c, "trust show NUMBER, trust remove NUMBER, trust return NUMBER\n"))
        }
    }
}
