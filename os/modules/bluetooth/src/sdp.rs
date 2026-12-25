//! Описание услуг Classic (SDP, том 3, часть B): что умеет устройство и что умеем мы.
//!
//! Услуга — это запись: пары «номер свойства — значение». Значения бывают вложенными: список, в нём списки. Клавиатура так рассказывает,
//! какие на ней кнопки, а наушники — что умеют играть. Телефон, прежде чем показать нас в списке, спросит о том же у нас: [`answer`].
use crate::{
    fault::{Bytes, Done, Fault},
    host::Os,
    link::{Link, SDP},
};
use core::time::Duration;
use os::alloc::{vec, vec::Vec};

/// Номера услуг и протоколов из реестра Bluetooth.
pub const KEYS: u16 = 0x1124;
pub const SOUND_SOURCE: u16 = 0x110A;
pub const SOUND_SINK: u16 = 0x110B;
const REMOTE_TARGET: u16 = 0x110C;
const REMOTE: u16 = 0x110E;
const REMOTE_CONTROLLER: u16 = 0x110F;

/// Значение: его вид и содержимое. Виды: 1 — число, 3 — номер услуги, 4 — текст, 6 — список.
#[derive(Clone)]
pub struct Value(pub u8, pub Vec<u8>);

/// Прочесть одно значение. Вид — в старших пяти разрядах, в младших — как записана длина.
fn read(rest: &mut Bytes) -> Done<Value> {
    let head = rest.byte()?;
    let size = match head & 7 {
        0 if head >> 3 == 0 => 0,
        small @ 0..=4 => 1 << small,
        5 => rest.byte()?.into(),
        6 => rest.big()?.into(),
        _ => u32::from_be_bytes(rest.array()?) as usize,
    };
    Ok(Value(head >> 3, rest.take(size)?.into()))
}
/// Значения, записанные подряд. На непонятном месте чтение кончается.
pub fn values(bytes: &[u8]) -> Vec<Value> {
    let (mut rest, mut out) = (Bytes(bytes), Vec::new());
    while let Ok(value) = read(&mut rest) {
        out.push(value);
    }
    out
}
impl Value {
    pub fn inside(&self) -> Vec<Value> {
        if self.0 == 6 { values(&self.1) } else { Vec::new() }
    }
    /// Свойство записи.
    pub fn attribute(&self, number: u16) -> Option<Value> {
        self.inside().chunks(2).find(|pair| pair.len() == 2 && pair[0].1 == number.to_be_bytes()).map(|pair| pair[1].clone())
    }
    /// Номер услуги коротко. Длинный, не из реестра, — `None`.
    fn uuid(&self) -> Option<u32> {
        const TAIL: [u8; 12] = [0, 0, 0x10, 0, 0x80, 0, 0, 0x80, 0x5F, 0x9B, 0x34, 0xFB];
        match (self.0, &self.1[..]) {
            (3, &[a, b]) => Some(u32::from_be_bytes([0, 0, a, b])),
            (3, &[a, b, c, d]) => Some(u32::from_be_bytes([a, b, c, d])),
            (3, [a, b, c, d, tail @ ..]) if *tail == TAIL => Some(u32::from_be_bytes([*a, *b, *c, *d])),
            _ => None,
        }
    }
    /// Есть ли где-нибудь внутри этот номер услуги.
    pub fn mentions(&self, uuid: u32) -> bool {
        self.uuid() == Some(uuid) || self.inside().iter().any(|value| value.mentions(uuid))
    }
}

/// Спросить устройство об услуге. `all` — рассказать всё, иначе только какая она. Пустой ответ — такой услуги нет.
pub async fn ask(os: Os, link: &Link, service: u16, all: bool) -> Done<Vec<Value>> {
    let channel = link.open(os, SDP).await?;
    let (mut whole, mut more) = (Vec::new(), vec![0u8]);
    for order in 0..64u16 {
        let mut message = vec![0x06];
        message.extend_from_slice(&order.to_be_bytes());
        message.extend_from_slice(&[0, 0, 0x35, 3, 0x19]);
        message.extend_from_slice(&service.to_be_bytes());
        message.extend_from_slice(&[0x03, 0xC0, 0x35, 5, 0x0A, 0, if all { 0 } else { 1 }, if all { 0xFF } else { 0 }, if all { 0xFF } else { 1 }]);
        message.extend_from_slice(&more);
        message[4] = (message.len() - 5) as u8;
        channel.send(os, link, &message);
        let answer = channel.receive(link, Duration::from_secs(10)).await?;
        let mut rest = Bytes(&answer);
        if rest.byte()? != 0x07 || rest.big()? != order {
            return Err(Fault::Odd);
        }
        rest.take(2)?;
        let size = rest.big()?;
        whole.extend_from_slice(rest.take(size.into())?);
        more = rest.0.into(); // длинный ответ приходит кусками: пометка, с какого места продолжать
        if more.first().is_none_or(|&size| size == 0) {
            break;
        }
        if whole.len() > 16 * 1024 || more.len() > 17 {
            return Err(Fault::Odd);
        }
    }
    link.close_channel(os, &channel);
    Ok(values(&whole).first().map(Value::inside).unwrap_or_default())
}

// ---- Наши услуги ----

fn number(value: u16) -> Vec<u8> {
    let [high, low] = value.to_be_bytes();
    vec![0x09, high, low]
}
fn uuid(value: u16) -> Vec<u8> {
    let [high, low] = value.to_be_bytes();
    vec![0x19, high, low]
}
fn list(parts: &[Vec<u8>]) -> Vec<u8> {
    let body = parts.concat();
    let mut out = match body.len() {
        size @ 0..=0xFF => vec![0x35, size as u8],
        size => vec![0x36, (size >> 8) as u8, size as u8],
    };
    out.extend(body);
    out
}
/// Запись об услуге: по порядку номеров свойств, как велит стандарт.
fn record(number_of: u8, classes: &[u16], channel: u16, version: u16, profile: (u16, u16), abilities: u16) -> Vec<(u16, Vec<u8>)> {
    vec![
        (0x0000, vec![0x0A, 0, 1, 0, number_of]),
        (0x0001, list(&classes.iter().map(|&class| uuid(class)).collect::<Vec<_>>())),
        (0x0004, list(&[list(&[uuid(0x0100), number(channel)]), list(&[uuid(channel), number(version)])])), // L2CAP, а поверх — протокол
        (0x0005, list(&[uuid(0x1002)])),                                                                    // показывать всем, кто спросит
        (0x0009, list(&[list(&[uuid(profile.0), number(profile.1)])])),
        (0x0311, number(abilities)),
    ]
}
fn records() -> [Vec<(u16, Vec<u8>)>; 4] {
    const SOUND: (u16, u16) = (0x110D, 0x0103);
    const CONTROL: (u16, u16) = (REMOTE, 0x0105);
    [
        record(1, &[SOUND_SOURCE], 0x19, 0x0103, SOUND, 1),                // проигрыватель
        record(2, &[SOUND_SINK], 0x19, 0x0103, SOUND, 2),                  // колонка
        record(3, &[REMOTE_TARGET], 0x17, 0x0104, CONTROL, 3),             // нами можно управлять: и как проигрывателем, и как усилителем
        record(4, &[REMOTE, REMOTE_CONTROLLER], 0x17, 0x0104, CONTROL, 2), // и мы управляем громкостью
    ]
}

/// Ответить на вопрос о наших услугах.
pub fn answer(question: &[u8], mtu: usize) -> Vec<u8> {
    let order = [question.get(1).copied().unwrap_or(0), question.get(2).copied().unwrap_or(0)];
    let (code, body) = reply(question, mtu).unwrap_or_else(|why| (0x01, vec![0, why]));
    let mut out = vec![code, order[0], order[1], (body.len() >> 8) as u8, body.len() as u8];
    out.extend(body);
    out
}
fn reply(question: &[u8], mtu: usize) -> Result<(u8, Vec<u8>), u8> {
    const SYNTAX: u8 = 3;
    let odd = |_| SYNTAX;
    let mut rest = Bytes(question);
    let (code, _, size) = (rest.byte().map_err(odd)?, rest.big().map_err(odd)?, rest.big().map_err(odd)?);
    if usize::from(size) != rest.0.len() {
        return Err(4);
    }
    // Кого спрашивают: всех, у кого упомянуты эти номера услуг, или одного.
    let mut chosen: Vec<_> = records().into();
    if code == 0x04 {
        let handle: [u8; 4] = rest.array().map_err(odd)?;
        chosen.retain(|record| record[0].1[1..] == handle);
        if chosen.is_empty() {
            return Err(2);
        }
    } else {
        let wanted = read(&mut rest).map_err(odd)?;
        let wanted: Vec<_> = wanted.inside().iter().map(Value::uuid).collect();
        chosen.retain(|record| {
            let whole = Value(6, record.iter().flat_map(|one| one.1.iter().copied()).collect());
            !wanted.is_empty() && wanted.iter().all(|uuid| uuid.is_some_and(|uuid| whole.mentions(uuid)))
        });
    }
    let most = usize::from(rest.big().map_err(odd)?);
    if code == 0x02 {
        chosen.truncate(most);
        let count = chosen.len() as u8;
        let mut out = vec![0, count, 0, count];
        chosen.iter().for_each(|record| out.extend_from_slice(&record[0].1[1..]));
        out.push(0);
        return Ok((0x03, out));
    }
    if !matches!(code, 0x04 | 0x06) || most < 7 {
        return Err(SYNTAX);
    }
    let ids = read(&mut rest).map_err(odd)?.inside();
    let asked = |number: u16| {
        ids.iter().any(|id| match id.1[..] {
            [a, b] => u16::from_be_bytes([a, b]) == number,
            [a, b, c, d] => (u16::from_be_bytes([a, b])..=u16::from_be_bytes([c, d])).contains(&number),
            _ => false,
        })
    };
    let lists: Vec<_> = chosen
        .iter()
        .map(|record| list(&record.iter().filter(|one| asked(one.0)).flat_map(|one| [number(one.0), one.1.clone()]).collect::<Vec<_>>()))
        .collect();
    let whole = if code == 0x04 { lists.concat() } else { list(&lists) };
    // Не помещается — отдать кусок и пометку, с какого места продолжать.
    let from = match rest.0 {
        [0] => 0,
        &[2, high, low] => u16::from_be_bytes([high, low]).into(),
        _ => return Err(5),
    };
    let left = whole.get(from..).ok_or(5)?;
    let piece = &left[..left.len().min(most).min(mtu.max(48) - 10)];
    let mut out = Vec::from((piece.len() as u16).to_be_bytes());
    out.extend_from_slice(piece);
    if piece.len() == left.len() {
        out.push(0);
    } else {
        let [high, low] = ((from + piece.len()) as u16).to_be_bytes();
        out.extend([2, high, low]);
    }
    Ok((code + 1, out))
}
