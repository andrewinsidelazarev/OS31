//! OGG — это коробка: внутри неё лежат пакеты с музыкой, а сама она режет их на страницы. На каждой странице написано, чья она (в одном
//! файле бывают и музыка, и видео), сколько отсчётов сыграно к её концу, и контрольная сумма всей страницы.
//!
//! Пакет может начаться на одной странице и кончиться на другой, поэтому страница хранит список кусков по 255 байтов: кусок короче —
//! значит, пакет здесь кончился.
use os::{Error, Result, alloc::vec::Vec, codec::Source};

/// Больше этого пакет не бывает: самый большой — подписи вместе с обложкой.
const MOST: usize = 12 << 20;

/// Следующий пакет.
#[derive(Clone, Copy, Default)]
pub struct Packet {
    /// Сколько отсчётов песни сыграно, когда он кончится. Известно только для последнего пакета страницы.
    pub played: Option<i64>,
    /// Это последний пакет песни.
    pub last: bool,
    /// С него начинается новая песня: за первой в том же файле может идти другая.
    pub first: bool,
}

#[derive(Default)]
pub struct Pages {
    /// Чьи страницы читаем. Пока не знаем — ждём первую с музыкой.
    pub owner: Option<u32>,
    /// Это прямой эфир: каждая новая песня в нём — под новым номером, и о конце прежней говорят не все станции. Поэтому хозяином
    /// становится всякая страница, с которой начинается музыка.
    pub live: bool,
    body: Vec<u8>,
    /// Длины кусков.
    parts: Vec<u8>,
    part: usize,
    at: usize,
    flags: u8,
    pub played: i64,
    /// Где в файле начало этой страницы.
    pub begin: u64,
    /// Кадры прошлой страницы потеряны: продолжение пакета с новой ни к чему.
    torn: bool,
}

const fn table() -> [u32; 256] {
    let mut table = [0; 256];
    let mut at = 0;
    while at < 256 {
        let mut value = (at as u32) << 24;
        let mut bit = 0;
        while bit < 8 {
            value = value << 1 ^ if value >> 31 != 0 { 0x04C1_1DB7 } else { 0 };
            bit += 1;
        }
        table[at] = value;
        at += 1;
    }
    table
}
static SUM: [u32; 256] = table();
fn sum(start: u32, bytes: &[u8]) -> u32 {
    bytes.iter().fold(start, |sum, byte| sum << 8 ^ SUM[usize::from((sum >> 24) as u8 ^ byte)])
}

impl Pages {
    /// Начать сначала с того места, где стоит `source`.
    pub fn forget(&mut self) {
        self.parts.clear();
        self.part = 0;
        self.torn = true;
    }
    /// Прочитать следующую страницу нашей песни. `false` — страниц до `end` больше нет.
    pub fn next(&mut self, source: &mut Source, end: u64) -> bool {
        let mut window = [0; 4];
        loop {
            // Страница узнаётся по слову OggS. Обычно оно прямо здесь.
            loop {
                window.rotate_left(1);
                let Some(byte) = source.get() else { return false };
                window[3] = byte;
                if &window == b"OggS" {
                    break;
                }
            }
            let begin = source.at() - 4;
            window = [0; 4];
            if begin >= end {
                return false;
            }
            let mut head = [0; 27];
            head[..4].copy_from_slice(b"OggS");
            if source.read(&mut head[4..]) < 23 {
                return false;
            }
            let four = |at: usize| u32::from_le_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]);
            let (owner, wanted, played) = (four(14), four(22), u64::from(four(10)) << 32 | u64::from(four(6)));
            self.parts.resize(usize::from(head[26]), 0);
            let got = source.read(&mut self.parts);
            let size = self.parts.iter().map(|part| usize::from(*part)).sum();
            self.body.resize(size, 0);
            let whole = got == self.parts.len() && source.read(&mut self.body) == size;
            head[22..26].fill(0); // сумма считалась, когда на её месте стояли нули
            if !whole || head[4] != 0 || sum(sum(sum(0, &head), &self.parts), &self.body) != wanted {
                self.forget();
                source.seek(begin + 4);
                continue;
            }
            self.flags = head[5];
            let music = self.flags & 2 != 0 && self.body.starts_with(b"\x01vorbis");
            if music && (self.owner.is_none() || self.live) {
                self.owner = Some(owner);
            } else if self.owner != Some(owner) {
                continue;
            }
            self.played = played.cast_signed();
            (self.part, self.at, self.begin) = (0, 0, begin);
            return true;
        }
    }
    /// Кончилась ли на этой странице песня.
    pub fn over(&self) -> bool {
        self.flags & 4 != 0
    }
    /// Первые байты пакетов, которые кончаются на этой странице и на ней же начались.
    pub fn starts(&self) -> impl Iterator<Item = u8> {
        let mut at = 0;
        let mut fresh = self.flags & 1 == 0;
        let mut first = None;
        self.parts.iter().filter_map(move |part| {
            if first.is_none() {
                first = Some(if fresh { self.body.get(at).copied() } else { None });
            }
            at += usize::from(*part);
            if *part == 255 {
                return None;
            }
            fresh = true;
            first.take().flatten()
        })
    }
    /// Собрать следующий пакет в `out`. `None` — файл кончился.
    pub fn packet(&mut self, source: &mut Source, out: &mut Vec<u8>) -> Result<Option<Packet>> {
        out.clear();
        let mut begun = false;
        loop {
            if self.part == self.parts.len() {
                if self.owner.is_some() && self.over() && !self.parts.is_empty() {
                    self.owner = None; // песня кончилась: дальше может начаться другая
                }
                if !self.next(source, u64::MAX) {
                    return Ok(None);
                }
                if self.flags & 1 == 0 {
                    out.clear(); // начатое продолжения не нашло
                    begun = false;
                } else if self.torn || !begun {
                    // Страница начинается с середины пакета, а начала у нас нет: пропускаем этот хвост.
                    while self.parts.get(self.part) == Some(&255) {
                        (self.at, self.part) = (self.at + 255, self.part + 1);
                    }
                    if let Some(part) = self.parts.get(self.part) {
                        (self.at, self.part) = (self.at + usize::from(*part), self.part + 1);
                    } else {
                        continue;
                    }
                }
                self.torn = false;
                continue;
            }
            let size = usize::from(self.parts[self.part]);
            out.try_reserve(size).map_err(|_| Error::NO_MEMORY)?;
            out.extend_from_slice(&self.body[self.at..self.at + size]);
            (self.at, self.part, begun) = (self.at + size, self.part + 1, true);
            if out.len() > MOST {
                return Err(Error::TOO_BIG);
            }
            if size < 255 {
                // Последний ли это пакет страницы: дальше на ней разве что начало следующего.
                let end = self.parts[self.part..].iter().all(|part| *part == 255);
                let last = end && self.over();
                return Ok(Some(Packet { played: Some(self.played).filter(|played| end && *played >= 0), last, first: self.flags & 2 != 0 }));
            }
        }
    }
}
