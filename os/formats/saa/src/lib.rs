//! Модуль формата «Музыка SAA1099» (`abi/codec.h`). Программа без единого права: байты файла ей выдаёт служба formats, звук она отдаёт ей же. Связь
//! со службой — в `os::codec`.
//!
//! SAA1099 — микросхема Philips: шесть голосов и настоящее стерео. Она звучала в SAM Coupé, а в Evo её добавляет карта. Песня для неё — не звук, а
//! программа: пятьдесят раз в секунду в регистры микросхемы пишут новые числа. Путь от файла до звука:
//!   `etracker` — проигрыватель редактора E-Tracker: из узоров, образцов и орнаментов — регистры;
//!   `chip`     — сама микросхема: из регистров — звук.
//! Если в Evo стоит настоящая SAA1099, вторая часть не нужна: записи в регистры уходят ей.
//!
//! ЛИЦЕНЗИЯ. Разбор песен взят из ZXTune, а это LGPL версии 3, поэтому весь модуль — под GPL версии 3 (файл LICENSE рядом). Он — отдельная
//! программа, остальной ОС это не касается.
#![no_std]

#[path = "../../common/loud.rs"]
mod loud;
#[path = "../../common/smooth.rs"]
mod smooth;

mod chip;
mod etracker;

use chip::Saa;
use etracker::{Player, Tick};
use loud::{Limiter, Meter};
use os::{
    Error, Result,
    abi::*,
    alloc::vec::Vec,
    codec::{Job, Out, Song, Source, Tune},
};
use smooth::{EDGE, Smooth};

os::program!(main);

fn main() -> Result {
    os::codec::sounds(open)
}

/// Тиков в секунде: столько раз в секунду у SAM Coupé обновляется экран.
const TICKS: u32 = 50;
/// Регистр, который включает звук.
const SWITCH: u8 = 28;

/// Микросхема, если играть не карте.
struct Board {
    chip: Saa,
    smooth: Smooth,
    limiter: Limiter,
    rate: u32,
}
impl Board {
    fn new(rate: u32, gain: f32) -> Board {
        let mut limiter = Limiter::new(rate);
        limiter.gain(gain);
        let mut board = Board { chip: Saa::new(rate), smooth: Smooth::steps(EDGE), limiter, rate };
        board.reset();
        board
    }
    fn reset(&mut self) {
        self.chip = Saa::new(self.rate);
        self.chip.set(SWITCH, 1);
        self.limiter.reset();
    }
    /// Звук тика номер `tick`.
    fn play(&mut self, tick: u32, sound: &mut Vec<[f32; 2]>) {
        let frame = |tick: u32| (u64::from(tick) * u64::from(self.rate) / u64::from(TICKS)) as usize;
        sound.clear();
        sound.resize(frame(tick + 1) - frame(tick), [0.0; 2]);
        self.chip.play(&self.smooth, sound);
        self.limiter.play(sound);
    }
}

struct Music {
    tune: etracker::Tune,
    player: Player,
    now: u32,
    /// Последняя команда каждой из огибающих.
    envelopes: [Option<u8>; 2],
    /// Что карта знает о регистрах: повторять ей то же самое незачем. `None` — ещё ничего.
    told: [Option<u8>; 23],
    board: Option<Board>,
    song: Song,
    sound: Vec<[f32; 2]>,
}

fn open(job: &Job, source: &mut Source) -> Result<Music> {
    source.seek(0);
    let tune = etracker::Tune::read(&source.rest(1 << 16)?).ok_or(Error::BAD_VALUE)?;
    let mut song = Song {
        length: tune.ticks * 1000 / TICKS,
        again: tune.again * 1000 / TICKS,
        cards: EVO_CARD_SAA,
        voices: 6,
        instruments: tune.instruments,
        chip: "SAA1099".into(),
        ..Song::default()
    };
    let mut board = None;
    if job.cards() & EVO_CARD_SAA != 0 {
        (song.rate, song.step) = (TICKS, 1); // сыграет карта: отдаём записи
    } else {
        (song.rate, song.sample, song.leveled) = (job.rate(), AUDIO_F32, true);
        if !job.only_about() {
            board = Some(Board::new(job.rate(), gain(&tune)));
        }
    }
    Ok(Music { tune, player: Player::new(), now: 0, envelopes: [None; 2], told: [None; 23], board, song, sound: Vec::new() })
}

/// Пробежать песню молча и решить, на сколько её усилить.
fn gain(tune: &etracker::Tune) -> f32 {
    /// Ухо слышит высокие звуки громче, чем говорит их мощность, а у прямоугольных волн верхов много: +1,9 дБ, то есть в 1,549 раза.
    const HIGHS: f32 = 1.549;
    let (mut player, mut meter, mut shapes) = (Player::new(), Meter::new(TICKS), [0; 2]);
    while let Some(tick) = player.tick(tune) {
        let regs = &tick.registers;
        for (shape, new) in shapes.iter_mut().zip(tick.envelopes) {
            *shape = new.unwrap_or(*shape);
        }
        let (mut power, mut peaks) = (0.0, [0.0; 2]);
        for voice in 0..6 {
            // Волна прыгает между нулём и уровнем: действующее значение — половина. Гудок вместе с шумом чуть тише.
            let mut wave = match regs[20] >> voice & 1 | (regs[21] >> voice & 1) << 1 {
                0 => continue, // ни гудка, ни шума
                3 => 0.415,
                _ => 0.5,
            };
            if voice % 3 == 2 && shapes[voice / 3] & 0x80 != 0 {
                wave *= 0.5; // огибающая ходит между нулём и единицей
            }
            for (side, peak) in peaks.iter_mut().enumerate() {
                let level = f32::from(regs[voice] >> (4 * side) & 15) / (6 * 15) as f32;
                power += level * level * wave * wave * HIGHS;
                *peak += level * 0.8;
            }
        }
        meter.add(power, peaks[0].max(peaks[1]), 1);
    }
    meter.gain()
}

impl Music {
    fn tick(&mut self) -> Option<Tick> {
        let tick = self.player.tick(&self.tune)?;
        for (now, new) in self.envelopes.iter_mut().zip(tick.envelopes) {
            *now = new.or(*now);
        }
        if let Some(board) = &mut self.board {
            for (register, value) in writes(&tick) {
                board.chip.set(register, value);
            }
        }
        Some(tick)
    }
}
/// Записи тика по порядку. Регистров 6, 7, 14, 15 и 19 у микросхемы нет.
fn writes(tick: &Tick) -> impl Iterator<Item = (u8, u8)> {
    let plain =
        tick.registers.iter().enumerate().map(|(register, value)| (register as u8, *value)).filter(|(register, _)| !matches!(register, 6 | 7 | 14 | 15 | 19));
    plain.chain(tick.envelopes.iter().enumerate().filter_map(|(number, value)| Some((24 + number as u8, (*value)?))))
}

impl Tune for Music {
    fn song(&self) -> Song {
        self.song.clone()
    }
    /// Один тик песни.
    fn more(&mut self, _source: &mut Source, out: &mut Out) -> Result<bool> {
        let before = self.envelopes;
        let Some(tick) = self.tick() else { return Ok(false) };
        out.levels(&core::array::from_fn::<u8, 6, _>(|voice| {
            let loud = tick.registers[voice];
            (loud & 15).max(loud >> 4) * 17
        }));
        if let Some(board) = &mut self.board {
            board.play(self.now, &mut self.sound);
            out.float(self.sound.as_flattened());
        } else {
            // Пришли в середину песни — карта ещё не знает и об огибающих.
            if self.told[0].is_none() {
                for (number, shape) in before.iter().enumerate() {
                    if let Some(shape) = shape.filter(|_| tick.envelopes[number].is_none()) {
                        out.chip(SOUND_SAA, 24 + number as u8, shape);
                    }
                }
            }
            for (register, value) in writes(&tick) {
                if let Some(told) = self.told.get_mut(usize::from(register))
                    && told.replace(value) == Some(value)
                {
                    continue;
                }
                out.chip(SOUND_SAA, register, value);
            }
            out.wait(1);
        }
        self.now += 1;
        Ok(true)
    }
    fn even(&mut self, on: bool) {
        if let Some(board) = &mut self.board {
            board.limiter.even(on);
        }
    }
    fn seek(&mut self, _source: &mut Source, ms: u32) -> Result<u32> {
        // Проигрыватель умеет только вперёд: начинаем сначала и идём молча. Последние три тика — со звуком, хоть его никто и не услышит:
        // огибающие и шум успеют дойти до своего места.
        let goal = ((u64::from(ms) * u64::from(TICKS) / 1000) as u32).min(self.tune.ticks);
        (self.player, self.now) = (Player::new(), 0);
        (self.envelopes, self.told) = ([None; 2], [None; 23]);
        if let Some(board) = &mut self.board {
            board.reset();
        }
        while self.now < goal && self.tick().is_some() {
            if let Some(board) = self.board.as_mut().filter(|_| goal - self.now <= 3) {
                board.play(self.now, &mut self.sound);
            }
            self.now += 1;
        }
        Ok(self.now * 1000 / TICKS)
    }
}
