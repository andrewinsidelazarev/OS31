//! Плата в разделе «Сеть» Проводника Windows: ответы на поиск WS-Discovery.
//!
//! ЗАЧЕМ. Имя NetBIOS (`names.rs`) нужно тому, кто имя уже знает: набрал `\\OS31` — и вошёл. А раздел «Сеть» Проводника
//! сам ищет, какие компьютеры есть рядом, и делает это иначе — способом WS-Discovery. Не ответишь — значка платы там нет.
//!
//! КАК WINDOWS ИЩЕТ.
//!  1. Шлёт вопрос «кто здесь?» (Probe) группе 239.255.255.250, порт 3702 UDP. Посылку группе получают все, кто в эту
//!     группу вступил. Вопрос и ответ — тексты XML (SOAP).
//!  2. Каждое устройство отвечает спросившему (ProbeMatches): «я такой-то» — постоянный номер устройства (UUID), вид
//!     («компьютер») и адрес, по которому о нём можно узнать больше.
//!  3. По этому адресу — уже обычным запросом HTTP, порт 5357 TCP, — Windows спрашивает подробности (Get) и получает
//!     имя компьютера и рабочую группу. С ними значок и появляется в «Сети».
//!  4. Открывают значок — Проводник идёт на `\\ИМЯ`, а имя находит через NetBIOS.
//! Ещё устройство само говорит группе «я появился» (Hello), когда включилось, и «я ухожу» (Bye): тогда Windows узнаёт о
//! нём, не дожидаясь своего следующего вопроса. А спросить могут и про конкретный номер устройства (Resolve).
//!
//! ЧТО ЗДЕСЬ. Два потока, оба работают, только пока доступ к файлам открыт: один слушает порт 3702 и отвечает на Probe и
//! Resolve, другой — порт 5357 и отдаёт подробности. Разбирать XML целиком незачем: в вопросе нужны три-четыре слова, их и
//! ищем. Так же устроена `wsdd` — программа, которая делает это для серверов Samba в Linux.
use core::{
    sync::atomic::{AtomicU32, Ordering::SeqCst},
    time::Duration,
};
use os::{
    Error, FOREVER,
    alloc::{format, string::String, vec::Vec},
    clock_us,
    net::{Address, Net, Socket, netbios_name},
    time::Clock,
};

/// Группа и порт поиска; порт подробностей.
const GROUP: Address = Address { ip: [239, 255, 255, 250], port: 3702 };
const DETAILS: u16 = 5357;
/// Рабочая группа: так она зовётся в Windows, пока её не переименовали.
const WORKGROUP: &str = "WORKGROUP";
/// Больше таких посылок и запросов не бывает; длиннее — не к нам.
const LONGEST: usize = 8192;

const SOAP: &str = "http://www.w3.org/2003/05/soap-envelope";
const ADDRESSING: &str = "http://schemas.xmlsoap.org/ws/2004/08/addressing";
const DISCOVERY: &str = "http://schemas.xmlsoap.org/ws/2005/04/discovery";
const PROFILE: &str = "http://schemas.xmlsoap.org/ws/2006/02/devprof";
const TRANSFER: &str = "http://schemas.xmlsoap.org/ws/2004/09/transfer";
/// Вид устройства: «устройство WS-Discovery» и «компьютер».
const TYPES: &str = "wsdp:Device pub:Computer";

/// Открыт ли доступ к файлам: 1 — да (`share::Rules::open`).
static OPEN: AtomicU32 = AtomicU32::new(0);
/// Счётчик своих посылок и номеров сообщений.
static COUNT: AtomicU32 = AtomicU32::new(0);

pub fn open(yes: bool) {
    OPEN.store(yes as u32, SeqCst);
    let _ = os::wake(&OPEN, 2);
}

/// Что плата говорит о себе.
#[derive(Clone, PartialEq)]
pub struct Me {
    /// Имя NetBIOS: под ним значок и стоит в «Сети».
    pub name: String,
    pub ip: [u8; 4],
    pub mac: [u8; 6],
}
impl Me {
    /// Постоянный номер устройства: по нему Windows узнаёт плату и после перезапуска. Он из адреса сетевой карты —
    /// другой такой платы в сети нет. Первые буквы — «OS31».
    pub fn uuid(&self) -> String {
        let [a, b, c, d, e, f] = self.mac;
        format!("4f533331-0000-4000-8000-{a:02x}{b:02x}{c:02x}{d:02x}{e:02x}{f:02x}")
    }
    /// Адрес, по которому Windows спрашивает подробности.
    fn details(&self) -> String {
        let [a, b, c, d] = self.ip;
        format!("http://{a}.{b}.{c}.{d}:{DETAILS}/{}", self.uuid())
    }
}

/// Текст первого элемента XML с таким именем — с любой приставкой: `<wsa:Action>…</wsa:Action>` и `<a:Action>…</a:Action>`.
pub fn element<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let mut from = 0;
    while let Some(found) = xml[from..].find(name) {
        let at = from + found;
        from = at + name.len();
        let tag = &xml[xml[..at].rfind('<')? + 1..at]; // от «<» до имени: пусто или «приставка:»
        let prefixed = tag.is_empty() || (tag.ends_with(':') && tag[..tag.len() - 1].bytes().all(|byte| byte.is_ascii_alphanumeric()));
        let after = &xml[from..];
        if prefixed && (after.starts_with('>') || after.starts_with(' ')) {
            let text = &after[after.find('>')? + 1..];
            return Some(text[..text.find('<')?].trim());
        }
    }
    None
}

/// Новый номер сообщения. Случайным ему быть незачем, достаточно не повторяться: время с включения и счётчик.
fn fresh(me: &Me) -> String {
    let (count, now) = (COUNT.fetch_add(1, SeqCst), clock_us());
    let [.., e, f] = me.mac;
    format!("{:08x}-{:04x}-4{:03x}-8{:03x}-{:08x}{e:02x}{f:02x}", now as u32, (now >> 32) as u16, count & 0xFFF, (count >> 12) & 0xFFF, count)
}

/// Конверт SOAP: кому, что это, на какой вопрос ответ, и само письмо. `instance` — номер этого запуска службы: он
/// растёт от запуска к запуску, и по нему Windows отличает свежие посылки от запоздавших.
fn envelope(me: &Me, to: &str, action: &str, relates: Option<&str>, instance: u32, body: &str) -> String {
    let relates = relates.map_or(String::new(), |id| format!("<wsa:RelatesTo>{id}</wsa:RelatesTo>"));
    // Номер посылки в этом запуске нужен только посылкам поиска (не ответам HTTP).
    let sequence = if instance == 0 { String::new() } else { format!("<wsd:AppSequence InstanceId=\"{instance}\" MessageNumber=\"{}\"/>", COUNT.load(SeqCst)) };
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?><soap:Envelope xmlns:soap=\"{SOAP}\" xmlns:wsa=\"{ADDRESSING}\" xmlns:wsd=\"{DISCOVERY}\" \
         xmlns:wsx=\"http://schemas.xmlsoap.org/ws/2004/09/mex\" xmlns:wsdp=\"{PROFILE}\" xmlns:pnpx=\"http://schemas.microsoft.com/windows/pnpx/2005/10\" \
         xmlns:pub=\"http://schemas.microsoft.com/windows/pub/2005/07\"><soap:Header><wsa:To>{to}</wsa:To><wsa:Action>{action}</wsa:Action>\
         <wsa:MessageID>urn:uuid:{}</wsa:MessageID>{relates}{sequence}</soap:Header><soap:Body>{body}</soap:Body></soap:Envelope>",
        fresh(me)
    )
}

/// «Кто я»: номер устройства, вид, адрес подробностей. Этим отвечают на Probe и Resolve и этим же говорят Hello.
fn card(me: &Me, with_address: bool) -> String {
    let address = if with_address { format!("<wsd:XAddrs>{}</wsd:XAddrs>", me.details()) } else { String::new() };
    format!(
        "<wsa:EndpointReference><wsa:Address>urn:uuid:{}</wsa:Address></wsa:EndpointReference><wsd:Types>{TYPES}</wsd:Types>{address}\
         <wsd:MetadataVersion>1</wsd:MetadataVersion>",
        me.uuid()
    )
}

/// «Я появился» и «я ухожу» — всей группе.
pub fn hello(me: &Me, instance: u32, here: bool) -> String {
    let (what, body) = if here { ("Hello", card(me, true)) } else { ("Bye", card(me, false)) };
    envelope(me, "urn:schemas-xmlsoap-org:ws:2005:04:discovery", &format!("{DISCOVERY}/{what}"), None, instance, &format!("<wsd:{what}>{body}</wsd:{what}>"))
}

/// Ответ на посылку поиска; `None` — вопрос не к нам. Probe — «кто здесь из таких-то устройств?»: отвечаем, если спрашивают
/// про любые или про устройства WS-Discovery, и не отвечаем, если ищут принтер или сканер. Resolve — «где устройство с
/// таким номером?»: отвечаем, если номер наш.
pub fn reply(me: &Me, instance: u32, question: &str) -> Option<String> {
    let (action, id) = (element(question, "Action")?, element(question, "MessageID")?);
    let body = &question[question.find("Body")?..];
    let anonymous = format!("{ADDRESSING}/role/anonymous");
    if action == format!("{DISCOVERY}/Probe") {
        let wanted = element(body, "Types").unwrap_or("");
        let ours = wanted.is_empty() || wanted.split_whitespace().any(|kind| kind.rsplit(':').next() == Some("Device"));
        // Спрашивают про место («только в этом здании») — мест у нас нет.
        if !ours || element(body, "Scopes").is_some_and(|scopes| !scopes.is_empty()) {
            return None;
        }
        let body = format!("<wsd:ProbeMatches><wsd:ProbeMatch>{}</wsd:ProbeMatch></wsd:ProbeMatches>", card(me, true));
        return Some(envelope(me, &anonymous, &format!("{DISCOVERY}/ProbeMatches"), Some(id), instance, &body));
    }
    if action == format!("{DISCOVERY}/Resolve") && element(body, "Address")? == format!("urn:uuid:{}", me.uuid()) {
        let body = format!("<wsd:ResolveMatches><wsd:ResolveMatch>{}</wsd:ResolveMatch></wsd:ResolveMatches>", card(me, true));
        return Some(envelope(me, &anonymous, &format!("{DISCOVERY}/ResolveMatches"), Some(id), instance, &body));
    }
    None
}

/// Подробности для Windows: как зовётся устройство, что это за модель и главное — имя компьютера и рабочая группа.
/// `question` — запрос Get; `None` — это не он.
pub fn details(me: &Me, question: &str) -> Option<String> {
    if element(question, "Action")? != format!("{TRANSFER}/Get") {
        return None;
    }
    let (id, uuid, name) = (element(question, "MessageID")?, me.uuid(), &me.name);
    let section = |what: &str, inside: &str| format!("<wsx:MetadataSection Dialect=\"{PROFILE}/{what}\">{inside}</wsx:MetadataSection>");
    let device = section(
        "ThisDevice",
        &format!(
            "<wsdp:ThisDevice><wsdp:FriendlyName>{name}</wsdp:FriendlyName><wsdp:FirmwareVersion>1.0</wsdp:FirmwareVersion><wsdp:SerialNumber>1</wsdp:SerialNumber></wsdp:ThisDevice>"
        ),
    );
    let model = section(
        "ThisModel",
        "<wsdp:ThisModel><wsdp:Manufacturer>OS31</wsdp:Manufacturer><wsdp:ModelName>OS31</wsdp:ModelName><pnpx:DeviceCategory>Computers</pnpx:DeviceCategory></wsdp:ThisModel>",
    );
    let host = section(
        "Relationship",
        &format!(
            "<wsdp:Relationship Type=\"{PROFILE}/host\"><wsdp:Host><wsa:EndpointReference><wsa:Address>urn:uuid:{uuid}</wsa:Address></wsa:EndpointReference>\
             <wsdp:Types>pub:Computer</wsdp:Types><wsdp:ServiceId>urn:uuid:{uuid}</wsdp:ServiceId><pub:Computer>{name}/Workgroup:{WORKGROUP}</pub:Computer></wsdp:Host></wsdp:Relationship>"
        ),
    );
    let body = format!("<wsx:Metadata>{device}{model}{host}</wsx:Metadata>");
    Some(envelope(me, &format!("{ADDRESSING}/role/anonymous"), &format!("{TRANSFER}/GetResponse"), Some(id), 0, &body))
}

/// Имя и адреса платы: адаптер той сети, откуда спросили, а нет такого — первый с адресом. Без имени NetBIOS в «Сети»
/// показывать нечего.
fn about(net: &Net, from: Option<Address>) -> Option<Me> {
    let links: Vec<_> = (0..).map_while(|index| net.link(index)).filter(|link| link.address != [0; 4]).collect();
    let near = |link: &&os::net::Link| from.is_some_and(|from| (0..4).all(|i| link.address[i] & link.mask[i] == from.ip[i] & link.mask[i]));
    let link = links.iter().find(near).or(links.first())?;
    let name = netbios_name(&link.name);
    (!name.is_empty()).then(|| Me { name, ip: link.address, mac: link.mac })
}

/// Номер этого запуска: секунды по часам, если ОС знает время, — тогда он растёт и после перезапуска платы.
fn instance() -> u32 {
    Clock::open().ok().and_then(|clock| clock.now()).map_or((clock_us() / 1_000_000) as u32 + 1, |now| now.seconds)
}

/// Сказать группе: дважды — посылка UDP может потеряться, а номер сообщения тот же, и дважды её не засчитают.
fn tell(socket: &Socket, text: &str) {
    for _ in 0..2 {
        let _ = socket.send_to(GROUP, text.as_bytes());
        os::sleep(Duration::from_millis(100));
    }
}

/// Поток поиска: порт 3702. Доступ открыт — вступает в группу, говорит Hello и отвечает на вопросы; закрыт — говорит Bye.
pub fn search() {
    let Ok(net) = Net::open() else { return };
    let mut failed = false;
    loop {
        while OPEN.load(SeqCst) == 0 {
            let _ = os::wait(&OPEN, 0, FOREVER);
        }
        let socket = match net.udp().and_then(|socket| socket.bind(GROUP.port).and_then(|()| socket.join(GROUP.ip)).map(|()| socket)) {
            Ok(socket) => socket,
            Err(why) => {
                if !failed {
                    os::warn!("Windows network list: port {} cannot be opened: {why}", GROUP.port);
                }
                failed = true;
                let _ = os::wait(&OPEN, 1, Duration::from_secs(2));
                continue;
            }
        };
        failed = false;
        let instance = instance();
        let mut said: Option<Me> = None; // что уже объявили: сменится адрес или имя — объявим заново
        let mut buffer = [0; 20 + 4096];
        while OPEN.load(SeqCst) != 0 {
            let now = about(&net, None);
            if now != said {
                if let Some(me) = &now {
                    os::info!("Windows network list: this board is shown as {}", me.name);
                    tell(&socket, &hello(me, instance, true));
                }
                said = now;
            }
            match socket.receive_from(&mut buffer, Duration::from_secs(2)) {
                Ok((from, packet)) => {
                    let Some(me) = about(&net, Some(from)) else { continue };
                    if let Some(answer) = core::str::from_utf8(packet).ok().and_then(|question| reply(&me, instance, question)) {
                        let _ = socket.send_to(from, answer.as_bytes());
                    }
                }
                Err(Error::TIMEOUT) => {}
                Err(_) => break, // служба net запущена заново: всё сначала
            }
        }
        if let Some(me) = said.filter(|_| OPEN.load(SeqCst) == 0) {
            tell(&socket, &hello(&me, instance, false));
        }
    }
}

/// Один запрос HTTP: заголовки и тело по Content-Length. `None` — не дождались, слишком длинно или не HTTP.
fn request(guest: &Socket) -> Option<String> {
    let mut all: Vec<u8> = Vec::new();
    let mut part = [0; 1024];
    let (mut head, mut length) = (None, 0);
    loop {
        if let (Some(head), true) = (head, all.len() >= head.unwrap_or(0) + length) {
            return String::from_utf8(all.split_off(head)).ok();
        }
        let got = guest.receive(&mut part, Duration::from_secs(5)).ok().filter(|&got| got > 0)?;
        all.extend_from_slice(&part[..got]);
        if all.len() > LONGEST {
            return None;
        }
        if head.is_none()
            && let Some(end) = all.windows(4).position(|four| four == b"\r\n\r\n")
        {
            let text = core::str::from_utf8(&all[..end]).ok()?;
            if !text.starts_with("POST ") {
                return None;
            }
            let size = text
                .lines()
                .find_map(|line| line.split_once(':').filter(|(key, _)| key.eq_ignore_ascii_case("content-length")).map(|(_, value)| value.trim()))?;
            (head, length) = (Some(end + 4), size.parse().ok().filter(|&size: &usize| size <= LONGEST)?);
        }
    }
}

/// Поток подробностей: порт 5357. Запросы короткие и редкие, поэтому гости — по одному.
pub fn answers() {
    let Ok(net) = Net::open() else { return };
    let mut failed = false;
    loop {
        while OPEN.load(SeqCst) == 0 {
            let _ = os::wait(&OPEN, 0, FOREVER);
        }
        let door = match net.listen(DETAILS, 4) {
            Ok(door) => door,
            Err(why) => {
                if !failed {
                    os::warn!("Windows network list: port {DETAILS} cannot be opened: {why}");
                }
                failed = true;
                let _ = os::wait(&OPEN, 1, Duration::from_secs(2));
                continue;
            }
        };
        failed = false;
        while OPEN.load(SeqCst) != 0 {
            match door.accept(Duration::from_secs(2)) {
                Ok((guest, from)) => {
                    let answer = about(&net, Some(from)).and_then(|me| details(&me, &request(&guest)?));
                    let text = match answer {
                        Some(body) => format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/soap+xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        ),
                        None => "HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into(),
                    };
                    let _ = guest.send(text.as_bytes(), Duration::from_secs(5));
                    let _ = guest.finish();
                }
                Err(Error::TIMEOUT) => {}
                Err(_) => break,
            }
        }
    }
}
