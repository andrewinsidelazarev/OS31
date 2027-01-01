//! Диагностика через обычную связь клиента с xmem. Консоль не выбирает физические страницы.
use crate::{line::Console, say};
use core::fmt::Write;
use os::{
    Error, Result,
    abi::{XMEM_AVAILABLE, XMEM_EVO, XMEM_ROLE, XMEM_TAKEN},
    alloc::{string::String, vec::Vec},
    xmem::{Memory, PAGE, Pages},
};

pub fn xmem(c: &mut Console, rest: &str) -> Result {
    let test = rest.eq_ignore_ascii_case("test");
    if !test && !rest.is_empty() {
        return Ok(say!(c, "Usage: xmem or xmem test\n"));
    }
    let memory = Memory::open()?.with_driver(XMEM_EVO);
    if !test {
        return show(c, &memory);
    }
    match test_block(memory) {
        Ok(Check::Passed { write, read }) => {
            say!(c, "xmem test OK: {} bytes, write {write} us, read {read} us. Zeroes and page boundary OK. Block released.\n", 2 * PAGE);
        }
        Ok(Check::Mismatch { step, at, expected, actual }) => {
            say!(c, "xmem test FAILED: {step} at byte {at}, expected {expected:02X}, got {actual:02X}.\n");
        }
        Err(Error::NO_MEDIA) => say!(c, "xmem test: Evo memory is offline. Check xmem.\n"),
        Err(Error::NO_SPACE) => say!(c, "xmem test: need two free pages within the process quota.\n"),
        Err(Error::BAD_HANDLE | Error::RESTARTED) => say!(c, "xmem test: block lost, check the Evo session with xmem.\n"),
        Err(why) => return Err(why),
    }
    Ok(())
}

fn show(c: &mut Console, memory: &Memory) -> Result {
    let mut map = [0; 256];
    // Состояние и карта относятся к одному снимку, даже если другому клиенту уже выдали страницы.
    let (info, size) = memory.map(&mut map)?;
    if size != map.len() {
        return Err(Error::IO);
    }
    let state = if info.session == 0 { "offline" } else { "online" };
    let kib = info.page_size / 1024;
    let quota = (info.total / 4).max(1).min(info.total);
    let mut text = String::new();
    writeln!(text, "Evo {state}, session {}. {} KiB/page, {} of {} pages free ({} KiB).", info.session, kib, info.free, info.total, info.free * kib).unwrap();
    writeln!(text, "Quota per process: 1/4 = {quota} pages ({} KiB).", quota * kib).unwrap();
    text.push_str("Page/role: + free, * taken, unmarked reserved. Role 5 = pool.\n");
    let mut first = 0;
    let mut column = 0;
    while first < size {
        let entry = map[first];
        let mut next = first + 1;
        while next < size && map[next] == entry {
            next += 1;
        }
        let status = if entry & XMEM_TAKEN as u8 != 0 {
            "*"
        } else if entry & XMEM_AVAILABLE as u8 != 0 {
            "+"
        } else {
            ""
        };
        write!(text, "#{first:02X}").unwrap();
        if next > first + 1 {
            write!(text, "-#{:02X}", next - 1).unwrap();
        }
        write!(text, "/{}{status}", entry & XMEM_ROLE as u8).unwrap();
        column = (column + 1) % 5;
        text.push(if column == 0 || next == size { '\n' } else { ' ' });
        first = next;
    }
    c.print(&text);
    Ok(())
}

enum Check {
    Passed { write: u64, read: u64 },
    Mismatch { step: &'static str, at: usize, expected: u8, actual: u8 },
}

fn test_block(memory: Memory) -> Result<Check> {
    // Один буфер в куче. Стек консоли меньше блока. Выделяем до получения страниц Evo.
    let mut data = Vec::new();
    data.try_reserve_exact(2 * PAGE).map_err(|_| Error::NO_MEMORY)?;
    data.resize(2 * PAGE, 0xA5);
    let pages = memory.alloc(2)?;
    let result = check(&pages, &mut data);
    // Не держим блок во время вывода и не объявляем успех при ошибке возврата.
    let released = pages.free();
    let report = result?;
    released?;
    Ok(report)
}

// Старший байт смещения отличает страницы и соседние участки по 256 байт.
fn pattern(at: usize) -> u8 {
    (at as u8).wrapping_mul(73).wrapping_add(((at >> 8) as u8).wrapping_mul(109)).wrapping_add(0x5D)
}

fn check(pages: &Pages, data: &mut [u8]) -> Result<Check> {
    pages.read(0, data)?;
    for (at, byte) in data.iter_mut().enumerate() {
        if *byte != 0 {
            return Ok(Check::Mismatch { step: "initial zeroes", at, expected: 0, actual: *byte });
        }
        *byte = pattern(at);
    }
    let start = os::clock_us();
    pages.write(0, data)?;
    let write = os::clock_us() - start;
    for byte in data.iter_mut() {
        *byte = !*byte;
    }
    let start = os::clock_us();
    pages.read(0, data)?;
    let read = os::clock_us() - start;
    for (at, &actual) in data.iter().enumerate() {
        let expected = pattern(at);
        if actual != expected {
            return Ok(Check::Mismatch { step: "full read", at, expected, actual });
        }
    }

    // Неравные части по обе стороны границы. В буфере пока старые байты.
    const AT: usize = PAGE - 7;
    let patch: [u8; 19] = core::array::from_fn(|i| !pattern(AT + i));
    pages.write(AT, &patch)?;
    pages.read(AT, &mut data[AT..AT + patch.len()])?;
    for (i, &expected) in patch.iter().enumerate() {
        let at = AT + i;
        if data[at] != expected {
            return Ok(Check::Mismatch { step: "page boundary", at, expected, actual: data[at] });
        }
    }
    // Частичная запись не должна менять остальные байты обеих страниц.
    for byte in data.iter_mut() {
        *byte = !*byte;
    }
    pages.read(0, data)?;
    for (at, &actual) in data.iter().enumerate() {
        let expected = if (AT..AT + patch.len()).contains(&at) { !pattern(at) } else { pattern(at) };
        if actual != expected {
            return Ok(Check::Mismatch { step: "after partial write", at, expected, actual });
        }
    }
    Ok(Check::Passed { write, read })
}
