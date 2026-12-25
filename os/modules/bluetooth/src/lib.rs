//! Служба bluetooth: устройства Bluetooth (`abi/bluetooth.h`).
//!
//! От Espressif здесь только контроллер — радио со своим процессором, внутри микросхемы. Сообщения к нему носит драйвер `hci`, а всё, что
//! выше, — эта служба, по порядку от эфира к клавишам:
//!
//! | файл | что в нём |
//! |---|---|
//! | `hci` | приказы контроллеру, очередь пакетов |
//! | `link` | связь с устройством и каналы внутри неё |
//! | `seek` | поиск и соединение |
//! | `air` | когда уступить радио Wi-Fi |
//! | `pair`, `smp`, `curve` | сопряжение: общий ключ |
//! | `gatt`, `hogp` | LE: таблица величин, в ней клавиатуры и мыши |
//! | `sdp` | Classic: описание услуг, чужих и наших |
//! | `hidp` | Classic: клавиатуры и мыши |
//! | `av`, `sbc`, `remote` | Classic: звук, его сжатие и пульт к нему |
//! | `speaker` | служба audio: наушники — выход, телефон — поток |
//! | `common/hid.rs`, `sink` | разбор отчётов и служба input |
//! | `known` | знакомые устройства |
//! | `guests`, `door` | программы и их вызовы |
//! | `host` | общее состояние и раздача событий |
//!
//! Поток один. Как в нём уживается много разговоров сразу — в `run`.
//!
//! Устройству из эфира верить нельзя: всё, что оно прислало, читается через `Bytes`, у каждой очереди есть предел, а нажатия принимаются
//! только по шифрованной связи с тем, кого человек сопряг.
#![no_std]

#[path = "../../common/aes.rs"]
mod aes;
mod air;
mod av;
mod curve;
mod door;
mod fault;
mod gatt;
mod guests;
mod hci;
#[path = "../../common/hid.rs"]
mod hid;
mod hidp;
mod hogp;
mod host;
mod known;
mod link;
mod pair;
mod remote;
mod run;
mod sbc;
mod sdp;
mod seek;
mod sink;
mod smp;
mod speaker;

use host::{Host, Os};
use os::{Message, Port, Result, abi::*, alloc::boxed::Box, settings::Settings};

os::program!(main);

fn main() -> Result {
    let known = known::Known::load(Settings::open()?)?;
    let news = Port::new()?;
    let mut watching = known.watch(&news);
    let me: Os = Box::leak(Box::new(Host::new(known)?));
    me.tasks.add(me.keep());
    me.tasks.add(me.call());
    let door = Port::serve("bluetooth")?;
    let mut buffer = [0; BLUETOOTH_VALUE_LIMIT as usize];
    loop {
        let sleep = me.tasks.turn();
        me.hci.flush();
        let came = os::receive_any(&mut buffer, sleep);
        run::woke();
        let (port, message) = match came {
            Ok(came) => came,
            Err(os::Error::TIMEOUT) => continue,
            Err(why) => return Err(why),
        };
        match message {
            Message::Request(request, data) => match door::answer(me, request, data) {
                Ok(()) | Err(os::Error::BAD_HANDLE) => {} // клиент не дождался и ушёл
                Err(why) => os::warn!("an answer was not sent: {why}"),
            },
            Message::Event(event) if port == me.hci.port.id() => match event.code {
                HCI_CHANGED => me.hci.changed(event.arg[0]),
                _ => me.receive(),
            },
            Message::Event(event) if port == me.sink.port.id() => me.sink.lit(event.arg[0], event.arg[1]),
            Message::Event(event) if port == me.speaker.port.id() => me.speaker.told(event.code, event.arg[0], event.arg[1]),
            Message::Event(_) => {
                me.switch(me.known.on()); // настройку сменили
                me.renamed();
            }
            Message::Gone(client) if port == door.id() => me.client_left(client),
            Message::Gone(_) if port == me.sink.port.id() => me.sink.again(),
            Message::Gone(_) if port == me.speaker.port.id() => me.speaker.gone(),
            Message::Gone(_) if port == news.id() => {
                watching = me.known.watch(&news); // служба settings запущена заново
                me.switch(me.known.on());
            }
            Message::Gone(_) => {}
        }
        if !watching {
            watching = me.known.watch(&news);
        }
    }
}
