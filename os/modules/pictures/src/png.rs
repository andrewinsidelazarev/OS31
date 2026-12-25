//! PNG: любой цвет и глубина, прозрачность, чересстрочный (Adam7). Прозрачное ложится на цвет, который назвал клиент.
use crate::{
    codes::{Bits, Code, Feed},
    fit::Fit,
    room,
    source::Source,
};
use os::{Error, Result, alloc::vec::Vec};

fn big(p: &[u8]) -> u32 {
    u32::from_be_bytes([p[0], p[1], p[2], p[3]])
}

/// Сжатые байты: они разложены по кускам IDAT.
struct Chunks<'s, 'f> {
    source: &'s mut Source<'f>,
    left: u32,
    ended: bool,
}
impl Feed for Chunks<'_, '_> {
    fn byte(&mut self) -> Option<u8> {
        while self.left == 0 && !self.ended {
            let mut head = [0; 12]; // контрольная сумма прошлого куска, размер и имя следующего
            self.ended = self.source.read(&mut head) < 12 || head[8..] != *b"IDAT";
            self.left = big(&head[4..]);
        }
        if self.ended {
            return None;
        }
        self.left -= 1;
        self.source.get()
    }
}

/// Распаковать deflate. `put` получает каждый байт и отвечает, нужны ли ещё. Файл оборвался или испорчен — сколько успели.
fn inflate<F: Feed>(bits: &mut Bits<F>, mut put: impl FnMut(u8) -> bool) -> Result {
    const SIZE: [u16; 29] = [3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258];
    const SIZE_MORE: [u8; 29] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];
    const BACK: [u16; 30] =
        [1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577];
    let mut window = room::<u8>(32768)?;
    let mut at = 0usize;
    let mut give = |window: &mut [u8], at: &mut usize, value: u8| {
        window[*at & 32767] = value;
        *at += 1;
        put(value)
    };
    bits.take(16); // заголовок zlib
    loop {
        let last = bits.take(1) == 1;
        let (letters, ways) = match bits.take(2) {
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
            1 => {
                let length: [u8; 288] = core::array::from_fn(|i| {
                    if i < 144 {
                        8
                    } else if i < 256 {
                        9
                    } else if i < 280 {
                        7
                    } else {
                        8
                    }
                });
                (Code::new(&length, false)?, Code::new(&[5; 30], false)?)
            }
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
            if back > at {
                return Ok(());
            }
            for _ in 0..size {
                let value = window[(at - back) & 32767];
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
/// Коды, записанные в самом файле: длины кодов тоже сжаты.
fn codes<F: Feed>(bits: &mut Bits<F>) -> Option<(Code, Code)> {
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

/// Как записан цвет точки.
struct Kind {
    depth: usize,
    /// Число из заголовка: 2 — цветная, 4 — с прозрачностью, 3 — с палитрой.
    kind: u8,
    channels: usize,
    palette: [[u8; 4]; 256],
    /// Один цвет объявлен прозрачным.
    key: Option<[u16; 3]>,
}
impl Kind {
    /// Точки строки: `to` принимает номер и цвет.
    fn colors(&self, from: &[u8], count: usize, mut to: impl FnMut(usize, [u8; 3], u8)) {
        let most = (1u16 << self.depth.min(8)) - 1;
        for i in 0..count {
            let value: [u16; 4] = core::array::from_fn(|k| match self.depth {
                _ if k >= self.channels => 0,
                8 => from[i * self.channels + k].into(),
                16 => u16::from_be_bytes([from[(i * self.channels + k) * 2], from[(i * self.channels + k) * 2 + 1]]),
                depth => u16::from(from[i * depth >> 3]) >> (8 - depth - (i * depth & 7)) & most,
            });
            if self.kind == 3 {
                let [r, g, b, solid] = self.palette[usize::from(value[0] & 255)];
                to(i, [r, g, b], solid);
                continue;
            }
            let color = self.kind & 2 != 0;
            let hidden = self.key.is_some_and(|key| if color { key[..] == value[..3] } else { key[0] == value[0] });
            let value = value.map(|v| match self.depth {
                8 => v as u8,
                16 => (v >> 8) as u8,
                _ => (v * 255 / most) as u8,
            });
            let solid = if hidden {
                0
            } else if self.kind & 4 != 0 {
                value[self.channels - 1]
            } else {
                255
            };
            to(i, if color { [value[0], value[1], value[2]] } else { [value[0]; 3] }, solid);
        }
    }
}

/// Записана разница с соседями: слева, сверху или средним. `line` начинается с её вида, `above` — прошлая строка.
fn restore(line: &mut [u8], above: &[u8], pixel: usize) {
    let (how, line) = (line[0], &mut line[1..]);
    let above = &above[1..][..line.len()];
    let first = pixel.min(line.len());
    match how {
        1 => (pixel..line.len()).for_each(|i| line[i] = line[i].wrapping_add(line[i - pixel])),
        2 => line.iter_mut().zip(above).for_each(|(to, &up)| *to = to.wrapping_add(up)),
        3 => {
            (0..first).for_each(|i| line[i] = line[i].wrapping_add(above[i] >> 1));
            (first..line.len()).for_each(|i| line[i] = line[i].wrapping_add(((u16::from(line[i - pixel]) + u16::from(above[i])) >> 1) as u8));
        }
        4 => {
            (0..first).for_each(|i| line[i] = line[i].wrapping_add(above[i]));
            for i in first..line.len() {
                let (a, b, c) = (i32::from(line[i - pixel]), i32::from(above[i]), i32::from(above[i - pixel]));
                let (da, db, dc) = ((b - c).abs(), (a - c).abs(), (a + b - 2 * c).abs());
                line[i] = line[i].wrapping_add(if da <= db && da <= dc {
                    a
                } else if db <= dc {
                    b
                } else {
                    c
                } as u8);
            }
        }
        _ => {}
    }
}

/// Проходы чересстрочной картинки: с какой точки начинать и через сколько брать следующую — вширь и вниз.
const PASSES: [(usize, usize, usize, usize); 7] = [(0, 0, 8, 8), (4, 0, 8, 8), (0, 4, 4, 8), (2, 0, 4, 4), (0, 2, 2, 4), (1, 0, 2, 2), (0, 1, 1, 2)];

pub fn read(source: &mut Source, fit: &mut Fit) -> Result {
    source.skip(8);
    let mut kind = Kind { depth: 0, kind: 0, channels: 0, palette: [[0, 0, 0, 255]; 256], key: None };
    let (mut width, mut height, mut woven) = (0, 0, false);
    let left = loop {
        let mut head = [0; 13];
        source.exact(&mut head[..8])?;
        let size = big(&head) as usize;
        match &head[4..8] {
            b"IDAT" if width != 0 => break size as u32,
            b"IDAT" => return Err(Error::BAD_VALUE),
            b"IHDR" => {
                if width != 0 || size != 13 {
                    return Err(Error::BAD_VALUE);
                }
                source.exact(&mut head)?;
                (width, height) = (big(&head) as usize, big(&head[4..]) as usize);
                (kind.depth, kind.kind, woven) = (head[8].into(), head[9], head[12] == 1);
                kind.channels = match (kind.kind, kind.depth) {
                    (0, 1 | 2 | 4 | 8 | 16) | (3, 1 | 2 | 4 | 8) => 1,
                    (4, 8 | 16) => 2,
                    (2, 8 | 16) => 3,
                    (6, 8 | 16) => 4,
                    _ => return Err(Error::BAD_VALUE),
                };
                if width == 0 || height == 0 || head[10] != 0 || head[11] != 0 || head[12] > 1 {
                    return Err(Error::BAD_VALUE);
                }
                if width > 32768 || height > 32768 {
                    return Err(Error::TOO_BIG);
                }
                source.skip(4);
            }
            b"PLTE" if size <= 768 => {
                let mut colors = [0; 768];
                source.exact(&mut colors[..size])?;
                kind.palette.iter_mut().zip(colors[..size].chunks_exact(3)).for_each(|(to, color)| to[..3].copy_from_slice(color));
                source.skip(4);
            }
            b"tRNS" if size <= 256 && width != 0 => {
                let mut value = [0; 256];
                source.exact(&mut value[..size])?;
                match kind.kind {
                    3 => kind.palette.iter_mut().zip(&value[..size]).for_each(|(to, &solid)| to[3] = solid),
                    0 | 2 => kind.key = Some(core::array::from_fn(|k| u16::from_be_bytes([value[k * 2], value[k * 2 + 1]]))),
                    _ => {}
                }
                source.skip(4);
            }
            _ => source.skip(size as u64 + 4),
        }
    };
    let pixel = (kind.channels * kind.depth).div_ceil(8);
    let whole = 1 + (width * kind.channels * kind.depth).div_ceil(8);
    let (mut line, mut above) = (room::<u8>(whole)?, room::<u8>(whole)?);
    // Строка, а у чересстрочного — вся картинка.
    let mut rgb: Vec<u8> = room((width * 3).checked_mul(if woven { height } else { 1 }).ok_or(Error::TOO_BIG)?)?;
    fit.size(width, height, false)?;
    fit.begin(width, height)?;
    let passes: &[_] = if woven { &PASSES } else { &[(0, 0, 1, 1)] };
    let mut passes = passes.iter().filter(|p| p.0 < width && p.1 < height);
    let mut pass = passes.next();
    let (mut filled, mut row) = (0, 0);
    let mut bits = Bits::new(Chunks { source, left, ended: false });
    inflate(&mut bits, |value| {
        let Some(&(x, y, step_x, step_y)) = pass else { return false };
        let count = (width - x).div_ceil(step_x);
        let need = 1 + (count * kind.channels * kind.depth).div_ceil(8);
        line[filled] = value;
        filled += 1;
        if filled < need {
            return true;
        }
        filled = 0;
        restore(&mut line[..need], &above[..need], pixel);
        let from = if woven { ((y + row * step_y) * width + x) * 3 } else { 0 };
        kind.colors(&line[1..need], count, |i, color, solid| rgb[from + i * step_x * 3..][..3].copy_from_slice(&fit.blend(color, solid)));
        core::mem::swap(&mut line, &mut above);
        row += 1;
        if !woven {
            fit.row(&rgb);
        }
        if row == (height - y).div_ceil(step_y) {
            pass = passes.next();
            row = 0;
            above.fill(0);
        }
        pass.is_some() && !fit.full()
    })?;
    if woven {
        rgb.chunks_exact(width * 3).for_each(|line| fit.row(line));
    }
    Ok(()) // файл оборвался — покажем то, что успели прочитать
}
