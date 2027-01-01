//! MOD — с него всё началось: Amiga, четыре дорожки, 31 запись по восемь битов. Всё записано строго по местам: название, записи, порядок,
//! метка из четырёх букв, узоры, отсчёты.
//!
//! Метка говорит, сколько дорожек. Самые старые файлы её не имеют (и записей в них 15), а у некоторых она испорчена или сдвинута на
//! байт-другой. Такие узнаём по тому, что остальное похоже на MOD.
use crate::{
    effects,
    load::{How, Keep, big16, sample, title},
    song::{C4_PAL, Event, Instrument, Module, Pattern, Pitch, Sample, Tracker, Voicing, quirk},
};
use os::{
    Error, Result,
    alloc::vec,
    codec::{Source, add},
};

const HEAD: usize = 1084;

/// Сколько дорожек обещает метка.
fn tracks(tag: &[u8]) -> Option<usize> {
    let digit = |byte: u8| byte.is_ascii_digit().then(|| usize::from(byte - b'0'));
    let count = match tag {
        b"M.K." | b"M!K!" | b"M&K!" | b"N.T." | b"FLT4" | b"NSMS" | b"LARD" | b"PATT" => 4,
        b"CD61" => 6,
        b"CD81" | b"OKTA" | b"OCTA" => 8,
        [b'T', b'D', b'Z', count] => digit(*count)?,
        [count, b'C', b'H', b'N'] => digit(*count)?,
        [tens, ones, b'C', b'H' | b'N'] => digit(*tens)? * 10 + digit(*ones)?,
        _ => return None,
    };
    (1..=32).contains(&count).then_some(count)
}
/// Похоже ли это на описание записи: название из букв, громкость не больше 64.
fn plausible(sample: &[u8]) -> bool {
    let strange = sample[..22].iter().filter(|&&byte| byte != 0 && !(32..127).contains(&byte)).count();
    strange <= 2 && sample[24] <= 15 && sample[25] <= 64
}
/// Похоже ли это на MOD с таким числом записей.
fn looks_right(head: &[u8], samples: usize) -> bool {
    let after = 20 + samples * 30;
    (0..samples).all(|i| plausible(&head[20 + i * 30..])) && (1..=128).contains(&head[after]) && head[after + 2..after + 130].iter().all(|&order| order < 128)
}
/// Узоров столько, сколько назвал порядок. Дальше последнего настоящего в нём бывает мусор.
fn patterns(orders: &[u8]) -> usize {
    orders.iter().take_while(|&&order| order < 128).map(|&order| usize::from(order) + 1).max().unwrap_or(1)
}
/// Каким длинным должен быть файл.
fn whole(head: &[u8], tracks: usize) -> u64 {
    let sound: u64 = (0..31).map(|i| big16(&head[42 + i * 30..]) as u64 * 2).sum();
    (HEAD + patterns(&head[952..1080]) * 256 * tracks) as u64 + sound
}
/// Нота по периоду Amiga; у пустого скольжения параметра нет — оно и не скользит.
fn event(bytes: &[u8]) -> Event {
    let (mut effect, mut value) = (bytes[2] & 15, bytes[3]);
    if effect == effects::SET_PAN {
        (effect, value) = (0, 0); // на Amiga такого эффекта не было, а у тех, кто его писал, он значил разное
    }
    match (effect, value) {
        (effects::TONE_AND_VOLUME, 0) => effect = effects::TONE_PORTA,
        (effects::VIBRATO_AND_VOLUME, 0) => effect = effects::VIBRATO,
        (effects::PORTA_UP | effects::PORTA_DOWN | effects::VOLUME_SLIDE, 0) => effect = 0,
        (effects::EXTENDED, 0xA0 | 0xB0) => (effect, value) = (0, 0),
        _ => {}
    }
    let period = i32::from(bytes[0] & 15) << 8 | i32::from(bytes[1]);
    Event { note: crate::height::note_of(period) as u8, instrument: bytes[0] & 0xF0 | bytes[2] >> 4, volume: 0, effect: [effect, 0], value: [value, 0] }
}

pub fn open(source: &mut Source, keep: Keep) -> Result<Module> {
    let mut head = [0; HEAD + 3];
    let got = source.read(&mut head);
    if got < 600 {
        return Err(Error::BAD_VALUE);
    }
    let mut after = HEAD;
    let mut count = tracks(&head[1080..1084]);
    if count.is_none() && got == head.len() {
        // Метка сдвинута: файл когда-то испортили, вставив перед ней байт-другой.
        if let Some(shift) = (1..=3).find(|&shift| tracks(&head[1080 + shift..1084 + shift]).is_some()) {
            count = tracks(&head[1080 + shift..1084 + shift]);
            after += shift;
        } else if looks_right(&head, 31) && whole(&head, 4) == source.size() {
            count = Some(4);
        }
    }
    if count.is_none() {
        // Пятнадцать записей вместо тридцати одной и никакой метки.
        if !looks_right(&head, 15) {
            return Err(Error::BAD_VALUE);
        }
        head.copy_within(470..600, 950);
        head[470..950].fill(0);
        (count, after) = (Some(4), 600);
    }
    let mut count = count.unwrap_or(4);
    let samples = if after == 600 { 15 } else { 31 };
    if count == 4 && whole(&head, 4) != source.size() && whole(&head, 8) == source.size() {
        count = 8; // Mod's Grave пишет восемь дорожек, а метку ставит как у четырёх
    }

    let old = count == 4;
    let mut song = Module::new("MOD", if old { Tracker::ProTracker } else { Tracker::FastTracker });
    if old {
        (song.quirks, song.pitch) = (quirk::PROTRACKER, Pitch::AmigaThreeOctaves);
    }
    song.c4 = C4_PAL;
    song.title = title(&head[..20]);
    song.tracks.truncate(count);
    let (size, restart) = (usize::from(head[950]), usize::from(head[951]));
    song.orders = head[952..952 + size.min(128)].into();
    if restart < 0x7F && restart != 0x78 && restart < size {
        song.restart = restart;
    }
    for (i, about) in head[20..].chunks_exact(30).enumerate().take(samples) {
        let (length, start, size) = (big16(&about[22..]) * 2, big16(&about[26..]) * 2, big16(&about[28..]) * 2);
        let end = (start + size).min(length);
        add(&mut song.samples, Sample { length, start, end, looped: size > 2 && end >= 4, ..Sample::default() })?;
        let voicing = Voicing { sample: i, volume: i32::from(about[25]), fine: i32::from((about[24] << 4) as i8), ..Voicing::default() };
        let voicings = if length > 0 { vec![voicing] } else { vec![] };
        add(&mut song.instruments, Instrument { voicings, ..Instrument::default() })?;
    }
    source.seek(after as u64);
    let mut row = vec![0; count * 4];
    let mut events = vec![Event::default(); count];
    for _ in 0..patterns(&head[952..1080]) {
        let mut pattern = Pattern::new();
        for _ in 0..64 {
            let got = source.read(&mut row);
            row[got..].fill(0);
            events.iter_mut().zip(row.chunks_exact(4)).for_each(|(to, bytes)| *to = event(bytes));
            pattern.push(&events)?;
        }
        add(&mut song.patterns, pattern)?;
    }
    for one in &mut song.samples {
        sample(source, one, false, How::Signed, keep)?;
    }
    Ok(song)
}
