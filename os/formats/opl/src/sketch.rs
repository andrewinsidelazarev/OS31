//! Набросок звука: что сейчас звучит и насколько громко — по одним регистрам, без отсчётов. По нему рисуют столбики голосов и решают, на сколько
//! усилить песню, а когда играет настоящая карта, другого способа узнать это и нет.
use crate::{
    chips::{Kind, Part},
    regs::{Regs, Tone},
    yamaha::STEPS,
};
use os::float;

/// Совсем тихо, в долях по 3/32 дБ.
const SILENT: f32 = 1023.0;
/// Тише этого столбик пуст: 48 дБ.
const EMPTY: f32 = 512.0;
/// Самое большое число, какое выходит у одного оператора: у всех микросхем с поправкой `chips::shares` оно почти одно и то же.
const LOUD: f32 = 0.5;

/// Стадии огибающей — места в [`Tone::rates`].
const ATTACK: usize = 0;
const DECAY: usize = 1;
const SUSTAIN: usize = 2;
const RELEASE: usize = 3;

#[derive(Clone, Copy)]
struct Operator {
    tone: Tone,
    fade: f32,
    stage: usize,
    /// Кто держит клавишу: бит 0 — голос, бит 1 — ударные.
    keys: u8,
}
pub struct Sketch {
    pub regs: Regs,
    /// Регистры волн OPL4: что в них писали с тех пор, как голосу назвали звук.
    pub waves: Option<[Option<u8>; 256]>,
    operators: [[Operator; 2]; 18],
    news: bool,
    /// Голоса, которые хоть раз звучали; волны — с девятнадцатого.
    pub used: u64,
    /// Среди них есть звуки из ПЗУ.
    pub rom: bool,
    /// Сколько отсчётов микросхемы проходит за шаг наброска.
    clocks: f32,
}
/// На сколько огибающая с этой скоростью меняется за отсчёт.
fn speed(rate: u8) -> f32 {
    let sum: u32 = (0..8).map(|i| STEPS[usize::from(rate)] >> (4 * i) & 15).sum();
    sum as f32 / 8.0 / f32::from(0x800u16 >> (rate >> 2).min(11))
}
impl Sketch {
    /// `step` — шаг наброска в секундах, около сотой доли.
    pub fn new(part: &Part, step: f32) -> Sketch {
        let silent = Operator { tone: Tone::default(), fade: SILENT, stage: RELEASE, keys: 0 };
        Sketch {
            regs: Regs::new(part.kind.make()),
            waves: (part.kind == Kind::Opl4).then_some([None; 256]),
            operators: [[silent; 2]; 18],
            news: true,
            used: 0,
            rom: false,
            clocks: part.rate() as f32 * step,
        }
    }
    pub fn set(&mut self, half: u8, register: u8, value: u8) {
        if half == 2 {
            let Some(waves) = &mut self.waves else { return };
            let at = usize::from(register);
            waves[at] = Some(value);
            match at {
                0x08..=0x1F => [0x80, 0x98, 0xB0, 0xC8, 0xE0].iter().for_each(|group| waves[group + at - 8] = None),
                0x68..=0x7F if value & 0x80 != 0 => {
                    self.used |= 1 << (18 + at - 0x68);
                    // Звуки с номером от 384 берутся с того места памяти, которое назвали; ОЗУ — во второй её половине.
                    let reg = |at: usize| waves[at].unwrap_or(0);
                    self.rom |= reg(at - 0x48) & 1 == 0 || reg(at - 0x60) < 0x80 || reg(2) & 0x10 == 0;
                }
                _ => {}
            }
            return;
        }
        self.news = true;
        let Sketch { regs, operators, .. } = self;
        let mut pressed = 0u64;
        regs.set(regs.index(half, register), value, |voice, which, keys, drum| {
            for (i, operator) in operators[voice].iter_mut().enumerate().filter(|(i, _)| which >> i & 1 != 0) {
                let was = operator.keys;
                operator.keys = operator.keys & !(1 << u8::from(drum)) | (keys >> i & 1) << u8::from(drum);
                if was == 0 && operator.keys != 0 {
                    operator.stage = ATTACK;
                    pressed |= 1 << voice;
                } else if was != 0 && operator.keys == 0 {
                    operator.stage = RELEASE;
                }
            }
        });
        // Второй из голосов, связанных по четыре оператора, — часть первого.
        self.used |= (0..18).filter(|&voice| pressed >> voice & 1 != 0 && !self.regs.taken(voice)).fold(0, |all, voice| all | 1 << voice);
    }
    /// Затухание оператора и стадия его огибающей.
    pub fn state(&self, voice: usize, operator: usize) -> (u32, usize) {
        let one = &self.operators[voice][operator];
        (one.fade as u32, one.stage)
    }
    /// Прошёл один шаг.
    pub fn pass(&mut self) {
        let news = core::mem::take(&mut self.news);
        for (voice, pair) in self.operators.iter_mut().enumerate().take(self.regs.make.voices()) {
            for (i, operator) in pair.iter_mut().enumerate() {
                if news {
                    operator.tone = self.regs.tone(voice, i);
                }
                if operator.stage == RELEASE && operator.fade >= SILENT {
                    continue;
                }
                let rate = operator.tone.rates[operator.stage];
                let change = speed(rate) * self.clocks;
                if operator.stage == ATTACK {
                    // Атака: каждый шаг убирает свою долю того, что осталось.
                    operator.fade *= if rate >= 62 { 0.0 } else { float::exp2(-change / 16.0 * core::f32::consts::LOG2_E) };
                    if operator.fade < 4.0 {
                        (operator.fade, operator.stage) = (0.0, DECAY);
                    }
                    continue;
                }
                operator.fade = (operator.fade + change).min(SILENT);
                let sustain = operator.tone.sustain as f32;
                if operator.stage == DECAY && operator.fade >= sustain {
                    (operator.fade, operator.stage) = (sustain, SUSTAIN);
                }
            }
        }
    }
    /// Насколько тише полной громкости звучит каждый слышный оператор голоса.
    fn fades(&self, voice: usize) -> impl Iterator<Item = f32> + '_ {
        let heard = if self.regs.taken(voice) { 0 } else { self.regs.heard(voice) };
        (0..4).filter(move |i| heard >> i & 1 != 0).map(move |i| {
            let operator = &self.operators[voice + i / 2 * 3][i % 2];
            operator.fade + operator.tone.total as f32
        })
    }
    /// Голос волн: насколько он тише полной громкости, если звучит.
    fn wave(&self, voice: usize) -> Option<f32> {
        let reg = |group: usize| self.waves.as_ref().and_then(|waves| waves[group + voice]).unwrap_or(0);
        (reg(0x68) & 0x80 != 0).then(|| f32::from(reg(0x50) >> 1) * 4.0)
    }
    /// Мощность звука и самые большие отсчёты слева и справа. `shares` — насколько микросхема слышна с каждой стороны.
    pub fn power(&self, shares: [f32; 2]) -> (f32, [f32; 2]) {
        let (mut power, mut peaks) = (0.0, [0.0; 2]);
        let mut add = |size: f32, sides: [bool; 2]| {
            for side in 0..2 {
                if sides[side] && shares[side] != 0.0 {
                    power += 0.5 * size * size;
                    peaks[side] += size;
                }
            }
        };
        for voice in 0..self.regs.make.voices() {
            let twice = if self.regs.drums() && matches!(voice, 6..=8) { 2.0 } else { 1.0 };
            for fade in self.fades(voice).filter(|&fade| fade < SILENT) {
                add(LOUD * twice * float::from_decibels(-fade * 3.0 / 32.0), self.regs.sides(voice));
            }
        }
        // Каковы сами записанные звуки, регистры не говорят: берём обычную запись.
        for fade in (0..24).filter_map(|voice| self.wave(voice)) {
            add(0.6 * float::from_decibels(-fade * 3.0 / 32.0), [true; 2]);
        }
        (power, peaks)
    }
    /// Столбики голосов, которые в этой песне звучат: `used` — какие это.
    pub fn levels(&self, used: u64) -> impl Iterator<Item = u8> + '_ {
        (0..42).filter(move |voice| used >> voice & 1 != 0).map(|voice| self.level(voice))
    }
    pub fn level(&self, voice: usize) -> u8 {
        let fade = if voice < 18 { self.fades(voice).fold(SILENT, f32::min) } else { self.wave(voice - 18).unwrap_or(SILENT) };
        ((EMPTY - fade).max(0.0) * 255.0 / EMPTY) as u8
    }
    /// Всё отзвучало.
    pub fn silent(&self) -> bool {
        self.levels(!0).all(|level| level == 0)
    }
}
