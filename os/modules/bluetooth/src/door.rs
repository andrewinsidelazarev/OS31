//! Вызовы службы: `abi/bluetooth.h`.
use crate::{
    av,
    fault::Fault,
    host::Os,
    known::Device,
    link::Peer,
    pair,
    run::stir,
    seek::{self, Seen},
};
use os::{
    Error, Request, Result,
    abi::*,
    alloc::{rc::Rc, vec::Vec},
};

/// Что нужно для вызова: право, а если его нет — ничего.
fn right(code: u32) -> Option<&'static str> {
    match code {
        BLUETOOTH_STATE => None,
        BLUETOOTH_LISTEN => Some("bluetooth.listen"),
        BLUETOOTH_OPEN | BLUETOOTH_VALUES | BLUETOOTH_READ | BLUETOOTH_WRITE | BLUETOOTH_FOLLOW => Some("bluetooth.data"),
        BLUETOOTH_TAKE | BLUETOOTH_CLOSE => None, // номер есть только у того, кому его дали
        _ => Some("bluetooth"),
    }
}

pub fn answer(os: Os, mut request: Request, data: &[u8]) -> Result {
    let ([first, second, ..], code) = (request.arg(), request.code());
    if right(code).is_some_and(|right| !request.has_right(right)) {
        return request.refuse(Error::DENIED);
    }
    if request.in_size() != data.len() {
        return request.refuse(Error::TOO_BIG);
    }
    let done = match code {
        BLUETOOTH_STATE => {
            let state = state(os, request.has_right("bluetooth"));
            let size = state.len().min(request.out_size());
            return request.reply(0, os.summary(), &state[..size]);
        }
        BLUETOOTH_DEVICES => {
            let list = devices(os);
            let bytes: Vec<u8> = list.iter().skip(first as usize).take(request.out_size() / size_of::<bluetooth_device>()).flatten().copied().collect();
            return request.reply(0, [list.len() as u32, 0, 0, 0], &bytes);
        }
        BLUETOOTH_LISTEN => return os.guests.listen(request, data),
        BLUETOOTH_TAKE => return os.guests.take(request),
        BLUETOOTH_CLOSE => return os.guests.close(os, request),
        BLUETOOTH_VALUES => return os.guests.values(request),
        BLUETOOTH_OPEN => return if ready(os) { os.guests.open(os, request, data) } else { request.refuse(Error::STOPPED) },
        BLUETOOTH_READ | BLUETOOTH_WRITE | BLUETOOTH_FOLLOW => return os.guests.touch(os, request, data),
        BLUETOOTH_SWITCH => os.known.set_on(first != 0).map(|()| os.switch(first != 0)),
        BLUETOOTH_WATCH => {
            let (client, process, port) = (request.client(), request.process(), request.take_sender());
            port.ok_or(Error::BAD_VALUE).and_then(|port| os.watch(client, process, port))
        }
        BLUETOOTH_SEARCH if first > 60 => Err(Error::BAD_VALUE),
        BLUETOOTH_SEARCH if !ready(os) => Err(Error::STOPPED),
        BLUETOOTH_SEARCH if os.now_pairing.borrow().is_some() => Err(Error::BUSY),
        BLUETOOTH_SEARCH => {
            seek::search(os, first);
            Ok(())
        }
        BLUETOOTH_PAIR => Peer::parse(data).ok_or(Error::BAD_VALUE).and_then(|peer| pair::start(os, peer)),
        BLUETOOTH_ANSWER if os.now_pairing.borrow().is_none() => Err(Error::NOT_FOUND),
        BLUETOOTH_ANSWER if first == 0 => {
            os.refused.set(true);
            stir();
            Ok(())
        }
        BLUETOOTH_ANSWER if second > 999_999 => Err(Error::BAD_VALUE),
        BLUETOOTH_ANSWER => {
            os.answer.set(Some(second));
            stir();
            Ok(())
        }
        BLUETOOTH_CONNECT | BLUETOOTH_VISIBLE if !ready(os) => Err(Error::STOPPED),
        BLUETOOTH_CONNECT => Peer::parse(data).ok_or(Error::BAD_VALUE).and_then(|peer| os.connect(peer, first != 0)),
        BLUETOOTH_VISIBLE if first > 300 => Err(Error::BAD_VALUE),
        BLUETOOTH_VISIBLE => {
            os.show_up(first);
            Ok(())
        }
        BLUETOOTH_FORGET => Peer::parse(data).ok_or(Error::BAD_VALUE).and_then(|peer| os.forget(peer)),
        _ => Err(Error::NO_OPERATION),
    };
    match done {
        Ok(()) => request.reply(0, [0; 4], &[]),
        Err(why) => request.refuse(why),
    }
}

fn ready(os: Os) -> bool {
    os.phase.get() == BLUETOOTH_READY
}

/// `struct bluetooth_state`. Число для сверки видит только тот, кому доверено сопряжение.
fn state(os: Os, trusted: bool) -> Vec<u8> {
    let pairing = os.now_pairing.borrow();
    let pairing = pairing.as_ref().filter(|_| trusted);
    let (question, code) = if pairing.is_some() { os.question.get() } else { (0, 0) };
    let peer = pairing.map(|pairing| pairing.peer).unwrap_or_default();
    let mut out = Vec::from(os.address.get());
    out.extend_from_slice(&[question as u8, pairing.map_or(0, |pairing| pairing.kind)]);
    out.extend_from_slice(&code.to_le_bytes());
    out.extend_from_slice(&peer.address);
    out.extend_from_slice(&[peer.kind, 0]);
    out
}

fn devices(os: Os) -> Vec<[u8; size_of::<bluetooth_device>()]> {
    let row = |peer: Peer, kind: u8, flags: u32, signal: i8, battery: u8, why: u8, name: &str| {
        let mut row = [0; size_of::<bluetooth_device>()];
        row[..6].copy_from_slice(&peer.address);
        row[6..12].copy_from_slice(&[peer.kind, kind, flags as u8, signal as u8, battery, why]);
        row[12..12 + name.len()].copy_from_slice(name.as_bytes());
        row
    };
    let heard = os.heard.borrow();
    let known = |device: &Rc<Device>| {
        let here = device.link.borrow().is_some();
        let flag = |on: bool, flag| if on { flag } else { 0 };
        let flags = BLUETOOTH_KNOWN
            | flag(here, BLUETOOTH_CONNECTED)
            | flag(device.secret.checked(), BLUETOOTH_CHECKED)
            | flag(device.sound & av::PLAYS != 0, BLUETOOTH_PLAYS)
            | flag(device.sound & av::SENDS != 0, BLUETOOTH_SENDS);
        let signal = heard.iter().filter(|seen| device.is(seen.peer)).max_by_key(|seen| seen.time).map_or(127, |seen| seen.signal);
        row(device.peer, device.kind, flags, signal, device.battery.get(), if here { 0 } else { device.why.get() }, &device.name)
    };
    let mut out: Vec<_> = os.known.list.borrow().iter().map(known).collect();
    let mut fresh: Vec<&Seen> = heard.iter().filter(|seen| seen.found && os.known.find(seen.peer).is_none()).collect();
    fresh.sort_by_key(|seen| (seen.signal == 127, -i32::from(seen.signal)));
    out.extend(fresh.iter().map(|seen| row(seen.peer, seen.kind, 0, seen.signal, 255, 0, &seen.name)));
    out
}

/// Для журнала: почему не вышло.
pub fn words(why: Fault) -> &'static str {
    match why.why() {
        BLUETOOTH_WHY_SILENT => "does not answer",
        BLUETOOTH_WHY_FORGOTTEN => "has forgotten the key, pair it again",
        BLUETOOTH_WHY_LOST => "the link was lost",
        BLUETOOTH_WHY_CODE => "the key does not match",
        BLUETOOTH_WHY_STRANGE => "answers against the standard",
        _ => "refused",
    }
}
