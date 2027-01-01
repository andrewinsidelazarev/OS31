//! Середина службы: всё общее состояние и раздача событий контроллера тем, кто их ждёт.
use crate::{
    air, av, door,
    fault::{Bytes, Done, Fault, name},
    guests::Guests,
    hci::Hci,
    hidp, hogp,
    known::{Device, Known, Secret},
    link::{AVDTP, HID_CONTROL, Link, Peer},
    pair::{self, Pairing},
    run::{Tasks, after, now, passed, pause, race, stir, unless, until, within},
    seek::{self, Seen, Wish},
    sink::Sink,
    smp,
    speaker::Speaker,
};
use core::{
    cell::{Cell, RefCell},
    pin::Pin,
    time::Duration,
};
use os::{
    Error, Result, Sender,
    abi::*,
    alloc::{boxed::Box, collections::VecDeque, rc::Rc, string::String, vec, vec::Vec},
};

/// Приказы контроллеру: наше имя и ответ на поиск.
const NAME: u16 = 0x0C13;
const ABOUT: u16 = 0x0C52;

/// Служба одна и живёт до конца процесса.
pub type Os = &'static Host;

pub struct Host {
    pub hci: Hci,
    pub tasks: Tasks,
    pub sink: Sink,
    pub speaker: Speaker,
    pub known: Known,
    pub guests: Guests,
    /// Свой адрес.
    pub address: Cell<[u8; 6]>,
    /// `BLUETOOTH_OFF` и так далее; и чего хочет человек.
    pub phase: Cell<u32>,
    wanted: Cell<bool>,
    /// До какого времени другие видят нас в своём поиске.
    visible: Cell<u64>,
    /// Кого из устройств Classic сейчас зовём.
    pub paging: Cell<Option<Peer>>,
    /// Спрашивает ли контроллер у кого-нибудь имя: для этого он тоже зовёт устройство. И номер вопроса.
    pub naming: Cell<(bool, u32)>,
    /// Чем кончился вызов: Classic и LE.
    pub calls: [RefCell<Option<Done<Rc<Link>>>>; 2],
    pub heard: RefCell<Vec<Seen>>,
    /// Ответ на вопрос об имени: чьё и какое.
    pub title: RefCell<Option<(Peer, String)>>,
    pub wishes: RefCell<VecDeque<Rc<Wish>>>,
    /// Знакомое устройство подало голос; и под каким адресом.
    pub calling: RefCell<Option<(Rc<Device>, Peer)>>,
    /// Поиск: когда начался и когда кончится.
    pub search: Cell<(u64, u64)>,
    pub inquiry: Cell<bool>,
    /// По скольким связям идёт музыка ([`crate::air::suit`]).
    pub playing: Cell<u32>,
    pub now_pairing: RefCell<Option<Pairing>>,
    pub refused: Cell<bool>,
    pub question: Cell<(u32, u32)>,
    pub answer: Cell<Option<u32>>,
    watchers: RefCell<Vec<(u32, u32, Sender)>>,
    /// Растёт при каждой перемене.
    pub changes: Cell<u32>,
}

impl Host {
    pub fn new(known: Known) -> Result<Host> {
        let on = known.on();
        Ok(Host {
            hci: Hci::new()?,
            tasks: Tasks::default(),
            sink: Sink::new()?,
            speaker: Speaker::new()?,
            known,
            guests: Guests::default(),
            address: Cell::default(),
            phase: Cell::new(BLUETOOTH_OFF),
            wanted: Cell::new(on),
            visible: Cell::default(),
            paging: Cell::default(),
            naming: Cell::default(),
            calls: Default::default(),
            heard: RefCell::default(),
            title: RefCell::default(),
            wishes: RefCell::default(),
            calling: RefCell::default(),
            search: Cell::default(),
            inquiry: Cell::default(),
            playing: Cell::default(),
            now_pairing: RefCell::default(),
            refused: Cell::default(),
            question: Cell::default(),
            answer: Cell::default(),
            watchers: RefCell::default(),
            changes: Cell::default(),
        })
    }

    // ---- Что видно снаружи ----

    /// Состояние, признаки, сколько соединено.
    pub fn summary(&self) -> [u32; 4] {
        let flag = |on: bool, flag| if on { flag } else { 0 };
        let flags =
            flag(self.searching(), BLUETOOTH_SEARCHING) | flag(self.now_pairing.borrow().is_some(), BLUETOOTH_PAIRING) | flag(self.visible(), BLUETOOTH_SHOWN);
        let here = self.known.list.borrow().iter().filter(|device| device.link.borrow().is_some()).count();
        [self.phase.get(), flags, here as u32, 0]
    }
    pub fn changed(&self) {
        self.changes.set(self.changes.get().wrapping_add(1));
        stir();
        self.tell(BLUETOOTH_CHANGED, self.summary());
    }
    pub fn tell(&self, code: u32, arg: [u32; 4]) {
        for (_, _, port) in self.watchers.borrow().iter() {
            let _ = port.post(code, arg);
        }
    }
    pub fn watch(&self, client: u32, process: u32, port: Sender) -> Result {
        let mut list = self.watchers.borrow_mut();
        if list.len() >= 32 || list.iter().filter(|other| other.1 == process).count() >= 4 {
            return Err(Error::FULL);
        }
        list.push((client, process, port));
        Ok(())
    }
    pub fn client_left(&'static self, client: u32) {
        self.watchers.borrow_mut().retain(|other| other.0 != client);
        self.guests.forget(self, client);
    }
    pub fn switch(&self, on: bool) {
        self.wanted.set(on);
        stir();
    }
    pub fn searching(&self) -> bool {
        now() < self.search.get().1
    }
    fn visible(&self) -> bool {
        now() < self.visible.get()
    }
    /// Показать себя другим на столько секунд; 0 — хватит.
    pub fn show_up(&'static self, seconds: u32) {
        let end = if seconds == 0 { 0 } else { after(Duration::from_secs(seconds.into())) };
        self.visible.set(end);
        self.listen();
        self.changed();
        if end != 0 {
            self.tasks.add(async move {
                until(|| (self.visible.get() != end || passed(end)).then_some(())).await;
                if self.visible.get() == end {
                    self.show_up(0);
                }
            });
        }
    }
    /// На что отвечать из эфира Classic: 1 — на поиск, 2 — на вызов.
    fn listen(&'static self) {
        let wait = self.known.list.borrow().iter().any(|device| !device.peer.le() && (device.keys() || device.sound != 0));
        self.order(
            0x0C1A,
            vec![if self.visible() {
                3
            } else if wait {
                2
            } else {
                0
            }],
        );
    }
    pub fn seen(&self, peer: Peer) -> Option<Seen> {
        self.heard.borrow().iter().find(|seen| seen.peer == peer).cloned()
    }

    // ---- Вопросы человеку ----

    /// Показать число: его наберут на устройстве.
    pub fn show(&self, code: u32) {
        self.question.set((BLUETOOTH_SHOW, code));
        self.tell(BLUETOOTH_ASKS, [BLUETOOTH_SHOW, code, 0, 0]);
    }
    /// Спросить и дождаться ответа.
    pub async fn ask(&self, kind: u32, code: u32) -> Done<u32> {
        self.answer.set(None);
        self.question.set((kind, code));
        self.tell(BLUETOOTH_ASKS, [kind, code, 0, 0]);
        let answer = within(Duration::from_secs(60), until(|| self.answer.take().map(Ok))).await;
        self.question.set((BLUETOOTH_NOTHING, 0));
        answer.map_err(|_| Fault::Person)
    }
    pub fn pairing(&self, peer: Peer) -> bool {
        self.now_pairing.borrow().as_ref().is_some_and(|pairing| pairing.peer == peer)
    }

    // ---- Знакомые устройства ----

    /// Знакомых стало больше или меньше: ждать ли вызова от Classic.
    pub fn known_changed(&'static self) {
        self.listen();
        self.changed();
    }
    /// Соединиться с наушниками или телефоном сейчас либо отпустить их.
    pub fn connect(&'static self, peer: Peer, on: bool) -> Result {
        let device = self.known.find(peer).ok_or(Error::NOT_FOUND)?;
        if device.sound == 0 {
            return Err(Error::BAD_VALUE); // мыши и датчики соединяются сами
        }
        device.tries.set(on.into());
        device.asked.set(on);
        device.why.set(0);
        device.rest.set(now());
        device.failures.set(0);
        if !on {
            device.link.borrow().iter().for_each(|link| link.hang_up(self));
        }
        stir();
        Ok(())
    }
    /// Звать наушники и телефоны, с которыми пора соединиться: по одному, и не во время поиска.
    pub async fn call(&'static self) {
        let mut polite = None; // до какого времени уступать радио Wi-Fi
        loop {
            let ready = || self.phase.get() == BLUETOOTH_READY && !self.searching() && !self.inquiry.get() && self.now_pairing.borrow().is_none();
            let device = until(|| {
                let list = self.known.list.borrow();
                let free = |device: &Device| self.hci.links.borrow().iter().all(|link| link.peer != device.peer); // прежняя связь закрыта до конца
                list.iter().find(|device| device.tries.get() != 0 && ready() && device.expected() && free(device) && passed(device.rest.get())).cloned()
            })
            .await;
            if !device.asked.get() && air::joining() && !passed(*polite.get_or_insert_with(|| after(air::PATIENCE))) {
                pause(Duration::from_millis(500)).await;
                continue;
            }
            polite = None;
            device.asked.set(false);
            device.tries.set(device.tries.get() - 1);
            match hidp::call(self, device.peer).await {
                Ok(link) if device.expected() => self.tasks.add(self.serve(device, link)),
                Ok(link) => link.hang_up(self), // пока звали, оно пришло само
                Err(why) => self.failed(&device, why),
            }
        }
    }
    pub fn forget(&'static self, peer: Peer) -> Result {
        let device = self.known.find(peer).ok_or(Error::NOT_FOUND)?;
        self.known.forget(peer)?;
        let links: Vec<Rc<Link>> = self.hci.links.borrow().iter().filter(|link| device.is(link.peer)).cloned().collect();
        links.iter().for_each(|link| link.hang_up(self));
        self.known_changed();
        Ok(())
    }
    pub fn battery(&self, device: &Device, data: &[u8]) {
        if let Some(&percent) = data.first().filter(|&&percent| percent <= 100 && percent != device.battery.get()) {
            device.battery.set(percent);
            self.changed();
        }
    }
    /// Устройство узнано и работает.
    pub fn connected(&self, device: &Device) {
        device.failures.set(0);
        device.why.set(0);
        os::info!("{} is connected", device.name);
        self.changed();
    }
    pub fn failed(&self, device: &Device, why: Fault) {
        let failures = device.failures.get();
        if failures == 0 {
            os::warn!("{}: {}", device.name, door::words(why));
        }
        device.failures.set(failures + 1);
        device.rest.set(pair::rest(failures));
        device.why.set(why.why() as u8);
        self.changed();
    }
    /// Вести знакомое устройство, пока есть связь.
    pub async fn serve(&'static self, device: Rc<Device>, link: Rc<Link>) {
        device.tries.set(0);
        device.asked.set(false);
        device.link.replace(Some(link.clone()));
        let work = async {
            if !link.le {
                if link.ours {
                    // Без этого обрывом считались бы двадцать секунд молчания. Отказ — не беда: значит, ведущим стало устройство.
                    let silence = air::SILENCE * 16; // здесь единица — 0,625 мс
                    let _ = link.during(self.hci.ask(0x0C37, &[link.handle.to_le_bytes(), silence.to_le_bytes()].concat())).await;
                }
                if !link.ours {
                    // Позвало само. Обычно оно тут же просит открыть канал, а некоторые сначала сами включают шифрование.
                    let look = until(|| (link.secure.get() || [HID_CONTROL, AVDTP].iter().any(|&psm| link.waiting(psm).is_some())).then_some(Ok(())));
                    let _ = within(Duration::from_secs(3), look).await;
                }
                // Сначала шифрование, потом каналы: иначе нажимать клавиши смог бы любой, кто назовётся этим адресом.
                hidp::secure(self, &link).await?;
                let mut works: Vec<Pin<Box<dyn Future<Output = Done> + '_>>> = Vec::new();
                if device.keys() {
                    works.push(Box::pin(hidp::serve(self, &device, &link)));
                } else {
                    self.connected(&device);
                }
                if device.sound != 0 {
                    works.push(Box::pin(av::serve(self, &device, &link)));
                }
                return race(works).await;
            }
            hogp::listen(&link, &device.map.borrow());
            if let Secret::Le(key) = &device.secret
                && !link.secure.get()
            {
                smp::encrypt(self, &link, &key.key, &key.mark).await?;
            }
            self.connected(&device);
            hogp::serve(self, &device, &link).await
        };
        let done = link.during(unless(|| device.forgotten.get().then_some(Fault::Gone), work)).await;
        device.link.replace(None);
        link.hang_up(self);
        if link.closed.get() == Some(0x08) && device.sound & av::PLAYS != 0 {
            device.tries.set(3); // связь пропала сама: человек вышел в другую комнату и, может быть, уже вернулся
            device.rest.set(after(Duration::from_secs(1)));
        }
        match done {
            Err(Fault::Gone) | Ok(()) => {
                os::info!("{} is disconnected, reason {:#04x}", device.name, link.closed.get().unwrap_or(0));
                self.changed();
            }
            Err(why) => self.failed(&device, why),
        }
    }

    // ---- Контроллер ----

    /// Приказ, ответ на который никому не нужен.
    pub fn order(&'static self, code: u16, data: Vec<u8>) {
        self.tasks.add(async move {
            if let Err(why) = self.hci.ask(code, &data).await
                && why != Fault::Gone
            {
                os::warn!("command {code:#06x} failed: {why:?}");
            }
        });
    }
    fn set_phase(&self, phase: u32) {
        if self.phase.replace(phase) != phase {
            self.changed();
        }
    }
    /// Как нас зовут: ответ на вопрос об имени и ответ на поиск.
    fn introduce(&self) -> [Vec<u8>; 2] {
        let mut name = self.known.name().into_bytes();
        // То же имя и чем мы полезны: проигрыватель, колонка, пульт — номера услуг, как в `sdp`. По этому телефон решит, показывать ли нас.
        let mut about = vec![1, name.len() as u8 + 1, 9];
        about.extend_from_slice(&name);
        about.extend_from_slice(&[9, 3, 0x0A, 0x11, 0x0B, 0x11, 0x0C, 0x11, 0x0E, 0x11]);
        about.resize(241, 0);
        name.resize(248, 0);
        [name, about]
    }
    /// Имя сменили: назваться по-новому сразу. Адаптер выключен — назовёмся, когда включат.
    pub fn renamed(&'static self) {
        if self.phase.get() == BLUETOOTH_READY {
            let [name, about] = self.introduce();
            self.order(NAME, name);
            self.order(ABOUT, about);
        }
    }
    /// Держать адаптер включённым, пока этого хочет человек.
    pub async fn keep(&'static self) {
        let mut failures = 0;
        loop {
            until(|| self.wanted.get().then_some(())).await;
            self.set_phase(BLUETOOTH_STARTING);
            match self.start().await {
                Ok(()) => {
                    failures = 0;
                    self.set_phase(BLUETOOTH_READY);
                    self.known_changed();
                    self.known.list.borrow().iter().filter(|device| device.sound & av::PLAYS != 0).for_each(|device| device.tries.set(1));
                    let stop = || (!self.wanted.get() || self.hci.state() != HCI_READY).then_some(Fault::Gone);
                    match unless(stop, seek::seek(self)).await {
                        Err(Fault::Gone) if self.hci.state() == HCI_READY => {}
                        Err(Fault::Gone) | Ok(()) => os::warn!("the adapter went wrong, starting it again"),
                        Err(why) => os::warn!("the adapter refused to listen, starting it again: {why:?}"),
                    }
                }
                Err(why) => {
                    if failures == 0 {
                        os::error!("the adapter did not start: {why:?}");
                    }
                    failures += 1;
                }
            }
            self.hci.close();
            self.wishes.borrow_mut().clear();
            self.calling.replace(None);
            self.search.set((0, 0));
            self.visible.set(0);
            self.inquiry.set(false);
            self.naming.set((false, self.naming.get().1));
            self.set_phase(if !self.wanted.get() {
                BLUETOOTH_OFF
            } else if failures > 0 {
                BLUETOOTH_BROKEN
            } else {
                BLUETOOTH_STARTING
            });
            let wait = Duration::from_secs([1, 1, 5, 30, 60][failures.min(4)]);
            let _ = unless(|| (!self.wanted.get()).then_some(Fault::Gone), async { Ok(pause(wait).await) }).await;
        }
    }
    async fn start(&'static self) -> Done {
        self.hci.open()?;
        let look = until(|| match self.hci.state() {
            HCI_READY => Some(Ok(())),
            HCI_STARTING => (!self.wanted.get()).then_some(Err(Fault::Gone)),
            _ => Some(Err(Fault::System(Error::IO))),
        });
        within(Duration::from_secs(10), look).await?;
        // События LE контроллер сам не присылает: велеть. Из них нужны соединение, объявления и просьбы сменить темп.
        self.hci.ask(0x0C01, &[0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x3F]).await?;
        self.hci.ask(0x2001, &[0x3F, 0, 0, 0, 0, 0, 0, 0]).await?;
        let address = self.hci.ask(0x1009, &[]).await?;
        self.address.set(Bytes(&address).array()?);
        let answer = self.hci.ask(0x1005, &[]).await?;
        let mut room = Bytes(&answer);
        let (size, _, count) = (room.word()?, room.byte()?, room.word()?);
        self.hci.set_room(false, size, count);
        let answer = self.hci.ask(0x2002, &[]).await?;
        let mut room = Bytes(&answer);
        self.hci.set_room(true, room.word()?, room.byte()?.into());
        let [name, about] = self.introduce();
        // Без остального можно обойтись: старый контроллер чего-то не умеет.
        for (code, data) in [
            (NAME, &name[..]),
            (ABOUT, &about[..]),
            (0x0C24, &[0x04, 0x01, 0x24]),   // мы — настольный компьютер, который играет звук
            (0x0C56, &[1]),                  // сопряжение со сверкой числа
            (0x0C7A, &[1]),                  // и с обменом ключами на кривой
            (0x0C6D, &[1, 0]),               // Classic и LE сразу
            (0x0C45, &[2]),                  // в ответах на поиск — имя и сила сигнала
            (0x080F, &[5, 0]),               // устройство может беречь батарею и меняться ролями
            (0x2024, &[251, 0, 0x48, 0x08]), // длинные пакеты LE
        ] {
            match self.hci.ask(code, data).await {
                Err(Fault::Air(_)) | Ok(_) => {}
                Err(why) => return Err(why),
            }
        }
        Ok(())
    }

    /// Разобрать всё, что пришло от контроллера.
    pub fn receive(&'static self) {
        let mut broken = 0;
        self.hci.take(|message| {
            let mut rest = Bytes(message);
            let done = match rest.byte() {
                Ok(kind) if u32::from(kind) == HCI_EVENT => rest.array().and_then(|[code, _]: [u8; 2]| self.event(code, rest.0)),
                Ok(kind) if u32::from(kind) == HCI_DATA => (|| {
                    let (head, size) = (rest.word()?, rest.word()?);
                    let data = rest.take(size.into())?;
                    let link = self.link(head);
                    link.inspect(|link| link.receive(self, head, data));
                    Ok(())
                })(),
                _ => Ok(()),
            };
            broken += u32::from(done.is_err());
        });
        if broken != 0 {
            os::warn!("{broken} messages of the controller are not understood");
        }
    }
    fn link(&self, handle: u16) -> Option<Rc<Link>> {
        self.hci.links.borrow().iter().find(|link| link.handle == handle & 0xFFF).cloned()
    }
    fn arrived(&self, handle: u16, peer: Peer, ours: bool) -> Rc<Link> {
        let link = Rc::new(Link::new(handle & 0xFFF, peer, ours));
        self.hci.links.borrow_mut().push(link.clone());
        link
    }
    fn event(&'static self, code: u8, body: &[u8]) -> Done {
        let mut rest = Bytes(body);
        match code {
            0x0E => {
                rest.byte()?;
                let (order, data) = (rest.word()?, rest.0);
                self.hci.answered(
                    order,
                    match data {
                        [0, more @ ..] => Ok(more.into()),
                        [why, ..] => Err(Fault::Air(*why)),
                        [] => Ok(Vec::new()),
                    },
                );
            }
            0x0F => {
                let (why, _, order) = (rest.byte()?, rest.byte()?, rest.word()?);
                self.hci.answered(order, if why == 0 { Ok(Vec::new()) } else { Err(Fault::Air(why)) });
            }
            // Соединение Classic: состоялось или нет.
            0x03 => {
                let (why, handle, address, kind) = (rest.byte()?, rest.word()?, rest.array()?, rest.byte()?);
                let peer = Peer { address, kind: BLUETOOTH_CLASSIC as u8 };
                if kind != 1 {
                    return Ok(());
                }
                if self.paging.get() == Some(peer) {
                    self.calls[0].replace(Some(if why == 0 { Ok(self.arrived(handle, peer, true)) } else { Err(Fault::Air(why)) }));
                    stir();
                } else if why == 0 {
                    let link = self.arrived(handle, peer, false);
                    match self.known.find(peer) {
                        _ if self.visible() && self.now_pairing.borrow().is_none() => pair::welcome(self, link),
                        Some(device) => self.tasks.add(self.serve(device, link)),
                        None => link.hang_up(self),
                    }
                }
            }
            // Устройство Classic просится: пускаем знакомых, а когда ОС видна — всех, но по одному. Роль ведущего берём себе.
            0x04 => {
                let (address, class, kind) = (rest.array()?, rest.array()?, rest.byte()?);
                let peer = Peer { address, kind: BLUETOOTH_CLASSIC as u8 };
                let good = kind == 1
                    && match self.known.find(peer) {
                        Some(device) => device.expected(),
                        None => self.visible() && self.now_pairing.borrow().is_none(),
                    };
                if good {
                    seek::heard(self, Seen::classic(peer, class, 127), &[]);
                }
                let mut data = Vec::from(address);
                data.push(if good { 0 } else { 0x0F });
                self.order(if good { 0x0409 } else { 0x040A }, data);
            }
            0x05 => {
                let (why, handle, reason) = (rest.byte()?, rest.word()?, rest.byte()?);
                if why == 0
                    && let Some(link) = self.link(handle)
                {
                    self.hci.sent(&link, u16::MAX); // недосланное контроллер выбросил
                    self.hci.links.borrow_mut().retain(|other| !Rc::ptr_eq(other, &link));
                    link.closed.set(Some(reason));
                    self.guests.closed(&link);
                    stir();
                }
            }
            0x06 | 0x08 | 0x30 => {
                let (why, handle) = (rest.byte()?, rest.word()?);
                if let Some(link) = self.link(handle) {
                    if code == 0x08 && why == 0 {
                        link.secure.set(rest.byte()? != 0);
                    }
                    let mut message = vec![code];
                    message.extend_from_slice(body);
                    link.news.push(&message);
                }
            }
            0x07 => {
                let (why, address) = (rest.byte()?, rest.array()?);
                let title = if why == 0 { name(rest.0) } else { String::new() };
                let peer = Peer { address, kind: BLUETOOTH_CLASSIC as u8 };
                if let Some(seen) = self.heard.borrow_mut().iter_mut().find(|seen| seen.peer == peer && !title.is_empty()) {
                    seen.name = title.clone();
                }
                self.title.replace(Some((peer, title)));
                self.naming.set((false, self.naming.get().1));
                self.changed();
            }
            0x10 => {
                os::error!("the controller reports a hardware error {:#04x}", rest.byte()?);
                self.hci.changed(HCI_BROKEN);
            }
            0x13 => {
                for _ in 0..rest.byte()? {
                    let (handle, count) = (rest.word()?, rest.word()?);
                    self.link(handle).inspect(|link| self.hci.sent(link, count));
                }
            }
            // Устройство задремало или проснулось.
            0x14 => {
                let (why, handle, mode) = (rest.byte()?, rest.word()?, rest.byte()?);
                if let Some(link) = self.link(handle).filter(|_| why == 0) {
                    link.dozes.set(mode != 0);
                    stir();
                }
            }
            0x01 => {
                self.inquiry.set(false);
                stir();
            }
            0x02 | 0x22 | 0x2F => seek::answers(self, code, body)?,
            0x16 | 0x17 | 0x18 | 0x31..=0x34 | 0x36 | 0x3B => pair::question(self, code, body)?,
            0x3E => match rest.byte()? {
                0x01 => {
                    let (why, handle, _, kind, address) = (rest.byte()?, rest.word()?, rest.byte()?, rest.byte()?, rest.array()?);
                    let done = if why == 0 { Ok(self.arrived(handle, Peer::from_le(kind, address), true)) } else { Err(Fault::Air(why)) };
                    self.calls[1].replace(Some(done));
                    stir();
                }
                0x02 => seek::adverts(self, rest.0)?,
                0x05 => self.order(0x201B, rest.take(2)?.into()), // просит ключ, будто ведущий — оно. Так не бывает
                0x06 => {
                    // Устройство хочет другой темп разговора. Пусть.
                    let mut data = Vec::from(rest.take(8)?);
                    data.extend(rest.word()?.max(air::SILENCE).to_le_bytes());
                    data.extend_from_slice(&[0; 4]);
                    self.order(0x2020, data);
                }
                _ => {}
            },
            _ => {}
        }
        Ok(())
    }
}
