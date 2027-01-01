//! Звуковая плата: микросхемы песни вместе.
use crate::{
    adpcm::Adpcm,
    drums::Drums,
    loud::Limiter,
    opn::{Fm, Voices},
    psg::{Ay, LEFT, MIDDLE, RIGHT, Tuning},
    smooth::{EDGE, Flow, Smooth},
};
use os::{
    Result,
    alloc::{boxed::Box, format, string::String, vec::Vec},
    codec::room,
};

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Ay,
    Ym2149,
    /// YM2203: три голоса FM и три гудка.
    Opn,
    /// YM2608: шесть голосов со сторонами и дрожанием, три гудка, барабаны и записанный звук.
    Opna,
}
/// Микросхема песни: какая и сколько тактов в секунду она делает.
#[derive(Clone, Copy)]
pub struct Part {
    pub kind: Kind,
    pub clock: u32,
}
impl Part {
    fn name(&self) -> &'static str {
        match self.kind {
            Kind::Ay => "AY-3-8910",
            Kind::Ym2149 => "YM2149",
            Kind::Opn => "YM2203 (OPN)",
            Kind::Opna => "YM2608 (OPNA)",
        }
    }
    pub fn fm(&self) -> usize {
        match self.kind {
            Kind::Opn => 3,
            Kind::Opna => 6,
            _ => 0,
        }
    }
    /// Гудки: сколько у них тактов в секунду. `divider` — делитель частоты голосов, гудкам он достаётся тоже.
    pub fn tuning(&self, divider: u32) -> Tuning {
        // У самой AY голоса разводят по сторонам, а в японских компьютерах гудки стоят посередине.
        let (clock, sides) = match self.kind {
            Kind::Ay | Kind::Ym2149 => (self.clock, [LEFT, MIDDLE, RIGHT]),
            Kind::Opn => (self.clock * 3 / divider, [MIDDLE; 3]),
            Kind::Opna => (self.clock * 3 / 2 / divider, [MIDDLE; 3]),
        };
        Tuning { clock, ym: self.kind != Kind::Ay, sides }
    }
    /// Насколько гудки громче или тише голосов. На плате PC-98 их сводит внешняя схема; доля подобрана по песням, сыгранным zxtune.
    pub fn share(&self) -> f32 {
        if self.fm() == 0 { 1.0 } else { 0.42 }
    }
}
/// «YM2608 (OPNA)», «2 × YM2203 (OPN)».
pub fn names(parts: &[Part]) -> String {
    let mut names: Vec<(&str, usize)> = Vec::new();
    for name in parts.iter().map(Part::name) {
        match names.iter_mut().find(|(other, _)| *other == name) {
            Some((_, count)) => *count += 1,
            None => names.push((name, 1)),
        }
    }
    let names: Vec<String> = names.into_iter().map(|(name, count)| if count > 1 { format!("{count} × {name}") } else { name.into() }).collect();
    names.join(" + ")
}

/// YM2608 без гудков.
struct Opna {
    voices: Voices<6>,
    drums: Drums,
    adpcm: Adpcm,
    /// Слышен ли записанный звук слева и справа.
    sides: [bool; 2],
    flow: Flow<2>,
}
impl Opna {
    fn new(rate: u32, memory: Vec<u8>) -> Opna {
        Opna { voices: Voices::new(), drums: Drums::new(), adpcm: Adpcm::new(memory), sides: [false; 2], flow: Flow::new(rate) }
    }
    fn set(&mut self, second: bool, register: u8, value: u8) {
        match register {
            0x10..=0x1F if !second => self.drums.set(register - 0x10, value),
            0x00..=0x0F if second => {
                if register == 1 {
                    self.sides = [value & 0x80 != 0, value & 0x40 != 0];
                }
                self.adpcm.set(register, value);
            }
            0x20.. => self.voices.set(second, register, value),
            _ => {}
        }
    }
    fn play(&mut self, smooth: &Smooth, clock: u32, out: &mut [[f32; 2]]) {
        let need = self.flow.need(clock, self.voices.divider * 24, out.len());
        self.voices.run(need);
        let Opna { voices, drums, adpcm, sides, flow } = self;
        let sounds = voices.middle.iter().zip(&voices.left).zip(&voices.right);
        flow.feed(sounds.map(|((middle, left), right)| {
            // Голоса у этой микросхемы вдвое тише остальных её частей.
            let (drums, voice) = (drums.next(), adpcm.next() >> 9);
            [0, 1].map(|side| {
                let fm = middle + [left, right][side];
                let rest = drums[side] + if sides[side] { voice } else { 0 };
                (fm + 2 * rest) as f32 * (1.0 / 32768.0)
            })
        }));
        flow.play(smooth, |at, [left, right]| {
            out[at][0] += left;
            out[at][1] += right;
        });
    }
}

enum Voice {
    None,
    Three(Fm),
    Six(Box<Opna>),
}
struct Chip {
    part: Part,
    beeps: Ay,
    voice: Voice,
    divider: u32,
    smooth: Smooth,
}
impl Chip {
    fn new(part: Part, rate: u32, number: usize, memory: Vec<u8>) -> Chip {
        // Выше половины нашей частоты звук не пускаем, даже если микросхема делает отсчёты чаще нас.
        let own = part.clock / if part.kind == Kind::Opna { 144 } else { 72 };
        let voice = match part.kind {
            Kind::Opn => Voice::Three(Fm::new(rate, part.clock)),
            Kind::Opna => Voice::Six(Box::new(Opna::new(rate, memory))),
            _ => Voice::None,
        };
        Chip { part, beeps: Ay::new(rate, number, part.tuning(6)), voice, divider: 6, smooth: Smooth::sound(EDGE * (rate as f32 / own as f32).min(1.0)) }
    }
}
pub struct Board {
    chips: Vec<Chip>,
    steps: Smooth,
    limiter: Limiter,
    pub rate: u32,
}
impl Board {
    /// `rate` — сколько отсчётов в секунду нужно нам.
    pub fn new(parts: &[Part], rate: u32) -> Result<Board> {
        let mut chips = Vec::new();
        for (number, &part) in parts.iter().enumerate() {
            let memory = room(if part.kind == Kind::Opna { 0x4_0000 } else { 0 })?;
            chips.push(Chip::new(part, rate, number, memory));
        }
        Ok(Board { chips, steps: Smooth::steps(EDGE), limiter: Limiter::new(rate), rate })
    }
    pub fn gain(&mut self, gain: f32) {
        self.limiter.gain(gain);
    }
    pub fn even(&mut self, on: bool) {
        self.limiter.even(on);
    }
    /// Всё как после включения.
    pub fn reset(&mut self) {
        for (number, chip) in self.chips.iter_mut().enumerate() {
            let mut memory = match &mut chip.voice {
                Voice::Six(opna) => core::mem::take(&mut opna.adpcm.memory),
                _ => Vec::new(),
            };
            memory.fill(0);
            *chip = Chip::new(chip.part, self.rate, number, memory);
        }
        self.limiter.reset();
    }
    pub fn set(&mut self, chip: usize, second: bool, register: u8, value: u8) {
        let chip = &mut self.chips[chip];
        if !second && register < 0x10 {
            chip.beeps.set(register, value);
            return;
        }
        let divider = match &mut chip.voice {
            Voice::None => return,
            Voice::Three(fm) => {
                fm.set(register, value);
                fm.divider()
            }
            Voice::Six(opna) => {
                opna.set(second, register, value);
                opna.voices.divider
            }
        };
        if divider != chip.divider {
            chip.divider = divider;
            chip.beeps.tune(chip.part.tuning(divider));
        }
    }
    /// Следующий кусок звука — прибавить к `out`.
    pub fn play(&mut self, out: &mut [[f32; 2]]) {
        for chip in &mut self.chips {
            chip.beeps.play(&self.steps, out, chip.part.share());
            match &mut chip.voice {
                Voice::None => {}
                Voice::Three(fm) => fm.play(&chip.smooth, out, [1.0; 2]),
                Voice::Six(opna) => opna.play(&chip.smooth, chip.part.clock, out),
            }
        }
    }
    /// Усилить и прижать пики.
    pub fn finish(&mut self, sound: &mut [[f32; 2]]) {
        self.limiter.play(sound);
    }
}
