//! TAR: файлы лежат друг за другом. Перед каждым — заголовок в 512 байтов, а сам файл дополнен нулями до целого числа таких кусков. Числа в
//! заголовке записаны буквами, в восьмеричном виде: «0000644». Два пустых куска — конец.
//!
//! Имя в заголовке — не длиннее ста байтов. Длинные придумали записывать по-разному: у GNU перед файлом стоит запись «L» с именем вместо
//! содержимого, а в новом виде (pax) — запись «x» со строками «27 path=папка/имя».
use os::{
    Error, Result,
    alloc::{vec, vec::Vec},
};

const BLOCK: u64 = 512;
/// Имён и примет длиннее не бывает: дальше — уже испорченный архив.
const WORDS: u64 = 65536;

/// Откуда читать: с места `at` столько, сколько есть.
pub trait Read {
    fn read(&mut self, at: u64, to: &mut [u8]) -> Result<usize>;
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum What {
    File,
    Folder,
    /// Ссылка на другой файл или файл с дырами: видно, что он есть, а достать его мы не умеем.
    Other,
}
pub struct Entry {
    pub name: Vec<u8>,
    /// Так записано по правилам pax: имя точно в UTF-8.
    pub utf8: bool,
    pub what: What,
    pub size: u64,
    pub time: u32,
    /// Где начинается содержимое.
    pub from: u64,
}

fn until_zero(bytes: &[u8]) -> &[u8] {
    bytes.split(|byte| *byte == 0).next().unwrap_or(bytes)
}
/// Число из заголовка. Большое GNU пишет не буквами, а обычными байтами — тогда у первого поднят старший разряд.
fn number(field: &[u8]) -> Option<u64> {
    if field[0] & 0x80 != 0 {
        let start = u64::from(field[0] & 0x7F);
        return field[1..].iter().try_fold(start, |all, byte| all.checked_mul(256)?.checked_add(u64::from(*byte)));
    }
    let digits = field.iter().skip_while(|byte| **byte == b' ').take_while(|byte| !matches!(byte, 0 | b' '));
    digits.into_iter().try_fold(0u64, |all, digit| if (b'0'..=b'7').contains(digit) { all.checked_mul(8)?.checked_add(u64::from(digit - b'0')) } else { None })
}
/// Заголовок ли это: сумма всех его байтов записана в нём самом, а на её месте при счёте стоят пробелы.
fn sound(head: &[u8; 512]) -> bool {
    let sum = |value: fn(u8) -> i64| -> i64 { head.iter().enumerate().map(|(at, byte)| if (148..156).contains(&at) { 32 } else { value(*byte) }).sum() };
    // Старые программы складывали байты как числа со знаком: сумма у них другая, если имя русское.
    number(&head[148..156]).is_some_and(|told| told != 0 && (told as i64 == sum(i64::from) || told as i64 == sum(|byte| i64::from(byte as i8))))
}
/// Начинается ли с этого TAR. Пустой — одни нули — тоже он.
pub fn here(from: &mut impl Read) -> Result<bool> {
    let mut head = [0; 512];
    Ok(from.read(0, &mut head)? == 512 && (sound(&head) || head == [0; 512]))
}

/// Содержимое служебной записи.
fn words(from: &mut impl Read, at: u64, size: u64) -> Result<Vec<u8>> {
    if size > WORDS {
        return Err(Error::BAD_VALUE);
    }
    let mut data = vec![0; size as usize];
    if from.read(at, &mut data)? < data.len() { Err(Error::BAD_VALUE) } else { Ok(data) }
}
/// Приметы pax: «ДЛИНА ИМЯ=ЗНАЧЕНИЕ\n», длина — вместе с собой и переводом строки.
fn marks(text: &[u8], mut each: impl FnMut(&[u8], &[u8])) {
    let mut rest = text;
    while let Some(space) = rest.iter().position(|byte| *byte == b' ') {
        let long = core::str::from_utf8(&rest[..space]).ok().and_then(|long| long.parse::<usize>().ok()).unwrap_or(0);
        let Some(line) = rest.get(space + 1..long).and_then(|line| line.strip_suffix(b"\n")) else { return };
        if let Some(equal) = line.iter().position(|byte| *byte == b'=') {
            each(&line[..equal], &line[equal + 1..]);
        }
        rest = &rest[long..];
    }
}
/// Десятичное число: «1767139200.25» — доли секунды не нужны.
fn decimal(text: &[u8]) -> Option<u64> {
    core::str::from_utf8(text).ok()?.split('.').next()?.parse().ok()
}

/// Следующий файл или папка; `at` — где искать, и там же — откуда искать дальше. Устройства пропускаем: на наших дисках их не бывает.
pub fn entry(from: &mut impl Read, at: &mut u64) -> Result<Option<Entry>> {
    let (mut name, mut utf8, mut size, mut time) = (None, false, None, None);
    loop {
        let mut head = [0; 512];
        let got = from.read(*at, &mut head)?;
        // Концом служат пустые куски, но многие программы их не дописывают.
        if got == 0 || got == 512 && head == [0; 512] {
            return Ok(None);
        }
        if got < 512 || !sound(&head) {
            return Err(Error::BAD_VALUE);
        }
        let kind = head[156];
        let told = number(&head[124..136]).ok_or(Error::BAD_VALUE)?;
        let start = at.checked_add(BLOCK).ok_or(Error::BAD_VALUE)?;
        let service = matches!(kind, b'L' | b'K' | b'x' | b'g' | b'X');
        // Папки и ссылки места не занимают, даже если размер назван.
        let long = match kind {
            _ if service => told,
            b'1'..=b'6' => 0,
            _ => size.unwrap_or(told),
        };
        *at = long.checked_next_multiple_of(BLOCK).and_then(|long| start.checked_add(long)).ok_or(Error::BAD_VALUE)?;
        match kind {
            b'L' => name = Some(until_zero(&words(from, start, told)?).to_vec()),
            b'x' | b'X' => marks(&words(from, start, told)?, |key, value| match key {
                b"path" => (name, utf8) = (Some(value.to_vec()), true),
                b"size" => size = decimal(value),
                b"mtime" => time = decimal(value),
                _ => {}
            }),
            b'K' | b'g' => {}
            0 | b'0'..=b'2' | b'5' | b'7' | b'S' => {
                let name = name.take().unwrap_or_else(|| {
                    // Имя подлиннее стандарт ustar делит на две части: папки — в поле в конце заголовка.
                    let (last, folders) = (until_zero(&head[..100]), until_zero(&head[345..500]));
                    let new = &head[257..263] == b"ustar\0" && !folders.is_empty();
                    if new { [folders, last].join(&b'/') } else { last.to_vec() }
                });
                let what = match kind {
                    b'1' | b'2' | b'S' => What::Other,
                    b'5' => What::Folder,
                    _ if name.ends_with(b"/") => What::Folder,
                    _ => What::File,
                };
                let time = time.or_else(|| number(&head[136..148])).and_then(|time| u32::try_from(time).ok()).unwrap_or(0);
                return Ok(Some(Entry { name, utf8, what, size: if what == What::File { long } else { 0 }, time, from: start }));
            }
            _ => (name, utf8, size, time) = (None, false, None, None),
        }
    }
}
