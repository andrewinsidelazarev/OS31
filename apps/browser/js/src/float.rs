//! Математика с дробными числами: в `core` её нет, а тянуть ради неё чужую библиотеку незачем.
//!
//! Приёмы обычные: число приводится к короткому отрезку, а там функция почти совпадает с многочленом. Коэффициенты многочленов —
//! из fdlibm фирмы Sun, ими пользуются почти все.

pub const PI: f64 = core::f64::consts::PI;
const LN2_HI: f64 = 6.931_471_803_691_238_164_9e-1;
const LN2_LO: f64 = 1.908_214_929_270_587_700_02e-10;

pub fn abs(x: f64) -> f64 {
    f64::from_bits(x.to_bits() & !(1 << 63))
}
pub fn trunc(x: f64) -> f64 {
    let power = (x.to_bits() >> 52 & 0x7FF) as i32 - 1023;
    if power >= 52 {
        return x;
    }
    if power < 0 {
        return f64::from_bits(x.to_bits() & 1 << 63);
    }
    f64::from_bits(x.to_bits() & !((1u64 << (52 - power)) - 1))
}
pub fn floor(x: f64) -> f64 {
    let whole = trunc(x);
    if whole > x { whole - 1.0 } else { whole }
}
pub fn ceil(x: f64) -> f64 {
    let whole = trunc(x);
    if whole < x { whole + 1.0 } else { whole }
}
/// Как `Math.round`: половина округляется вверх, −0,3 даёт −0.
pub fn round(x: f64) -> f64 {
    if !(abs(x) < 4503599627370496.0) {
        return x;
    }
    let below = floor(x);
    let near = if x - below >= 0.5 { below + 1.0 } else { below };
    if near == 0.0 && x.to_bits() >> 63 != 0 { -0.0 } else { near }
}
/// x · 2ⁿ
pub fn scale(x: f64, power: i32) -> f64 {
    let (mut x, mut power) = (x, power);
    while power > 1000 {
        x *= f64::from_bits(2023 << 52);
        power -= 1000;
    }
    while power < -1000 {
        x *= f64::from_bits(23 << 52);
        power += 1000;
    }
    x * f64::from_bits(((1023 + power) as u64) << 52)
}
/// Число как m·2ⁿ, где m от 1 до 2.
fn split(x: f64) -> (f64, i32) {
    let (x, more) = if x < 2.3e-308 { (x * 18014398509481984.0, -54) } else { (x, 0) };
    let bits = x.to_bits();
    (f64::from_bits(bits & ((1 << 52) - 1) | 1023 << 52), (bits >> 52 & 0x7FF) as i32 - 1023 + more)
}
/// Корень 32-битного дробного числа одной командой: у процессора платы сопроцессор только для таких.
#[inline(always)]
fn sqrt_short(x: f32) -> f32 {
    #[cfg(target_arch = "riscv32")]
    {
        let root;
        // SAFETY: команда читает один регистр и пишет один.
        unsafe { core::arch::asm!("fsqrt.s {}, {}", out(freg) root, in(freg) x, options(pure, nomem, nostack)) };
        root
    }
    #[cfg(target_arch = "x86_64")]
    {
        // SAFETY: такие команды есть у любого 64-битного процессора ПК.
        unsafe { core::arch::x86_64::_mm_cvtss_f32(core::arch::x86_64::_mm_sqrt_ss(core::arch::x86_64::_mm_set_ss(x))) }
    }
}
/// Корень с точностью до последнего знака.
///
/// Сопроцессор сразу даёт 24 верных двоичных знака из 53. Дальше приём Ньютона: ошибка корня — это (x − корень²) / (2 · корень), и
/// каждая такая поправка удваивает число верных знаков. Считаем в целых числах: они точные.
pub fn sqrt(x: f64) -> f64 {
    if x.is_nan() || x < 0.0 {
        return f64::NAN;
    }
    if x == 0.0 || x.is_infinite() {
        return x;
    }
    let (mantissa, mut power) = split(x);
    let mut whole = mantissa.to_bits() & ((1 << 52) - 1) | 1 << 52;
    if power & 1 != 0 {
        whole <<= 1;
        power -= 1;
    }
    // Ищем целую часть корня из whole · 2⁵⁴: в ней 54 знака, на один больше, чем нужно, — для округления.
    let near = sqrt_short(whole as f32) as u32 as u64 >> 3;
    let rest = whole as i64 - (near * near << 6) as i64;
    let mut root = ((near << 30) as i64 + (rest << 23) / near as i64) as u64;
    // Сами числа здесь длиннее 64 битов, но их разность короткая, и младших 64 битов для неё достаточно.
    let target = whole << 54;
    let rest = target.wrapping_sub(root.wrapping_mul(root)) as i64;
    root = (root as i64 + (rest as f32 / (root as f32 * 2.0)) as i64) as u64;
    let mut rest = target.wrapping_sub(root.wrapping_mul(root)) as i64;
    while rest < 0 {
        root -= 1;
        rest += 2 * root as i64 + 1;
    }
    while rest > 2 * root as i64 {
        rest -= 2 * root as i64 + 1;
        root += 1;
    }
    scale(((root >> 1) + (root & 1)) as f64, power / 2 - 52)
}
/// Частное с точностью до последнего знака.
///
/// Делить 64-битные дробные числа процессор платы не умеет, а библиотечное деление длинное. Поэтому обратное число к делителю сначала
/// даёт сопроцессор — 22 верных двоичных знака, — одна поправка Ньютона доводит его до 30, и дальше всё идёт умножениями целых чисел:
/// частное собирается из двух кусков по 27 знаков, как при делении столбиком.
pub fn div(a: f64, b: f64) -> f64 {
    const ONE: u64 = 1 << 52;
    let (bits_a, bits_b) = (a.to_bits(), b.to_bits());
    let (power_a, power_b) = ((bits_a >> 52) as i32 & 0x7FF, (bits_b >> 52) as i32 & 0x7FF);
    let mut power = power_a - power_b + 1023;
    // Нули, бесконечности и числа у самых краёв встречаются редко: их считает библиотека.
    if power_a == 0 || power_b == 0 || power_a == 0x7FF || power_b == 0x7FF || power <= 1 || power >= 0x7FE {
        return a / b;
    }
    let (mut up, down) = (bits_a & (ONE - 1) | ONE, bits_b & (ONE - 1) | ONE);
    if up < down {
        up <<= 1;
        power -= 1;
    }
    // Обратное число к делителю, умноженное на 2³²; оно чуть меньше настоящего, но никогда не больше.
    let first = (36_028_788_429_029_376.0 / (down >> 29) as u32 as f32) as u32;
    // Прибавка единицы может дать и 33-й знак: у делителя 4294967295 старшие 32 — сплошь единицы.
    let wide = (down >> 21) + 1;
    let miss = ((1i64 << 63) as u64).wrapping_sub(wide * first as u64) as i64;
    let back = (first as i64 + (first as i64 * (miss >> 20) >> 43)) as u32;
    // Каждый кусок частного тоже не больше настоящего, поэтому остаток не бывает отрицательным. Сами произведения длиннее 64 битов,
    // но разность короткая, и младших 64 битов для неё достаточно.
    let piece = |rest: u64| (((rest >> 22) as u32 as u64 * back as u64) >> 35) as u32;
    let high = piece(up);
    let rest = (up << 27).wrapping_sub((high as u64).wrapping_mul(down));
    let low = piece(rest);
    let mut rest = (rest << 27).wrapping_sub((low as u64).wrapping_mul(down));
    let mut whole = ((high as u64) << 27) + low as u64;
    while rest >= down {
        rest -= down;
        whole += 1;
    }
    // Два лишних знака внизу говорят, куда округлять; ровно посередине — к чётному.
    let extra = whole & 3;
    let mut whole = whole >> 2;
    if extra == 3 || extra == 2 && (rest != 0 || whole & 1 != 0) {
        whole += 1;
    }
    // Прибавка единицы могла перейти в порядок числа — это и есть верный ответ.
    f64::from_bits((bits_a ^ bits_b) & 1 << 63 | ((power as u64 - 1) << 52).wrapping_add(whole))
}
/// Остаток от деления, со знаком делимого.
pub fn modulo(a: f64, b: f64) -> f64 {
    a % b
}
/// Угол без полных четвертей: остаток (двумя частями) и номер четверти.
fn quarters(x: f64) -> (f64, f64, i32) {
    let count = round(x * core::f64::consts::FRAC_2_PI);
    // π/2 тремя кусками: первый короткий, поэтому его произведение на число четвертей точное.
    let (a, b, c) = (1.570_796_326_734_125_614_17, 6.077_100_506_303_965_976_60e-11, 2.022_266_248_795_950_731_1e-21);
    let first = x - count * a;
    let step = count * b;
    let near = first - step;
    let tail = (first - near) - step - count * c;
    let sum = near + tail;
    (sum, (near - sum) + tail, (count % 4.0) as i32 & 3)
}
fn sin_part(x: f64, tail: f64) -> f64 {
    let z = x * x;
    let r = 8.333_333_333_322_489_461_24e-3
        + z * (-1.984_126_982_985_794_931_34e-4
            + z * (2.755_731_370_707_006_767_89e-6 + z * (-2.505_076_025_340_686_341_95e-8 + z * 1.589_690_995_211_550_102_21e-10)));
    let v = z * x;
    x - ((z * (0.5 * tail - v * r) - tail) - v * -1.666_666_666_666_663_243_48e-1)
}
fn cos_part(x: f64, tail: f64) -> f64 {
    let z = x * x;
    let r = z
        * (4.166_666_666_666_660_190_37e-2
            + z * (-1.388_888_888_887_410_957_49e-3
                + z * (2.480_158_728_947_672_941_78e-5
                    + z * (-2.755_731_435_139_066_330_35e-7 + z * (2.087_572_321_298_174_827_90e-9 + z * -1.135_964_755_778_819_482_65e-11)))));
    let half = 0.5 * z;
    let near = 1.0 - half;
    near + (((1.0 - near) - half) + (z * r - x * tail))
}
pub fn sin(x: f64) -> f64 {
    if !x.is_finite() {
        return f64::NAN;
    }
    if x == 0.0 {
        return x;
    }
    let (r, tail, quarter) = quarters(x);
    match quarter {
        0 => sin_part(r, tail),
        1 => cos_part(r, tail),
        2 => -sin_part(r, tail),
        _ => -cos_part(r, tail),
    }
}
pub fn cos(x: f64) -> f64 {
    if !x.is_finite() {
        return f64::NAN;
    }
    let (r, tail, quarter) = quarters(x);
    match quarter {
        0 => cos_part(r, tail),
        1 => -sin_part(r, tail),
        2 => -cos_part(r, tail),
        _ => sin_part(r, tail),
    }
}
pub fn tan(x: f64) -> f64 {
    if x == 0.0 { x } else { sin(x) / cos(x) }
}
pub fn exp(x: f64) -> f64 {
    if x.is_nan() {
        return x;
    }
    if x > 709.782712893384 {
        return f64::INFINITY;
    }
    if x < -745.1332191019411 {
        return 0.0;
    }
    let count = round(x * core::f64::consts::LOG2_E);
    let (hi, lo) = (x - count * LN2_HI, count * LN2_LO);
    let r = hi - lo;
    let t = r * r;
    let c = r
        - t * (1.666_666_666_666_660_190_37e-1
            + t * (-2.777_777_777_701_559_338_42e-3
                + t * (6.613_756_321_437_934_361_17e-5 + t * (-1.653_390_220_546_525_153_90e-6 + t * 4.138_136_797_057_238_460_39e-8))));
    scale(1.0 - ((lo - (r * c) / (2.0 - c)) - hi), count as i32)
}
pub fn log(x: f64) -> f64 {
    if x.is_nan() || x < 0.0 {
        return f64::NAN;
    }
    if x == 0.0 {
        return f64::NEG_INFINITY;
    }
    if x.is_infinite() {
        return x;
    }
    let (mut m, mut k) = split(x);
    if m > core::f64::consts::SQRT_2 {
        m *= 0.5;
        k += 1;
    }
    let f = m - 1.0;
    let s = f / (2.0 + f);
    let (z, k) = (s * s, k as f64);
    let r = z
        * (6.666_666_666_666_735_130e-1
            + z * (3.999_999_999_940_941_908e-1
                + z * (2.857_142_874_366_239_149e-1
                    + z * (2.222_219_843_214_978_396e-1
                        + z * (1.818_357_216_161_805_012e-1 + z * (1.531_383_769_920_937_332e-1 + z * 1.479_819_860_511_658_591e-1))))));
    let half = 0.5 * f * f;
    k * LN2_HI - ((half - (s * (half + r) + k * LN2_LO)) - f)
}
pub fn log2(x: f64) -> f64 {
    if x > 0.0 && x.is_finite() {
        let (m, k) = split(x);
        if m == 1.0 {
            return k as f64;
        }
    }
    log(x) * core::f64::consts::LOG2_E
}
pub fn log10(x: f64) -> f64 {
    let near = log(x) * core::f64::consts::LOG10_E;
    let whole = round(near);
    if abs(near - whole) < 1e-9 && abs(whole) < 308.0 && pow(10.0, whole) == x { whole } else { near }
}
pub fn pow(x: f64, y: f64) -> f64 {
    if y == 0.0 {
        return 1.0;
    }
    if x.is_nan() || y.is_nan() || (abs(x) == 1.0 && y.is_infinite()) {
        return f64::NAN;
    }
    if y.is_infinite() {
        return if (abs(x) > 1.0) == (y > 0.0) { f64::INFINITY } else { 0.0 };
    }
    let whole = trunc(y) == y;
    let odd = whole && abs(y) < 9007199254740992.0 && y % 2.0 != 0.0;
    if x == 0.0 || x.is_infinite() {
        let size = if (x == 0.0) == (y > 0.0) { 0.0 } else { f64::INFINITY };
        return if odd && x.to_bits() >> 63 != 0 { -size } else { size };
    }
    if whole && abs(y) <= 1100.0 {
        // Целая степень — умножениями: 10³ и 2³² выходят точными.
        let (mut left, mut base, mut result) = (abs(y) as u32, x, 1.0);
        while left > 0 {
            if left & 1 != 0 {
                result *= base;
            }
            left >>= 1;
            if left > 0 {
                base *= base;
            }
        }
        if y > 0.0 {
            return result;
        }
        if result.is_finite() {
            return 1.0 / result;
        }
        return pow(x, trunc(y / 2.0)) * pow(x, y - trunc(y / 2.0));
    }
    if x < 0.0 && !whole {
        return f64::NAN;
    }
    if y == 0.5 {
        return sqrt(x);
    }
    let size = exp(y * log(abs(x)));
    if x < 0.0 && odd { -size } else { size }
}
pub fn atan(x: f64) -> f64 {
    if x.is_nan() {
        return x;
    }
    let size = abs(x);
    let sign = if x.to_bits() >> 63 != 0 { -1.0 } else { 1.0 };
    if size > 1e17 {
        return sign * core::f64::consts::FRAC_PI_2;
    }
    let (r, hi, lo) = if size < 0.4375 {
        (size, 0.0, 0.0)
    } else if size < 0.6875 {
        ((2.0 * size - 1.0) / (2.0 + size), 4.636_476_090_008_060_935_15e-1, 2.269_877_745_296_168_709_24e-17)
    } else if size < 1.1875 {
        ((size - 1.0) / (size + 1.0), 7.853_981_633_974_482_789_99e-1, 3.061_616_997_868_383_017_93e-17)
    } else if size < 2.4375 {
        ((size - 1.5) / (1.0 + 1.5 * size), 9.827_937_232_473_290_540_82e-1, 1.390_331_103_123_099_845_16e-17)
    } else {
        (-1.0 / size, 1.570_796_326_794_896_558_00, 6.123_233_995_736_766_035_87e-17)
    };
    let z = r * r;
    let w = z * z;
    let a = z
        * (3.333_333_333_333_293_180_27e-1
            + w * (1.428_571_427_250_346_637_11e-1
                + w * (9.090_887_133_436_506_561_96e-2
                    + w * (6.661_073_137_387_531_206_69e-2 + w * (4.976_877_994_615_932_360_17e-2 + w * 1.628_582_011_536_578_236_23e-2)))));
    let b = w
        * (-1.999_999_999_987_648_324_76e-1
            + w * (-1.111_111_040_546_235_578_80e-1
                + w * (-7.691_876_205_044_829_994_95e-2 + w * (-5.833_570_133_790_573_486_45e-2 + w * -3.653_157_274_421_691_552_70e-2))));
    sign * if hi == 0.0 { r - r * (a + b) } else { hi - ((r * (a + b) - lo) - r) }
}
pub fn atan2(y: f64, x: f64) -> f64 {
    if x.is_nan() || y.is_nan() {
        return f64::NAN;
    }
    let left = x.to_bits() >> 63 != 0;
    let sign = if y.to_bits() >> 63 != 0 { -1.0 } else { 1.0 };
    if y == 0.0 {
        return if left { sign * PI } else { y };
    }
    if x == 0.0 {
        return sign * PI / 2.0;
    }
    if x.is_infinite() {
        let angle = if y.is_infinite() { PI / 4.0 } else { 0.0 };
        return sign * if left { PI - angle } else { angle };
    }
    if y.is_infinite() {
        return sign * PI / 2.0;
    }
    let angle = atan(abs(y / x));
    sign * if left { PI - (angle - 1.224_646_799_147_353_207_2e-16) } else { angle }
}
pub fn asin(x: f64) -> f64 {
    if abs(x) > 1.0 { f64::NAN } else if x == 0.0 { x } else { atan2(x, sqrt((1.0 - x) * (1.0 + x))) }
}
pub fn acos(x: f64) -> f64 {
    if abs(x) > 1.0 { f64::NAN } else { atan2(sqrt((1.0 - x) * (1.0 + x)), x) }
}
pub fn cbrt(x: f64) -> f64 {
    if x == 0.0 || !x.is_finite() {
        return x;
    }
    let mut near = exp(log(abs(x)) / 3.0);
    near -= (near * near * near - abs(x)) / (3.0 * near * near);
    if x < 0.0 { -near } else { near }
}
pub fn expm1(x: f64) -> f64 {
    if abs(x) < 1e-5 { x + x * x / 2.0 + x * x * x / 6.0 } else { exp(x) - 1.0 }
}
pub fn log1p(x: f64) -> f64 {
    if abs(x) < 1e-5 { x - x * x / 2.0 + x * x * x / 3.0 } else { log(1.0 + x) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn next(seed: &mut u64) -> u64 {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        *seed
    }
    /// Свои деление и корень должны давать те же 64 бита, что и процессор ПК.
    #[test]
    fn same_as_the_processor() {
        let mut seed = 88_172_645_463_325_252;
        let ends = [1.0, 2.0, 3.0, 10.0, 0.1, 1.0 / 3.0, f64::MAX, f64::MIN_POSITIVE, 5e-324, 0.0, -0.0, f64::INFINITY, 4_503_599_627_370_497.0, 9_007_199_254_740_991.0, 1.999_999_999_999_999_8, 1.000_000_000_000_000_2];
        for a in ends {
            for b in ends {
                assert_eq!(div(a, b).to_bits() << 1, (a / b).to_bits() << 1, "{a:e} / {b:e}");
            }
            assert_eq!(sqrt(a).to_bits(), a.sqrt().to_bits(), "sqrt {a:e}");
        }
        for turn in 0..4_000_000u64 {
            let (mut a, mut b) = (next(&mut seed), next(&mut seed));
            match turn & 7 {
                // Короткие числа, целые числа и почти одинаковые — на них ошибки округления виднее всего.
                0 => (a, b) = (((a >> 40) as f64).to_bits(), ((b >> 44 | 1) as f64).to_bits()),
                1 => b = a ^ (b & 7),
                2 => (a, b) = (a | (1 << 40) - 1, b | (1 << 44) - 1),
                3 => (a, b) = (a & !((1 << 40) - 1), b & !((1 << 30) - 1)),
                4 => (a, b) = (a & !(0x7FF << 52) | 1023 << 52, b & !(0x7FF << 52) | 1023 << 52 | 0xF_FFFF << 32),
                _ => {}
            }
            let (a, b) = (f64::from_bits(a), f64::from_bits(b));
            let (own, real) = (div(a, b), a / b);
            assert!(own.to_bits() == real.to_bits() || own.is_nan() && real.is_nan(), "{a:e} / {b:e}: {own:e}, not {real:e}");
            let (own, real) = (sqrt(abs(a)), abs(a).sqrt());
            assert!(own.to_bits() == real.to_bits() || own.is_nan() && real.is_nan(), "sqrt {a:e}: {own:e}, not {real:e}");
        }
    }
}
