//! TGA Video v0.2. Один кадр за четыре такта экрана TS-Config — ровно 81 920 мкс.
#![no_std]
#[path = "../../mp3/src/layer3.rs"]
mod layer3;
#[path = "../../mp3/src/tables.rs"]
mod tables;
#[path = "../../common/track.rs"]
mod track;

use os::{Error, Result, alloc::vec::Vec, codec::{Job, Source, Video, add}, video::About};
use track::Track;

os::program!(main);

fn main() -> Result {
    os::codec::videos(open)
}

struct Tgv {
    about: About,
    start: u64,
    lines: u32,
    track: Option<Track>,
}

/// Звук между заголовком и первым кадром. Путь до любого кадра видео известен
/// из его размера, а для звука запомним по одному смещению на кадр MP3.
fn sound(source: &mut Source, end: u64) -> Result<Option<Track>> {
    if end == 512 {
        return Ok(None);
    }
    let mut offsets = Vec::new();
    let mut at = 512;
    let mut first = None;
    let mut tag = [0; 10];
    source.exact(&mut tag)?;
    if tag.starts_with(b"ID3") && tag[6..].iter().all(|b| *b < 128) {
        at += 10 + tag[6..].iter().fold(0u64, |v, &b| (v << 7) + u64::from(b));
    }
    while at + 4 <= end {
        source.seek(at);
        let mut four = [0; 4];
        source.exact(&mut four)?;
        let Some(head) = layer3::Header::read(&four) else {
            if !offsets.is_empty() && (four == [0; 4] || four.starts_with(b"TAG")) {
                break;
            }
            at += 1;
            continue;
        };
        if first.is_some_and(|known| !head.same(&known)) || at + head.size() as u64 > end {
            return Err(Error::BAD_VALUE);
        }
        first = Some(head);
        add(&mut offsets, at as u32)?;
        at += head.size() as u64;
    }
    Track::new(source, offsets, true).map(Some)
}

fn open(_: &Job, source: &mut Source) -> Result<Tgv> {
    let mut head = [0; 512];
    source.exact(&mut head)?;
    let start = 512 * (1 + u64::from(u16::from_le_bytes([head[16], head[17]])));
    let lines = u32::from(u16::from_le_bytes([head[32], head[33]]));
    if !head.starts_with(b"TGA Video") || !(2..=256).contains(&lines) || lines % 2 != 0 {
        return Err(Error::BAD_VALUE);
    }
    let bytes = source.size().checked_sub(start).ok_or(Error::BAD_VALUE)?;
    let stride = u64::from(512 + 256 * lines);
    if bytes == 0 || bytes % stride != 0 {
        return Err(Error::BAD_VALUE);
    }
    let frames = u32::try_from(bytes / stride).map_err(|_| Error::TOO_BIG)?;
    let track = sound(source, start)?;
    let about = About { frames, ticks: 3125, scale: 256, rate: track.as_ref().map_or(0, Track::rate) };
    Ok(Tgv { about, start, lines, track })
}

impl Video for Tgv {
    fn about(&self) -> About {
        self.about
    }
    fn frame(&mut self, source: &mut Source, number: u32, packet: &mut Vec<u8>) -> Result<u32> {
        if let Some(track) = &mut self.track {
            track.sound(source, self.about, number, 0, packet, |_, _, _| Ok(()))?;
        }
        source.seek(self.start + u64::from(number) * u64::from(512 + 256 * self.lines));
        let mut colors = [0; 512];
        source.exact(&mut colors)?;
        for pair in colors.chunks_exact_mut(2) {
            let rgb = u16::from_le_bytes([pair[0], pair[1]]);
            let pixel = ((rgb & 0x7FE0) << 1) | (rgb & 31);
            pair.copy_from_slice(&pixel.to_le_bytes());
        }
        let count = self.lines as usize * 512;
        packet.try_reserve(count).map_err(|_| Error::NO_MEMORY)?;
        let mut row = [0; 256];
        for _ in 0..self.lines {
            source.exact(&mut row)?;
            for dot in row {
                let at = usize::from(dot) * 2;
                packet.extend_from_slice(&colors[at..at + 2]);
            }
        }
        Ok(256 | self.lines << 16)
    }
}
