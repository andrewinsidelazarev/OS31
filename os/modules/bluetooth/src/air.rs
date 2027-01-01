//! Радио у Bluetooth и Wi-Fi одно, и иногда надо уступить.
//!
//! Вызов наушников, которые молчат, занимает радио почти целиком на пять секунд. Если в это время Wi-Fi входит в сеть, точка доступа
//! отвечает, а слушать её некому, и вход начинается сначала. Замерено на плате 24.12.2026: 15 секунд вместо четырёх, и так при каждом
//! включении, если наушники лежат выключенные. Поэтому сама служба зовёт их после Wi-Fi, а по просьбе человека — сразу.
use crate::{fault::Done, host::Os, link::Link, run::until};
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
/// Пока это живо, в эфире музыка: Wi-Fi уступает Bluetooth больше времени, а поиск слушает короче.
struct Music(Os);
impl Music {
    fn new(os: Os) -> Music {
        if os.playing.replace(os.playing.get() + 1) == 0 {
            os.hci.sound(true);
        }
        Music(os)
    }
}
impl Drop for Music {
    fn drop(&mut self) {
        self.0.playing.set(self.0.playing.get() - 1);
        if self.0.playing.get() == 0 {
            self.0.hci.sound(false);
        }
    }
}
/// Устраивать связь под музыку, пока та идёт, и возвращать всё как было. `plays` — идёт ли.
///
/// Без музыки устройство бережёт батарею: «дремлет», то есть встречается с нами лишь иногда. Музыке эти встречи редки. Ещё в паре есть
/// ведущий: он решает, когда кому говорить. Кто шлёт звук, тому им и быть, иначе каждый пакет ждёт приглашения.
pub async fn suit(os: Os, link: &Link, plays: impl Fn() -> bool) -> Done {
    let [low, high] = link.handle.to_le_bytes();
    loop {
        until(|| plays().then_some(())).await;
        let _music = Music::new(os);
        // Отказ здесь не беда: звук пойдёт и так.
        if let Ok(role) = os.hci.ask(0x0809, &[low, high]).await
            && role.get(2) == Some(&1)
        {
            let mut data = link.peer.address.to_vec();
            data.push(0);
            let _ = os.hci.ask(0x080B, &data).await;
        }
        let _ = os.hci.ask(0x080D, &[low, high, 0, 0]).await; // дремать и меняться ролями нельзя
        until(|| (link.dozes.get() || !plays()).then_some(())).await;
        if plays() {
            let _ = os.hci.ask(0x0804, &[low, high]).await; // задремало раньше запрета: разбудить
        }
        until(|| (!plays()).then_some(())).await;
        let _ = os.hci.ask(0x080D, &[low, high, 5, 0]).await;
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
