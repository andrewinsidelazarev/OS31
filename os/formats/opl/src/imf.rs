//! IMF — музыка игр id Software: Commander Keen, Wolfenstein 3D. Команда — регистр, число и сколько потом подождать.
use crate::{
    chips::{Kind, Part},
    score::{Format, Place, Score, Step, half, text, word},
};
use os::alloc::{string::String, vec, vec::Vec};

pub fn next(rest: &[u8], place: &mut Place) -> Step {
    let Some(&[register, value, low, high]) = rest.first_chunk() else { return Step::End };
    // Команда отдаётся в два приёма: сначала запись, потом ожидание. Что запись уже отдали, помнит `half`.
    place.half ^= 1;
    if place.half != 0 {
        return Step::Write(0, 0, register, value);
    }
    place.at += 4;
    Step::Wait(u16::from_le_bytes([low, high]).into())
}

/// `fast` — файл из Wolfenstein 3D: у него тиков в секунде больше. В самом файле об этом ни слова, только в расширении имени.
pub fn read(data: Vec<u8>, fast: bool) -> Option<Score> {
    let [mut title, mut album, mut artist] = [String::new(), String::new(), String::new()];
    let (mut at, mut size) = (0, 2);
    if let Some(rest) = data.strip_prefix(b"ADLIB\x01") {
        let (name, rest) = text(rest);
        let (game, rest) = text(rest);
        (title, album, at, size) = (name, game, data.len() - rest.len() + 1, 4);
    }
    let length = if size == 4 { word(&data, at) } else { half(&data, at) };
    let commands = if length == 0 {
        at..data.len() // размера в файле нет: одни команды
    } else {
        let start = at + size;
        let end = start.saturating_add(length).min(data.len());
        if let Some(tail) = data.get(end..).and_then(|tail| tail.strip_prefix(b"\x1A")) {
            let (name, rest) = text(tail);
            (title, artist) = (name, text(rest).0);
        }
        start..end
    };
    let parts = vec![Part { kind: Kind::Opl2, clock: 3_579_545 }];
    let units = if fast { 700 } else { 560 };
    (commands.len() >= 4).then_some(Score {
        data,
        format: Format::Imf,
        commands,
        again: None,
        parts,
        units,
        step: 1,
        title,
        artist,
        album,
        year: String::new(),
    })
}
