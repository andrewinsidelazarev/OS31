//! Служба input: клавиатуры, мыши, джойстики, геймпады (`abi/input.h`).
//!
//! | файл | что в нём |
//! |---|---|
//! | `hub` | устройства, слушатели, автоповтор, переключение языка |
//! | `layout` | раскладки: какой знак на какой клавише |
//!
//! Источники — модули, которые знают свои устройства: evoinput и bluetooth. Они говорят только «клавиша 4 нажата»; что это буква «ф»
//! и что её пора повторить, решается здесь, одинаково для любых клавиатур.
#![no_std]

#[path = "../../common/chord.rs"]
mod chord;
mod hub;
mod layout;

use chord::Chord;
use core::time::Duration;
use hub::{Hub, Rules};
use layout::Layouts;
use os::{
    Error, FOREVER, Message, Owner, Port, Request, Result,
    abi::*,
    alloc::{string::String, vec, vec::Vec},
    receive_any,
    settings::Settings,
};

os::program!(main);

/// Прочитать настройки. Непонятное значение — обычное.
fn rules(settings: &Settings, layouts: &mut Layouts) -> Rules {
    let own = settings.get("input.own").unwrap_or_default();
    if !layouts.own(&own) {
        os::warn!("input.own is not a keyboard layout");
    }
    let usual = Rules::default();
    let number = |key, from: u32, to: u32| settings.get(key).ok().and_then(|value| value.parse().ok()).filter(|value| (from..=to).contains(value));
    let mut languages = Vec::new();
    for mark in settings.get("input.languages").unwrap_or_default().split_whitespace() {
        match layouts.find(mark) {
            Some(language) if !languages.contains(&language) => languages.push(language),
            Some(_) => {}
            None => os::warn!("no keyboard layout for the language {mark}"),
        }
    }
    let switch = settings.get("input.switch").ok().filter(|text| !text.is_empty());
    let switch = switch.map_or(Some(usual.switch.clone()), |text| Chord::read(&text)).unwrap_or_else(|| {
        os::warn!("input.switch cannot switch the language");
        usual.switch
    });
    Rules {
        languages: if languages.is_empty() { usual.languages } else { languages },
        switch,
        delay: number("input.delay", 200, 1000).unwrap_or(usual.delay),
        step: number("input.rate", 2, 50).map_or(usual.step, |rate| 1000 / rate),
        num_lock: settings.get("input.numlock").is_ok_and(|value| value == "yes"),
    }
}

/// Источник рассказал, что нажато.
fn feed(hub: &mut Hub, request: &Request, start: &[u8]) -> Result {
    const ITEM: usize = size_of::<input_item>();
    if !request.in_size().is_multiple_of(ITEM) {
        return Err(Error::BAD_VALUE);
    }
    let mut data = Vec::from(start);
    let mut done = 0;
    while !data.is_empty() {
        for item in data.chunks_exact(ITEM) {
            let word = |at: usize| u16::from_le_bytes([item[at], item[at + 1]]);
            let device = u32::from(word(0)) | u32::from(word(2)) << 16;
            hub.feed(request.client(), &input_item { device, kind: item[4], code: item[5], x: word(6), y: word(8), wheel: word(10) });
        }
        done += data.len();
        data.resize(request.in_size().saturating_sub(done).min(start.len()), 0);
        if !data.is_empty() {
            let size = request.fetch(done, &mut data)?;
            data.truncate(size);
        }
    }
    Ok(())
}

/// Ответ: четыре числа и данные.
type Reply = ([u32; 4], Vec<u8>);

fn serve(hub: &mut Hub, request: &mut Request, data: &[u8]) -> Result<Reply> {
    let (code, [one, two, ..], client) = (request.code(), request.arg(), request.client());
    let none = |number| ([number, 0, 0, 0], Vec::new());
    let allowed = match code {
        INPUT_ATTACH | INPUT_DETACH | INPUT_FEED => request.has_right("input.source"),
        INPUT_LISTEN => request.has_right("input"),
        INPUT_LANGUAGE if one != 0 => request.has_right("input.language") || (request.has_right("input") && !request.is_stranger()),
        _ => true, // узнать может любой
    };
    if !allowed {
        return Err(Error::DENIED);
    }
    match code {
        INPUT_LISTEN | INPUT_WATCH => {
            let port = request.take_sender().ok_or(Error::BAD_VALUE)?;
            let stranger = request.is_stranger();
            hub.listen(Owner::of(request), client, port, if code == INPUT_LISTEN { one } else { 0 }, code == INPUT_WATCH, stranger).map(|()| none(0))
        }
        INPUT_LOCKS => {
            let (number, on) = hub.locks();
            Ok(([number, on, 0, 0], Vec::new()))
        }
        INPUT_DEVICES => {
            let ([number, kind, marks], name) = hub.describe(one).ok_or(Error::NOT_FOUND)?;
            Ok(([number, kind, marks, 0], name.into()))
        }
        INPUT_LANGUAGE => {
            match one {
                0 => {}
                1 if hub.layouts.get(two).is_some() => hub.set_language(hub.chosen(two), 0),
                2 => hub.next_language(0),
                _ => return Err(Error::BAD_VALUE),
            }
            let (number, mark) = hub.language();
            Ok(([number, 0, 0, 0], mark.into()))
        }
        INPUT_LAYOUTS => {
            let layout = hub.layouts.get(one).ok_or(Error::NOT_FOUND)?;
            Ok(([one, hub.place(one), 0, 0], [layout.mark.as_str(), layout.name.as_str()].join("\0").into()))
        }
        INPUT_CHECK => {
            let text = core::str::from_utf8(data).map_err(|_| Error::BAD_VALUE)?;
            layout::Layout::read(text).map(|_| none(0)).ok_or(Error::BAD_VALUE)
        }
        INPUT_ATTACH => {
            if !(INPUT_KEYBOARD..=INPUT_GAMEPAD).contains(&one) {
                return Err(Error::BAD_VALUE);
            }
            let end = data.iter().position(|&byte| byte == 0).unwrap_or(data.len());
            let name = String::from_utf8_lossy(&data[..end]);
            let lights = request.take_sender();
            hub.attach(Owner::of(request), client, one, two, name.trim_end_matches('\u{FFFD}'), lights).map(none)
        }
        INPUT_DETACH => hub.detach(client, one).map(|()| none(0)),
        INPUT_FEED => feed(hub, request, data).map(|()| none(0)),
        _ => Err(Error::NO_OPERATION),
    }
}

fn main() -> Result {
    let (settings, changes) = (Settings::open()?, Port::new()?);
    let _ = settings.watch("input.", &changes);
    let mut layouts = Layouts::new();
    let rules_now = rules(&settings, &mut layouts);
    let mut hub = Hub::new(layouts, rules_now);
    let _calls = Port::serve("input")?;
    let now = || (os::clock_us() / 1000) as u32;
    let mut buffer = vec![0; 3072]; // делится на размер input_item
    loop {
        let wait = hub.tick(now()).map_or(FOREVER, |wait| Duration::from_millis(wait.into()));
        let message = receive_any(&mut buffer, wait);
        hub.tick(now());
        match message {
            Ok((_, Message::Request(mut request, data))) => {
                let _ = match serve(&mut hub, &mut request, data) {
                    Ok((ret, out)) => request.reply(0, ret, &out),
                    Err(why) => request.refuse(why),
                };
            }
            Ok((port, message)) if port == changes.id() => {
                if let Message::Gone(_) = message {
                    let _ = settings.watch("input.", &changes); // служба настроек перезапустилась и о нас не помнит
                }
                let fresh = rules(&settings, &mut hub.layouts);
                hub.set_rules(fresh);
            }
            Ok((_, Message::Gone(client))) => hub.gone(client),
            Ok(_) | Err(_) => {}
        }
    }
}
