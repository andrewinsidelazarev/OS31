//! XM — Fasttracker 2, DOS. Инструмент здесь — уже не одна запись, а до шестнадцати (на разные клавиши — разные) и огибающие громкости и
//! места. Отсчёты записаны разностями.
use crate::{
    effects,
    load::{How, Keep, length, little16, little32, sample, title},
    song::{Envelope, Event, Instrument, KEY_OFF, Module, Pattern, Pitch, Sample, Tracker, Voicing, quirk},
};
use os::{
    Error, Result,
    alloc::{vec, vec::Vec},
    codec::{Source, add},
};

/// Как записана запись: шестнадцать ли битов и чем.
type Form = (bool, How);

pub fn open(source: &mut Source, keep: Keep) -> Result<Module> {
    let mut head = [0; 80];
    source.exact(&mut head)?;
    let [version, size, restart, tracks, patterns, instruments, flags, speed, tempo] =
        [58, 64, 66, 68, 70, 72, 74, 76, 78].map(|at| little16(&head[at..]) as usize);
    let head_size = little32(&head[60..]) as usize;
    let good = size <= 256 && patterns <= 256 && instruments <= 255 && (1..=crate::song::TRACKS).contains(&tracks) && (20..=276).contains(&head_size);
    if !good || speed >= 32 || !(32..=1000).contains(&tempo) {
        return Err(Error::BAD_VALUE);
    }
    let mut orders = [0; 256];
    source.read(&mut orders[..head_size - 20]);
    let mut song = Module::new("XM", Tracker::FastTracker);
    song.title = title(&head[17..37]);
    song.orders = orders[..size].into();
    song.restart = if restart < size { restart } else { 0 };
    (song.speed, song.tempo) = (speed as i32, tempo as i32);
    song.pitch = if flags & 1 != 0 { Pitch::Even } else { Pitch::Amiga };
    // Ошибки Fasttracker 2 повторяем только для песен, написанных в нём самом или в его двойниках.
    if [&b"FastTracker v2.00"[..], b"Fasttracker II clone", b"OpenMPT "].iter().any(|name| head[38..58].starts_with(name)) {
        song.quirks = quirk::FAST_BUGS;
    }
    song.tracks.truncate(tracks);
    song.tracks.iter_mut().for_each(|track| track.pan = 0x80);
    source.seek(60 + head_size as u64);

    let mut forms = Vec::new();
    // До версии 1.04 инструменты шли раньше узоров, а все отсчёты — в самом конце.
    if version <= 0x0103 {
        read_instruments(source, &mut song, instruments, None, &mut forms)?;
        read_patterns(source, &mut song, patterns, version)?;
        for (one, &(wide, how)) in song.samples.iter_mut().zip(&forms) {
            sample(source, one, wide, how, keep)?;
        }
    } else {
        read_patterns(source, &mut song, patterns, version)?;
        read_instruments(source, &mut song, instruments, Some(keep), &mut forms)?;
    }
    Ok(song)
}

fn read_patterns(source: &mut Source, song: &mut Module, count: usize, version: usize) -> Result {
    for _ in 0..count {
        let begin = source.at();
        let mut head = [0; 9];
        source.exact(&mut head[..if version > 0x0102 { 9 } else { 8 }])?;
        let (rows, size) =
            if version > 0x0102 { (little16(&head[5..]) as usize, little16(&head[7..])) } else { (usize::from(head[5]) + 1, little16(&head[6..])) };
        if rows > 256 {
            return Err(Error::BAD_VALUE);
        }
        source.seek(begin + u64::from(little32(&head)));
        let rows = if rows == 0 { 256 } else { rows };
        let mut packed = vec![0; size as usize];
        source.read(&mut packed);
        add(&mut song.patterns, read_pattern(&packed, rows, song.tracks.len())?)?;
    }
    // Номер сразу за последним — пустой узор: так его понимает и Fasttracker.
    add(&mut song.patterns, Pattern::silent(64)?)
}
fn read_pattern(packed: &[u8], rows: usize, tracks: usize) -> Result<Pattern> {
    let mut pattern = Pattern::new();
    let mut bytes = packed.iter().copied();
    for _ in 0..rows {
        let mut row = [Event::default(); crate::song::TRACKS];
        for event in &mut row[..tracks] {
            // Клетка — пять чисел. Старший бит первого означает, что записаны только те, чьи биты стоят.
            let Some(first) = bytes.next() else { break }; // узор бывает и обрезан: дальше пусто
            let mut cell = [0; 5];
            if first & 0x80 == 0 {
                cell[0] = first;
            }
            for (i, to) in cell.iter_mut().enumerate() {
                if if first & 0x80 == 0 { i > 0 } else { first >> i & 1 != 0 } {
                    *to = bytes.next().ok_or(Error::BAD_VALUE)?;
                }
            }
            *event = translate(cell);
        }
        pattern.push(&row[..tracks])?;
    }
    Ok(pattern)
}
/// Числа клетки — в наши.
fn translate([note, instrument, column, effect, value]: [u8; 5]) -> Event {
    let note = match note {
        0 => 0,
        0x61 => KEY_OFF,
        note => note.wrapping_add(12),
    };
    let low = value & 15;
    let (effect, value) = match effect {
        18 | 19 | 22..=24 | 26 | 28 | 30..=32 | 35.. => (0, value),
        effects::EXTENDED if value >> 4 == effects::FINE_TUNE => (effect, effects::FINE_TUNE << 4 | low.wrapping_sub(8) & 15),
        effects::EXTENDED if matches!(value, 0x43 | 0x73) => (effect, value - 1),
        // Добавки ModPlug: «отовсюду» и «играть назад».
        effects::EXTRA_FINE if matches!(value, 0x90 | 0x91) => (effects::SURROUND, low),
        effects::EXTRA_FINE if matches!(value, 0x9E | 0x9F) => (effects::REVERSE, low - 14),
        _ => (effect, value),
    };
    // Столбец громкости: от 0x10 до 0x50 — сама громкость, выше — эффект.
    let low = column & 15;
    let (volume, second, second_value) = match column >> 4 {
        1..=4 => (column - 15, 0, 0),
        5 if column == 0x50 => (column - 15, 0, 0),
        6 => (0, effects::VOLUME_SLIDE_2, low),
        7 => (0, effects::VOLUME_SLIDE_2, low << 4),
        8 => (0, effects::EXTENDED, effects::QUIETER << 4 | low),
        9 => (0, effects::EXTENDED, effects::LOUDER << 4 | low),
        10 => (0, effects::VIBRATO, low << 4),
        11 => (0, effects::VIBRATO, low),
        12 => (0, effects::SET_PAN, low << 4),
        13 => (0, effects::PAN_SLIDE_ONCE, low << 4),
        14 => (0, effects::PAN_SLIDE_ONCE, low),
        15 => (0, effects::TONE_PORTA, low << 4),
        _ => (0, 0, 0),
    };
    Event { note, instrument, volume, effect: [effect, second], value: [value, second_value] }
}

/// `keep` есть — отсчёты идут сразу за каждым инструментом, и значит он то же, что у `load::sample`.
fn read_instruments(source: &mut Source, song: &mut Module, count: usize, keep: Option<Keep>, forms: &mut Vec<Form>) -> Result {
    for _ in 0..count {
        let begin = source.at();
        let mut head = [0; 33];
        if source.read(&mut head) < 29 {
            break; // инструментов обещано больше, чем записано
        }
        let (size, samples) = (little32(&head) as u64, little16(&head[27..]) as usize);
        if size < 29 || samples > 32 || samples > 0 && little32(&head[29..]) > 0x100 {
            return Err(Error::BAD_VALUE);
        }
        let mut instrument = Instrument::default();
        let mut own = [0; 4]; // дрожание: форма, как долго набирает силу, глубина, скорость
        if samples > 0 && size >= 241 {
            let mut about = [0; 208];
            source.exact(&mut about)?;
            for (key, &which) in instrument.keys[12..108].iter_mut().zip(&about[..96]) {
                *key = (if usize::from(which) < samples { which } else { 0xFF }, 0);
            }
            instrument.loudness = envelope(&about[96..144], about[192], [about[194], about[195], about[196]], about[200]);
            instrument.place = envelope(&about[144..192], about[193], [about[197], about[198], about[199]], about[201]);
            own.copy_from_slice(&about[202..206]);
            instrument.fade = little16(&about[206..]) * 2;
        }
        source.seek(begin + size);
        let first = song.samples.len();
        let mut sound = 0;
        for _ in 0..samples {
            let mut about = [0; 40];
            source.exact(&mut about)?;
            let (bytes, kind) = (length(&about)?, about[14]);
            sound += bytes as u64;
            let (wide, stereo) = (kind & 0x10 != 0, kind & 0x20 != 0);
            let shift = u32::from(wide) + u32::from(stereo);
            let (start, size) = (little32(&about[4..]) as i32, little32(&about[8..]) as i32);
            let voicing = Voicing {
                sample: song.samples.len(),
                volume: i32::from(about[12]),
                pan: Some(i32::from(about[15])),
                shift: i32::from(about[16] as i8),
                fine: i32::from(about[13] as i8),
                wave: i32::from(own[0]),
                sweep: i32::from(own[1]),
                depth: i32::from(own[2]) << 2,
                speed: i32::from(own[3]),
                ..Voicing::default()
            };
            add(&mut instrument.voicings, voicing)?;
            let end = start.wrapping_add(size) >> shift;
            add(
                &mut song.samples,
                Sample { length: bytes >> shift, start: start >> shift, end, looped: kind & 3 != 0, both: kind & 2 != 0, stereo, ..Sample::default() },
            )?;
            add(forms, (wide, if about[17] == 0xAD && !wide && !stereo { How::Four } else { How::Steps }))?;
        }
        if let Some(keep) = keep {
            let mut at = begin + size + 40 * samples as u64;
            for (one, &(wide, how)) in song.samples[first..].iter_mut().zip(&forms[first..]) {
                let bytes =
                    if how == How::Four { 16 + (one.length as u64).div_ceil(2) } else { (one.length as u64) << (u32::from(wide) + u32::from(one.stereo)) };
                source.seek(at);
                sample(source, one, wide, how, keep)?;
                at += bytes;
            }
            // Нечётная длина у шестнадцати битов бывает: верим длине из файла.
            source.seek(if forms[first..].iter().any(|(_, how)| *how == How::Four) { at } else { begin + size + 40 * samples as u64 + sound });
        }
        add(&mut song.instruments, instrument)?;
    }
    Ok(())
}
fn envelope(points: &[u8], count: u8, [hold, start, end]: [u8; 3], kind: u8) -> Envelope {
    let mut envelope = Envelope { count: count.into(), hold: hold.into(), start: start.into(), end: end.into(), ..Envelope::default() };
    (envelope.on, envelope.holds, envelope.looped) = (kind & 1 != 0 && (1..=12).contains(&count), kind & 2 != 0, kind & 4 != 0);
    for (to, bytes) in envelope.points.iter_mut().zip(points.chunks_exact(4)) {
        *to = (little16(bytes) as i16, little16(&bytes[2..]) as i16);
    }
    envelope
}
