//! Файлы, в которых дорожек несколько.
//!
//! TS — две песни для AY подряд и подпись в последних шестнадцати байтах: `PT3!` длина `PT3!` длина `02TS`. Одна играет на первой
//! микросхеме TurboSound, другая — на второй.
//! MTC (Multitrack Container) — сундук из блоков «имя, длина, данные»: сколько угодно дорожек любого рода, хоть AY вместе с FM.
use super::{Chips, Track, editor, psg, tfc, tfd, tfe, vtx, zxay};
use crate::tags;
use os::alloc::{string::String, vec::Vec};

#[derive(Default)]
pub struct Song {
    pub tracks: Vec<Track>,
    pub title: String,
    pub author: String,
    /// Сколько песен в файле и которая из них эта. Ноль — о других песнях речи нет.
    pub songs: u16,
    pub song: u16,
}
/// Столько микросхем каждого рода мы играем сразу.
const CHIPS: usize = 4;

/// Открыть файл. `id` — его вид из `format.txt`, `number` — номер песни, если в файле их несколько.
pub fn open(id: &str, bytes: &[u8], number: Option<u32>) -> Option<Song> {
    let mut song = Song::default();
    if bytes.starts_with(b"MTC1") {
        multitrack(&mut song, bytes)?;
    } else if bytes.starts_with(b"ZXAY") {
        let found = zxay::open(bytes, number)?;
        (song.tracks, song.songs, song.song) = (Vec::from([found.track]), found.songs, found.song);
    } else {
        song.tracks = one(id, bytes)?;
    }
    let first = song.tracks.first()?;
    if song.title.is_empty() && song.author.is_empty() {
        (song.title, song.author) = (first.title.clone(), first.author.clone());
    }
    Some(song)
}
/// Дорожки файла, который не сундук.
fn one(id: &str, bytes: &[u8]) -> Option<Vec<Track>> {
    let single = |track: Option<Track>| track.map(|track| Vec::from([track]));
    match bytes {
        [b'T', b'F', b'M', b'c', b'o', b'm', ..] => single(tfc::open(bytes)),
        [b'T', b'F', b'M', b'D', ..] => single(tfd::open(bytes)),
        _ if bytes.starts_with(b"TFMfmtV2") => single(tfe::open(bytes)),
        [b'P', b'S', b'G', 0x1A, ..] => single(psg::open(bytes)),
        [b'a' | b'A', b'y' | b'Y', 0..=6, ..] | [b'y' | b'Y', b'm' | b'M', 0..=6, ..] if id == "vtx" => single(vtx::open(bytes)),
        _ => pair(bytes).or_else(|| editor::open(id, bytes)),
    }
}
fn pair(bytes: &[u8]) -> Option<Vec<Track>> {
    let (songs, sign) = bytes.split_last_chunk::<16>()?;
    let [a, b, c, b'!', d, e, f, g, h, b'!', i, j, b'0', b'2', b'T', b'S'] = *sign else { return None };
    let (first, second) = songs.split_at_checked(u16::from_le_bytes([d, e]).into())?;
    let second = second.get(..u16::from_le_bytes([i, j]).into())?;
    let open = |kind: [u8; 3], bytes: &[u8]| editor::open(str::from_utf8(&kind.map(|letter| letter.to_ascii_lowercase())).ok()?, bytes);
    let mut tracks = open([a, b, c], first)?;
    tracks.extend(open([f, g, h], second)?);
    Some(tracks)
}

/// Блоки сундука: имя из четырёх букв, длина (старший байт первый), данные. Блоки выровнены по чётным байтам.
fn blocks(mut bytes: &[u8]) -> impl Iterator<Item = (&[u8; 4], &[u8])> {
    core::iter::from_fn(move || {
        let (name, rest) = bytes.split_first_chunk::<4>()?;
        let (size, rest) = rest.split_first_chunk::<4>()?;
        let size = u32::from_be_bytes(*size) as usize;
        let data = rest.get(..size)?;
        bytes = rest.get(size + (size & 1)..).unwrap_or(&[]);
        Some((name, data))
    })
}
fn multitrack(song: &mut Song, bytes: &[u8]) -> Option<()> {
    let (_, body) = blocks(bytes).next()?;
    for (name, data) in blocks(body) {
        match name {
            b"NAME" => song.title = tags::unknown(data),
            b"AUTH" => song.author = tags::unknown(data),
            b"TRCK" => {
                let tracks = track(data)?;
                song.tracks.extend(tracks);
            }
            _ => {}
        }
    }
    let count = |of: fn(Chips) -> usize| song.tracks.iter().map(|track| of(track.chips)).sum::<usize>();
    let ay = count(|chips| if let Chips::Ay(count) = chips { count } else { 0 });
    let fm = count(|chips| if let Chips::Fm(count) = chips { count } else { 0 });
    (ay <= CHIPS && fm <= CHIPS).then_some(())
}
/// Дорожка: её данные (бывает, в нескольких видах — берём первый понятный) и имя файла, из которого она взята.
fn track(body: &[u8]) -> Option<Vec<Track>> {
    let name = blocks(body).find_map(|(name, data)| if name == b"PROP" { data.strip_prefix(b"Filename=") } else { None }).unwrap_or(b"");
    let kind = name.rsplit(|&letter| letter == b'.').next().unwrap_or(b"").to_ascii_lowercase();
    let kind = str::from_utf8(&kind).unwrap_or("");
    blocks(body).filter(|(name, _)| *name == b"DATA").find_map(|(_, data)| one(kind, data))
}
