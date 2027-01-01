//! Собственное кодирование V31. Видеопамять — одна картинка RGB565. Команды
//! меняют в ней квадраты 4×4 слева направо, сверху вниз. У опорной картинки
//! нет команд, которые зависели бы от прошлого содержимого видеопамяти.
use super::Source;
use os::{Error, Result, alloc::vec::Vec};

pub struct Picture {
    pub pixels: Vec<u32>,
    width: usize,
    coded: Vec<u8>,
}

struct Input<'a>(&'a [u8]);
impl Input<'_> {
    fn byte(&mut self) -> Result<u8> {
        let (&first, rest) = self.0.split_first().ok_or(Error::BAD_VALUE)?;
        self.0 = rest;
        Ok(first)
    }

    fn color(&mut self) -> Result<u16> {
        let (pair, rest) = self.0.split_first_chunk().ok_or(Error::BAD_VALUE)?;
        self.0 = rest;
        Ok(u16::from_le_bytes(*pair))
    }
}

// Микрокоманды B4 оперируют парами соседних точек. В таблице —
// четыре двухбитовых индекса из четырёх однобитовых, младшие слева.
const EXPAND: [u8; 16] = [0, 1, 4, 5, 16, 17, 20, 21, 64, 65, 68, 69, 80, 81, 84, 85];
const LANE: [u32; 2] = [0xffff_0000, 0x0000_ffff];

#[inline(always)]
fn pair(p: &[u16; 4], code: u32) -> u32 {
    u32::from(p[(code & 3) as usize]) | u32::from(p[((code >> 2) & 3) as usize]) << 16
}

impl Picture {
    pub fn new(width: u16, height: u16) -> Result<Self> {
        let pixels = os::codec::room::<u32>(width as usize / 2 * height as usize)?;
        Ok(Self { pixels, width: width as usize, coded: Vec::new() })
    }

    pub fn size(&self) -> u32 {
        self.width as u32 | ((self.pixels.len() * 2 / self.width) as u32) << 16
    }

    pub fn limit(&self) -> usize {
        self.pixels.len() / 8 * 35
    }

    pub fn update(&mut self, source: &mut Source, size: usize, key: bool) -> Result {
        if size == 0 && !key {
            return Ok(());
        }
        self.coded.clear();
        self.coded.try_reserve(size).map_err(|_| Error::NO_MEMORY)?;
        self.coded.resize(size, 0);
        source.exact(&mut self.coded)?;
        let mut input = Input(&self.coded);
        let count = self.pixels.len() / 8;
        let mut block = 0;
        while block < count {
            let code = input.byte()?;
            let run = usize::from(code & if code < 128 { 63 } else { 31 }) + 1;
            if block + run > count || key && (code < 64 || code >= 224) {
                return Err(Error::BAD_VALUE);
            }
            if code < 64 {
                block += run;
                continue;
            }
            let stride = self.width / 2;
            let solid = if code < 128 { u32::from(input.color()?) * 0x10001 } else { 0 };
            // Один переход на строку блоков, внутри строки только приращение адреса.
            let stop = block + run;
            while block < stop {
                let x = block * 2 % stride;
                let start = (block * 2 - x) * 4 + x;
                let n = (stop - block).min((stride - x) / 2);
                block += n;
                let band = &mut self.pixels[start..start + 3 * stride + n * 2];
                if code < 128 {
                    for row in 0..4 {
                        band[row * stride..row * stride + 2 * n].fill(solid);
                    }
                    continue;
                }
                for col in (0..n * 2).step_by(2) {
                    let dst = &mut band[col..][..3 * stride + 2];
                    match code {
                        128..=191 => {
                            let mut p = [input.color()?, input.color()?, 0, 0];
                            let mut map = if code < 160 {
                                let m = input.color()? as usize;
                                u32::from_le_bytes([EXPAND[m & 15], EXPAND[m >> 4 & 15],
                                                    EXPAND[m >> 8 & 15], EXPAND[m >> 12]])
                            } else {
                                p[2] = input.color()?;
                                p[3] = input.color()?;
                                u32::from(input.color()?) | u32::from(input.color()?) << 16
                            };
                            for row in 0..4 {
                                dst[row * stride] = pair(&p, map);
                                dst[row * stride + 1] = pair(&p, map >> 4);
                                map >>= 8;
                            }
                        }
                        192..=223 => {
                            let (raw, rest) = input.0.split_first_chunk::<32>().ok_or(Error::BAD_VALUE)?;
                            input.0 = rest;
                            for (row, line) in raw.chunks_exact(8).enumerate() {
                                dst[row * stride] = u32::from_le_bytes(line[..4].try_into().unwrap());
                                dst[row * stride + 1] = u32::from_le_bytes(line[4..].try_into().unwrap());
                            }
                        }
                        _ => {
                            // ctz + сброс младшего бита: ровно одна команда на заменённую точку.
                            let mut mask = input.color()?;
                            while mask != 0 {
                                let k = mask.trailing_zeros() as usize;
                                mask &= mask - 1;
                                let word = &mut dst[(k >> 2) * stride + (k >> 1 & 1)];
                                *word = (*word & LANE[k & 1]) | u32::from(input.color()?) << (k & 1) * 16;
                            }
                        }
                    }
                }
            }
        }
        if input.0.is_empty() { Ok(()) } else { Err(Error::BAD_VALUE) }
    }
}
