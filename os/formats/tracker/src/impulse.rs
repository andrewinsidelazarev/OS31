//! IT — Impulse Tracker, DOS: самый богатый из четырёх. 64 дорожки, прежние ноты дорожки доигрывают рядом с новой, у инструмента —
//! огибающие, фильтр и случайность, отсчёты бывают сжаты.
use crate::{
    effects,
    height::shift_of,
    load::{self, Body, How, Keep, length, little16, little32, title_with_gaps},
    song::{
        Envelope, Event, Instrument, KEY_CUT, KEY_FADE, KEY_OFF, Macros, Module, NEW_NOTE_CUT, NEW_NOTE_FADE, NEW_NOTE_OFF, Pattern, Pitch, SAME_NOTE, Sample,
        TRACKS, Tracker, Voicing, flow, quirk,
    },
};
use os::{
    Error, Result,
    alloc::{vec, vec::Vec},
    codec::{Source, add, room},
};

const NO: u8 = 0xFF;
/// Эффекты IT — буквы от A до Z и ещё один.
const EFFECTS: [u8; 31] = [
    NO,
    effects::SCREAM_SPEED,
    effects::JUMP,
    effects::BREAK_HEX,
    effects::VOLUME_SLIDE,
    effects::PORTA_DOWN,
    effects::PORTA_UP,
    effects::TONE_PORTA,
    effects::VIBRATO,
    effects::TREMOR,
    effects::SCREAM_ARPEGGIO,
    effects::VIBRATO_AND_VOLUME,
    effects::TONE_AND_VOLUME,
    effects::TRACK_VOLUME,
    effects::TRACK_SLIDE,
    effects::OFFSET,
    effects::PAN_SLIDE_IT,
    effects::MULTI_RETRIG,
    effects::TREMOLO,
    effects::EXTENDED,
    effects::TEMPO_IT,
    effects::FINE_VIBRATO,
    effects::SONG_VOLUME,
    effects::SONG_SLIDE,
    effects::SET_PAN,
    effects::PANBRELLO,
    effects::MACRO,
    NO,
    effects::MACRO_SMOOTH,
    NO,
    NO,
];
/// `last` — прежний параметр эффекта S этой дорожки: ноль значит «как прежде».
fn effect(letter: u8, value: u8, last: &mut u8) -> (u8, u8) {
    let special = |kind: u8, value: u8| (effects::EXTENDED, kind << 4 | value & 15);
    match EFFECTS[usize::from(letter)] {
        NO => (0, 0),
        effects::EXTENDED => {
            if value != 0 {
                *last = value;
            }
            let (value, low) = (*last, *last & 15);
            match value >> 4 {
                1 => special(effects::STEPS, low),
                3 => special(effects::VIBRATO_WAVE, low),
                4 => special(effects::TREMOLO_WAVE, low),
                5 if low <= 3 => (effects::PANBRELLO_WAVE, low),
                6 => special(effects::PATTERN_DELAY, low),
                7 => (effects::OLD_NOTES, low),
                8 => (effects::SET_PAN, low << 4),
                9 if low <= 1 => (effects::SURROUND, low),
                9 if low >= 14 => (effects::REVERSE, low - 14),
                9 => (effects::EXTENDED, value),
                10 => (effects::HIGH_OFFSET, low),
                11 => special(effects::LOOP, low),
                12 => special(effects::CUT, low.max(1)),
                13 => special(effects::DELAY, low.max(1)),
                14 => (effects::ROW_DELAY, low),
                15 => (effects::MACRO_SET, low),
                _ => (0, 0),
            }
        }
        effects::SONG_VOLUME if value > 0x80 => (0, 0),
        kind => (kind, value),
    }
}
/// Столбец громкости: громкость или эффект.
fn column(event: &mut Event, value: u8) {
    const PORTA: [u8; 10] = [0, 1, 4, 8, 0x10, 0x20, 0x40, 0x60, 0x80, 0xFF];
    event.volume = 0;
    (event.effect[1], event.value[1]) = match value {
        0..=64 => {
            event.volume = value + 1;
            return;
        }
        65..=74 => (effects::FINE_VOLUME_UP, value - 65),
        75..=84 => (effects::FINE_VOLUME_DOWN, value - 75),
        85..=94 => (effects::VOLUME_UP, value - 85),
        95..=104 => (effects::VOLUME_DOWN, value - 95),
        105..=114 => (effects::PORTA_DOWN, value - 105 << 2),
        115..=124 => (effects::PORTA_UP, value - 115 << 2),
        128..=192 => (effects::SET_PAN, (value - 128).saturating_mul(4)),
        193..=202 => (effects::TONE_PORTA, PORTA[usize::from(value - 193)]),
        203..=212 => (effects::VIBRATO, value - 203),
        _ => return,
    };
}

pub fn open(source: &mut Source, keep: Keep) -> Result<Module> {
    let mut head = [0; 192];
    source.exact(&mut head)?;
    let [size, instruments, samples, patterns, compatible, flags, special] = [32, 34, 36, 38, 42, 44, 46].map(|at| little16(&head[at..]) as usize);
    if head[48] > 0x80 || instruments > 255 || samples > 255 || patterns > 255 {
        return Err(Error::BAD_VALUE);
    }
    let (old_effects, samples_only) = (flags & 0x10 != 0, flags & 4 == 0);
    let mut song = Module::new("IT", Tracker::ImpulseTracker);
    song.title = title_with_gaps(&head[4..30]);
    song.quirks =
        quirk::IMPULSE | quirk::ARPEGGIO_MEMORY | quirk::INSTRUMENT_VOLUME | if flags & 0x20 != 0 { quirk::PORTA_RESETS } else { quirk::ONE_SLIDE_MEMORY };
    if old_effects {
        song.quirks = song.quirks & !quirk::VIBRATO_ALWAYS | quirk::OLD_EFFECTS;
    } else {
        song.quirks |= quirk::VIBRATO_HALF | quirk::VIBRATO_UPSIDE;
    }
    if samples_only {
        song.quirks &= !(quirk::MANY_VOICES | quirk::END_FREES);
    }
    song.flow = flow::IMPULSE;
    if flags & 8 != 0 {
        song.pitch = Pitch::Even;
    }
    (song.volume, song.volume_top) = (i32::from(head[48]), 128);
    (song.mix, song.mix_usual) = (i32::from(head[49]), 48);
    (song.speed, song.tempo) = (i32::from(head[50]), i32::from(head[51]));
    for (i, track) in song.tracks.iter_mut().enumerate() {
        let pan = i32::from(head[64 + i] & 0x7F);
        (track.surround, track.mute, track.volume) = (pan == 100, head[64 + i] & 0x80 != 0, i32::from(head[128 + i]));
        track.pan = if flags & 1 != 0 { (pan * 4).min(255) } else { 128 };
    }
    song.orders = vec![0; size];
    source.read(&mut song.orders);
    let mut places = vec![0; (instruments + samples + patterns) * 4];
    source.exact(&mut places)?;
    let places: Vec<u64> = places.chunks_exact(4).map(|bytes| u64::from(little32(bytes))).collect();
    if special & 2 != 0 {
        let mut edits = [0; 2];
        source.read(&mut edits);
        source.skip(little16(&edits) as u64 * 8);
    }
    if flags & 0x80 != 0 || special & 8 != 0 {
        source.skip(9 * 32);
        let mut macros = Macros { active: room(16)?, fixed: room(128)? };
        for text in macros.active.iter_mut().chain(&mut macros.fixed) {
            source.read(text);
            text[31] = 0;
        }
        song.macros = Some(macros);
    }

    if !samples_only {
        for &place in &places[..instruments] {
            source.seek(place);
            let instrument = if compatible >= 0x200 { read_instrument(source)? } else { read_old_instrument(source)? };
            add(&mut song.instruments, instrument)?;
        }
    }
    // Сначала все заголовки записей, потом узоры, а сам звук — последним: так он и лежит в файле.
    let mut bodies = Vec::new();
    for (i, &place) in places[instruments..instruments + samples].iter().enumerate() {
        source.seek(place);
        let one = read_sample(source, i, samples_only, &mut song.instruments, &mut bodies)?;
        add(&mut song.samples, one)?;
    }
    let mut last = 0;
    for &place in &places[instruments + samples..] {
        let pattern = if place == 0 { Pattern::silent(64)? } else { read_pattern(source, place, &mut last)? };
        add(&mut song.patterns, pattern)?;
    }
    song.tracks.truncate(last + 1);
    load::samples(source, &mut song.samples, bodies, keep)?;
    Ok(song)
}

/// Заголовок записи. Где лежит её звук — в `bodies`.
fn read_sample(source: &mut Source, number: usize, samples_only: bool, instruments: &mut Vec<Instrument>, bodies: &mut Vec<Body>) -> Result<Sample> {
    let mut about = [0; 80];
    source.exact(&mut about)?;
    let mut one = Sample::default();
    if samples_only {
        add(instruments, Instrument::default())?;
    }
    if &about[..4] != b"IMPS" {
        return Ok(one);
    }
    let flags = about[18];
    let [start, end, rate, held_start, held_end, place] = [52, 56, 60, 64, 68, 72].map(|at| little32(&about[at..]));
    one.length = little32(&about[48..]).min(i32::MAX as u32) as i32;
    one.stereo = flags & 4 != 0;
    (one.start, one.end, one.looped, one.both) = (start as i32, end as i32, flags & 0x10 != 0, flags & 0x40 != 0);
    if flags & 0x20 != 0 {
        (one.held_start, one.held_end, one.held, one.held_both) = (held_start as i32, held_end as i32, true, flags & 0x80 != 0);
    }
    if samples_only && one.length > 0 {
        add(&mut instruments[number].voicings, Voicing { sample: number, ..Voicing::default() })?;
    }
    // Частота, громкость и дрожание записаны при записи, а нужны инструментам: одна запись бывает в нескольких.
    let (shift, fine) = shift_of(rate);
    for voicing in instruments.iter_mut().flat_map(|instrument| &mut instrument.voicings).filter(|voicing| voicing.sample == number) {
        (voicing.volume, voicing.global) = (i32::from(about[19]), i32::from(about[17]).min(64));
        (voicing.speed, voicing.depth, voicing.wave) = (i32::from(about[76]), i32::from(about[77]) << 1, i32::from(about[79]));
        voicing.sweep = i32::from(0xFF - about[78]) >> 1;
        (voicing.shift, voicing.fine) = (shift, fine);
        if about[47] & 0x80 != 0 {
            voicing.pan = Some(i32::from(about[47] & 0x7F) * 4);
        }
    }
    if flags & 1 != 0 && one.length > 1 {
        length(&about[48..])?;
        one.looped &= one.end <= one.length && one.start < one.end;
        let (convert, unsigned) = (about[46], about[46] & 1 == 0);
        let how = match (flags & 8 != 0, convert) {
            (true, _) => How::Packed { twice: convert & 4 != 0, unsigned },
            (_, 0xFF) => How::Four,
            _ => {
                if unsigned {
                    How::Unsigned
                } else {
                    How::Signed
                }
            }
        };
        add(bodies, Body { sample: number, place: u64::from(place), wide: flags & 2 != 0, how })?;
    }
    Ok(one)
}

/// Клавиши: какую запись играет каждая и какой нотой. Одинаковые записи сводим в один звук. `empty` — номер для клавиши без записи.
fn keys(instrument: &mut Instrument, table: &[u8], like: &Voicing, empty: u8) -> Result {
    let mut known = [0xFF; 256];
    for (key, pair) in table.chunks_exact(2).enumerate().take(120) {
        let which = usize::from(pair[1]);
        if which == 0 {
            instrument.keys[key] = (empty, 0);
            continue;
        }
        if known[which] == 0xFF {
            known[which] = instrument.voicings.len() as u8;
            add(&mut instrument.voicings, Voicing { sample: which - 1, ..*like })?;
        }
        instrument.keys[key] = (known[which], pair[0].wrapping_sub(key as u8) as i8);
    }
    Ok(())
}
fn read_instrument(source: &mut Source) -> Result<Instrument> {
    let mut about = [0; 304];
    source.exact(&mut about)?;
    if &about[..4] != b"IMPI" {
        return Err(Error::BAD_VALUE);
    }
    let mut instrument = Instrument { volume: i32::from(about[24].min(128)) >> 1, fade: little16(&about[20..]) << 6, ..Instrument::default() };
    let pan = i32::from(about[25]);
    let like = Voicing {
        pan: (pan & 0x80 == 0).then_some(pan * 4),
        new_note: i32::from(about[17]),
        same: i32::from(about[18]),
        same_does: [NEW_NOTE_CUT, NEW_NOTE_OFF, NEW_NOTE_FADE, NEW_NOTE_FADE].get(usize::from(about[19])).copied().unwrap_or(NEW_NOTE_CUT),
        cutoff: i32::from(about[58]),
        resonance: i32::from(about[59]),
        swing_volume: i32::from(about[26]),
        swing_pan: i32::from(about[27]),
        ..Voicing::default()
    };
    keys(&mut instrument, &about[64..], &like, 0xFF)?;
    for which in 0..3 {
        let mut text = [0; 82];
        source.exact(&mut text)?;
        let mut envelope = Envelope {
            on: text[0] & 1 != 0,
            looped: text[0] & 2 != 0,
            holds: text[0] & 4 != 0,
            carry: text[0] & 8 != 0,
            filter: which == 2 && text[0] & 0x80 != 0,
            count: usize::from(text[1]).min(25),
            start: text[2].into(),
            end: text[3].into(),
            hold: text[4].into(),
            hold_end: text[5].into(),
            ..Envelope::default()
        };
        envelope.on &= envelope.count > 0;
        if envelope.on {
            for (to, bytes) in envelope.points.iter_mut().zip(text[6..81].chunks_exact(3)).take(envelope.count) {
                // Громкость — от 0 до 64, остальное — от −32 до 32.
                let value = match which {
                    0 => i16::from(bytes[0]),
                    1 => i16::from(bytes[0] as i8) + 32,
                    _ if envelope.filter => (i16::from(bytes[0] as i8) + 32) * 4,
                    _ => i16::from(bytes[0] as i8) * 50,
                };
                *to = (little16(&bytes[1..]) as i16, value);
            }
        }
        *[&mut instrument.loudness, &mut instrument.place, &mut instrument.pitch][which] = envelope;
    }
    Ok(instrument)
}
/// Инструмент до версии 2.00: одна огибающая — громкости, точки — парами байтов.
fn read_old_instrument(source: &mut Source) -> Result<Instrument> {
    let mut about = [0; 554];
    source.exact(&mut about)?;
    if &about[..4] != b"IMPI" {
        return Err(Error::BAD_VALUE);
    }
    let mut instrument = Instrument { fade: little16(&about[24..]) << 7, ..Instrument::default() };
    let same = if about[27] != 0 { SAME_NOTE } else { 0 };
    keys(&mut instrument, &about[64..], &Voicing { new_note: i32::from(about[26]), same, ..Voicing::default() }, 0)?;
    let flags = about[17];
    let points = about[504..554].chunks_exact(2);
    let mut envelope = Envelope {
        on: flags & 1 != 0,
        looped: flags & 2 != 0,
        holds: flags & 0xC != 0,
        carry: flags & 8 != 0,
        count: points.clone().position(|point| point[0] == 0xFF).ok_or(Error::BAD_VALUE)?,
        start: about[18].into(),
        end: about[19].into(),
        hold: about[20].into(),
        hold_end: about[21].into(),
        ..Envelope::default()
    };
    envelope.points.iter_mut().zip(points).take(envelope.count).for_each(|(to, point)| *to = (point[0].into(), point[1].into()));
    instrument.loudness = envelope;
    Ok(instrument)
}

/// Узор: первый байт — дорожка, старший бит — за ним идёт «что записано». Записано может быть и «то же, что в прошлый раз». Ноль —
/// конец строки. `last` — самая правая дорожка песни.
fn read_pattern(source: &mut Source, place: u64, last: &mut usize) -> Result<Pattern> {
    source.seek(place);
    let mut head = [0; 8];
    source.exact(&mut head)?;
    let rows = little16(&head[2..]) as usize;
    if rows > 1024 {
        return Pattern::silent(64);
    }
    let mut packed = vec![0; little16(&head) as usize];
    source.exact(&mut packed)?;
    let mut bytes = packed.into_iter();
    let mut pattern = Pattern::new();
    let (mut masks, mut values, mut before) = ([0; TRACKS], [0; TRACKS], [Event::default(); TRACKS]);
    let mut columns = [0; TRACKS];
    let mut row = [Event::default(); TRACKS];
    let mut read = || -> Option<()> {
        while pattern.rows() < rows {
            let first = bytes.next()?;
            if first == 0 {
                pattern.push(&row).ok()?;
                row = [Event::default(); TRACKS];
                continue;
            }
            let track = usize::from(first - 1 & 63);
            *last = (*last).max(track);
            if first & 0x80 != 0 {
                masks[track] = bytes.next()?;
            }
            let (mask, event, before) = (masks[track], &mut row[track], &mut before[track]);
            if mask & 1 != 0 {
                before.note = match bytes.next()? {
                    0xFF => KEY_OFF,
                    0xFE => KEY_CUT,
                    note @ 120.. => {
                        let _ = note;
                        KEY_FADE
                    }
                    note => note + 1,
                };
            }
            if mask & 2 != 0 {
                before.instrument = bytes.next()?;
            }
            if mask & 4 != 0 {
                columns[track] = bytes.next()?;
            }
            if mask & 8 != 0 {
                let (letter, value) = (bytes.next()?, bytes.next()?);
                if usize::from(letter) < EFFECTS.len() {
                    (before.effect[0], before.value[0]) = effect(letter, value, &mut values[track]);
                }
            }
            if mask & 0x11 != 0 {
                event.note = before.note;
            }
            if mask & 0x22 != 0 {
                event.instrument = before.instrument;
            }
            if mask & 0x44 != 0 {
                column(event, columns[track]);
            }
            if mask & 0x88 != 0 {
                (event.effect[0], event.value[0]) = (before.effect[0], before.value[0]);
            }
        }
        Some(())
    };
    let _ = read(); // узор бывает и обрезан: что успели прочесть, то и есть
    while pattern.rows() < rows.max(1) {
        pattern.push(&row)?;
        row = [Event::default(); TRACKS];
    }
    Ok(pattern)
}
