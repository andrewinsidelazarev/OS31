//! Микросхемы: из записей в регистры — звук.
pub mod beeper;

use crate::{
    loud::Limiter,
    opn::{Fm, Notes},
    psg::{self, Ay, Tuning},
    smooth::{EDGE, Smooth},
    tracks::{Chips, Later, Track},
};
use beeper::Wire;
use os::alloc::{vec, vec::Vec};

/// Частота, на которой YM2203 работает в TurboSound FM, Гц.
const FM_CLOCK: u32 = 3_500_000;

/// Звуковая плата: микросхемы всех дорожек.
pub struct Board {
    ay: Vec<(Ay, f32, Tuning)>,
    fm: Vec<(Fm, [f32; 2])>,
    /// Гудок ZX Spectrum, если песня им пользуется.
    wire: Option<Wire>,
    /// Волны: для скачков AY и для звука FM, который приходит со своей частотой.
    steps: Smooth,
    sound: Smooth,
    pub rate: u32,
    limiter: Limiter,
}
impl Board {
    pub fn new(tracks: &[Track], rate: u32) -> Board {
        // Дорожки звучат поровну, и микросхемы дорожки — тоже.
        let share = 1.0 / tracks.len() as f32;
        let (mut ay, mut fm) = (Vec::new(), Vec::new());
        for track in tracks {
            match track.chips {
                Chips::Ay(count) => (0..count).for_each(|_| ay.push((Ay::new(rate, ay.len(), track.tuning), share / count as f32, track.tuning))),
                // Первая микросхема FM слышна больше слева, вторая — справа.
                Chips::Fm(count) => (0..count)
                    .for_each(|i| fm.push((Fm::new(rate, FM_CLOCK), if i == 0 { [0.75 * share, 0.25 * share] } else { [0.25 * share, 0.75 * share] }))),
            }
        }
        let wire = tracks.iter().any(|track| track.beeper.is_some()).then(|| Wire::new(rate));
        Board { ay, fm, wire, steps: Smooth::steps(EDGE), sound: Smooth::sound(EDGE), rate, limiter: Limiter::new(rate) }
    }
    pub fn reset(&mut self) {
        let rate = self.rate;
        self.ay.iter_mut().enumerate().for_each(|(number, (ay, _, tuning))| *ay = Ay::new(rate, number, *tuning));
        self.fm.iter_mut().for_each(|(fm, _)| *fm = Fm::new(rate, FM_CLOCK));
        self.wire = self.wire.take().map(|_| Wire::new(rate));
        self.limiter.reset();
    }
    pub fn gain(&mut self, gain: f32) {
        self.limiter.gain(gain);
    }
    pub fn even(&mut self, on: bool) {
        self.limiter.even(on);
    }
    pub fn set(&mut self, chip: Chip, register: u8, value: u8) {
        match chip {
            Chip::Ay(number) => self.ay[number].0.set(register, value),
            Chip::Fm(number) => self.fm[number].0.set(register, value),
        }
    }
    /// Следующий кусок звука. `later` — что случится по ходу него, `loud` — насколько громко: в конце песня стихает.
    pub fn play(&mut self, out: &mut [[f32; 2]], later: Option<&Later>, loud: f32) {
        out.fill([0.0; 2]);
        let mut done = 0;
        for &(part, register, value) in later.iter().flat_map(|later| &later.puts) {
            let at = ((part * out.len() as f32) as usize).min(out.len());
            if at > done {
                self.ay.iter_mut().for_each(|(ay, share, _)| ay.play(&self.steps, &mut out[done..at], *share));
                done = at;
            }
            if let Some((ay, ..)) = self.ay.first_mut() {
                ay.set(register, value);
            }
        }
        self.ay.iter_mut().for_each(|(ay, share, _)| ay.play(&self.steps, &mut out[done..], *share));
        self.fm.iter_mut().for_each(|(fm, shares)| fm.play(&self.sound, out, *shares));
        if let Some(wire) = &mut self.wire {
            wire.play(&self.steps, out, later.map_or(&[], |later| &later.beeps));
        }
        self.limiter.play(out);
        if loud < 1.0 {
            out.as_flattened_mut().iter_mut().for_each(|sample| *sample *= loud);
        }
    }
}

/// Микросхема песни: номера у AY и FM свои.
#[derive(Clone, Copy, PartialEq)]
pub enum Chip {
    Ay(usize),
    Fm(usize),
}
/// Что записано в регистры: по этому рисуем столбики и судим о громкости.
#[derive(Clone)]
pub struct Regs {
    pub ay: Vec<[u8; 16]>,
    pub fm: Vec<Notes>,
}
impl Regs {
    pub fn new(tracks: &[Track]) -> Regs {
        let count = |fm: bool| {
            let one = |track: &Track| match track.chips {
                Chips::Ay(count) if !fm => count,
                Chips::Fm(count) if fm => count,
                _ => 0,
            };
            tracks.iter().map(one).sum()
        };
        Regs { ay: vec![[0; 16]; count(false)], fm: vec![Notes::default(); count(true)] }
    }
    pub fn reset(&mut self) {
        self.ay.fill([0; 16]);
        self.fm.fill(Notes::default());
    }
    pub fn set(&mut self, chip: Chip, register: u8, value: u8) {
        match chip {
            Chip::Ay(number) => self.ay[number][usize::from(register & 15)] = value,
            Chip::Fm(number) => self.fm[number].set(false, register, value),
        }
    }
    /// Громкость голосов для столбиков, 0–255.
    pub fn levels(&self, out: &mut Vec<u8>) {
        out.clear();
        out.extend(self.ay.iter().flat_map(|regs| (0..3).map(|voice| psg::level(regs, voice))));
        out.extend(self.fm.iter().flat_map(|fm| (0..3).map(|voice| fm.level(voice))));
    }
}
