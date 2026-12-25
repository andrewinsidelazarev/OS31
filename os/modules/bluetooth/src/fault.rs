//! Отчего не вышло, чьи это слова, и разбор чужих байтов.
use os::{Error, abi::*, alloc::string::String};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fault {
    /// Отказал контроллер, свой или на той стороне: число из стандарта, том 1, часть F.
    Air(u8),
    /// Устройство не дало величину: число ATT, том 3, часть F, 3.4.1.1.
    Value(u8),
    /// Сопряжение LE прервала та сторона: число SMP, том 3, часть H, 3.5.5.
    Pairing(u8),
    /// Наушники или телефон не согласны: число AVDTP, 8.20.6, или AVRCP.
    Sound(u8),
    /// Ответа не дождались.
    Timeout,
    /// Ответ не по стандарту.
    Odd,
    /// Число не совпало.
    Code,
    /// Отказался человек.
    Person,
    /// Связи больше нет.
    Gone,
    /// Ошибка ОС.
    System(Error),
}
pub type Done<T = ()> = Result<T, Fault>;

impl From<Error> for Fault {
    fn from(why: Error) -> Fault {
        Fault::System(why)
    }
}
impl Fault {
    /// Для человека: `BLUETOOTH_WHY_…`.
    pub fn why(self) -> u32 {
        match self {
            Fault::Air(0x04 | 0x3C | 0x3E) | Fault::Timeout => BLUETOOTH_WHY_SILENT, // не услышало вызова; не начали; соединение не состоялось
            Fault::Air(0x05) | Fault::Pairing(1 | 4 | 0x0B | 0x0C) | Fault::Code => BLUETOOTH_WHY_CODE,
            Fault::Air(0x06) => BLUETOOTH_WHY_FORGOTTEN,
            Fault::Air(0x08 | 0x13 | 0x14 | 0x15 | 0x16 | 0x22) | Fault::Gone => BLUETOOTH_WHY_LOST,
            Fault::Air(_) | Fault::Value(_) | Fault::Pairing(_) | Fault::Sound(_) => BLUETOOTH_WHY_REFUSED,
            Fault::Person => BLUETOOTH_WHY_PERSON,
            Fault::Odd | Fault::System(_) => BLUETOOTH_WHY_STRANGE,
        }
    }
    /// Для программы.
    pub fn error(self) -> Error {
        match self {
            Fault::Timeout | Fault::Air(0x04 | 0x3C | 0x3E) => Error::TIMEOUT,
            Fault::Gone => Error::STOPPED,
            Fault::Value(0x02 | 0x03 | 0x05 | 0x08 | 0x0C | 0x0F) => Error::DENIED, // не читается, не пишется, нужно сопряжение
            Fault::Value(0x01 | 0x0A) => Error::NOT_FOUND,
            Fault::Value(0x07 | 0x0D) => Error::BAD_VALUE,
            Fault::System(why) => why,
            _ => Error::IO,
        }
    }
}

/// Байты от другой стороны. Числа — младшим байтом вперёд. Кончились раньше, чем обещали, — `Odd`.
#[derive(Clone, Copy)]
pub struct Bytes<'a>(pub &'a [u8]);
impl<'a> Bytes<'a> {
    pub fn take(&mut self, size: usize) -> Done<&'a [u8]> {
        let (part, rest) = self.0.split_at_checked(size).ok_or(Fault::Odd)?;
        self.0 = rest;
        Ok(part)
    }
    pub fn array<const N: usize>(&mut self) -> Done<[u8; N]> {
        self.take(N)?.try_into().map_err(|_| Fault::Odd)
    }
    pub fn byte(&mut self) -> Done<u8> {
        self.array().map(|[byte]| byte)
    }
    pub fn word(&mut self) -> Done<u16> {
        self.array().map(u16::from_le_bytes)
    }
    /// Число старшим байтом вперёд: так говорят об услугах и о звуке.
    pub fn big(&mut self) -> Done<u16> {
        self.array().map(u16::from_be_bytes)
    }
}

/// Имя устройства: что прислали, до нуля; лишнее отрезать, испорченные буквы заменить.
pub fn name(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|&byte| byte == 0).unwrap_or(bytes.len()).min(248);
    let mut text = String::from_utf8_lossy(&bytes[..end]).replace(|c: char| c.is_control(), " ");
    text.truncate(text.floor_char_boundary(BLUETOOTH_NAME_SIZE as usize - 1));
    text
}
