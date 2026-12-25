//! Пульт к звуку (AVRCP): кнопки на наушниках и общая громкость.
//!
//! У громкости два места: наше число и ручка на самих наушниках. Чтобы они не спорили, число одно на двоих: сменили здесь — наушникам уходит
//! приказ, сменили там — они сообщают нам. С телефоном наоборот: ручка у него, а убавляем звук мы.
//!
//! Сообщения устроены как у бытовой техники девяностых (AV/C): вид, кому, что сделать. Почти всё полезное лежит внутри «приказов
//! производителя», где производителем назван сам Bluetooth.
use crate::{
    fault::{Bytes, Done, Fault},
    host::Os,
    link::{AVCTP, Channel, Link},
    run::{stir, until, within},
    sink::Session,
};
use core::{
    cell::{Cell, RefCell},
    time::Duration,
};
use os::alloc::{rc::Rc, vec, vec::Vec};

/// Вид сообщения: приказы и ответы.
const CONTROL: u8 = 0;
const STATUS: u8 = 1;
const NOTIFY: u8 = 3;
const NOT_IMPLEMENTED: u8 = 8;
const ACCEPTED: u8 = 9;
const REJECTED: u8 = 0x0A;
const STABLE: u8 = 0x0C;
const CHANGED: u8 = 0x0D;
const INTERIM: u8 = 0x0F;

const PLAYBACK: u8 = 1;
const VOLUME: u8 = 0x0D;
/// Клавиши пульта, какими их видит служба input: описание одной кнопки мультимедийной клавиатуры.
const KEYS: [u8; 23] = [5, 0x0C, 9, 1, 0xA1, 1, 0x15, 0, 0x26, 0xFF, 3, 0x19, 0, 0x2A, 0xFF, 3, 0x75, 0x10, 0x95, 1, 0x81, 0, 0xC0];

pub struct Remote<'a> {
    os: Os,
    name: &'a str,
    /// Обычно канал один. Два — если обе стороны открыли свой одновременно.
    channels: RefCell<Vec<Rc<Channel>>>,
    label: Cell<u8>,
    /// Ответ, которого ждут: номер вопроса, вид и содержимое.
    answer: RefCell<Option<(u8, u8, Vec<u8>)>>,
    /// Под каким номером и по какому каналу наушники попросили сообщать, играет ли звук.
    asked: RefCell<Option<(Rc<Channel>, u8)>>,
    /// И наша просьба им: сообщать о громкости.
    ours: Cell<Option<u8>>,
    /// Громкость 0–127: её сменила та сторона, а мы ещё не учли.
    pub turned: Cell<Option<u8>>,
    /// Громкость звука с телефона: последняя, какую он велел.
    pub level: Cell<u8>,
    playing: Cell<bool>,
    keys: RefCell<Option<Session<'a>>>,
}

impl<'a> Remote<'a> {
    pub fn new(os: Os, name: &'a str) -> Remote<'a> {
        Remote {
            os,
            name,
            channels: RefCell::default(),
            label: Cell::default(),
            answer: RefCell::default(),
            asked: RefCell::default(),
            ours: Cell::default(),
            turned: Cell::default(),
            level: Cell::new(127),
            playing: Cell::default(),
            keys: RefCell::default(),
        }
    }
    pub fn meet(&self, channel: Rc<Channel>) {
        let mut channels = self.channels.borrow_mut();
        channels.retain(|channel| !channel.closed());
        channels.push(channel);
        stir();
    }
    fn open(&self) -> Option<Rc<Channel>> {
        self.channels.borrow().iter().find(|channel| !channel.closed()).cloned()
    }
    /// Следующее сообщение пульта.
    pub fn next(&self) -> Option<(Rc<Channel>, Vec<u8>)> {
        self.channels.borrow().iter().find_map(|channel| channel.inbox.pop().map(|data| (channel.clone(), data)))
    }

    // ---- Отправить ----

    fn put(&self, link: &Link, channel: &Channel, label: u8, response: bool, body: &[u8]) {
        let mut message = vec![label << 4 | u8::from(response) << 1, 0x11, 0x0E];
        message.extend_from_slice(body);
        channel.send(self.os, link, &message);
    }
    /// Сообщение от имени Bluetooth: номер дела и данные.
    fn special(&self, link: &Link, channel: &Channel, label: u8, kind: u8, what: u8, data: &[u8]) {
        let mut body = vec![kind, 0x48, 0, 0, 0x19, 0x58, what, 0, 0, data.len() as u8];
        body.extend_from_slice(data);
        self.put(link, channel, label, kind >= 8, &body);
    }
    async fn ask(&self, link: &Link, kind: u8, what: u8, data: &[u8]) -> Done<(u8, u8, Vec<u8>)> {
        let channel = link.opened(self.open().ok_or(Fault::Gone)?).await?;
        let label = self.label.replace((self.label.get() + 1) & 15);
        self.answer.replace(None);
        self.special(link, &channel, label, kind, what, data);
        let look = until(|| self.answer.borrow_mut().take_if(|answer| answer.0 == label).map(Ok));
        let answer = link.during(within(Duration::from_secs(2), look)).await?;
        if matches!(answer.1, NOT_IMPLEMENTED | REJECTED) { Err(Fault::Sound(answer.1)) } else { Ok(answer) }
    }
    /// Найти пульт наушников и узнать, меняют ли они громкость сами. Ответ — нынешняя громкость.
    pub async fn begin(&self, link: &Link) -> Done<u8> {
        if self.open().is_none() {
            self.meet(link.open(self.os, AVCTP).await?);
        }
        let (_, _, able) = self.ask(link, STATUS, 0x10, &[3]).await?;
        if able.first() != Some(&3) || !able.get(2..).is_some_and(|events| events.contains(&VOLUME)) {
            return Err(Fault::Odd);
        }
        self.follow(link).await
    }
    /// «Сообщите, когда громкость сменится».
    pub async fn follow(&self, link: &Link) -> Done<u8> {
        self.ours.set(None);
        let (label, kind, data) = self.ask(link, NOTIFY, 0x31, &[VOLUME, 0, 0, 0, 0]).await?;
        match data[..] {
            [VOLUME, level] if kind == INTERIM => {
                self.ours.set(Some(label));
                Ok(level & 127)
            }
            _ => Err(Fault::Odd),
        }
    }
    pub async fn set_volume(&self, link: &Link, level: u8) -> Done {
        self.ask(link, CONTROL, 0x50, &[level.min(127)]).await.map(drop)
    }
    /// Звук пошёл или остановился: наушникам это нужно, чтобы знать, что значит их кнопка.
    pub fn plays(&self, link: &Link, on: bool) {
        if self.playing.replace(on) != on
            && let Some((channel, label)) = self.asked.take()
        {
            self.special(link, &channel, label, CHANGED, 0x31, &[PLAYBACK, self.status()]);
        }
    }
    fn status(&self) -> u8 {
        if self.playing.get() { 1 } else { 2 }
    }

    // ---- Принять ----

    pub fn message(&self, link: &Link, channel: &Rc<Channel>, data: &[u8]) -> Done {
        let mut rest = Bytes(data);
        let (head, service) = (rest.byte()?, rest.big()?);
        let (label, response) = (head >> 4, head & 2 != 0);
        if head & 0x0C != 0 {
            return Ok(()); // сообщение кусками: наш предел длины велик, и так никто не делает
        }
        if service != 0x110E {
            if !response {
                channel.send(self.os, link, &[head | 3, data[1], data[2]]); // такого пульта здесь нет
            }
            return Ok(());
        }
        let (kind, unit, code) = (rest.byte()? & 15, rest.byte()?, rest.byte()?);
        if response {
            return self.answered(label, kind, code, rest);
        }
        match code {
            // «Кто ты?» — панель управления.
            0x30 | 0x31 => self.put(link, channel, label, true, &[STABLE, 0xFF, code, 7, 0x48, 0xFF, 0xFF, 0xFF]),
            0x7C => {
                let key = rest.byte()?;
                self.key(key & 127, key & 128 == 0);
                self.put(link, channel, label, true, &[&[ACCEPTED, unit, code, key], rest.0].concat());
            }
            0x00 if rest.array()? == [0, 0x19, 0x58] => {
                let (what, _, size) = (rest.byte()?, rest.byte()?, rest.big()?);
                self.question(link, channel, label, what, rest.take(size.into())?);
            }
            _ => self.put(link, channel, label, true, &[&[NOT_IMPLEMENTED, unit, code], rest.0].concat()),
        }
        Ok(())
    }
    fn answered(&self, label: u8, kind: u8, code: u8, mut rest: Bytes) -> Done {
        if code != 0 {
            return Ok(());
        }
        rest.take(5)?;
        let size = rest.big()?;
        let data = rest.take(size.into())?;
        if kind == CHANGED && self.ours.get() == Some(label) {
            self.ours.set(None);
            if let [VOLUME, level] = data {
                self.turned.set(Some(level & 127));
            }
        } else {
            self.answer.replace(Some((label, kind, data.into())));
        }
        stir();
        Ok(())
    }
    /// Вопрос или приказ устройства.
    fn question(&self, link: &Link, channel: &Rc<Channel>, label: u8, what: u8, data: &[u8]) {
        let say = |kind, data: &[u8]| self.special(link, channel, label, kind, what, data);
        match (what, data) {
            (0x10, [2]) => say(STABLE, &[2, 1, 0, 0x19, 0x58]),
            (0x10, [3]) => say(STABLE, &[3, 2, PLAYBACK, VOLUME]),
            (0x31, [VOLUME, ..]) => say(INTERIM, &[VOLUME, self.level.get()]), // а меняет её только он сам
            (0x31, [PLAYBACK, ..]) => {
                self.asked.replace(Some((channel.clone(), label)));
                say(INTERIM, &[PLAYBACK, self.status()]);
            }
            (0x50, &[level]) => {
                self.level.set(level & 127);
                self.turned.set(Some(level & 127));
                say(ACCEPTED, &[level & 127]);
                stir();
            }
            // Длина песни и место в ней неизвестны; известно, играет ли она.
            (0x30, _) => say(STABLE, &[&[0xFF; 8][..], &[self.status()]].concat()),
            _ => say(REJECTED, &[if matches!(what, 0x10 | 0x31 | 0x50) { 1 } else { 0 }]), // не то число; такого не умеем
        }
    }
    /// Кнопка на наушниках: для ОС это обычная мультимедийная клавиша.
    fn key(&self, key: u8, down: bool) {
        let usage = match key {
            0x41 => 0xE9, // громче
            0x42 => 0xEA,
            0x43 => 0xE2, // без звука
            0x44 => 0xB0, // играть
            0x45 => 0xB7,
            0x46 => 0xB1, // пауза
            0x4B => 0xB5, // следующая
            0x4C => 0xB6,
            _ => return,
        };
        let mut keys = self.keys.borrow_mut();
        if keys.is_none() {
            *keys = Session::new(&self.os.sink, self.name, core::iter::once(&KEYS[..])); // показать службе input, только когда нажали
        }
        if let Some(keys) = &mut *keys {
            keys.report(0, None, &[if down { usage } else { 0 }, 0]);
        }
    }
}
