//! Адреса данных кадров AVI. Классический idx1 общий для двух дорожек.
//! У большого OpenDML в каждой strl свой indx со ссылками на таблицы ix00 и ix01.
//! В памяти остаётся только по четыре байта на кадр JPEG или MP3, файл читается по мере показа.
use super::Source;
use os::{Error, Result, alloc::vec::Vec, codec::add, video::About};

pub fn word(bytes: &[u8]) -> u32 {
    u32::from_le_bytes(bytes[..4].try_into().unwrap())
}
fn long(bytes: &[u8]) -> u64 {
    u64::from_le_bytes(bytes[..8].try_into().unwrap())
}

#[derive(Clone, Copy, Default)]
struct Range {
    at: u64,
    end: u64,
}
impl Range {
    fn take<const N: usize>(&mut self, source: &mut Source) -> Result<[u8; N]> {
        if self.at + N as u64 > self.end {
            return Err(Error::BAD_VALUE);
        }
        source.seek(self.at);
        let mut bytes = [0; N];
        source.exact(&mut bytes)?;
        self.at += N as u64;
        Ok(bytes)
    }
    fn chunk(&mut self, source: &mut Source) -> Result<([u8; 4], Self)> {
        let head = self.take::<8>(source)?;
        let size = u64::from(word(&head[4..]));
        let part = Range { at: self.at, end: self.at + size };
        self.at = part.end + (size & 1);
        if self.at > self.end {
            return Err(Error::BAD_VALUE);
        }
        Ok((head[..4].try_into().unwrap(), part))
    }
}

struct Stream {
    head: [u8; 36],
    format: [u8; 20],
    index: Option<Range>,
}
fn streams(source: &mut Source, mut header: Range) -> Result<Vec<Stream>> {
    let mut list = Vec::new();
    while header.at < header.end {
        let (tag, mut area) = header.chunk(source)?;
        if &tag != b"LIST" || &area.take::<4>(source)? != b"strl" {
            continue;
        }
        if list.len() >= 2 {
            return Err(Error::NO_OPERATION);
        }
        let mut stream = Stream { head: [0; 36], format: [0; 20], index: None };
        while area.at < area.end {
            let (tag, mut part) = area.chunk(source)?;
            match &tag {
                b"strh" => stream.head = part.take(source)?,
                b"strf" => {
                    let bytes = part.take::<16>(source)?;
                    stream.format[..16].copy_from_slice(&bytes);
                    if part.end - part.at >= 4 {
                        stream.format[16..].copy_from_slice(&part.take::<4>(source)?);
                    }
                }
                b"indx" => stream.index = Some(part),
                _ => {}
            }
        }
        list.push(stream);
    }
    Ok(list)
}

fn record(list: &mut Vec<u32>, offset: u64, size: u32, data: Range, video: bool) -> Result {
    if offset < data.at + 8 || offset.checked_add(u64::from(size)).is_none_or(|end| end > data.end)
        || list.last().is_some_and(|last| u64::from(*last) >= offset) {
        return Err(Error::BAD_VALUE);
    }
    // В AVI пустой 00dc занимает один период. Сохраняем адрес предыдущей
    // картинки, чтобы воспроизведение и произвольная перемотка работали одинаково.
    if size == 0 {
        if !video { return Err(Error::BAD_VALUE) }
        let last = *list.last().ok_or(Error::BAD_VALUE)?;
        return add(list, last);
    }
    add(list, u32::try_from(offset).map_err(|_| Error::TOO_BIG)?)
}

#[derive(Default)]
pub struct Entries {
    pub offsets: Vec<u32>,
    // У PCM границы чанков не обязаны совпадать с границами кадров.
    pub ends: Option<Vec<u32>>,
}
impl Entries {
    fn push(&mut self, size: u32) -> Result {
        if let Some(ends) = &mut self.ends {
            let end = ends.last().copied().unwrap_or(0u32).checked_add(size).ok_or(Error::TOO_BIG)?;
            add(ends, end)?;
        }
        Ok(())
    }
}

fn classic(source: &mut Source, data: Range, mut index: Range, video: &mut Vec<u32>, audio: &mut Entries) -> Result {
    // dwOffset у FFmpeg отсчитывается от букв movi и указывает на заголовок чанка.
    let mut base = None;
    while index.at < index.end {
        let entry = index.take::<16>(source)?;
        let size = word(&entry[12..]);
        let list = match &entry[..4] {
            b"00dc" | b"00db" => &mut *video,
            b"01wb" => {
                audio.push(size)?;
                &mut audio.offsets
            }
            _ => continue,
        };
        let off = u64::from(word(&entry[8..]));
        let origin = *base.get_or_insert(if off == data.at { 0 } else { data.at - 4 });
        record(list, origin + off + 8, size, data, &entry[..4] != b"01wb")?;
    }
    Ok(())
}

fn extended(source: &mut Source, mut index: Range, tag: &[u8; 4], output: &mut Entries, areas: &[Range]) -> Result {
    let head = index.take::<24>(source)?;
    if head[..4] != [4, 0, 0, 0] || &head[8..12] != tag {
        return Err(Error::BAD_VALUE);
    }
    for _ in 0..word(&head[4..]) {
        let block = index.take::<16>(source)?;
        let at = long(&block);
        if at >= source.size() {
            return Err(Error::BAD_VALUE);
        }
        let (name, mut table) = Range { at, end: source.size() }.chunk(source)?;
        let header = table.take::<24>(source)?;
        if name != [b'i', b'x', tag[0], tag[1]] || header[..4] != [2, 0, 0, 1] || &header[8..12] != tag {
            return Err(Error::BAD_VALUE);
        }
        let base = long(&header[12..]);
        let area = areas.iter().find(|area| area.at <= at && at < area.end).ok_or(Error::BAD_VALUE)?;
        for _ in 0..word(&header[4..]) {
            let entry = table.take::<8>(source)?;
            let offset = base.checked_add(u64::from(word(&entry))).ok_or(Error::BAD_VALUE)?;
            let size = word(&entry[4..]) & 0x7FFF_FFFF;
            record(&mut output.offsets, offset, size, *area, tag == b"00dc")?;
            output.push(size)?;
        }
    }
    Ok(())
}

pub fn read(source: &mut Source) -> Result<(About, Vec<u32>, Entries, Option<(u64, u64)>)> {
    if source.size() > 1 << 32 {
        return Err(Error::TOO_BIG);
    }
    let mut file = Range { at: 0, end: source.size() };
    let (mut tracks, mut areas, mut idx1) = (Vec::new(), Vec::new(), None);
    while file.at < file.end {
        let (tag, mut riff) = file.chunk(source)?;
        let kind = riff.take::<4>(source)?;
        if &tag != b"RIFF" || &kind != if areas.is_empty() { b"AVI " } else { b"AVIX" } {
            return Err(Error::BAD_VALUE);
        }
        while riff.at < riff.end {
            let (tag, mut part) = riff.chunk(source)?;
            match &tag {
                b"LIST" => match &part.take::<4>(source)? {
                    b"hdrl" => tracks = streams(source, part)?,
                    b"movi" => add(&mut areas, part)?,
                    _ => {}
                },
                b"idx1" => idx1 = Some(part),
                _ => {}
            }
        }
    }
    let video = tracks.first().ok_or(Error::BAD_VALUE)?;
    let data = *areas.first().ok_or(Error::BAD_VALUE)?;
    if &video.head[..4] != b"vids" || &video.format[16..] != b"MJPG" {
        return Err(Error::NO_OPERATION);
    }
    let mut about = About {
        ticks: word(&video.head[24..]), scale: word(&video.head[20..]), frames: word(&video.head[32..]), rate: 0,
    };
    let sound = tracks.get(1);
    let mut audio = Entries::default();
    if let Some(sound) = sound {
        if &sound.head[..4] != b"auds" {
            return Err(Error::NO_OPERATION);
        }
        about.rate = word(&sound.format[4..]);
        match &sound.format[..4] {
            [0x55, 0, 2, 0] if about.rate == 44100 => {}
            [1, 0, 1, 0] if (4000..=48000).contains(&about.rate)
                && word(&sound.format[8..]) == about.rate && sound.format[12..16] == [1, 0, 8, 0] => {
                audio.ends = Some(Vec::new());
            }
            _ => return Err(Error::NO_OPERATION),
        }
    }
    let mut pictures = Entries::default();
    if let Some(super_index) = video.index {
        extended(source, super_index, b"00dc", &mut pictures, &areas)?;
        if let Some(sound) = sound {
            extended(source, sound.index.ok_or(Error::NOT_FOUND)?, b"01wb", &mut audio, &areas)?;
        }
    } else if let Some(index) = idx1.filter(|_| areas.len() == 1) {
        classic(source, data, index, &mut pictures.offsets, &mut audio)?;
    } else {
        return Err(Error::NOT_FOUND);
    }
    let pictures = pictures.offsets;
    if pictures.is_empty() || pictures.len() != about.frames as usize || sound.is_some() == audio.offsets.is_empty() {
        return Err(Error::BAD_VALUE);
    }
    let total = audio.ends.as_ref().and_then(|ends| ends.last().copied()).map_or(audio.offsets.len(), |n| n as usize);
    if let Some(sound) = sound && word(&sound.head[32..]) as usize != total {
        return Err(Error::BAD_VALUE);
    }
    Ok((about, pictures, audio, (areas.len() == 1).then_some((data.at, data.end))))
}
