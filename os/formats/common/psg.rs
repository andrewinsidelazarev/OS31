//! AY-3-8910: три гудка, один шум и одна огибающая на всех.
//!
//! Внутри микросхемы одни счётчики. Они шагают раз в восемь тактов; досчитал гудок до своего периода — перевернулся с единицы
//! на ноль или обратно. Шум вместо этого сдвигает свой семнадцатибитный регистр, огибающая — делает шаг вверх или вниз.
//! Между такими событиями на выходе ничего не меняется, поэтому и мы прыгаем от события к событию, а скачки уровня
//! сглаживаем (`smooth`).
//!
//! За основу взята AYumi Петра Советова (MIT): из неё громкости и порядок счёта.
use crate::smooth::{Jumps, Smooth};

/// Какая это микросхема и как расставлены её голоса.
#[derive(Clone, Copy, PartialEq)]
pub struct Tuning {
    /// Тактов в секунду: от них зависит высота. В каждом компьютере по-своему.
    pub clock: u32,
    /// Это YM2149, двойник AY от Yamaha: громкость у него растёт ровнее, а у огибающей вдвое больше ступеней.
    pub ym: bool,
    /// Громкость каждого голоса слева и справа.
    pub sides: [[f32; 2]; 3],
}
pub const LEFT: [f32; 2] = [1.0, 0.0];
pub const MIDDLE: [f32; 2] = [0.5, 0.5];
pub const RIGHT: [f32; 2] = [0.0, 1.0];

/// Громкость: каждая ступень — в полтора раза громче прежней. Сняты с живой микросхемы.
const LOUD: [f32; 16] = [
    0.0,
    0.009_994_66,
    0.014_450_294,
    0.021_057_45,
    0.030_701_153,
    0.045_548_18,
    0.064_499_885,
    0.107_362_48,
    0.126_588_84,
    0.204_989_7,
    0.292_210_27,
    0.372_838_94,
    0.492_530_7, //
    0.635_324_6,
    0.805_584_8,
    1.0,
];
/// То же у YM2149: ступеней вдвое больше, и голосу достаётся каждая вторая.
const LOUD_YM: [f32; 32] = [
    0.0, 0.0, 0.004_654, 0.007_721, 0.010_956, 0.013_962, 0.016_999, 0.020_02, 0.024_369, 0.029_694, 0.035_065, 0.040_391, 0.048_539, 0.058_335, 0.068_055,
    0.077_775, 0.092_515, 0.111_086, 0.129_747, 0.148_486, 0.176_669, 0.211_551, 0.246_387, 0.281_102, 0.333_73, 0.400_427, 0.467_384, 0.534_432, 0.635_172,
    0.758_007, 0.879_927, 1.0,
];
/// Громкость голоса. `height` — высота от 0 до 31: у огибающей она такая и есть, а громкость из регистра надо удвоить (`step`).
pub fn loud(ym: bool, height: u8) -> f32 {
    let height = usize::from(height & 31);
    if ym { LOUD_YM[height] } else { LOUD[height / 2] }
}
/// Высота для громкости из регистра.
pub fn step(volume: u8) -> u8 {
    (volume & 15) * 2 + 1
}

/// Мощность, пик слева и пик справа одного AY.
pub fn power(regs: &[u8; 16], share: f32, tuning: &Tuning) -> (f32, f32, f32) {
    /// Средняя громкость огибающей: она пробегает все ступени.
    const ENVELOPE: f32 = 0.263_98;
    let mut sum = (0.0, 0.0, 0.0);
    for (voice, [left, right]) in tuning.sides.into_iter().enumerate() {
        let (off, volume) = (regs[7] >> voice & 9, regs[8 + voice]);
        if off == 9 {
            continue; // ни гудка, ни шума — постоянный уровень, его не слышно
        }
        let envelope = volume & 16 != 0;
        let level = if envelope { ENVELOPE } else { loud(tuning.ym, step(volume)) } * share;
        // Волна прыгает между нулём и уровнем: действующее значение — половина. Гудок вместе с шумом чуть тише.
        let sound = level * if off == 0 { 0.433 } else { 0.5 };
        let peak = 0.8 * if envelope { share } else { level };
        sum = (sum.0 + (left * left + right * right) * sound * sound, sum.1 + left * peak, sum.2 + right * peak);
    }
    sum
}
/// Громкость голоса для столбика, 0–255.
pub fn level(regs: &[u8; 16], voice: usize) -> u8 {
    let volume = regs[8 + voice];
    let quiet = regs[7] >> voice & 9 == 9; // ни гудка, ни шума
    if quiet {
        0
    } else if volume & 16 != 0 {
        192
    } else {
        (volume & 15) * 17
    }
}

/// Счётчик: каждые `period` шагов — событие.
#[derive(Clone, Copy)]
struct Counter {
    period: u32,
    passed: u32,
}
impl Counter {
    const ONE: Counter = Counter { period: 1, passed: 0 };
    /// Сколько шагов до события.
    fn left(self) -> u32 {
        self.period.saturating_sub(self.passed).max(1)
    }
    /// Прошло столько шагов, но не больше, чем до события. Случилось ли оно?
    fn pass(&mut self, steps: u32) -> bool {
        self.passed += steps;
        let done = self.passed >= self.period;
        if done {
            self.passed = 0;
        }
        done
    }
}
/// Ход огибающей: вверх, вниз или стоять наверху либо внизу.
#[derive(Clone, Copy, PartialEq)]
enum Slope {
    Up,
    Down,
    Top,
    Bottom,
}
impl Slope {
    /// Форма огибающей — два хода: сначала первый, потом второй, а если второй не стоит на месте, они чередуются.
    fn of(shape: u8) -> [Slope; 2] {
        use Slope::*;
        match shape {
            0..4 | 9 => [Down, Bottom],
            4..8 | 15 => [Up, Bottom],
            8 => [Down, Down],
            10 => [Down, Up],
            11 => [Down, Top],
            12 => [Up, Up],
            13 => [Up, Top],
            _ => [Up, Down],
        }
    }
    fn begin(self) -> u8 {
        if matches!(self, Slope::Down | Slope::Top) { 31 } else { 0 }
    }
}

pub struct Ay {
    rate: u32,
    tuning: Tuning,
    regs: [u8; 14],
    tones: [Counter; 3],
    high: [bool; 3],
    noise: Counter,
    /// Регистр сдвига: младший бит — сам шум.
    bits: u32,
    envelope: Counter,
    slopes: [Slope; 2],
    /// Высота огибающей, 0–31.
    height: u8,
    /// Остаток от деления: доля шага, прошедшая к началу куска.
    rest: u64,
    jumps: Jumps,
}
impl Ay {
    /// `number` — которая из микросхем.
    pub fn new(rate: u32, number: usize, tuning: Tuning) -> Ay {
        let mut ay = Ay {
            rate,
            tuning,
            regs: [0; 14],
            tones: [Counter::ONE; 3],
            high: [false; 3],
            noise: Counter { period: 2, passed: 0 },
            bits: 1,
            envelope: Counter::ONE,
            slopes: [Slope::Bottom; 2],
            height: 0,
            rest: 0,
            jumps: Jumps::new(rate),
        };
        // Шум у каждой микросхемы свой. Начни они его с одного места, два одинаковых шума сложились бы в гул.
        for _ in 0..number * 32768 {
            ay.shift();
        }
        ay
    }
    fn shift(&mut self) {
        let bit = (self.bits ^ self.bits >> 3) & 1;
        self.bits = self.bits >> 1 | bit << 16;
    }
    pub fn set(&mut self, register: u8, value: u8) {
        let Some(place) = self.regs.get_mut(usize::from(register)) else { return };
        *place = value;
        let regs = &self.regs;
        let word = |low: usize, bits: u16| u32::from(u16::from_le_bytes([regs[low], regs[low + 1]]) & bits).max(1);
        match register {
            0..6 => self.tones[usize::from(register / 2)].period = word(usize::from(register & !1), 0xFFF),
            6 => self.noise.period = 2 * u32::from(value & 31).max(1),
            11 | 12 => self.envelope.period = word(11, 0xFFFF),
            13 => {
                self.slopes = Slope::of(value & 15);
                self.height = self.slopes[0].begin();
                self.envelope.passed = 0;
            }
            _ => {}
        }
    }
    /// Сменить частоту и стороны: звук продолжается с того же места.
    #[allow(dead_code)]
    pub fn tune(&mut self, tuning: Tuning) {
        (self.tuning, self.rest) = (tuning, 0);
    }
    /// Уровень на выходе, слева и справа.
    fn now(&self) -> [f32; 2] {
        let [a, b, c] = core::array::from_fn(|voice| {
            let off = self.regs[7] >> voice;
            let volume = self.regs[8 + voice];
            if (!self.high[voice] && off & 1 == 0) || (self.bits & 1 == 0 && off & 8 == 0) {
                0.0
            } else {
                loud(self.tuning.ym, if volume & 16 != 0 { self.height } else { step(volume) })
            }
        });
        let [left, middle, right] = &self.tuning.sides;
        [0, 1].map(|side| a * left[side] + b * middle[side] + c * right[side])
    }
    fn left(&self) -> u32 {
        let still = matches!(self.slopes[0], Slope::Top | Slope::Bottom);
        let first = self.tones.iter().map(|tone| tone.left()).min().unwrap_or(1).min(self.noise.left());
        if still { first } else { first.min(self.envelope.left()) }
    }
    fn pass(&mut self, steps: u32) {
        for (tone, high) in self.tones.iter_mut().zip(&mut self.high) {
            *high ^= tone.pass(steps);
        }
        if self.noise.pass(steps) {
            self.shift();
        }
        match self.slopes[0] {
            Slope::Top | Slope::Bottom => return,
            _ if !self.envelope.pass(steps) => return,
            Slope::Up if self.height < 31 => self.height += 1,
            Slope::Down if self.height > 0 => self.height -= 1,
            _ => {
                self.slopes.swap(0, 1);
                self.height = self.slopes[0].begin();
            }
        }
    }
    /// Прибавить к `out` следующий кусок звука, умножив на `share`.
    pub fn play(&mut self, smooth: &Smooth, out: &mut [[f32; 2]], share: f32) {
        // Шагов в отсчёте — не целое число; остаток держим точно, чтобы песня не расстраивалась.
        let (clock, whole) = (u64::from(self.tuning.clock), u64::from(self.rate) * 8);
        let total = clock * out.len() as u64 + self.rest;
        let (steps, begin) = ((total / whole) as u32, self.rest as f32 / whole as f32);
        let step = whole as f32 / clock as f32;
        self.rest = total % whole;

        self.jumps.begin(out.len());
        self.jumps.to(smooth, 0.0, self.now()); // между кусками могли переменить регистры
        let mut done = 0;
        loop {
            let next = self.left();
            if done + next > steps {
                // Ноль шагов — это тоже «дошли до события», если период только что укоротили: такое событие оставим следующему куску.
                if steps > done {
                    self.pass(steps - done);
                }
                break;
            }
            done += next;
            self.pass(next);
            let now = self.now();
            self.jumps.to(smooth, ((done as f32 - begin) * step).clamp(0.0, out.len() as f32), now);
        }
        self.jumps.end(out, share);
    }
}
