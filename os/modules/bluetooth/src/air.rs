//! Радио у Bluetooth и Wi-Fi одно, и иногда надо уступить.
//!
//! Вызов наушников, которые молчат, занимает радио почти целиком на пять секунд. Если в это время Wi-Fi входит в сеть, точка доступа
//! отвечает, а слушать её некому, и вход начинается сначала. Замерено на плате 24.12.2026: 15 секунд вместо четырёх, и так при каждом
//! включении, если наушники лежат выключенные. Поэтому сама служба зовёт их после Wi-Fi, а по просьбе человека — сразу.
use core::{mem::offset_of, time::Duration};
use os::{Call, Result, Service, abi::*};

/// Сколько уступать: сети может и не быть, и ищет её Wi-Fi вечно.
pub const PATIENCE: Duration = Duration::from_secs(15);

/// Сколько молчания считать обрывом, единица — 10 мс. Это дольше, чем контроллер зовёт устройство: пока он зовёт одно, другие его почти не
/// слышат. И не слишком долго: наушники, которые ещё верят в прежнюю связь, на вызов не отвечают, а плату могли перезапустить.
pub const SILENCE: u16 = 600;

/// Входит ли плата в сеть Wi-Fi: ищет её, соединяется или ждёт адреса. Служб может и не быть — тогда мешать некому.
pub fn joining() -> bool {
    match ask("wifi", Call::new(WIFI_STATE)) {
        Ok(WIFI_SEARCHING | WIFI_JOINING) => true,
        Ok(WIFI_JOINED) => !online(),
        _ => false,
    }
}
fn ask(service: &str, call: Call) -> Result<u32> {
    Ok(Service::open(service)?.call(call.timeout(Duration::from_millis(300)))?.ret[0])
}
/// Есть ли у платы адрес. Не у кого спросить — считать, что есть.
fn online() -> bool {
    const FLAGS: usize = offset_of!(net_info, flags);
    for number in 0.. {
        let mut info = [0; size_of::<net_info>()];
        if ask("net", Call::new(NET_INFO).args([number, 0, 0, 0]).receive(&mut info)).is_err() {
            return number == 0;
        }
        if u32::from(info[FLAGS]) & NET_ONLINE != 0 {
            break;
        }
    }
    true
}
