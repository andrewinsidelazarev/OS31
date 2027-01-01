//! S3M — Scream Tracker 3, DOS. До 32 дорожек, у каждой записи своя частота. Место узоров и записей указано в шестнадцатых долях
//! килобайта: так в DOS считали адреса.
use crate::{
    effects,
    height::shift_of,
    load::{self, Body, How, Keep, length, little16, little32, title},
    song::{Event, Instrument, KEY_OFF, Module, Pattern, Pitch, Sample, Tracker, Voicing, flow, quirk},
};
use os::{
    Error, Result,
    alloc::{vec, vec::Vec},
    codec::{Source, add},
};

/// Эффекты S3M — буквы от A до Z; 0 — такого нет.
const NO: u8 = 0xFF;
const EFFECTS: [u8; 27] = [
    NO,
    effects::SCREAM_SPEED,
    effects::JUMP,
    effects::BREAK,
    effects::VOLUME_SLIDE,
    effects::PORTA_DOWN,
    effects::PORTA_UP,
    effects::TONE_PORTA,
    effects::VIBRATO,
    effects::TREMOR,
    effects::SCREAM_ARPEGGIO,
    effects::VIBRATO_AND_VOLUME,
    effects::TONE_AND_VOLUME,
    NO,
    NO,
    effects::OFFSET,
    NO,
    effects::MULTI_RETRIG,
    effects::TREMOLO,
    effects::EXTENDED,
    effects::TEMPO,
    effects::FINE_VIBRATO,
    effects::SONG_VOLUME,
    NO,
    effects::SET_PAN,
    NO,
    NO,
];
fn effect(letter: u8, value: u8) -> (u8, u8) {
    let low = value & 15;
    let special = |kind: u8| (effects::EXTENDED, kind << 4 | low);
    match EFFECTS.get(usize::from(letter)).copied().unwrap_or(NO) {
        NO => (0, 0),
        effects::TEMPO if value < 0x20 => (0, 0),
        effects::EXTENDED => match value >> 4 {
            1 => special(effects::STEPS),
            2 => (effects::EXTENDED, effects::FINE_TUNE << 4 | low.wrapping_sub(8) & 15),
            3 => special(effects::VIBRATO_WAVE),
            4 => special(effects::TREMOLO_WAVE),
            8 => (effects::SET_PAN, low << 4),
            11 => special(effects::LOOP),
            5..=7 | 9 | 10 => (0, 0),
            12 if low == 0 => (0, 0),
            _ => (effects::EXTENDED, value),
        },
        // Место между колонками — от нуля до 0x80; 0xA4 — «отовсюду».
        effects::SET_PAN if value == 0xA4 => (effects::SURROUND, 1),
        effects::SET_PAN => (effects::SET_PAN, value.saturating_mul(2)),
        kind => (kind, value),
    }
}

pub fn open(source: &mut Source, keep: Keep) -> Result<Module> {
    let mut head = [0; 96];
    source.exact(&mut head)?;
    let [orders, instruments, patterns, flags, version, kind] = [32, 34, 36, 38, 40, 42].map(|at| little16(&head[at..]) as usize);
    if !(1..=2).contains(&kind) || orders > 255 || instruments > 255 || patterns > 255 {
        return Err(Error::BAD_VALUE);
    }
    let mut song = Module::new("S3M", Tracker::ScreamTracker);
    song.title = title(&head[..28]);
    song.quirks = quirk::SCREAM | quirk::ARPEGGIO_MEMORY | quirk::SCREAM_BUGS;
    song.flow = flow::SCREAM;
    if flags & 0x10 != 0 {
        song.pitch = Pitch::AmigaThreeOctaves;
    }
    if flags & 0x40 != 0 || version == 0x1300 {
        song.quirks |= quirk::SLIDE_ALWAYS;
    }
    (song.speed, song.tempo) = (i32::from(head[49]), i32::from(head[50]));
    let (master, stereo);
    if kind == 1 {
        (master, stereo) = ((i32::from(head[51] & 15) + 1) * 16, head[51] & 0x10 != 0);
        song.mix = master.min(0x7F);
    } else if matches!(head[51], 0x02 | 0x12) {
        (song.mix, stereo) = (0x20, head[51] & 0x10 != 0);
    } else {
        (master, stereo) = (i32::from(head[51] & 0x7F), head[51] & 0x80 != 0);
        song.mix = if master == 0 { 48 } else { master.max(16) };
    }
    song.mix_usual = 48;
    if !stereo {
        song.mix = song.mix * 8 / 11;
    }
    let mut count = 0;
    for (i, &place) in head[64..96].iter().enumerate().filter(|(_, place)| **place != 0xFF) {
        count = i + 1;
        song.tracks[i].pan = match place & 0x1F {
            0..8 if stereo => 0x30,
            8..16 if stereo => 0xC0,
            _ => 0x80,
        };
    }
    song.tracks.truncate(count.max(1));
    song.orders = vec![0; orders];
    source.exact(&mut song.orders)?;
    let mut places = vec![0; (instruments + patterns) * 2];
    source.exact(&mut places)?;
    let places: Vec<u64> = places.chunks_exact(2).map(|bytes| little16(bytes) as u64 * 16).collect();
    if head[53] == 0xFC {
        let mut pans = [0; 32];
        source.read(&mut pans);
        for (track, pan) in song.tracks.iter_mut().zip(pans).filter(|(_, pan)| pan & 0x20 != 0) {
            track.pan = i32::from(pan & 15) << 4;
        }
    }

    // Числу узоров в заголовке верить нельзя: берём те, что назвал порядок.
    let used = song.orders.iter().filter(|&&order| order < 0xFE).map(|&order| usize::from(order) + 1).max().unwrap_or(0).min(patterns);
    for &place in &places[instruments..instruments + used] {
        let pattern = if place == 0 { Pattern::silent(64)? } else { read_pattern(source, place, song.tracks.len())? };
        add(&mut song.patterns, pattern)?;
    }
    let (mut sounds, mut bodies) = (false, Vec::new());
    for (i, &place) in places[..instruments].iter().enumerate() {
        source.seek(place);
        let mut about = [0; 80];
        source.exact(&mut about)?;
        let mut one = Sample::default();
        let mut instrument = Instrument::default();
        // Единица — запись. Остальное — голоса микросхемы OPL (их сыграл бы другой модуль), они у нас молчат.
        if about[0] == 1 && &about[76..] == b"SCRS" {
            (one.length, one.looped, one.stereo) = (length(&about[16..])?, about[31] & 1 != 0, about[31] & 2 != 0);
            (one.start, one.end) = (little32(&about[20..]) as i32, little32(&about[24..]) as i32);
            let (shift, fine) = shift_of(little16(&about[32..]) as u32);
            if one.length > 0 {
                sounds = true;
                add(&mut instrument.voicings, Voicing { sample: i, volume: i32::from(about[28]), shift, fine, ..Voicing::default() })?;
            }
            let how = if about[30] == 4 {
                How::Four
            } else if kind == 1 {
                How::Signed
            } else {
                How::Unsigned
            };
            let place = (u64::from(about[13]) << 16 | little16(&about[14..]) as u64) * 16;
            add(&mut bodies, Body { sample: i, place, wide: about[31] & 4 != 0, how })?;
        }
        add(&mut song.samples, one)?;
        add(&mut song.instruments, instrument)?;
    }
    if !sounds {
        return Err(Error::NO_OPERATION);
    }
    load::samples(source, &mut song.samples, bodies, keep)?;
    Ok(song)
}
/// Узор: строка за строкой, только заполненные клетки. Первый байт говорит, какая дорожка и что написано; ноль — конец строки.
fn read_pattern(source: &mut Source, place: u64, tracks: usize) -> Result<Pattern> {
    source.seek(place + 2);
    let mut pattern = Pattern::new();
    let mut row = [Event::default(); 32];
    while pattern.rows() < 64 {
        let Some(what) = source.get() else { break };
        if what == 0 {
            pattern.push(&row[..tracks])?;
            row = Default::default();
            continue;
        }
        let event = &mut row[usize::from(what & 31)];
        let mut next = || source.get().unwrap_or(0);
        if what & 0x20 != 0 {
            event.note = match next() {
                255 => 0,
                254 => KEY_OFF,
                note => 13 + 12 * (note >> 4) + (note & 15),
            };
            event.instrument = next();
        }
        if what & 0x40 != 0 {
            event.volume = next().wrapping_add(1);
        }
        if what & 0x80 != 0 {
            let (letter, value) = (next(), next());
            (event.effect[0], event.value[0]) = effect(letter, value);
        }
    }
    while pattern.rows() < 64 {
        pattern.push(&[])?;
    }
    Ok(pattern)
}
