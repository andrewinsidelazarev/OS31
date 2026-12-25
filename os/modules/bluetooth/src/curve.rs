//! Лежит ли точка на кривой P-256.
//!
//! При сопряжении устройство присылает свой открытый ключ — точку кривой. Умножает её на наше секретное число драйвер crypto, и он
//! верит точке на слово. А подставная точка, не с этой кривой, выдала бы по ответам наш секрет. Поэтому сначала проверить:
//! y² = x³ − 3x + b, всё по модулю p. Числа не секретные, и считать их можно самым простым способом.
use core::cmp::Ordering;

/// 256-битное число: восемь слов, младшее — первым.
type Number = [u32; 8];
const P: Number = [0xFFFF_FFFF, 0xFFFF_FFFF, 0xFFFF_FFFF, 0, 0, 0, 1, 0xFFFF_FFFF];
const B: Number = [0x27D2_604B, 0x3BCE_3C3E, 0xCC53_B0F6, 0x651D_06B0, 0x7698_86BC, 0xB3EB_BD55, 0xAA3A_93E7, 0x5AC6_35D8];

fn compare(a: &Number, b: &Number) -> Ordering {
    a.iter().rev().cmp(b.iter().rev())
}
fn subtract(a: &mut Number, b: &Number) {
    let mut borrow = false;
    for (x, y) in a.iter_mut().zip(b) {
        let (first, one) = x.overflowing_sub(*y);
        let (second, two) = first.overflowing_sub(borrow.into());
        (*x, borrow) = (second, one | two);
    }
}
fn add(a: &Number, b: &Number) -> Number {
    let (mut sum, mut carry) = ([0; 8], 0u64);
    for i in 0..8 {
        carry += u64::from(a[i]) + u64::from(b[i]);
        sum[i] = carry as u32;
        carry >>= 32;
    }
    if carry != 0 || compare(&sum, &P) != Ordering::Less {
        subtract(&mut sum, &P);
    }
    sum
}
/// Умножение сложением: по разрядам, со старшего.
fn multiply(a: &Number, b: &Number) -> Number {
    let mut out = [0; 8];
    for bit in (0..256).rev() {
        out = add(&out, &out);
        if b[bit / 32] >> (bit % 32) & 1 != 0 {
            out = add(&out, a);
        }
    }
    out
}

/// `point` — X и Y, младший байт — первый.
pub fn holds(point: &[u8; 64]) -> bool {
    let number = |from: usize| -> Number { core::array::from_fn(|i| u32::from_le_bytes(core::array::from_fn(|j| point[from + 4 * i + j]))) };
    let (x, y) = (number(0), number(32));
    if compare(&x, &P) != Ordering::Less || compare(&y, &P) != Ordering::Less {
        return false;
    }
    // y² + 3x = x³ + b — то же самое, но без вычитания.
    let cube = multiply(&multiply(&x, &x), &x);
    add(&multiply(&y, &y), &add(&add(&x, &x), &x)) == add(&cube, &B)
}
