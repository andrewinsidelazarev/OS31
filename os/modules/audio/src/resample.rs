//! Пересчёт частоты: из 44100 отсчётов в секунду сделать 48000 или наоборот.
//!
//! Между известными отсчётами звук не прямая линия, а плавная кривая, и по соседним отсчётам её можно восстановить. Новый отсчёт — это сумма
//! соседних, умноженных на числа из таблицы: чем дальше сосед, тем число меньше. Таблица — функция sinc, прижатая к нулю по краям (окно
//! Кайзера). Новый отсчёт может встать в любом месте между старыми, поэтому таблиц 64, на каждую долю промежутка; между ними — прямая.
//! Ошибка от этой прямой — меньше одной десятитысячной, на 80 децибел тише звука. Таблиц больше — точнее, но они перестают помещаться
//! в кэш процессора, и он ждёт память дольше, чем считает.
//!
//! Частоту понижаем — надо убрать звуки, которые в новую не помещаются: иначе они вернутся свистом. Для этого кривая просто шире.
use os::{
    alloc::{vec, vec::Vec},
    fma,
};

/// Кадр: левый и правый отсчёт. Полная громкость — от -1 до 1.
pub type Frame = [f32; 2];

const BITS: u32 = 6;
const PARTS: usize = 1 << BITS;
/// Соседей с каждой стороны, когда частота не понижается.
const HALF: f32 = 16.0;
/// Форма окна: чужие частоты тише нужных на 70 децибел.
const SHAPE: f32 = 7.0;

pub struct Filter {
    /// Скольких соседей складывать.
    pub size: usize,
    rows: Vec<f32>,
}

impl Filter {
    /// `step` — сколько старых кадров приходится на один новый. `edge` — какую часть полосы оставить: 1 — всю.
    pub fn new(step: f32, edge: f32) -> Filter {
        let wide = step.max(1.0);
        let half = ceil(HALF * wide).next_multiple_of(2);
        let (size, band) = (half * 2, edge / wide);
        let mut rows = vec![0.0; (PARTS + 1) * size];
        for (part, row) in rows.chunks_mut(size).enumerate() {
            let mut sum = 0.0;
            for (i, value) in row.iter_mut().enumerate() {
                let far = i as f32 - (half - 1) as f32 - part as f32 / PARTS as f32;
                let side = far / half as f32;
                *value = sinc(far * band) * bessel(SHAPE * root((1.0 - side * side).max(0.0)));
                sum += *value;
            }
            row.iter_mut().for_each(|value| *value /= sum); // постоянный уровень должен остаться собой
        }
        Filter { size, rows }
    }
    /// Новый кадр: на `part` / 2³² правее старого с номером `size / 2 - 1`.
    #[inline]
    pub fn at(&self, old: &[Frame], part: u32) -> Frame {
        let (row, between) = ((part >> (32 - BITS)) as usize * self.size, (part << BITS) as f32 / 4_294_967_296.0);
        let near = &self.rows[row..row + self.size * 2];
        let (first, second) = near.split_at(self.size);
        // Место между двумя таблицами: посчитать по обеим и взять точку на прямой. Сумм восемь, хотя хватило бы четырёх: следующее сложение
        // с той же суммой ждёт, пока кончится прежнее, а так процессор не ждёт. Вместе это в два с половиной раза быстрее простого цикла.
        let mut sums = [0.0; 8];
        for ((old, first), second) in old[..self.size].as_chunks::<4>().0.iter().zip(first.as_chunks::<4>().0).zip(second.as_chunks::<4>().0) {
            let mut add = |place: usize, sum: usize| {
                let [left, right] = old[place];
                sums[sum] = fma(left, first[place], sums[sum]);
                sums[sum + 1] = fma(right, first[place], sums[sum + 1]);
                sums[sum + 2] = fma(left, second[place], sums[sum + 2]);
                sums[sum + 3] = fma(right, second[place], sums[sum + 3]);
            };
            // Четыре соседа подряд, без цикла: сам компилятор его не разворачивает, и половина времени уходила бы на счёт витков.
            add(0, 0);
            add(1, 4);
            add(2, 0);
            add(3, 4);
        }
        let [left, right, left_next, right_next] = [sums[0] + sums[4], sums[1] + sums[5], sums[2] + sums[6], sums[3] + sums[7]];
        [left + (left_next - left) * between, right + (right_next - right) * between]
    }
}

// ---- Математика: в ядре языка этих функций нет ----

fn ceil(x: f32) -> usize {
    let whole = x as usize;
    if whole as f32 == x { whole } else { whole + 1 }
}
fn root(x: f32) -> f32 {
    let mut guess = if x > 1.0 { x } else { 1.0 };
    for _ in 0..24 {
        guess = (guess + x / guess) / 2.0;
    }
    guess
}
/// sin(πx) / πx
fn sinc(x: f32) -> f32 {
    use core::f32::consts::PI;
    if x.abs() < 1e-4 {
        return 1.0;
    }
    // Синус повторяется: достаточно посчитать его вблизи нуля.
    let whole = (x + if x < 0.0 { -0.5 } else { 0.5 }) as i32;
    let near = (x - whole as f32) * PI;
    let (square, mut term, mut sum) = (near * near, near, near);
    for n in [6.0, 20.0, 42.0, 72.0, 110.0, 156.0] {
        term *= -square / n;
        sum += term;
    }
    (if whole % 2 == 0 { sum } else { -sum }) / (PI * x)
}
/// Функция Бесселя I₀.
fn bessel(x: f32) -> f32 {
    let (mut term, mut sum) = (1.0, 1.0);
    for n in 1..32 {
        term *= x / 2.0 / n as f32;
        sum += term * term;
    }
    sum
}
