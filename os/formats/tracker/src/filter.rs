//! Множители фильтра: по срезу (от 110 Гц до 8 кГц) и остроте.
use crate::{height::power_of_two, voices::Filter};

/// Двоичный логарифм десяти.
const PI: f64 = 3.141_592_741_012_573; // то же «пи», но обычной точности
const LOG2_10: f64 = 3.321_928_094_887_362;

impl Filter {
    pub fn set(&mut self, rate: u32, cutoff: i32, resonance: i32) {
        let (cutoff, resonance) = (cutoff.clamp(0, 255), resonance.clamp(0, 255));
        if (self.cutoff, self.resonance) == (cutoff, resonance) && self.b0 != 0 {
            return;
        }
        (self.cutoff, self.resonance) = (cutoff, resonance);
        // Хватило бы и обычной точности: лишнее отбрасываем там же, где libxmp, — тогда и звук тот же самый.
        let short = |x: f64| f64::from(x as f32);
        let rate = f64::from(rate);
        let edge = short(110.0 * short(power_of_two(short(short(f64::from(cutoff) * short(1.0 / 48.0)) + 0.25)))).min(rate / 2.0);
        // Чем острее, тем меньше затухание: на полной шкале — на 24 децибела.
        let damping = short(power_of_two(f64::from(resonance >> 1) * (-3.0 / 320.0 * LOG2_10)));
        let r = short(rate / (2.0 * PI * edge));
        let (d, e) = (short(damping * (r + 1.0) - 1.0), short(r * r));
        let part = |x: f64| (short(x / (1.0 + d + e)) * f64::from(1 << 22)) as i32;
        (self.a0, self.b0, self.b1) = (part(1.0), part(short(short(d + e) + e)), part(-e));
    }
}
