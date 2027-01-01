//! Гость из домашней сети, который знает код платы: как его узнают и чем закрыт разговор с ним. Так на плату приходят консоль (`netserial`),
//! клавиатура и мышь (`netinput`).
//!
//! КОГО ПУСКАЮТ. Того, кто знает код платы, — тот же, что для обновлений (`update lan on`). Второго кода нет нарочно: кто может поставить
//! на плату любую ОС, тому и остальное открыто, другой код ничего бы не защитил. Приём с компьютеров выключен — закрыто и это; код
//! сменили — разговор обрывается. Из интернета не приходит никто: чужих отбрасывает служба `net`.
//!
//! ЗНАКОМСТВО — строками. `что` — `console` или `input`:
//!   плата:      vdac4-что 1 / nonce 64 цифры / (пустая строка)      или  error слова
//!   компьютер:  open его-nonce подпись
//!   плата:      welcome подпись — компьютер видит, что и плата знает код;  или  error слова
//! Код по сети не ходит: обе подписи — HMAC от чисел, которые каждый раз новые. Дальше — кадры под шифром:
//!   вид (1 байт), длина (2 байта, LE), текст, печать (16 байтов)
//!
//! КЛЮЧИ. Из кода платы и двух случайных чисел получаются ключи, у каждого направления и у каждого «что» свои.
//! Всё построено на одном HMAC-SHA256: он есть и у Windows, и у Python, ставить на компьютер ничего не нужно.
//! ШИФР. HMAC от номера кадра и номера куска — 32 байта, которые без ключа не отличить от случайных; текст складывается с
//! ними по модулю 2. Номер кадра в разговоре не повторяется, а в следующем разговоре другие ключи.
//! ПЕЧАТЬ. HMAC от номера кадра и всего, что в нём лежит: чужой, изменённый, повторённый или пропущенный кадр не подойдёт.
use core::time::Duration;
use os::{
    Call, Error, Result, Service,
    abi::{UPDATE_LAN, UPDATE_LAN_SHOW},
    alloc::{format, string::String, sync::Arc, vec, vec::Vec},
    clock_us,
    net::{Address, Net, Socket},
    random,
};

#[path = "sha256.rs"]
mod sha256;
use sha256::sha256;

/// Вид кадра «я здесь». Остальные у каждой службы свои.
pub const ALIVE: u8 = 2;
/// Самый длинный текст кадра.
pub const FRAME: usize = 4096;
/// Сколько ждать, пока компьютер возьмёт кадр.
pub const SPEAK: Duration = Duration::from_secs(10);
/// Столько тишины — и разговор окончен: компьютер выключили или он ушёл из сети.
const SILENCE: Duration = Duration::from_secs(15);
/// Гость один, и пока он молчит, другой ждёт у двери. Подпись компьютер считает за миг, так что пяти секунд хватит и по плохому Wi-Fi.
const GREETING: Duration = Duration::from_secs(5);
const SEAL: usize = 16;

/// Разговор с тем, кого узнали.
pub struct Talk {
    code: String,
    /// Что говорит компьютер и что говорим мы.
    pub hears: Way,
    pub speaks: Way,
}
impl Talk {
    /// Тем ли кодом открыт разговор, что действует сейчас. Спрашивать раз в пару секунд.
    pub fn valid(code: &str, update: &Service) -> bool {
        known(update).as_deref() == Some(code)
    }
    pub fn code(&self) -> String {
        self.code.clone()
    }
}

/// Принимать компьютеры на этом порту, по одному. `talk` ведёт разговор до конца. Возвращается, только если с сетью что-то не так или
/// `stopped` сказал «хватит».
pub fn welcome(net: &Net, update: &Service, (what, port): (&str, u32), stopped: impl Fn() -> bool, mut talk: impl FnMut(Arc<Socket>, Address, Talk)) -> Result {
    let listener = net.listen(port as u16, 2)?;
    while !stopped() {
        match listener.accept(Duration::from_secs(5)) {
            Ok((socket, from)) => {
                let _ = socket.no_delay();
                match greet(&socket, update, what) {
                    Ok(Some(guest)) => talk(Arc::new(socket), from, guest),
                    Ok(None) => os::warn!("{from}: a wrong code"),
                    Err(_) => {}
                }
            }
            Err(Error::TIMEOUT) => {}
            Err(why) => return Err(why),
        }
    }
    Ok(())
}

/// Код платы; `None` — приём с компьютеров выключен.
fn known(update: &Service) -> Option<String> {
    let mut text = [0; 64];
    let ask = |text: &mut [u8]| update.call(Call::new(UPDATE_LAN).args([UPDATE_LAN_SHOW, 0, 0, 0]).receive(text));
    let answer = match ask(&mut text) {
        Err(Error::RESTARTED) => ask(&mut text),
        other => other,
    };
    let answer = answer.ok().filter(|answer| answer.ret[0] == 1)?;
    let code = core::str::from_utf8(&text[..answer.size]).ok()?.trim_end_matches('\0');
    (!code.is_empty()).then(|| code.into())
}

fn say(socket: &Socket, text: &str) -> Result {
    socket.send(text.as_bytes(), SPEAK)
}
fn line(socket: &Socket) -> Result<String> {
    let (mut text, start) = (Vec::new(), clock_us());
    while text.len() < 200 {
        // Срок — на всю строку: по букве в четыре секунды её диктовали бы четверть часа.
        let left = GREETING.checked_sub(Duration::from_micros(clock_us() - start)).ok_or(Error::TIMEOUT)?;
        let mut byte = [0]; // по байту: дальше в потоке идут уже кадры
        socket.receive_all(&mut byte, left)?;
        if byte[0] == b'\n' {
            return String::from_utf8(text).map_err(|_| Error::BAD_VALUE);
        }
        text.push(byte[0]);
    }
    Err(Error::TOO_BIG)
}

/// Познакомиться. `None` — компьютер кода не знает.
fn greet(socket: &Socket, update: &Service, what: &str) -> Result<Option<Talk>> {
    let Some(code) = known(update) else {
        say(socket, "error access from computers is closed; on the board run: update lan on\n")?;
        return Err(Error::STOPPED);
    };
    let ours = nonce()?;
    say(socket, &format!("vdac4-{what} 1\nnonce {ours}\n\n"))?;
    let answer = line(socket)?;
    let mut words = answer.split(' ');
    let (word, theirs, given) = (words.next(), words.next().unwrap_or(""), words.next().unwrap_or(""));
    let right = hex(&sign(&code, what, "open", &ours, theirs));
    if word != Some("open") || theirs.len() != 64 || !same(given.as_bytes(), right.as_bytes()) {
        os::sleep(Duration::from_secs(1)); // перебирать коды будет незачем
        say(socket, "error the code is wrong\n")?;
        return Ok(None);
    }
    say(socket, &format!("welcome {}\n", hex(&sign(&code, what, "welcome", &ours, theirs))))?;
    let way = |name: &str| Way::new(&code, what, name, &ours, theirs);
    Ok(Some(Talk { hears: way("to board"), speaks: way("from board"), code }))
}

/// Подпись данных общим кодом (RFC 2104). Ключ не длиннее 64 байтов.
fn hmac(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    let pad = |with: u8| {
        let mut block = [with; 64];
        block.iter_mut().zip(key).for_each(|(byte, key)| *byte ^= key);
        block
    };
    let (inner, outer) = (pad(0x36), pad(0x5C));
    let mut all: Vec<&[u8]> = [&inner[..]].into();
    all.extend(parts);
    sha256(&[&outer, &sha256(&all)])
}
/// Сравнить так, чтобы по времени ответа нельзя было угадать, сколько первых букв совпало.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |all, (x, y)| all | (x ^ y)) == 0
}
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
/// Случайное число, которого раньше не было.
fn nonce() -> Result<String> {
    let mut bytes = [0; 32];
    random(&mut bytes)?;
    Ok(hex(&bytes))
}

/// Что подписывают и из чего делают ключи: к кому пришли, назначение и оба числа.
fn sign(code: &str, what: &str, purpose: &str, ours: &str, theirs: &str) -> [u8; 32] {
    hmac(code.as_bytes(), &[format!("VDAC4 OS {what} {purpose}\n{ours}\n{theirs}\n").as_bytes()])
}

/// Одно направление разговора.
pub struct Way {
    cipher: [u8; 32],
    seal: [u8; 32],
    count: u64,
}
impl Way {
    fn new(code: &str, what: &str, name: &str, ours: &str, theirs: &str) -> Way {
        let key = |part: &str| sign(code, what, &format!("{name} {part}"), ours, theirs);
        Way { cipher: key("cipher"), seal: key("seal"), count: 0 }
    }
    fn mix(&self, text: &mut [u8]) {
        for (number, part) in text.chunks_mut(32).enumerate() {
            let noise = hmac(&self.cipher, &[&self.count.to_le_bytes(), &(number as u32).to_le_bytes()]);
            part.iter_mut().zip(noise).for_each(|(byte, noise)| *byte ^= noise);
        }
    }
    fn stamp(&self, head: &[u8], body: &[u8]) -> [u8; SEAL] {
        let whole = hmac(&self.seal, &[&self.count.to_le_bytes(), head, body]);
        *whole.first_chunk().unwrap_or(&[0; SEAL])
    }
    /// Готовый кадр: вид, длина, текст под шифром, печать.
    pub fn close(&mut self, kind: u8, text: &[u8]) -> Vec<u8> {
        let [low, high] = (text.len() as u16).to_le_bytes();
        let head = [kind, low, high];
        let mut body = text.to_vec();
        self.mix(&mut body);
        let stamp = self.stamp(&head, &body);
        self.count += 1;
        [&head[..], &body, &stamp].concat()
    }
    /// Снять печать и шифр. `false` — кадр не наш.
    fn open(&mut self, head: &[u8; 3], body: &mut [u8], stamp: &[u8]) -> bool {
        if !same(&self.stamp(head, body), stamp) {
            return false;
        }
        self.mix(body);
        self.count += 1;
        true
    }
    /// Принять один кадр: вид и текст.
    pub fn receive(&mut self, socket: &Socket) -> Result<(u8, Vec<u8>)> {
        let mut head = [0; 3];
        socket.receive_all(&mut head, SILENCE)?;
        let size = usize::from(u16::from_le_bytes([head[1], head[2]]));
        if size > FRAME {
            return Err(Error::TOO_BIG);
        }
        let mut body = vec![0; size + SEAL];
        socket.receive_all(&mut body, SILENCE)?;
        let (text, stamp) = body.split_at_mut(size);
        if !self.open(&head, text, stamp) {
            return Err(Error::DENIED);
        }
        body.truncate(size);
        Ok((head[0], body))
    }
}
