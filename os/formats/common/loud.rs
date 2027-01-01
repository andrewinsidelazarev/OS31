//! Громкость песни. Общее для модулей старых звуковых микросхем.
//!
//! Песни написаны с разной громкостью, и играть их подряд без поправки нельзя: то не слышно, то оглушит. Мерить готовый звук долго —
//! пришлось бы сначала сыграть песню целиком. Но громкость голосов стоит прямо в регистрах: модуль пробегает по записям, не делая звука,
//! и рассказывает сюда, какую мощность они дают. Дальше — как в R128, по которому ровняют радиопередачи: куски по 0,4 секунды, тишина и
//! самые тихие места не в счёт. Усиление выходит одно на всю песню: внутри неё громкость такая, какой её задумал автор.
use os::{alloc::vec::Vec, float};

/// К какой громкости ведём, LUFS: той же, что у трекерных песен.
const TARGET: f32 = -12.0;
/// Самое большое усиление и убавление, дБ.
const MOST: f32 = 12.0;
/// Пик после усиления — на полдецибела выше предела ограничителя, не больше: тот прижимает звук рывком, и если это случается много раз в
/// секунду, слышен лёгкий хрип.
const PEAK: f32 = 0.95;

pub struct Meter {
    /// Мощность каждой десятой доли секунды.
    steps: Vec<f32>,
    sum: f32,
    passed: u32,
    /// Единиц времени в десятой доле секунды.
    step: u32,
    peak: f32,
}
impl Meter {
    /// `units` — единиц времени в секунде, их не меньше десяти.
    pub fn new(units: u32) -> Meter {
        Meter { steps: Vec::new(), sum: 0.0, passed: 0, step: units / 10, peak: 0.0 }
    }
    /// С такой мощностью прошло `time` единиц времени. `peak` — самый большой отсчёт, который при этом мог выйти.
    pub fn add(&mut self, power: f32, peak: f32, mut time: u32) {
        self.peak = self.peak.max(peak);
        while time > 0 {
            let now = time.min(self.step - self.passed);
            self.sum += power * now as f32;
            self.passed += now;
            time -= now;
            if self.passed == self.step {
                self.steps.push(self.sum / self.step as f32);
                (self.sum, self.passed) = (0.0, 0);
            }
        }
    }
    /// Во сколько раз усилить песню.
    pub fn gain(&self) -> f32 {
        let average = |above: f32| {
            let blocks = self.steps.windows(4).map(|steps| steps.iter().sum::<f32>() / 4.0).filter(|&power| power > above);
            let (count, sum) = blocks.fold((0, 0.0), |(count, sum), power| (count + 1, sum + power));
            if count == 0 { 0.0 } else { sum / count as f32 }
        };
        let decibels = |power: f32| float::power_decibels(power) - 0.691;
        const SILENCE: f32 = 1.172e-7; // −70 LUFS
        // Второй раз — без кусков, которые в десять раз тише среднего.
        let power = average((average(SILENCE) * 0.1).max(SILENCE));
        if power == 0.0 {
            return 1.0;
        }
        let gain = float::from_decibels((TARGET - decibels(power)).clamp(-MOST, MOST));
        if self.peak > 0.0 { gain.min(PEAK / self.peak).max(float::from_decibels(-MOST)) } else { gain }
    }
}

/// Усиление и ограничитель. Редкий пик он прижимает сразу, а отпускает плавно: форма волны не портится.
pub struct Limiter {
    gain: f32,
    /// Человек выключил нормализатор: песня играет без усиления, а от перегрузки ограничитель бережёт её по-прежнему.
    plain: bool,
    /// Во сколько раз сейчас убавляем.
    now: f32,
    release: f32,
}
/// Громче этого звук не пускаем: −1 дБ от предела.
const CEILING: f32 = 0.891;
/// За сколько секунд ограничитель отпускает.
const RELEASE: f32 = 0.15;

impl Limiter {
    pub fn new(rate: u32) -> Limiter {
        Limiter { gain: 1.0, plain: false, now: 1.0, release: 1.0 - float::exp2(-core::f32::consts::LOG2_E / (RELEASE * rate as f32)) }
    }
    pub fn gain(&mut self, gain: f32) {
        self.gain = gain;
    }
    pub fn even(&mut self, on: bool) {
        self.plain = !on;
    }
    pub fn reset(&mut self) {
        self.now = 1.0;
    }
    pub fn play(&mut self, sound: &mut [[f32; 2]]) {
        let gain = if self.plain { 1.0 } else { self.gain };
        for [left, right] in sound {
            (*left, *right) = (*left * gain, *right * gain);
            let peak = left.abs().max(right.abs());
            self.now += (1.0 - self.now) * self.release;
            if peak * self.now > CEILING {
                self.now = CEILING / peak;
            }
            *left *= self.now;
            *right *= self.now;
        }
    }
}
