//! Команда `bluetooth`: найти устройство, сопрячь, соединить, забыть.
use crate::{common::*, line::Console, say};
use core::time::Duration;
use os::{
    Call, Error, Event, Message, Port, Result, Service,
    abi::*,
    alloc::{format, string::String, vec::Vec},
    bytes_of, bytes_of_mut,
};

/// Адрес человеку показывают старшим байтом вперёд.
fn address(mut bytes: [u8; 6]) -> String {
    bytes.reverse();
    bytes.map(|byte| format!("{byte:02X}")).join(":")
}
fn kind_text(kind: u8) -> &'static str {
    const KINDS: [&str; 9] = ["device", "keyboard", "mouse", "gamepad", "keyboard with a mouse", "headphones or speaker", "phone", "computer", "sensor"];
    KINDS.get(usize::from(kind)).unwrap_or(&KINDS[0])
}
fn why_text(why: u32, known: bool) -> &'static str {
    match why {
        BLUETOOTH_WHY_SILENT if known => "it does not answer. Is it on and near?",
        BLUETOOTH_WHY_SILENT => "it does not answer. Is it on, near and in pairing mode?",
        BLUETOOTH_WHY_REFUSED => "the device refused",
        BLUETOOTH_WHY_CODE => "the number did not match",
        BLUETOOTH_WHY_PERSON => "cancelled",
        BLUETOOTH_WHY_LOST => "the connection was lost",
        BLUETOOTH_WHY_STRANGE => "the device does not follow the Bluetooth standard",
        BLUETOOTH_WHY_FULL => "sixteen devices are paired already. Forget one first: bluetooth forget NUMBER",
        BLUETOOTH_WHY_FORGOTTEN => "the device has forgotten this board. Pair it again: bluetooth pair",
        _ => "Bluetooth is off",
    }
}
fn failed(c: &mut Console, why: u32, known: bool) {
    let text = why_text(why, known);
    say!(c, "Failed: {text}{}\n", if text.ends_with('?') { "" } else { "." });
}
fn is(device: &bluetooth_device, flag: u32) -> bool {
    u32::from(device.flags) & flag != 0
}
fn place(device: &bluetooth_device) -> bluetooth_address {
    bluetooth_address { address: device.address, r#type: device.r#type }
}

/// Все устройства, о которых знает служба. Сопряжённые идут первыми.
fn devices(bluetooth: &Service) -> Result<Vec<bluetooth_device>> {
    let mut list = Vec::new();
    loop {
        let mut part = [bluetooth_device::default(); 16];
        let answer = bluetooth.call(Call::new(BLUETOOTH_DEVICES).args([list.len() as u32, 0, 0, 0]).receive(bytes_of_mut(&mut part)))?;
        let got = answer.size / size_of::<bluetooth_device>();
        list.extend(&part[..got]);
        if got == 0 || list.len() >= answer.ret[0] as usize {
            return Ok(list);
        }
    }
}

/// Сопряжённые. Возвращает, сколько их.
fn show_known(c: &mut Console, bluetooth: &Service) -> Result<usize> {
    let list = devices(bluetooth)?;
    let known = list.iter().take_while(|device| is(device, BLUETOOTH_KNOWN));
    for (i, device) in known.clone().enumerate() {
        let connected = if is(device, BLUETOOTH_CONNECTED) { "connected" } else { "not connected" };
        say!(c, "{:3}  {:<28} {}, {connected}", i + 1, name(&device.name), kind_text(device.kind));
        if device.battery <= 100 {
            say!(c, ", battery {}%", device.battery);
        }
        if device.why != 0 {
            say!(c, ": {}", why_text(device.why.into(), true));
        }
        say!(c, "\n");
    }
    Ok(known.count())
}
fn show(c: &mut Console, bluetooth: &Service) -> Result {
    let mut state = [bluetooth_state::default()];
    let [now, marks, ..] = bluetooth.call(Call::new(BLUETOOTH_STATE).receive(bytes_of_mut(&mut state)))?.ret;
    match now {
        BLUETOOTH_OFF => return Ok(say!(c, "Bluetooth is off. Turn it on: bluetooth on\n")),
        BLUETOOTH_STARTING => say!(c, "Bluetooth is starting.\n"),
        BLUETOOTH_BROKEN => say!(c, "The Bluetooth adapter does not answer, trying again.\n"),
        _ => {
            let shown = if marks & BLUETOOTH_SHOWN != 0 { ", other devices can find it now" } else { "" };
            say!(c, "Bluetooth is on, address {}{shown}.\n", address(state[0].address));
        }
    }
    if show_known(c, bluetooth)? == 0 {
        say!(c, "No paired devices. Pair one: bluetooth pair\n");
    }
    Ok(())
}

/// Поискать и показать найденное. Безымянных вокруг бывают десятки: чужие телефоны и метки. Их — только по просьбе.
fn scan(c: &mut Console, bluetooth: &Service, all: bool) -> Result {
    const SECONDS: u32 = 10;
    bluetooth.call(Call::new(BLUETOOTH_SEARCH).args([SECONDS, 0, 0, 0]))?;
    say!(c, "Listening for {SECONDS} seconds…\n");
    os::sleep(Duration::from_secs(SECONDS.into()));
    let mut nameless = 0;
    c.found.clear();
    for device in devices(bluetooth)?.iter().filter(|device| !is(device, BLUETOOTH_KNOWN)) {
        let mut title = name(&device.name);
        if title.is_empty() {
            if !all && !(BLUETOOTH_KEYBOARD..=BLUETOOTH_COMBO).contains(&device.kind.into()) {
                nameless += 1;
                continue;
            }
            title = address(device.address).into();
        }
        c.found.push(place(device));
        say!(c, "{:3}  {title:<28} {}", c.found.len(), kind_text(device.kind));
        if device.signal != 127 {
            say!(c, ", {} dBm", device.signal);
        }
        say!(c, "\n");
    }
    if c.found.is_empty() {
        say!(c, "Nothing new is heard. Switch the device to pairing mode and try again.\n");
    }
    if nameless > 0 {
        say!(c, "Without a name: {nameless}. Show them too: bluetooth scan all\n");
    }
    Ok(())
}

/// Свой порт для событий службы.
fn watch(bluetooth: &Service) -> Result<Port> {
    let news = Port::new()?;
    bluetooth.call(Call::new(BLUETOOTH_WATCH).events_to(&news))?;
    Ok(news)
}
fn answer(bluetooth: &Service, yes: bool, code: u32) {
    let _ = bluetooth.call(Call::new(BLUETOOTH_ANSWER).args([yes.into(), code, 0, 0])); // уже поздно — об этом скажет событие
}

/// Идёт сопряжение: передавать человеку вопросы службы, а ей — ответы, пока всё не кончится.
/// `guest` — просится чужое устройство: сказать какое. Имя его узнают только после сопряжения.
fn converse(c: &mut Console, bluetooth: &Service, news: &Port, patience: Duration, guest: bool) -> Result {
    let who = || {
        let state: bluetooth_state = bluetooth.read(Call::new(BLUETOOTH_STATE)).unwrap_or_default();
        format!("A {} wants to pair, address {}. ", kind_text(state.kind), address(state.device))
    };
    loop {
        let Event { code, arg: [what, number, ..] } = match news.receive(&mut [], patience)? {
            Message::Event(event) => event,
            Message::Gone(_) => return Ok(say!(c, "Failed: the Bluetooth service was restarted. Try again.\n")),
            Message::Request(..) => continue,
        };
        match (code, what) {
            (BLUETOOTH_PAIRED, 0) => {
                say!(c, "Paired.\n");
                return show_known(c, bluetooth).map(drop);
            }
            (BLUETOOTH_PAIRED, why) => return Ok(failed(c, why, false)),
            (BLUETOOTH_ASKS, BLUETOOTH_SHOW) => say!(c, "Type {number:06} on the keyboard you are pairing, then press Enter on it.\n"),
            (BLUETOOTH_ASKS, BLUETOOTH_CONFIRM) => {
                let (who, it) = if guest { (who(), "it") } else { (String::new(), "the device") };
                let yes = c.agree(&format!("{who}Does {it} show {number:06}? (yes/no): "));
                answer(bluetooth, yes, 0);
            }
            (BLUETOOTH_ASKS, BLUETOOTH_ALLOW) => {
                let yes = c.agree(&format!("{}Allow? (yes/no): ", who()));
                answer(bluetooth, yes, 0);
            }
            (BLUETOOTH_ASKS, BLUETOOTH_ENTER) => {
                let typed = c.ask("The number shown by the device: ").and_then(|typed| typed.parse().ok()).filter(|&number| number <= 999_999);
                answer(bluetooth, typed.is_some(), typed.unwrap_or(0));
            }
            (BLUETOOTH_ASKS, _) => {}
            // Конец сопряжения назвали бы раньше. Нас больше не видно, и никто не сопрягается — значит, вышло время.
            _ => {
                let busy = |marks| marks & (BLUETOOTH_PAIRING | BLUETOOTH_SHOWN) != 0;
                if !busy(number) && bluetooth.call(Call::new(BLUETOOTH_STATE)).is_ok_and(|state| !busy(state.ret[1])) {
                    return Ok(say!(c, "Nobody came.\n"));
                }
            }
        }
    }
}
/// Столько человек может возиться с устройством.
const PATIENCE: Duration = Duration::from_secs(240);

fn pair(c: &mut Console, bluetooth: &Service, which: &str) -> Result {
    let mut which = String::from(which);
    if which.is_empty() {
        say!(c, "Switch the device to pairing mode: usually, hold its Bluetooth button until the light blinks.\n");
        scan(c, bluetooth, false)?;
        if c.found.is_empty() {
            return Ok(());
        }
        which = c.ask("Device number: ").unwrap_or_default();
        if which.is_empty() {
            return Ok(());
        }
    }
    let Some(&device) = which.parse::<usize>().ok().and_then(|number| c.found.get(number.checked_sub(1)?)) else {
        return Ok(say!(c, "No such number in the last list. Look for devices: bluetooth scan\n"));
    };
    let news = watch(bluetooth)?;
    bluetooth.call(Call::new(BLUETOOTH_PAIR).send(bytes_of(&[device])))?;
    say!(c, "Pairing…\n");
    converse(c, bluetooth, &news, PATIENCE, false)
}

/// Другие ищут нас: телефон, компьютер.
fn show_up(c: &mut Console, bluetooth: &Service, text: &str) -> Result {
    let seconds = if text.is_empty() { Some(60) } else { text.parse().ok() };
    let Some(seconds) = seconds.filter(|seconds| (1..=300).contains(seconds)) else {
        return Ok(say!(c, "Usage: bluetooth visible, bluetooth visible SECONDS, from 1 to 300\n"));
    };
    let news = watch(bluetooth)?;
    bluetooth.call(Call::new(BLUETOOTH_VISIBLE).args([seconds, 0, 0, 0]))?;
    say!(c, "For {seconds} seconds other devices can find this board. Look for {OS_TITLE} on the phone.\n");
    converse(c, bluetooth, &news, Duration::from_secs(seconds.into()) + PATIENCE, true)
}

/// Сопряжённое устройство по номеру или имени. `None` — нет такого, и об этом сказано.
fn find(c: &mut Console, bluetooth: &Service, which: &str) -> Result<Option<bluetooth_device>> {
    let list = devices(bluetooth)?;
    let number = which.parse::<usize>().ok();
    let mut known = list.iter().take_while(|device| is(device, BLUETOOTH_KNOWN)).enumerate();
    let found = known.find(|(i, device)| !which.is_empty() && number.map_or_else(|| name(&device.name) == which, |number| number == i + 1));
    if found.is_none() {
        say!(c, "No such paired device. List: bluetooth\n");
    }
    Ok(found.map(|(_, device)| *device))
}

fn forget(c: &mut Console, bluetooth: &Service, which: &str) -> Result {
    let Some(device) = find(c, bluetooth, which)? else { return Ok(()) };
    bluetooth.call(Call::new(BLUETOOTH_FORGET).send(bytes_of(&[place(&device)])))?;
    Ok(say!(c, "\"{}\" is forgotten.\n", name(&device.name)))
}

fn connect(c: &mut Console, bluetooth: &Service, which: &str, on: bool) -> Result {
    let Some(wanted) = find(c, bluetooth, which)? else { return Ok(()) };
    let news = watch(bluetooth)?;
    match bluetooth.call(Call::new(BLUETOOTH_CONNECT).args([on.into(), 0, 0, 0]).send(bytes_of(&[place(&wanted)]))) {
        Err(Error::BAD_VALUE) => {
            let text = "Only headphones, speakers, phones and computers are connected by hand. Everything else connects by itself.";
            return Ok(say!(c, "{text}\n"));
        }
        done => done?,
    };
    if !on {
        return Ok(say!(c, "Disconnected.\n"));
    }
    say!(c, "Connecting…\n");
    loop {
        let list = devices(bluetooth)?;
        let Some(device) = list.iter().find(|device| device.address == wanted.address && device.r#type == wanted.r#type) else {
            return Ok(()); // забыли, пока соединялись
        };
        if is(device, BLUETOOTH_CONNECTED) {
            return Ok(say!(c, "Connected.\n"));
        }
        if device.why != 0 {
            return Ok(failed(c, device.why.into(), true));
        }
        if let Message::Gone(_) = news.receive(&mut [], Duration::from_mins(1))? {
            return Err(Error::RESTARTED);
        }
    }
}

pub fn bluetooth(c: &mut Console, rest: &str) -> Result {
    let (order, name) = word(rest);
    let bluetooth = Service::open("bluetooth")?;
    match (order, name) {
        ("", _) => show(c, &bluetooth),
        ("scan", "" | "all") => scan(c, &bluetooth, name == "all"),
        ("pair", _) => pair(c, &bluetooth, name),
        ("forget", _) => forget(c, &bluetooth, name),
        ("connect" | "disconnect", _) => connect(c, &bluetooth, name, order == "connect"),
        ("visible", _) => show_up(c, &bluetooth, name),
        ("on" | "off", _) => {
            bluetooth.call(Call::new(BLUETOOTH_SWITCH).args([u32::from(order == "on"), 0, 0, 0]))?;
            Ok(say!(c, "Done.\n"))
        }
        _ => {
            say!(c, "Usage: bluetooth, bluetooth scan, bluetooth pair, bluetooth connect NUMBER, bluetooth disconnect NUMBER, ");
            Ok(say!(c, "bluetooth visible, bluetooth forget NUMBER, bluetooth on, bluetooth off\n"))
        }
    }
}
