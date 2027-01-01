//! Модуль формата «Музыка AY и TurboSound FM» (`abi/codec.h`). Программа без единого права: байты файла ей выдаёт служба formats, звук она
//! отдаёт ей же. Связь со службой — в `os::codec`.
//!
//! AY-3-8910 — микросхема, которой звучат ZX Spectrum 128 и многие компьютеры восьмидесятых. Песня для неё — не звук, а
//! программа: пятьдесят раз в секунду в регистры микросхемы пишут новые числа. Путь от файла до звука:
//!   `players`  — проигрыватели пятнадцати редакторов музыки: из узоров, образцов и орнаментов — регистры;
//!   `tracks`   — дорожки: песня редактора, музыка TurboFM, запись регистров, программа из игры — и файлы, в которых дорожек
//!                несколько;
//!   `z80`      — процессор: музыку из игр приходится играть её же программой;
//!   `sound`    — сами микросхемы AY и YM2203: из регистров — звук;
//!   `meter`    — какую мощность дают регистры: по ней песню усиливают, чтобы она звучала вровень с другими.
//! Если в Evo стоит настоящая карта, последние две части не нужны: записи в регистры уходят ей.
//!
//! ЛИЦЕНЗИЯ. Проигрыватели переписаны с Ay_Fly и ZXTune, а это GPL и LGPL, поэтому весь модуль — под GPL версии 3 (файл LICENSE
//! рядом). Он — отдельная программа, остальной ОС это не касается.
#![no_std]

#[path = "../../common/letters.rs"]
mod letters;
#[path = "../../common/loud.rs"]
mod loud;
#[path = "../../common/opn.rs"]
mod opn;
#[path = "../../common/psg.rs"]
mod psg;
#[path = "../../common/smooth.rs"]
mod smooth;
#[path = "../../common/tags.rs"]
mod tags;
#[path = "../../common/yamaha.rs"]
mod yamaha;

mod memory;
mod meter;
mod players;
mod sound;
mod tracks;
mod z80;

use loud::Meter;
use os::{
    Error, Result,
    abi::*,
    alloc::{boxed::Box, format, string::String, vec, vec::Vec},
    codec::{Job, Out, Song, Source, Tune},
};
use psg::Tuning;
use sound::{Board, Chip, Regs};
use tracks::{Beeper, Chips, SPECTRUM, Score, Track, container};

os::program!(main);

fn main() -> Result {
    os::codec::sounds(open)
}

/// Больше таких файлов не бывает.
const LIMIT: u64 = 4 << 20;

struct Music {
    tracks: Vec<Track>,
    /// Сколько единиц времени в тике каждой дорожки и сколько их осталось до следующего.
    every: Vec<u32>,
    left: Vec<u32>,
    /// Единиц времени в секунде: такая, чтобы в тике любой дорожки их было целое число.
    units: u32,
    now: u32,
    total: u32,
    regs: Regs,
    /// Микросхемы. `None` — играть будет карта Evo.
    board: Option<Board>,
    /// Карта ещё не знает, что стоит в регистрах.
    news: bool,
    song: Song,
    writes: Vec<(Chip, u8, u8)>,
    sound: Vec<[f32; 2]>,
    levels: Vec<u8>,
    /// Последние столько единиц времени песня стихает.
    fade: u32,
    /// Длина песни неизвестна, а молчит она уже столько: пора заканчивать.
    quiet: Option<u32>,
    order: Order,
    /// Метки: места песни, с которых её можно продолжить. Между соседними — `between` единиц времени.
    marks: Vec<Mark>,
    between: u32,
}
struct Mark {
    track: (u32, Box<dyn Score>),
    regs: Regs,
}
/// Сколько секунд между метками сначала и сколько меток храним. Кончилось место — оставляем каждую вторую и дальше ставим их вдвое реже.
const BETWEEN: u32 = 10;
const MARKS: usize = 32;
/// Сколько памяти занимает одна метка: почти всё — память ZX Spectrum.
const MARK: usize = 70 << 10;
/// Чего от нас хотели: понадобится, когда в том же файле выберут другую песню.
#[derive(Clone)]
struct Order {
    format: String,
    cards: u32,
    rate: u32,
    about: bool,
}
/// Сколько секунд молчит песня неизвестной длины, прежде чем мы решим, что она кончилась.
const SILENCE: u32 = 5;
/// По стольким первым секундам судим о громкости песни, если её приходится выполнять как программу: вся она заняла бы слишком много.
/// Гудок громче или тише не бывает, ему хватит и нескольких секунд.
const LISTEN: u32 = 20;
const LISTEN_BEEPER: u32 = 5;

fn open(job: &Job, source: &mut Source) -> Result<Music> {
    let order = Order { format: job.format.clone(), cards: job.cards(), rate: job.rate(), about: job.only_about() };
    start(order, source, job.number())
}
/// `number` — которую из песен файла.
fn start(order: Order, source: &mut Source, number: Option<u32>) -> Result<Music> {
    source.seek(0);
    let bytes = source.rest(LIMIT)?;
    let found = container::open(&order.format, &bytes, number).ok_or(Error::BAD_VALUE)?;
    let (rate, about) = (order.rate, order.about);
    let mut music = Music::new(found, order);
    if music.song.cards & music.order.cards != 0 {
        music.song.step = music.every.iter().copied().min().unwrap_or(1); // сыграет карта: отдаём записи
    } else {
        (music.song.rate, music.song.sample, music.song.leveled) = (rate, AUDIO_F32, true);
        if !about {
            let mut board = Board::new(&music.tracks, rate);
            board.gain(music.gain());
            music.board = Some(board);
        }
    }
    Ok(music)
}

/// Наименьшее число, которое делится на оба.
fn common(a: u32, b: u32) -> u32 {
    let (mut x, mut y) = (a, b);
    while y != 0 {
        (x, y) = (y, x % y);
    }
    a / x * b
}
impl Music {
    fn new(found: container::Song, order: Order) -> Music {
        let tracks = found.tracks;
        let units = tracks.iter().fold(10, |units, track| common(units, track.rate));
        let every: Vec<u32> = tracks.iter().map(|track| units / track.rate).collect();
        // Песня длится, пока не кончится самая длинная дорожка; с её же места повтора она и повторяется.
        let longest = (0..tracks.len()).max_by_key(|&i| tracks[i].ticks * every[i]).unwrap_or(0);
        let (total, again) = (tracks[longest].ticks * every[longest], tracks[longest].again * every[longest]);
        let regs = Regs::new(&tracks);
        let ms = |time: u32| (u64::from(time) * 1000 / u64::from(units)) as u32;
        let (ay, fm) = (regs.ay.len(), regs.fm.len());
        let beeper = tracks.iter().find_map(|track| track.beeper);
        let (fade, guess) = (tracks[longest].fade * every[longest], tracks[longest].guess);
        let song = Song {
            rate: units,
            length: ms(total),
            again: ms(again),
            cards: match (ay, fm) {
                _ if tracks.iter().any(|track| track.alone) => 0,
                (0..=2, 1..=2) => EVO_CARD_FM,
                (2, 0) => EVO_CARD_TURBO,
                (1, 0) => EVO_CARD_AY,
                _ => 0, // столько микросхем в Evo не поставить
            },
            voices: ((ay + fm) * 3 + usize::from(beeper.is_some())) as u8,
            chip: match beeper {
                Some(Beeper::Alone) => "Beeper".into(),
                Some(Beeper::WithAy) => format!("{} + Beeper", name(ay, fm)),
                None => name(ay, fm),
            },
            songs: found.songs,
            song: found.song,
            title: found.title,
            artist: found.author,
            ..Song::default()
        };
        let left = vec![0; tracks.len()];
        Music {
            tracks,
            every,
            left,
            units,
            now: 0,
            total,
            regs,
            board: None,
            news: false,
            song,
            writes: Vec::new(),
            sound: Vec::new(),
            levels: Vec::new(),
            fade,
            quiet: guess.then_some(0),
            order,
            marks: Vec::new(),
            between: BETWEEN * units,
        }
    }
    fn restart(&mut self) {
        self.tracks.iter_mut().for_each(Track::restart);
        self.left.fill(0);
        self.regs.reset();
        self.writes.clear();
        self.now = 0;
        self.quiet = self.quiet.map(|_| 0);
        if let Some(board) = &mut self.board {
            board.reset();
        }
    }
    /// Оставить метку, если пора.
    fn mark(&mut self) {
        let [track] = &self.tracks[..] else { return };
        if !track.slow || self.now != self.marks.len() as u32 * self.between {
            return;
        }
        // Меток полно или памяти на новую нет — оставляем каждую вторую.
        if self.marks.len() == MARKS || !self.marks.is_empty() && os::fits(MARK).is_err() {
            let mut number = 0;
            self.marks.retain(|_| {
                number += 1;
                number % 2 == 1
            });
            self.between *= 2;
            return self.mark();
        }
        self.marks.push(Mark { track: track.mark(), regs: self.regs.clone() });
    }
    /// Встать на ближайшую метку не дальше этого места — или остаться, если отсюда ближе. Меток нет — вернуться в начало.
    fn back(&mut self, goal: u32) {
        let number = ((goal / self.between) as usize).min(self.marks.len().saturating_sub(1));
        let place = number as u32 * self.between;
        let slow = self.tracks[0].slow;
        if slow && self.now <= goal && self.now >= place {
            return;
        }
        self.restart();
        if let Some(mark) = self.marks.get(number) {
            self.tracks[0].back(&mark.track);
            (self.regs, self.now) = (mark.regs.clone(), place);
            if let Some(board) = &mut self.board {
                self.regs
                    .ay
                    .iter()
                    .enumerate()
                    .for_each(|(number, regs)| (0..14).for_each(|register| board.set(Chip::Ay(number), register, regs[usize::from(register)])));
            }
        }
    }
    /// Сыграть тик дорожек, чей срок настал. Ответ — сколько единиц времени пройдёт до следующего.
    fn tick(&mut self) -> u32 {
        self.mark();
        self.writes.clear();
        let (mut ay, mut fm) = (0, 0);
        for ((track, left), every) in self.tracks.iter_mut().zip(&mut self.left).zip(&self.every) {
            let (first, count) = match track.chips {
                Chips::Ay(count) => (Chip::Ay(ay), (&mut ay, count)),
                Chips::Fm(count) => (Chip::Fm(fm), (&mut fm, count)),
            };
            *count.0 += count.1;
            if *left == 0 {
                *left = *every;
                track.tick(&mut |chip, register, value| {
                    let chip = match first {
                        Chip::Ay(first) => Chip::Ay(first + chip),
                        Chip::Fm(first) => Chip::Fm(first + chip),
                    };
                    self.writes.push((chip, register, value));
                });
            }
        }
        for &(chip, register, value) in &self.writes {
            self.regs.set(chip, register, value);
            if let Some(board) = &mut self.board {
                board.set(chip, register, value);
            }
        }
        // Записи внутри тика столбикам и измерителю громкости нужны сразу, а плата получит их в свой срок (`play`).
        for &(_, register, value) in self.tracks.iter().filter_map(Track::later).flat_map(|later| &later.puts) {
            self.regs.set(Chip::Ay(0), register, value);
        }
        let time = self.left.iter().copied().min().unwrap_or(1).min(self.total - self.now);
        self.left.iter_mut().for_each(|left| *left -= time);
        time
    }
    /// Пробежать песню молча и решить, на сколько её усилить.
    fn gain(&mut self) -> f32 {
        let mut meter = Meter::new(self.units);
        let end = match self.tracks[0] {
            Track { slow: false, .. } => self.total,
            Track { beeper: Some(Beeper::Alone), .. } => self.total.min(LISTEN_BEEPER * self.units),
            _ => self.total.min(LISTEN * self.units),
        };
        while self.now < end {
            let time = self.tick();
            let (power, peak) = meter::power(&self.tracks, &self.regs);
            meter.add(power, peak, time);
            self.now += time;
        }
        self.restart();
        meter.gain()
    }
    /// Звук следующих `time` единиц времени — в `self.sound`.
    fn play(&mut self, time: u32) {
        let Some(board) = &mut self.board else { return };
        let frame = |at: u32| (u64::from(at) * u64::from(board.rate) / u64::from(self.units)) as usize;
        let count = frame(self.now + time) - frame(self.now);
        self.sound.resize(count, [0.0; 2]);
        let left = self.total - self.now;
        let loud = if left < self.fade { left as f32 / self.fade as f32 } else { 1.0 };
        board.play(&mut self.sound, self.tracks.iter().find_map(Track::later), loud);
    }
    /// Какой микросхеме карты отдать запись. В песне бывают и дорожки AY, и дорожки FM. На TurboSound FM отдельной AY нет: её голоса — часть
    /// той же YM2203, в регистрах 0–13. Туда дорожки AY и пишем, а чужие записи в эти регистры, если они есть, пропускаем.
    fn place(&self, chip: Chip, register: u8) -> Option<u32> {
        match chip {
            Chip::Ay(number) if self.regs.fm.is_empty() => Some(SOUND_AY0 + number as u32),
            Chip::Ay(number) => Some(SOUND_FM0 + number as u32),
            Chip::Fm(number) if register < 0x10 && number < self.regs.ay.len() => None,
            Chip::Fm(number) => Some(SOUND_FM0 + number as u32),
        }
    }
    /// Отдать запись карте.
    fn give(&self, out: &mut Out, chip: Chip, register: u8, value: u8) {
        let Some(place) = self.place(chip, register) else { return };
        let (Chip::Ay(number), 0..=6 | 11 | 12) = (chip, register) else { return out.chip(place, register, value) };
        // Высоту песня считает для своей микросхемы, а в Evo микросхема тактуется как в ZX Spectrum. Частоты разные — пересчитываем
        // период, и записывать его приходится целиком, обеими половинами.
        const NEAR: u64 = SPECTRUM.clock as u64;
        let clock = u64::from(self.tuning(number).clock);
        if clock.abs_diff(NEAR) * 50 < NEAR {
            return out.chip(place, register, value);
        }
        let regs = &self.regs.ay[number];
        let same = |period: u32, most: u64| (u64::from(period) * NEAR + clock / 2).checked_div(clock).unwrap_or(0).clamp(period.min(1).into(), most) as u16;
        if register == 6 {
            return out.chip(place, 6, same(u32::from(value & 31), 31) as u8);
        }
        let low = if register < 6 { register & !1 } else { 11 };
        let most = if register < 6 { 0xFFF } else { 0xFFFF };
        let period = u16::from_le_bytes([regs[usize::from(low)], regs[usize::from(low) + 1]]) & most;
        let [first, second] = same(period.into(), most.into()).to_le_bytes();
        out.chip(place, low, first);
        out.chip(place, low + 1, second);
    }
    /// Какая микросхема у дорожки, которой принадлежит AY с этим номером.
    fn tuning(&self, number: usize) -> Tuning {
        let mut first = 0;
        for track in &self.tracks {
            if let Chips::Ay(count) = track.chips {
                first += count;
                if number < first {
                    return track.tuning;
                }
            }
        }
        SPECTRUM
    }
    /// Рассказать карте всё, что стоит в регистрах: мы пришли в середину песни.
    fn tell(&self, out: &mut Out) {
        for (number, regs) in self.regs.ay.iter().enumerate() {
            (0..14).for_each(|register| self.give(out, Chip::Ay(number), register, regs[usize::from(register)]));
        }
        for (number, fm) in self.regs.fm.iter().enumerate() {
            let mut put = |register: u8, value: u8| out.chip(SOUND_FM0 + number as u32, register, value);
            (0..3).for_each(|voice| put(0x28, voice));
            put(0x27, fm.regs[0x27]);
            for register in (0x30..=0x9E).chain(0xB0..=0xB2).filter(|register| register & 3 != 3) {
                put(register, fm.regs[usize::from(register)]);
            }
            // Высота — двумя записями: сначала старшая половина.
            for low in (0xA0..=0xA2).chain(0xA8..=0xAA) {
                put(low + 4, fm.regs[usize::from(low + 4)]);
                put(low, fm.regs[usize::from(low)]);
            }
            (0..3).for_each(|voice| put(0x28, voice | fm.keys[usize::from(voice)] << 4));
        }
    }
}
/// Для чего написана песня.
fn name(ay: usize, fm: usize) -> String {
    match (ay, fm) {
        (1, 0) => "AY-3-8910".into(),
        (2, 0) => "TurboSound: 2 × AY".into(),
        (0, 2) => "TurboSound FM: 2 × YM2203".into(),
        (_, 0) => format!("{ay} × AY"),
        (0, _) => format!("{fm} × YM2203"),
        _ => format!("{ay} × AY + {fm} × YM2203"),
    }
}

impl Tune for Music {
    fn song(&self) -> Song {
        self.song.clone()
    }
    /// Один тик песни.
    fn more(&mut self, _source: &mut Source, out: &mut Out) -> Result<bool> {
        if self.now >= self.total {
            return Ok(false);
        }
        if core::mem::take(&mut self.news) {
            self.tell(out);
        }
        let time = self.tick();
        self.regs.levels(&mut self.levels);
        if self.song.voices as usize > self.levels.len() {
            let beeps = self.tracks.iter().filter_map(Track::later).any(|later| later.beeps.len() > 1);
            self.levels.push(if beeps { 192 } else { 0 });
        }
        out.levels(&self.levels);
        if let Some(quiet) = &mut self.quiet {
            *quiet = if self.levels.iter().all(|&level| level == 0) { *quiet + time } else { 0 };
            if *quiet > SILENCE * self.units {
                self.now = self.total;
                return Ok(false);
            }
        }
        if self.board.is_some() {
            self.play(time);
            out.float(self.sound.as_flattened());
        } else {
            for &(chip, register, value) in &self.writes {
                self.give(out, chip, register, value);
            }
            for &(_, register, value) in self.tracks.iter().filter_map(Track::later).flat_map(|later| &later.puts) {
                self.give(out, Chip::Ay(0), register, value);
            }
            out.wait(time);
        }
        self.now += time;
        Ok(true)
    }
    fn even(&mut self, on: bool) {
        if let Some(board) = &mut self.board {
            board.even(on);
        }
    }
    fn turn(&mut self, source: &mut Source, number: u32) -> Result {
        *self = start(self.order.clone(), source, Some(number))?;
        Ok(())
    }
    fn seek(&mut self, _source: &mut Source, ms: u32) -> Result<u32> {
        // Проигрыватели умеют только вперёд: начинаем сначала или с метки и идём молча. Последние три тика — со звуком, хоть его и никто не
        // услышит: огибающие нот успеют дойти до своего места.
        let goal = (u64::from(ms) * u64::from(self.units) / 1000) as u32;
        let goal = goal.min(self.total);
        self.back(goal);
        self.quiet = self.quiet.map(|_| 0);
        while self.now < goal {
            let time = self.tick();
            if goal - self.now <= 3 * time {
                self.play(time);
            } else if let Some(board) = &mut self.board {
                for &(_, register, value) in self.tracks.iter().filter_map(Track::later).flat_map(|later| &later.puts) {
                    board.set(Chip::Ay(0), register, value);
                }
            }
            self.now += time;
        }
        self.news = self.board.is_none();
        Ok((u64::from(self.now) * 1000 / u64::from(self.units)) as u32)
    }
}
