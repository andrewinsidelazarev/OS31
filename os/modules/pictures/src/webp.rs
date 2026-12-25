//! WebP: с потерями (это кадр видео VP8), без потерь и с прозрачностью. У движущейся картинки берём первый кадр.
//!
//! Файл — это куски: имя, размер, данные. `VP8 ` — картинка с потерями, `ALPH` — её прозрачность, `VP8L` — картинка без потерь, `ANMF` —
//! кадр, внутри которого лежат такие же куски.
mod lossless;
mod lossy;
mod tables;

use crate::{fit::Fit, room, source::Source};
use os::{Error, Result, alloc::vec::Vec};

/// Кусок с таким именем и всё, что за ним. Файл оборвался — сколько есть.
fn chunk(data: &[u8]) -> Option<(&[u8], &[u8], &[u8])> {
    let (head, rest) = data.split_at_checked(8)?;
    let size = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
    let body = &rest[..size.min(rest.len())];
    Some((&head[..4], body, rest.get(size.saturating_add(size & 1)..).unwrap_or(&[])))
}

/// Прозрачность: по байту на точку. Она бывает сжата как картинка без потерь, а записаны могут быть разницы с соседями.
fn transparency(data: &[u8], width: usize, height: usize) -> Result<Vec<u8>> {
    let (&how, data) = data.split_first().ok_or(Error::BAD_VALUE)?;
    let mut solid = room::<u8>(width * height)?;
    if how & 3 == 0 {
        let size = data.len().min(solid.len());
        solid[..size].copy_from_slice(&data[..size]);
    } else {
        let mut lines = solid.chunks_exact_mut(width);
        lossless::pixels(data, width, height, &mut |line| {
            let Some(to) = lines.next() else { return false };
            to.iter_mut().zip(line).for_each(|(to, dot)| *to = (dot >> 8) as u8);
            true
        })?;
    }
    let filter = how >> 2 & 3;
    for at in 0..if filter == 0 { 0 } else { solid.len() } {
        let (x, y) = (at % width, at / width);
        let up = |at: usize| if y == 0 { 0 } else { solid[at - width] };
        let near = match (x, y, filter) {
            (0, ..) => up(at),
            (_, 0, _) | (_, _, 1) => solid[at - 1],
            (_, _, 2) => up(at),
            _ => (i32::from(solid[at - 1]) + i32::from(up(at)) - i32::from(up(at - 1))).clamp(0, 255) as u8,
        };
        solid[at] = solid[at].wrapping_add(near);
    }
    Ok(solid)
}

pub fn read(source: &mut Source, fit: &mut Fit) -> Result {
    let file = source.rest(16 << 20)?;
    let mut rest = file.get(12..).ok_or(Error::BAD_VALUE)?;
    let mut alpha = None;
    loop {
        let (name, body, next) = chunk(rest).ok_or(Error::BAD_VALUE)?;
        rest = next;
        match name {
            b"ANMF" => rest = body.get(16..).ok_or(Error::BAD_VALUE)?, // 16 байтов о месте и времени кадра
            b"ALPH" => alpha = Some(body),
            b"VP8 " => {
                let frame = lossy::Frame::new(body)?;
                let (width, height) = (frame.width, frame.height);
                let solid = alpha.map(|data| transparency(data, width, height)).transpose()?;
                fit.size(width, height, false)?;
                fit.begin(width, height)?;
                let mut lines = solid.as_deref().map(|solid| solid.chunks_exact(width));
                return frame.read(&mut |line| {
                    if let Some(solid) = lines.as_mut().and_then(Iterator::next) {
                        for (dot, &solid) in line.chunks_exact_mut(3).zip(solid) {
                            dot.copy_from_slice(&fit.blend([dot[0], dot[1], dot[2]], solid));
                        }
                    }
                    fit.row(line);
                    !fit.full()
                });
            }
            b"VP8L" => {
                let &[0x2F, a, b, c, d, ref data @ ..] = body else { return Err(Error::BAD_VALUE) };
                let head = u32::from_le_bytes([a, b, c, d]);
                let (width, height) = ((head & 0x3FFF) as usize + 1, (head >> 14 & 0x3FFF) as usize + 1);
                let clear = head >> 28 & 1 != 0;
                if head >> 29 != 0 {
                    return Err(Error::BAD_VALUE);
                }
                fit.size(width, height, false)?;
                fit.begin(width, height)?;
                let mut rgb = room::<u8>(width * 3)?;
                return lossless::pixels(data, width, height, &mut |line| {
                    for (to, &dot) in rgb.chunks_exact_mut(3).zip(line) {
                        let [b, g, r, solid] = dot.to_le_bytes();
                        to.copy_from_slice(&fit.blend([r, g, b], if clear { solid } else { 255 }));
                    }
                    fit.row(&rgb);
                    !fit.full()
                });
            }
            _ => {}
        }
    }
}
