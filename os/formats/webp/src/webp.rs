//! WebP: с потерями (это кадр видео VP8), без потерь и с прозрачностью. У движущейся картинки берём первый кадр.
//!
//! Файл — это куски: имя, размер, данные. `VP8 ` — картинка с потерями, `ALPH` — её прозрачность, `VP8L` — картинка без потерь, `ANMF` —
//! кадр, внутри которого лежат такие же куски.
mod lossless;
mod lossy;
mod tables;

use os::codec::{Fit, Source, room};
use os::{Error, Result, alloc::vec::Vec};

/// Кусок с таким именем и всё, что за ним. Файл оборвался — сколько есть.
fn chunk(data: &[u8]) -> Option<(&[u8], &[u8], &[u8])> {
    let (head, rest) = data.split_at_checked(8)?;
    let size = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
    let body = &rest[..size.min(rest.len())];
    Some((&head[..4], body, rest.get(size.saturating_add(size & 1)..).unwrap_or(&[])))
}

/// Зеленый канал сжатой маски, простые байты либо результат полного VP8L.
/// Фильтр зависит только от предыдущей строки и соседа слева.
enum Opacity<'a> {
    Stream(lossless::Alpha<'a>),
    Raw(&'a [u8]),
    Full(Vec<u8>),
}
struct Mask<'a> {
    source: Opacity<'a>,
    line: Vec<u8>,
    above: Vec<u8>,
    filter: u8,
    at: usize,
}
impl<'a> Mask<'a> {
    fn new(data: &'a [u8], width: usize, height: usize) -> Result<Self> {
        let (&how, data) = data.split_first().ok_or(Error::BAD_VALUE)?;
        let source = if how & 3 == 0 {
            Opacity::Raw(data)
        } else if let Some(alpha) = lossless::Alpha::open(data, width, height)? {
            Opacity::Stream(alpha)
        } else {
            let mut solid = room::<u8>(width * height)?;
            let mut lines = solid.chunks_exact_mut(width);
            lossless::pixels(data, width, height, &mut |line| {
                let Some(to) = lines.next() else { return false };
                to.iter_mut().zip(line).for_each(|(to, dot)| *to = (dot >> 8) as u8);
                true
            })?;
            Opacity::Full(solid)
        };
        Ok(Self { source, line: room(width)?, above: room(width)?, filter: how >> 2 & 3, at: 0 })
    }
    fn row(&mut self) -> Result<&[u8]> {
        core::mem::swap(&mut self.above, &mut self.line);
        let width = self.line.len();
        match &mut self.source {
            Opacity::Stream(stream) => stream.row(&mut self.line)?,
            Opacity::Full(data) => self.line.copy_from_slice(&data[self.at..self.at + width]),
            Opacity::Raw(data) => {
                let n = width.min(data.len());
                self.line[..n].copy_from_slice(&data[..n]);
                self.line[n..].fill(0);
                *data = &data[n..];
            }
        }
        if self.filter != 0 {
            let mut left = self.above[0];
            for (x, byte) in self.line.iter_mut().enumerate() {
                let up = self.above[x];
                let near = match (x, self.at, self.filter) {
                    (0, ..) => up,
                    (_, 0, _) | (_, _, 1) => left,
                    (_, _, 2) => up,
                    _ => (i32::from(left) + i32::from(up) - i32::from(self.above[x - 1])).clamp(0, 255) as u8,
                };
                *byte = byte.wrapping_add(near);
                left = *byte;
            }
        }
        self.at += width;
        Ok(&self.line)
    }
}

/// Три байта, младший — первый: так записаны размеры и места кадров.
fn three(data: &[u8], at: usize) -> Option<usize> {
    data.get(at..at + 3).map(|part| u32::from_le_bytes([part[0], part[1], part[2], 0]) as usize)
}

/// Холст. У движущейся картинки кадр бывает меньше её самой и стоит не в углу: вокруг него — то, что под картинкой. У простой холст и есть кадр.
struct Sheet<'f, 'h> {
    fit: &'f mut Fit<'h>,
    /// Строка холста вокруг строки кадра; пустая — кадр занимает холст целиком.
    around: Vec<u8>,
    opacity: Vec<u8>,
    left: usize,
    /// Сколько строк кадра ещё не пришло и сколько пустых под ним.
    wait: usize,
    below: usize,
}
impl<'f, 'h> Sheet<'f, 'h> {
    /// `whole` — размер холста, `corner` — где на нём кадр. Не названы или не сходятся — холст размером с кадр.
    fn new(fit: &'f mut Fit<'h>, whole: Option<(usize, usize)>, corner: Option<(usize, usize)>, frame: (usize, usize)) -> Result<Sheet<'f, 'h>> {
        let fits = |&((width, height), (left, top)): &((usize, usize), (usize, usize))| left + frame.0 <= width && top + frame.1 <= height;
        let ((width, height), (left, top)) = whole.zip(corner).filter(fits).unwrap_or((frame, (0, 0)));
        fit.size(width, height, false)?;
        fit.begin(width, height)?;
        let around = if (width, height) == frame { Vec::new() } else { room::<u8>(width * 3)? };
        let opacity = if !around.is_empty() && fit.has_mask() { room(width)? } else { Vec::new() };
        let mut sheet = Sheet { fit, around, opacity, left, wait: frame.1, below: height - top - frame.1 };
        sheet.empty(top);
        Ok(sheet)
    }
    fn empty(&mut self, count: usize) {
        if count > 0 {
            let under = self.fit.blend([0; 3], 0);
            self.opacity.fill(0);
            self.around.chunks_exact_mut(3).for_each(|dot| dot.copy_from_slice(&under));
        }
        (0..count).for_each(|_| self.fit.row_alpha(&self.around, &self.opacity));
    }
    /// Строка кадра. Ответ — нужны ли ещё.
    fn row(&mut self, line: &[u8], mask: &[u8]) -> bool {
        if self.around.is_empty() {
            self.fit.row_alpha(line, mask);
        } else {
            let under = self.fit.blend([0; 3], 0);
            self.around.chunks_exact_mut(3).for_each(|dot| dot.copy_from_slice(&under));
            self.around[self.left * 3..][..line.len()].copy_from_slice(line);
            if !self.opacity.is_empty() {
                let part = &mut self.opacity[self.left..][..line.len() / 3];
                if mask.is_empty() { part.fill(255) } else { part.copy_from_slice(mask) }
            }
            self.fit.row_alpha(&self.around, &self.opacity);
        }
        self.wait = self.wait.saturating_sub(1);
        if self.wait == 0 {
            let below = core::mem::take(&mut self.below);
            self.empty(below);
        }
        !self.fit.full()
    }
}

pub fn read(source: &mut Source, fit: &mut Fit) -> Result {
    let file = source.rest(16 << 20)?;
    let mut rest = file.get(12..).ok_or(Error::BAD_VALUE)?;
    // В начале записано, сколько байтов дальше. Последний, для чётности, пишут не все.
    if (file.len() as u64) + 1 < u64::from(u32::from_le_bytes([file[4], file[5], file[6], file[7]])) + 8 {
        fit.torn();
    }
    let (mut alpha, mut whole, mut corner) = (None, None, None);
    loop {
        let (name, body, next) = chunk(rest).ok_or(Error::BAD_VALUE)?;
        rest = next;
        match name {
            b"VP8X" => whole = three(body, 4).zip(three(body, 7)).map(|(width, height)| (width + 1, height + 1)),
            b"ANMF" => {
                corner = three(body, 0).zip(three(body, 3)).map(|(left, top)| (left * 2, top * 2));
                rest = body.get(16..).ok_or(Error::BAD_VALUE)?; // 16 байтов о месте и времени кадра
            }
            b"ALPH" => alpha = Some(body),
            b"VP8 " => {
                let frame = lossy::Frame::new(body)?;
                let (width, height) = (frame.width, frame.height);
                let mut mask = alpha.map(|data| Mask::new(data, width, height)).transpose()?;
                let mut sheet = Sheet::new(fit, whole, corner, (width, height))?;
                let mut status = Ok(());
                frame.read(&mut |line| {
                    if let Some(mask) = mask.as_mut() {
                        let solid = match mask.row() {
                            Ok(row) => row,
                            Err(why) => {
                                status = Err(why);
                                return false;
                            }
                        };
                        for (dot, &solid) in line.chunks_exact_mut(3).zip(solid) {
                            if solid != 255 {
                                dot.copy_from_slice(&sheet.fit.blend([dot[0], dot[1], dot[2]], solid));
                            }
                        }
                        return sheet.row(line, solid);
                    }
                    sheet.row(line, &[])
                })?;
                return status;
            }
            b"VP8L" => {
                let &[0x2F, a, b, c, d, ref data @ ..] = body else { return Err(Error::BAD_VALUE) };
                let head = u32::from_le_bytes([a, b, c, d]);
                let (width, height) = ((head & 0x3FFF) as usize + 1, (head >> 14 & 0x3FFF) as usize + 1);
                let clear = head >> 28 & 1 != 0;
                if head >> 29 != 0 {
                    return Err(Error::BAD_VALUE);
                }
                let mut sheet = Sheet::new(fit, whole, corner, (width, height))?;
                let mut rgb = room::<u8>(width * 3)?;
                let mut mask = if clear && sheet.fit.has_mask() { room(width)? } else { Vec::new() };
                return lossless::pixels(data, width, height, &mut |line| {
                    for (i, (to, &dot)) in rgb.chunks_exact_mut(3).zip(line).enumerate() {
                        let [b, g, r, solid] = dot.to_le_bytes();
                        if !mask.is_empty() { mask[i] = solid }
                        to.copy_from_slice(&sheet.fit.blend([r, g, b], if clear { solid } else { 255 }));
                    }
                    sheet.row(&rgb, &mask)
                });
            }
            _ => {}
        }
    }
}
