//! Язык и клавиатура, мышь, Bluetooth.
use crate::{
    chord::Chord,
    facts::word,
    page::{Act, Chip, Control, Dialog, Files, Page},
    work::Job,
};
use os::{
    abi::*,
    alloc::{
        format,
        string::{String, ToString},
        vec,
        vec::Vec,
    },
    icons::{self, Icon},
    words::Words,
};

/// Языки ввода по порядку, как в настройке: метки через пробел.
pub fn chosen(p: &Page) -> Vec<String> {
    let mut chosen: Vec<_> = p.facts.layouts.iter().filter(|layout| layout.place > 0).collect();
    chosen.sort_by_key(|layout| layout.place);
    chosen.into_iter().map(|layout| layout.mark.clone()).collect()
}
fn languages(marks: &[String]) -> Act {
    Act::Set("input.languages", Some(marks.join(" ")))
}

/// Доли секунды: «0,5 с».
fn seconds(words: &Words, ms: i32) -> String {
    let parts = format!("{:02}", ms % 1000 / 10);
    let parts = parts.trim_end_matches('0');
    format!("{}{}{parts} {}", ms / 1000, if parts.is_empty() { "" } else { words.say("point") }, words.say("seconds"))
}

pub fn language(p: &mut Page) {
    let mark = p.words.mark();
    let chips = p.words.all.iter().map(|one| Chip::new(one.name, Act::Set("shell.language", Some(one.mark.into()))).on(one.mark == mark)).collect();
    p.segments("lang.system", chips);

    p.head_with("lang.input", vec![Chip::add(p.say("lang.add"), Act::Dialog(Dialog::Languages))]);
    let marks = chosen(p);
    for (place, mark) in marks.iter().enumerate() {
        let Some(layout) = p.facts.layouts.iter().find(|layout| layout.mark == *mark) else { continue };
        let mut chips = Vec::new();
        if marks.len() > 1 {
            if place > 0 {
                let mut other = marks.clone();
                other.swap(place, place - 1);
                chips.push(Chip::icon(&icons::UP, "hint.higher", languages(&other)));
            }
            if place + 1 < marks.len() {
                let mut other = marks.clone();
                other.swap(place, place + 1);
                chips.push(Chip::icon(&icons::DOWN, "hint.lower", languages(&other)));
            }
            let rest: Vec<_> = marks.iter().filter(|one| *one != mark).cloned().collect();
            chips.push(Chip::danger(p.say("remove"), languages(&rest)));
        }
        let about = if place == 0 && marks.len() > 1 { p.say("lang.first") } else { "" };
        let code = layout.mark.to_uppercase();
        p.item(&icons::GLOBE, &layout.name, about.into(), chips).code = Some(code);
    }
    if marks.len() > 1 {
        let ready = [("Shift + Ctrl", "ctrl-shift"), ("Shift + Alt", "alt-shift"), ("keys.gui", "gui-space")];
        let now = p.now("input.switch", "ctrl-shift");
        let own = Chord::read(&now).filter(|_| ready.iter().all(|(_, value)| *value != now));
        let name = own.as_ref().map_or_else(|| p.say("keys.own").into(), |own| own.name(|key| p.say(key)));
        let row = p.choice("lang.keys", "input.switch", "ctrl-shift", &ready);
        if let Control::Choice(chips) = &mut row.control {
            chips.push(Chip::new(&name, Act::Dialog(Dialog::Keys)).on(own.is_some()));
        }
        p.choice("lang.each", "screen.language", "one", &[("each.one", "one"), ("each.window", "window")]);
    }
    let own = p.facts.has("input.own");
    let mut chips = vec![Chip::new(p.say("choose"), Act::Dialog(Dialog::Files(Files::Layout, "/".into())))];
    if own {
        chips.push(Chip::new(p.say("remove"), Act::Set("input.own", None)));
    }
    p.chips("lang.own", chips);

    p.head("keyboard");
    let words = p.words;
    p.number("keyboard.delay", "input.delay", 500, (200, 1000, 50), |value| seconds(words, value));
    p.number("keyboard.rate", "input.rate", 25, (2, 50, 1), |value| value.to_string());
    p.yes("keyboard.num", "input.numlock", true);
    p.field("keyboard.try", "try", p.say("keyboard.type"));
    devices(p, "keyboard.list", INPUT_KEYBOARD, &icons::KEYBOARD);
}
/// Что подключено прямо сейчас.
fn devices(p: &mut Page, id: &'static str, kind: u32, icon: Icon) {
    p.head(id);
    let facts = p.facts;
    let mut any = false;
    for device in facts.devices.iter().filter(|device| device.kind == kind) {
        p.item(icon, &device.name, String::new(), Vec::new());
        any = true;
    }
    if !any {
        p.rows.last_mut().unwrap().about = p.say("devices.none").into();
    }
}

pub fn mouse(p: &mut Page) {
    let words = p.words;
    p.number("mouse.speed", "screen.mouse", 5, (1, 9, 1), |value| value.to_string());
    p.yes("mouse.accel", "screen.mouse.accel", true);
    p.choice("mouse.main", "screen.buttons", "right", &[("hand.right", "right"), ("hand.left", "left")]);
    p.number("mouse.double", "screen.doubleclick", 500, (150, 1000, 50), |value| seconds(words, value));
    let done = p.facts.busy.contains(&"twice");
    p.chips("mouse.try", vec![Chip::new(p.say(if done { "mouse.good" } else { "mouse.here" }), Act::Twice).on(done)]);

    p.head("mouse.wheel");
    p.choice("wheel.way", "screen.wheel", "usual", &[("way.usual", "usual"), ("way.reverse", "reverse")]);
    p.choice("wheel.lines", "screen.wheel.lines", "3", &[("1", "1"), ("3", "3"), ("5", "5"), ("10", "10")]);

    p.head("mouse.look");
    p.choice("pointer.color", "screen.pointer", "white", &[("color.white", "white"), ("color.black", "black"), ("color.color", "color")]);
    p.choice("pointer.size", "screen.pointer.size", "1", &[("size.usual", "1"), ("size.large", "2"), ("size.huge", "3")]);
    devices(p, "mouse.list", INPUT_MOUSE, &icons::MOUSE);
}

fn air_icon(kind: u32) -> Icon {
    match kind {
        BLUETOOTH_SOUND => &icons::HEADPHONES,
        BLUETOOTH_KEYBOARD | BLUETOOTH_COMBO => &icons::KEYBOARD,
        BLUETOOTH_MOUSE => &icons::MOUSE,
        BLUETOOTH_PHONE => &icons::PHONE,
        BLUETOOTH_COMPUTER => &icons::COMPUTER,
        BLUETOOTH_GAMEPAD => &icons::GAME,
        BLUETOOTH_SENSOR => &icons::THERMOMETER,
        _ => &icons::BLUETOOTH,
    }
}
const KINDS: [&str; 9] = ["air.unknown", "air.keyboard", "air.mouse", "air.gamepad", "air.combo", "air.sound", "air.phone", "air.computer", "air.sensor"];
/// Адрес, как его пишут людям: младший байт — последний.
fn address(bytes: &[u8; 6]) -> String {
    bytes.iter().rev().map(|byte| format!("{byte:02X}")).collect::<Vec<_>>().join(":")
}

pub fn bluetooth(p: &mut Page) {
    let words = p.words;
    let Some(air) = &p.facts.air else {
        p.note("air.absent", p.say("air.absent?").into()).trouble = true;
        return;
    };
    let on = air.state != BLUETOOTH_OFF;
    let row = p.switch("air.on", on, Act::Do(Job::AirSwitch(!on)));
    if air.state == BLUETOOTH_BROKEN {
        (row.about, row.trouble) = (words.say("air.broken").into(), true);
    }
    p.field("air.name", "bluetooth.name", os::abi::OS_TITLE);
    if !on {
        return;
    }
    let has = |device: &bluetooth_device, flag: u32| u32::from(device.flags) & flag != 0;
    let about = |device: &bluetooth_device| {
        let mut text = String::from(words.say(KINDS.get(usize::from(device.kind)).unwrap_or(&KINDS[0])));
        let mut also = |more: &str| {
            text.push_str(" · ");
            text.push_str(more);
        };
        if has(device, BLUETOOTH_KNOWN) {
            also(words.say(if has(device, BLUETOOTH_CONNECTED) { "air.here" } else { "air.away" }));
        }
        if device.battery <= 100 {
            also(&format!("{} {} %", words.say("air.battery"), device.battery));
        }
        if has(device, BLUETOOTH_KNOWN) && !has(device, BLUETOOTH_CONNECTED) && device.why != 0 {
            also(words.say(why(device.why.into())));
        }
        text
    };
    let named = |device: &bluetooth_device| Some(word(&device.name)).filter(|name| !name.is_empty()).unwrap_or_else(|| address(&device.address));

    p.head("air.known");
    let mut any = false;
    for device in air.devices.iter().filter(|device| has(device, BLUETOOTH_KNOWN)) {
        let (at, kind) = (device.address, device.r#type);
        let mut chips = Vec::new();
        // Мыши и клавиатуры соединяются сами; звать нужно наушники, колонки и телефон.
        if matches!(u32::from(device.kind), BLUETOOTH_SOUND | BLUETOOTH_PHONE | BLUETOOTH_COMPUTER) {
            let here = has(device, BLUETOOTH_CONNECTED);
            chips.push(Chip::new(words.say(if here { "air.part" } else { "air.join" }), Act::Do(Job::AirConnect(at, kind, !here))));
        }
        chips.push(Chip::danger(words.say("forget"), Act::Dialog(Dialog::Ask("ask.air", named(device), Job::AirForget(at, kind)))));
        p.item(air_icon(device.kind.into()), &named(device), about(device), chips).good = has(device, BLUETOOTH_CONNECTED);
        any = true;
    }
    if !any {
        p.rows.last_mut().unwrap().about = words.say("air.nobody").into();
    }

    p.head("air.new");
    let searching = air.marks & BLUETOOTH_SEARCHING != 0;
    p.chips(
        "air.search",
        vec![if searching {
            Chip::new(words.say("air.stop"), Act::Do(Job::AirSearch(false))).on(true)
        } else {
            Chip::new(words.say("air.find"), Act::Do(Job::AirSearch(true)))
        }],
    );
    for device in air.devices.iter().filter(|device| !has(device, BLUETOOTH_KNOWN) && device.name[0] != 0) {
        let chip = Chip::new(words.say("air.pair"), Act::Do(Job::AirPair(device.address, device.r#type)));
        p.item(air_icon(device.kind.into()), &named(device), about(device), vec![chip]);
    }
    let shown = air.marks & BLUETOOTH_SHOWN != 0;
    p.switch("air.visible", shown, Act::Do(Job::AirVisible(!shown)));
}
pub fn why(why: u32) -> &'static str {
    match why {
        BLUETOOTH_WHY_SILENT => "air.why.silent",
        BLUETOOTH_WHY_REFUSED => "air.why.refused",
        BLUETOOTH_WHY_CODE => "air.why.code",
        BLUETOOTH_WHY_PERSON => "air.why.person",
        BLUETOOTH_WHY_LOST => "air.why.lost",
        BLUETOOTH_WHY_FULL => "air.why.full",
        BLUETOOTH_WHY_FORGOTTEN => "air.why.forgotten",
        BLUETOOTH_WHY_OFF => "air.why.off",
        _ => "air.why.strange",
    }
}
