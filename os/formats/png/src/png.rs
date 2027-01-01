//! PNG: любой цвет и глубина, прозрачность, чересстрочный (Adam7). Прозрачное ложится на цвет, который назвал клиент.
use crate::{
    codes::{Bits, Feed},
    inflate::inflate,
};
use os::codec::{Fit, Source, room};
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
    fit.size(width, height, false)?;
    // Обычной картинке хватает места под строку, а чересстрочная приходит проходами: каждый — точки по всей картинке, и держать её нужно целиком.
    // Не помещается — обойдёмся первыми проходами. После пятого есть каждая вторая точка вширь и вниз, после третьего — каждая четвёртая, после
    // первого — каждая восьмая: та же картинка, только мельче. На экране она всё равно меньше, чем в файле.
    let mut less = 0; // во сколько раз мельче: 1 << less
    let (across, mut rgb, mut mask): (usize, Vec<u8>, Vec<u8>) = loop {
        let (width, height) = (width.div_ceil(1 << less), height.div_ceil(1 << less));
        let count = width.checked_mul(if woven { height } else { 1 }).ok_or(Error::TOO_BIG)?;
        let ready = room(count.checked_mul(3).ok_or(Error::TOO_BIG)?).and_then(|rgb| {
            let mask = if fit.has_mask() { room(count)? } else { Vec::new() };
            fit.begin(width, height).map(|()| (width, rgb, mask))
        });
        match ready {
            Err(Error::NO_MEMORY | Error::TOO_BIG) if woven && less < 3 => less += 1,
            ready => break ready?,
        }
    };
    let passes: &[_] = if woven { &PASSES[..7 - 2 * less] } else { &[(0, 0, 1, 1)] };
    let mut passes = passes.iter().filter(|p| p.0 < width && p.1 < height);
    let mut pass = passes.next();
    let (mut filled, mut row) = (0, 0);
    let mut bits = Bits::new(Chunks { source, left, ended: false });
    bits.take(16); // заголовок zlib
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
        let from = if woven { ((y + row * step_y) >> less) * across + (x >> less) } else { 0 };
        let next = step_x >> less;
        kind.colors(&line[1..need], count, |i, color, solid| {
            let at = from + i * next;
            rgb[at * 3..][..3].copy_from_slice(&fit.blend(color, solid));
            if !mask.is_empty() { mask[at] = solid }
        });
        core::mem::swap(&mut line, &mut above);
        row += 1;
        if !woven {
            fit.row_alpha(&rgb, &mask);
        }
        if row == (height - y).div_ceil(step_y) {
            pass = passes.next();
            row = 0;
            above.fill(0);
        }
        pass.is_some() && !fit.full()
    })?;
    // Файл оборвался — покажем то, что успели прочитать. У обычной картинки нехватку строк увидит и `Fit`, а у чересстрочной строки все.
    if pass.is_some() && !fit.full() {
        fit.torn();
    }
    if woven {
        for (i, line) in rgb.chunks_exact(across * 3).enumerate() {
            fit.row_alpha(line, if mask.is_empty() { &[] } else { &mask[i * across..][..across] });
        }
    }
    Ok(())
}
