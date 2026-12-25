//! Программы, которым нужны данные устройств: кто слушает объявления, кто соединён и что ещё не забрал.
use crate::{
    fault::{Done, Fault},
    gatt::{HID_SERVICE, Value},
    host::Os,
    known::Secret,
    link::{Link, Peer},
    run::{after, now, within},
    seek, smp,
};
use core::{
    cell::{Cell, RefCell},
    time::Duration,
};
use os::{
    Error, Request, Result, Sender,
    abi::*,
    alloc::{collections::VecDeque, rc::Rc, vec::Vec},
};

enum What {
    /// Объявления: чьи и до какого времени слушать без перерыва.
    Adverts { by: u32, sample: Vec<u8>, urgent: u64 },
    /// Связь и величины, которые программе видны. `followed` — какие она просила присылать.
    Link { link: Rc<Link>, values: Vec<Value>, followed: RefCell<Vec<u16>> },
}
struct Guest {
    number: u32,
    client: u32,
    process: u32,
    port: Option<Sender>,
    what: What,
    queue: RefCell<VecDeque<Vec<u8>>>,
    lost: Cell<u32>,
}

#[derive(Default)]
pub struct Guests {
    list: RefCell<Vec<Rc<Guest>>>,
    count: Cell<u32>,
    /// Просьбы, которые сейчас выполняются: чьи.
    busy: RefCell<Vec<u32>>,
}

/// Столько мест всего и у одной программы: одна не должна занять все.
const LISTENERS: (usize, usize) = (24, 4);
const LINKS: (usize, usize) = (3, 2); // из шести соединений LE три остаются мышам и клавиатурам
const ORDERS: (usize, usize) = (24, 6);
const QUEUE: usize = 64;

impl Guest {
    fn put(&self, peer: Peer, signal: i8, value: u16, data: &[u8]) {
        let mut queue = self.queue.borrow_mut();
        if queue.len() == QUEUE {
            queue.pop_front(); // не забирают: старое уже никому не нужно
            self.lost.set(self.lost.get() + 1);
        }
        let mut record = Vec::with_capacity(16 + data.len());
        record.extend_from_slice(&peer.address);
        record.extend_from_slice(&[peer.kind, signal as u8]);
        record.extend_from_slice(&((now() / 1000) as u32).to_le_bytes());
        record.extend_from_slice(&value.to_le_bytes());
        record.extend_from_slice(&(data.len() as u16).to_le_bytes());
        record.extend_from_slice(data);
        record.resize(record.len().next_multiple_of(4), 0);
        queue.push_back(record);
        if queue.len() == 1 {
            self.tell(0);
        }
    }
    fn tell(&self, over: u32) {
        if let Some(port) = &self.port {
            let _ = port.post(BLUETOOTH_HEARD, [self.number, over, 0, 0]);
        }
    }
    fn wants(&self, os: Os, peer: Peer, data: &[u8]) -> bool {
        let What::Adverts { by, sample, .. } = &self.what else { return false };
        match *by {
            BLUETOOTH_BY_ALL => true,
            BLUETOOTH_BY_ADDRESS => {
                Peer::parse(sample) == Some(peer) || Peer::parse(sample).and_then(|peer| os.known.find(peer)).is_some_and(|device| device.is(peer))
            }
            BLUETOOTH_BY_NAME => os.heard.borrow().iter().any(|seen| seen.peer == peer && seen.name.as_bytes().starts_with(sample)),
            BLUETOOTH_BY_SERVICE => seek::parts(data).any(|(kind, body)| match kind {
                0x16 => body.starts_with(sample),
                2 | 3 => body.chunks(2).any(|one| one == sample),
                _ => false,
            }),
            _ => seek::parts(data).any(|(kind, body)| kind == 0xFF && body.starts_with(sample)),
        }
    }
}

impl Guests {
    fn add(&self, client: u32, process: u32, port: Option<Sender>, what: What) -> u32 {
        let number = self.count.get() % 0x7FFF_FFFF + 1;
        self.count.set(number);
        self.list.borrow_mut().push(Rc::new(Guest { number, client, process, port, what, queue: RefCell::default(), lost: Cell::new(0) }));
        number
    }
    fn find(&self, client: u32, number: u32) -> Result<Rc<Guest>> {
        self.list.borrow().iter().find(|guest| guest.client == client && guest.number == number).cloned().ok_or(Error::BAD_HANDLE)
    }
    fn links(&self, process: Option<u32>) -> usize {
        self.list.borrow().iter().filter(|guest| matches!(guest.what, What::Link { .. }) && process.is_none_or(|process| guest.process == process)).count()
    }
    pub fn listening(&self) -> bool {
        self.list.borrow().iter().any(|guest| matches!(guest.what, What::Adverts { .. }))
    }
    /// Кто-то просил первые секунды слушать без перерыва.
    pub fn urgent(&self) -> bool {
        self.list.borrow().iter().any(|guest| matches!(guest.what, What::Adverts { urgent, .. } if urgent > now()))
    }
    pub fn uses(&self, link: &Rc<Link>) -> bool {
        self.list.borrow().iter().any(|guest| matches!(&guest.what, What::Link { link: other, .. } if Rc::ptr_eq(link, other)))
    }

    // ---- Что пришло из эфира ----

    pub fn advert(&self, os: Os, peer: Peer, signal: i8, data: &[u8]) {
        let list = self.list.borrow();
        list.iter().filter(|guest| guest.wants(os, peer, data)).for_each(|guest| guest.put(peer, signal, 0, data));
    }
    pub fn value(&self, link: &Rc<Link>, number: u16, data: &[u8]) {
        for guest in self.list.borrow().iter() {
            if let What::Link { link: mine, followed, .. } = &guest.what
                && Rc::ptr_eq(link, mine)
                && followed.borrow().contains(&number)
            {
                guest.put(link.peer, 127, number, data);
            }
        }
    }
    pub fn closed(&self, link: &Link) {
        for guest in self.list.borrow().iter() {
            if let What::Link { link: mine, .. } = &guest.what
                && core::ptr::eq(link, &**mine)
            {
                guest.tell(1);
            }
        }
    }

    // ---- Просьбы программ ----

    pub fn listen(&self, mut request: Request, sample: &[u8]) -> Result {
        let [by, seconds, ..] = request.arg();
        let good = match by {
            BLUETOOTH_BY_ALL => sample.is_empty(),
            BLUETOOTH_BY_ADDRESS => Peer::parse(sample).is_some(),
            BLUETOOTH_BY_NAME => (1..64).contains(&sample.len()),
            BLUETOOTH_BY_SERVICE | BLUETOOTH_BY_COMPANY => sample.len() == 2,
            _ => false,
        };
        if !good || seconds > 30 {
            return request.refuse(Error::BAD_VALUE);
        }
        let (all, mine) = {
            let list = self.list.borrow();
            let adverts = list.iter().filter(|guest| matches!(guest.what, What::Adverts { .. }));
            (adverts.clone().count(), adverts.filter(|guest| guest.process == request.process()).count())
        };
        if all >= LISTENERS.0 || mine >= LISTENERS.1 {
            return request.refuse(Error::FULL);
        }
        let port = request.take_sender();
        let what = What::Adverts { by, sample: sample.into(), urgent: if seconds == 0 { 0 } else { after(Duration::from_secs(seconds.into())) } };
        let number = self.add(request.client(), request.process(), port, what);
        request.reply(0, [number, 0, 0, 0], &[])
    }
    pub fn take(&self, request: Request) -> Result {
        let guest = match self.find(request.client(), request.arg()[0]) {
            Ok(guest) => guest,
            Err(why) => return request.refuse(why),
        };
        let mut queue = guest.queue.borrow_mut();
        let (mut data, mut count) = (Vec::new(), 0);
        while let Some(record) = queue.front().filter(|record| data.len() + record.len() <= request.out_size()) {
            data.extend_from_slice(record);
            count += 1;
            queue.pop_front();
        }
        if count == 0 && !queue.is_empty() {
            return request.refuse(Error::TOO_BIG);
        }
        if count == 0 && matches!(&guest.what, What::Link { link, .. } if link.closed.get().is_some()) {
            return request.refuse(Error::STOPPED);
        }
        request.reply(0, [count, guest.lost.take(), 0, 0], &data)
    }
    pub fn close(&self, os: Os, request: Request) -> Result {
        let number = request.arg()[0];
        match self.find(request.client(), number) {
            Ok(_) => {
                self.leave(os, |guest| guest.number == number);
                request.reply(0, [0; 4], &[])
            }
            Err(why) => request.refuse(why),
        }
    }
    /// Клиента больше нет.
    pub fn forget(&self, os: Os, client: u32) {
        self.leave(os, |guest| guest.client == client);
    }
    fn leave(&self, os: Os, who: impl Fn(&Guest) -> bool) {
        let gone: Vec<Rc<Guest>> = self.list.borrow_mut().extract_if(.., |guest| who(guest)).collect();
        for guest in gone {
            if let What::Link { link, .. } = &guest.what {
                self.release(os, link);
            }
        }
    }
    /// Связь этой программе больше не нужна. Нужна ли она ещё кому-то?
    fn release(&self, os: Os, link: &Rc<Link>) {
        let keyboard = os.known.list.borrow().iter().any(|device| device.link.borrow().as_ref().is_some_and(|other| Rc::ptr_eq(other, link)));
        if !keyboard && !self.uses(link) {
            link.hang_up(os);
        }
    }

    pub fn values(&self, request: Request) -> Result {
        let [number, start, ..] = request.arg();
        let guest = match self.find(request.client(), number) {
            Ok(guest) => guest,
            Err(why) => return request.refuse(why),
        };
        let What::Link { values, .. } = &guest.what else { return request.refuse(Error::BAD_HANDLE) };
        let mut data = Vec::new();
        for value in values.iter().skip(start as usize).take(request.out_size() / size_of::<bluetooth_value>()) {
            data.extend_from_slice(&value.uuid);
            data.extend_from_slice(&value.service);
            data.extend_from_slice(&value.number.to_le_bytes());
            data.extend_from_slice(&u16::from(value.abilities).to_le_bytes());
        }
        request.reply(0, [values.len() as u32, 0, 0, 0], &data)
    }

    /// Выполнить просьбу, на которую устройство ответит не сразу.
    fn work(&self, os: Os, request: Request, work: impl AsyncFnOnce(&Request, Option<Sender>) -> Done<([u32; 4], Vec<u8>)> + 'static) -> Result {
        let process = request.process();
        let mut busy = self.busy.borrow_mut();
        if busy.len() >= ORDERS.0 || busy.iter().filter(|&&other| other == process).count() >= ORDERS.1 {
            return request.refuse(Error::FULL);
        }
        busy.push(process);
        os.tasks.add(async move {
            let mut request = request;
            let port = request.take_sender();
            let done = work(&request, port).await;
            let _ = match done {
                Ok((ret, data)) => request.reply(0, ret, &data),
                Err(why) => request.refuse(why.error()),
            };
            let mut busy = os.guests.busy.borrow_mut();
            if let Some(at) = busy.iter().position(|&other| other == process) {
                busy.swap_remove(at);
            }
        });
        Ok(())
    }

    pub fn open(&self, os: Os, request: Request, data: &[u8]) -> Result {
        let Some(peer) = Peer::parse(data) else { return request.refuse(Error::BAD_VALUE) };
        if !peer.le() {
            return request.refuse(Error::NO_OPERATION); // таблица величин есть только у LE
        }
        self.work(os, request, async move |request, port| {
            let (client, process) = (request.client(), request.process());
            let room = || if os.guests.links(None) >= LINKS.0 || os.guests.links(Some(process)) >= LINKS.1 { Err(Fault::System(Error::FULL)) } else { Ok(()) };
            room()?;
            let link = within(Duration::from_secs(20), attach(os, peer)).await?;
            let ready = async {
                let table = link.table(os).await?;
                room()?;
                if request.given_up() {
                    return Err(Fault::Gone);
                }
                Ok(table)
            };
            let table = match link.during(within(Duration::from_secs(20), ready)).await {
                Ok(table) => table,
                Err(why) => {
                    os.guests.release(os, &link);
                    return Err(why);
                }
            };
            // Величины клавиатуры и мыши — не для программ: по ним можно узнать, что набирает человек.
            let values: Vec<Value> = table.iter().filter(|value| value.service != HID_SERVICE).copied().collect();
            let count = values.len() as u32;
            let number = os.guests.add(client, process, port, What::Link { link, values, followed: RefCell::default() });
            Ok(([number, count, 0, 0], Vec::new()))
        })
    }
    /// Прочесть, записать или попросить присылать величину.
    pub fn touch(&self, os: Os, request: Request, data: &[u8]) -> Result {
        let ([number, which, how, _], code) = (request.arg(), request.code());
        let guest = match self.find(request.client(), number) {
            Ok(guest) => guest,
            Err(why) => return request.refuse(why),
        };
        let What::Link { values, .. } = &guest.what else { return request.refuse(Error::BAD_HANDLE) };
        let Some(value) = values.iter().find(|value| u32::from(value.number) == which).copied() else { return request.refuse(Error::NOT_FOUND) };
        let data = Vec::from(data);
        self.work(os, request, async move |_, _| {
            let What::Link { link, followed, .. } = &guest.what else { return Err(Fault::Odd) };
            let done = match code {
                BLUETOOTH_READ => link.read(os, value.number).await?,
                BLUETOOTH_WRITE => link.write(os, value.number, &data, how & 1 != 0).await.map(|()| Vec::new())?,
                _ => {
                    // Отписывать устройство можно, только если величина больше никому не нужна.
                    followed.borrow_mut().retain(|&other| other != value.number);
                    let list: Vec<Rc<Guest>> = os.guests.list.borrow().clone();
                    let others = list.iter().any(|guest| matches!(&guest.what, What::Link { link: other, followed, .. } if Rc::ptr_eq(link, other) && followed.borrow().contains(&value.number)));
                    if how & 1 != 0 {
                        followed.borrow_mut().push(value.number);
                    }
                    let mine = link.att.reports.borrow().contains(&value.number); // заряд батареи клавиатуры служба читает сама
                    if !others && !mine {
                        link.follow(os, &value, how & 1 != 0).await?;
                    }
                    Vec::new()
                }
            };
            Ok(([0; 4], done))
        })
    }
}

/// Связь с устройством для программы: та, что уже есть, или новая.
async fn attach(os: Os, peer: Peer) -> Done<Rc<Link>> {
    let device = os.known.find(peer);
    let mine = |other: Peer| other == peer || device.as_ref().is_some_and(|device| device.is(other));
    let ready = os.hci.links.borrow().iter().find(|link| link.le && link.closed.get().is_none() && mine(link.peer)).cloned();
    let link = match ready {
        Some(link) => link,
        None => {
            // Адрес, под которым устройство слышно сейчас: у некоторых он меняется каждые четверть часа.
            let last = os.heard.borrow().iter().filter(|seen| mine(seen.peer)).max_by_key(|seen| seen.time).map_or(peer, |seen| seen.peer);
            seek::connect(os, last, Duration::from_secs(15), false).await?
        }
    };
    if let Some(device) = &device
        && let Secret::Le(key) = &device.secret
        && !link.secure.get()
        && let Err(why) = smp::encrypt(os, &link, &key.key, &key.mark).await
    {
        os.guests.release(os, &link);
        return Err(why);
    }
    Ok(link)
}
