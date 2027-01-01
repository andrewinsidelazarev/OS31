//! MoonBlaster — музыкальные редакторы для MSX с картой MoonSound, а на ней стоит OPL4. Их было два: MoonBlaster FM пишет файлы MFM
//! (`fm.rs`), а MoonBlaster Wave — файлы MWM (`waves.rs`).
//!
//! В отличие от VGM, здесь записано не то, что писать в микросхему, а сама музыка: ноты, инструменты, скольжения. Проигрыватель 50 или 60 раз
//! в секунду решает, что из этого следует для регистров. Поэтому при открытии песню целиком проигрывает эта часть модуля, а на ЛЕНТУ ложится
//! то, что она написала в регистры. Дальше лента играет так же, как VGM, и перемотка, повтор, столбики и карта Evo работают сами собой.
//!
//! УСТРОЙСТВО ПЕСНИ. Музыка разбита на узоры, в узоре — шестнадцать строк. Строка — двадцать пять чисел: по одному на дорожку и одно на всю
//! песню. Число говорит, что сделать: взять ноту, отпустить её, сменить инструмент, громкость, сторону. В каком порядке играть узоры, сказано
//! в списке мест.
//!
//! Устройство файлов и таблица инструментов (`instruments.bin`) — из проигрывателя фирмы Moonsoft 1995 года: его для ZXM-MoonSound
//! приспособил Mick. Всё, что здесь пишется в регистры,
//! сверено с ним на двухстах сорока настоящих песнях.
mod fm;
mod waves;

use crate::{
    chips::{Kind, Part},
    score::{Format, Place, Score, Step, half},
};
use os::{
    Error, Result,
    alloc::{format, string::String, vec, vec::Vec},
    codec::room,
};
use waves::Sounds;

/// Единиц времени в секунде: столько отсчётов FM делает OPL4.
const UNITS: u32 = 49_516;
/// Дольше этого песен не бывает.
const LONGEST: u32 = 3 * 3600 * UNITS;
/// Сколько микросхема читает из памяти заголовок звука, названного голосу. Писать в этот голос раньше бесполезно: заголовок ляжет поверх.
const HEADER: u16 = 5;
/// Дорожек в строке, не считая последнего числа.
const TRACKS: usize = 24;

type Line = [u8; TRACKS + 1];

// ---- Лента ----

/// Записи ленты — по три байта: что это и два числа. 0, 1 и 2 — запись в эту часть микросхемы, остальные перечислены здесь.
const WAIT: u8 = 3;
const END: u8 = 4;
/// Положить в ОЗУ микросхемы набор звуков: он лежит перед лентой.
const LOAD: u8 = 5;

/// То, что проигрыватель пишет в микросхему.
struct Tape {
    data: Vec<u8>,
    /// Что в регистрах уже стоит: проигрыватель меняет их по частям.
    regs: [[u8; 256]; 3],
    /// Сколько единиц времени до следующего тика.
    left: u16,
}
impl Tape {
    fn set(&mut self, part: u8, register: u8, value: u8) {
        self.regs[usize::from(part)][usize::from(register)] = value;
        self.data.extend([part, register, value]);
    }
    fn get(&self, part: u8, register: u8) -> u8 {
        self.regs[usize::from(part)][usize::from(register)]
    }
    fn wait(&mut self, time: u16) {
        let [low, high] = time.min(self.left).to_le_bytes();
        self.left = self.left.saturating_sub(time);
        self.data.extend([WAIT, low, high]);
    }
}

pub fn next(rest: &[u8], place: &mut Place, sounds: usize) -> Step {
    let Some(&[what, first, second]) = rest.first_chunk() else { return Step::End };
    place.at += 3;
    match what {
        0..=2 => Step::Write(0, what, first, second),
        WAIT => Step::Wait(u16::from_le_bytes([first, second]).into()),
        LOAD => Step::Load(0, false, 0, 0..sounds),
        _ => Step::End,
    }
}

// ---- Песня ----

struct Song<'a> {
    /// Настройки: инструменты, громкости, скорость.
    settings: &'a [u8],
    /// Номера узоров по порядку игры.
    order: &'a [u8],
    /// Где лежит каждый узор: номер куска — в двух старших битах, место в нём — в остальных.
    patterns: &'a [u8],
    chunks: Vec<&'a [u8]>,
    /// Настройки и списки занимают начало первого куска: места в нём отсчитаны от них.
    head: usize,
}
/// Сколько байтов занимают настройки: у MFM и у MWM.
fn settings(data: &[u8]) -> Option<usize> {
    match data.first_chunk()? {
        b"MBMS\x10\x01" => Some(812),
        b"MBMS\x10\x08" => Some(278),
        _ => None,
    }
}
impl<'a> Song<'a> {
    fn new(data: &'a [u8]) -> Option<Song<'a>> {
        let size = settings(data)?;
        let (settings, rest) = data[6..].split_at_checked(size)?;
        let (order, rest) = rest.split_at_checked(usize::from(settings[0]) + 1)?;
        let (patterns, mut rest) = rest.split_at_checked((usize::from(*order.iter().max()?) + 1) * 2)?;
        let mut chunks = Vec::new();
        // Кусок: длина, признак и сами узоры. Признак «ноль» — кусков больше нет.
        while let Some((&[low, high, 1..=255], tail)) = rest.split_first_chunk()
            && chunks.len() < 4
        {
            let (chunk, next) = tail.split_at(usize::from(u16::from_le_bytes([low, high])).min(tail.len()));
            chunks.push(chunk);
            rest = next;
        }
        (!chunks.is_empty()).then_some(Song { settings, order, patterns, chunks, head: size + order.len() + patterns.len() })
    }
    /// Байт настроек; за их концом — нули.
    fn setting(&self, at: usize) -> u8 {
        self.settings.get(at).copied().unwrap_or(0)
    }
}

/// Читает песню строку за строкой.
struct Reader<'a> {
    song: &'a Song<'a>,
    /// Какое место списка играет и какая строка узора; `None` — песня ещё не началась.
    place: Option<u8>,
    line: u8,
    chunk: usize,
    at: usize,
    /// Место, которое началось с этой строкой: по нему лента узнаёт, куда песня вернётся.
    opened: Option<u8>,
    /// Песня дошла до конца и пошла с места повтора.
    turned: bool,
}
impl Reader<'_> {
    fn byte(&mut self) -> u8 {
        let start = if self.chunk == 0 { self.song.head } else { 0 };
        let byte = self.song.chunks.get(self.chunk).and_then(|chunk| chunk.get(self.at.wrapping_sub(start)));
        self.at += 1;
        byte.copied().unwrap_or(0)
    }
    /// Следующая строка. `None` — песня кончилась.
    fn line(&mut self) -> Option<Line> {
        self.line = (self.line + 1) % 16;
        if self.line == 0 {
            let [last, again] = [self.song.settings[0], self.song.settings[1]];
            let mut place = self.place.map_or(0, |place| place.wrapping_add(1));
            if self.place == Some(last) {
                // 255 — песня не повторяется.
                self.turned = again != 255;
                place = Some(again).filter(|_| self.turned).map(|again| if again > last { 0 } else { again })?;
            }
            (self.place, self.opened) = (Some(place), Some(place));
            let address = half(self.song.patterns, usize::from(self.song.order[usize::from(place)]) * 2);
            (self.chunk, self.at) = (address >> 14, address & 0x3FFF);
        }
        let mut line = [0; TRACKS + 1];
        let first = self.byte();
        // Пустая строка записана одним байтом. У остальных после первой дорожки — три байта битов: какие из чисел не нули.
        if first != 0xFF {
            line[0] = first;
            let given = u32::from_be_bytes([0, self.byte(), self.byte(), self.byte()]);
            for (at, number) in line[1..].iter_mut().enumerate() {
                if given >> (23 - at) & 1 != 0 {
                    *number = self.byte();
                }
            }
        }
        Some(line)
    }
    /// Последнее число строки — для всей песни: скорость, конец узора или сдвиг всех нот.
    fn command(&mut self, number: u8, speed: &mut u8, shift: &mut u8) {
        match number {
            1..=23 => *speed = 25 - number,
            24 => self.line = 15,
            25..=75 => *shift = number.wrapping_sub(52),
            _ => {}
        }
    }
}

/// Скольжение ноты. Прибавка — в тех же единицах, что и высота в регистрах.
#[derive(Clone, Copy, Default)]
enum Bend {
    #[default]
    None,
    /// Каждый тик — на столько.
    Slide(i16),
    /// Дрожь: прибавки берутся из настроек песни по очереди. Где следующая и где первая из них.
    Wave(usize, usize),
}
impl Bend {
    /// Прибавка этого тика; `None` — нота не скользит. `wave` — дорожка волновая: у неё знак ступени — в шестом бите, а не в седьмом, и сама
    /// ступень вдвое больше.
    fn next(&mut self, song: &Song, wave: bool) -> Option<i16> {
        match self {
            Bend::None => None,
            Bend::Slide(step) => Some(*step),
            Bend::Wave(at, first) => {
                let step = i16::from((song.setting(*at) << u8::from(wave)) as i8) * 2;
                *at += 1;
                if song.setting(*at) == 10 {
                    *at = *first; // десять в этой таблице значит «сначала»
                }
                Some(step)
            }
        }
    }
}

/// Проигрыватель одного из двух видов песен.
trait Player {
    fn start(&mut self, tape: &mut Tape);
    /// Сыграть один тик. `false` — песня кончилась.
    fn tick(&mut self, reader: &mut Reader, tape: &mut Tape) -> bool;
}

/// Записать на ленту всю песню. Ответ — место, с которого она повторяется, и место, откуда играть после её конца.
fn record(song: &Song, player: &mut impl Player, tape: &mut Tape, tick: u16) -> Option<(usize, usize)> {
    let mut reader = Reader { song, place: None, line: 15, chunk: 0, at: 0, opened: None, turned: false };
    player.start(tape);
    let again = if song.settings[1] > song.settings[0] { 0 } else { song.settings[1] };
    let (mut now, mut from, mut turn) = (0, None, None);
    loop {
        let here = tape.data.len();
        tape.left = tick;
        if !player.tick(&mut reader, tape) {
            return None;
        }
        tape.wait(tick);
        now += u32::from(tick);
        if reader.opened.take() == Some(again) && from.is_none() {
            from = Some(here);
        }
        if core::mem::take(&mut reader.turned) && turn.is_none() {
            // Второй круг записываем отдельно, сколько его слышно, пока песня стихает: он не повторяет первый точь-в-точь. Инструменты и
            // громкости в нём — те, что остались с конца песни.
            tape.data.splice(here..here, [END, 0, 0]);
            turn = Some((here + 3, now + (crate::FADE + 1) * UNITS));
        }
        if now > turn.map_or(LONGEST, |(_, end)| end) {
            return from.zip(turn.map(|(tail, _)| tail));
        }
    }
}

// ---- Набор звуков ----

/// Набор звуков, который лежит рядом с песней: файл с таким именем. `None` — песне хватает звуков из ПЗУ.
pub fn kit(data: &[u8]) -> Option<String> {
    let song = Song::new(data).filter(|song| song.settings.len() == 278 && Sounds::MWM.own(song))?;
    let name = core::str::from_utf8(&song.settings[270..]).ok()?.trim();
    let good = !name.is_empty() && name != "NONE" && name.bytes().all(|sign| sign.is_ascii_graphic() && !matches!(sign, b'/' | b'\\' | b'.'));
    good.then(|| format!("{name}.MWK"))
}

/// Набор: 64 звука и инструменты, которые из них сделаны.
struct Kit {
    /// Каким звук записан: бит 0 — он есть, биты 1 и 2 — с какой частотой, биты 6 и 7 — сколько бит в отсчёте.
    kinds: [u8; 64],
    /// По двадцать пять байтов на инструмент: сдвигать ли его ноты вместе со всеми и до восьми частей — граница, звук и нота.
    instruments: Vec<u8>,
}
impl Kit {
    /// Разобрать файл MWK. Второй ответ — то, что надо положить в ОЗУ микросхемы: 64 заголовка по двенадцать байтов, а за ними сами звуки.
    /// Файла нет — все звуки набора молчат.
    fn new(data: Option<&[u8]>) -> Result<(Kit, Vec<u8>)> {
        const HEADS: usize = 64 * 12;
        let bad = Error::BAD_VALUE;
        let mut kit = Kit { kinds: [0; 64], instruments: Vec::new() };
        let mut rest: &[u8] = &[];
        if let Some(data) = data {
            let head = data.strip_prefix(b"MBMS\x10\x0D").and_then(|rest| rest.split_first_chunk::<68>()).ok_or(bad)?;
            kit.kinds.copy_from_slice(&head.0[4..]);
            let (instruments, sounds) = head.1.split_at_checked(25 * usize::from(head.0[3])).ok_or(bad)?;
            (kit.instruments, rest) = (instruments.into(), sounds);
        }
        // Больше, чем есть в файле, звуков не будет.
        let mut memory = room::<u8>(HEADS + rest.len() + 4)?;
        let mut at = HEADS;
        for (kind, head) in kit.kinds.into_iter().zip(0..64).filter(|(kind, _)| kind & 1 != 0) {
            // Звук в файле: два лишних байта, девять байтов заголовка микросхемы, длина и отсчёты.
            let (info, tail) = rest.split_first_chunk::<13>().ok_or(bad)?;
            let (sound, tail) = tail.split_at_checked(half(info, 11)).ok_or(bad)?;
            let [_, place @ ..] = (0x20_0000 + at as u32).to_be_bytes();
            let head = &mut memory[head * 12..][..12];
            head[..3].copy_from_slice(&place);
            head[0] |= kind & 0xC0;
            head[3..].copy_from_slice(&info[2..11]);
            memory[at..at + sound.len()].copy_from_slice(sound);
            (at, rest) = (at + sound.len(), tail);
        }
        // Остальные заголовки указывают на четыре нуля в самом конце: звук из одного отсчёта, и тот — тишина.
        memory.truncate(at + 4);
        let [_, place @ ..] = (0x20_0000 + at as u32).to_be_bytes();
        for (head, _) in memory[..HEADS].chunks_exact_mut(12).zip(kit.kinds).filter(|(_, kind)| kind & 1 == 0) {
            head[..3].copy_from_slice(&place);
            head[5..7].fill(0xFF);
        }
        Ok((kit, memory))
    }
}

// ---- Файл ----

/// Разобрать песню и записать её на ленту. `kit` — набор звуков, если он ей нужен и нашёлся.
pub fn read(data: Vec<u8>, kit: Option<&[u8]>) -> Result<Score> {
    let bad = Error::BAD_VALUE;
    let song = Song::new(&data).ok_or(bad)?;
    let waves = song.settings.len() == 278;
    let (kit, sounds) = if waves && Sounds::MWM.own(&song) { Kit::new(kit)? } else { (Kit { kinds: [0; 64], instruments: Vec::new() }, Vec::new()) };
    let start = sounds.len();
    let mut tape = Tape { data: sounds, regs: [[0; 256]; 3], left: 0 };
    if start != 0 {
        tape.data.extend([LOAD, 0, 0]);
    }
    // Тик отмеряет таймер самой микросхемы: 208 его шагов — 60 тиков в секунду, 248 — 50. Шаг — четыре отсчёта FM.
    let tick = |setting: usize| match song.setting(setting) {
        0 => 208 * 4,
        1 => 248 * 4,
        steps => u16::from(steps) * 4,
    };
    let (turn, step, name) = if waves {
        (record(&song, &mut waves::Tune::new(&song, &kit), &mut tape, tick(27)), tick(27), 220)
    } else {
        let mut tune = fm::Tune::new(&song, &kit).ok_or(bad)?;
        (record(&song, &mut tune, &mut tape, tick(fm::TIMER)), tick(fm::TIMER), 718)
    };
    // Название — пятьдесят знаков, дополненных пробелами. Кодировка у MSX своя, поэтому берём только латиницу.
    let title: String = song.settings[name..name + 50].iter().map(|&sign| if (0x20..0x7F).contains(&sign) { char::from(sign) } else { ' ' }).collect();
    Ok(Score {
        commands: start..tape.data.len(),
        data: tape.data,
        format: Format::Moon(turn.map(|(_, tail)| tail)),
        again: turn.map(|(from, _)| from),
        parts: vec![Part { kind: Kind::Opl4, clock: 33_868_800 }],
        units: UNITS,
        step: step.into(),
        title: title.trim().into(),
        artist: String::new(),
        album: String::new(),
        year: String::new(),
    })
}
