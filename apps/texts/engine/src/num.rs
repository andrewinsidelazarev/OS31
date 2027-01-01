//! Мелкая арифметика с дробными числами.
//!
//! В программах для платы нет стандартной библиотеки Rust (`std`), а без неё у числа `f32` нет ни `floor`, ни `sqrt`.
//! Поэтому нужное написано здесь, простыми действиями: так ядро одинаково считает и на ПК, и на плате.

/// Ближайшее целое НЕ БОЛЬШЕ `x`: 2.7 → 2, −2.1 → −3.
#[inline]
pub fn floor(x: f32) -> f32 {
    let whole = x as i32 as f32; // приведение к целому отбрасывает дробь: у отрицательных — в сторону нуля
    if whole > x { whole - 1.0 } else { whole }
}
/// Ближайшее целое НЕ МЕНЬШЕ `x`: 2.1 → 3, −2.7 → −2.
#[inline]
pub fn ceil(x: f32) -> f32 {
    let whole = x as i32 as f32;
    if whole < x { whole + 1.0 } else { whole }
}
/// Округление до ближайшего целого; половина — вверх.
#[inline]
pub fn round(x: f32) -> i32 {
    floor(x + 0.5) as i32
}
#[inline]
pub fn abs(x: f32) -> f32 {
    if x < 0.0 { -x } else { x }
}
/// Квадратный корень способом Ньютона: каждое уточнение удваивает число верных знаков.
/// Первое приближение берём из самого числа: у `f32` порядок лежит в старших битах, и половина порядка — уже почти корень.
pub fn sqrt(x: f32) -> f32 {
    if x <= 0.0 {
        return 0.0;
    }
    let mut root = f32::from_bits((x.to_bits() >> 1) + 0x1FC0_0000);
    for _ in 0..3 {
        root = 0.5 * (root + x / root);
    }
    root
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_numbers() {
        assert_eq!((floor(2.7), floor(-2.1), floor(3.0), floor(-3.0)), (2.0, -3.0, 3.0, -3.0));
        assert_eq!((ceil(2.1), ceil(-2.7), ceil(3.0)), (3.0, -2.0, 3.0));
        assert_eq!((round(2.5), round(2.49), round(-2.5), round(-2.51)), (3, 2, -2, -3));
    }
    #[test]
    fn roots() {
        for x in [0.01f32, 0.5, 1.0, 2.0, 9.0, 1234.5, 1.0e6] {
            assert!((sqrt(x) - x.sqrt()).abs() <= x.sqrt() * 1e-5, "{x}");
        }
        assert_eq!(sqrt(0.0), 0.0);
    }
}
