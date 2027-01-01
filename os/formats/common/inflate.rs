//! Deflate: так сжаты PNG, архивы ZIP и gzip. Повторы записаны ссылками назад, остальное — кодами Хаффмана.
use crate::codes::{Bits, Code, Feed};
use os::{Result, codec::room};

/// Повтор: сколько байтов и на сколько назад. Знаку соответствует наименьшее число и сколько разрядов к нему прибавить.
pub const SIZE: [u16; 29] = [3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258];
pub const SIZE_MORE: [u8; 29] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];
pub const BACK: [u16; 30] =
    [1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577];

/// Распаковать deflate. `put` получает каждый байт и отвечает, нужны ли ещё. Файл оборвался или испорчен — сколько успели.
pub fn inflate<F: Feed>(bits: &mut Bits<F>, mut put: impl FnMut(u8) -> bool) -> Result {
    let mut window = room::<u8>(32768)?;
    let (mut at, mut full) = (0usize, false); // full — окно уже заполнено целиком: счёт байтов на плате после 4 ГБ начнётся с нуля
    let mut give = |window: &mut [u8], at: &mut usize, value: u8| {
        window[*at & 32767] = value;
        *at = at.wrapping_add(1);
        put(value)
    };
    loop {
        let (last, kind) = (bits.take(1) == 1, bits.take(2));
        // Файл кончился между частями: дальше шли бы одни нули, а они читаются как пустая часть, и так без конца.
        if bits.over() {
            return Ok(());
        }
        let (letters, ways) = match kind {
            0 => {
                bits.align(); // несжатое
                let size = bits.take(16);
                bits.take(16);
                for _ in 0..size {
                    let value = bits.take(8) as u8;
                    if bits.over() || !give(&mut window, &mut at, value) {
                        return Ok(());
                    }
                }
                if last {
                    return Ok(());
                }
                continue;
            }
            1 => usual()?,
            2 => match codes(bits) {
                Some(codes) => codes,
                None => return Ok(()),
            },
            _ => return Ok(()),
        };
        loop {
            let Some(sign) = letters.sign(bits).filter(|_| !bits.over()) else { return Ok(()) };
            if sign < 256 {
                if !give(&mut window, &mut at, sign as u8) {
                    return Ok(());
                }
                continue;
            }
            if sign == 256 {
                break;
            }
            let Some(&size) = SIZE.get(sign - 257) else { return Ok(()) };
            let size = u32::from(size) + bits.take(u32::from(SIZE_MORE[sign - 257]));
            let Some(way) = ways.sign(bits).filter(|&way| way < 30) else { return Ok(()) };
            let back = usize::from(BACK[way]) + bits.take((way as u32 / 2).saturating_sub(1)) as usize;
            full |= at > 32768;
            if back > at && !full {
                return Ok(());
            }
            for _ in 0..size {
                let value = window[at.wrapping_sub(back) & 32767];
                if !give(&mut window, &mut at, value) {
                    return Ok(());
                }
            }
        }
        if last {
            return Ok(());
        }
    }
}
/// Обычные коды: их знают обе стороны, и в файле их нет.
pub fn usual() -> Result<(Code, Code)> {
    let length: [u8; 288] = core::array::from_fn(|i| match i {
        0..144 => 8,
        144..256 => 9,
        256..280 => 7,
        _ => 8,
    });
    Ok((Code::new(&length, false)?, Code::new(&[5; 30], false)?))
}
/// Коды, записанные в самом файле: длины кодов тоже сжаты.
pub fn codes<F: Feed>(bits: &mut Bits<F>) -> Option<(Code, Code)> {
    const ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];
    let (letters, ways, given) = (bits.take(5) as usize + 257, bits.take(5) as usize + 1, bits.take(4) as usize + 4);
    let mut length = [0; 19];
    for &place in &ORDER[..given] {
        length[place] = bits.take(3) as u8;
    }
    if letters > 286 || ways > 30 {
        return None;
    }
    let short = Code::new(&length, false).ok()?;
    let mut length = [0; 320];
    let mut i = 0;
    while i < letters + ways {
        let (same, count) = match short.sign(bits)? {
            sign @ 0..16 => (sign as u8, 1),
            16 => (length[i.checked_sub(1)?], 3 + bits.take(2) as usize),
            17 => (0, 3 + bits.take(3) as usize),
            _ => (0, 11 + bits.take(7) as usize),
        };
        if bits.over() || i + count > letters + ways {
            return None;
        }
        length[i..i + count].fill(same);
        i += count;
    }
    Some((Code::new(&length[..letters], false).ok()?, Code::new(&length[letters..letters + ways], false).ok()?))
}
