//! Язык, на котором клавиатура, мышь или геймпад описывает сама себя (USB HID 1.11). Он один для USB и Bluetooth.
//!
//! Устройство присылает отчёты — короткие наборы битов. Что каждый бит значит, оно объясняет один раз, описанием: «восемь полей по
//! одному биту — клавиши с такой-то по такую-то, дальше шесть полей по байту — коды нажатых». Поэтому новому устройству не нужен свой
//! драйвер. [`Decoder`] разбирает описание и по нему превращает отчёты в нажатия и сдвиги.
//!
//! Описание приходит от чужого устройства: в нём может быть что угодно, и разбор не должен этому верить.
use os::{
    abi::*,
    alloc::{vec, vec::Vec},
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Keyboard,
    Mouse,
    Gamepad,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Item {
    /// Код клавиши из `input.h`.
    Key { code: u8, down: bool },
    /// `side` — боковое колесо.
    Mouse { buttons: u8, x: i16, y: i16, wheel: i16, side: i8 },
    /// Кнопка геймпада, с единицы, или крестовина: `INPUT_PAD_UP` и дальше.
    Button { number: u8, down: bool },
    /// Ось геймпада: `INPUT_AXIS_…`, от −32768 до 32767.
    Axis { number: u8, value: i16 },
}

/// Номер из таблиц HID: старшая половина — таблица, младшая — строка в ней.
type Usage = u32;
const DESKTOP: Usage = 0x01 << 16;
const SIMULATION: Usage = 0x02 << 16;
const KEYS: Usage = 0x07 << 16;
const LIGHTS: Usage = 0x08 << 16;
const BUTTONS: Usage = 0x09 << 16;
const MEDIA: Usage = 0x0C << 16;

/// Одинаковые поля подряд.
struct Field {
    report: u8,
    kind: Kind,
    /// Где начинается первое, сколько битов в каждом и сколько их.
    bit: u32,
    size: u32,
    count: u32,
    min: i32,
    max: i32,
    /// `true` — у каждого поля свой смысл, `false` — в поле лежит номер того, что нажато.
    each: bool,
    /// Сдвиг, а не положение.
    relative: bool,
    /// Смысл полей: промежутки номеров по порядку.
    usages: Vec<(Usage, Usage)>,
}
impl Field {
    fn usage(&self, mut index: u32) -> Option<Usage> {
        for &(first, last) in &self.usages {
            if index <= last - first {
                return Some(first + index);
            }
            index -= last - first + 1;
        }
        // Смыслов меньше, чем полей: у оставшихся — последний. Для номеров нажатого так нельзя.
        self.usages.last().filter(|_| self.each).map(|range| range.1)
    }
    fn value(&self, data: &[u8], index: u32) -> Option<i32> {
        let start = self.bit + index * self.size;
        if (start + self.size) as usize > data.len() * 8 {
            return None;
        }
        let mut value = 0u64;
        for (i, byte) in data[(start / 8) as usize..].iter().take(5).enumerate() {
            value |= u64::from(*byte) << (8 * i);
        }
        let value = (value >> (start % 8)) as u32 & (u32::MAX >> (32 - self.size));
        let spare = 32 - self.size;
        Some(if self.min < 0 { (value << spare) as i32 >> spare } else { value as i32 })
    }
}

pub struct Decoder {
    fields: Vec<Field>,
    /// Лампочки клавиатуры: отчёт, бит, какая (0 — Num Lock, 1 — Caps Lock, 2 — Scroll Lock).
    lights: Vec<(u8, u32, u8)>,
    /// Длина исходящих отчётов в битах.
    out: Vec<(u8, u32)>,
    /// Какие устройства здесь есть и главное ли это их дело: у мыши часто описаны ещё и клавиши громкости.
    kinds: Vec<(Kind, bool)>,
    /// У отчётов есть номера.
    pub numbered: bool,
    /// Что нажато, по отчётам: у клавиатуры их бывает несколько.
    pressed: Vec<(u8, [u8; 32])>,
    shown: [u8; 32],
    mouse: u8,
    buttons: u64,
    axes: [i16; AXES.len()],
}

const AXES: [(Usage, u8); 12] = [
    (DESKTOP | 0x30, INPUT_AXIS_X as u8),
    (DESKTOP | 0x31, INPUT_AXIS_Y as u8),
    (DESKTOP | 0x32, INPUT_AXIS_Z as u8),
    (DESKTOP | 0x33, INPUT_AXIS_RX as u8),
    (DESKTOP | 0x34, INPUT_AXIS_RY as u8),
    (DESKTOP | 0x35, INPUT_AXIS_RZ as u8),
    (DESKTOP | 0x36, INPUT_AXIS_SLIDER as u8),
    (DESKTOP | 0x37, INPUT_AXIS_DIAL as u8),
    (SIMULATION | 0xBA, INPUT_AXIS_RUDDER as u8),
    (SIMULATION | 0xBB, INPUT_AXIS_THROTTLE as u8),
    (SIMULATION | 0xC4, INPUT_AXIS_GAS as u8),
    (SIMULATION | 0xC5, INPUT_AXIS_BRAKE as u8),
];
/// Клавиши громкости, музыки и прочие: строка таблицы и код в `input.h`.
const MEDIA_KEYS: [(Usage, u32); 28] = [
    (MEDIA | 0xE2, INPUT_KEY_MUTE),
    (MEDIA | 0xE9, INPUT_KEY_LOUDER),
    (MEDIA | 0xEA, INPUT_KEY_QUIETER),
    (MEDIA | 0xCD, INPUT_KEY_PLAY),
    (MEDIA | 0xB0, INPUT_KEY_PLAY),
    (MEDIA | 0xB1, INPUT_KEY_PLAY),
    (MEDIA | 0xB7, INPUT_KEY_STOP),
    (MEDIA | 0xB6, INPUT_KEY_PREVIOUS),
    (MEDIA | 0xB5, INPUT_KEY_NEXT),
    (MEDIA | 0xB8, INPUT_KEY_EJECT),
    (MEDIA | 0x6F, INPUT_KEY_BRIGHTER),
    (MEDIA | 0x70, INPUT_KEY_DARKER),
    (MEDIA | 0x224, INPUT_KEY_BACK),
    (MEDIA | 0x225, INPUT_KEY_FORWARD),
    (MEDIA | 0x223, INPUT_KEY_HOME_PAGE),
    (MEDIA | 0x196, INPUT_KEY_HOME_PAGE),
    (MEDIA | 0x221, INPUT_KEY_SEARCH),
    (MEDIA | 0x18A, INPUT_KEY_MAIL),
    (MEDIA | 0x192, INPUT_KEY_CALCULATOR),
    (MEDIA | 0x194, INPUT_KEY_FILES),
    (MEDIA | 0x183, INPUT_KEY_PLAYER),
    (MEDIA | 0x40, INPUT_KEY_MENU),
    (MEDIA | 0x30, INPUT_KEY_POWER),
    (MEDIA | 0x32, INPUT_KEY_SLEEP),
    (DESKTOP | 0x81, INPUT_KEY_POWER),
    (DESKTOP | 0x82, INPUT_KEY_SLEEP),
    (DESKTOP | 0x83, INPUT_KEY_WAKE),
    (DESKTOP | 0x85, INPUT_KEY_MENU),
];

/// То, что описание сообщает один раз на много полей вперёд.
#[derive(Clone, Copy, Default)]
struct Common {
    page: Usage,
    min: i32,
    max: (i32, u32), // со знаком и без: какое верно, ясно только вместе с min
    size: u32,
    count: u32,
    report: u8,
}

impl Decoder {
    const FIELDS: usize = 256;
    const BITS: u32 = 8 * 1024;

    /// Разобрать описание. `None` — в нём нет ни клавиатуры, ни мыши, ни геймпада или оно испорчено.
    pub fn new(map: &[u8]) -> Option<Decoder> {
        let mut me = Decoder {
            fields: Vec::new(),
            lights: Vec::new(),
            out: Vec::new(),
            kinds: Vec::new(),
            numbered: false,
            pressed: Vec::new(),
            shown: [0; 32],
            mouse: 0,
            buttons: 0,
            axes: [0; AXES.len()],
        };
        let (mut common, mut saved) = (Common::default(), Vec::<Common>::new());
        let (mut usages, mut first) = (Vec::<(Usage, Usage)>::new(), None);
        let (mut depth, mut kind) = (0u32, None::<Kind>);
        let mut ins = Vec::<(u8, u32)>::new();
        let mut rest = map;
        while let Some((&head, after)) = rest.split_first() {
            if head == 0xFE {
                rest = after.get(2 + usize::from(*after.first()?)..)?; // длинная запись: таких ещё не придумали
                continue;
            }
            let size = [0, 1, 2, 4][usize::from(head & 3)];
            let (data, next) = after.split_at_checked(size)?;
            rest = next;
            let mut wide = [0; 4];
            wide[..size].copy_from_slice(data);
            let plain = u32::from_le_bytes(wide);
            let signed = if size == 0 { 0 } else { (plain << (32 - 8 * size)) as i32 >> (32 - 8 * size) };
            let usage = if size == 4 { plain } else { common.page | plain };
            match head & 0xFC {
                0x04 => common.page = plain << 16,
                0x14 => common.min = signed,
                0x24 => common.max = (signed, plain),
                0x74 => common.size = plain,
                0x84 => {
                    common.report = u8::try_from(plain).ok().filter(|&number| number != 0)?;
                    me.numbered = true;
                }
                0x94 => common.count = plain,
                0xA4 => {
                    if saved.len() == 8 {
                        return None;
                    }
                    saved.push(common);
                }
                0xB4 => common = saved.pop()?,
                0x08 if usages.len() < Decoder::FIELDS => usages.push((usage, usage)),
                0x18 => first = Some(usage),
                0x28 => {
                    if let Some(first) = first.take().filter(|&first| first <= usage && usage - first < 4096 && usages.len() < Decoder::FIELDS) {
                        usages.push((first, usage));
                    }
                }
                // Начало и конец раздела. Важен только внешний: он говорит, что это за устройство.
                0xA0 => {
                    depth += 1;
                    if plain == 1 && depth == 1 {
                        let (found, main) = match usages.first().map(|range| range.0) {
                            Some(0x0001_0006 | 0x0001_0007) => (Some(Kind::Keyboard), true),
                            Some(0x000C_0001 | 0x0001_0080) => (Some(Kind::Keyboard), false),
                            Some(0x0001_0001 | 0x0001_0002) => (Some(Kind::Mouse), true),
                            Some(0x0001_0004 | 0x0001_0005 | 0x0001_0008) => (Some(Kind::Gamepad), true),
                            _ => (None, false),
                        };
                        kind = found;
                        if let Some(kind) = kind {
                            match me.kinds.iter_mut().find(|known| known.0 == kind) {
                                Some(known) => known.1 |= main,
                                None => me.kinds.push((kind, main)),
                            }
                        }
                    }
                }
                0xC0 => {
                    depth = depth.checked_sub(1)?;
                    if depth == 0 {
                        kind = None;
                    }
                }
                // Поля: 0x80 — от устройства, 0x90 — к нему.
                main @ (0x80 | 0x90) => {
                    let list = if main == 0x80 { &mut ins } else { &mut me.out };
                    let at = match list.iter().position(|known| known.0 == common.report) {
                        Some(at) => at,
                        None => {
                            list.push((common.report, 0));
                            list.len() - 1
                        }
                    };
                    let bit = list[at].1;
                    let bits = common.size.checked_mul(common.count).filter(|&bits| bit + bits.min(Decoder::BITS + 1) <= Decoder::BITS)?;
                    list[at].1 = bit + bits;
                    let (empty, each, relative) = (plain & 1 != 0 || bits == 0, plain & 2 != 0, plain & 4 != 0);
                    if let Some(kind) = kind.filter(|_| !empty && !usages.is_empty() && common.size <= 32) {
                        let max = if common.min < 0 { common.max.0 } else { common.max.1.min(i32::MAX as u32) as i32 };
                        let field = Field {
                            report: common.report,
                            kind,
                            bit,
                            size: common.size,
                            count: common.count,
                            min: common.min,
                            max,
                            each,
                            relative,
                            usages: core::mem::take(&mut usages),
                        };
                        if main == 0x90 {
                            for i in (0..field.count.min(16)).filter(|_| each && kind == Kind::Keyboard) {
                                if let Some(light @ 1..=3) = field.usage(i).map(|usage| usage ^ LIGHTS) {
                                    me.lights.push((field.report, field.bit + i * field.size, light as u8 - 1));
                                }
                            }
                        } else if me.fields.len() < Decoder::FIELDS {
                            me.fields.push(field);
                        }
                    }
                }
                _ => {}
            }
            if head & 0x0C == 0 {
                usages.clear(); // смысл полей действует только до ближайших полей
                first = None;
            }
        }
        me.kinds.retain(|(kind, _)| me.fields.iter().any(|field| field.kind == *kind));
        (!me.kinds.is_empty()).then_some(me)
    }
    /// Какие устройства описаны; `true` — это их главное дело, а не довесок.
    pub fn kinds(&self) -> &[(Kind, bool)] {
        &self.kinds
    }

    /// Разобрать отчёт. `report` — его номер, 0 — номеров нет. Одинаковые отчёты подряд ничего нового не дают.
    pub fn input(&mut self, report: u8, data: &[u8], mut each: impl FnMut(Kind, Item)) {
        let (mut keys, mut has_keys, mut jammed) = ([0u8; 32], false, false);
        let (mut mouse, mut has_mouse, mut buttons) = ([0i32; 4], false, self.mouse);
        let (mut pad, mut axes, mut has_pad) = (self.buttons, self.axes, false);
        let mut fresh_buttons = false;
        for field in self.fields.iter().filter(|field| field.report == report) {
            for index in 0..field.count {
                let Some(value) = field.value(data, index) else { break };
                let inside = (field.min..=field.max).contains(&value);
                let usage = if field.each {
                    field.usage(index)
                } else if inside {
                    field.usage((value - field.min) as u32)
                } else {
                    None
                };
                let on = if field.each { value != 0 } else { true };
                match field.kind {
                    Kind::Keyboard => {
                        has_keys = true;
                        let Some(usage) = usage.filter(|_| on) else { continue };
                        let code = match usage {
                            0x0007_0001..=0x0007_0003 => {
                                jammed = true; // нажато больше, чем клавиатура различает
                                continue;
                            }
                            0x0007_0004..=0x0007_00E7 => (usage ^ KEYS) as u8,
                            _ => match MEDIA_KEYS.iter().find(|known| known.0 == usage) {
                                Some(known) => known.1 as u8,
                                None => continue,
                            },
                        };
                        keys[usize::from(code >> 3)] |= 1 << (code & 7);
                    }
                    // Списком номеров нажатое сообщают только клавиатуры: у прочих по нему не понять, что отпущено.
                    Kind::Mouse => {
                        let Some(usage) = usage.filter(|_| field.each) else { continue };
                        if let 0x0009_0001..=0x0009_0008 = usage {
                            if !core::mem::replace(&mut fresh_buttons, true) {
                                buttons = 0;
                            }
                            has_mouse = true;
                            buttons |= u8::from(on) << (usage - BUTTONS - 1);
                        } else if field.relative
                            && inside
                            && let Some(at) = [DESKTOP | 0x30, DESKTOP | 0x31, DESKTOP | 0x38, MEDIA | 0x238].iter().position(|&known| known == usage)
                        {
                            has_mouse = true;
                            mouse[at] = mouse[at].saturating_add(value);
                        }
                    }
                    Kind::Gamepad => {
                        let Some(usage) = usage.filter(|_| field.each) else { continue };
                        if let 0x0009_0001..=0x0009_0020 = usage {
                            has_pad = true;
                            let bit = 1 << (usage - BUTTONS - 1);
                            pad = if on { pad | bit } else { pad & !bit };
                        } else if usage == DESKTOP | 0x39 {
                            // Крестовина: направление по кругу от «вверх», а число не из этого круга — отпущена.
                            has_pad = true;
                            let turn = if field.max - field.min == 3 { 2 } else { 1 };
                            let arrows = if inside { [1, 3, 2, 6, 4, 12, 8, 9].get(((value - field.min) * turn) as usize).copied().unwrap_or(0) } else { 0 };
                            pad = pad & !(15 << 32) | arrows << 32;
                        } else if let Some(at) = AXES.iter().position(|known| known.0 == usage).filter(|_| inside && field.max > field.min) {
                            has_pad = true;
                            let span = i64::from(field.max) - i64::from(field.min);
                            axes[at] = ((i64::from(value) - i64::from(field.min)) * 65535 / span - 32768) as i16;
                        }
                    }
                }
            }
        }
        if has_keys && !jammed {
            match self.pressed.iter_mut().find(|known| known.0 == report) {
                Some(known) => known.1 = keys,
                None => self.pressed.push((report, keys)),
            }
            let all: [u8; 32] = core::array::from_fn(|i| self.pressed.iter().fold(0, |sum, known| sum | known.1[i]));
            // Сначала отпущенные, потом нажатые; среди нажатых Shift, Ctrl и Alt — первыми: их коды в конце таблицы.
            for down in [false, true] {
                for code in (224..=231u8).chain(0..=223).chain(232..=255) {
                    let (at, bit) = (usize::from(code >> 3), 1 << (code & 7));
                    if (all[at] ^ self.shown[at]) & bit != 0 && (all[at] & bit != 0) == down {
                        each(Kind::Keyboard, Item::Key { code, down });
                    }
                }
            }
            self.shown = all;
        }
        if has_mouse && (mouse != [0; 4] || buttons != self.mouse) {
            self.mouse = buttons;
            let short = |value: i32| value.clamp(i16::MIN.into(), i16::MAX.into()) as i16;
            each(Kind::Mouse, Item::Mouse { buttons, x: short(mouse[0]), y: short(mouse[1]), wheel: short(mouse[2]), side: mouse[3].clamp(-128, 127) as i8 });
        }
        if has_pad {
            for i in (0..36u8).filter(|&i| (pad ^ self.buttons) >> i & 1 != 0) {
                each(Kind::Gamepad, Item::Button { number: i + 1, down: pad >> i & 1 != 0 });
            }
            self.buttons = pad;
            for (i, axis) in AXES.iter().enumerate().filter(|(i, _)| axes[*i] != self.axes[*i]) {
                each(Kind::Gamepad, Item::Axis { number: axis.1, value: axes[i] });
            }
            self.axes = axes;
        }
    }

    /// Отчёт, который зажжёт на клавиатуре эти лампочки: разряд 0 — Num Lock, 1 — Caps Lock, 2 — Scroll Lock. `None` — их нет.
    pub fn lights(&self, on: u8) -> Option<(u8, Vec<u8>)> {
        let report = self.lights.first()?.0;
        let bits = self.out.iter().find(|known| known.0 == report)?.1;
        let mut data = vec![0; bits.div_ceil(8) as usize];
        for &(_, bit, _) in self.lights.iter().filter(|light| light.0 == report && on >> light.2 & 1 != 0) {
            data[(bit / 8) as usize] |= 1 << (bit % 8);
        }
        Some((report, data))
    }
}
