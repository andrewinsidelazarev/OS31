//! Дробные числа.

/// `a * b + c` одной командой процессора. Сам компилятор так не соединяет: округление один раз вместо двух даёт другой последний разряд.
#[inline(always)]
pub fn fma(a: f32, b: f32, c: f32) -> f32 {
    #[cfg(target_arch = "riscv32")]
    {
        let sum;
        // SAFETY: команда читает три регистра и пишет один.
        unsafe { core::arch::asm!("fmadd.s {}, {}, {}, {}", out(freg) sum, in(freg) a, in(freg) b, in(freg) c, options(pure, nomem, nostack)) };
        sum
    }
    #[cfg(not(target_arch = "riscv32"))]
    {
        a * b + c
    }
}

/// Квадратный корень: у процессора для него своя команда.
#[inline(always)]
pub fn sqrt(x: f32) -> f32 {
    #[cfg(target_arch = "riscv32")]
    {
        let root;
        // SAFETY: команда читает один регистр и пишет один.
        unsafe { core::arch::asm!("fsqrt.s {}, {}", out(freg) root, in(freg) x, options(pure, nomem, nostack)) };
        root
    }
    #[cfg(not(target_arch = "riscv32"))]
    {
        x.sqrt()
    }
}
/// Синус угла в радианах.
pub fn sin(x: f32) -> f32 {
    use core::f32::consts::{FRAC_PI_2, PI};
    let half_turns = (x / PI + if x < 0.0 { -0.5 } else { 0.5 }) as i32;
    let x = (x - half_turns as f32 * PI).clamp(-FRAC_PI_2, FRAC_PI_2); // от −90° до 90°: здесь ряд Тейлора сходится быстро
    let s = x * x;
    let sin = x * (1.0 + s * (-1.0 / 6.0 + s * (1.0 / 120.0 + s * (-1.0 / 5040.0 + s * (1.0 / 362_880.0 - s / 39_916_800.0)))));
    if half_turns & 1 == 0 { sin } else { -sin }
}
pub fn cos(x: f32) -> f32 {
    sin(x + core::f32::consts::FRAC_PI_2)
}
/// Угол от оси X до точки, в радианах.
pub fn atan2(y: f32, x: f32) -> f32 {
    use core::f32::consts::{FRAC_PI_2, PI};
    if x == 0.0 && y == 0.0 {
        return 0.0;
    }
    let steep = y.abs() > x.abs();
    let t = if steep { x / y } else { y / x };
    let t = t / (1.0 + sqrt(1.0 + t * t)); // тангенс половины угла: он не больше 0,42, и ряд сходится быстро
    let s = t * t;
    let angle = 2.0 * t * (1.0 + s * (-1.0 / 3.0 + s * (1.0 / 5.0 + s * (-1.0 / 7.0 + s * (1.0 / 9.0 - s / 11.0)))));
    match (steep, y < 0.0) {
        (true, false) => FRAC_PI_2 - angle,
        (true, true) => -FRAC_PI_2 - angle,
        (false, _) if x > 0.0 => angle,
        (false, false) => angle + PI,
        (false, true) => angle - PI,
    }
}
