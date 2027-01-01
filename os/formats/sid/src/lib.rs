//! Модуль формата «Музыка Commodore 64» (`abi/codec.h`). Программа без единого права: байты файла ей выдаёт служба formats, звук она отдаёт
//! ей же. Весь разговор со службой — в `os::codec`.
//!
//! В файле SID нет ни нот, ни звука: там программа для Commodore 64. Поэтому модуль — маленький C64:
//!   `file` — заголовок файла: имя, автор, сколько песен и какие микросхемы нужны;
//!   `cpu`  — процессор 6510; `c64` — память, таймеры и прерывания вокруг него;
//!   `chip` — микросхема SID: из регистров — звук; `digi` — записанный звук старых сборников.
//!
//! СКОЛЬКО ИДЁТ ПЕСНЯ, в файле не сказано, и программа этого не знает: почти все играют без конца. Длины собрали люди — в коллекции HVSC
//! лежит их список по отпечаткам файлов, и здесь он рядом с модулем: `lengths.bin` (делает его `tools/sid_lengths.py`). Чего в списке нет,
//! играет три минуты.
//!
//! ПЕРЕМОТКА. Попасть в середину песни можно, только сыграв её с начала, хоть и молча. Чтобы не ждать, по дороге оставляем метки — копии всей
//! машины — и начинаем с ближайшей.
#![no_std]

#[path = "../../common/loud.rs"]
mod loud;
#[path = "../../common/md5.rs"]
mod md5;

mod c64;
mod chip;
mod cpu;
mod digi;
mod file;

use c64::Machine;
use file::File;
use loud::{Limiter, Meter};
use os::{
    Error, Result,
    abi::AUDIO_F32,
    alloc::{format, string::String, vec::Vec},
    codec::{Job, Out, Song, Source, Tune, room},
};

os::program!(main);

fn main() -> Result {
    os::codec::sounds(open)
}

/// Секунд в песне, о которой ничего не известно.
const USUAL: u32 = 180;
/// Если её длина неизвестна, а она столько секунд молчит, — это конец.
const SILENCE: u32 = 5;
/// За столько мс до конца песня стихает.
const FADE: u32 = 1000;
/// По стольким первым секундам решаем, на сколько усилить песню.
const LISTEN: u32 = 60;
/// Столько набросков громкости в секунде.
const SKETCHES: u32 = 50;
/// Сколько секунд между метками сначала и сколько меток храним. Кончилось место — оставляем каждую вторую и дальше ставим их вдвое реже.
const BETWEEN: u32 = 10;
const MARKS: usize = 32;
/// Сколько памяти занимает одна метка — вся машина целиком.
const MARK: usize = 112 << 10;

struct Music {
    file: File,
    rate: u32,
    /// Длина каждой песни файла, с: сколько нашлось в списке.
    lengths: Vec<u16>,
    /// Длины нынешней песни в списке нет.
    guess: bool,
    song: Song,
    play: Option<Play>,
    sound: Vec<[f32; 2]>,
}

/// Песня, которую играем.
struct Play {
    machine: Machine,
    /// Сколько отсчётов прошли.
    now: u32,
    /// Метки: которая — через столько же раз по `between` отсчётов от начала.
    marks: Vec<Machine>,
    between: u32,
    limiter: Limiter,
    /// Постоянная составляющая: в C64 её убирает конденсатор на выходе.
    still: [f32; 2],
    /// Сколько отсчётов подряд ничего не слышно.
    quiet: u32,
}

fn open(job: &Job, source: &mut Source) -> Result<Music> {
    source.seek(0);
    let data = source.rest(1 << 17)?;
    let print = md5::md5(&data);
    let file = File::read(data).ok_or(Error::BAD_VALUE)?;
    let song = Song {
        rate: job.rate(),
        sample: AUDIO_F32,
        leveled: true,
        songs: file.songs,
        voices: file.chips.len() as u8 * 3,
        chip: chip_names(&file),
        title: file.title.clone(),
        artist: file.author.clone(),
        album: file.released.clone(),
        year: file.year.clone(),
        ..Song::default()
    };
    let lengths = lengths(source, print).unwrap_or_default();
    let mut music = Music { file, rate: job.rate(), lengths, guess: false, song, play: None, sound: Vec::new() };
    let number = job.number().unwrap_or(music.file.first.into());
    music.choose(number)?;
    if !job.only_about() {
        music.play = Some(music.start()?);
    }
    Ok(music)
}

/// «8580», «2×6581», «6581 + 8580».
fn chip_names(file: &File) -> String {
    let old = file.chips.iter().filter(|chip| chip.old).count();
    let some = |count: usize, name: &str| match count {
        0 => String::new(),
        1 => name.into(),
        _ => format!("{count}×{name}"),
    };
    let (old, new) = (some(old, "6581"), some(file.chips.len() - old, "8580"));
    if old.is_empty() || new.is_empty() { old + &new } else { old + " + " + &new }
}

/// Найти в списке длины песен этого файла. `None` — файла в списке нет или нет самого списка.
///
/// Список разбит на 4096 корзин по первым двенадцати битам отпечатка: в начале стоят места корзин, и читать приходится одну. Запись — ещё пять
/// байтов отпечатка, сколько песен и длина каждой в секундах.
fn lengths(source: &Source, print: [u8; 16]) -> Option<Vec<u16>> {
    const HEAD: u64 = 12;
    let mut list = source.own("lengths.bin").ok()?;
    let mut head = [0; HEAD as usize];
    list.exact(&mut head).ok()?;
    if !head.starts_with(b"SIDL\x01") {
        return None;
    }
    let basket = u64::from(print[0]) << 4 | u64::from(print[1]) >> 4;
    let mut places = [0; 8];
    list.seek(HEAD + basket * 4);
    list.exact(&mut places).ok()?;
    let [from, to] = [0, 4].map(|at| u32::from_le_bytes([places[at], places[at + 1], places[at + 2], places[at + 3]]));
    list.seek(from.into());
    let mut records = room(to.checked_sub(from)?.min(1 << 16) as usize).ok()?;
    list.exact(&mut records).ok()?;
    let mut rest = &records[..];
    loop {
        let (key, songs) = (rest.get(..5)?, usize::from(*rest.get(5)?));
        let songs = if songs == 0 { 256 } else { songs };
        let times = rest.get(6..6 + songs * 2)?;
        if key == &print[2..7] {
            return Some(times.chunks_exact(2).map(|time| u16::from_le_bytes([time[0], time[1]])).collect());
        }
        rest = &rest[6 + songs * 2..];
    }
}

impl Music {
    /// Взять песню с этим номером.
    fn choose(&mut self, number: u32) -> Result {
        if number >= self.file.songs.into() {
            return Err(Error::BAD_VALUE);
        }
        let known = self.lengths.get(number as usize).copied().filter(|&seconds| seconds > 0);
        self.guess = known.is_none();
        (self.song.song, self.song.length) = (number as u16, known.map_or(USUAL, u32::from) * 1000);
        Ok(())
    }
    /// Включить машину, послушать начало песни молча и решить, на сколько её усилить.
    fn start(&self) -> Result<Play> {
        let machine = Machine::new(&self.file, self.song.song.into(), self.rate)?;
        os::fits(2 * MARK)?; // первая метка, и ещё одна копия на миг перемотки
        let mut limiter = Limiter::new(self.rate);
        limiter.gain(1.0);
        let mut play = Play { machine, now: 0, marks: Vec::new(), between: BETWEEN * self.rate, limiter, still: [0.0; 2], quiet: 0 };
        let (mut meter, step) = (Meter::new(SKETCHES), self.rate / SKETCHES);
        for _ in 0..LISTEN.min(self.song.length / 1000) * SKETCHES {
            play.go(play.now + step);
            let (power, peak) = play.machine.sketch();
            meter.add(power, peak, 1);
        }
        play.limiter.gain(meter.gain());
        play.back(0);
        Ok(play)
    }
}

impl Play {
    /// Пора ли оставить метку — и до какого отсчёта идти до следующей.
    fn mark(&mut self) -> u32 {
        let count = self.marks.len() as u32;
        if self.now == count * self.between {
            // Меток полно или памяти на новую нет — оставляем каждую вторую. Самая первая остаётся всегда: с неё песню начинают заново.
            if self.marks.len() == MARKS || !self.marks.is_empty() && os::fits(MARK).is_err() {
                let mut number = 0;
                self.marks.retain(|_| {
                    number += 1;
                    number % 2 == 1
                });
                self.between *= 2;
                return self.mark();
            }
            self.marks.push(self.machine.clone());
        }
        (self.now / self.between + 1) * self.between
    }
    /// Пройти молча до этого отсчёта.
    fn go(&mut self, to: u32) {
        while self.now < to {
            let end = self.mark().min(to);
            while self.now < end {
                self.now += self.machine.skip(end - self.now);
            }
        }
    }
    /// Вернуться к ближайшей метке не дальше этого отсчёта — или остаться, если отсюда ближе.
    fn back(&mut self, to: u32) {
        let number = (to / self.between).min((self.marks.len() as u32).saturating_sub(1));
        let place = number * self.between;
        if (self.now > to || self.now < place) && (number as usize) < self.marks.len() {
            if os::fits(MARK).is_err() {
                self.marks.truncate(number as usize + 1); // дальние метки поставим снова, когда до них дойдём
            }
            (self.machine, self.now) = (self.marks[number as usize].clone(), place);
        }
    }
}

impl Tune for Music {
    fn song(&self) -> Song {
        self.song.clone()
    }
    fn more(&mut self, _source: &mut Source, out: &mut Out) -> Result<bool> {
        let Some(play) = &mut self.play else { return Ok(false) };
        let samples = |ms: u32| (u64::from(ms) * u64::from(self.rate) / 1000) as u32;
        let (end, fade) = (samples(self.song.length), samples(FADE) as f32);
        let stop = play.mark().min(play.now + self.rate / 100).min(end);
        /// Доля, на которую постоянная составляющая сдвигается за отсчёт: отсекаем всё ниже 5 Гц.
        const CUT: f32 = 5.0 * core::f32::consts::TAU;
        let slow = CUT / self.rate as f32;
        self.sound.clear();
        while play.now < stop {
            let mut sound = play.machine.sample();
            for (side, still) in sound.iter_mut().zip(&mut play.still) {
                *still += (*side - *still) * slow;
                *side -= *still;
            }
            self.sound.push(sound);
            play.now += 1;
        }
        const HEARD: f32 = 1e-4;
        play.quiet = if self.sound.iter().flatten().any(|side| side.abs() > HEARD) { 0 } else { play.quiet + self.sound.len() as u32 };
        play.limiter.play(&mut self.sound);
        let count = self.sound.len() as u32;
        for (sound, left) in self.sound.iter_mut().zip((end - stop..end - stop + count).rev()) {
            if (left as f32) < fade {
                *sound = sound.map(|side| side * (left as f32 / fade));
            }
        }
        out.levels(&play.machine.levels().collect::<Vec<u8>>());
        out.float(self.sound.as_flattened());
        Ok(play.now < end && !(self.guess && play.quiet > SILENCE * self.rate))
    }
    fn even(&mut self, on: bool) {
        if let Some(play) = &mut self.play {
            play.limiter.even(on);
        }
    }
    fn seek(&mut self, _source: &mut Source, ms: u32) -> Result<u32> {
        let ms = ms.min(self.song.length);
        let Some(play) = &mut self.play else { return Ok(ms) };
        let to = (u64::from(ms) * u64::from(self.rate) / 1000) as u32;
        play.back(to);
        play.go(to);
        play.limiter.reset();
        play.quiet = 0;
        Ok(ms)
    }
    fn turn(&mut self, _source: &mut Source, number: u32) -> Result {
        self.choose(number)?;
        self.play = Some(self.start()?);
        Ok(())
    }
}
