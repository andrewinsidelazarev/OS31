//! Имя NetBIOS: по нему Проводник Windows находит плату — `\\OS31` вместо `\\192.168.1.118`.
//!
//! ЗАЧЕМ. Адрес плате выдаёт роутер, и он может смениться; да и помнить его человеку незачем. У платы есть имя —
//! настройка «Имя в сети» (`net.name`). Чтобы Windows понимала это имя, кто-то должен ей сказать, какой у него адрес.
//!
//! КАК WINDOWS ИЩЕТ ИМЯ. Имя без точек она спрашивает у всей местной сети разом: шлёт на порт 137 UDP
//! широковещательную посылку «у кого имя OS31?» (служба имён NetBIOS, RFC 1002). Каждый компьютер сети её получает;
//! тот, чьё это имя, отвечает спросившему своим адресом. Сервера имён для этого не нужно.
//!
//! ЧТО ЗДЕСЬ. Пока доступ к файлам открыт, служба слушает порт 137 и отвечает на два вопроса:
//!  * NB (0x20) — «какой адрес у имени?»: наш адрес IPv4;
//!  * NBSTAT (0x21) — «какие имена у этой машины?»: так спрашивает команда `nbtstat -A адрес`.
//! Доступ закрыт — порт закрыт: искать у платы нечего.
//!
//! ИМЯ В ПОСЫЛКЕ. В имени NetBIOS всегда 16 байтов: 15 знаков (короткое добито пробелами) и номер службы. Службе
//! файлов Windows отвечает номер 0x20, самой машине — 0x00; мы отзываемся на оба. По сети каждый байт идёт двумя
//! буквами: его половинки, старшая и младшая, прибавленные к букве «A». Так из 16 байтов выходят 32 буквы от «A» до «P».
//!
//! ЧЕГО НЕТ. Мы не объявляем имя заранее и не спорим, если такое же имя есть у другой машины сети: в домашней сети
//! двух плат с одним именем не держат, а имя можно сменить в настройках.
use core::{
    sync::atomic::{AtomicU32, Ordering::SeqCst},
    time::Duration,
};
use os::{
    Error, FOREVER,
    alloc::{string::String, vec::Vec},
    net::{Address, Net, netbios_name},
};

/// Порт службы имён NetBIOS.
const PORT: u16 = 137;
/// Вопросы: адрес имени и список имён машины.
const NB: u16 = 0x20;
const NBSTAT: u16 = 0x21;
/// Номера служб, на которые мы отзываемся: сама машина и её сервер файлов.
const MACHINE: u8 = 0x00;
const SERVER: u8 = 0x20;
/// Где в посылке что лежит: заголовок, длина имени, 32 буквы имени, ноль, вид вопроса и класс.
const HEAD: usize = 12;
const QUESTION: usize = HEAD + 1 + 32 + 1 + 4;

/// Открыт ли доступ к файлам: 1 — да. Его меняет главный поток службы (`share::Rules::open`).
static OPEN: AtomicU32 = AtomicU32::new(0);

pub fn open(yes: bool) {
    OPEN.store(yes as u32, SeqCst);
    let _ = os::wake(&OPEN, 1);
}

/// Имя из вопроса: 15 знаков без пробелов в конце и номер службы. `None` — это не имя NetBIOS.
fn asked(question: &[u8]) -> Option<(Vec<u8>, u8)> {
    if question.len() < 34 || question[0] != 32 || question[33] != 0 {
        return None;
    }
    let mut name = Vec::with_capacity(16);
    for pair in question[1..33].chunks_exact(2) {
        let (high, low) = (pair[0].checked_sub(b'A')?, pair[1].checked_sub(b'A')?);
        if high > 15 || low > 15 {
            return None;
        }
        name.push(high << 4 | low);
    }
    let kind = name.pop()?;
    while name.last() == Some(&b' ') {
        name.pop();
    }
    Some((name, kind))
}

/// Ответ на посылку `packet`, если она — вопрос о нас. `name` — наше имя NetBIOS, `ip` и `mac` — адреса платы.
pub fn reply(name: &str, ip: [u8; 4], mac: [u8; 6], packet: &[u8]) -> Option<Vec<u8>> {
    if name.is_empty() || packet.len() < QUESTION {
        return None;
    }
    let word = |at: usize| u16::from_be_bytes([packet[at], packet[at + 1]]);
    // Только вопрос (старший разряд — 0), только «найти имя» (вид действия — 0), и вопрос в посылке один.
    if word(2) & 0xF800 != 0 || word(4) != 1 {
        return None;
    }
    let question = &packet[HEAD..QUESTION];
    let (who, kind) = asked(question)?;
    let (what, class) = (word(HEAD + 34), word(HEAD + 36));
    let ours = who.eq_ignore_ascii_case(name.as_bytes()) && (kind == MACHINE || kind == SERVER);
    // `nbtstat -A` имени не знает и спрашивает «*»: звёздочка и пятнадцать нулей.
    let anyone = what == NBSTAT && who.first() == Some(&b'*') && who[1..].iter().all(|&byte| byte == 0);
    if class != 1 || !(ours || anyone) {
        return None;
    }
    // Ответ: тот же номер вопроса; «это ответ, и отвечает хозяин имени»; вопросов 0, ответов 1.
    let mut out = Vec::with_capacity(160);
    out.extend_from_slice(&packet[..2]);
    out.extend_from_slice(&[if what == NB { 0x85 } else { 0x84 }, 0x00, 0, 0, 0, 1, 0, 0, 0, 0]);
    out.extend_from_slice(&question[..34]); // имя — как спросили
    out.extend_from_slice(&what.to_be_bytes());
    out.extend_from_slice(&[0, 1]);
    match what {
        NB => {
            // Сколько секунд ответу верить (300 000, как у Windows), длина данных, «имя одной машины», адрес.
            out.extend_from_slice(&300_000u32.to_be_bytes());
            out.extend_from_slice(&[0, 6, 0, 0]);
            out.extend_from_slice(&ip);
        }
        NBSTAT => {
            // Два имени — машины и сервера файлов; у каждого 15 знаков, номер службы и «имя занято, одной машиной».
            out.extend_from_slice(&[0, 0, 0, 0]);
            out.extend_from_slice(&((1 + 2 * 18 + 46) as u16).to_be_bytes());
            out.push(2);
            for kind in [MACHINE, SERVER] {
                let mut padded = [b' '; 15];
                padded[..name.len().min(15)].copy_from_slice(&name.as_bytes()[..name.len().min(15)]);
                out.extend_from_slice(&padded);
                out.extend_from_slice(&[kind, 0x04, 0x00]);
            }
            // Сведения о машине: адрес её сетевой карты, остальное (счётчики службы NetBIOS) — нули.
            out.extend_from_slice(&mac);
            out.resize(out.len() + 40, 0);
        }
        _ => return None,
    }
    Some(out)
}

/// Имя платы и её адреса глазами спросившего: адаптер той сети, из которой пришёл вопрос, а нет такого — первый с адресом.
fn about(net: &Net, from: Address) -> Option<(String, [u8; 4], [u8; 6])> {
    let links: Vec<_> = (0..).map_while(|index| net.link(index)).filter(|link| link.address != [0; 4]).collect();
    let near = |link: &&os::net::Link| (0..4).all(|i| link.address[i] & link.mask[i] == from.ip[i] & link.mask[i]);
    let link = links.iter().find(near).or(links.first())?;
    Some((netbios_name(&link.name), link.address, link.mac))
}

/// Поток имени: пока доступ открыт, отвечает на вопросы; закрыт — закрывает порт и ждёт.
pub fn serve() {
    let Ok(net) = Net::open() else { return };
    let (mut told, mut failed) = (String::new(), false);
    loop {
        while OPEN.load(SeqCst) == 0 {
            let _ = os::wait(&OPEN, 0, FOREVER);
        }
        let socket = match net.udp().and_then(|socket| socket.bind(PORT).map(|()| socket)) {
            Ok(socket) => socket,
            Err(why) => {
                if !failed {
                    os::warn!("NetBIOS name: port {PORT} cannot be opened: {why}");
                }
                failed = true;
                let _ = os::wait(&OPEN, 1, Duration::from_secs(1));
                continue;
            }
        };
        failed = false;
        let mut buffer = [0; 600]; // адрес отправителя и посылка: вопрос — 50 байтов, длиннее 576 посылок NetBIOS не бывает
        while OPEN.load(SeqCst) != 0 {
            match socket.receive_from(&mut buffer, Duration::from_secs(1)) {
                Ok((from, packet)) => {
                    let Some((name, ip, mac)) = about(&net, from) else { continue };
                    if name != told {
                        os::info!("NetBIOS name {name}: Windows finds this board as \\\\{name}");
                        told = name.clone();
                    }
                    if let Some(answer) = reply(&name, ip, mac, packet) {
                        let _ = socket.send_to(from, &answer);
                    }
                }
                Err(Error::TIMEOUT) => {}
                Err(_) => break, // служба net запущена заново: порт открыть ещё раз
            }
        }
    }
}
