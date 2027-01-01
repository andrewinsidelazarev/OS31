//! DRO — запись музыки из DOSBox: что игра писала в Sound Blaster. Время — в миллисекундах.
use crate::{
    chips::{Kind, Part},
    score::{Format, Place, Score, Step, half, text, word},
};
use os::alloc::{string::String, vec, vec::Vec};

/// Как читать команды.
pub struct Codes {
    /// Во второй версии регистры названы номерами в этой таблице; в старой её нет.
    table: Option<Vec<u8>>,
    short: u8,
    long: u8,
    /// Одна OPL3: половины — её, а не двух микросхем.
    one: bool,
}
impl Codes {
    pub fn next(&self, rest: &[u8], place: &mut Place, first: bool) -> Step {
        let &[code, value, ..] = rest else { return Step::End };
        let write = |half: u8, register: u8, value: u8| if self.one { Step::Write(0, half, register, value) } else { Step::Write(half, 0, register, value) };
        if let Some(table) = &self.table {
            place.at += 2;
            return match code {
                _ if code == self.short => Step::Wait(u32::from(value) + 1),
                _ if code == self.long => Step::Wait((u32::from(value) + 1) << 8),
                _ => table.get(usize::from(code & 0x7F)).map_or(Step::Wait(0), |&register| write(code >> 7, register, value)),
            };
        }
        // Старые версии: 0 и 1 — подождать, 2 и 3 — выбрать половину, 4 — следующий байт — регистр, хоть он и похож на команду. Но начальные
        // регистры DOSBox писал и без четвёрки: пара 01 20 в самом начале — это регистр 1.
        let (size, step) = match code {
            0 => (2, Step::Wait(u32::from(value) + 1)),
            1 if !first => (3, Step::Wait(half(rest, 1) as u32 + 1)),
            2 | 3 => {
                place.half = code - 2;
                (1, Step::Wait(0))
            }
            4 if value < 5 => (3, write(place.half, value, rest.get(2).copied().unwrap_or(0))),
            _ => (2, write(place.half, code, value)),
        };
        if size > rest.len() {
            return Step::End;
        }
        place.at += size;
        step
    }
}

pub fn read(data: Vec<u8>) -> Option<Score> {
    if !data.starts_with(b"DBRAWOPL") || data.len() < 0x1A {
        return None;
    }
    let version = word(&data, 8);
    let [mut title, mut artist] = [String::new(), String::new()];
    // За командами бывает подпись: FF FF 1A, название, 1B, автор.
    let mut names = |at: usize| {
        let Some(tail) = data.get(at..).and_then(|tail| tail.strip_prefix(b"\xFF\xFF\x1A")) else { return false };
        let (name, more) = text(tail);
        title = name;
        if let Some(more) = more.strip_prefix(b"\x1B") {
            artist = text(more).0;
        }
        true
    };
    let (codes, commands, chip);
    if version == 2 {
        let (count, pairs) = (usize::from(data[0x19]), word(&data, 0x0C));
        let start = 0x1A + count;
        let end = pairs.checked_mul(2).and_then(|size| size.checked_add(start)).filter(|&end| end <= data.len()).unwrap_or(data.len());
        if data[0x15] != 0 || data[0x16] != 0 || start > end {
            return None; // другой порядок байтов и сжатие описаны, но их никто не писал
        }
        names(end);
        codes = Codes { table: Some(data[0x1A..start].to_vec()), short: data[0x17], long: data[0x18], one: data[0x14] == 2 };
        (commands, chip) = (start..end, [0, 2, 1][usize::from(data[0x14].min(2))]);
    } else {
        // У первой версии поле «какая микросхема» — то байт, то четыре, а у самой старой ещё и номера версии нет. Верный заголовок — тот, при
        // котором размер команд сходится с размером файла.
        let whole = |head: usize, place: usize| head.checked_add(word(&data, place)).filter(|end| *end == data.len());
        let found = [(0x18, 0x10), (0x15, 0x10), (0x11, 0x0C)].into_iter().filter(|&(_, place)| (place == 0x10) == (version == 0x10000));
        let sure = found.clone().find(|&(head, place)| whole(head, place).is_some());
        let (start, place) = sure.or_else(|| found.clone().find(|&(head, place)| head.checked_add(word(&data, place)).is_some_and(&mut names)))?;
        codes = Codes { table: None, short: 0, long: 0, one: data[place + 4] == 1 };
        (commands, chip) = (start..start + word(&data, place), usize::from(data[place + 4].min(2)));
    }
    let two = Part { kind: Kind::Opl2, clock: 3_579_545 };
    let parts = [vec![two], vec![Part { kind: Kind::Opl3, clock: 14_318_180 }], vec![two; 2]][chip].clone();
    let year = String::new();
    Some(Score { data, format: Format::Dro(codes), commands, again: None, parts, units: 1000, step: 1, title, artist, album: String::new(), year })
}
