//! Файл PSID или RSID: заголовок, а за ним — программа для Commodore 64.
use crate::chip::Side;
use os::alloc::{string::String, vec::Vec};

/// Микросхема SID: где её регистры в окне ввода-вывода и какая она.
pub struct ChipAbout {
    pub base: usize,
    /// Старая модель, 6581: у неё другой фильтр и искажённые уровни.
    pub old: bool,
    pub side: Side,
}

pub struct File {
    /// RSID: песня сама ведёт таймеры и прерывания.
    pub real: bool,
    /// Для американских C64: там экран обновляется шестьдесят раз в секунду.
    pub american: bool,
    pub digi: bool,
    /// Куда положить программу и откуда начать; что звать дальше, 0 — песня решит сама.
    pub load: u16,
    pub start: u16,
    pub play: u16,
    pub songs: u16,
    /// Главная песня, с нуля.
    pub first: u16,
    /// По биту на песню: темп задаёт таймер, а не экран.
    pub timers: u32,
    pub chips: Vec<ChipAbout>,
    pub title: String,
    pub author: String,
    /// Год и кто выпустил.
    pub year: String,
    pub released: String,
    pub data: Vec<u8>,
}

/// Файл с четырьмя микросхемами: у него свой вид заголовка.
const MANY: u16 = 0x4E;

impl File {
    pub fn read(mut data: Vec<u8>) -> Option<File> {
        let real = match data.get(..4)? {
            b"PSID" => false,
            b"RSID" => true,
            _ => return None,
        };
        let word = |at: usize| Some(u16::from_be_bytes([*data.get(at)?, *data.get(at + 1)?]));
        let text = |at: usize| Some(data.get(at..at + 32)?.iter().take_while(|&&sign| sign != 0).map(|&sign| char::from(sign)).collect::<String>());
        let (version, mut body) = (word(4)?, usize::from(word(6)?));
        // Настоящих заголовков два размера, у файлов с четырьмя микросхемами — до 0x82.
        if !(0x76..=0x100).contains(&body) {
            return None;
        }
        let flags = if version >= 2 { word(0x76)? } else { 0 };
        // Песни редактора Compute! и программы на Бейсике без самого редактора и Бейсика не играют.
        if flags & 1 != 0 || real && flags & 2 != 0 {
            return None;
        }
        let mut load = word(8)?;
        if load == 0 {
            load = word(body)?.swap_bytes(); // адрес стоит перед самой программой, как в файлах C64
            body += 2;
        }
        let start = match word(10)? {
            0 => load,
            start => start,
        };
        let songs = word(14)?.clamp(1, 256);
        let (title, author, released) = (text(0x16)?, text(0x36)?, text(0x56)?);
        let (year, released) = split_year(&released);
        let file = File {
            real,
            american: flags >> 2 & 3 == 2,
            digi: !real && flags & 2 != 0,
            load,
            start,
            play: word(12)?,
            songs,
            first: word(16)?.checked_sub(1).filter(|&first| first < songs).unwrap_or(0),
            timers: u32::from(word(18)?) << 16 | u32::from(word(20)?),
            chips: chips(version, flags, |at| data.get(at).copied().filter(|_| version >= 3 && at < body).unwrap_or(0)),
            title,
            author,
            year,
            released,
            data: Vec::new(),
        };
        data.drain(..body.min(data.len()));
        (!data.is_empty()).then_some(File { data, ..file })
    }
}

/// «1987 Ocean» — год и издатель. У года последняя цифра бывает неизвестна: «198?».
fn split_year(released: &str) -> (String, String) {
    let year = released.get(..4).filter(|year| matches!(year.as_bytes(), [b'1' | b'2', b'0' | b'9', b'0'..=b'9' | b'?', b'0'..=b'9' | b'?']));
    match year {
        Some(year) => {
            // «1987-88 Ocean»: второй год — не часть имени.
            let rest = released[4..].trim_start_matches(|sign: char| sign == '-' || sign == '/' || sign == '?' || sign.is_ascii_digit());
            (year.into(), rest.trim().into())
        }
        None => (String::new(), released.trim().into()),
    }
}

/// Какие микросхемы нужны песне. Вторая и третья играют с боков, единственная — посередине.
fn chips(version: u16, flags: u16, byte: impl Fn(usize) -> u8) -> Vec<ChipAbout> {
    // Модель: 1 — старая, 2 — новая, 3 — любая. Не сказано — у первой старая, у остальных — как у первой.
    let old = |model: u16, usual: bool| if model & 3 == 0 { usual } else { model & 3 == 1 };
    let first = old(flags >> 4, true);
    let many = version == MANY;
    let side = |flags: u8| match flags >> 6 {
        0 => Side::Left,
        1 => Side::Right,
        _ => Side::Middle,
    };
    let mut chips = Vec::new();
    chips.push(ChipAbout { base: 0x400, old: first, side: if many { side((flags >> 8) as u8) } else { Side::Left } });
    // Адрес — средние две цифры: 0x42 — $D420.
    let mut add = |address: u8, old: bool, side: Side| {
        if matches!(address, 0x42..=0x7F | 0xE0..=0xFE) && address & 1 == 0 {
            chips.push(ChipAbout { base: usize::from(address) << 4, old, side });
        }
    };
    if many {
        for at in [0x7A, 0x7C, 0x7E] {
            let flags = byte(at + 1);
            add(byte(at), old(u16::from(flags) >> 4, first), side(flags));
        }
    } else {
        add(byte(0x7A), old(flags >> 6, first), Side::Right);
        add(byte(0x7B), old(flags >> 8, first), Side::Middle);
    }
    if let [only] = &mut chips[..] {
        only.side = Side::Middle;
    }
    chips
}
