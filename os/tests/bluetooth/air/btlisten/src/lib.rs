//! Программа с правом bluetooth.listen: слушает объявления, как слушало бы их приложение для термометра. Приказы присылает ПК по сети,
//! порт 5002 (tests/bluetooth/air.py). `l`: число — секунды + 1000 × сколько первых секунд слушать без перерыва. Ответ — сколько
//! объявлений пришло за каждую секунду и от кого.
#![no_std]
use core::time::Duration;
use os::{
    Call, Error, Message, Port, Result, Service,
    abi::*,
    alloc::{format, string::String, vec, vec::Vec},
    net::Net,
};

os::program!(main);

const WAIT: Duration = Duration::from_secs(5);

fn listen(bluetooth: &Service, seconds: u32, urgent: u32) -> Result<String> {
    let port = Port::new()?;
    let number = bluetooth.call(Call::new(BLUETOOTH_LISTEN).args([BLUETOOTH_BY_ALL, urgent, 0, 0]).events_to(&port))?.ret[0];
    let (start, mut counts, mut from, mut lost) = (os::clock_us(), vec![0u32; seconds as usize], Vec::<([u8; 7], u32, i8)>::new(), 0);
    let mut buffer = vec![0; 4096];
    loop {
        let now = os::clock_us() - start;
        let Some(left) = u64::from(seconds * 1_000_000).checked_sub(now).filter(|&left| left != 0) else { break };
        match port.receive(&mut [], Duration::from_micros(left)) {
            Ok(Message::Event(event)) if event.code == BLUETOOTH_HEARD => {}
            Ok(_) => continue,
            Err(Error::TIMEOUT) => break,
            Err(why) => return Err(why),
        }
        loop {
            let answer = bluetooth.call(Call::new(BLUETOOTH_TAKE).args([number, 0, 0, 0]).receive(&mut buffer))?;
            lost += answer.ret[1];
            let mut at = 0;
            for _ in 0..answer.ret[0] {
                let (head, size) = (&buffer[at..at + 16], usize::from(u16::from_le_bytes([buffer[at + 14], buffer[at + 15]])));
                if let Some(count) = counts.get_mut(((os::clock_us() - start) / 1_000_000) as usize) {
                    *count += 1;
                }
                let (peer, signal): ([u8; 7], i8) = (head[..7].try_into().unwrap(), head[7] as i8);
                match from.iter_mut().find(|known| known.0 == peer) {
                    Some(known) => known.1 += 1,
                    None => from.push((peer, 1, signal)),
                }
                at += (16 + size).next_multiple_of(4);
            }
            if answer.ret[0] == 0 {
                break;
            }
        }
    }
    bluetooth.call(Call::new(BLUETOOTH_CLOSE).args([number, 0, 0, 0]))?;
    let mut text = format!("{counts:?}, потеряно {lost}\n");
    for (peer, count, signal) in from {
        text += &format!("  {:02X?}: {count}, {signal} дБм\n", &peer[..6]);
    }
    Ok(text)
}

fn main() -> Result {
    let (net, bluetooth) = (Net::open()?, Service::open("bluetooth")?);
    let listener = net.listen(5002, 2)?;
    loop {
        let (guest, _) = listener.accept(os::FOREVER)?;
        let mut head = [0; 5];
        if guest.receive_all(&mut head, WAIT).is_err() {
            continue;
        }
        let number = u32::from_le_bytes([head[1], head[2], head[3], head[4]]);
        let answer = match head[0] {
            b'l' => listen(&bluetooth, number % 1000, number / 1000),
            _ => Err(Error::NO_OPERATION),
        };
        let _ = guest.send(answer.unwrap_or_else(|why| format!("не вышло: {why}")).as_bytes(), WAIT);
        let _ = guest.finish();
        let _ = guest.receive(&mut head, WAIT);
    }
}
