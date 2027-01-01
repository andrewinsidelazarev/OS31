//! BMP: 1, 4, 8, 16, 24 и 32 разряда, со сжатием RLE и без него. Строки в нём обычно лежат снизу вверх.
use os::codec::{Fit, Source, room};
use os::{Error, Result};

fn two(p: &[u8]) -> u32 {
    u16::from_le_bytes([p[0], p[1]]).into()
}
fn four(p: &[u8]) -> u32 {
    u32::from_le_bytes([p[0], p[1], p[2], p[3]])
}

/// Где в числе точки лежит цвет.
fn channel(value: u32, mask: u32) -> u8 {
    if mask == 0 {
        return 0;
    }
    let (shift, most) = (mask.trailing_zeros(), u64::from(mask >> mask.trailing_zeros()));
    (u64::from((value & mask) >> shift) * 255 / most) as u8
}

/// RLE: пара «сколько, что»; ноль первым — особое: конец строки, конец картинки, прыжок или точки как есть.
fn unpack(source: &mut Source, bits: usize, to: &mut [u8], width: usize) -> Option<()> {
    let height = to.len() / width;
    let (mut x, mut y) = (0usize, 0usize);
    let half = |value: u8, i: u8| {
        if bits == 8 {
            value
        } else if i & 1 == 0 {
            value >> 4
        } else {
            value & 15
        }
    };
    let mut put = |x: &mut usize, y: usize, value: u8| {
        if *x < width && y < height {
            to[y * width + *x] = value;
        }
        *x += 1;
    };
    while y < height {
        let (count, what) = (source.get()?, source.get()?);
        match (count, what) {
            (0, 0) => (x, y) = (0, y + 1),
            (0, 1) => return Some(()),
            (0, 2) => (x, y) = (x + usize::from(source.get()?), y + usize::from(source.get()?)),
            (0, _) => {
                let mut byte = 0;
                for i in 0..what {
                    if bits == 8 || i & 1 == 0 {
                        byte = source.get()?;
                    }
                    put(&mut x, y, half(byte, i));
                }
                if if bits == 8 { what } else { what.div_ceil(2) } & 1 != 0 {
                    source.get()?; // дополнено до двух байтов
                }
            }
            _ => (0..count).for_each(|i| put(&mut x, y, half(what, i))),
        }
    }
    Some(())
}

pub fn read(source: &mut Source, fit: &mut Fit) -> Result {
    let mut head = [0; 14 + 124];
    source.exact(&mut head[..18])?;
    let (points, info) = (four(&head[10..]), four(&head[14..]) as usize);
    if info < 12 || (info > 12 && info < 40) || info > 1024 {
        return Err(Error::BAD_VALUE);
    }
    source.exact(&mut head[18..14 + info.min(124)])?;
    source.skip(info.saturating_sub(124) as u64);
    let old = info == 12; // самый первый вид, из OS/2
    let p = &mut head[14..];
    let side = |p: &[u8]| i64::from(four(p) as i32);
    let (width, height) = if old { (two(&p[4..]).into(), two(&p[6..]).into()) } else { (side(&p[4..]), side(&p[8..])) };
    let (bits, packed, colors) = if old { (two(&p[10..]), 0, 0) } else { (two(&p[14..]), four(&p[16..]), four(&p[32..])) };
    let down = height < 0; // строки сверху вниз
    let (bits, height) = (bits as usize, height.abs());
    if width < 1 || height < 1 || !matches!(bits, 1 | 4 | 8 | 16 | 24 | 32) {
        return Err(Error::BAD_VALUE);
    }
    if width > 32768 || height > 32768 {
        return Err(Error::TOO_BIG);
    }
    let (width, height) = (width as usize, height as usize);
    let rle = matches!((packed, bits), (1, 8) | (2, 4)) && !down;
    let masks = matches!((packed, bits), (3 | 6, 16 | 32));
    if packed != 0 && !rle && !masks {
        return Err(Error::BAD_VALUE);
    }
    let mask: [u32; 4] = if masks {
        if info == 40 {
            source.exact(&mut p[40..if packed == 6 { 56 } else { 52 }])?; // у короткого заголовка они идут сразу за ним
        }
        core::array::from_fn(|i| four(&p[40 + i * 4..]))
    } else if bits == 16 {
        [0x7C00, 0x3E0, 0x1F, 0]
    } else {
        [0xFF_0000, 0xFF00, 0xFF, 0]
    };
    let mut palette = [[0; 3]; 256];
    if bits <= 8 {
        let count = if colors == 0 { 256 } else { colors as usize }.min(1 << bits);
        for color in &mut palette[..count] {
            let mut entry = [0; 4];
            source.exact(&mut entry[..if old { 3 } else { 4 }])?;
            *color = [entry[2], entry[1], entry[0]];
        }
    }
    let stride = if rle { width } else { (width * bits).div_ceil(32) * 4 };
    // Берём по нескольку строк: иначе каждую пришлось бы искать на диске отдельно.
    let block = if rle { height } else { (131_072 / stride).clamp(1, height) };
    let mut rows = room::<u8>(stride.checked_mul(block).ok_or(Error::TOO_BIG)?)?;
    let mut line = room::<u8>(width * 3)?;
    fit.size(width, height, false)?;
    fit.begin(width, height)?;
    if source.size() <= points.into() {
        return Err(Error::BAD_VALUE); // оборвался раньше первой точки
    }
    source.seek(points.into());
    if rle {
        // «Конец картинки» раньше последней строки — так можно: остальное пустое. А вот кончившийся файл — нет.
        if unpack(source, bits, &mut rows, width).is_none() {
            fit.torn();
        }
    }
    let (mut first, mut have) = (0, if rle { height } else { 0 }); // какие строки файла сейчас в rows
    let mut seen = false; // нашлась ли хоть одна
    for y in 0..height {
        if fit.full() {
            break;
        }
        let number = if down { y } else { height - 1 - y };
        if !(first..first + have).contains(&number) {
            first = if down { number } else { (number + 1).saturating_sub(block) };
            source.seek(u64::from(points) + (first * stride) as u64);
            have = source.read(&mut rows[..(height - first).min(block) * stride]) / stride;
        }
        if !(first..first + have).contains(&number) {
            let under = fit.under();
            line.chunks_exact_mut(3).for_each(|to| to.copy_from_slice(&under)); // файл оборвался: такой строки нет
            fit.row(&line);
            fit.torn();
            continue;
        }
        seen = true;
        let from = &rows[(number - first) * stride..][..stride];
        for (x, to) in line.chunks_exact_mut(3).enumerate() {
            let color = match bits {
                _ if rle => palette[usize::from(from[x])],
                1 | 4 | 8 => palette[usize::from(from[x * bits >> 3] >> (8 - bits - (x * bits & 7))) & ((1 << bits) - 1)],
                _ => {
                    let value = match bits {
                        16 => two(&from[x * 2..]),
                        24 => two(&from[x * 3..]) | u32::from(from[x * 3 + 2]) << 16,
                        _ => four(&from[x * 4..]),
                    };
                    let color = core::array::from_fn(|k| channel(value, mask[k]));
                    fit.blend(color, if mask[3] == 0 { 255 } else { channel(value, mask[3]) })
                }
            };
            to.copy_from_slice(&color);
        }
        fit.row(&line);
    }
    if seen { Ok(()) } else { Err(Error::BAD_VALUE) }
}
