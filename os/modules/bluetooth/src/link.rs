//! Связь с одним устройством: сборка сообщений из пакетов и каналы внутри связи (L2CAP, том 3, часть A).
//!
//! У LE каналы постоянные: 4 — величины (ATT), 5 — служебный, 6 — сопряжение (SMP). У Classic постоянный только служебный, 1, а
//! остальные открывают по номеру назначения (PSM): 1 — описание услуг, 0x11 и 0x13 — клавиатура или мышь, 0x19 — звук, 0x17 — пульт к нему.
use crate::{
    air,
    fault::{Bytes, Done, Fault},
    gatt::Att,
    host::Os,
    run::{stir, unless, until, within},
    sdp,
};
use core::{
    cell::{Cell, RefCell},
    fmt,
    time::Duration,
};
use os::{
    abi::*,
    alloc::{collections::VecDeque, rc::Rc, vec, vec::Vec},
};

/// Устройство: адрес и какой он. Младший байт — первый.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Peer {
    pub address: [u8; 6],
    pub kind: u8, // BLUETOOTH_CLASSIC, BLUETOOTH_LE, BLUETOOTH_LE_RANDOM
}
impl Peer {
    pub fn le(self) -> bool {
        self.kind != BLUETOOTH_CLASSIC as u8
    }
    /// Вид адреса, как его пишут в приказах LE.
    pub fn random(self) -> u8 {
        u8::from(self.kind == BLUETOOTH_LE_RANDOM as u8)
    }
    pub fn from_le(kind: u8, address: [u8; 6]) -> Peer {
        Peer { address, kind: if kind & 1 == 0 { BLUETOOTH_LE } else { BLUETOOTH_LE_RANDOM } as u8 }
    }
    pub fn parse(bytes: &[u8]) -> Option<Peer> {
        let [address @ .., kind] = *bytes.first_chunk::<7>()?;
        (kind <= BLUETOOTH_LE_RANDOM as u8).then_some(Peer { address, kind })
    }
}
impl fmt::Display for Peer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [a, b, c, d, e, g] = self.address;
        write!(f, "{g:02X}:{e:02X}:{d:02X}:{c:02X}:{b:02X}:{a:02X}")
    }
}

/// Очередь пришедшего. Не бесконечная: устройство, которое шлёт быстрее, чем его читают, не должно занять всю память.
#[derive(Default)]
pub struct Inbox(RefCell<VecDeque<Vec<u8>>>);
impl Inbox {
    const LIMIT: usize = 64;
    /// `false` — места нет.
    pub fn push(&self, message: &[u8]) -> bool {
        let mut list = self.0.borrow_mut();
        if list.len() >= Inbox::LIMIT {
            return false;
        }
        list.push_back(message.into());
        stir();
        true
    }
    pub fn pop(&self) -> Option<Vec<u8>> {
        self.0.borrow_mut().pop_front()
    }
    pub fn clear(&self) {
        self.0.borrow_mut().clear();
    }
}

pub struct Link {
    pub handle: u16,
    pub le: bool,
    pub peer: Peer,
    /// Соединились мы, а не устройство с нами.
    pub ours: bool,
    /// Связь кончилась, и вот почему.
    pub closed: Cell<Option<u8>>,
    /// Мы уже попросили её разорвать.
    leaving: Cell<bool>,
    /// Связь шифруется.
    pub secure: Cell<bool>,
    /// Устройство «дремлет»: бережёт батарею и встречается с нами редко.
    pub dozes: Cell<bool>,
    /// Недособранное сообщение.
    part: RefCell<Vec<u8>>,
    /// Пакеты, ждущие места в контроллере, и сколько уже там.
    pub out: RefCell<VecDeque<Vec<u8>>>,
    pub inside: Cell<u16>,
    /// События контроллера об этой связи: код и тело.
    pub news: Inbox,
    pub pairing: Inbox,
    pub att: Att,
    channels: RefCell<Vec<Rc<Channel>>>,
    names: Cell<u16>,
    order: Cell<u8>,
}

const SIGNAL_CLASSIC: u16 = 1;
const ATT: u16 = 4;
const SIGNAL_LE: u16 = 5;
const SMP: u16 = 6;
/// Длиннее сообщений мы не просим и не принимаем.
const LONGEST: usize = 2048;
const OUR_MTU: u16 = 1024;

impl Link {
    pub fn new(handle: u16, peer: Peer, ours: bool) -> Link {
        Link {
            handle,
            le: peer.le(),
            peer,
            ours,
            closed: Cell::new(None),
            leaving: Cell::new(false),
            secure: Cell::new(false),
            dozes: Cell::new(false),
            part: RefCell::default(),
            out: RefCell::default(),
            inside: Cell::new(0),
            news: Inbox::default(),
            pairing: Inbox::default(),
            att: Att::default(),
            channels: RefCell::default(),
            names: Cell::new(0x40),
            order: Cell::new(0),
        }
    }
    pub fn over(&self) -> Option<Fault> {
        self.closed.get().map(|why| if matches!(why, 0x05 | 0x06 | 0x3E) { Fault::Air(why) } else { Fault::Gone })
    }
    /// Делать что-то, пока связь есть.
    pub async fn during<T>(&self, work: impl Future<Output = Done<T>>) -> Done<T> {
        unless(|| self.over(), work).await
    }
    /// Дождаться одного из этих событий контроллера. Прочие, накопившиеся раньше, пропустить.
    pub async fn event(&self, codes: &[u8], time: Duration) -> Done<(u8, Vec<u8>)> {
        let look = until(|| {
            while let Some(message) = self.news.pop() {
                if codes.contains(&message[0]) {
                    return Some(Ok((message[0], message[1..].into())));
                }
            }
            None
        });
        self.during(within(time, look)).await
    }
    /// Разорвать связь.
    pub fn hang_up(&self, os: Os) {
        if self.closed.get().is_none() && !self.leaving.replace(true) {
            let [low, high] = self.handle.to_le_bytes();
            os.order(0x0406, vec![low, high, 0x13]);
        }
    }

    // ---- Сообщения ----

    pub fn send(&self, os: Os, channel: u16, data: &[u8]) {
        if self.closed.get().is_some() {
            return;
        }
        let mut whole = Vec::with_capacity(data.len() + 4);
        whole.extend_from_slice(&(data.len() as u16).to_le_bytes());
        whole.extend_from_slice(&channel.to_le_bytes());
        whole.extend_from_slice(data);
        let mut out = self.out.borrow_mut();
        for (i, part) in whole.chunks(os.hci.packet_size(self.le)).enumerate() {
            let head = self.handle | if i == 0 { 0 } else { 0x1000 }; // 0x1000 — продолжение
            let mut packet = vec![HCI_DATA as u8, head as u8, (head >> 8) as u8, part.len() as u8, (part.len() >> 8) as u8];
            packet.extend_from_slice(part);
            out.push_back(packet);
        }
        if out.len() > 256 {
            drop(out);
            self.hang_up(os); // устройство перестало принимать
        }
    }
    /// Пришёл пакет. `head` — номер связи с признаками.
    pub fn receive(self: &Rc<Link>, os: Os, head: u16, data: &[u8]) {
        let mut part = self.part.borrow_mut();
        if head & 0x3000 != 0x1000 {
            part.clear(); // начало нового; недособранное старое пропало
        } else if part.is_empty() {
            return; // продолжение неизвестно чего
        }
        part.extend_from_slice(data);
        let Some(&[a, b, c, d]) = part.first_chunk::<4>() else { return };
        let (size, channel) = (usize::from(u16::from_le_bytes([a, b])), u16::from_le_bytes([c, d]));
        if size > LONGEST || part.len() > size + 4 {
            part.clear();
            drop(part);
            os::warn!("{}: a message of {size} bytes, more than agreed", self.peer);
            return self.hang_up(os);
        }
        if part.len() < size + 4 {
            return;
        }
        let whole = core::mem::take(&mut *part);
        drop(part);
        self.message(os, channel, &whole[4..]);
    }
    fn message(self: &Rc<Link>, os: Os, channel: u16, data: &[u8]) {
        match (self.le, channel) {
            (true, ATT) => self.att.receive(os, self, data),
            (true, SMP) => drop(self.pairing.push(data)),
            (true, SIGNAL_LE) | (false, SIGNAL_CLASSIC) => {
                if self.signals(os, data).is_err() {
                    os::warn!("{}: a broken signalling message", self.peer);
                }
            }
            (false, _) => {
                let found = self.channels.borrow().iter().find(|other| other.mine == channel).cloned();
                match found {
                    // Спрашивают о наших услугах: ответить на месте.
                    Some(channel) if channel.psm == SDP && channel.guest => channel.send(os, self, &sdp::answer(data, channel.mtu())),
                    Some(channel) if !channel.inbox.push(data) => os::warn!("{}: too much data at once", self.peer),
                    _ => {}
                }
            }
            _ => {}
        }
    }

    // ---- Служебный канал ----

    fn signal(&self, os: Os, code: u8, order: u8, data: &[u8]) {
        let mut message = vec![code, order, data.len() as u8, (data.len() >> 8) as u8];
        message.extend_from_slice(data);
        self.send(os, if self.le { SIGNAL_LE } else { SIGNAL_CLASSIC }, &message);
    }
    fn next_order(&self) -> u8 {
        let next = self.order.get() % 255 + 1; // ноль не бывает
        self.order.set(next);
        next
    }
    fn signals(&self, os: Os, data: &[u8]) -> Done {
        let mut rest = Bytes(data);
        while !rest.0.is_empty() {
            let (code, order, size) = (rest.byte()?, rest.byte()?, rest.word()?);
            let body = Bytes(rest.take(size.into())?);
            if self.le { self.signal_le(os, code, order, body)? } else { self.signal_classic(os, code, order, body)? }
        }
        Ok(())
    }
    fn signal_le(&self, os: Os, code: u8, order: u8, mut body: Bytes) -> Done {
        match code {
            0x12 => {
                // Устройство просит другой темп разговора: чаще — меньше задержка, реже — дольше живёт батарея. Ему виднее.
                let [min, max, skip, limit] = [body.word()?, body.word()?, body.word()?, body.word()?];
                let good = (6..=max).contains(&min)
                    && max <= 3200
                    && skip < 500
                    && (10..=3200).contains(&limit)
                    && u32::from(limit) * 4 > u32::from(max) * (1 + u32::from(skip));
                self.signal(os, 0x13, order, &[u8::from(!good), 0]);
                if good {
                    let mut wish: Vec<u8> = [self.handle, min, max, skip, limit.max(air::SILENCE)].iter().flat_map(|word| word.to_le_bytes()).collect();
                    wish.extend([0; 4]);
                    os.order(0x2013, wish);
                }
            }
            0x01 | 0x03 | 0x05 | 0x07 | 0x13 | 0x15 | 0x18 | 0x1A => {} // ответы: мы ничего не спрашивали
            _ => self.signal(os, 0x01, order, &[0, 0]),                 // такого не умеем
        }
        Ok(())
    }
    fn signal_classic(&self, os: Os, code: u8, order: u8, mut body: Bytes) -> Done {
        let by_mine = |name: u16| self.channels.borrow().iter().find(|channel| channel.mine == name).cloned();
        match code {
            0x01 => {
                let asked = self.channels.borrow().iter().find(|channel| channel.stage.get() == Stage::Asked(order)).cloned();
                asked.inspect(|channel| channel.close());
            }
            0x02 => {
                let (psm, theirs) = (body.word()?, body.word()?);
                let same = self.channels.borrow().iter().filter(|channel| channel.psm == psm && !channel.closed()).count();
                let room = match psm {
                    HID_CONTROL | HID_INTERRUPT => 1,
                    SDP | AVCTP | AVDTP => 4, // у звука каналов два: для переговоров и для самого звука
                    _ => 0,
                };
                if same >= room || theirs < 0x40 {
                    self.signal(os, 0x03, order, &words(&[0, theirs, 2, 0])); // «сюда не звонят»
                    return Ok(());
                }
                let channel = self.add_channel(psm, theirs, Stage::Waits(order), true);
                if psm == SDP {
                    self.agree(os, &channel); // об услугах спрашивают ещё до сопряжения
                } else {
                    // Принять или нет, решит тот, кто ведёт эту связь: сначала шифрование.
                    self.signal(os, 0x03, order, &words(&[channel.mine, theirs, 1, 1]));
                }
            }
            0x03 => {
                let [theirs, mine, result, _] = [body.word()?, body.word()?, body.word()?, body.word()?];
                let Some(channel) = by_mine(mine).filter(|channel| channel.stage.get() == Stage::Asked(order)) else { return Ok(()) };
                match result {
                    0 => {
                        channel.theirs.set(theirs);
                        self.configure(os, &channel);
                    }
                    1 => {} // «подождите»
                    _ => channel.close(),
                }
            }
            0x04 => {
                let (mine, flags) = (body.word()?, body.word()?);
                let Some(channel) = by_mine(mine) else {
                    self.signal(os, 0x01, order, &words(&[2, mine, 0]));
                    return Ok(());
                };
                let (mut answer, mut result) = (words(&[channel.theirs.get(), flags & 1]), 0u16);
                let mut extra = Vec::new();
                while !body.0.is_empty() {
                    let (kind, size) = (body.byte()?, body.byte()?);
                    let value = body.take(size.into())?;
                    match (kind & 0x7F, value) {
                        (1, &[low, high]) => channel.mtu.set(u16::from_le_bytes([low, high])),
                        (4, &[mode, ..]) if mode != 0 => {
                            result = 1; // повторы и нарезка нам не нужны: только простой режим
                            extra.extend_from_slice(&[4, 9, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
                        }
                        (2..=6, _) => {}
                        _ if kind & 0x80 != 0 => {} // «не поймёте — не страшно»
                        _ => {
                            result = 3;
                            extra.push(kind);
                        }
                    }
                }
                answer.extend_from_slice(&result.to_le_bytes());
                answer.extend_from_slice(&extra);
                self.signal(os, 0x05, order, &answer);
                if result == 0 && flags & 1 == 0 {
                    channel.agreed(1);
                }
            }
            0x05 => {
                let [mine, flags, result] = [body.word()?, body.word()?, body.word()?];
                let Some(channel) = by_mine(mine) else { return Ok(()) };
                match result {
                    0 if flags & 1 == 0 => channel.agreed(2),
                    0 | 4 => {}
                    // Нашу длину не приняли: согласны на ту, что стандарт даёт всем.
                    1 | 3 if !channel.plain.replace(true) => self.signal(os, 0x04, self.next_order(), &words(&[channel.theirs.get(), 0])),
                    _ => channel.close(),
                }
            }
            0x06 => {
                let (mine, theirs) = (body.word()?, body.word()?);
                self.signal(os, 0x07, order, &words(&[mine, theirs]));
                by_mine(mine).filter(|channel| channel.theirs.get() == theirs).inspect(|channel| channel.close());
            }
            0x08 => self.signal(os, 0x09, order, body.0),
            0x0A => {
                let kind = body.word()?;
                let mut answer = words(&[kind, if matches!(kind, 2 | 3) { 0 } else { 1 }]);
                match kind {
                    2 => answer.extend([0x80, 0, 0, 0]),             // умеем постоянные каналы
                    3 => answer.extend([0x02, 0, 0, 0, 0, 0, 0, 0]), // и он у нас один, служебный
                    _ => {}
                }
                self.signal(os, 0x0B, order, &answer);
            }
            0x07 | 0x09 | 0x0B => {}
            _ => self.signal(os, 0x01, order, &[0, 0]),
        }
        Ok(())
    }

    // ---- Каналы Classic ----

    fn add_channel(&self, psm: u16, theirs: u16, stage: Stage, guest: bool) -> Rc<Channel> {
        let mine = self.names.replace(if self.names.get() >= 0x7FFF { 0x40 } else { self.names.get() + 1 });
        let channel = Rc::new(Channel {
            psm,
            guest,
            mine,
            theirs: Cell::new(theirs),
            stage: Cell::new(stage),
            mtu: Cell::new(672),
            plain: Cell::new(false),
            inbox: Inbox::default(),
        });
        let mut channels = self.channels.borrow_mut();
        channels.retain(|other| other.stage.get() != Stage::Closed);
        channels.push(channel.clone());
        stir();
        channel
    }
    fn configure(&self, os: Os, channel: &Channel) {
        channel.stage.set(Stage::Agreeing(0));
        let mut wish = words(&[channel.theirs.get(), 0]);
        wish.extend([1, 2]);
        wish.extend(OUR_MTU.to_le_bytes());
        self.signal(os, 0x04, self.next_order(), &wish);
        stir();
    }
    /// Дождаться, пока стороны договорятся.
    pub async fn opened(&self, channel: Rc<Channel>) -> Done<Rc<Channel>> {
        let look = until(|| match channel.stage.get() {
            Stage::Open => Some(Ok(())),
            Stage::Closed => Some(Err(Fault::Odd)),
            _ => None,
        });
        self.during(within(Duration::from_secs(10), look)).await?;
        Ok(channel)
    }
    /// Открыть канал.
    pub async fn open(&self, os: Os, psm: u16) -> Done<Rc<Channel>> {
        let order = self.next_order();
        let channel = self.add_channel(psm, 0, Stage::Asked(order), false);
        self.signal(os, 0x02, order, &words(&[psm, channel.mine]));
        self.opened(channel).await
    }
    /// Канал, который просит открыть устройство.
    pub fn waiting(&self, psm: u16) -> Option<Rc<Channel>> {
        self.channels.borrow().iter().find(|channel| channel.psm == psm && matches!(channel.stage.get(), Stage::Waits(_))).cloned()
    }
    /// Сказать «открывайте». Договорятся стороны чуть позже.
    pub fn agree(&self, os: Os, channel: &Channel) {
        if let Stage::Waits(order) = channel.stage.get() {
            self.signal(os, 0x03, order, &words(&[channel.mine, channel.theirs.get(), 0, 0]));
            self.configure(os, channel);
        }
    }
    pub async fn accept(&self, os: Os, channel: Rc<Channel>) -> Done<Rc<Channel>> {
        self.agree(os, &channel);
        self.opened(channel).await
    }
    /// Есть ли открытые каналы, кроме описания услуг.
    pub fn talks(&self) -> bool {
        self.channels.borrow().iter().any(|channel| channel.psm != SDP && !channel.closed())
    }
    /// Сколько пакетов ещё не ушло в эфир.
    pub fn backlog(&self) -> usize {
        self.out.borrow().len() + usize::from(self.inside.get())
    }
    pub fn close_channel(&self, os: Os, channel: &Channel) {
        if channel.stage.replace(Stage::Closed) != Stage::Closed {
            self.signal(os, 0x06, self.next_order(), &words(&[channel.theirs.get(), channel.mine]));
        }
    }
}

pub const SDP: u16 = 0x01;
pub const HID_CONTROL: u16 = 0x11;
pub const HID_INTERRUPT: u16 = 0x13;
pub const AVCTP: u16 = 0x17;
pub const AVDTP: u16 = 0x19;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    /// Мы попросили открыть; номер просьбы.
    Asked(u8),
    /// Попросило устройство.
    Waits(u8),
    /// Договариваемся о длине сообщений: 1 — условия той стороны приняты, 2 — приняты наши.
    Agreeing(u8),
    Open,
    Closed,
}
pub struct Channel {
    psm: u16,
    /// Открыть его попросило устройство.
    guest: bool,
    /// Имена канала: наше и той стороны.
    mine: u16,
    theirs: Cell<u16>,
    stage: Cell<Stage>,
    mtu: Cell<u16>,
    plain: Cell<bool>,
    pub inbox: Inbox,
}
impl Channel {
    fn agreed(&self, side: u8) {
        if let Stage::Agreeing(sides) = self.stage.get() {
            self.stage.set(if sides | side == 3 { Stage::Open } else { Stage::Agreeing(sides | side) });
            stir();
        }
    }
    fn close(&self) {
        self.stage.set(Stage::Closed);
        stir();
    }
    pub fn closed(&self) -> bool {
        self.stage.get() == Stage::Closed
    }
    /// Самое длинное сообщение, которое примет та сторона.
    pub fn mtu(&self) -> usize {
        self.mtu.get().into()
    }
    pub fn send(&self, os: Os, link: &Link, data: &[u8]) {
        if self.stage.get() == Stage::Open && data.len() <= self.mtu.get().into() {
            link.send(os, self.theirs.get(), data);
        }
    }
    pub async fn receive(&self, link: &Link, time: Duration) -> Done<Vec<u8>> {
        let look = until(|| match self.inbox.pop() {
            Some(message) => Some(Ok(message)),
            None => self.closed().then_some(Err(Fault::Gone)),
        });
        link.during(within(time, look)).await
    }
}

fn words(list: &[u16]) -> Vec<u8> {
    list.iter().flat_map(|word| word.to_le_bytes()).collect()
}
