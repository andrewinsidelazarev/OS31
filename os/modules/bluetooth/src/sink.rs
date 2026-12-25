//! Куда уходят нажатия и сдвиги: служба input. И что приходит обратно: какие лампочки зажечь на клавиатуре.
use crate::{
    hid::{Decoder, Item, Kind},
    run::stir,
};
use core::cell::{Cell, RefCell};
use os::{
    Call, Error, Port, Service,
    abi::*,
    alloc::{string::String, vec::Vec},
};

/// Устройство, показанное службе input.
struct Shown {
    /// Наш номер: он не меняется, даже если input упадёт и всё придётся показывать ей заново.
    mine: u32,
    number: u32,
    kind: Kind,
    name: String,
}
pub struct Sink {
    service: Service,
    /// Сюда input присылает, какие лампочки зажечь.
    pub port: Port,
    shown: RefCell<Vec<Shown>>,
    count: Cell<u32>,
    /// Лампочки, которые ещё не зажгли: наш номер устройства и какие.
    lights: RefCell<Vec<(u32, u8)>>,
}

impl Sink {
    pub fn new() -> os::Result<Sink> {
        Ok(Sink { service: Service::open("input")?, port: Port::new()?, shown: RefCell::default(), count: Cell::new(0), lights: RefCell::default() })
    }
    fn show(&self, kind: Kind, name: &str) -> os::Result<u32> {
        let number = match kind {
            Kind::Keyboard => INPUT_KEYBOARD,
            Kind::Mouse => INPUT_MOUSE,
            Kind::Gamepad => INPUT_GAMEPAD,
        };
        let name = &name[..name.floor_char_boundary(INPUT_NAME_SIZE as usize - 1)];
        let call = Call::new(INPUT_ATTACH).args([number, 0, 0, 0]).send(name.as_bytes());
        self.service.call(call.events_to(&self.port)).map(|answer| answer.ret[0])
    }
    fn attach(&self, kind: Kind, name: &str) -> u32 {
        let number = match self.show(kind, name) {
            Err(Error::RESTARTED) => {
                self.again();
                self.show(kind, name)
            }
            other => other,
        };
        let number = number.unwrap_or_else(|why| {
            os::warn!("the input service did not take {name}: {why}");
            0
        });
        let mine = self.count.get() + 1;
        self.count.set(mine);
        self.shown.borrow_mut().push(Shown { mine, number, kind, name: name.into() });
        mine
    }
    fn detach(&self, mine: u32) {
        let mut shown = self.shown.borrow_mut();
        if let Some(at) = shown.iter().position(|one| one.mine == mine) {
            let _ = self.service.call(Call::new(INPUT_DETACH).args([shown.swap_remove(at).number, 0, 0, 0]));
        }
    }
    /// Служба input упала и запущена заново: показать ей всё ещё раз.
    pub fn again(&self) {
        let _ = self.service.call(Call::new(INPUT_LANGUAGE)); // первый вызов после перезапуска только сообщает о нём
        for one in self.shown.borrow_mut().iter_mut() {
            one.number = self.show(one.kind, &one.name).unwrap_or(0);
        }
    }
    fn feed(&self, items: &[(u32, Item)]) {
        for _ in 0..2 {
            let mut data = Vec::with_capacity(items.len() * size_of::<input_item>());
            let mut put = |device: u32, kind: u32, code: u8, x: u16, y: u16, wheel: u16| {
                data.extend_from_slice(&device.to_le_bytes());
                data.extend_from_slice(&[kind as u8, code]);
                [x, y, wheel].iter().for_each(|word| data.extend_from_slice(&word.to_le_bytes()));
            };
            for &(mine, item) in items {
                let Some(device) = self.shown.borrow().iter().find(|one| one.mine == mine).map(|one| one.number) else { continue };
                match item {
                    Item::Key { code, down } => put(device, INPUT_KEYBOARD, code, down.into(), 0, 0),
                    Item::Button { number, down } => put(device, INPUT_GAMEPAD, number, down.into(), 0, 0),
                    Item::Axis { number, value } => put(device, INPUT_GAMEPAD, number, value as u16, 0, 0),
                    Item::Mouse { buttons, x, y, wheel, side } => {
                        put(device, INPUT_MOUSE, buttons, x as u16, y as u16, wheel as u16);
                        if side != 0 {
                            put(device, INPUT_SIDE_WHEEL, 0, i16::from(side) as u16, 0, 0);
                        }
                    }
                }
            }
            if self.service.call(Call::new(INPUT_FEED).send(&data)).err() != Some(Error::RESTARTED) {
                return;
            }
            self.again();
        }
    }
    /// Событие от input: лампочки.
    pub fn lit(&self, device: u32, on: u32) {
        let Some(mine) = self.shown.borrow().iter().find(|one| one.number == device).map(|one| one.mine) else { return };
        let mut lights = self.lights.borrow_mut();
        lights.retain(|wish| wish.0 != mine);
        lights.push((mine, on as u8));
        stir();
    }
}

/// Одно устройство Bluetooth глазами службы input. В нём может быть и клавиатура, и мышь сразу.
pub struct Session<'a> {
    sink: &'a Sink,
    name: String,
    /// Части описания: у LE их бывает несколько. У каждой — что она умеет и под каким номером показана.
    parts: Vec<(Decoder, [u32; 3])>,
}
impl Session<'_> {
    /// `None` — ни клавиш, ни мыши, ни геймпада здесь нет.
    pub fn new<'a, 'b>(sink: &'a Sink, name: &str, maps: impl Iterator<Item = &'b [u8]>) -> Option<Session<'a>> {
        let mut me = Session { sink, name: name.into(), parts: maps.filter_map(|map| Some((Decoder::new(map)?, [0; 3]))).collect() };
        // Главное показать сразу, а довесок — когда он впервые пригодится: иначе у каждой мыши была бы своя «клавиатура» из-за
        // клавиш громкости, которых на ней нет.
        let main: Vec<(usize, Kind)> =
            me.parts.iter().enumerate().flat_map(|(i, part)| part.0.kinds().iter().filter(|kind| kind.1).map(move |kind| (i, kind.0))).collect();
        // Мышь с описанной клавиатурой — обычно мышь, а не наоборот.
        let mouse = main.iter().any(|one| one.1 == Kind::Mouse);
        for (part, kind) in main {
            if !(mouse && kind == Kind::Keyboard && me.parts[part].0.lights(0).is_none()) {
                me.device(part, kind);
            }
        }
        (!me.parts.is_empty()).then_some(me)
    }
    fn device(&mut self, part: usize, kind: Kind) -> u32 {
        let number = &mut self.parts[part].1[kind as usize];
        if *number == 0 {
            *number = self.sink.attach(kind, &self.name);
        }
        *number
    }
    /// Пришёл отчёт. `whole` — у Classic номер отчёта стоит первым в самих данных, а у LE известен заранее.
    pub fn report(&mut self, part: usize, number: Option<u8>, data: &[u8]) {
        let Some((decoder, _)) = self.parts.get_mut(part) else { return };
        let (number, data) = match (number, data) {
            (Some(number), _) => (number, data),
            (None, [number, rest @ ..]) if decoder.numbered => (*number, rest),
            (None, _) => (0, data),
        };
        let mut found = Vec::new();
        decoder.input(number, data, |kind, item| found.push((kind, item)));
        let items: Vec<_> = found.into_iter().map(|(kind, item)| (self.device(part, kind), item)).collect();
        if !items.is_empty() {
            self.sink.feed(&items);
        }
    }
    /// Какие лампочки пора зажечь: часть описания, номер отчёта и сам отчёт.
    pub fn lights(&self) -> Option<(usize, u8, Vec<u8>)> {
        let mut wishes = self.sink.lights.borrow_mut();
        let (at, part) = wishes.iter().enumerate().find_map(|(at, wish)| Some((at, self.parts.iter().position(|part| part.1.contains(&wish.0))?)))?;
        let on = wishes.swap_remove(at).1;
        let (report, data) = self.parts[part].0.lights(on)?;
        Some((part, report, data))
    }
}
impl Drop for Session<'_> {
    fn drop(&mut self) {
        self.parts.iter().flat_map(|part| part.1).filter(|&number| number != 0).for_each(|number| self.sink.detach(number));
    }
}
