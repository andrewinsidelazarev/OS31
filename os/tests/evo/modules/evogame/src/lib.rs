//! Проверка на плате: на карте Evo лежит `RUN.TXT` — путь игры и, второй строкой, как её запускать. На каждый новый сеанс — один
//! запуск. Остальное смотрит ПК: tests/evo/gameboard.py.
#![no_std]
extern crate alloc;

use core::time::Duration;
use os::{
    Result,
    evo::Evo,
    evorun::{Choice, Evorun},
    files::Files,
};

os::program!(main);

fn main() -> Result {
    let (files, evo, evorun) = (Files::open()?, Evo::open()?, Evorun::open()?);
    let mut last = 0;
    os::info!("=== ready");
    loop {
        os::sleep(Duration::from_millis(50));
        let session = evo.session().number;
        if session == 0 || session == last {
            continue;
        }
        let Ok(text) = files.read("/evo/RUN.TXT") else { continue }; // том ещё не подключён
        last = session;
        let text = alloc::string::String::from_utf8_lossy(&text);
        let mut lines = text.lines();
        let path = lines.next().unwrap_or("");
        let choice = lines.next().and_then(|line| u32::from_str_radix(line, 16).ok()).map_or(Choice::default(), Choice::of);
        let began = os::clock_us();
        match evorun.start(path, choice) {
            Ok(()) => os::info!("=== started in {} ms: {path}", (os::clock_us() - began) / 1000),
            Err(trouble) => os::error!("=== failed: {path}: {}", trouble.text()),
        }
    }
}
