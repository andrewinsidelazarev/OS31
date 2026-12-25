//! Числа и строки в сообщениях SMB, коды состояний Windows (NTSTATUS). Все числа — младшим байтом вперёд, строки — UTF-16.
use os::{
    Error,
    alloc::{string::String, vec::Vec},
};

/// Итог работы: ошибка — код состояния Windows, он и уйдёт клиенту.
pub type Done<T = ()> = Result<T, u32>;

macro_rules! statuses { ($($name:ident = $value:literal,)*) => { $(pub const $name: u32 = $value;)* } }
statuses! {
    SUCCESS = 0,
    PENDING = 0x103,
    NOTIFY_CLEANUP = 0x10B,
    NOTIFY_ENUM_DIR = 0x10C,
    BUFFER_OVERFLOW = 0x8000_0005,
    NO_MORE_FILES = 0x8000_0006,
    INVALID_INFO_CLASS = 0xC000_0003,
    INFO_LENGTH_MISMATCH = 0xC000_0004,
    INVALID_PARAMETER = 0xC000_000D,
    NO_SUCH_FILE = 0xC000_000F,
    INVALID_DEVICE_REQUEST = 0xC000_0010,
    END_OF_FILE = 0xC000_0011,
    NO_MEDIA_IN_DEVICE = 0xC000_0013,
    MORE_PROCESSING_REQUIRED = 0xC000_0016,
    ACCESS_DENIED = 0xC000_0022,
    OBJECT_NAME_INVALID = 0xC000_0033,
    OBJECT_NAME_NOT_FOUND = 0xC000_0034,
    OBJECT_NAME_COLLISION = 0xC000_0035,
    OBJECT_PATH_NOT_FOUND = 0xC000_003A,
    SHARING_VIOLATION = 0xC000_0043,
    FILE_LOCK_CONFLICT = 0xC000_0054,
    LOCK_NOT_GRANTED = 0xC000_0055,
    DELETE_PENDING = 0xC000_0056,
    PRIVILEGE_NOT_HELD = 0xC000_0061,
    LOGON_FAILURE = 0xC000_006D,
    RANGE_NOT_LOCKED = 0xC000_007E,
    DISK_FULL = 0xC000_007F,
    FILE_INVALID = 0xC000_0098,
    INSUFFICIENT_RESOURCES = 0xC000_009A,
    MEDIA_WRITE_PROTECTED = 0xC000_00A2,
    FILE_IS_A_DIRECTORY = 0xC000_00BA,
    NOT_SUPPORTED = 0xC000_00BB,
    NETWORK_NAME_DELETED = 0xC000_00C9,
    BAD_NETWORK_NAME = 0xC000_00CC,
    REQUEST_NOT_ACCEPTED = 0xC000_00D0,
    PIPE_EMPTY = 0xC000_00D9,
    UNEXPECTED_IO_ERROR = 0xC000_00E9,
    DIRECTORY_NOT_EMPTY = 0xC000_0101,
    NOT_A_DIRECTORY = 0xC000_0103,
    TOO_MANY_OPENED_FILES = 0xC000_011F,
    CANCELLED = 0xC000_0120,
    CANNOT_DELETE = 0xC000_0121,
    FILE_CLOSED = 0xC000_0128,
    FS_DRIVER_REQUIRED = 0xC000_019C,
    USER_SESSION_DELETED = 0xC000_0203,
    FILE_TOO_LARGE = 0xC000_0904,
}

/// Ошибка ОС на языке Windows.
pub fn status_of(error: Error) -> u32 {
    match error {
        Error::NOT_FOUND => OBJECT_NAME_NOT_FOUND,
        Error::EXISTS => OBJECT_NAME_COLLISION,
        Error::BUSY => SHARING_VIOLATION,
        Error::NO_SPACE => DISK_FULL,
        Error::NO_MEDIA => NO_MEDIA_IN_DEVICE,
        Error::READ_ONLY => MEDIA_WRITE_PROTECTED,
        Error::DENIED => ACCESS_DENIED,
        Error::BAD_VALUE => OBJECT_NAME_INVALID,
        Error::TOO_BIG => FILE_TOO_LARGE,
        Error::NO_MEMORY | Error::FULL => INSUFFICIENT_RESOURCES,
        Error::CHANGED | Error::BAD_HANDLE => FILE_INVALID,
        Error::NO_OPERATION => NOT_SUPPORTED,
        _ => UNEXPECTED_IO_ERROR,
    }
}

// ---- Читать ----

fn bytes<const N: usize>(data: &[u8], at: usize) -> Done<[u8; N]> {
    data.get(at..).and_then(|rest| rest.first_chunk()).copied().ok_or(INVALID_PARAMETER)
}
pub fn u16_at(data: &[u8], at: usize) -> Done<u16> {
    bytes(data, at).map(u16::from_le_bytes)
}
pub fn u32_at(data: &[u8], at: usize) -> Done<u32> {
    bytes(data, at).map(u32::from_le_bytes)
}
pub fn u64_at(data: &[u8], at: usize) -> Done<u64> {
    bytes(data, at).map(u64::from_le_bytes)
}
/// Кусок сообщения: где начинается и сколько байтов. Пустой может «начинаться» где угодно.
pub fn part(data: &[u8], at: usize, size: usize) -> Done<&[u8]> {
    if size == 0 { Ok(&[]) } else { data.get(at..).and_then(|rest| rest.get(..size)).ok_or(INVALID_PARAMETER) }
}
pub fn text(utf16: &[u8]) -> Done<String> {
    let (units, []) = utf16.as_chunks::<2>() else { return Err(INVALID_PARAMETER) };
    char::decode_utf16(units.iter().map(|&unit| u16::from_le_bytes(unit))).collect::<Result<_, _>>().map_err(|_| OBJECT_NAME_INVALID)
}

// ---- Писать ----

pub trait Put {
    fn p16(&mut self, value: u16);
    fn p32(&mut self, value: u32);
    fn p64(&mut self, value: u64);
    fn zeros(&mut self, count: usize);
    fn text(&mut self, text: &str);
    /// Дополнить нулями, чтобы от `start` было целое число кусков по `step`.
    fn align(&mut self, start: usize, step: usize);
    fn set16(&mut self, at: usize, value: u16);
    fn set32(&mut self, at: usize, value: u32);
}
impl Put for Vec<u8> {
    fn p16(&mut self, value: u16) {
        self.extend_from_slice(&value.to_le_bytes());
    }
    fn p32(&mut self, value: u32) {
        self.extend_from_slice(&value.to_le_bytes());
    }
    fn p64(&mut self, value: u64) {
        self.extend_from_slice(&value.to_le_bytes());
    }
    fn zeros(&mut self, count: usize) {
        self.resize(self.len() + count, 0);
    }
    fn text(&mut self, text: &str) {
        text.encode_utf16().for_each(|unit| self.p16(unit));
    }
    fn align(&mut self, start: usize, step: usize) {
        self.zeros((self.len() - start).next_multiple_of(step) - (self.len() - start));
    }
    fn set16(&mut self, at: usize, value: u16) {
        self[at..at + 2].copy_from_slice(&value.to_le_bytes());
    }
    fn set32(&mut self, at: usize, value: u32) {
        self[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
}
pub fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

/// Секунды с 1970 года → время Windows: по 100 наносекунд с 1601 года. Неизвестное — начало 1980-го, раньше у FAT не бывает.
pub fn filetime(seconds: u32) -> u64 {
    (u64::from(if seconds == 0 { 315_532_800 } else { seconds }) + 11_644_473_600) * 10_000_000
}
/// Обратно. `None` — время менять не просят (0, −1, −2) или в 32 бита оно не влезает.
pub fn seconds(filetime: u64) -> Option<u32> {
    if filetime == 0 || filetime >= u64::MAX - 1 { None } else { u32::try_from((filetime / 10_000_000).checked_sub(11_644_473_600)?).ok() }
}
