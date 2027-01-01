//! Файл S98: заголовок, список микросхем, команды и подписи.
//!
//! Команда — либо запись в регистр (микросхема, номер регистра, число), либо «подожди». Длина одного шага ожидания стоит в заголовке: у
//! одних файлов это сотая доля секунды, у других — 1/44100.
use crate::chips::{Kind, Part};
use os::alloc::{string::String, vec::Vec};

/// Шаг ожидания, если о нём не сказано: десять тысячных секунды.
const STEP: (u32, u32) = (10, 1000);
/// Какая микросхема стояла в PC-98, если файл о ней молчит.
const USUAL: Part = Part { kind: Kind::Opna, clock: 7_987_200 };

/// Что в песне дальше.
pub enum Step {
    /// Микросхема, вторая ли половина её регистров, регистр и число.
    Write(usize, bool, u8, u8),
    /// Подождать столько единиц времени.
    Wait(u64),
    /// Запись для микросхемы, которой у нас нет.
    Nothing,
    End,
}
pub struct Score {
    data: Vec<u8>,
    pub start: usize,
    /// С какого места песня повторяется.
    pub again: Option<usize>,
    pub parts: Vec<Part>,
    /// Номер микросхемы в файле → её место в `parts`.
    places: Vec<Option<usize>>,
    /// Единиц времени в секунде и в шаге ожидания.
    pub units: u64,
    step: u64,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub year: String,
}
fn word(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(*data.get(at..)?.first_chunk()?))
}
/// Подпись. Старые японские файлы подписаны в кодировке Shift-JIS, которой ОС не знает: такую подпись пропускаем, и песня останется под именем
/// файла. Это лучше, чем строка чужих букв.
fn text(bytes: &[u8]) -> String {
    let text = core::str::from_utf8(bytes).unwrap_or("").trim();
    if text.chars().any(char::is_control) { String::new() } else { text.into() }
}
pub fn read(data: Vec<u8>) -> Option<Score> {
    let head = |number: usize| word(&data, 4 * number);
    let version = data.get(3)? - b'0';
    // В самых старых файлах шаг всегда один и тот же, в первой версии меняется только первое число.
    let or = |value: u32, usual: u32| if value == 0 { usual } else { value };
    let many = or(if version == 0 { 0 } else { head(1)? }, STEP.0);
    let of = or(if version < 2 { 0 } else { head(2)? }, STEP.1);
    let same = (1..=many.min(of)).rev().find(|by| many.is_multiple_of(*by) && of.is_multiple_of(*by))?;
    let (step, units) = (u64::from(many / same), u64::from(of / same));
    if units > 1_000_000 || step > units * 3600 {
        return None;
    }
    let (start, again) = (head(5)? as usize, head(6)? as usize);
    if start < 0x1C || start >= data.len() {
        return None;
    }

    // Список микросхем: во второй версии он кончается нулём, в третьей их число стоит в заголовке.
    let count = match version {
        2 => 64,
        3 => head(7)?.min(64) as usize,
        _ => 0,
    };
    let (mut parts, mut places) = (Vec::new(), Vec::new());
    for number in 0..count {
        let at = 0x20 + 16 * number;
        let (kind, clock) = (word(&data, at)?, word(&data, at + 4)?);
        if kind == 0 && version == 2 || at >= start {
            break;
        }
        let part = match kind {
            1 => Some(Part { kind: Kind::Ym2149, clock }),
            2 => Some(Part { kind: Kind::Opn, clock }),
            4 => Some(Part { kind: Kind::Opna, clock }),
            15 => Some(Part { kind: Kind::Ay, clock: clock / 2 }),
            _ => None,
        };
        places.push(part.filter(|part| (100_000..=20_000_000).contains(&part.clock)).map(|part| {
            parts.push(part);
            parts.len() - 1
        }));
    }
    if places.is_empty() {
        (parts, places) = (Vec::from([USUAL]), Vec::from([Some(0)]));
    }
    let mut score = Score {
        start,
        again: (again >= start && again < data.len()).then_some(again),
        parts,
        places,
        units,
        step,
        title: String::new(),
        artist: String::new(),
        album: String::new(),
        year: String::new(),
        data,
    };
    score.names(version);
    Some(score)
}
impl Score {
    /// Подписи. В старых файлах это одна строка — название; в третьей версии — строки «имя=значение».
    fn names(&mut self, version: u8) {
        let at = word(&self.data, 0x10).unwrap_or(0) as usize;
        // Бывает, что вместо подписей место указывает на сами команды: тогда подписей нет.
        if at < 0x1C || at >= self.data.len() || at == self.start {
            return;
        }
        let end = if at < self.start { self.start } else { self.data.len() };
        let words = self.data[at..end].split(|&byte| byte == 0).next().unwrap_or(&[]);
        if version < 3 {
            self.title = text(words);
            return;
        }
        let Some(words) = words.strip_prefix(b"[S98]") else { return };
        let mut found: [String; 4] = Default::default();
        for line in words.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(words).split(|&byte| byte == b'\n') {
            let Some(equals) = line.iter().position(|&byte| byte == b'=') else { continue };
            let (name, value) = (line[..equals].trim_ascii(), line[equals + 1..].trim_ascii());
            let place = [&b"title"[..], b"artist", b"game", b"year"].iter().position(|known| name.eq_ignore_ascii_case(known));
            if let Some(place) = place.filter(|&place| found[place].is_empty()) {
                found[place] = text(value);
            }
        }
        [self.title, self.artist, self.album, self.year] = found;
    }
    pub fn next(&self, at: &mut usize) -> Step {
        let rest = self.data.get(*at..).unwrap_or(&[]);
        match *rest {
            [0xFF, ..] => {
                *at += 1;
                Step::Wait(self.step)
            }
            // Долгое ожидание: два шага и ещё столько, сколько записано по семь битов на байт.
            [0xFE, ref long @ ..] => {
                let size = long.iter().take(5).position(|&byte| byte & 128 == 0).map_or(long.len().min(5), |last| last + 1);
                let count = long[..size].iter().rev().fold(0, |sum, &byte| sum << 7 | u64::from(byte & 127));
                *at += 1 + size;
                Step::Wait((count + 2) * self.step)
            }
            [0xFD, ..] | [] | [_] | [_, _] => Step::End,
            [code, register, value, ..] => {
                *at += 3;
                match self.places.get(usize::from(code >> 1)) {
                    Some(&Some(chip)) => Step::Write(chip, code & 1 != 0, register, value),
                    _ => Step::Nothing,
                }
            }
        }
    }
}
