//! Подписи песен: название, исполнитель, альбом, год, обложка.
//!
//! Записаны они в файлах по-разному, но читаются всюду одинаково, поэтому лежат здесь, а не в каждом модуле:
//!   ID3v2 — в начале MP3 (и внутри WAV и AIFF): заголовок, а за ним рамки — «TIT2, столько-то байтов, текст»;
//!   ID3v1 — последние 128 байтов старых MP3: поля постоянной длины;
//!   Vorbis — в FLAC и OGG: строки вида `ARTIST=Имя`, всегда в UTF-8.
//! Файл чужой, поэтому ни одному размеру внутри него не верим: не сошлось — подпись просто остаётся пустой, а песня играет.
#![allow(dead_code)] // каждому модулю нужна своя часть
use crate::letters;
use os::{
    alloc::{string::String, vec::Vec},
    codec::{Cover, Song, Source, room},
};

/// Длиннее этого подписей не бывает: дальше — не название, а чьи-то данные.
const TEXT_MOST: usize = 2048;
const PICTURE_MOST: usize = 8 << 20;

/// Текст, у которого кодировку не назвали. По уставу ID3 это латиница Западной Европы, а на деле — та, что стояла у того, кто
/// подписывал: у нас обычно CP1251, в старых трекерах — CP866.
pub fn unknown(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|byte| *byte == 0).unwrap_or(bytes.len());
    let bytes = &bytes[..end];
    if let Ok(text) = core::str::from_utf8(bytes) {
        return text.trim().into();
    }
    let encoding = letters::guess(bytes);
    // Русское слово — это несколько русских букв подряд, а в «Motörhead» и «Café» буква с точками стоит между латинскими. Подряд
    // не нашлось — значит, Западная Европа: её буквы в Юникоде стоят на тех же номерах, что и в файле.
    let russian = bytes.windows(2).any(|pair| pair.iter().all(|byte| *byte >= 0x80)) && letters::score(encoding, bytes) > 0;
    bytes.iter().map(|&byte| if russian { letters::sign(encoding, byte) } else { char::from(byte) }).collect::<String>().trim().into()
}

/// Два байта на знак. `big` — старший байт первым.
fn wide(bytes: &[u8], mut big: bool) -> String {
    let mut bytes = bytes;
    match bytes {
        [0xFF, 0xFE, ..] => (big, bytes) = (false, &bytes[2..]),
        [0xFE, 0xFF, ..] => (big, bytes) = (true, &bytes[2..]),
        _ => {}
    }
    let units = bytes.chunks_exact(2).map(|pair| if big { u16::from_be_bytes([pair[0], pair[1]]) } else { u16::from_le_bytes([pair[0], pair[1]]) });
    char::decode_utf16(units.take_while(|unit| *unit != 0)).map(|sign| sign.unwrap_or('\u{FFFD}')).collect::<String>().trim().into()
}
/// Текст рамки ID3v2: первый байт — кодировка.
fn text(frame: &[u8]) -> String {
    let Some((encoding, text)) = frame.split_first() else { return String::new() };
    match encoding {
        1 => wide(text, false),
        2 => wide(text, true),
        3 => String::from_utf8_lossy(text.split(|byte| *byte == 0).next().unwrap_or(&[])).trim().into(),
        _ => unknown(text),
    }
}
/// Год — первые четыре цифры даты.
fn year(text: &str) -> String {
    text.chars().take(4).collect()
}
/// Число из четырёх байтов по семь разрядов: так ID3 прячет от проигрывателей сочетания, похожие на начало кадра MP3.
fn seven(bytes: &[u8]) -> usize {
    bytes.iter().fold(0, |sum, byte| sum << 7 | usize::from(byte & 0x7F))
}
fn plain(bytes: &[u8]) -> usize {
    bytes.iter().fold(0, |sum, byte| sum << 8 | usize::from(*byte))
}
/// Вернуть байты, как были: после каждого FF писатель вставил лишний ноль.
fn joined(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut last = 0;
    for &byte in bytes {
        if !(last == 0xFF && byte == 0) {
            out.push(byte);
        }
        last = byte;
    }
    out
}

/// ID3v2 с того места, где стоит `source`. Ответ — где он кончается; если его здесь нет — `None`, а `source` стоит на прежнем месте.
pub fn id3(source: &mut Source, song: &mut Song) -> Option<u64> {
    let start = source.at();
    let mut head = [0; 10];
    if source.read(&mut head) < 10 || &head[..3] != b"ID3" || head[3] > 4 || head[6..].iter().any(|byte| *byte > 0x7F) {
        source.seek(start);
        return None;
    }
    let (version, flags) = (head[3], head[5]);
    let end = start + 10 + seven(&head[6..]) as u64;
    let after = end + if flags & 0x10 != 0 { 10 } else { 0 };
    let spread = flags & 0x80 != 0 && version < 4; // лишние нули вставлены во всю подпись
    if flags & 0x40 != 0 && version > 2 {
        // Дополнительный заголовок: в нём нет ничего нужного.
        let mut size = [0; 4];
        source.read(&mut size);
        source.skip(if version == 4 { seven(&size).saturating_sub(4) } else { plain(&size) } as u64);
    }
    let mut best = false; // обложка-«лицо» уже найдена
    let wide = if version == 2 { 6 } else { 10 };
    while source.at() + wide < end {
        let mut head = [0; 10];
        if source.read(&mut head[..wide as usize]) < wide as usize || head[0] == 0 {
            break; // дальше — пустое место, оставленное про запас
        }
        let (name, size) = match version {
            2 => (&head[..3], plain(&head[3..6])),
            3 => (&head[..4], plain(&head[4..8])),
            _ => (&head[..4], seven(&head[4..8])),
        };
        let next = source.at() + size as u64;
        if size == 0 || next > end {
            break;
        }
        let own = version == 4 && head[9] & 0x02 != 0; // лишние нули — только в этой рамке
        let extra = if version == 4 && head[9] & 0x01 != 0 { 4 } else { 0 }; // перед данными — их длина
        let packed = version > 2 && head[9] & (if version == 4 { 0x0C } else { 0xC0 }) != 0; // сжата или зашифрована
        match name {
            _ if packed => {}
            b"TT2" | b"TIT2" | b"TP1" | b"TPE1" | b"TAL" | b"TALB" | b"TYE" | b"TYER" | b"TDRC" => {
                let mut frame = os::alloc::vec![0; size.min(TEXT_MOST)];
                let got = source.read(&mut frame);
                frame.truncate(got);
                let frame = if own || spread { joined(&frame) } else { frame };
                let found = text(frame.get(extra..).unwrap_or(&[]));
                let to = match name[1] {
                    b'T' | b'I' => &mut song.title,
                    b'P' => &mut song.artist,
                    b'A' => &mut song.album,
                    _ => &mut song.year,
                };
                if to.is_empty() {
                    *to = if name[1] == b'Y' || name == b"TDRC" { year(&found) } else { found };
                }
            }
            b"PIC" | b"APIC" if !best && size <= PICTURE_MOST => {
                // Перед картинкой: кодировка, вид («image/jpeg»), что на ней (3 — лицо альбома) и подпись к ней.
                let mut front = [0; 512];
                let begin = source.at();
                let got = source.read(&mut front[..size.min(512)]);
                if let Some((kind, skip)) = before_picture(&front[extra.min(got)..got], version == 2) {
                    let skip = skip + extra;
                    song.cover = if own || spread {
                        let mut whole = room(size).unwrap_or_default();
                        source.seek(begin);
                        source.read(&mut whole);
                        // Лишние нули стоят и перед картинкой, поэтому её начало ищем заново в исправленном.
                        let whole = joined(&whole);
                        before_picture(whole.get(extra..).unwrap_or(&[]), version == 2)
                            .map_or(Cover::None, |(_, skip)| Cover::Data(whole[skip + extra..].to_vec()))
                    } else {
                        Cover::Place(begin + skip as u64, size - skip)
                    };
                    best = kind == 3;
                }
            }
            _ => {}
        }
        source.seek(next);
    }
    source.seek(after);
    Some(after)
}
/// Что стоит в рамке перед картинкой: вид изображённого и сколько байтов пропустить.
fn before_picture(frame: &[u8], old: bool) -> Option<(u8, usize)> {
    let encoding = *frame.first()?;
    let kind = if old { 4 } else { 1 + frame.get(1..)?.iter().position(|byte| *byte == 0)? + 1 };
    let text = kind + 1;
    let rest = frame.get(text..)?;
    // Подпись кончается нулём, а у двухбайтных кодировок — двумя, с чётного места.
    let end = if encoding == 1 || encoding == 2 {
        rest.chunks_exact(2).position(|pair| pair == [0, 0])? * 2 + 2
    } else {
        rest.iter().position(|byte| *byte == 0)? + 1
    };
    Some((*frame.get(kind)?, text + end))
}

/// ID3v1: последние 128 байтов файла. Заполняет только то, что ещё пусто. `true` — подпись есть.
pub fn id3_old(source: &mut Source, song: &mut Song) -> bool {
    let mut tag = [0; 128];
    if source.size() < 128 {
        return false;
    }
    source.seek(source.size() - 128);
    if source.read(&mut tag) < 128 || &tag[..3] != b"TAG" {
        return false;
    }
    for (to, part) in [(&mut song.title, &tag[3..33]), (&mut song.artist, &tag[33..63]), (&mut song.album, &tag[63..93]), (&mut song.year, &tag[93..97])] {
        if to.is_empty() {
            *to = unknown(part);
        }
    }
    true
}

/// Одна строка подписи Vorbis: `ARTIST=Имя`.
pub fn vorbis(line: &[u8], song: &mut Song) {
    let line = &line[..line.len().min(TEXT_MOST)];
    let Some(at) = line.iter().position(|byte| *byte == b'=') else { return };
    let (name, value) = (&line[..at], String::from_utf8_lossy(&line[at + 1..]));
    let same = |other: &str| name.eq_ignore_ascii_case(other.as_bytes());
    let to = if same("TITLE") {
        &mut song.title
    } else if same("ARTIST") {
        &mut song.artist
    } else if same("ALBUM") {
        &mut song.album
    } else if same("DATE") || same("YEAR") {
        &mut song.year
    } else {
        return;
    };
    if to.is_empty() {
        *to = if same("DATE") { year(&value) } else { value.trim().into() };
    } else if same("ARTIST") {
        // Исполнителей может быть несколько: каждый — своей строкой.
        to.push_str(", ");
        to.push_str(value.trim());
    }
}
/// Описание картинки во FLAC и OGG. `head` — его начало; ответ — вид изображённого (3 — лицо альбома), с какого байта картинка и сколько в ней.
pub fn flac_picture(head: &[u8]) -> Option<(u32, usize, usize)> {
    let number = |at: usize| head.get(at..at + 4).map(plain);
    let mime = number(4)?;
    let text = number(8usize.checked_add(mime)?)?;
    let size = 12usize.checked_add(mime)?.checked_add(text)?.checked_add(16)?; // ширина, высота, глубина, число красок
    Some((number(0)? as u32, size + 4, number(size)?))
}
