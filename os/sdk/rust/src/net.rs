//! Сеть TCP/IP: служба `net` (`abi/net.h`). В описании модуля нужно `needs net 1.1` и `right net`, серверу — ещё `right net.listen`.
//!
//! Сокет закрывается сам. Им могут пользоваться сразу несколько потоков: один ждёт данных, другой отправляет.
use crate::{Call, Error, Port, Result, Service, abi::*, exchange::word, system::milliseconds};
use alloc::{string::String, sync::Arc, vec::Vec};
use core::{fmt, mem::size_of, time::Duration};

/// Связь со службой. Копия — та же связь.
#[derive(Clone)]
pub struct Net(Arc<Service>);

/// Адрес IPv4 и порт.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub struct Address {
    pub ip: [u8; 4],
    pub port: u16,
}
impl fmt::Display for Address {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [a, b, c, d] = self.ip;
        write!(f, "{a}.{b}.{c}.{d}")
    }
}
/// `struct net_address`: 16 байтов под адрес, порт, семейство.
const ADDRESS: usize = size_of::<net_address>();
impl Address {
    fn bytes(self) -> [u8; ADDRESS] {
        let mut out = [0; ADDRESS];
        out[..4].copy_from_slice(&self.ip);
        out[16..18].copy_from_slice(&self.port.to_le_bytes());
        out[18] = 4;
        out
    }
    fn read(from: &[u8; ADDRESS]) -> Address {
        Address { ip: [from[0], from[1], from[2], from[3]], port: u16::from_le_bytes([from[16], from[17]]) }
    }
}

/// Имя NetBIOS из имени машины — по нему плату находит Проводник Windows: `\\OS31`. В имени NetBIOS не больше 15
/// знаков: латинские буквы, цифры и «-», а большие и малые буквы в нём не различаются — пишут его большими. Всё прочее
/// из имени машины выбрасывается. Пусто — такого имени у машины нет.
pub fn netbios_name(machine: &str) -> String {
    machine.chars().filter(|sign| sign.is_ascii_alphanumeric() || *sign == '-').map(|sign| sign.to_ascii_uppercase()).take(15).collect()
}

/// Что известно о сетевом адаптере.
#[derive(Clone, Debug)]
pub struct Link {
    /// Имя этой машины в сети.
    pub name: String,
    pub mac: [u8; 6],
    /// `NET_ONLINE` и другие.
    pub flags: u32,
    pub address: [u8; 4],
    pub mask: [u8; 4],
}

impl Net {
    pub fn open() -> Result<Net> {
        Service::open("net").map(|service| Net(Arc::new(service)))
    }
    pub fn tcp(&self) -> Result<Socket> {
        self.socket(NET_TCP)
    }
    pub fn udp(&self) -> Result<Socket> {
        self.socket(NET_UDP)
    }
    fn socket(&self, kind: u32) -> Result<Socket> {
        self.0.call(Call::new(NET_OPEN).args([kind, 0, 0, 0])).map(|answer| Socket { net: self.clone(), number: answer.ret[0] })
    }
    /// Принимать соединения на этом порту.
    pub fn listen(&self, port: u16, queue: u32) -> Result<Socket> {
        let socket = self.tcp()?;
        socket.bind(port)?;
        socket.ask(NET_LISTEN, queue, 0)?;
        Ok(socket)
    }
    /// Адрес по имени. Порт в нём — 0.
    pub fn find(&self, name: &str, time: Duration) -> Result<Address> {
        let mut raw = [0; ADDRESS];
        self.0.call(Call::new(NET_FIND).args([milliseconds(time) as u32, 0, 0, 0]).send(name.as_bytes()).receive(&mut raw))?;
        Ok(Address::read(&raw))
    }
    /// Адаптер с этим номером; `None` — больше нет.
    pub fn link(&self, index: u32) -> Option<Link> {
        let mut raw = [0; size_of::<net_info>()];
        self.0.call(Call::new(NET_INFO).args([index, 0, 0, 0]).receive(&mut raw)).ok()?;
        let info: net_info = unsafe { core::mem::transmute(raw) }; // в структуре только байты и числа
        Some(Link { name: word(&info.name).into(), mac: info.mac, flags: info.flags, address: info.address, mask: info.mask })
    }
    /// Подождать, пока хоть один сокет будет готов к тому, что о нём спросили (`NET_CAN_...`). Возвращает, что готово у каждого.
    /// Никто не успел за `time` — `TIMEOUT`, как у остальных ожиданий (сама служба в этом случае отвечает «готовых ноль»).
    pub fn ready(&self, wants: &[(&Socket, u32)], time: Duration) -> Result<Vec<u32>> {
        let list: Vec<u8> = wants.iter().flat_map(|(socket, what)| [socket.number, *what]).flat_map(u32::to_le_bytes).collect();
        let mut out = alloc::vec![0; 4 * wants.len()];
        let answer = self.0.call(Call::new(NET_READY).args([milliseconds(time) as u32, 0, 0, 0]).send(&list).receive(&mut out))?;
        if answer.ret[0] == 0 {
            return Err(Error::TIMEOUT);
        }
        Ok(out.as_chunks().0.iter().map(|&bytes| u32::from_le_bytes(bytes)).collect())
    }
    /// Сеть появилась или пропала — в порт придёт событие `NET_CHANGED`. Первое приходит сразу. Служба упала — придёт `Gone`.
    pub fn watch(&self, port: &Port) -> Result {
        self.0.watch(NET_WATCH, &[], port)
    }
}

/// Сокет TCP или UDP.
pub struct Socket {
    net: Net,
    number: u32,
}
impl Socket {
    fn ask(&self, code: u32, a: u32, b: u32) -> Result<u32> {
        self.net.0.call(Call::new(code).args([self.number, a, b, 0])).map(|answer| answer.ret[0])
    }
    /// Занять порт; 0 — любой свободный.
    pub fn bind(&self, port: u16) -> Result {
        self.ask(NET_BIND, port.into(), 0).map(drop)
    }
    /// Слушать порт, занятый через [`bind`](Socket::bind).
    pub fn listen(&self, queue: u32) -> Result {
        self.ask(NET_LISTEN, queue, 0).map(drop)
    }
    /// Дождаться соединения: новый сокет и кто пришёл.
    pub fn accept(&self, time: Duration) -> Result<(Socket, Address)> {
        let mut who = [0; ADDRESS];
        let answer = self.net.0.call(Call::new(NET_ACCEPT).args([self.number, milliseconds(time) as u32, 0, 0]).receive(&mut who))?;
        Ok((Socket { net: self.net.clone(), number: answer.ret[0] }, Address::read(&who)))
    }
    pub fn connect(&self, to: Address, time: Duration) -> Result {
        self.net.0.call(Call::new(NET_CONNECT).args([self.number, milliseconds(time) as u32, 0, 0]).send(&to.bytes())).map(drop)
    }
    /// Отправить всё. Не успели за `time` — `TIMEOUT`: сколько ушло, неизвестно, соединение дальше не годится.
    pub fn send(&self, data: &[u8], time: Duration) -> Result {
        if data.is_empty() {
            return Ok(());
        }
        let answer = self.net.0.call(Call::new(NET_SEND).args([self.number, milliseconds(time) as u32, 0, 0]).send(data))?;
        if answer.ret[0] as usize == data.len() { Ok(()) } else { Err(Error::TIMEOUT) }
    }
    /// Принять, сколько пришло. Ноль — собеседник больше ничего не пришлёт.
    pub fn receive(&self, to: &mut [u8], time: Duration) -> Result<usize> {
        self.net.0.call(Call::new(NET_RECEIVE).args([self.number, milliseconds(time) as u32, 0, 0]).receive(to)).map(|answer| answer.size)
    }
    /// Заполнить `to` целиком. Соединение кончилось раньше — `IO`.
    pub fn receive_all(&self, to: &mut [u8], time: Duration) -> Result {
        let mut done = 0;
        while done < to.len() {
            match self.receive(&mut to[done..], time)? {
                0 => return Err(Error::IO),
                got => done += got,
            }
        }
        Ok(())
    }
    /// UDP: одна посылка.
    pub fn send_to(&self, to: Address, data: &[u8]) -> Result {
        let whole = [&to.bytes()[..], data].concat();
        self.net.0.call(Call::new(NET_SEND_TO).args([self.number, 0, 0, 0]).send(&whole)).map(drop)
    }
    /// UDP: дождаться посылки. Возвращает отправителя и данные; что не поместилось в `buffer`, пропадает.
    pub fn receive_from<'a>(&self, buffer: &'a mut [u8], time: Duration) -> Result<(Address, &'a [u8])> {
        let answer = self.net.0.call(Call::new(NET_RECEIVE_FROM).args([self.number, milliseconds(time) as u32, 0, 0]).receive(buffer))?;
        let (head, data) = buffer[..answer.size].split_first_chunk().ok_or(Error::IO)?;
        Ok((Address::read(head), data))
    }
    /// Больше ничего не отправлю. Принимать можно и дальше.
    pub fn finish(&self) -> Result {
        self.ask(NET_FINISH, 0, 0).map(drop)
    }
    /// Закрыть сейчас, не дожидаясь `drop`: потоки, которые ждут этот сокет, получат ошибку.
    pub fn close(&self) {
        let _ = self.ask(NET_CLOSE, 0, 0);
    }
    /// Свой адрес.
    pub fn own(&self) -> Result<Address> {
        self.address(0)
    }
    fn address(&self, whose: u32) -> Result<Address> {
        let mut raw = [0; ADDRESS];
        self.net.0.call(Call::new(NET_ADDRESS).args([self.number, whose, 0, 0]).receive(&mut raw))?;
        Ok(Address::read(&raw))
    }
    /// Проверять связь после стольких секунд тишины; 0 — не проверять.
    /// UDP: вступить в группу — получать и посылки, адресованные ей (адреса 224.0.0.0–239.255.255.255). Порт, на который
    /// они идут, должен быть занят этим сокетом (`bind`). Группа у сокета одна; закрыли сокет — вышли.
    pub fn join(&self, group: [u8; 4]) -> Result {
        self.ask(NET_SET, NET_JOIN, u32::from_le_bytes(group)).map(drop)
    }
    pub fn keep_alive(&self, seconds: u32) -> Result {
        self.ask(NET_SET, NET_KEEP_ALIVE, seconds).map(drop)
    }
    /// Короткое отправлять сразу, не собирая в одну посылку с тем, что пойдёт следом.
    pub fn no_delay(&self) -> Result {
        self.ask(NET_SET, NET_NO_DELAY, 1).map(drop)
    }
    /// Когда сокет станет готов к `what` (`NET_CAN_...`), в порт придёт событие `NET_SOCKET`.
    pub fn watch(&self, what: u32, port: &Port) -> Result {
        self.net.0.call(Call::new(NET_WATCH).args([self.number, what, 0, 0]).events_to(port)).map(drop)
    }
}
impl Drop for Socket {
    fn drop(&mut self) {
        self.close();
    }
}
