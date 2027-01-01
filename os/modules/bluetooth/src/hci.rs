//! Разговор с контроллером через драйвер hci: приказы по одному, пакеты — сколько у него есть места.
//!
//! Слово «контроллер» здесь — радио Bluetooth со своим процессором, внутри микросхемы. Сообщения — по стандарту, том 4, часть E.
use crate::{
    fault::{Bytes, Done, Fault},
    link::Link,
    run::{stir, until, within},
};
use core::{
    cell::{Cell, RefCell},
    time::Duration,
};
use os::{
    Call, Error, Port, Service,
    abi::*,
    alloc::{rc::Rc, vec, vec::Vec},
};

/// Сколько места под пакеты данных у контроллера: длина пакета, сколько их помещается, сколько уже там.
#[derive(Clone, Copy, Default)]
struct Room {
    size: u16,
    count: u16,
    inside: u16,
}

pub struct Hci {
    chip: RefCell<Option<Service>>,
    pub port: Port,
    state: Cell<u32>,
    /// Приказ, на который ещё нет ответа: его номер по счёту и код.
    flying: Cell<Option<(u32, u16)>>,
    answer: RefCell<Option<(u32, Done<Vec<u8>>)>>,
    count: Cell<u32>,
    /// Место для пакетов: Classic и LE.
    rooms: [Cell<Room>; 2],
    /// Пачка для драйвера.
    batch: RefCell<Vec<u8>>,
    buffer: RefCell<Vec<u8>>,
    pub links: RefCell<Vec<Rc<Link>>>,
}

impl Hci {
    pub fn new() -> os::Result<Hci> {
        Ok(Hci {
            chip: RefCell::new(None),
            port: Port::new()?,
            state: Cell::new(HCI_OFF),
            flying: Cell::new(None),
            answer: RefCell::new(None),
            count: Cell::new(0),
            rooms: Default::default(),
            batch: RefCell::new(Vec::new()),
            buffer: RefCell::new(vec![0; HCI_BATCH as usize]),
            links: RefCell::new(Vec::new()),
        })
    }
    pub fn state(&self) -> u32 {
        self.state.get()
    }

    // ---- Включение ----

    /// Включить с чистого листа. О готовности скажет событие.
    pub fn open(&self) -> os::Result {
        let mut chip = self.chip.borrow_mut();
        let service = match chip.take() {
            Some(service) => service,
            None => Service::open("hci.chip")?,
        };
        self.reset(HCI_STARTING);
        let watch = || service.call(Call::new(HCI_WATCH).events_to(&self.port));
        let done = watch().or_else(|why| if why == Error::RESTARTED { watch() } else { Err(why) });
        *chip = Some(service);
        done.map(drop)
    }
    /// Выключить: без хозяина драйвер отдаёт память и освобождает эфир.
    pub fn close(&self) {
        self.reset(HCI_OFF);
        *self.chip.borrow_mut() = None;
    }
    /// Драйвер сообщил о перемене.
    pub fn changed(&self, state: u32) {
        if state != HCI_READY {
            self.reset(state);
        } else if self.state.get() == HCI_STARTING {
            self.state.set(state);
        }
        stir();
    }
    /// Всё, что было с прежним контроллером, кончилось.
    pub fn reset(&self, state: u32) {
        self.state.set(state);
        self.flying.set(None);
        self.answer.replace(None);
        self.batch.borrow_mut().clear();
        self.rooms.iter().for_each(|room| room.set(Room::default()));
        for link in self.links.take() {
            link.closed.set(Some(0x16));
        }
        stir();
    }

    /// По эфиру пошла музыка или кончилась: библиотека, которая делит радио с Wi-Fi, сама этого не видит.
    pub fn sound(&self, on: bool) {
        if let Some(chip) = self.chip.borrow().as_ref() {
            let _ = chip.call(Call::new(HCI_SOUND).args([on.into(), 0, 0, 0])); // старый драйвер этого не умеет — играем и так
        }
    }

    // ---- Приказы ----

    /// Послать приказ и дождаться ответа: того, что в нём после слова «получилось».
    pub async fn ask(&self, code: u16, data: &[u8]) -> Done<Vec<u8>> {
        let turn = until(|| {
            if self.state.get() != HCI_READY {
                return Some(Err(Fault::Gone));
            }
            self.flying.get().is_none().then(|| {
                let number = self.count.get().wrapping_add(1);
                self.count.set(number);
                self.flying.set(Some((number, code)));
                Ok(number)
            })
        });
        let number = turn.await?;
        let mut message = vec![HCI_COMMAND as u8, code as u8, (code >> 8) as u8, data.len() as u8];
        message.extend_from_slice(data);
        self.push(&message);
        let answer = until(|| {
            if self.state.get() != HCI_READY {
                return Some(Err(Fault::Gone));
            }
            self.answer.borrow_mut().take_if(|answer| answer.0 == number).map(|answer| answer.1)
        });
        let done = within(Duration::from_secs(5), answer).await;
        if done == Err(Fault::Timeout) {
            os::error!("the controller did not answer command {code:#06x}");
            self.changed(HCI_BROKEN);
        }
        done
    }
    /// Контроллер ответил на приказ.
    pub fn answered(&self, code: u16, done: Done<Vec<u8>>) {
        if let Some((number, _)) = self.flying.get().filter(|flying| flying.1 == code) {
            self.flying.set(None);
            self.answer.replace(Some((number, done)));
            stir();
        }
    }

    // ---- Место в контроллере ----

    /// Контроллер назвал, сколько пакетов и какой длины в него входит. LE без своего места пользуется общим.
    pub fn set_room(&self, le: bool, size: u16, count: u16) {
        self.rooms[usize::from(le)].set(Room { size, count, inside: 0 });
    }
    fn room(&self, le: bool) -> &Cell<Room> {
        &self.rooms[usize::from(le && self.rooms[1].get().count != 0)]
    }
    pub fn packet_size(&self, le: bool) -> usize {
        usize::from(self.room(le).get().size).max(27) // меньше стандарт не разрешает
    }
    /// Из контроллера ушло в эфир `count` пакетов этой связи.
    pub fn sent(&self, link: &Link, count: u16) {
        let count = count.min(link.inside.get());
        link.inside.set(link.inside.get() - count);
        let room = self.room(link.le);
        room.set(Room { inside: room.get().inside.saturating_sub(count), ..room.get() });
    }

    // ---- Обмен с драйвером ----

    fn push(&self, message: &[u8]) {
        let mut batch = self.batch.borrow_mut();
        batch.extend_from_slice(&(message.len() as u16).to_le_bytes());
        batch.extend_from_slice(message);
        let end = batch.len().next_multiple_of(4);
        batch.resize(end, 0);
    }
    /// Отдать драйверу всё, что накопилось и помещается.
    pub fn flush(&self) {
        loop {
            // По одному пакету от каждой связи по кругу: одна разговорчивая не должна занять всё место.
            loop {
                let mut moved = false;
                for link in self.links.borrow().iter() {
                    let room = self.room(link.le);
                    if room.get().inside >= room.get().count || self.batch.borrow().len() + HCI_RECORD as usize > HCI_BATCH as usize {
                        continue;
                    }
                    let Some(packet) = link.out.borrow_mut().pop_front() else { continue };
                    room.set(Room { inside: room.get().inside + 1, ..room.get() });
                    link.inside.set(link.inside.get() + 1);
                    self.push(&packet);
                    moved = true;
                }
                if !moved {
                    break;
                }
            }
            let batch = self.batch.take();
            let chip = self.chip.borrow();
            let Some(chip) = chip.as_ref().filter(|_| !batch.is_empty()) else { return };
            if let Err(why) = chip.call(Call::new(HCI_SEND).send(&batch)) {
                os::error!("the adapter took no message: {why}");
                self.reset(HCI_BROKEN);
                return;
            }
        }
    }
    /// Забрать у драйвера всё принятое.
    pub fn take(&self, mut each: impl FnMut(&[u8])) {
        let mut buffer = self.buffer.borrow_mut();
        loop {
            let answer = match self.chip.borrow().as_ref() {
                Some(chip) => chip.call(Call::new(HCI_TAKE).receive(&mut buffer)),
                None => return,
            };
            let Ok(answer) = answer else { return self.reset(HCI_BROKEN) };
            let mut rest = Bytes(&buffer[..answer.size]);
            for _ in 0..answer.ret[0] {
                let Ok(message) = rest.word().and_then(|size| rest.take(size.into())) else { break };
                each(message);
                let _ = rest.take((message.len() + 2).next_multiple_of(4) - message.len() - 2);
            }
            if answer.ret[0] == 0 {
                return;
            }
        }
    }
}
