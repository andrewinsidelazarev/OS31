//! ZIP: оглавление лежит в конце файла, и по нему сразу видно всё, что внутри. Сами файлы стоят где угодно, перед каждым — свой заголовок.
//!
//! Оглавление ищут с конца: там запись с подписью «PK 5 6». За ней бывает только примечание к архиву, не длиннее 64 КБ. У больших
//! архивов (ZIP64) настоящие числа лежат в ещё одной записи, перед ней.
use crate::codes::{Bits, Feed};
use crate::crc::crc32;
use crate::inflate::inflate;
use os::{Error, Result, alloc::vec::Vec, codec::room};

/// Байты архива с любого места: сколько прочлось. Меньше, чем просили, — файл кончился.
pub type Read<'r> = &'r mut dyn FnMut(u64, &mut [u8]) -> Result<usize>;

/// Файл архива, каким его описывает оглавление.
pub struct Entry {
    /// Имя с папками, байтами.
    pub name: Vec<u8>,
    /// Архиватор сказал, что имя в UTF-8.
    pub utf8: bool,
    /// 0 — без сжатия, 8 — deflate. Остальных модуль не знает.
    pub method: u16,
    /// Закрыт паролем.
    pub locked: bool,
    pub packed: u64,
    pub size: u64,
    /// Дата и время DOS, местные.
    pub dos: u32,
    /// Секунды с 1970 года, если архиватор их записал.
    pub unix: Option<u32>,
    pub crc: u32,
    /// Где в архиве заголовок файла.
    pub at: u64,
}

/// Оглавление: где лежит, сколько в нём байтов и записей.
pub struct Index {
    pub at: u64,
    pub size: u64,
    pub count: u64,
    /// Перед архивом приписано столько байтов: программа, которая сама себя распаковывает. Все места в архиве — без них.
    pub shift: u64,
}

fn half(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(data.get(at..at + 2)?.try_into().ok()?))
}
fn word(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?))
}
fn long(data: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(data.get(at..at + 8)?.try_into().ok()?))
}
/// Прочитать ровно столько: оборванный архив — испорченный.
fn exact(read: Read, at: u64, to: &mut [u8]) -> Result {
    if read(at, to)? == to.len() { Ok(()) } else { Err(Error::BAD_VALUE) }
}

/// Сколько байтов занимает последняя запись архива без примечания.
const TAIL: usize = 22;

/// Найти оглавление архива длиной `size` байтов.
pub fn index(size: u64, read: Read) -> Result<Index> {
    let bad = Error::BAD_VALUE;
    // Почти всегда примечания нет, и хватает последнего килобайта. Не нашлось — смотрим всё место, где оно ещё может быть.
    for span in [1024, TAIL as u64 + 65535] {
        let span = span.min(size);
        let mut tail = room::<u8>(span as usize)?;
        exact(read, size - span, &mut tail)?;
        // Подпись может встретиться и в примечании. Настоящая запись — та, чьё примечание кончается вместе с файлом. Но бывает, что за
        // архив что-то приписали уже потом: тогда берём последнюю, чьё примечание хотя бы помещается.
        let ends = |at: &usize| tail[*at..].starts_with(b"PK\x05\x06").then(|| half(&tail, at + 20)).flatten().map(|note| at + TAIL + usize::from(note));
        let places = || (0..(tail.len() + 1).saturating_sub(TAIL)).rev();
        let found = places().find(|at| ends(at) == Some(tail.len()));
        // В последнем килобайте видно не всё: приписанное ищем, только когда просмотрено всё место.
        let found = found.or_else(|| places().find(|at| (span == size || span > 1024) && ends(at).is_some_and(|end| end < tail.len())));
        let Some(at) = found else { continue };
        let place = size - span + at as u64;
        let mut index = Index {
            at: u64::from(word(&tail, at + 16).ok_or(bad)?),
            size: u64::from(word(&tail, at + 12).ok_or(bad)?),
            count: u64::from(half(&tail, at + 10).ok_or(bad)?),
            shift: 0,
        };
        let mut end = place;
        // ZIP64: перед этой записью — указатель на большую, с восьмибайтными числами.
        let mut pointer = [0; 20];
        if place >= 20 && read(place - 20, &mut pointer)? == 20 && pointer.starts_with(b"PK\x06\x07") {
            let told = long(&pointer, 8).ok_or(bad)?;
            // Если перед архивом что-то приписано, указатель неверен, но запись всё равно стоит прямо перед ним.
            for at in [told, (place - 20).saturating_sub(56)] {
                let mut big = [0; 56];
                if read(at, &mut big)? == 56 && big.starts_with(b"PK\x06\x06") {
                    index.count = long(&big, 32).ok_or(bad)?;
                    index.size = long(&big, 40).ok_or(bad)?;
                    index.at = long(&big, 48).ok_or(bad)?;
                    end = at;
                    break;
                }
            }
        }
        index.shift = end.checked_sub(index.size).and_then(|begin| begin.checked_sub(index.at)).ok_or(bad)?;
        index.at += index.shift;
        return Ok(index);
    }
    Err(bad)
}

/// Запись оглавления по байту `at` от его начала и место следующей. `None` — оглавление кончилось.
pub fn entry(index: &Index, at: u64, read: Read) -> Result<Option<(Entry, u64)>> {
    let bad = Error::BAD_VALUE;
    if at >= index.size {
        return Ok(None);
    }
    let mut head = [0; 46];
    exact(read, index.at + at, &mut head)?;
    if !head.starts_with(b"PK\x01\x02") {
        return Err(bad);
    }
    let of = |at| half(&head, at).map(usize::from).ok_or(bad);
    let (name, extra, note) = (of(28)?, of(30)?, of(32)?);
    let mut rest = room::<u8>(name + extra)?;
    exact(read, index.at + at + 46, &mut rest)?;
    let flags = of(8)?;
    let mut entry = Entry {
        name: rest[..name].to_vec(),
        utf8: flags & 0x800 != 0,
        method: of(10)? as u16,
        locked: flags & 1 != 0,
        packed: u64::from(word(&head, 20).ok_or(bad)?),
        size: u64::from(word(&head, 24).ok_or(bad)?),
        dos: word(&head, 12).ok_or(bad)?,
        unix: None,
        crc: word(&head, 16).ok_or(bad)?,
        at: u64::from(word(&head, 42).ok_or(bad)?),
    };
    // Добавки: [вид][размер][байты]. Испорченный хвост добавок сам файл не портит.
    let mut left = &rest[name..];
    while let (Some(kind), Some(size)) = (half(left, 0), half(left, 2)) {
        let Some(body) = left.get(4..4 + usize::from(size)) else { break };
        left = &left[4 + body.len()..];
        match kind {
            // ZIP64: здесь только те числа, что не влезли в четыре байта, и всегда в этом порядке.
            1 => {
                let mut at = 0;
                for value in [&mut entry.size, &mut entry.packed, &mut entry.at] {
                    if *value == 0xFFFF_FFFF {
                        *value = long(body, at).ok_or(bad)?;
                        at += 8;
                    }
                }
            }
            // Время Unix: первый байт говорит, какие из времён записаны, время изменения — первое.
            0x5455 if body.first().is_some_and(|what| what & 1 != 0) => entry.unix = word(body, 1),
            // Имя в UTF-8 рядом с именем в старой кодировке. Верить ему можно, если с тех пор старое имя не меняли: его сумма записана тут же.
            0x7075 if body.len() > 5 && word(body, 1) == Some(crc32(0, &rest[..name])) => {
                entry.name = body[5..].to_vec();
                entry.utf8 = true;
            }
            _ => {}
        }
    }
    entry.at += index.shift;
    Ok(Some((entry, at + 46 + (name + extra + note) as u64)))
}

/// Байты сжатого файла: читаются из архива кусками.
struct Packed<'r> {
    read: Read<'r>,
    at: u64,
    left: u64,
    block: Vec<u8>,
    /// Сколько байтов куска прочитано и сколько из них взято.
    have: usize,
    used: usize,
    failed: Option<Error>,
}
impl Packed<'_> {
    fn next(&mut self) -> bool {
        let want = self.left.min(self.block.len() as u64) as usize;
        if want == 0 || self.failed.is_some() {
            return false;
        }
        match (self.read)(self.at, &mut self.block[..want]) {
            Ok(0) => false,
            Ok(got) => {
                (self.have, self.used) = (got, 0);
                self.at += got as u64;
                self.left -= got as u64;
                true
            }
            Err(error) => {
                self.failed = Some(error);
                false
            }
        }
    }
}
impl Feed for &mut Packed<'_> {
    #[inline]
    fn byte(&mut self) -> Option<u8> {
        if self.used == self.have && !self.next() {
            return None;
        }
        self.used += 1;
        Some(self.block[self.used - 1])
    }
}

const BLOCK: usize = 16384;

/// Распаковать файл. `put` получает куски и отвечает, нужны ли ещё. Дошли до конца — проверяем размер и сумму: не сошлись, значит, архив
/// испорчен, и всё отданное не годится.
pub fn unpack(entry: &Entry, read: Read, put: &mut dyn FnMut(&[u8]) -> Result<bool>) -> Result {
    let bad = Error::BAD_VALUE;
    if entry.locked {
        return Err(Error::DENIED);
    }
    // Имя и добавки перед самим файлом свои, и длина их бывает другой, чем в оглавлении.
    let mut head = [0; 30];
    exact(read, entry.at, &mut head)?;
    if !head.starts_with(b"PK\x03\x04") {
        return Err(bad);
    }
    let begin = entry.at + 30 + u64::from(half(&head, 26).ok_or(bad)?) + u64::from(half(&head, 28).ok_or(bad)?);
    let mut feed = Packed { read, at: begin, left: entry.packed, block: room(BLOCK)?, have: 0, used: 0, failed: None };
    let (mut sum, mut size, mut enough) = (0, 0u64, false);
    let mut give = |part: &[u8]| -> Result<bool> {
        sum = crc32(sum, part);
        size += part.len() as u64;
        // Байтов больше, чем обещано: дальше читать нечего, испорченный архив мог бы разворачиваться без конца.
        if size > entry.size {
            return Err(bad);
        }
        enough = !put(part)?;
        Ok(!enough)
    };
    match entry.method {
        0 => {
            while feed.next() {
                if !give(&feed.block[..feed.have])? {
                    break;
                }
            }
        }
        8 => {
            let (mut out, mut held, mut wrong) = (room::<u8>(BLOCK)?, 0, None);
            inflate(&mut Bits::new(&mut feed), |byte| {
                out[held] = byte;
                held += 1;
                if held < BLOCK {
                    return true;
                }
                held = 0;
                give(&out).unwrap_or_else(|error| {
                    wrong = Some(error);
                    false
                })
            })?;
            if let Some(error) = wrong {
                return Err(error);
            }
            if held != 0 {
                give(&out[..held])?;
            }
        }
        _ => return Err(Error::NO_OPERATION),
    }
    if let Some(error) = feed.failed {
        return Err(error);
    }
    if enough || size == entry.size && sum == entry.crc { Ok(()) } else { Err(bad) }
}
