//! Файл MIDI (SMF): дорожки, а в них — события: взяли ноту, отпустили, повернули ручку. Здесь они собираются в один список по времени.
use crate::{card::Order, rcp, tags};
use os::{
    Error, Result,
    alloc::{string::String, vec::Vec},
    codec::add,
};

/// Единиц времени в секунде: точнее, чем нужно уху, и трёх суток песни хватает на 32 бита.
pub const UNITS: u32 = 16000;
/// Песен длиннее суток не бывает: это испорченный файл.
const LONGEST: u64 = 86400 * UNITS as u64;
/// Песня, которая повторяется без конца, после первого круга стихает столько времени — вот такими шагами.
pub const FADE: u32 = 8 * UNITS;
const FADE_STEP: u32 = UNITS / 10;

/// Событие одного из шестнадцати каналов: каналом обычно играет один инструмент.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum What {
    On {
        channel: u8,
        key: u8,
        speed: u8,
    },
    Off {
        channel: u8,
        key: u8,
    },
    /// Давление на одну клавишу и на все сразу.
    Touch {
        channel: u8,
        key: u8,
        value: u8,
    },
    Press {
        channel: u8,
        value: u8,
    },
    /// Ручка или педаль с этим номером.
    Control {
        channel: u8,
        number: u8,
        value: u8,
    },
    Program {
        channel: u8,
        number: u8,
    },
    /// Колесо высоты: 8192 — посередине.
    Bend {
        channel: u8,
        value: u16,
    },
    /// Особое сообщение (SysEx) с этим номером в [`Score::specials`]: сброс, общая громкость, настройка эффектов.
    Special(u16),
}
#[derive(Clone, Copy, Debug)]
pub struct Event {
    /// Когда, в долях [`UNITS`].
    pub at: u32,
    pub what: What,
}

/// Особые сообщения песни: все подряд, и где какое. Каждое — без первого `F0`, но с последним `F7`.
#[derive(Default)]
pub struct Specials {
    data: Vec<u8>,
    places: Vec<(u32, u32)>,
}
impl Specials {
    /// Запомнить сообщение. `None` — номеров больше нет: столько их не бывает.
    pub fn add(&mut self, whole: &[u8]) -> Result<Option<What>> {
        let Ok(number) = u16::try_from(self.places.len()) else { return Ok(None) };
        self.data.try_reserve(whole.len()).map_err(|_| Error::NO_MEMORY)?;
        add(&mut self.places, (self.data.len() as u32, whole.len() as u32))?;
        self.data.extend_from_slice(whole);
        Ok(Some(What::Special(number)))
    }
    /// Сообщение без последнего `F7`.
    pub fn get(&self, number: u16) -> &[u8] {
        self.places.get(usize::from(number)).map_or(&[], |&(at, size)| &self.data[at as usize..(at + size) as usize - 1])
    }
}

/// Песня.
pub struct Score {
    pub events: Vec<Event>,
    /// Когда кончается последняя дорожка.
    pub end: u32,
    /// С какого места песня повторяется; 0 — ни с какого.
    pub again: u32,
    pub specials: Specials,
    pub title: String,
    /// Сколько песен в файле: больше одной бывает только в файлах вида 2.
    pub songs: u16,
}

/// Чтение байтов по порядку. Кончились — `None`.
struct Bytes<'a>(&'a [u8]);
impl<'a> Bytes<'a> {
    fn byte(&mut self) -> Option<u8> {
        let (&first, rest) = self.0.split_first()?;
        self.0 = rest;
        Some(first)
    }
    fn part(&mut self, size: usize) -> Option<&'a [u8]> {
        let (part, rest) = self.0.split_at_checked(size)?;
        self.0 = rest;
        Some(part)
    }
    fn number<const SIZE: usize>(&mut self) -> Option<u32> {
        Some(self.part(SIZE)?.iter().fold(0, |sum, &byte| sum << 8 | u32::from(byte)))
    }
    /// Число из одного–четырёх байтов: в каждом по семь битов, старший говорит, что есть ещё.
    fn long(&mut self) -> Option<u32> {
        let mut sum = 0;
        for _ in 0..4 {
            let byte = self.byte()?;
            sum = sum << 7 | u32::from(byte & 0x7F);
            if byte & 0x80 == 0 {
                return Some(sum);
            }
        }
        None
    }
}

/// Событие дорожки, пока время ещё в долях четвертной ноты.
pub struct Raw {
    pub tick: u64,
    pub what: Happens,
}
pub enum Happens {
    Plays(What),
    /// Новый темп: микросекунд в четвертной ноте.
    Tempo(u32),
    /// Дорожка кончилась. Бывает, что намного позже последней ноты: это тоже длина песни.
    Ends,
    /// Отсюда песня повторяется; здесь её первый круг кончился.
    Again,
    Round,
}

/// Размер особого сообщения, которое стоит помнить: длиннее бывают только звуки чужих синтезаторов.
const SPECIAL: usize = 512;

#[derive(Default)]
struct Reader {
    raw: Vec<Raw>,
    specials: Specials,
    /// Название — имя первой дорожки, если сама она ничего не играет: у прочих там имя инструмента. Если дорожка одна, в её имени
    /// обычно служебное слово программы, которая писала файл: «Mixdown», «Track 1». В файле вида 2 дорожка — это песня.
    title: Vec<u8>,
    plays: bool,
}

impl Reader {
    /// Прочесть дорожку. Испорченная кончается там, где испорчена: остальные играют.
    fn track(&mut self, data: &[u8]) -> Result {
        let (mut bytes, mut tick, mut status) = (Bytes(data), 0, 0);
        // Особое сообщение бывает разрезано на куски: копим его здесь.
        let mut joined: Option<Vec<u8>> = None;
        self.plays = false;
        while let Some(pause) = bytes.long() {
            tick += u64::from(pause);
            let Some(happens) = self.event(&mut bytes, &mut status, &mut joined)? else { break };
            if let Some(what) = happens {
                self.plays |= matches!(what, Happens::Plays(What::On { .. }));
                let last = matches!(what, Happens::Ends);
                add(&mut self.raw, Raw { tick, what })?;
                if last {
                    break;
                }
            }
        }
        Ok(())
    }
    /// Одно событие. `None` — дорожка кончилась или испорчена, `Some(None)` — событие, которое на звук не влияет.
    fn event(&mut self, bytes: &mut Bytes, status: &mut u8, joined: &mut Option<Vec<u8>>) -> Result<Option<Option<Happens>>> {
        // Подряд идущие события одного вида пишут без первого байта: он такой же, как у прошлого.
        let Some(&first) = bytes.0.first() else { return Ok(None) };
        let kind = if first & 0x80 != 0 {
            bytes.byte();
            *status = if first < 0xF0 { first } else { 0 };
            first
        } else if *status != 0 {
            *status
        } else {
            return Ok(None);
        };
        Ok(match kind {
            0xF0 | 0xF7 => {
                let Some(data) = bytes.long().and_then(|size| bytes.part(size as usize)) else { return Ok(None) };
                let mut whole = if kind == 0xF0 { Vec::new() } else { joined.take().unwrap_or_default() };
                // В куске «продолжение» без начала бывает целое сообщение.
                let data = if kind == 0xF7 && whole.is_empty() { data.strip_prefix(&[0xF0]).unwrap_or(&[]) } else { data };
                if whole.len() + data.len() <= SPECIAL {
                    whole.try_reserve(data.len()).map_err(|_| Error::NO_MEMORY)?;
                    whole.extend_from_slice(data);
                    if whole.last() != Some(&0xF7) {
                        *joined = Some(whole);
                    } else {
                        return Ok(Some(self.specials.add(&whole)?.map(Happens::Plays)));
                    }
                }
                Some(None)
            }
            0xFF => {
                let Some((about, data)) = bytes.byte().and_then(|about| Some((about, bytes.long().and_then(|size| bytes.part(size as usize))?))) else {
                    return Ok(None);
                };
                Some(match (about, data) {
                    (0x2F, _) => Some(Happens::Ends),
                    // Нулевой темп остановил бы время.
                    (0x51, &[a, b, c]) if data != [0; 3] => Some(Happens::Tempo(u32::from_be_bytes([0, a, b, c]))),
                    (3, _) if self.title.is_empty() => {
                        self.title = data[..data.len().min(256)].to_vec();
                        None
                    }
                    _ => None,
                })
            }
            0x80..0xF0 => {
                let two = !matches!(kind >> 4, 0xC | 0xD);
                let Some((a, b)) = bytes.byte().and_then(|a| Some((a & 0x7F, if two { bytes.byte()? & 0x7F } else { 0 }))) else { return Ok(None) };
                let channel = kind & 15;
                Some(Some(Happens::Plays(match kind >> 4 {
                    // Нажатие с нулевой скоростью — это отпускание.
                    9 if b > 0 => What::On { channel, key: a, speed: b },
                    8 | 9 => What::Off { channel, key: a },
                    0xA => What::Touch { channel, key: a, value: b },
                    0xB => What::Control { channel, number: a, value: b },
                    0xC => What::Program { channel, number: a },
                    0xD => What::Press { channel, value: a },
                    _ => What::Bend { channel, value: u16::from(b) << 7 | u16::from(a) },
                })))
            }
            _ => None, // прочих сообщений в файлах не бывает
        })
    }
}

impl Score {
    /// Прочесть песню номер `song`, с нуля.
    pub fn read(data: &[u8], song: u32) -> Result<Score> {
        let bad = Error::BAD_VALUE;
        if data.starts_with(rcp::SIGN) {
            return rcp::read(data);
        }
        let mut file = Bytes(data);
        // Тот же файл в обёртке RIFF.
        if data.starts_with(b"RIFF") && data.get(8..12) == Some(b"RMID") {
            file = Bytes(&data[12..]);
            loop {
                let (name, size) = (file.part(4).ok_or(bad)?, file.number::<4>().ok_or(bad)?.swap_bytes() as usize);
                if name == b"data" {
                    break;
                }
                file.part(size + (size & 1)).ok_or(bad)?;
            }
        }
        if file.part(4) != Some(b"MThd") {
            return Err(bad);
        }
        let size = file.number::<4>().ok_or(bad)? as usize;
        let mut head = Bytes(file.part(size).ok_or(bad)?);
        let mut half = || head.number::<2>().ok_or(bad);
        let (kind, tracks, division) = (half()?, half()?, half()?);
        if kind > 2 || tracks == 0 || division == 0 {
            return Err(bad);
        }
        let songs = if kind == 2 { tracks } else { 1 };
        if song >= songs {
            return Err(bad);
        }
        let mut reader = Reader::default();
        let (mut number, mut title) = (0, Vec::new());
        while number < tracks {
            let Some((name, size)) = file.part(4).and_then(|name| Some((name, file.number::<4>()? as usize))) else { break };
            // Последняя дорожка бывает оборвана: играем, что есть.
            let part = file.part(size.min(file.0.len())).unwrap_or(&[]);
            if name != b"MTrk" {
                continue; // чужие куски формат разрешает
            }
            if kind != 2 || number == song {
                reader.track(part)?;
            }
            if if kind == 2 { number == song } else { number == 0 && !reader.plays } {
                title = core::mem::take(&mut reader.title);
            }
            number += 1;
        }
        let mut score = Score::new(reader.raw, division, reader.specials)?;
        (score.title, score.songs) = (tags::unknown(&title).trim().into(), songs as u16);
        Ok(score)
    }
    /// Собрать песню из событий её дорожек: они идут дорожка за дорожкой.
    pub fn new(mut raw: Vec<Raw>, division: u32, specials: Specials) -> Result<Score> {
        raw.sort_by_key(|event| event.tick); // порядок событий, которые случились разом, остаётся
        let mut score = Score { events: Vec::new(), end: 0, again: 0, specials, title: String::new(), songs: 1 };
        score.in_time(&raw, division)?;
        if score.events.is_empty() { Err(Error::BAD_VALUE) } else { Ok(score) }
    }
    /// Перевести доли нот в настоящее время.
    fn in_time(&mut self, raw: &[Raw], division: u32) -> Result {
        self.events.try_reserve_exact(raw.len()).map_err(|_| Error::NO_MEMORY)?;
        // Время копим целым числом — миллионными долями секунды, умноженными на `share`, — а делим только в ответе: иначе с каждой сменой темпа росла
        // бы ошибка округления.
        let film = division & 0x8000 != 0;
        let share = if film {
            // Время не в долях нот, а в кадрах кино: сколько кадров в секунде и долей в кадре. Темп тогда ни при чём.
            let frames = [2400, 2500, 2997, 3000].into_iter().min_by_key(|frames| (256 - (division >> 8)).abs_diff(frames / 100)).unwrap_or(2500);
            u64::from(frames * (division & 0xFF).max(1)) * 10_000
        } else {
            u64::from(division) * 1_000_000
        };
        let mut rounds = None;
        let (mut before, mut from, mut tempo) = (0u64, 0u64, if film { 1_000_000 } else { 500_000u64 });
        for event in raw {
            let now = before + (event.tick - from) * tempo;
            let at = now / share * u64::from(UNITS) + now % share * u64::from(UNITS) / share;
            if at > LONGEST {
                return Err(Error::BAD_VALUE);
            }
            self.end = at as u32;
            match event.what {
                Happens::Plays(what) => self.events.push(Event { at: self.end, what }),
                Happens::Tempo(new) if !film => (before, from, tempo) = (now, event.tick, new.into()),
                Happens::Again => self.again = self.end,
                Happens::Round => rounds = Some(self.end),
                Happens::Tempo(_) | Happens::Ends => {}
            }
        }
        if let Some(round) = rounds { self.fade(round) } else { Ok(()) }
    }
    /// Песня повторяется без конца, и первый её круг кончился: дальше она стихает. Для этого крутим общую громкость — так, как это сделала бы
    /// сама песня: и наш синтезатор, и синтезатор карты её просьбу поймут.
    fn fade(&mut self, from: u32) -> Result {
        self.end = from + FADE;
        let (specials, mut volume) = (&self.specials, 127);
        self.events.retain(|event| {
            let order = if let What::Special(number) = event.what { Order::of(specials.get(number)) } else { Order::Foreign };
            match order {
                Order::Volume(_) | Order::Reset if event.at >= from => return false,
                Order::Volume(new) => volume = new,
                Order::Reset => volume = 127,
                _ => {}
            }
            event.at < self.end
        });
        for step in 1..=FADE / FADE_STEP {
            let at = from + step * FADE_STEP;
            let quieter = u32::from(volume) * (self.end - at) / FADE;
            if let Some(what) = self.specials.add(&[0x7F, 0x7F, 4, 1, 0, quieter as u8, 0xF7])? {
                add(&mut self.events, Event { at, what })?;
            }
        }
        self.events.sort_by_key(|event| event.at);
        Ok(())
    }
}
