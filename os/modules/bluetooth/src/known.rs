//! Сопряжённые устройства: ключи и всё, что о них надо помнить.
//!
//! Кто сопряжён и каким ключом — в настройках: ключ там тайный, прочтёт его только эта служба. Описание кнопок для настройки длинно, и
//! тайны в нём нет — оно в файле. Пропадёт файл — у LE описание прочтётся заново, а Classic придётся сопрячь ещё раз.
use crate::{
    fault::{Bytes, Done, name},
    link::{Link, Peer},
    run::{now, stir},
    smp::{self, Key},
};
use core::{
    cell::{Cell, RefCell},
    fmt::Write,
};
use os::{
    Error, Result,
    abi::*,
    alloc::{format, rc::Rc, string::String, vec::Vec},
    files::Files,
    settings::Settings,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Secret {
    Le(Key),
    /// Ключ Classic и сверял ли человек число.
    Classic([u8; 16], bool),
}
impl Secret {
    pub fn checked(&self) -> bool {
        match self {
            Secret::Le(key) => key.checked,
            Secret::Classic(_, checked) => *checked,
        }
    }
    fn text(&self) -> String {
        let mut bytes = Vec::new();
        match self {
            Secret::Le(key) => {
                bytes.extend_from_slice(&key.key);
                bytes.extend_from_slice(&key.mark);
                bytes.push(key.checked.into());
                bytes.extend_from_slice(&key.resolve.unwrap_or([0; 16]));
            }
            Secret::Classic(key, checked) => {
                bytes.extend_from_slice(key);
                bytes.push((*checked).into());
            }
        }
        bytes.iter().fold(String::new(), |mut text, byte| {
            let _ = write!(text, "{byte:02x}");
            text
        })
    }
    fn parse(le: bool, text: &str) -> Option<Secret> {
        let bytes: Vec<u8> = text.as_bytes().chunks(2).map(|pair| u8::from_str_radix(core::str::from_utf8(pair).ok()?, 16).ok()).collect::<Option<_>>()?;
        let mut rest = Bytes(&bytes);
        let key = rest.array().ok()?;
        if !le {
            return Some(Secret::Classic(key, rest.byte().ok()? != 0));
        }
        let (mark, checked, resolve) = (rest.array().ok()?, rest.byte().ok()? != 0, rest.array().ok()?);
        Some(Secret::Le(Key { key, mark, checked, resolve: (resolve != [0; 16]).then_some(resolve) }))
    }
}

/// Отчёт в таблице LE: его номер в описании, номер величины и ещё одно число: у входящих — куда писать «присылай», у исходящих
/// 1 — подтверждения не ждать.
#[derive(Clone, Copy)]
pub struct Report {
    pub id: u8,
    pub number: u16,
    pub extra: u16,
}
#[derive(Clone, Default)]
pub struct Part {
    /// Описание кнопок и осей.
    pub map: Vec<u8>,
    pub inputs: Vec<Report>,
    pub outputs: Vec<Report>,
}
/// Что служба узнала об устройстве при сопряжении, чтобы потом не спрашивать.
#[derive(Clone, Default)]
pub struct Map {
    pub parts: Vec<Part>,
    /// Заряд батареи: номер величины и куда писать «присылай», 0 — некуда.
    pub battery: Option<(u16, u16)>,
}
impl Map {
    fn write(&self, out: &mut Vec<u8>) {
        let word = |out: &mut Vec<u8>, value: u16| out.extend_from_slice(&value.to_le_bytes());
        let (number, extra) = self.battery.unwrap_or_default();
        word(out, number);
        word(out, extra);
        out.push(self.parts.len() as u8);
        for part in &self.parts {
            word(out, part.map.len() as u16);
            out.extend_from_slice(&part.map);
            for list in [&part.inputs, &part.outputs] {
                out.push(list.len() as u8);
                for report in list {
                    out.push(report.id);
                    word(out, report.number);
                    word(out, report.extra);
                }
            }
        }
    }
    fn read(rest: &mut Bytes) -> Done<Map> {
        let battery = Some((rest.word()?, rest.word()?)).filter(|battery| battery.0 != 0);
        let mut parts = Vec::new();
        for _ in 0..rest.byte()? {
            let size = rest.word()?;
            let map = rest.take(size.into())?.into();
            let mut list =
                || -> Done<Vec<Report>> { (0..rest.byte()?).map(|_| Ok(Report { id: rest.byte()?, number: rest.word()?, extra: rest.word()? })).collect() };
            parts.push(Part { map, inputs: list()?, outputs: list()? });
        }
        Ok(Map { parts, battery })
    }
}

pub struct Device {
    /// Место в настройках, с единицы.
    slot: usize,
    pub peer: Peer,
    pub name: String,
    pub kind: u8,
    /// Что умеет делать со звуком: `av::PLAYS` и так далее.
    pub sound: u8,
    pub secret: Secret,
    pub map: RefCell<Map>,
    pub link: RefCell<Option<Rc<Link>>>,
    pub battery: Cell<u8>,
    /// Почему не соединяется, и раньше какого времени не пробовать.
    pub why: Cell<u8>,
    pub rest: Cell<u64>,
    pub failures: Cell<u32>,
    /// Сколько раз ещё позвать самим: наушники, которые молчат. Когда — в `rest`.
    pub tries: Cell<u8>,
    /// Соединиться попросил человек: никому не уступать.
    pub asked: Cell<bool>,
    pub forgotten: Cell<bool>,
}
impl Device {
    /// Соединяться самим, как только услышим: в нём есть клавиши или мышь.
    pub fn wanted(&self) -> bool {
        self.expected() && self.keys()
    }
    /// Пускать, если просится: сейчас его нет, а дело к нему есть.
    pub fn expected(&self) -> bool {
        !self.forgotten.get() && self.link.borrow().is_none() && (self.keys() || self.sound != 0)
    }
    /// Клавиатура, мышь или геймпад.
    pub fn keys(&self) -> bool {
        !self.map.borrow().parts.is_empty() || (1..=4).contains(&self.kind)
    }
    /// Это оно подало голос? Адрес может быть и придуманный на время.
    pub fn is(&self, peer: Peer) -> bool {
        self.peer == peer
            || matches!(self.secret, Secret::Le(Key { resolve: Some(resolve), .. }) if peer.random() == 1 && smp::resolves(&resolve, &peer.address))
    }
}

pub struct Known {
    settings: Settings,
    files: Files,
    pub list: RefCell<Vec<Rc<Device>>>,
}

const FILE: &str = "/sys/bluetooth.dat";
const NEW: &str = "/sys/bluetooth.new";
const SLOTS: usize = 16;

impl Known {
    pub fn load(settings: Settings) -> Result<Known> {
        let me = Known { settings, files: Files::open()?, list: RefCell::default() };
        let bytes = me.files.read(FILE).unwrap_or_default();
        let (mut rest, mut maps) = (Bytes(&bytes), Vec::new());
        while let (Ok(head), Ok(size)) = (rest.array::<7>(), rest.word()) {
            let Ok(body) = rest.take(size.into()) else { break };
            maps.extend(Peer::parse(&head).zip(Map::read(&mut Bytes(body)).ok()));
        }
        for slot in 1..=SLOTS {
            let get = |what: &str| me.settings.get(&format!("bluetooth.{slot}.{what}")).ok();
            let Some(line) = get("device") else { continue };
            let mut words = line.split(' ');
            let parsed = (|| {
                let kind = words.next()?.parse::<u8>().ok()?;
                let mut address = [0; 6];
                let mut pairs = words.next()?.split(':');
                for byte in address.iter_mut().rev() {
                    *byte = u8::from_str_radix(pairs.next()?, 16).ok()?;
                }
                let peer = Peer::parse(&[&address[..], &[kind]].concat())?;
                let looks = words.next()?.parse::<u8>().ok()?;
                Some((peer, looks, words.next().map_or(Some(0), |word| word.parse::<u8>().ok())?, Secret::parse(peer.le(), &get("key")?)?))
            })();
            let Some((peer, kind, sound, secret)) = parsed else {
                os::warn!("setting bluetooth.{slot} is not understood");
                continue;
            };
            let map = maps.iter().find(|map| map.0 == peer).map(|map| map.1.clone()).unwrap_or_default();
            me.list.borrow_mut().push(Rc::new(device(slot, peer, get("name").unwrap_or_default(), (kind, sound), secret, map)));
        }
        Ok(me)
    }
    pub fn find(&self, peer: Peer) -> Option<Rc<Device>> {
        self.list.borrow().iter().find(|device| device.is(peer)).cloned()
    }
    /// Место есть: свободное или то, где это же устройство записано сейчас.
    pub fn room(&self, peer: Peer) -> bool {
        self.list.borrow().len() < SLOTS || self.find(peer).is_some()
    }
    /// Запомнить. То же устройство, сопряжённое раньше, — забыть.
    pub fn add(&self, peer: Peer, title: &str, kind: u8, sound: u8, secret: Secret, map: Map) -> Result<Rc<Device>> {
        self.leave(|device| device.peer == peer)?;
        let slot = (1..=SLOTS).find(|slot| self.list.borrow().iter().all(|device| device.slot != *slot)).ok_or(Error::NO_SPACE)?;
        let key = |what: &str| format!("bluetooth.{slot}.{what}");
        self.settings.set_secret(&key("key"), &secret.text())?;
        self.settings.set(&key("name"), title)?;
        // Эта настройка последняя: без неё место считается пустым, и половины записи не бывает.
        self.settings.set(&key("device"), &format!("{} {peer} {kind} {sound}", peer.kind))?;
        let device = Rc::new(device(slot, peer, name(title.as_bytes()), (kind, sound), secret, map));
        self.list.borrow_mut().push(device.clone());
        self.save();
        Ok(device)
    }
    pub fn forget(&self, peer: Peer) -> Result {
        let found = self.leave(|device| device.is(peer))?;
        self.save();
        if found { Ok(()) } else { Err(Error::NOT_FOUND) }
    }
    fn leave(&self, which: impl Fn(&Device) -> bool) -> Result<bool> {
        let Some(device) = self.list.borrow().iter().find(|device| which(device)).cloned() else { return Ok(false) };
        for what in ["device", "key", "name"] {
            match self.settings.remove(&format!("bluetooth.{}.{what}", device.slot)) {
                Err(Error::NOT_FOUND) => {}
                other => other?,
            }
        }
        self.list.borrow_mut().retain(|other| !Rc::ptr_eq(other, &device));
        device.forgotten.set(true);
        stir();
        Ok(true)
    }
    /// Описания кнопок — в файл: рядом, а потом подменить, чтобы отключение питания не оставило половину.
    pub fn save(&self) {
        let mut bytes = Vec::new();
        for device in self.list.borrow().iter() {
            let mut body = Vec::new();
            device.map.borrow().write(&mut body);
            bytes.extend_from_slice(&device.peer.address);
            bytes.push(device.peer.kind);
            bytes.extend_from_slice(&(body.len() as u16).to_le_bytes());
            bytes.extend_from_slice(&body);
        }
        let write = || {
            let file = self.files.file(NEW, FILES_FOR_WRITE | FILES_CREATE | FILES_EMPTY)?;
            file.write_at(0, &bytes)?;
            file.close()?;
            self.files.replace(NEW, FILE)
        };
        if let Err(why) = write() {
            os::warn!("{FILE} was not saved: {why}");
        }
    }
    pub fn set_on(&self, on: bool) -> Result {
        self.settings.set("bluetooth.on", if on { "1" } else { "0" })
    }
    pub fn on(&self) -> bool {
        // Радио Bluetooth — не часть ОС: пока пользователь его не включил сам, оно молчит и никого не ищет.
        self.settings.get("bluetooth.on").as_deref() == Ok("1")
    }
    /// Под каким именем нас видят другие.
    pub fn name(&self) -> String {
        let mut name = self.settings.get("bluetooth.name").unwrap_or_default();
        while name.len() > 60 {
            name.pop(); // имя стоит в каждом ответе на поиск, а он короткий
        }
        if name.is_empty() { OS_TITLE.into() } else { name }
    }
    pub fn watch(&self, port: &os::Port) -> bool {
        ["bluetooth.on", "bluetooth.name"].iter().all(|key| self.settings.watch(key, port).is_ok())
    }
}

fn device(slot: usize, peer: Peer, name: String, (kind, sound): (u8, u8), secret: Secret, map: Map) -> Device {
    Device {
        slot,
        peer,
        name,
        kind,
        sound,
        secret,
        map: RefCell::new(map),
        link: RefCell::new(None),
        battery: Cell::new(255),
        why: Cell::new(0),
        rest: Cell::new(now()),
        failures: Cell::new(0),
        tries: Cell::new(0),
        asked: Cell::new(false),
        forgotten: Cell::new(false),
    }
}
