//! Спектр: какие частоты сейчас слышны и насколько громко. По нему проигрыватель рисует столбики.
//!
//! Звук — это сумма волн разной частоты. Разложить его обратно на волны умеет преобразование Фурье: из 1024 отсчётов подряд получаются
//! громкости 512 частот. Ухо различает частоты не поровну, а во сколько раз одна выше другой, поэтому столбики стоят так же: каждый
//! следующий захватывает во столько же раз более широкий кусок.
use crate::float::{cos, fma, sin};
use alloc::boxed::Box;
use core::f32::consts::PI;

/// Столько отсчётов нужно для одной картинки.
pub const WINDOW: usize = 1024;
const HALF: usize = WINDOW / 2;
/// Самый тихий звук, который ещё виден, — на столько децибелов тише самого громкого.
const RANGE: f32 = 72.0;
const LOW: f32 = 40.0;
const HIGH: f32 = 20_000.0;

pub struct Spectrum {
    /// Плавные края окна: без них резкий обрыв звука выглядел бы как шум на всех частотах.
    shape: Box<[f32; WINDOW]>,
    turns: Box<[(f32, f32); HALF]>,
    work: Box<[(f32, f32); HALF]>,
}
impl Default for Spectrum {
    fn default() -> Self {
        Spectrum::new()
    }
}
impl Spectrum {
    pub fn new() -> Spectrum {
        let angle = |at: usize| 2.0 * PI * at as f32 / WINDOW as f32;
        Spectrum {
            shape: Box::new(core::array::from_fn(|at| 0.5 - 0.5 * cos(angle(at)))),
            turns: Box::new(core::array::from_fn(|at| (cos(angle(at)), -sin(angle(at))))),
            work: Box::new([(0.0, 0.0); HALF]),
        }
    }
    /// `sound` — последние `WINDOW` отсчётов от −1 до 1, один канал. В `bars` — громкости столбиков от 0 до 255, слева низкие частоты.
    pub fn bars(&mut self, sound: &[f32; WINDOW], rate: u32, bars: &mut [u8]) {
        // Отсчёты — действительные числа, а преобразование работает с парами. Кладём в пару по два соседних: получается вдвое короче.
        for (at, one) in self.work.iter_mut().enumerate() {
            *one = (sound[2 * at] * self.shape[2 * at], sound[2 * at + 1] * self.shape[2 * at + 1]);
        }
        let bits = HALF.ilog2();
        for at in 0..HALF {
            let other = at.reverse_bits() >> (usize::BITS - bits);
            if other > at {
                self.work.swap(at, other);
            }
        }
        let mut size = 1;
        while size < HALF {
            for both in self.work.chunks_exact_mut(size * 2) {
                let (first, second) = both.split_at_mut(size);
                for (at, (a, b)) in first.iter_mut().zip(second).enumerate() {
                    let by = self.turns[at * (HALF / size)];
                    let turned = (fma(b.0, by.0, -b.1 * by.1), fma(b.0, by.1, b.1 * by.0));
                    (*a, *b) = ((a.0 + turned.0, a.1 + turned.1), (a.0 - turned.0, a.1 - turned.1));
                }
            }
            size *= 2;
        }
        // Мощность частоты `at`: разделяем то, что сложили в пары.
        let power = |at: usize| {
            let (a, b) = (self.work[at % HALF], self.work[(HALF - at) % HALF]);
            let (even, odd) = (((a.0 + b.0) / 2.0, (a.1 - b.1) / 2.0), ((a.1 + b.1) / 2.0, (b.0 - a.0) / 2.0));
            let by = self.turns.get(at).copied().unwrap_or((-1.0, 0.0));
            let sum = (even.0 + odd.0 * by.0 - odd.1 * by.1, even.1 + odd.0 * by.1 + odd.1 * by.0);
            sum.0 * sum.0 + sum.1 * sum.1
        };
        let one = rate.max(1) as f32 / WINDOW as f32;
        let high = HIGH.min(rate as f32 / 2.0);
        // Во сколько раз верх шире низа — и корень из этого числа по числу столбиков: сколько раз удвоить на каждый.
        let doublings = log2(high / LOW.min(high / 4.0));
        let count = bars.len().max(1) as f32;
        let edge = |bar: usize| LOW.min(high / 4.0) * power_of_two(doublings * bar as f32 / count) / one;
        let mut from = 1;
        for (bar, level) in bars.iter_mut().enumerate() {
            let to = ((edge(bar + 1) + 0.5) as usize).clamp(from + 1, HALF + 1);
            let most = (from.min(HALF)..to).map(&power).fold(0.0, f32::max);
            from = to;
            // Самая громкая возможная волна даёт здесь четверть окна.
            let decibels = 3.0103 * log2(most / ((WINDOW / 4) * (WINDOW / 4)) as f32 + 1e-12);
            *level = ((decibels + RANGE) * 255.0 / RANGE + 0.5).clamp(0.0, 255.0) as u8;
        }
    }
}
/// Сколько раз удвоить единицу, чтобы вышло это число. Точности в сотую долю для картинки хватает.
fn log2(value: f32) -> f32 {
    let bits = value.max(f32::MIN_POSITIVE).to_bits();
    let (whole, part) = ((bits >> 23) as i32 - 127, f32::from_bits(bits & 0x7F_FFFF | 0x3F80_0000) - 1.0);
    whole as f32 + part * (1.4425 + part * (-0.7181 + part * 0.2757)) // многочлен, близкий к логарифму между 1 и 2
}
fn power_of_two(value: f32) -> f32 {
    let whole = value as i32;
    let part = value - whole as f32;
    f32::from_bits(((whole + 127) as u32) << 23) * (1.0 + part * (0.6951 + part * (0.2276 + part * 0.0774)))
}
