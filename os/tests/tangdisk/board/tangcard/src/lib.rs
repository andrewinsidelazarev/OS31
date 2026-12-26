//! Проверка карты Tang на плате, с настоящей картой. Читает образы ядер и пишет в журнал их суммы CRC32 — сверить с такими же файлами на
//! ПК. Потом дважды проходит свой временный файл: записать, прочитать, сравнить. Файл за собой убирает, остальных не трогает.
//!
//!   tools/build.ps1 -Extra <полный путь к tests/tangdisk/board>, затем tools/send.ps1. После проверки поставить обычную сборку.
#![no_std]

use core::time::Duration;
use os::{Result, abi::*, alloc::vec, files::Files, info, warn};

os::program!(main);

const TEMPORARY: &str = "/tang/tmp/OS31TEST.TMP";
const PART: usize = 64 * 1024;
const PARTS: usize = 64;

fn crc32(mut crc: u32, data: &[u8]) -> u32 {
    static TABLE: [u32; 256] = {
        let mut table = [0; 256];
        let mut i = 0;
        while i < 256 {
            let (mut word, mut bit) = (i as u32, 0);
            while bit < 8 {
                word = if word & 1 != 0 { word >> 1 ^ 0xEDB8_8320 } else { word >> 1 };
                bit += 1;
            }
            table[i] = word;
            i += 1;
        }
        table
    };
    for &byte in data {
        crc = crc >> 8 ^ TABLE[usize::from(crc as u8 ^ byte)];
    }
    crc
}
/// Байты временного файла: у каждого куска и прохода свои.
fn fill(part: &mut [u8], seed: u32) {
    let mut word = seed.wrapping_mul(0x9E37_79B9) | 1;
    for four in part.chunks_exact_mut(4) {
        word ^= word << 13;
        word ^= word >> 17;
        word ^= word << 5;
        four.copy_from_slice(&word.to_le_bytes());
    }
}
/// КБ/с.
fn speed(bytes: usize, start: u64) -> u64 {
    bytes as u64 * 1000 / 1024 * 1000 / (os::clock_us() - start).max(1)
}

fn look(files: &Files, path: &str, part: &mut [u8]) -> Result {
    let file = files.file(path, FILES_FOR_READ)?;
    let (mut crc, mut at, start) = (!0, 0, os::clock_us());
    loop {
        let size = file.read_at(at as u64, part)?;
        if size == 0 {
            break;
        }
        crc = crc32(crc, &part[..size]);
        at += size;
    }
    info!("{path}: {at} bytes, CRC32 {:08X}, {} KB/s", !crc, speed(at, start));
    Ok(())
}
fn pass(files: &Files, number: u32, part: &mut [u8]) -> Result {
    let mut start = os::clock_us();
    let file = files.file(TEMPORARY, FILES_FOR_WRITE | FILES_CREATE | FILES_EMPTY)?;
    for i in 0..PARTS {
        fill(part, number << 16 | i as u32 + 1);
        file.write_at((i * PART) as u64, part)?;
    }
    file.close()?;
    files.flush("/tang")?;
    let written = speed(PARTS * PART, start);
    start = os::clock_us();
    let (file, mut wrong, mut got) = (files.file(TEMPORARY, FILES_FOR_READ)?, 0, vec![0; PART]);
    for i in 0..PARTS {
        fill(part, number << 16 | i as u32 + 1);
        let size = file.read_at((i * PART) as u64, &mut got)?;
        wrong += usize::from(size != PART || got != part);
    }
    info!("pass {number}: written {written} KB/s, read and compared {} KB/s, wrong parts {wrong} of {PARTS}", speed(PARTS * PART, start));
    Ok(())
}

fn main() -> Result {
    let (files, mut part) = (Files::open()?, vec![0; PART]);
    while files.info("/tang/CORES").is_err() {
        os::sleep(Duration::from_millis(500));
    }
    os::sleep(Duration::from_secs(12)); // остальная ОС уже поднялась
    for name in ["NES.BIN", "MD.BIN", "AMIGA.BIN", "C64.BIN", "I386.BIN"] {
        let path = os::alloc::format!("/tang/CORES/{name}");
        if let Err(why) = look(&files, &path, &mut part) {
            warn!("{path}: {why}");
        }
    }
    for number in 1..=2 {
        if let Err(why) = pass(&files, number, &mut part) {
            warn!("pass {number}: {why}");
        }
    }
    info!("temporary file removed: {}", files.remove(TEMPORARY).is_ok());
    info!("TANG CARD DONE");
    Ok(())
}
