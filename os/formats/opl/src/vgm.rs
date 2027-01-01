//! VGM — запись музыки игр: что программа писала в микросхемы, с точностью до 1/44100 секунды. Микросхем формат знает десятки; здесь — только OPL.
use crate::{
    chips::{Kind, Part},
    score::{Format, Place, Score, Step, half, word},
};
use os::alloc::{string::String, vec::Vec};

const UNITS: u32 = 44100;

/// Номера микросхем песни по командам: у каждого рода их бывает две.
#[derive(Default)]
pub struct Chips {
    opll: [Option<u8>; 2],
    opl2: [Option<u8>; 2],
    opl: [Option<u8>; 2],
    msx: [Option<u8>; 2],
    opl3: [Option<u8>; 2],
    opl4: [Option<u8>; 2],
}
impl Chips {
    pub fn next(&self, rest: &[u8], place: &mut Place) -> Step {
        let Some(&code) = rest.first() else { return Step::End };
        let byte = |at: usize| rest.get(at).copied().unwrap_or(0);
        let write = |chip: Option<u8>, half: u8, at: usize| chip.map_or(Step::Wait(0), |chip| Step::Write(chip, half, byte(at), byte(at + 1)));
        // Команды второй микросхемы — те же, но на 0x50 дальше.
        let second = usize::from(code >= 0xA0);
        let (size, step) = match code {
            0x51 | 0xA1 => (3, write(self.opll[second], 0, 1)),
            0x5A | 0xAA => (3, write(self.opl2[second], 0, 1)),
            0x5B | 0xAB => (3, write(self.opl[second], 0, 1)),
            0x5C | 0xAC => (3, write(self.msx[second], 0, 1)),
            0x5E | 0x5F | 0xAE | 0xAF => (3, write(self.opl3[second], code & 1, 1)),
            0xD0 if byte(1) & 0x7F <= 2 => (4, write(self.opl4[usize::from(byte(1) >> 7)], byte(1) & 0x7F, 2)),
            0x61 => (3, Step::Wait(half(rest, 1) as u32)),
            0x62 => (1, Step::Wait(UNITS / 60)),
            0x63 => (1, Step::Wait(UNITS / 50)),
            0x66 => return Step::End,
            0x67 => {
                // Кусок данных: 0x66, род, размер. У звуков для микросхемы дальше — сколько у неё памяти и с какого места их положить.
                let size = word(rest, 3);
                let second = size >> 31;
                let size = size & 0x7FFF_FFFF;
                if byte(1) != 0x66 || size > rest.len().saturating_sub(7) {
                    return Step::End;
                }
                let (chip, rom) = match byte(2) {
                    0x84 => (self.opl4[second], true),
                    0x87 => (self.opl4[second], false),
                    0x88 => (self.msx[second], false),
                    _ => (None, false),
                };
                let data = place.at + 15..place.at + 7 + size;
                (7 + size, chip.filter(|_| size > 8).map_or(Step::Wait(0), |chip| Step::Load(chip, rom, word(rest, 11), data)))
            }
            0x68 => (12, Step::Wait(0)),
            0x70..=0x7F => (1, Step::Wait(u32::from(code & 15) + 1)),
            0x80..=0x8F => (1, Step::Wait(u32::from(code & 15))),
            // Остальное — для других микросхем: просто знаем, сколько в команде байтов.
            0x30..=0x3F | 0x4F | 0x50 | 0x94 => (2, Step::Wait(0)),
            0x40..=0x4E | 0x51..=0x5F | 0xA0..=0xBF => (3, Step::Wait(0)),
            0xC0..=0xDF => (4, Step::Wait(0)),
            0x90 | 0x91 | 0x95 | 0xE0..=0xFF => (5, Step::Wait(0)),
            0x92 => (6, Step::Wait(0)),
            0x93 => (11, Step::Wait(0)),
            _ => (1, Step::Wait(0)),
        };
        if size > rest.len() {
            return Step::End;
        }
        place.at += size;
        step
    }
}

pub fn read(data: Vec<u8>) -> Option<Score> {
    if !data.starts_with(b"Vgm ") || data.len() < 0x40 {
        return None;
    }
    let version = word(&data, 8);
    let start = 0x34 + if version >= 0x150 { word(&data, 0x34) } else { 0 };
    let start = if start == 0x34 { 0x40 } else { start };
    let end = Some(word(&data, 4).saturating_add(4)).filter(|end| (start..=data.len()).contains(end)).unwrap_or(data.len());
    if start >= end {
        return None;
    }
    let (mut parts, mut chips) = (Vec::new(), Chips::default());
    for (at, kind) in [(0x60, Kind::Opl4), (0x5C, Kind::Opl3), (0x58, Kind::MsxAudio), (0x50, Kind::Opl2), (0x54, Kind::Opl), (0x10, Kind::Opll)] {
        // Заголовок рос от версии к версии: поле есть, только если оно лежит до начала команд.
        if at >= 0x50 && (version < 0x151 || at + 4 > start) {
            continue;
        }
        let clock = word(&data, at);
        let (numbers, kind) = match kind {
            Kind::Opl4 => (&mut chips.opl4, kind),
            Kind::Opl3 => (&mut chips.opl3, kind),
            Kind::MsxAudio => (&mut chips.msx, kind),
            Kind::Opl2 => (&mut chips.opl2, kind),
            Kind::Opl => (&mut chips.opl, kind),
            _ => (&mut chips.opll, if clock >> 31 != 0 { Kind::Vrc7 } else { kind }),
        };
        let part = Part { kind, clock: clock as u32 & 0x3FFF_FFFF };
        for number in numbers.iter_mut().take(1 + (clock >> 30 & 1)) {
            // Микросхема с тактом в один герц — это испорченный файл.
            if (1000..200_000).contains(&part.rate()) && parts.len() < 4 {
                *number = Some(parts.len() as u8);
                parts.push(part);
            }
        }
    }
    if parts.is_empty() {
        return None;
    }
    let again = Some(0x1C + word(&data, 0x1C)).filter(|again| *again != 0x1C && (start..end).contains(again));
    let [title, album, artist, year] = names(&data, 0x14 + word(&data, 0x14)).unwrap_or_default();
    Some(Score { data, format: Format::Vgm(chips), commands: start..end, again, parts, units: UNITS, step: UNITS / 60, title, artist, album, year })
}

/// Подпись GD3: название, игра, автор и год. Строки в ней — UTF-16, и у первых четырёх есть пара — то же по-японски.
fn names(data: &[u8], at: usize) -> Option<[String; 4]> {
    let head = data.get(at..at + 12).filter(|head| head.starts_with(b"Gd3 "))?;
    let rest = &data[at + 12..];
    let text = &rest[..word(head, 8).min(rest.len())];
    let mut lines = text.chunks_exact(2).map(|two| u16::from_le_bytes([two[0], two[1]]));
    let mut line = || char::decode_utf16(lines.by_ref().take_while(|&sign| sign != 0)).map(|sign| sign.unwrap_or(' ')).collect::<String>();
    let mut both = || {
        let (ours, theirs) = (line(), line());
        if ours.trim().is_empty() { theirs } else { ours }
    };
    let (title, album, _machine, artist) = (both(), both(), both(), both());
    let date: Vec<char> = line().chars().collect();
    let year = date.windows(4).find(|four| four.iter().all(char::is_ascii_digit)).map(|four| four.iter().collect()).unwrap_or_default();
    Some([title, album, artist, year])
}
