//! Сведения о файлах, папках и дисках в том виде, в каком их ждёт Windows (MS-FSCC).
use crate::{
    share::is_system,
    tree::{EVERYTHING, ONLY_READ},
    wire::*,
};
use os::{
    abi::*,
    alloc::{string::String, vec::Vec},
    files::Info,
};

/// Диск, который отдаём: том ОС.
#[derive(Clone)]
pub struct Disk {
    pub name: String,
    pub label: String,
    pub read_only: bool,
    pub system: u32,
    /// Есть ли он в списке папок. Диска ОС обычно нет, но по имени открывается и он.
    pub listed: bool,
}
impl Disk {
    pub fn access(&self) -> u32 {
        if self.read_only || is_system(&self.name) { ONLY_READ } else { EVERYTHING }
    }
    /// Больше 4 ГБ файлы на FAT не бывают.
    pub fn file_limit(&self) -> u64 {
        if matches!(self.system, FILES_FAT12 | FILES_FAT16 | FILES_FAT32) { 0xFFFF_FFFF } else { u64::MAX >> 1 }
    }
}

/// Место на диске считаем кусками по 4 КБ. Настоящий размер кластера никому не нужен, но числа должны сходиться.
const UNIT: u64 = 4096;
const SECTOR: u32 = 512;

/// Число, по которому Windows узнаёт, что это тот же самый файл.
pub fn number_of(path: &str) -> u64 {
    crate::tree::key_of(path).bytes().fold(0xCBF2_9CE4_8422_2325, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01B3))
}
pub fn attributes(info: &Info) -> u32 {
    let marks =
        [(FILES_READ_ONLY, 1), (FILES_HIDDEN, 2), (FILES_SYSTEM, 4)].iter().filter(|(mark, _)| info.marks & mark != 0).fold(0, |all, (_, bit)| all | bit);
    marks | if info.folder { 0x10 } else { 0x20 }
}
pub fn marks(attributes: u32) -> u32 {
    [(FILES_READ_ONLY, 1), (FILES_HIDDEN, 2), (FILES_SYSTEM, 4)].iter().filter(|(_, bit)| attributes & bit != 0).fold(0, |all, (mark, _)| all | mark)
}
fn room(info: &Info) -> u64 {
    if info.folder { 0 } else { info.size.next_multiple_of(UNIT) }
}
/// Четыре времени подряд: создан, открывали, записан, изменён. Известно одно.
pub fn times(out: &mut Vec<u8>, info: &Info) {
    for _ in 0..4 {
        out.p64(filetime(info.modified));
    }
}
/// Времена, место на диске, размер, признаки — в этом порядке они идут в ответах CREATE и CLOSE.
pub fn summary(out: &mut Vec<u8>, info: &Info) {
    times(out, info);
    out.p64(room(info));
    out.p64(info.size);
    out.p32(attributes(info));
}

/// Всё, что бывает нужно о файле.
pub struct About<'a> {
    pub info: &'a Info,
    /// Путь внутри диска: «\\ИГРЫ\\file.trd».
    pub name: &'a str,
    pub number: u64,
    pub access: u32,
    pub doomed: bool,
}

fn standard(out: &mut Vec<u8>, about: &About) {
    out.p64(room(about.info));
    out.p64(about.info.size);
    out.p32(1);
    out.extend_from_slice(&[about.doomed.into(), about.info.folder.into(), 0, 0]);
}
fn basic(out: &mut Vec<u8>, info: &Info) {
    times(out, info);
    out.p32(attributes(info));
    out.p32(0);
}
fn long_name(out: &mut Vec<u8>, name: &str) {
    out.p32(name.encode_utf16().count() as u32 * 2);
    out.text(name);
}

/// Сведения о файле. Возвращает и самый короткий возможный ответ: меньше места клиент оставить не может.
pub fn file(class: u8, about: &About) -> Done<(Vec<u8>, usize)> {
    let mut out = Vec::with_capacity(128);
    let info = about.info;
    let mut least = 0;
    match class {
        4 => basic(&mut out, info),
        5 => standard(&mut out, about),
        6 => out.p64(about.number),
        7 | 16 | 17 => out.p32(0), // размер дополнительных свойств, режим, выравнивание
        8 => out.p32(about.access),
        9 => {
            long_name(&mut out, about.name);
            least = 8;
        }
        14 => out.p64(0),
        18 => {
            basic(&mut out, info);
            standard(&mut out, about);
            out.p64(about.number);
            out.p32(0);
            out.p32(about.access);
            out.p64(0);
            out.p32(0);
            out.p32(0);
            long_name(&mut out, about.name);
            least = 104;
        }
        21 => return Err(OBJECT_NAME_NOT_FOUND), // короткого имени нет
        22 if info.folder => {}
        22 => {
            out.p32(0);
            out.p32(14);
            out.p64(info.size);
            out.p64(room(info));
            out.text("::$DATA");
        }
        28 => {
            out.p64(info.size);
            out.zeros(8);
        }
        34 => {
            times(&mut out, info);
            out.p64(room(info));
            out.p64(info.size);
            out.p32(attributes(info));
            out.p32(0);
        }
        35 => {
            out.p32(attributes(info));
            out.p32(0);
        }
        48 => {
            long_name(&mut out, about.name.trim_start_matches('\\'));
            least = 8;
        }
        59 => {
            out.zeros(8);
            out.p64(about.number);
            out.zeros(8);
        }
        _ => return Err(INVALID_INFO_CLASS),
    }
    let least = if least == 0 { out.len() } else { least };
    Ok((out, least))
}

pub fn serial(disk: &Disk) -> u32 {
    number_of(&disk.name) as u32
}
/// Сведения о диске. `space` — размер и свободное место, КБ.
pub fn volume(class: u8, disk: &Disk, space: impl FnOnce() -> Done<(u32, u32)>) -> Done<(Vec<u8>, usize)> {
    let mut out = Vec::with_capacity(64);
    let units = |kbytes: u32| u64::from(kbytes) * 1024 / UNIT;
    let mut least = 0usize;
    match class {
        1 => {
            let label = if disk.label.is_empty() { &disk.name } else { &disk.label };
            out.p64(0);
            out.p32(serial(disk));
            out.p32(label.encode_utf16().count() as u32 * 2);
            out.p16(0);
            out.text(label);
            least = 24;
            out.zeros(least.saturating_sub(out.len()));
        }
        3 | 7 => {
            let (total, free) = space()?;
            out.p64(units(total));
            out.p64(units(free));
            if class == 7 {
                out.p64(units(free));
            }
            out.p32(UNIT as u32 / SECTOR);
            out.p32(SECTOR);
        }
        4 => {
            out.p32(7); // диск
            out.p32(0x20 | if disk.access() == ONLY_READ { 2 } else { 0 });
        }
        5 => {
            let system = match disk.system {
                FILES_FAT12 | FILES_FAT16 => "FAT",
                FILES_EXFAT => "exFAT",
                _ => "FAT32",
            };
            out.p32(2 | 4 | if disk.access() == ONLY_READ { 0x8_0000 } else { 0 }); // имена сохраняют вид букв и бывают на любом языке
            out.p32(255);
            long_name(&mut out, system);
            least = 12;
        }
        11 => {
            for value in [SECTOR, SECTOR, SECTOR, SECTOR, 0, 0, 0] {
                out.p32(value);
            }
        }
        _ => return Err(INVALID_INFO_CLASS),
    }
    let least = if least == 0 { out.len() } else { least };
    Ok((out, least))
}

/// Знаем ли такой вид списка папки.
pub fn lists(class: u8) -> bool {
    matches!(class, 1 | 2 | 3 | 12 | 37 | 38)
}

/// Одна запись списка папки. `false` — такого вида нет.
pub fn entry(out: &mut Vec<u8>, class: u8, name: &str, info: &Info, number: u64) {
    let size = name.encode_utf16().count() as u32 * 2;
    out.p32(0);
    out.p32(0);
    if class != 12 {
        times(out, info);
        out.p64(info.size);
        out.p64(room(info));
        out.p32(attributes(info));
    }
    out.p32(size);
    match class {
        2 => out.p32(0),
        3 => out.zeros(4 + 26), // дополнительные свойства и короткое имя: их нет
        37 => {
            out.zeros(4 + 26 + 2);
            out.p64(number);
        }
        38 => {
            out.zeros(8);
            out.p64(number);
        }
        _ => {}
    }
    out.text(name);
}
