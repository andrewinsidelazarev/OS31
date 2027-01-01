//! Устройство архива RAR: один за другим идут блоки — заголовок и данные. Оглавления нет, поэтому список файлов — это проход по всем
//! заголовкам. Заголовков два вида: до RAR 4 числа в них стоят на своих местах, а с RAR 5 длина каждого числа своя.
//!
//! UnRAR source code may be used in any software to handle RAR archives without limitations free of charge, but cannot be used to develop RAR
//! (WinRAR) compatible archiver and to re-create RAR compression algorithm, which is proprietary. Distribution of modified UnRAR source code in
//! separate form or as a part of other software is permitted, provided that full text of this paragraph, starting from "UnRAR source code" words,
//! is included in license, or in documentation if license is not available, and in source code comments of resulting package.
use crate::{bits::Read, crc::crc32, names};
use os::{
    Error, Result,
    alloc::{string::String, vec::Vec},
    codec::{When, room},
};

/// Каким способом сжат файл.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Method {
    Stored,
    One,
    Two,
    Three,
    /// `true` — расстояния, как в RAR 7.
    Five(bool),
    Unknown,
}
/// На что в архиве ссылается файл.
#[derive(Clone, Debug)]
pub enum Link {
    None,
    /// Те же данные, что у файла с этим именем: он в архиве раньше.
    Same(Vec<u8>),
    /// Ярлык на что-то снаружи архива.
    Outside,
}
pub struct File {
    pub name: String,
    pub size: u64,
    pub when: When,
    pub folder: bool,
    pub locked: bool,
    /// Файл поделён между томами: здесь только часть.
    pub split: bool,
    pub link: Link,
    pub method: Method,
    /// Продолжает прошлый: распаковать его можно только после того.
    pub solid: bool,
    /// Словарь: дальше этого числа байтов назад ссылок не бывает.
    pub reach: u64,
    pub crc: Option<u32>,
    pub blake: Option<[u8; 32]>,
    /// Имя, как оно записано: по нему ищут `Link::Same`.
    pub raw: Vec<u8>,
}
/// Блок архива.
pub struct Block {
    pub kind: Kind,
    /// Где данные и сколько их.
    pub data: u64,
    pub packed: u64,
    /// Где следующий блок.
    pub next: u64,
}
pub enum Kind {
    /// Начало архива: `true` — непрерывный.
    Main(bool),
    File(File),
    End,
    Other,
}
/// Какие заголовки в архиве.
#[derive(Clone, Copy, PartialEq)]
pub enum Version {
    Four,
    Five,
}

/// Длиннее заголовков не бывает.
const LONGEST: usize = 2 << 20;

/// Узнать архив. Ответ — вид заголовков и место первого.
pub fn begin(read: Read) -> Result<(Version, u64)> {
    let mut sign = [0; 8];
    read(0, &mut sign)?;
    match &sign {
        [b'R', b'a', b'r', b'!', 0x1A, 7, 0, _] => Ok((Version::Four, 7)),
        [b'R', b'a', b'r', b'!', 0x1A, 7, 1, 0] => Ok((Version::Five, 8)),
        _ => Err(Error::BAD_VALUE),
    }
}
/// Блок, который стоит на этом месте. `None` — архив кончился.
pub fn block(version: Version, at: u64, read: Read) -> Result<Option<Block>> {
    match version {
        Version::Four => four(at, read),
        Version::Five => five(at, read),
    }
}

/// Числа заголовка по порядку. Кончились раньше времени — заголовок испорчен.
struct Fields<'h> {
    head: &'h [u8],
}
impl<'h> Fields<'h> {
    fn bytes(&mut self, count: usize) -> Result<&'h [u8]> {
        self.head.split_off(..count).ok_or(Error::BAD_VALUE)
    }
    fn byte(&mut self) -> Result<u8> {
        Ok(self.bytes(1)?[0])
    }
    fn half(&mut self) -> Result<u16> {
        self.bytes(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
    }
    fn word(&mut self) -> Result<u32> {
        self.bytes(4).map(|four| u32::from_le_bytes([four[0], four[1], four[2], four[3]]))
    }
    /// Число RAR 5: по семь разрядов в байте, старший разряд — «это ещё не всё».
    fn number(&mut self) -> Result<u64> {
        let mut number = 0;
        for at in 0..10 {
            let byte = self.byte()?;
            number |= u64::from(byte & 0x7F) << (at * 7);
            if byte & 0x80 == 0 {
                return Ok(number);
            }
        }
        Err(Error::BAD_VALUE)
    }
    fn size(&mut self) -> Result<usize> {
        usize::try_from(self.number()?).map_err(|_| Error::BAD_VALUE)
    }
}
fn exact(read: Read, at: u64, to: &mut [u8]) -> Result {
    if read(at, to)? == to.len() { Ok(()) } else { Err(Error::BAD_VALUE) }
}

fn four(at: u64, read: Read) -> Result<Option<Block>> {
    let mut start = [0; 7];
    // До RAR 3 конец архива ничем не отмечали.
    match read(at, &mut start)? {
        0 => return Ok(None),
        7 => {}
        _ => return Err(Error::BAD_VALUE),
    }
    let (kind, flags) = (start[2], u16::from_le_bytes([start[3], start[4]]));
    let size = usize::from(u16::from_le_bytes([start[5], start[6]]));
    let mut head = room::<u8>(size.checked_sub(7).ok_or(Error::BAD_VALUE)?)?;
    exact(read, at + 7, &mut head)?;
    // Сумма — половина CRC-32. У главного заголовка с примечанием она считается только по началу, а у файла с примечанием и у совсем старых
    // служебных блоков бывает какой угодно.
    let covered = if kind == 0x73 && flags & 2 != 0 { head.len().min(6) } else { head.len() };
    let checked = match kind {
        0x74 => flags & 8 == 0,
        0x73 | 0x7A | 0x7B => true,
        _ => false,
    };
    if checked && crc32(crc32(0, &start[2..]), &head[..covered]) as u16 != u16::from_le_bytes([start[0], start[1]]) {
        return Err(Error::BAD_VALUE);
    }
    let mut fields = Fields { head: &head };
    let mut packed = if flags & 0x8000 != 0 || kind == 0x74 { u64::from(fields.word()?) } else { 0 };
    let what = match kind {
        0x73 if flags & 0x80 != 0 => return Err(Error::DENIED),
        0x73 => Kind::Main(flags & 8 != 0),
        0x74 => {
            let (file, high) = four_file(flags, &mut fields)?;
            packed |= u64::from(high) << 32;
            Kind::File(file)
        }
        0x7B => Kind::End,
        _ => Kind::Other,
    };
    let data = at + size as u64;
    Ok(Some(Block { kind: what, data, packed, next: data.checked_add(packed).ok_or(Error::BAD_VALUE)? }))
}
/// Файл и старшая половина размера его данных.
fn four_file(flags: u16, fields: &mut Fields) -> Result<(File, u32)> {
    let mut size = u64::from(fields.word()?);
    let system = fields.byte()?;
    let (crc, dos) = (fields.word()?, fields.word()?);
    let (version, method) = (fields.byte()?, fields.byte()?);
    let long = usize::from(fields.half()?);
    let marks = fields.word()?;
    let mut high = 0;
    if flags & 0x100 != 0 {
        high = fields.word()?;
        size |= u64::from(fields.word()?) << 32;
    }
    let raw = fields.bytes(long)?;
    let folder = flags & 0xE0 == 0xE0 || version < 20 && marks & 0x10 != 0;
    // Ярлык Unix: в данных — куда он ведёт.
    let outside = matches!(system, 3 | 5) && marks & 0xF000 == 0xA000;
    let method = match (method, version) {
        (0x30, _) => Method::Stored,
        (0x31..=0x35, 13..=15) => Method::One,
        (0x31..=0x35, 20 | 26) => Method::Two,
        (0x31..=0x35, 29) => Method::Three,
        _ => Method::Unknown,
    };
    let file = File {
        name: four_name(raw, flags & 0x200 != 0),
        size,
        when: When::Dos(dos),
        folder,
        locked: flags & 4 != 0,
        split: flags & 3 != 0,
        link: if outside { Link::Outside } else { Link::None },
        method,
        solid: flags & 0x10 != 0,
        reach: 0x1_0000 << (flags >> 5 & 7),
        crc: Some(crc),
        blake: None,
        raw: Vec::from(raw),
    };
    Ok((file, high))
}
/// Имя из заголовка RAR 3 и 4: байтами старой кодировки, а если этого мало — то ещё и разностью между ними и Юникодом.
fn four_name(raw: &[u8], wide: bool) -> String {
    let zero = raw.iter().position(|&byte| byte == 0).filter(|_| wide);
    let short = &raw[..zero.unwrap_or(raw.len())];
    let decoded = zero.and_then(|zero| four_wide(short, &raw[zero + 1..]));
    // Нет разности — значит, имя сразу в UTF-8.
    decoded.unwrap_or_else(|| names::name(short, wide && zero.is_none(), false))
}
fn four_wide(short: &[u8], packed: &[u8]) -> Option<String> {
    let mut bytes = packed.iter().copied();
    let page = u16::from(bytes.next()?) << 8;
    let (mut signs, mut flags, mut left) = (Vec::<u16>::new(), 0u8, 0);
    // Разность оборвалась — берём то, что вышло.
    let mut step = || -> Option<()> {
        if left == 0 {
            (flags, left) = (bytes.next()?, 4);
        }
        match flags >> 6 {
            0 => signs.push(u16::from(bytes.next()?)),
            1 => signs.push(u16::from(bytes.next()?) | page),
            2 => {
                let low = u16::from(bytes.next()?);
                signs.push(low | u16::from(bytes.next()?) << 8);
            }
            // Несколько букв подряд — как в коротком имени или сдвинутые на одно и то же число.
            _ => {
                let count = bytes.next()?;
                let shift = if count & 0x80 != 0 { Some(bytes.next()?) } else { None };
                for _ in 0..(count & 0x7F) + 2 {
                    let Some(&byte) = short.get(signs.len()) else { break };
                    signs.push(shift.map_or(u16::from(byte), |shift| u16::from(byte.wrapping_add(shift)) | page));
                }
            }
        }
        (flags, left) = (flags << 2, left - 1);
        Some(())
    };
    while step().is_some() {}
    if signs.is_empty() { None } else { Some(String::from_utf16_lossy(&signs)) }
}

fn five(at: u64, read: Read) -> Result<Option<Block>> {
    let mut start = [0; 7];
    let have = read(at, &mut start)?;
    if have == 0 {
        return Ok(None);
    }
    let mut fields = Fields { head: &start[..have] };
    let sum = fields.word()?;
    let long = fields.head.len();
    let size = fields.size()?;
    let long = long - fields.head.len();
    if size == 0 || size > LONGEST {
        return Err(Error::BAD_VALUE);
    }
    let mut head = room::<u8>(size)?;
    exact(read, at + 4 + long as u64, &mut head)?;
    if crc32(crc32(0, &start[4..4 + long]), &head) != sum {
        return Err(Error::BAD_VALUE);
    }
    let mut fields = Fields { head: &head };
    let (kind, flags) = (fields.number()?, fields.number()?);
    let extra = if flags & 1 != 0 { fields.size()? } else { 0 };
    let packed = if flags & 2 != 0 { fields.number()? } else { 0 };
    // Дополнительные записи стоят в конце заголовка.
    let extra = Fields { head: fields.head.split_off(fields.head.len().checked_sub(extra).ok_or(Error::BAD_VALUE)?..).unwrap_or_default() };
    let kind = match kind {
        1 => Kind::Main(fields.number()? & 4 != 0),
        2 => Kind::File(five_file(flags, &mut fields, extra)?),
        // Зашифрованы сами заголовки: без пароля не узнать даже имён.
        4 => return Err(Error::DENIED),
        5 => Kind::End,
        _ => Kind::Other,
    };
    let data = at + 4 + long as u64 + size as u64;
    Ok(Some(Block { kind, data, packed, next: data.checked_add(packed).ok_or(Error::BAD_VALUE)? }))
}
fn five_file(block: u64, fields: &mut Fields, mut extra: Fields) -> Result<File> {
    let flags = fields.number()?;
    let size = fields.number()?;
    fields.number()?; // атрибуты
    let mut when = if flags & 2 != 0 { When::Exact(fields.word()?) } else { When::Unknown };
    let crc = if flags & 4 != 0 { Some(fields.word()?) } else { None };
    let packing = fields.number()?;
    fields.number()?; // система
    let long = fields.size()?;
    let raw = fields.bytes(long)?;
    let (version, method) = (packing & 0x3F, packing >> 7 & 7);
    let method = match (method, version) {
        // Размер неизвестен: так пишут, сжимая с ленты. На дисках таких архивов не бывает.
        _ if flags & 8 != 0 => Method::Unknown,
        (0, _) => Method::Stored,
        (1..=5, 0) => Method::Five(false),
        // Архив вида RAR 7 может быть сжат, как в RAR 5.
        (1..=5, 1) => Method::Five(packing & 0x10_0000 == 0),
        _ => Method::Unknown,
    };
    let mut reach = 0x2_0000u64 << (packing >> 10 & if version == 0 { 0xF } else { 0x1F });
    if version == 1 {
        reach += reach / 32 * (packing >> 15 & 0x1F);
    }
    let (mut locked, mut link, mut blake) = (false, Link::None, None);
    while !extra.head.is_empty() {
        let size = extra.size()?;
        let mut record = Fields { head: extra.bytes(size)? };
        match record.number()? {
            1 => locked = true,
            2 if record.number()? == 0 => blake = record.bytes(32)?.try_into().ok(),
            3 => {
                // Время точнее: в секундах Unix или в десятимиллионных долях секунды с 1601 года.
                let kinds = record.number()?;
                if kinds & 2 != 0 {
                    let low = record.word()?;
                    let seconds = if kinds & 1 != 0 {
                        Some(low)
                    } else {
                        ((u64::from(record.word()?) << 32 | u64::from(low)) / 10_000_000)
                            .checked_sub(11_644_473_600)
                            .and_then(|seconds| seconds.try_into().ok())
                    };
                    when = seconds.map_or(when, When::Exact);
                }
            }
            5 => {
                let kind = record.number()?;
                record.number()?;
                let long = record.size()?;
                // 4 — жёсткая ссылка, 5 — копия: то и другое — файл из этого же архива.
                link = if matches!(kind, 4 | 5) { Link::Same(Vec::from(record.bytes(long)?)) } else { Link::Outside };
            }
            _ => {}
        }
    }
    Ok(File {
        name: names::name(raw, true, false),
        size,
        when,
        folder: flags & 1 != 0,
        locked,
        split: block & 0x18 != 0,
        link,
        method,
        solid: packing & 0x40 != 0,
        reach,
        crc,
        blake,
        raw: Vec::from(raw),
    })
}
