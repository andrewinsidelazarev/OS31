//! Таблица величин устройства LE: прочесть её, читать и писать величины, получать их при переменах (ATT и GATT, том 3, части F и G).
//!
//! В таблице всё пронумеровано: разделы (service), в них величины (characteristic), у величин — пояснения (descriptor). Смысл каждой
//! строки говорит длинное число, UUID; у известных всем смыслов есть короткое, в два байта.
use crate::{
    fault::{Bytes, Done, Fault},
    host::Os,
    link::{Inbox, Link},
    run::{stir, until, within},
};
use core::{
    cell::{Cell, RefCell},
    time::Duration,
};
use os::{
    abi::*,
    alloc::{rc::Rc, vec, vec::Vec},
};

/// Младший байт — первый.
pub type Uuid = [u8; 16];
/// Длинное из короткого: 0000xxxx-0000-1000-8000-00805F9B34FB.
pub const fn long(short: u16) -> Uuid {
    let [low, high] = short.to_le_bytes();
    [0xFB, 0x34, 0x9B, 0x5F, 0x80, 0, 0, 0x80, 0, 0x10, 0, 0, low, high, 0, 0]
}
fn uuid(bytes: &[u8]) -> Done<Uuid> {
    match *bytes {
        [low, high] => Ok(long(u16::from_le_bytes([low, high]))),
        _ => bytes.try_into().map_err(|_| Fault::Odd),
    }
}
pub const HID_SERVICE: Uuid = long(0x1812);

/// Величина.
#[derive(Clone, Copy)]
pub struct Value {
    pub service: Uuid,
    /// Первая строка её раздела: разделов с одинаковым смыслом бывает несколько.
    pub first: u16,
    pub uuid: Uuid,
    /// Номер её строки и последней строки с пояснениями к ней.
    pub number: u16,
    pub end: u16,
    pub abilities: u8,
}

#[derive(Default)]
pub struct Att {
    flying: Cell<Option<(u32, u8)>>,
    answer: RefCell<Option<(u32, Done<Vec<u8>>)>>,
    count: Cell<u32>,
    mtu: Cell<u16>,
    pub table: RefCell<Option<Rc<Vec<Value>>>>,
    /// Номера величин, в которых приходят нажатия, и сами они: номер, байты.
    pub reports: RefCell<Vec<u16>>,
    pub news: Inbox,
}

const OUR_MTU: u16 = 512;
const VALUES: usize = 256;

impl Att {
    fn mtu(&self) -> usize {
        self.mtu.get().max(23).into()
    }
    pub fn receive(&self, os: Os, link: &Rc<Link>, data: &[u8]) {
        let Some((&code, body)) = data.split_first() else { return };
        match code {
            0x01 => {
                if let &[asked, _, _, why] = body {
                    self.answered(asked, Err(Fault::Value(why)));
                }
            }
            0x03 | 0x05 | 0x07 | 0x09 | 0x0B | 0x0D | 0x0F | 0x11 | 0x13 | 0x17 | 0x19 => self.answered(code - 1, Ok(body.into())),
            0x1B | 0x1D => {
                if code == 0x1D {
                    link.send(os, 4, &[0x1E]); // «получили»
                }
                let Some((number, value)) = body.split_first_chunk() else { return };
                let number = u16::from_le_bytes(*number);
                if !self.reports.borrow().contains(&number) {
                    os.guests.value(link, number, value);
                } else if link.secure.get() {
                    self.news.push(body); // нажатие без шифрования мог прислать кто угодно
                }
            }
            // Своей таблицы у нас нет: устройству, которое спросило, отвечаем «не найдено».
            0x02 => link.send(os, 4, &[0x03, OUR_MTU as u8, (OUR_MTU >> 8) as u8]),
            _ if code & 0x41 == 0 && code != 0x1E => {
                let number = if body.len() >= 2 && code != 0x18 { [body[0], body[1]] } else { [0, 0] };
                link.send(os, 4, &[0x01, code, number[0], number[1], 0x0A]);
            }
            _ => {}
        }
    }
    fn answered(&self, code: u8, done: Done<Vec<u8>>) {
        if let Some((number, _)) = self.flying.get().filter(|flying| flying.1 == code) {
            self.flying.set(None);
            self.answer.replace(Some((number, done)));
            stir();
        }
    }
    async fn ask(&self, os: Os, link: &Link, message: Vec<u8>) -> Done<Vec<u8>> {
        let turn = until(|| {
            self.flying.get().is_none().then(|| {
                let number = self.count.get().wrapping_add(1);
                self.count.set(number);
                self.flying.set(Some((number, message[0])));
                Ok(number)
            })
        });
        let number = link.during(turn).await?;
        link.send(os, 4, &message);
        let answer = until(|| self.answer.borrow_mut().take_if(|answer| answer.0 == number).map(|answer| answer.1));
        let done = link.during(within(Duration::from_secs(30), answer)).await;
        if done == Err(Fault::Timeout) {
            link.hang_up(os); // так велит стандарт: дальше спрашивать нельзя, ответ может прийти не на тот вопрос
        }
        done
    }
}

fn message(code: u8, numbers: &[u16], data: &[u8]) -> Vec<u8> {
    let mut out = vec![code];
    out.extend(numbers.iter().flat_map(|number| number.to_le_bytes()));
    out.extend_from_slice(data);
    out
}

impl Link {
    /// Пройти по таблице от `first` до `last`: на каждый вопрос устройство отвечает несколькими строками. `row` возвращает номер, на
    /// котором строка кончилась.
    async fn walk(&self, os: Os, code: u8, kind: &[u8], first: u16, last: u16, mut row: impl FnMut(&mut Bytes, usize) -> Done<u16>) -> Done {
        let mut next = first;
        for _ in 0..1000 {
            let answer = match self.att.ask(os, self, message(code, &[next, last], kind)).await {
                Err(Fault::Value(0x0A)) => return Ok(()), // дальше ничего нет
                other => other?,
            };
            let mut rest = Bytes(&answer);
            let size = usize::from(rest.byte()?);
            let mut end = next;
            while !rest.0.is_empty() {
                let before = rest.0.len();
                end = row(&mut rest, size)?;
                if end < next || rest.0.len() == before {
                    return Err(Fault::Odd); // пошёл назад: так можно ходить вечно
                }
            }
            if end >= last {
                return Ok(());
            }
            next = end + 1;
        }
        Err(Fault::Odd)
    }

    /// Вся таблица величин. Читается один раз за связь.
    pub async fn table(&self, os: Os) -> Done<Rc<Vec<Value>>> {
        if let Some(table) = self.att.table.borrow().clone() {
            return Ok(table);
        }
        if self.att.mtu.get() == 0 {
            // Договориться о длинных сообщениях. Не умеет — останутся короткие, по 23 байта.
            let theirs = match self.att.ask(os, self, message(0x02, &[OUR_MTU], &[])).await {
                Ok(answer) => Bytes(&answer).word()?,
                Err(Fault::Value(_)) => 23,
                Err(why) => return Err(why),
            };
            self.att.mtu.set(theirs.clamp(23, OUR_MTU));
        }
        let mut services = Vec::<(Uuid, u16, u16)>::new();
        self.walk(os, 0x10, &[0x00, 0x28], 1, 0xFFFF, |rest, size| {
            let mut row = Bytes(rest.take(size)?);
            let (first, last) = (row.word()?, row.word()?);
            if services.len() < 64 {
                services.push((uuid(row.0)?, first, last));
            }
            Ok(last)
        })
        .await?;
        let mut table = Vec::<Value>::new();
        for (service, first, last) in services {
            let start = table.len();
            self.walk(os, 0x08, &[0x03, 0x28], first, last, |rest, size| {
                let mut row = Bytes(rest.take(size)?);
                let (line, abilities, number) = (row.word()?, row.byte()?, row.word()?);
                if let Some(before) = table.get_mut(start..).and_then(|list| list.last_mut()) {
                    before.end = line.saturating_sub(1);
                }
                if table.len() < VALUES {
                    table.push(Value { service, first, uuid: uuid(row.0)?, number, end: last, abilities });
                }
                Ok(line)
            })
            .await?;
        }
        let table = Rc::new(table);
        self.att.table.replace(Some(table.clone()));
        Ok(table)
    }
    /// Пояснения к величине: номер строки и короткий UUID.
    pub async fn notes(&self, os: Os, value: &Value) -> Done<Vec<(u16, u16)>> {
        let mut found = Vec::new();
        if value.number < value.end {
            self.walk(os, 0x04, &[], value.number + 1, value.end, |rest, size| {
                let number = rest.word()?;
                if size == 1 {
                    found.push((number, rest.word()?));
                } else {
                    rest.take(16)?;
                }
                Ok(number)
            })
            .await?;
        }
        Ok(found)
    }

    pub async fn read(&self, os: Os, number: u16) -> Done<Vec<u8>> {
        let mut whole = self.att.ask(os, self, message(0x0A, &[number], &[])).await?;
        // Ответ занял всё место — значит, это может быть только начало.
        let full = self.att.mtu() - 1;
        let mut part = whole.len();
        while part == full && whole.len() < 4096 {
            match self.att.ask(os, self, message(0x0C, &[number, whole.len() as u16], &[])).await {
                Ok(more) => {
                    part = more.len();
                    whole.extend(more);
                }
                Err(Fault::Value(0x07 | 0x0B)) => break, // «дальше ничего нет», «это не длинная величина»
                Err(why) => return Err(why),
            }
        }
        Ok(whole)
    }
    /// Записать. `fast` — не ждать подтверждения.
    pub async fn write(&self, os: Os, number: u16, data: &[u8], fast: bool) -> Done {
        if data.len() > self.att.mtu() - 3 {
            return Err(Fault::System(os::Error::TOO_BIG));
        }
        if fast {
            self.send(os, 4, &message(0x52, &[number], data));
            return Ok(());
        }
        self.att.ask(os, self, message(0x12, &[number], data)).await.map(drop)
    }
    /// Попросить устройство присылать величину при переменах. Возвращает номер строки, куда записана просьба.
    pub async fn follow(&self, os: Os, value: &Value, on: bool) -> Done<u16> {
        if u32::from(value.abilities) & BLUETOOTH_CAN_FOLLOW == 0 {
            return Err(Fault::Value(0x06));
        }
        let note = self.notes(os, value).await?.iter().find(|note| note.1 == 0x2902).ok_or(Fault::Value(0x0A))?.0;
        self.write(
            os,
            note,
            &[
                if !on {
                    0
                } else if value.abilities & 0x10 != 0 {
                    1
                } else {
                    2
                },
                0,
            ],
            false,
        )
        .await?;
        Ok(note)
    }
}
