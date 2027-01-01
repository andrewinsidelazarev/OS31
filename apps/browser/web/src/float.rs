//! Дробные числа одинарной точности: их считает сопроцессор платы. Здесь то, чего нет в самом языке без стандартной библиотеки.
pub fn sqrt(x: f32) -> f32 {
    #[cfg(target_arch = "riscv32")]
    unsafe {
        let result: f32;
        core::arch::asm!("fsqrt.s {0}, {1}", out(freg) result, in(freg) x, options(pure, nomem, nostack));
        result
    }
    #[cfg(target_arch = "x86_64")]
    unsafe {
        use core::arch::x86_64::*;
        _mm_cvtss_f32(_mm_sqrt_ss(_mm_set_ss(x)))
    }
}
pub fn floor(x: f32) -> f32 {
    if !(-8_388_608.0..8_388_608.0).contains(&x) {
        return x;
    }
    let whole = x as i32 as f32;
    if whole > x { whole - 1.0 } else { whole }
}
pub fn ceil(x: f32) -> f32 {
    -floor(-x)
}
pub fn round(x: f32) -> f32 {
    floor(x + 0.5)
}
/// Синус: угол сводится к четверти круга, дальше — короткий многочлен.
pub fn sin(x: f32) -> f32 {
    const HALF: f32 = core::f32::consts::FRAC_PI_2;
    let turns = floor(x / HALF + 0.5);
    let rest = (x - turns * 1.570_796_4) + turns * 4.371_139e-8;
    let square = rest * rest;
    let sine = rest * (1.0 + square * (-0.166_666_67 + square * (0.008_333_33 + square * (-0.000_198_41 + square * 2.755_7e-6))));
    let cosine = 1.0 + square * (-0.5 + square * (0.041_666_67 + square * (-0.001_388_89 + square * 2.480_1e-5)));
    match turns as i32 & 3 {
        0 => sine,
        1 => cosine,
        2 => -sine,
        _ => -cosine,
    }
}
pub fn cos(x: f32) -> f32 {
    sin(x + core::f32::consts::FRAC_PI_2)
}
pub fn atan2(y: f32, x: f32) -> f32 {
    use core::f32::consts::{FRAC_PI_2, PI};
    if x == 0.0 && y == 0.0 {
        return 0.0;
    }
    let (small, large) = (x.abs().min(y.abs()), x.abs().max(y.abs()));
    let t = small / large;
    let s = t * t;
    let angle = t * (0.999_977_23 + s * (-0.332_622_80 + s * (0.193_540_26 + s * (-0.116_426_15 + s * (0.052_646_98 - s * 0.011_718_98)))));
    let angle = if y.abs() > x.abs() { FRAC_PI_2 - angle } else { angle };
    let angle = if x < 0.0 { PI - angle } else { angle };
    if y < 0.0 { -angle } else { angle }
}
pub fn acos(x: f32) -> f32 {
    atan2(sqrt((1.0 - x * x).max(0.0)), x)
}
/// e в степени x: целая часть степени двойки идёт прямо в порядок числа.
pub fn exp(x: f32) -> f32 {
    if x > 88.0 {
        return f32::INFINITY;
    }
    if x < -87.0 {
        return 0.0;
    }
    let turns = floor(x * core::f32::consts::LOG2_E + 0.5);
    let rest = x - turns * 0.693_359_4 + turns * 2.121_944_4e-4;
    let small = 1.0 + rest * (1.0 + rest * (0.5 + rest * (0.166_666_67 + rest * (0.041_666_67 + rest * (0.008_333_33 + rest * 0.001_388_89)))));
    small * f32::from_bits(((turns as i32 + 127) as u32) << 23)
}
pub fn ln(x: f32) -> f32 {
    if x <= 0.0 {
        return f32::NEG_INFINITY;
    }
    let bits = x.to_bits();
    let (mut power, mut part) = ((bits >> 23) as i32 - 127, f32::from_bits(bits & 0x7F_FFFF | 0x3F80_0000));
    if part > core::f32::consts::SQRT_2 {
        part /= 2.0;
        power += 1;
    }
    let t = (part - 1.0) / (part + 1.0);
    let s = t * t;
    power as f32 * core::f32::consts::LN_2 + 2.0 * t * (1.0 + s * (0.333_333_33 + s * (0.2 + s * (0.142_857_14 + s * 0.111_111_11))))
}
pub fn cbrt(x: f32) -> f32 {
    if x == 0.0 { 0.0 } else if x < 0.0 { -exp(ln(-x) / 3.0) } else { exp(ln(x) / 3.0) }
}
#[cfg(test)]
mod tests {
    #[test]
    fn agrees_with_the_library() {
        let mut x = -40.0f32;
        while x < 40.0 {
            assert!((super::sin(x) - x.sin()).abs() < 3e-6, "sin {x}");
            assert!((super::cos(x) - x.cos()).abs() < 3e-6, "cos {x}");
            assert!((super::exp(x) / x.exp() - 1.0).abs() < 1e-5, "exp {x}");
            assert!((super::atan2(x, 3.0) - x.atan2(3.0)).abs() < 3e-5, "atan {x}");
            assert_eq!(super::floor(x), x.floor());
            if x > 0.0 {
                assert!((super::ln(x) - x.ln()).abs() < 1e-5, "ln {x}");
                assert!((super::cbrt(x) - x.cbrt()).abs() < 1e-5, "cbrt {x}");
                assert_eq!(super::sqrt(x), x.sqrt());
            }
            x += 0.0137;
        }
    }
}
