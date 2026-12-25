//! Замеры драйвера hci: сколько памяти берёт Bluetooth, что умеет контроллер, что слышно в эфире. Приказы присылает
//! ПК по сети, порт 5002 (tests/bluetooth/air.py): буква и, если нужно, число. Ответ — текст.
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

struct Adapter {
    service: Service,
    port: Port,
}

impl Adapter {
    fn on() -> Result<Adapter> {
        let me = Adapter { service: Service::open("hci.chip")?, port: Port::new()? };
        me.again()?;
        Ok(me)
    }
    fn again(&self) -> Result {
        self.service.call(Call::new(HCI_WATCH).events_to(&self.port))?;
        loop {
            match self.port.receive(&mut [], WAIT)? {
                Message::Event(e) if e.code == HCI_CHANGED && e.arg[0] == HCI_READY => return Ok(()),
                Message::Event(e) if e.code == HCI_CHANGED && e.arg[0] == HCI_BROKEN => return Err(Error::IO),
                _ => {}
            }
        }
    }
    fn send(&self, message: &[u8]) -> Result {
        let mut batch = Vec::from((message.len() as u16).to_le_bytes());
        batch.extend_from_slice(message);
        self.service.call(Call::new(HCI_SEND).send(&batch)).map(|_| ())
    }
    /// Всё, что пришло за это время, — каждому сообщению `each`. Он вернул `true` — хватит.
    fn listen(&self, time: Duration, mut each: impl FnMut(&[u8]) -> bool) -> Result {
        let end = os::clock_us() + time.as_micros() as u64;
        let mut batch = vec![0; HCI_BATCH as usize];
        loop {
            let answer = self.service.call(Call::new(HCI_TAKE).receive(&mut batch))?;
            let mut at = 0;
            for _ in 0..answer.ret[0] {
                let length = usize::from(u16::from_le_bytes([batch[at], batch[at + 1]]));
                if each(&batch[at + 2..at + 2 + length]) {
                    return Ok(());
                }
                at += (length + 2).next_multiple_of(4);
            }
            if answer.ret[0] > 0 {
                continue;
            }
            let now = os::clock_us();
            if now >= end {
                return Err(Error::TIMEOUT);
            }
            match self.port.receive(&mut [], Duration::from_micros(end - now)) {
                Ok(Message::Event(e)) if e.code == HCI_CHANGED => return Err(Error::RESTARTED),
                Ok(_) | Err(Error::TIMEOUT) => {}
                Err(why) => return Err(why),
            }
        }
    }
    /// Приказ и ответ на него: то, что после состояния в Command Complete.
    fn ask(&self, code: u16, data: &[u8]) -> Result<Vec<u8>> {
        let mut message = vec![HCI_COMMAND as u8, code as u8, (code >> 8) as u8, data.len() as u8];
        message.extend_from_slice(data);
        self.send(&message)?;
        let mut answer = Vec::new();
        self.listen(WAIT, |m| {
            let mine = m[0] == HCI_EVENT as u8 && ((m[1] == 0x0E && m[4..6] == code.to_le_bytes()) || (m[1] == 0x0F && m[5..7] == code.to_le_bytes()));
            if mine {
                answer = m[if m[1] == 0x0E { 6 } else { 3 }..].into();
            }
            mine
        })?;
        Ok(answer)
    }
}

fn state() -> String {
    let m = os::memory().unwrap();
    format!("внутренняя {}, вся память ядра {}, страниц {}", m.kernel_internal_free, m.kernel_free, m.pages_free)
}

fn order(adapter: &mut Option<Adapter>, letter: u8, number: u32) -> Result<String> {
    if letter == b'm' {
        return Ok(state());
    }
    if letter == b'0' {
        *adapter = None;
        os::sleep(Duration::from_millis(500));
        return Ok(state());
    }
    if letter == b'1' {
        let start = os::clock_us();
        let hci = Adapter::on()?;
        let took = os::clock_us() - start;
        hci.ask(0x0C01, &[0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x3F])?; // события LE контроллер сам не присылает: велеть
        *adapter = Some(hci);
        return Ok(format!("включён за {took} мкс; {}", state()));
    }
    let hci = adapter.as_ref().ok_or(Error::STOPPED)?;
    match letter {
        b'r' => {
            let start = os::clock_us();
            for _ in 0..number {
                hci.again()?;
            }
            Ok(format!("{number} раз заново, каждый {} мкс; {}", (os::clock_us() - start) / u64::from(number.max(1)), state()))
        }
        b'v' => {
            let mut text = String::new();
            for (name, code) in [
                ("версия", 0x1001),
                ("приказы", 0x1002),
                ("возможности", 0x1003),
                ("место Classic", 0x1005),
                ("адрес", 0x1009),
                ("место LE", 0x2002),
                ("возможности LE", 0x2003),
                ("состояния LE", 0x201C),
                ("белый список", 0x200F),
            ] {
                text += &format!("{name}: {:02x?}\n", hci.ask(code, &[])?);
            }
            Ok(text)
        }
        // Поиск LE. number — секунды + 1000 × окно + 1000000 × промежуток, окно и промежуток — по 0,625 мс.
        b's' => {
            let (seconds, window, interval) = (number % 1000, number / 1000 % 1000, number / 1_000_000);
            let ([w0, w1, ..], [i0, i1, ..]) = (window.to_le_bytes(), interval.to_le_bytes());
            hci.ask(0x2001, &[0xFF, 0xFF, 0xFF, 0xFF, 0, 0, 0, 0])?;
            hci.ask(0x200B, &[1, i0, i1, w0, w1, 0, 0])?;
            hci.ask(0x200C, &[1, 0])?;
            let (mut reports, mut found) = (0, Vec::<[u8; 6]>::new());
            let _ = hci.listen(Duration::from_secs(seconds.into()), |m| {
                if m[1] == 0x3E && m[3] == 2 {
                    reports += 1;
                    let address = m[7..13].try_into().unwrap();
                    if !found.contains(&address) {
                        found.push(address);
                    }
                }
                false
            });
            hci.ask(0x200C, &[0, 0])?;
            let lost = hci.service.call(Call::new(HCI_INFO))?.ret[1];
            Ok(format!("LE, {window} из {interval}: {reports} объявлений, {} устройств, потеряно {lost}", found.len()))
        }
        // Поиск LE вспышками: number — секунды + 1000 × сколько мс слушать + 1000000 × сколько мс молчать.
        b'b' => {
            let (seconds, on, off) = (number % 1000, number / 1000 % 1000, number / 1_000_000);
            hci.ask(0x200B, &[1, 48, 0, 48, 0, 0, 0])?;
            let (mut reports, end) = (0, os::clock_us() + u64::from(seconds) * 1_000_000);
            while os::clock_us() < end {
                for (mode, time) in [(1, on), (0, off)] {
                    hci.ask(0x200C, &[mode, 0])?;
                    let _ = hci.listen(Duration::from_millis(time.into()), |m| {
                        reports += u32::from(m[1] == 0x3E);
                        false
                    });
                }
            }
            Ok(format!("LE вспышками, {on} мс через {off}: {reports} объявлений"))
        }
        // Что слышно по секундам после тишины: number — секунды + 1000 × сколько секунд перед этим молчать + 1000000 × что делать (1 — слушать
        // LE, 2 — искать Classic, 3 — и то, и другое, 4 — LE вспышками по 0,1 с раз в секунду).
        b't' => {
            let (seconds, silence, what) = (number % 1000, number / 1000 % 1000, number / 1_000_000);
            os::sleep(Duration::from_secs(silence.into()));
            hci.ask(0x0C45, &[2])?;
            hci.ask(0x200B, &[1, 48, 0, 48, 0, 0, 0])?;
            if what & 1 != 0 {
                hci.ask(0x200C, &[1, 0])?;
            }
            if what & 2 != 0 {
                hci.ask(0x0401, &[0x33, 0x8B, 0x9E, (seconds * 100 / 128).max(1) as u8, 0])?;
            }
            let mut text = String::new();
            for _ in 0..seconds {
                let (mut le, mut classic) = (0, 0);
                let mut each = |m: &[u8]| {
                    le += u32::from(m[1] == 0x3E);
                    classic += u32::from(matches!(m[1], 2 | 0x22 | 0x2F));
                    false
                };
                if what == 4 {
                    hci.ask(0x200C, &[1, 0])?;
                    let _ = hci.listen(Duration::from_millis(100), &mut each);
                    hci.ask(0x200C, &[0, 0])?;
                    let _ = hci.listen(Duration::from_millis(900), &mut each);
                } else {
                    let _ = hci.listen(Duration::from_secs(1), &mut each);
                }
                text += &format!("{le}/{classic} ");
            }
            if what & 1 != 0 {
                hci.ask(0x200C, &[0, 0])?;
            }
            Ok(text)
        }
        // Ждать соединения Classic (page scan) столько секунд.
        b'p' => {
            hci.ask(0x0C1A, &[2])?;
            os::sleep(Duration::from_secs(number.into()));
            hci.ask(0x0C1A, &[0])?;
            Ok("ждали соединения Classic".into())
        }
        // Поиск Classic: number по 1,28 с.
        b'i' => {
            hci.ask(0x0C45, &[2])?; // ответы с именем и силой сигнала
            hci.ask(0x0401, &[0x33, 0x8B, 0x9E, number as u8, 0])?;
            let (mut answers, mut text) = (0, String::new());
            hci.listen(Duration::from_secs(u64::from(number) * 2 + 5), |m| {
                if m[1] == 0x2F || m[1] == 0x02 || m[1] == 0x22 {
                    answers += 1;
                    text += &format!("{:02x?}\n", &m[1..m.len().min(60)]);
                }
                m[1] == 0x01
            })?;
            Ok(format!("Classic: ответов {answers}\n{text}"))
        }
        _ => Err(Error::NO_OPERATION),
    }
}

fn main() -> Result {
    let net = Net::open()?;
    let listener = net.listen(5002, 2)?;
    let mut adapter = None;
    loop {
        let (guest, _) = listener.accept(os::FOREVER)?;
        let mut head = [0; 5];
        if guest.receive_all(&mut head, WAIT).is_err() {
            continue;
        }
        let answer = order(&mut adapter, head[0], u32::from_le_bytes(head[1..].try_into().unwrap())).unwrap_or_else(|why| format!("не вышло: {why}"));
        let _ = guest.send(answer.as_bytes(), WAIT);
        let _ = guest.finish();
        let _ = guest.receive(&mut head, WAIT);
    }
}
