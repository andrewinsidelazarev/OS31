//! Вопрос серверу времени и ответ: протокол SNTP, RFC 4330.
use core::time::Duration;
use os::net::Net;

/// Секунд от 1900 года — счёт NTP — до 1970-го, счёта ОС.
const FROM_1900: i64 = 2_208_988_800;
/// Столько ждём ответа.
const PATIENCE: Duration = Duration::from_secs(3);

fn big(at: &[u8]) -> u32 {
    at.iter().take(4).fold(0, |value, &byte| value << 8 | u32::from(byte))
}
/// Метка NTP — секунды от 1900 года и доля секунды; здесь — микросекунды от 1970-го. В 2036 году счёт NTP начнётся с нуля.
fn stamp(at: &[u8]) -> i64 {
    let seconds = big(at);
    let unix = i64::from(seconds) + if seconds >> 31 == 0 { 1 << 32 } else { 0 } - FROM_1900;
    unix * 1_000_000 + (i64::from(big(&at[4..])) * 1_000_000 >> 32)
}

/// Спросить один сервер. Ответ — на сколько микросекунд время от 1970 года больше, чем `os::clock_us()`.
pub fn ask(net: &Net, name: &str) -> Option<i64> {
    let mut address = net.find(name, Duration::from_secs(15)).ok()?;
    address.port = 123;
    let socket = net.udp().ok()?;
    socket.connect(address, Duration::ZERO).ok()?;
    // Вместо своего времени посылаем случайное число: сервер вернёт его, и чужой ответ от настоящего отличим.
    let (mut question, mut answer) = ([0; 48], [0; 48]);
    question[0] = 0x23; // версия 4, режим «клиент»
    os::random(&mut question[40..]).ok()?;
    let sent = os::clock_us() as i64;
    socket.send(&question, Duration::ZERO).ok()?;
    for _ in 0..4 {
        let size = socket.receive(&mut answer, PATIENCE).ok()?;
        let received = os::clock_us() as i64;
        if size < answer.len() || answer[24..32] != question[40..] {
            continue; // не на наш вопрос
        }
        let (mode, alarm, stratum) = (answer[0] & 7, answer[0] >> 6, answer[1]);
        if mode != 4 || alarm == 3 || !(1..=15).contains(&stratum) || big(&answer[40..]) == 0 {
            return None; // сервер сам не знает времени
        }
        let (came, left) = (stamp(&answer[32..]), stamp(&answer[40..]));
        let road = (received - sent - (left - came)) / 2; // дорога в одну сторону — половина пути туда и обратно
        return Some(left + road.max(0) - received);
    }
    None
}
