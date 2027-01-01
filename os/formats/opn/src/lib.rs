//! Модуль формата «Музыка японских компьютеров» (`abi/codec.h`). Программа без единого права: байты файла ей выдаёт служба formats, звук
//! она отдаёт ей же. Связь со службой — в `os::codec`.
//!
//! На NEC PC-88 и PC-98 звучали микросхемы Yamaha OPN: YM2203 (три голоса частотной модуляции и три гудка) и YM2608 (шесть голосов, три
//! гудка, шесть барабанов и записанный звук). Файл S98 — не ноты и не звук, а запись того, что игра писала в их регистры и сколько
//! ждала. Путь от файла до звука:
//!   `s98`    — файл: какие микросхемы, что дальше, подписи;
//!   `chips`  — звуковая плата; голоса и гудки — общий код `opn` и `psg`, записанный звук — `adpcm`;
//!   `drums`  — барабаны YM2608;
//!   `sketch` — что звучит и насколько громко, без самого звука: для столбиков и для выравнивания громкости.
//!
//! ЛИЦЕНЗИЯ. Арифметика микросхем — из библиотеки ymfm Аарона Джайлса (BSD-3-Clause): файл LICENSE.ymfm рядом. Гудки — из AYumi Петра
//! Советова (MIT).
#![no_std]

#[path = "../../common/adpcm.rs"]
mod adpcm;
#[path = "../../common/loud.rs"]
mod loud;
#[path = "../../common/opn.rs"]
mod opn;
#[path = "../../common/psg.rs"]
mod psg;
#[path = "../../common/smooth.rs"]
mod smooth;
#[path = "../../common/yamaha.rs"]
mod yamaha;

mod chips;
mod drums;
mod s98;
mod sketch;

use chips::{Board, names};
use loud::Meter;
use os::{
    Error, Result,
    abi::*,
    alloc::vec::Vec,
    codec::{Job, Out, Song, Source, Tune},
};
use s98::{Score, Step};
use sketch::Sketch;

os::program!(main);

fn main() -> Result {
    os::codec::sounds(open)
}

/// Больше таких файлов не бывает.
const LIMIT: u64 = 16 << 20;
/// И дольше стольких секунд песен не бывает.
const LONGEST: u64 = 3 * 3600;
/// Песня, которая повторяется, играет с места повтора ещё столько секунд и плавно стихает.
const FADE: u64 = 8;
/// А у той, что не повторяется, последние ноты отзвучат не дольше этого.
const TAIL: u64 = 2;

struct Music {
    score: Score,
    at: usize,
    /// Единиц времени до следующей команды.
    wait: u64,
    now: u64,
    /// Команды кончились, и повторять песню не с чего.
    over: bool,
    /// Где кончаются команды и где — сама песня.
    total: u64,
    end: u64,
    /// Единиц времени в одном куске звука: около сотой доли секунды.
    grid: u64,
    sketches: Vec<Sketch>,
    /// Голоса, которые в песне звучат: по числу на микросхему.
    used: Vec<u32>,
    /// Кусков подряд, когда после конца команд ничего не слышно.
    quiet: u32,
    board: Option<Board>,
    song: Song,
    sound: Vec<[f32; 2]>,
}

fn open(job: &Job, source: &mut Source) -> Result<Music> {
    source.seek(0);
    let score = s98::read(source.rest(LIMIT)?).ok_or(Error::BAD_VALUE)?;
    if score.parts.is_empty() {
        return Err(Error::NO_OPERATION); // таких микросхем мы не знаем
    }
    let song = Song {
        rate: job.rate(),
        sample: AUDIO_F32,
        leveled: true,
        chip: names(&score.parts),
        title: score.title.clone(),
        artist: score.artist.clone(),
        album: score.album.clone(),
        year: score.year.clone(),
        ..Song::default()
    };
    let mut music = Music {
        at: score.start,
        wait: 0,
        now: 0,
        over: false,
        total: 0,
        end: u64::MAX,
        grid: (score.units / 100).max(1),
        sketches: score.parts.iter().map(Sketch::new).collect(),
        used: Vec::new(),
        quiet: 0,
        board: None,
        song,
        sound: Vec::new(),
        score,
    };
    let gain = music.scan();
    if music.total == 0 {
        return Err(Error::BAD_VALUE); // одни записи и ни одного ожидания: играть нечего
    }
    if !job.only_about() {
        let mut board = Board::new(&music.score.parts, job.rate())?;
        board.gain(gain);
        music.board = Some(board);
    }
    Ok(music)
}

impl Music {
    fn restart(&mut self) {
        (self.at, self.wait, self.now, self.over, self.quiet) = (self.score.start, 0, 0, false, 0);
        self.sketches = self.score.parts.iter().map(Sketch::new).collect();
        if let Some(board) = &mut self.board {
            board.reset();
        }
    }
    /// Пробежать песню молча: сколько она идёт, откуда повторяется. Ответ — на сколько её усилить.
    fn scan(&mut self) -> f32 {
        let again = self.score.again.take(); // пробегаем один раз
        let (mut again_at, mut next) = (None, 0);
        let mut meter = Meter::new((self.score.units / self.grid) as u32);
        while !self.over && self.now < self.score.units * LONGEST {
            if self.wait == 0 {
                if Some(self.at) == again {
                    again_at.get_or_insert(self.now);
                }
                self.command();
                continue;
            }
            self.now += core::mem::take(&mut self.wait);
            // Меряем раз в сотую долю секунды, сколько бы ни длилось ожидание.
            let steps = self.now / self.grid;
            if steps > next {
                let sum = self
                    .sketches
                    .iter()
                    .map(Sketch::power)
                    .fold((0.0, [0.0; 2]), |(power, peaks), one| (power + one.0, [peaks[0] + one.1[0], peaks[1] + one.1[1]]));
                meter.add(sum.0, sum.1[0].max(sum.1[1]), (steps - next) as u32);
                next = steps;
            }
        }
        self.total = self.now;
        // Повтор короче десятой доли секунды — ошибка в файле.
        let again_at = again_at.filter(|at| self.total - at >= self.score.units / 10);
        self.score.again = again.filter(|_| again_at.is_some());
        self.end = self.total + self.score.units * if again_at.is_some() { FADE } else { TAIL };
        self.used = self.sketches.iter().map(|sketch| sketch.used).collect();
        self.song.voices = self.used.iter().map(|used| used.count_ones()).sum::<u32>().min(MUSIC_VOICES) as u8;
        self.song.length = self.ms(if again_at.is_some() { self.end } else { self.total });
        self.song.again = again_at.map_or(0, |at| self.ms(at));
        self.restart();
        meter.gain()
    }
    fn ms(&self, time: u64) -> u32 {
        (time * 1000 / self.score.units) as u32
    }
    /// Выполнить следующую команду песни.
    fn command(&mut self) {
        match self.score.next(&mut self.at) {
            Step::Wait(time) => self.wait = time,
            Step::Write(chip, second, register, value) => {
                self.sketches[chip].set(second, register, value);
                if let Some(board) = &mut self.board {
                    board.set(chip, second, register, value);
                }
            }
            Step::Nothing => {}
            Step::End => match self.score.again {
                Some(at) => self.at = at,
                None => self.over = true,
            },
        }
    }
    /// Во сколько раз песня в этот миг тише, чем была: в конце она стихает.
    fn part(&self, now: u64) -> f32 {
        let last = self.score.again.is_some() && now > self.total;
        if last { self.end.saturating_sub(now) as f32 / (self.end - self.total) as f32 } else { 1.0 }
    }
    /// Сыграть один кусок звука или до `goal`: что раньше.
    fn play(&mut self, goal: u64) {
        let (from, goal) = (self.now, goal.min(self.now + self.grid));
        self.sound.clear();
        while self.now < goal {
            if self.wait == 0 && !self.over {
                self.command();
                continue;
            }
            let time = if self.over { goal - self.now } else { self.wait.min(goal - self.now) };
            if let Some(board) = &mut self.board {
                let frame = |at: u64| (at * u64::from(board.rate) / self.score.units) as usize;
                let (start, count) = (self.sound.len(), frame(self.now + time) - frame(self.now));
                self.sound.resize(start + count, [0.0; 2]);
                board.play(&mut self.sound[start..]);
            }
            self.now += time;
            self.wait = self.wait.saturating_sub(time);
        }
        let (was, now) = (self.part(from), self.part(goal));
        if let Some(board) = &mut self.board {
            board.finish(&mut self.sound);
        }
        if now < 1.0 {
            let step = (now - was) / self.sound.len().max(1) as f32;
            self.sound.iter_mut().enumerate().for_each(|(i, sides)| *sides = sides.map(|side| side * (was + step * i as f32)));
        }
        let silent = self.sound.iter().flatten().all(|side| side.abs() < 1e-4);
        self.quiet = if silent && self.over { self.quiet + 1 } else { 0 };
    }
}

impl Tune for Music {
    fn song(&self) -> Song {
        self.song.clone()
    }
    fn more(&mut self, _source: &mut Source, out: &mut Out) -> Result<bool> {
        if self.now >= self.end || self.quiet > 5 {
            return Ok(false);
        }
        self.play(self.end);
        let levels: Vec<u8> = self.sketches.iter_mut().zip(&self.used).flat_map(|(sketch, &used)| sketch.levels(used)).collect();
        out.levels(&levels);
        out.float(self.sound.as_flattened());
        Ok(true)
    }
    fn even(&mut self, on: bool) {
        if let Some(board) = &mut self.board {
            board.even(on);
        }
    }
    fn seek(&mut self, _source: &mut Source, ms: u32) -> Result<u32> {
        // Регистры зависят от всего, что было раньше, поэтому идём с самого начала. Звук при этом не нужен, кроме последней секунды:
        // за неё ноты успеют набрать громкость и стихнуть.
        let goal = (u64::from(ms) * self.score.units / 1000).min(self.end);
        let near = goal.saturating_sub(self.score.units);
        self.restart();
        while self.now < near && !self.over {
            if self.wait == 0 {
                self.command();
            } else {
                let time = self.wait.min(near - self.now);
                (self.now, self.wait) = (self.now + time, self.wait - time);
            }
        }
        while self.now < goal {
            self.play(goal);
        }
        Ok(self.ms(self.now))
    }
}
