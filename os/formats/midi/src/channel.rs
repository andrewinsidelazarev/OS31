//! Канал песни. Их шестнадцать, и каждый — это музыкант со своим инструментом, ручками и педалями. Песня посылает каналу короткие команды:
//! «нажми клавишу», «поверни ручку 7», «возьми другой инструмент».

/// Номера ручек и педалей, у которых есть своё дело. Остальные работают через правила банка.
pub mod ruler {
    pub const BANK: u8 = 0;
    pub const MODULATION: u8 = 1;
    pub const GLIDE_TIME: u8 = 5;
    pub const DATA: u8 = 6;
    pub const VOLUME: u8 = 7;
    pub const PAN: u8 = 10;
    pub const EXPRESSION: u8 = 11;
    pub const BANK_LOW: u8 = 32;
    pub const DATA_LOW: u8 = 38;
    pub const PEDAL: u8 = 64;
    pub const GLIDE: u8 = 65;
    pub const MIDDLE_PEDAL: u8 = 66;
    pub const SOFT_PEDAL: u8 = 67;
    pub const GLIDE_FROM: u8 = 84;
    pub const REVERB: u8 = 91;
    pub const ECHO: u8 = 94;
    pub const DATA_UP: u8 = 96;
    pub const DATA_DOWN: u8 = 97;
    pub const OTHER_LOW: u8 = 98;
    pub const OTHER: u8 = 99;
    pub const PARAMETER_LOW: u8 = 100;
    pub const PARAMETER: u8 = 101;
    pub const SILENCE: u8 = 120;
    pub const RESET: u8 = 121;
    pub const RELEASE: u8 = 123;
    pub const ONE_NOTE: u8 = 126;
}

/// Колесо высоты посередине.
pub const MIDDLE: u16 = 8192;
/// Никакой параметр не выбран.
const NONE: u16 = 0x3FFF;

#[derive(Clone)]
pub struct Channel {
    /// Где стоят ручки.
    pub rulers: [u8; 128],
    pub pressure: u8,
    pub bend: u16,
    /// На сколько полутонов уводит колесо высоты.
    pub reach: f32,
    /// Во сколько раз сильнее обычного дрожит звук от колеса модуляции.
    pub vibrato: f32,
    pub program: u8,
    /// Набор банка, которым играет канал. `None` — в банке такого нет, канал молчит.
    pub set: Option<u32>,
    pub drums: bool,
    /// Настройка канала и всей песни, сотые полутона.
    pub coarse: f32,
    pub fine: f32,
    pub common: f32,
    /// Одна нота за раз: новая гасит прошлую.
    pub single: bool,
    /// Откуда начнёт скользить следующая нота.
    pub last_key: Option<u8>,
    /// Какой параметр крутит ручка 6 — и он из списка самого стандарта или из чужого.
    parameter: u16,
    own: bool,
    data: u16,
}
impl Default for Channel {
    fn default() -> Channel {
        let mut rulers = [0; 128];
        rulers[usize::from(ruler::VOLUME)] = 100;
        rulers[usize::from(ruler::EXPRESSION)] = 127;
        rulers[usize::from(ruler::PAN)] = 64;
        rulers[usize::from(ruler::REVERB)] = 40;
        rulers[70..80].fill(64);
        Channel {
            rulers,
            pressure: 0,
            bend: MIDDLE,
            reach: 2.0,
            vibrato: 1.0,
            program: 0,
            set: None,
            drums: false,
            coarse: 0.0,
            fine: 0.0,
            common: 0.0,
            single: false,
            last_key: None,
            parameter: NONE,
            own: true,
            data: 0,
        }
    }
}
/// Что ещё сделать после поворота ручки.
#[derive(PartialEq)]
pub enum Then {
    Nothing,
    /// Пересчитать голоса канала.
    Turn,
    /// Повернуть вместо этой другую ручку.
    Other(u8, u8),
}
impl Channel {
    pub fn on(&self, pedal: u8) -> bool {
        self.rulers[usize::from(pedal)] >= 64
    }
    pub fn ruler(&self, number: u8) -> u8 {
        self.rulers[usize::from(number)]
    }
    /// На сколько сотых полутона сдвинуты ноты канала.
    pub fn shift(&self) -> f32 {
        (f32::from(self.bend) - f32::from(MIDDLE)) / f32::from(MIDDLE) * self.reach * 100.0 + self.coarse + self.fine + self.common
    }
    /// Номер банка инструментов. Старший байт главнее: младшим пользуются только песни для Yamaha.
    pub fn bank(&self) -> u8 {
        match self.ruler(ruler::BANK) {
            0 => self.ruler(ruler::BANK_LOW),
            bank => bank,
        }
    }
    /// Ручки, за которыми стоят числа самого канала. Педали и «всем замолчать» — дело [`crate::play`].
    pub fn turn(&mut self, number: u8, value: u8) -> Then {
        self.rulers[usize::from(number)] = value;
        let (low, high) = (u16::from(value), u16::from(value) << 7);
        match number {
            ruler::BANK | ruler::GLIDE_TIME | ruler::BANK_LOW..=63 if !matches!(number, ruler::DATA_LOW) => Then::Nothing,
            ruler::ECHO => Then::Nothing,
            ruler::GLIDE_FROM => {
                self.last_key = Some(value);
                Then::Nothing
            }
            ruler::PARAMETER | ruler::OTHER => {
                (self.parameter, self.own) = (self.parameter & 0x7F | high, number == ruler::PARAMETER);
                Then::Nothing
            }
            ruler::PARAMETER_LOW | ruler::OTHER_LOW => {
                (self.parameter, self.own) = (self.parameter & 0x3F80 | low, number == ruler::PARAMETER_LOW);
                Then::Nothing
            }
            ruler::DATA => {
                self.data = self.data & 0x7F | high;
                self.set_parameter(true)
            }
            ruler::DATA_LOW => {
                self.data = self.data & 0x3F80 | low;
                self.set_parameter(false)
            }
            ruler::DATA_UP | ruler::DATA_DOWN => {
                let step = if number == ruler::DATA_UP { 1 } else { -1 };
                let data = i32::from(self.data);
                let data = match self.parameter {
                    _ if !self.own => data + step * 128,
                    2 => data + step * 128,
                    // Размах колеса — полутоны и сотые: сотых бывает не больше ста.
                    0 => {
                        let cents = ((data >> 7) * 100 + (data & 0x7F) + step).max(0);
                        cents / 100 << 7 | cents % 100
                    }
                    _ => data + step,
                };
                self.data = data.clamp(0, 0x3FFF) as u16;
                self.set_parameter(true)
            }
            _ => Then::Turn,
        }
    }
    /// Записать `data` в выбранный параметр. `whole` — пришёл старший байт: у грубых настроек только он и считается.
    fn set_parameter(&mut self, whole: bool) -> Then {
        let high = (self.data >> 7) as u8;
        match (self.own, self.parameter) {
            (true, 0) => self.reach = f32::from(high) + f32::from(self.data & 0x7F) / 100.0,
            (true, 1) => self.fine = (f32::from(self.data) - f32::from(MIDDLE)) / f32::from(MIDDLE) * 100.0,
            (true, 2) if whole => self.coarse = (f32::from(high) - 64.0) * 100.0,
            (true, 5) => self.vibrato = f32::from(self.data) / 64.0,
            // Чужие параметры, которые знают все: у Roland и Yamaha это звуковые ручки, и в General MIDI 2 для них завели номера.
            (false, _) if whole && self.parameter >> 7 == 1 => {
                let other = match self.parameter & 0x7F {
                    0x08 => 76,
                    0x09 => 77,
                    0x0A => 78,
                    0x20 => 74,
                    0x21 => 71,
                    0x63 => 73,
                    0x64 => 75,
                    0x66 => 72,
                    _ => return Then::Nothing,
                };
                return Then::Other(other, high);
            }
            _ => return Then::Nothing,
        }
        Then::Turn
    }
    /// «Вернуть ручки на место». Громкость, панорама, инструмент и настройки при этом остаются — так условились все производители.
    pub fn reset(&mut self) {
        for number in [ruler::MODULATION, ruler::PEDAL, ruler::GLIDE, ruler::MIDDLE_PEDAL, ruler::SOFT_PEDAL] {
            self.rulers[usize::from(number)] = 0;
        }
        self.rulers[usize::from(ruler::EXPRESSION)] = 127;
        (self.pressure, self.bend, self.parameter, self.own, self.data) = (0, MIDDLE, NONE, true, 0);
    }
}
