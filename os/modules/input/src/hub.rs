//! Устройства ввода и те, кто их слушает.
use crate::{
    chord::Chord,
    layout::{Layout, Layouts, Level, Sign, join},
};
use os::{
    Error, Owner, Result, Sender,
    abi::*,
    alloc::{collections::VecDeque, string::String, vec, vec::Vec},
};

/// Устройств и слушателей всего.
const MOST: usize = 32;
/// Столько событий ждут слушателя, который занят.
const QUEUE: usize = 64;
/// Мс: снова предложить события, не поместившиеся у слушателя.
const RETRY: u32 = 10;
/// Мс: столько клавиатура, которая повторяет сама, при нажатой клавише не молчит. PS/2 шлёт первый повтор не позже чем через секунду.
const SILENCE: u32 = 1500;

/// То, что выбирает человек.
#[derive(Clone, PartialEq, Eq)]
pub struct Rules {
    /// Языки по порядку; первый — после включения.
    pub languages: Vec<u32>,
    /// Чем переключают язык.
    pub switch: Chord,
    /// Мс: пауза перед автоповтором и шаг.
    pub delay: u32,
    pub step: u32,
    pub num_lock: bool,
}
impl Default for Rules {
    fn default() -> Rules {
        Rules { languages: vec![INPUT_ENGLISH, INPUT_RUSSIAN], switch: Chord::read("ctrl-shift").unwrap(), delay: 500, step: 33, num_lock: false }
    }
}

/// Какие клавиши (или кнопки геймпада) нажаты: по биту на код.
#[derive(Clone, Copy, Default)]
struct Held([u32; 8]);
impl Held {
    fn has(&self, code: u8) -> bool {
        self.0[usize::from(code >> 5)] >> (code & 31) & 1 != 0
    }
    fn set(&mut self, code: u8, down: bool) {
        let bit = 1 << (code & 31);
        let word = &mut self.0[usize::from(code >> 5)];
        *word = if down { *word | bit } else { *word & !bit };
    }
    fn all(&self) -> impl Iterator<Item = u8> + use<> {
        let held = *self;
        (1..=255).filter(move |&code| held.has(code))
    }
    /// Shift, Ctrl, Alt и Windows — левые и правые вместе.
    fn modifiers(&self) -> u32 {
        let pairs = [
            (INPUT_KEY_LEFT_SHIFT, INPUT_KEY_RIGHT_SHIFT, INPUT_SHIFT),
            (INPUT_KEY_LEFT_CTRL, INPUT_KEY_RIGHT_CTRL, INPUT_CTRL),
            (INPUT_KEY_LEFT_ALT, INPUT_KEY_RIGHT_ALT, INPUT_ALT),
            (INPUT_KEY_LEFT_GUI, INPUT_KEY_RIGHT_GUI, INPUT_GUI),
        ];
        pairs.iter().filter(|pair| self.has(pair.0 as u8) || self.has(pair.1 as u8)).map(|pair| pair.2).sum()
    }
    /// Shift, Ctrl, Alt и Windows, каждая отдельно: бит — код минус `INPUT_KEY_LEFT_CTRL`.
    fn eight(&self) -> u8 {
        self.0[INPUT_KEY_LEFT_CTRL as usize >> 5] as u8
    }
}
fn is_modifier(code: u8) -> bool {
    (INPUT_KEY_LEFT_CTRL..=INPUT_KEY_RIGHT_GUI).contains(&code.into())
}

/// Цифровой блок, коды 84…99: знак с Num Lock и клавиша без него (0 — она и без него даёт знак).
const PAD: [(char, u32); 16] = [
    ('/', 0),
    ('*', 0),
    ('-', 0),
    ('+', 0),
    ('\0', 0),
    ('1', INPUT_KEY_END),
    ('2', INPUT_KEY_DOWN),
    ('3', INPUT_KEY_PAGE_DOWN),
    ('4', INPUT_KEY_LEFT),
    ('5', 0),
    ('6', INPUT_KEY_RIGHT),
    ('7', INPUT_KEY_HOME),
    ('8', INPUT_KEY_UP),
    ('9', INPUT_KEY_PAGE_UP),
    ('0', INPUT_KEY_INSERT),
    ('.', INPUT_KEY_DELETE),
];

struct Device {
    owner: Owner,
    source: u32,
    number: u32,
    kind: u32,
    marks: u32,
    name: String,
    /// Порт источника: какие лампочки зажечь на клавиатуре; и что ему уже сказано.
    lights: Option<Sender>,
    lit: Option<u32>,
    held: Held,
    caps: bool,
    num: bool,
    /// Клавиши, переключающие язык, сошлись вместе.
    armed: bool,
    /// Цифровой блок: каким кодом сообщили о нажатии — отпускание будет с тем же, даже если Num Lock переключили.
    shown: [u8; PAD.len()],
    /// Какую клавишу повторять и когда.
    repeating: Option<(u8, u32)>,
    /// Когда клавиатура говорила в последний раз.
    heard: u32,
    /// Знак, который ждёт свою букву.
    accent: Option<char>,
    /// Мышь и джойстик.
    buttons: u8,
    axes: (u16, u16),
}

#[derive(Clone, Copy)]
struct Event {
    code: u32,
    arg: [u32; 4],
}
struct Listener {
    owner: Owner,
    client: u32,
    port: Sender,
    /// Какое устройство; 0 — все.
    device: u32,
    /// Только новости о языке и устройствах, без нажатого.
    news: bool,
    /// Программа с диска: ей — только джойстики. Нажатое в чужих окнах, а там бывают и пароли, она слышать не должна; своё приходит в её окно.
    stranger: bool,
    queue: VecDeque<Event>,
}
impl Listener {
    fn flush(&mut self) {
        while let Some(event) = self.queue.front() {
            if self.port.post(event.code, event.arg) == Err(Error::FULL) {
                break;
            }
            self.queue.pop_front();
        }
    }
    /// `stick` — событие от джойстика или геймпада.
    fn wants(&self, event: &Event, stick: bool) -> bool {
        match event.code {
            INPUT_EV_LANGUAGE => true,
            INPUT_EV_ATTACHED | INPUT_EV_DETACHED | INPUT_EV_LOCKS if self.news => true,
            // О Caps Lock и Num Lock — только тем, кто следит: слушателю клавиш это лишнее событие перед каждой первой клавишей.
            INPUT_EV_LOCKS => false,
            _ => !self.news && [0, event.arg[0]].contains(&self.device) && (!self.stranger || stick),
        }
    }
    fn put(&mut self, event: Event) {
        // Мышь и рычажок шлют события часто. Слушатель занят — сложить их: место в очереди нужно клавишам.
        if let Some(last) = self.queue.back_mut().filter(|last| (last.code, last.arg[0]) == (event.code, event.arg[0])) {
            let ([_, x, w, _], [_, a, b, _]) = (last.arg, event.arg);
            let merged = match event.code {
                INPUT_EV_AXIS if x == a => Some([a, b]),
                // Боковое колесо не складывается: его события редки.
                INPUT_EV_MOUSE if b >> 24 == 0 && w >> 16 == b >> 16 => {
                    let add = |one: u32, two: u32| one.wrapping_add(two) & 0xFFFF;
                    Some([add(x, a) | add(x >> 16, a >> 16) << 16, add(w, b) | b & 0xFFFF_0000])
                }
                // Место новее прежнего: где указатель был раньше, уже неважно.
                INPUT_EV_PLACE if w >> 16 == b >> 16 => Some([a, w.wrapping_add(b) & 0xFFFF | b & 0xFFFF_0000]),
                _ => None,
            };
            if let Some([one, two]) = merged {
                last.arg = [event.arg[0], one, two, event.arg[3]];
                return self.flush();
            }
        }
        if self.queue.len() == QUEUE {
            // Не забирает давно: начать с чистого листа.
            self.queue.clear();
            self.queue.push_back(Event { code: INPUT_EV_LOST, arg: [0, 0, 0, event.arg[3]] });
        }
        self.queue.push_back(event);
        self.flush();
    }
}

pub struct Hub {
    devices: Vec<Device>,
    listeners: Vec<Listener>,
    /// Сколько устройств было всего: номера не повторяются.
    count: u32,
    pub layouts: Layouts,
    rules: Rules,
    language: u32,
    now: u32,
    /// На какой клавиатуре печатали последней (0 — ещё ни на какой) и что у неё включено, `INPUT_LIGHT_…`: о чём уже сказано.
    typed: u32,
    locks: u32,
}

impl Hub {
    pub fn new(layouts: Layouts, rules: Rules) -> Hub {
        let language = rules.languages[0];
        Hub { devices: Vec::new(), listeners: Vec::new(), count: 0, layouts, rules, language, now: 0, typed: 0, locks: 0 }
    }
    /// Человек сменил настройки.
    pub fn set_rules(&mut self, rules: Rules) {
        let news = rules.languages != self.rules.languages;
        self.rules = rules;
        if news {
            if !self.rules.languages.contains(&self.language) || self.layouts.get(self.language).is_none() {
                self.language = self.rules.languages[0];
            }
            self.tell(0, INPUT_EV_LANGUAGE, self.language, 0);
        }
    }
    fn layout(&self) -> &Layout {
        self.layouts.get(self.language).unwrap_or(self.layouts.english())
    }

    // ---- Источники ----

    /// Появилось устройство. Ответ — его номер.
    pub fn attach(&mut self, owner: Owner, source: u32, kind: u32, marks: u32, name: &str, lights: Option<Sender>) -> Result<u32> {
        if !owner.may_take(self.devices.iter().map(|device| device.owner), MOST) {
            return Err(Error::FULL);
        }
        self.count += 1;
        self.devices.push(Device {
            owner,
            source,
            number: self.count,
            kind,
            marks,
            name: name[..name.floor_char_boundary(INPUT_NAME_SIZE as usize - 1)].into(),
            lights,
            lit: None,
            held: Held::default(),
            caps: false,
            num: self.rules.num_lock,
            armed: false,
            shown: [0; PAD.len()],
            repeating: None,
            heard: self.now,
            accent: None,
            buttons: 0,
            axes: (0, 0),
        });
        self.tell(self.count, INPUT_EV_ATTACHED, kind, marks);
        self.light(self.devices.len() - 1); // лампочки могли остаться с прошлого раза
        Ok(self.count)
    }
    /// Чужим устройством источник распоряжаться не может.
    fn find(&self, source: u32, number: u32) -> Option<usize> {
        self.devices.iter().position(|device| (device.source, device.number) == (source, number))
    }
    pub fn detach(&mut self, source: u32, number: u32) -> Result {
        let i = self.find(source, number).ok_or(Error::NOT_FOUND)?;
        self.remove(i);
        Ok(())
    }
    fn remove(&mut self, i: usize) {
        self.release(i); // слушатель не должен думать, что клавишу всё ещё держат
        let (number, kind) = (self.devices[i].number, self.devices[i].kind);
        self.tell(number, INPUT_EV_DETACHED, kind, 0); // пока устройство в списке: программам с диска говорят только о джойстиках, а вид узнают там
        self.devices.remove(i);
    }
    /// Какие устройства есть: номер, вид, признаки, название.
    pub fn describe(&self, index: u32) -> Option<([u32; 3], &str)> {
        self.devices.get(index as usize).map(|device| ([device.number, device.kind, device.marks], device.name.as_str()))
    }
    /// Всё на этом устройстве отпущено.
    fn release(&mut self, i: usize) {
        let device = &mut self.devices[i];
        let (held, number) = (device.held, device.number);
        match device.kind {
            INPUT_KEYBOARD => {
                (device.armed, device.accent) = (false, None); // клавиши отпустил не человек: язык не переключать
                held.all().for_each(|code| self.key(i, code, false));
            }
            INPUT_MOUSE if device.buttons != 0 => {
                device.buttons = 0;
                self.tell(number, INPUT_EV_MOUSE, 0, 0);
            }
            INPUT_JOYSTICK if (device.buttons, device.axes) != (0, (0, 0)) => {
                (device.buttons, device.axes) = (0, (0, 0));
                self.tell(number, INPUT_EV_JOYSTICK, 0, 0);
            }
            INPUT_GAMEPAD => held.all().for_each(|code| self.button(i, code, false)),
            _ => {}
        }
    }
    pub fn feed(&mut self, source: u32, item: &input_item) {
        let Some(i) = self.find(source, item.device) else { return };
        let (code, kind, both) = (item.code, u32::from(item.kind), u32::from(item.x) | u32::from(item.y) << 16);
        if kind == 0 {
            return self.release(i);
        }
        let device = &mut self.devices[i];
        let number = device.number;
        match kind {
            INPUT_SIDE_WHEEL if device.kind == INPUT_MOUSE => {
                let step = (item.x as i16).clamp(-128, 127) as i8 as u8;
                if step != 0 {
                    let buttons = device.buttons;
                    self.tell(number, INPUT_EV_MOUSE, 0, u32::from(buttons) << 16 | u32::from(step) << 24);
                }
            }
            INPUT_PLACE if device.kind == INPUT_MOUSE => {
                device.buttons = code;
                self.tell(number, INPUT_EV_PLACE, both, u32::from(item.wheel) | u32::from(code) << 16);
            }
            _ if kind != device.kind => {} // и вид устройства — тот, что объявлен
            INPUT_KEYBOARD => {
                device.heard = self.now;
                self.key(i, code, item.x != 0);
            }
            INPUT_MOUSE => {
                if (both, item.wheel, code) != (0, 0, device.buttons) {
                    device.buttons = code;
                    self.tell(number, INPUT_EV_MOUSE, both, u32::from(item.wheel) | u32::from(code) << 16);
                }
            }
            INPUT_GAMEPAD if u32::from(code) < INPUT_AXIS_X => self.button(i, code, item.x != 0),
            INPUT_GAMEPAD => self.tell(number, INPUT_EV_AXIS, code.into(), i32::from(item.x as i16) as u32),
            INPUT_JOYSTICK => {
                if (code, item.x, item.y) != (device.buttons, device.axes.0, device.axes.1) {
                    (device.buttons, device.axes) = (code, (item.x, item.y));
                    self.tell(number, INPUT_EV_JOYSTICK, code.into(), both);
                }
            }
            _ => {}
        }
    }
    fn button(&mut self, i: usize, number: u8, down: bool) {
        let device = &mut self.devices[i];
        if number != 0 && device.held.has(number) != down {
            device.held.set(number, down);
            let from = device.number;
            self.tell(from, INPUT_EV_BUTTON, u32::from(number) | if down { INPUT_PRESSED } else { 0 }, 0);
        }
    }
    /// Лампочки показывают собственные Num Lock и Caps Lock клавиатуры. Порт источника полон — скажем при следующей клавише.
    fn light(&mut self, i: usize) {
        let now = self.now;
        let device = &mut self.devices[i];
        let on = if device.num { INPUT_LIGHT_NUM } else { 0 } | if device.caps { INPUT_LIGHT_CAPS } else { 0 };
        if device.kind == INPUT_KEYBOARD
            && device.lit != Some(on)
            && let Some(port) = &device.lights
            && port.post(INPUT_EV_LIGHTS, [device.number, on, 0, now]) != Err(Error::FULL)
        {
            device.lit = Some(on);
        }
    }

    // ---- Клавиши ----

    fn key(&mut self, i: usize, code: u8, down: bool) {
        let (now, rules) = (self.now, &self.rules);
        let device = &mut self.devices[i];
        if code == 0 || device.held.has(code) == down {
            return; // повтор самой клавиатуры: повторяем мы, с той скоростью, которую выбрал человек
        }
        let before = rules.switch.held(device.held.eight());
        device.held.set(code, down);
        let after = rules.switch.held(device.held.eight());
        let number = device.number;
        let mut next = false;
        if down {
            match u32::from(code) {
                _ if code == rules.switch.key && after => next = true,
                INPUT_KEY_CAPS => device.caps ^= true,
                INPUT_KEY_NUM_LOCK => device.num ^= true,
                _ => {}
            }
            // Нужные клавиши сошлись — язык переключится, когда их отпустят. Любая другая клавиша — значит, это другое сочетание.
            device.armed = rules.switch.key == 0 && is_modifier(code) && after && (!before || device.armed);
        }
        if !is_modifier(code) {
            if down {
                device.repeating = Some((code, now.wrapping_add(rules.delay)));
            } else if device.repeating.is_some_and(|(repeating, _)| repeating == code) {
                device.repeating = None;
            }
        }
        if !down && device.armed && !after {
            device.armed = false;
            next = true;
        }
        if down {
            self.light(i);
            self.tell_locks(i);
        }
        self.show(i, code, down, false);
        if next {
            self.next_language(number);
        }
    }
    /// Что включено у клавиатуры: Num Lock и Caps Lock, `INPUT_LIGHT_…`.
    fn lights(device: &Device) -> u32 {
        let (num, caps) = (if device.num { INPUT_LIGHT_NUM } else { 0 }, if device.caps { INPUT_LIGHT_CAPS } else { 0 });
        num | caps
    }
    /// На этой клавиатуре сейчас печатают. Если Caps Lock или Num Lock у неё не такие, как было сказано в прошлый раз (их
    /// переключили или человек пересел за другую клавиатуру), — сказать тем, кто следит (`INPUT_WATCH`).
    fn tell_locks(&mut self, i: usize) {
        let (number, on) = (self.devices[i].number, Hub::lights(&self.devices[i]));
        if (number, on) != (self.typed, self.locks) {
            (self.typed, self.locks) = (number, on);
            self.tell(number, INPUT_EV_LOCKS, on, 0);
        }
    }
    /// Ответ на `INPUT_LOCKS`: клавиатура, на которой печатали последней, а если ещё не печатали или её уже нет — первая.
    pub fn locks(&self) -> (u32, u32) {
        let keyboards = || self.devices.iter().filter(|device| device.kind == INPUT_KEYBOARD);
        let device = keyboards().find(|device| device.number == self.typed).or_else(|| keyboards().next());
        device.map_or((0, 0), |device| (device.number, Hub::lights(device)))
    }
    /// Рассказать о клавише слушателям: код, признаки и знак.
    fn show(&mut self, i: usize, code: u8, down: bool, repeat: bool) {
        let device = &self.devices[i];
        let (number, held, caps, num) = (device.number, device.held, device.caps, device.num);
        let mut mods = held.modifiers();
        let marks = if down { INPUT_PRESSED } else { 0 } | if repeat { INPUT_REPEATED } else { 0 };
        if let Some(key) = u32::from(code).checked_sub(INPUT_KEY_PAD_SLASH).map(|key| key as usize).filter(|&key| key < PAD.len()) {
            let (sign, plain) = PAD[key];
            let shown = &mut self.devices[i].shown[key];
            if down && !repeat {
                *shown = if plain != 0 && !num { plain as u8 } else { code };
            }
            let shown = *shown;
            let seen = shown == code && (sign != '5' || num);
            return self.tell(number, INPUT_EV_KEY, u32::from(shown) | mods | marks, if seen { sign.into() } else { 0 });
        }
        let level = |shift, plain, shifted| if shift { shifted } else { plain };
        let shift = mods & INPUT_SHIFT != 0;
        let layout = self.layout();
        // Правый Alt на многих раскладках даёт третий знак. Тогда для программы это просто буква, а не команда с Alt.
        let third = held.has(INPUT_KEY_RIGHT_ALT as u8) && !held.has(INPUT_KEY_LEFT_ALT as u8) && mods & (INPUT_CTRL | INPUT_GUI) == 0;
        let mut sign = if third { layout.sign(code, level(shift, Level::AltGr, Level::Both)) } else { Sign::None };
        if sign != Sign::None {
            mods &= !INPUT_ALT;
        } else if mods & INPUT_GUI != 0 {
            // С клавишей Windows ничего не печатают.
        } else if mods & (INPUT_CTRL | INPUT_ALT) != 0 {
            // Команда: знак с латинской раскладки, чтобы Ctrl + C работало на любом языке.
            let layout = if layout.latin { layout } else { self.layouts.english() };
            sign = layout.sign(code, level(shift, Level::Plain, Level::Shift));
        } else if caps {
            sign = layout.with_caps(code, shift);
        } else {
            sign = layout.sign(code, level(shift, Level::Plain, Level::Shift));
        }
        let sign = if !down { if let Sign::Char(sign) = sign { sign } else { '\0' } } else { self.seat(i, sign, repeat) };
        self.tell(number, INPUT_EV_KEY, u32::from(code) | mods | marks, sign.into());
    }
    /// Посадить ждущий знак на букву.
    fn seat(&mut self, i: usize, sign: Sign, repeat: bool) -> char {
        let device = &mut self.devices[i];
        let number = device.number;
        match (sign, device.accent) {
            (Sign::None, _) => '\0', // Shift и стрелки ожидания не снимают
            (Sign::Accent(_), _) if repeat => '\0',
            (Sign::Accent(new), old) => {
                device.accent = Some(new);
                old.unwrap_or('\0') // нажали два подряд: первый так и остаётся отдельно
            }
            (Sign::Char(sign), None) => sign,
            (Sign::Char(sign), Some(accent)) => {
                device.accent = None;
                if sign == ' ' {
                    return accent;
                }
                join(accent, sign).unwrap_or_else(|| {
                    // Такой буквы нет: печатаются оба. У первого знака клавиши уже нет, код — ноль.
                    self.tell(number, INPUT_EV_KEY, INPUT_PRESSED, accent.into());
                    self.tell(number, INPUT_EV_KEY, 0, accent.into());
                    sign
                })
            }
        }
    }

    // ---- Язык ----

    pub fn language(&self) -> (u32, &str) {
        (self.language, &self.layout().mark)
    }
    pub fn next_language(&mut self, device: u32) {
        let all = &self.rules.languages;
        let place = all.iter().position(|&one| one == self.language).map_or(0, |place| (place + 1) % all.len());
        self.set_language(all[place], device);
    }
    /// `device` — на какой клавиатуре нажали; 0 — попросила программа.
    pub fn set_language(&mut self, language: u32, device: u32) {
        if language != self.language {
            self.language = language;
            self.devices.iter_mut().for_each(|device| device.accent = None);
            self.tell(device, INPUT_EV_LANGUAGE, language, 0);
        }
    }
    /// Этот язык, если он среди выбранных, а нет — первый из них: пока окно было не впереди, язык могли убрать.
    pub fn chosen(&self, language: u32) -> u32 {
        if self.place(language) != 0 { language } else { self.rules.languages[0] }
    }
    /// Место языка в списке человека, с единицы; 0 — не выбран.
    pub fn place(&self, language: u32) -> u32 {
        self.rules.languages.iter().position(|&one| one == language).map_or(0, |place| place as u32 + 1)
    }

    // ---- Слушатели ----

    pub fn listen(&mut self, owner: Owner, client: u32, port: Sender, device: u32, news: bool, stranger: bool) -> Result {
        if !owner.may_take(self.listeners.iter().map(|listener| listener.owner), MOST) {
            return Err(Error::FULL);
        }
        self.listeners.push(Listener { owner, client, port, device, news, stranger, queue: VecDeque::new() });
        Ok(())
    }
    /// Клиента больше нет: ни его устройств, ни его подписок.
    pub fn gone(&mut self, client: u32) {
        self.listeners.retain(|listener| listener.client != client);
        while let Some(i) = self.devices.iter().position(|device| device.source == client) {
            self.remove(i);
        }
    }
    fn tell(&mut self, device: u32, code: u32, a: u32, b: u32) {
        let event = Event { code, arg: [device, a, b, self.now] };
        let stick = self.devices.iter().any(|one| one.number == device && matches!(one.kind, INPUT_JOYSTICK | INPUT_GAMEPAD));
        self.listeners.iter_mut().filter(|listener| listener.wants(&event, stick)).for_each(|listener| listener.put(event));
    }

    /// Время идёт: автоповтор и события, которым не хватило места у слушателя. Ответ — через сколько мс звать снова.
    pub fn tick(&mut self, now: u32) -> Option<u32> {
        self.now = now;
        let mut next = None;
        let mut wish = |wait: u32| next = Some(next.map_or(wait, |other: u32| other.min(wait)));
        for i in 0..self.devices.len() {
            let device = &mut self.devices[i];
            let Some((code, mut at)) = device.repeating else { continue };
            if device.marks & INPUT_REPEATS != 0 && now.wrapping_sub(device.heard) > SILENCE {
                // Клавиатура молчит, а при нажатой клавише она не молчит: отпускание потерялось. Клавиша отпущена и для слушателей, иначе её
                // следующее нажатие показалось бы повтором и пропало.
                (device.repeating, device.armed) = (None, false);
                self.key(i, code, false);
                continue;
            }
            if now.wrapping_sub(at) as i32 >= 0 {
                at = now.wrapping_add(self.rules.step);
                device.repeating = Some((code, at));
                self.show(i, code, true, true);
            }
            wish(at.wrapping_sub(now));
        }
        for listener in &mut self.listeners {
            listener.flush();
            if !listener.queue.is_empty() {
                wish(RETRY);
            }
        }
        next
    }
}
