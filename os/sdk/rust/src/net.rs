//! Сеть TCP/IP: служба `net` (`abi/net.h`). В описании модуля нужно `needs net 1.1` и `right net`, серверу — ещё `right net.listen`.
//!
//! Сокет закрывается сам. Им могут пользоваться сразу несколько потоков: один ждёт данных, другой отправляет.
use crate::{Answer, Call, Error, Port, Result, Service, abi::*, exchange::word, settings::Settings, system::milliseconds};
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
    /// То же, но через службу `tls`: всё, что идёт по соединению, зашифровано, а сервер проверен по сертификату. Сокеты у неё
    /// только TCP, и соединяются они по имени сервера: [`Socket::connect_to`]. В описании модуля нужна строка `needs tls 1.0`.
    pub fn secure() -> Result<Net> {
        Service::open("tls").map(|service| Net(Arc::new(service)))
    }
    /// Вызвать службу. «Человек не пускает» — отдельная ошибка ([`Error::barred`]), иначе запрет выглядел бы сервером, который молчит.
    fn call(&self, call: Call) -> Result<Answer> {
        let (status, answer) = self.0.attempt(call);
        match status {
            Err(Error::IO) if answer.ret[0] == NET_E_FORBIDDEN => Err(Error::closed(answer.ret[1])),
            status => status.map(|_| answer),
        }
    }
    pub fn tcp(&self) -> Result<Socket> {
        self.socket(NET_TCP)
    }
    pub fn udp(&self) -> Result<Socket> {
        self.socket(NET_UDP)
    }
    fn socket(&self, kind: u32) -> Result<Socket> {
        self.call(Call::new(NET_OPEN).args([kind, 0, 0, 0])).map(|answer| Socket { net: self.clone(), number: answer.ret[0] })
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
        self.call(Call::new(NET_FIND).args([milliseconds(time) as u32, 0, 0, 0]).send(name.as_bytes()).receive(&mut raw))?;
        Ok(Address::read(&raw))
    }
    /// Адаптер с этим номером; `None` — больше нет.
    pub fn link(&self, index: u32) -> Option<Link> {
        let mut raw = [0; size_of::<net_info>()];
        self.call(Call::new(NET_INFO).args([index, 0, 0, 0]).receive(&mut raw)).ok()?;
        let info: net_info = unsafe { core::mem::transmute(raw) }; // в структуре только байты и числа
        Some(Link { name: word(&info.name).into(), mac: info.mac, flags: info.flags, address: info.address, mask: info.mask })
    }
    /// Подождать, пока хоть один сокет будет готов к тому, что о нём спросили (`NET_CAN_...`). Возвращает, что готово у каждого.
    /// Никто не успел за `time` — `TIMEOUT`, как у остальных ожиданий (сама служба в этом случае отвечает «готовых ноль»).
    pub fn ready(&self, wants: &[(&Socket, u32)], time: Duration) -> Result<Vec<u32>> {
        let list: Vec<u8> = wants.iter().flat_map(|(socket, what)| [socket.number, *what]).flat_map(u32::to_le_bytes).collect();
        let mut out = alloc::vec![0; 4 * wants.len()];
        let answer = self.call(Call::new(NET_READY).args([milliseconds(time) as u32, 0, 0, 0]).send(&list).receive(&mut out))?;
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
        self.net.call(Call::new(code).args([self.number, a, b, 0])).map(|answer| answer.ret[0])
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
        let answer = self.net.call(Call::new(NET_ACCEPT).args([self.number, milliseconds(time) as u32, 0, 0]).receive(&mut who))?;
        Ok((Socket { net: self.net.clone(), number: answer.ret[0] }, Address::read(&who)))
    }
    pub fn connect(&self, to: Address, time: Duration) -> Result {
        self.net.call(Call::new(NET_CONNECT).args([self.number, milliseconds(time) as u32, 0, 0]).send(&to.bytes())).map(drop)
    }
    /// Соединиться с сервером по имени: адрес узнаёт сама служба, а если человек назвал прокси-сервер — идёт через него.
    pub fn connect_to(&self, name: &str, port: u16, time: Duration) -> Result {
        self.net.call(Call::new(NET_CONNECT_TO).args([self.number, milliseconds(time) as u32, port.into(), 0]).send(name.as_bytes())).map(drop)
    }
    /// Отправить всё. Не успели за `time` — `TIMEOUT`: сколько ушло, неизвестно, соединение дальше не годится.
    pub fn send(&self, data: &[u8], time: Duration) -> Result {
        if data.is_empty() {
            return Ok(());
        }
        let answer = self.net.call(Call::new(NET_SEND).args([self.number, milliseconds(time) as u32, 0, 0]).send(data))?;
        if answer.ret[0] as usize == data.len() { Ok(()) } else { Err(Error::TIMEOUT) }
    }
    /// Принять, сколько пришло. Ноль — собеседник больше ничего не пришлёт.
    pub fn receive(&self, to: &mut [u8], time: Duration) -> Result<usize> {
        self.net.call(Call::new(NET_RECEIVE).args([self.number, milliseconds(time) as u32, 0, 0]).receive(to)).map(|answer| answer.size)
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
        self.net.call(Call::new(NET_SEND_TO).args([self.number, 0, 0, 0]).send(&whole)).map(drop)
    }
    /// UDP: дождаться посылки. Возвращает отправителя и данные; что не поместилось в `buffer`, пропадает.
    pub fn receive_from<'a>(&self, buffer: &'a mut [u8], time: Duration) -> Result<(Address, &'a [u8])> {
        let answer = self.net.call(Call::new(NET_RECEIVE_FROM).args([self.number, milliseconds(time) as u32, 0, 0]).receive(buffer))?;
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
    /// Кто на другом конце.
    pub fn peer(&self) -> Result<Address> {
        self.address(1)
    }
    fn address(&self, whose: u32) -> Result<Address> {
        let mut raw = [0; ADDRESS];
        self.net.call(Call::new(NET_ADDRESS).args([self.number, whose, 0, 0]).receive(&mut raw))?;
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
        self.net.call(Call::new(NET_WATCH).args([self.number, what, 0, 0]).events_to(port)).map(drop)
    }
}
impl Drop for Socket {
    fn drop(&mut self) {
        self.close();
    }
}

/// Передача файла, о которой программа рассказывает человеку: он видит виджет — кто, куда, что и сколько осталось (`NET_FLOW`).
///
/// Рассказ никогда не мешает делу: служба не ответила — передача идёт дальше. О мелочи, которая кончилась раньше, чем о ней успели сказать, молчим.
pub struct Transfer {
    net: Net,
    tale: net_flow,
    begun: u64,
    told: u64,
}
impl Transfer {
    /// `comes` — к нам; `total` — сколько всего байтов, 0 — неизвестно.
    pub fn new(net: &Net, comes: bool, peer: Address, name: &str, total: u64) -> Transfer {
        let mut tale: net_flow = unsafe { core::mem::zeroed() }; // одни числа и буквы: нули годятся
        tale.way = if comes { NET_COMES } else { NET_GOES } as u8;
        tale.peer.ip[..4].copy_from_slice(&peer.ip);
        (tale.peer.port, tale.peer.family) = (peer.port, 4);
        let now = crate::clock_us();
        let mut it = Transfer { net: net.clone(), tale, begun: now, told: now };
        it.rename(name);
        it.total(total);
        it
    }
    pub fn rename(&mut self, name: &str) {
        fill(&mut self.tale.name, name);
    }
    /// Имя сервера: человеку оно понятнее адреса.
    pub fn host(&mut self, name: &str) {
        fill(&mut self.tale.host, name);
    }
    /// Это череда мелких файлов: замолчала на столько секунд — кончилась.
    pub fn series(&mut self, pause: u16) {
        self.tale.pause = pause;
    }
    /// Столько уже прошло, пока о ней не рассказывали.
    pub fn already(&mut self, done: u64) {
        self.tale.done = [done as u32, (done >> 32) as u32];
    }
    /// Прошло меньше, чем обещали.
    pub fn short(&self) -> bool {
        self.done() < (u64::from(self.tale.total[1]) << 32 | u64::from(self.tale.total[0]))
    }
    /// Конца у неё нет, как у радио: виджет о такой молчит.
    pub fn stream(&mut self) {
        self.tale.state = NET_FLOW_STREAM as u8;
    }
    pub fn total(&mut self, total: u64) {
        self.tale.total = [total as u32, (total >> 32) as u32];
    }
    pub fn done(&self) -> u64 {
        u64::from(self.tale.done[1]) << 32 | u64::from(self.tale.done[0])
    }
    /// Прошло ещё столько байтов.
    pub fn moved(&mut self, bytes: u64) {
        self.already(self.done() + bytes);
        // О потоке, который никто не показывает, хватит слова раз в несколько секунд: только чтобы служба о нём помнила.
        let every = if u32::from(self.tale.state) == NET_FLOW_STREAM { 5_000_000 } else { 250_000 };
        if self.told == self.begun && every > 250_000 || crate::clock_us() - self.told >= every {
            self.tell();
        }
    }
    fn tell(&mut self) {
        self.told = crate::clock_us();
        let raw = unsafe { core::slice::from_raw_parts(core::ptr::from_ref(&self.tale).cast::<u8>(), size_of::<net_flow>()) };
        if let Ok(answer) = self.net.call(Call::new(NET_FLOW).send(raw).timeout(Duration::from_millis(500))) {
            self.tale.number = answer.ret[0];
        }
    }
    fn finish(&mut self, state: u32) {
        // Коротенькую передачу человек всё равно не разглядел бы.
        if self.tale.number != 0 || state == NET_FLOW_DONE && self.done() > 1 << 20 && self.told > self.begun {
            self.tale.state = state as u8;
            self.tell();
        }
        self.tale.state = NET_FLOW_GONE as u8;
    }
    /// Кончилась: всё на месте или оборвалась.
    pub fn end(self, well: bool) {
        self.close(if well { NET_FLOW_DONE } else { NET_FLOW_BROKEN });
    }
    /// Кончилась, и известно чем: `NET_FLOW_DONE`, `NET_FLOW_BROKEN`, `NET_FLOW_FULL`, `NET_FLOW_FAILED`.
    pub fn close(mut self, how: u32) {
        self.finish(how);
    }
    /// Рассказывать больше не о чем: файл прочли не весь, и это в порядке вещей.
    pub fn forget(mut self) {
        self.finish(NET_FLOW_GONE);
    }
}
impl Drop for Transfer {
    fn drop(&mut self) {
        if u32::from(self.tale.state) != NET_FLOW_GONE {
            self.finish(NET_FLOW_BROKEN);
        }
    }
}
/// Строка с нулём в конце; длинная обрезается по целой букве.
fn fill(place: &mut [u8], text: &str) {
    let text = &text[..text.floor_char_boundary(place.len() - 1)];
    place.fill(0);
    place[..text.len()].copy_from_slice(text.as_bytes());
}
/// Что сейчас передают все программы.
pub struct Flow {
    pub number: u32,
    pub comes: bool,
    /// `NET_FLOW_RUNS` и другие.
    pub state: u32,
    pub done: u64,
    /// 0 — неизвестно.
    pub total: u64,
    /// Байтов в секунду.
    pub speed: u32,
    pub ms: u32,
    pub peer: Address,
    /// Имя программы или службы.
    pub client: String,
    pub name: String,
    /// Имя того, с кем связь; пусто — известен только адрес.
    pub host: String,
}
impl Net {
    pub fn flows(&self) -> Result<Vec<Flow>> {
        const ONE: usize = size_of::<net_flow>();
        let mut raw = alloc::vec![0u8; ONE * 24];
        let answer = self.call(Call::new(NET_FLOWS).receive(&mut raw))?;
        let long = |two: [u32; 2]| u64::from(two[1]) << 32 | u64::from(two[0]);
        let text = |raw: &[u8]| String::from_utf8_lossy(&raw[..raw.iter().position(|&byte| byte == 0).unwrap_or(raw.len())]).into_owned();
        let flow = |raw: &[u8]| {
            let one: net_flow = unsafe { core::ptr::read_unaligned(raw.as_ptr().cast()) };
            let ip = [one.peer.ip[0], one.peer.ip[1], one.peer.ip[2], one.peer.ip[3]];
            Flow {
                number: one.number,
                comes: u32::from(one.way) == NET_COMES,
                state: one.state.into(),
                done: long(one.done),
                total: long(one.total),
                speed: one.speed,
                ms: one.ms,
                peer: Address { ip, port: one.peer.port },
                client: text(&one.client),
                name: text(&one.name),
                host: text(&one.host),
            }
        };
        Ok(raw[..answer.size].chunks_exact(ONE).map(flow).collect())
    }
}

// ---- Кому можно в сеть ----

/// Так начинаются ключи этих правил.
const ACCESS: &str = "net.access.";

/// Насколько далеко человек пускает программу (`net.access.<программа>`). Больше — дальше.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Debug)]
pub enum Access {
    Nowhere,
    Home,
    #[default]
    Everywhere,
}
impl Access {
    /// В этом порядке их предлагают.
    pub const ALL: [Access; 3] = [Access::Everywhere, Access::Home, Access::Nowhere];

    /// Ключ настройки. Больших букв в ключах не бывает: «Radio» пишется «.radio».
    pub fn key(program: &str) -> String {
        let mut key = String::from(ACCESS);
        for sign in program.chars() {
            if sign.is_ascii_uppercase() {
                key.push('.');
            }
            key.push(sign.to_ascii_lowercase());
        }
        key
    }
    /// Чьё это правило: обратное к `key`. Настройка о другом — `None`.
    pub fn program(key: &str) -> Option<String> {
        let (mut name, mut large) = (String::new(), false);
        for sign in key.strip_prefix(ACCESS)?.chars() {
            match sign {
                '.' => large = true,
                sign => name.push(if core::mem::take(&mut large) { sign.to_ascii_uppercase() } else { sign }),
            }
        }
        Some(name)
    }
    /// Что значит такая настройка; нет её — пустая строка. Незнакомое слово служба `net` считает запретом, и мы тоже.
    pub fn read(value: &str) -> Access {
        match value {
            "" | "internet" => Access::Everywhere,
            "home" => Access::Home,
            _ => Access::Nowhere,
        }
    }
    /// Что можно этой программе. Правила нет — можно всё. А «не прочлось» — это ошибка, и считать её «можно всё» нельзя.
    pub fn of(settings: &Settings, program: &str) -> Result<Access> {
        match settings.get(&Access::key(program)) {
            Err(Error::NOT_FOUND) => Ok(Access::Everywhere),
            value => value.map(|value| Access::read(&value)),
        }
    }
    /// Записать. Менять это может только тот, у кого есть право `settings.write`.
    pub fn give(self, settings: &Settings, program: &str) -> Result {
        let key = Access::key(program);
        match self.value() {
            Some(value) => settings.set(&key, value),
            None => settings.remove(&key).or_else(|error| if error == Error::NOT_FOUND { Ok(()) } else { Err(error) }),
        }
    }
    /// Каким словом это записано в настройке; можно всё — настройки нет.
    pub fn value(self) -> Option<&'static str> {
        [Some("none"), Some("home"), None][self as usize]
    }
    /// Слова об этом доступе — в `common/options`.
    pub fn word(self) -> &'static str {
        ["access.none", "access.home", "access.all"][self as usize]
    }
    pub(crate) fn from(number: u32) -> Access {
        [Access::Nowhere, Access::Home, Access::Everywhere][number.min(NET_ACCESS_ALL) as usize]
    }
}

/// Программу не пустили в сеть.
pub struct Block {
    pub client: String,
    /// К кому она шла: имя или адрес. Пусто — ни к кому: сама хотела ждать гостей.
    pub to: String,
    /// Какого доступа ей не хватило.
    pub wanted: Access,
    /// Сколько прошло с последней её попытки, мс.
    pub ms: u32,
}
/// Кто в сети и с кем: один сокет.
#[derive(Clone, PartialEq)]
pub struct Talk {
    pub client: String,
    /// Имя собеседника; пусто — известен только адрес.
    pub host: String,
    pub peer: Address,
    /// `NET_TALK_RUNS` и другие.
    pub state: u32,
    /// Пришли к нам, а не мы.
    pub came: bool,
}
impl Talk {
    /// С кем разговор: имя, а не знаем его — адрес. Сокет только ждёт или ещё ничей — `None`. У соединения по имени адреса может не быть: его ещё ищут
    /// или соединяет прокси.
    pub fn with(&self) -> Option<String> {
        let busy = matches!(self.state, NET_TALK_CONNECTS | NET_TALK_RUNS) && (!self.host.is_empty() || self.peer.ip != [0; 4]);
        busy.then(|| if self.host.is_empty() { alloc::format!("{}", self.peer).split(':').next().unwrap_or("").into() } else { self.host.clone() })
    }
}
fn text(raw: &[u8]) -> String {
    String::from_utf8_lossy(&raw[..raw.iter().position(|&byte| byte == 0).unwrap_or(raw.len())]).into_owned()
}
fn address(from: &net_address) -> Address {
    Address { ip: [from.ip[0], from.ip[1], from.ip[2], from.ip[3]], port: from.port }
}
impl Net {
    /// Весь список, по частям: служба говорит, с какой записи продолжить.
    fn whole<R, T>(&self, code: u32, one: impl Fn(&R) -> T) -> Result<Vec<T>> {
        let (mut raw, mut all, mut from) = (alloc::vec![0u8; size_of::<R>() * 24], Vec::new(), 0);
        loop {
            let answer = self.0.call(Call::new(code).args([from, 0, 0, 0]).receive(&mut raw))?;
            // В записях только байты и числа, а размер их проверен делением на куски.
            all.extend(raw[..answer.size].chunks_exact(size_of::<R>()).map(|part| one(&unsafe { core::ptr::read_unaligned(part.as_ptr().cast()) })));
            from = answer.ret[1];
            if from == 0 {
                return Ok(all);
            }
        }
    }
    /// Кого и куда не пустили. Нужно право `settings.write`.
    pub fn blocks(&self) -> Result<Vec<Block>> {
        self.whole(NET_BLOCKS, |one: &net_block| {
            let host = text(&one.host);
            let to = if host.is_empty() && one.peer.family != 0 { alloc::format!("{}", address(&one.peer)) } else { host };
            Block { client: text(&one.client), to, wanted: Access::from(one.wanted), ms: one.ms }
        })
    }
    /// Кто сейчас в сети. Нужно право `settings.write`.
    pub fn talks(&self) -> Result<Vec<Talk>> {
        self.whole(NET_TALKS, |one: &net_talk| Talk {
            client: text(&one.client),
            host: text(&one.host),
            peer: address(&one.peer),
            state: one.state.into(),
            came: one.came != 0,
        })
    }
}
