//! Высота звука: от ноты к периоду и обратно.
//!
//! ПЕРИОД — это на сколько тактов растянут один отсчёт записи: чем он больше, тем медленнее играет запись и тем ниже звук. Поднять звук
//! на октаву — значит уменьшить период вдвое; полутон — двенадцатая доля октавы, то есть множитель «корень двенадцатой степени из двух».
//! Отсюда степени двойки и логарифмы. Дробных чисел двойной точности у процессора нет, считает их программа, поэтому функции здесь короткие.
use crate::{player::Player, song::Pitch};

/// Период самой нижней «до».
const LOWEST: f64 = 13696.0;
const LN_2: f64 = core::f64::consts::LN_2;

/// Число «e» в степени x рядом Тейлора — для таблицы, пока программа собирается.
const fn exp(x: f64) -> f64 {
    let (mut sum, mut term, mut n) = (1.0, 1.0, 1);
    while n < 24 {
        term *= x / n as f64;
        sum += term;
        n += 1;
    }
    sum
}
/// Два в степени 0, 1/64, 2/64…
static PARTS: [f64; 64] = {
    let (mut table, mut i) = ([0.0; 64], 0);
    while i < 64 {
        table[i] = exp(i as f64 / 64.0 * LN_2);
        i += 1;
    }
    table
};
/// Целое, не большее числа.
fn floor(x: f64) -> i32 {
    let whole = x as i32;
    if f64::from(whole) > x { whole - 1 } else { whole }
}
/// Два в степени x: целую часть кладём прямо в порядок числа, шестьдесят четвёртые доли берём из таблицы, остаток — короткий ряд.
pub fn power_of_two(x: f64) -> f64 {
    let x = x.clamp(-1000.0, 1000.0);
    let steps = floor(x * 64.0);
    let rest = (x - f64::from(steps) / 64.0) * LN_2; // меньше 0,011
    let series = 1.0 + rest * (1.0 + rest * (0.5 + rest * (1.0 / 6.0 + rest * (1.0 / 24.0 + rest * (1.0 / 120.0 + rest / 720.0)))));
    let whole = f64::from_bits(((steps >> 6) + 1023) as u64 * (1 << 52));
    PARTS[(steps & 63) as usize] * series * whole
}
/// Двоичный логарифм положительного числа.
pub fn logarithm(x: f64) -> f64 {
    let bits = x.to_bits();
    let mut order = (bits >> 52) as i32 - 1023;
    let mut m = f64::from_bits(bits & ((1 << 52) - 1) | 1023 << 52); // от 1 до 2
    if m > core::f64::consts::SQRT_2 {
        (m, order) = (m * 0.5, order + 1);
    }
    let z = (m - 1.0) / (m + 1.0); // по модулю не больше 0,172: ряд сходится быстро
    let s = z * z;
    let series =
        1.0 + s * (1.0 / 3.0 + s * (1.0 / 5.0 + s * (1.0 / 7.0 + s * (1.0 / 9.0 + s * (1.0 / 11.0 + s * (1.0 / 13.0 + s * (1.0 / 15.0 + s / 17.0)))))));
    f64::from(order) + 2.0 / LN_2 * z * series
}
/// Ближайшее целое; половина — от нуля.
fn round(x: f64) -> i32 {
    if x >= 0.0 { floor(x + 0.5) } else { -floor(0.5 - x) }
}
/// Наименьшее целое, не меньшее числа.
pub fn ceil(x: f64) -> f64 {
    -f64::from(floor(-x))
}

/// Период ноты, если её играют записью с обычной частотой. `bend` — подтяжка: 12800 долей в полутоне.
pub fn period_for_mixer(note: i32, bend: i32) -> f64 {
    LOWEST / power_of_two((f64::from(note) + f64::from(bend) / 12800.0) / 12.0)
}
/// Нота по периоду из файла MOD; 0 — ноты нет.
pub fn note_of(period: i32) -> i32 {
    if period <= 0 { 0 } else { round(12.0 * logarithm(LOWEST / f64::from(period))) + 1 }
}
/// Записи S3M и IT хранят частоту своей «до» четвёртой октавы. Переводим её в сдвиг ноты: полутоны и их 128-е доли.
pub fn shift_of(rate: u32) -> (i32, i32) {
    if rate == 0 || rate > i32::MAX as u32 {
        return (0, 0);
    }
    let all = (1536.0 * logarithm(f64::from(rate) / 8363.0)) as i32;
    (all / 128, all % 128)
}

impl Player {
    pub fn period(&self, note: i32, fine: i32) -> f64 {
        let note = f64::from(note) + f64::from(fine) / 128.0;
        match self.m.pitch {
            Pitch::Even => (240.0 - note) * 16.0,
            _ => LOWEST / power_of_two(note / 12.0),
        }
    }
    /// На сколько период отличается от периода ноты: в долях, которых в полутоне 12800.
    pub fn bend(&self, period: f64, note: i32) -> i32 {
        if note == 0 || period < 0.1 {
            return 0;
        }
        match self.m.pitch {
            Pitch::Even => (100.0 * (8.0 * (f64::from((240 - note) * 16) - period))) as i32,
            _ => round(153_600.0 * logarithm(self.period(note, 0) / period)),
        }
    }
}
