//! Обратное преобразование: частоты блока → его звук. Так хранят музыку Vorbis, AAC и почти все, кто сжимает звук. Блок бывает от 64 до 8192
//! отсчётов, частот в нём вдвое меньше.
//!
//! Прямой счёт — это «каждую частоту на каждый отсчёт», миллионы умножений на блок. Короткий путь известен с шестидесятых: сумма
//! косинусов складывается из быстрого преобразования Фурье вчетверо меньшего размера, с поворотом чисел до него и после.
use core::f32::consts::PI;
use os::{
    Result,
    alloc::vec::Vec,
    codec::room,
    float::{cos, fma, fms, sin},
};

/// Число из двух половин: на плоскости это точка, а умножение — поворот.
pub type Point = (f32, f32);
#[inline(always)]
pub fn turn(a: Point, by: Point) -> Point {
    (fms(a.0, by.0, a.1 * by.1), fma(a.0, by.1, a.1 * by.0))
}

/// Быстрое преобразование Фурье: `count` точек, степень двойки.
pub struct Fourier {
    /// Повороты: окружность, разделённая на `count` частей.
    inside: Vec<Point>,
    /// Повороты первого прохода: в нём группа — это всего одна четвёрка точек, и собирать их каждый раз дольше, чем считать.
    first: Vec<[Point; 3]>,
}
impl Fourier {
    pub fn new(count: usize) -> Result<Fourier> {
        let mut inside: Vec<Point> = room(count)?;
        for (at, one) in inside.iter_mut().enumerate() {
            let angle = 2.0 * PI * at as f32 / count as f32;
            *one = (cos(angle), -sin(angle));
        }
        let first = (0..count / 4).map(|group| [inside[group], inside[2 * group], inside[3 * group]]).collect();
        Ok(Fourier { inside, first })
    }
    /// Точки берёт из первого списка и туда же кладёт ответ; второй — черновик.
    pub fn run(&self, work: &mut [Vec<Point>; 2]) {
        let [now, next] = work;
        next.resize(now.len(), (0.0, 0.0)); // что в черновике, всё равно: каждое число в нём запишется заново
        let (mut left, mut step) = (self.inside.len(), 1);
        if left > 4 {
            let quarter = left / 4;
            let (a, rest) = now.split_at(quarter);
            let (b, rest) = rest.split_at(quarter);
            let (c, d) = rest.split_at(quarter);
            for ((((a, b), (c, d)), by), to) in a.iter().zip(b).zip(c.iter().zip(d)).zip(&self.first).zip(next.chunks_exact_mut(4)) {
                let all = four(*a, *b, *c, *d);
                (to[0], to[1], to[2], to[3]) = (all.0, turn(all.1, by[0]), turn(all.2, by[1]), turn(all.3, by[2]));
            }
            core::mem::swap(now, next);
            (left, step) = (quarter, 4);
        }
        // Сразу по четыре: из четырёх преобразований вчетверо меньше складывается одно. Готовые числа каждый раз ложатся по порядку.
        while left > 2 {
            let quarter = now.len() / 4;
            let (a, rest) = now.split_at(quarter);
            let (b, rest) = rest.split_at(quarter);
            let (c, d) = rest.split_at(quarter);
            let from = a.chunks_exact(step).zip(b.chunks_exact(step)).zip(c.chunks_exact(step).zip(d.chunks_exact(step)));
            for (group, (((a, b), (c, d)), to)) in from.zip(next.chunks_exact_mut(4 * step)).enumerate() {
                let (first, rest) = to.split_at_mut(step);
                let (second, rest) = rest.split_at_mut(step);
                let (third, fourth) = rest.split_at_mut(step);
                let places = first.iter_mut().zip(second).zip(third.iter_mut().zip(fourth));
                let points = a.iter().zip(b).zip(c.iter().zip(d)).zip(places);
                if group == 0 {
                    // Здесь все повороты — на нуль: умножать незачем. В последнем проходе других групп и нет.
                    for (((a, b), (c, d)), ((first, second), (third, fourth))) in points {
                        (*first, *second, *third, *fourth) = four(*a, *b, *c, *d);
                    }
                    continue;
                }
                let by = (self.inside[group * step], self.inside[2 * group * step], self.inside[3 * group * step]);
                for (((a, b), (c, d)), ((first, second), (third, fourth))) in points {
                    let all = four(*a, *b, *c, *d);
                    (*first, *second, *third, *fourth) = (all.0, turn(all.1, by.0), turn(all.2, by.1), turn(all.3, by.2));
                }
            }
            core::mem::swap(now, next);
            (left, step) = (left / 4, step * 4);
        }
        if left == 2 {
            let ((a, b), (sums, rests)) = (now.split_at(step), next.split_at_mut(step));
            for ((a, b), (sum, rest)) in a.iter().zip(b).zip(sums.iter_mut().zip(rests)) {
                (*sum, *rest) = ((a.0 + b.0, a.1 + b.1), (a.0 - b.0, a.1 - b.1));
            }
            core::mem::swap(now, next);
        }
    }
}
/// Четыре точки через одну четверть круга: их преобразование — одни сложения.
#[inline(always)]
fn four(a: Point, b: Point, c: Point, d: Point) -> (Point, Point, Point, Point) {
    let (even, other) = ((a.0 + c.0, a.1 + c.1), (a.0 - c.0, a.1 - c.1));
    let (odd, cross) = ((b.0 + d.0, b.1 + d.1), (b.1 - d.1, d.0 - b.0));
    ((even.0 + odd.0, even.1 + odd.1), (other.0 + cross.0, other.1 + cross.1), (even.0 - odd.0, even.1 - odd.1), (other.0 - cross.0, other.1 - cross.1))
}

/// Всё, что считается один раз для блоков одного размера.
pub struct Waves {
    /// Отсчётов в блоке.
    pub size: usize,
    /// Повороты до и после преобразования.
    around: Vec<Point>,
    fourier: Fourier,
}
impl Waves {
    pub fn new(size: usize) -> Result<Waves> {
        let (half, quarter) = (size / 2, size / 4);
        let mut waves = Waves { size, around: room(quarter)?, fourier: Fourier::new(quarter)? };
        for (at, one) in waves.around.iter_mut().enumerate() {
            let angle = PI * (8 * at + 1) as f32 / (8 * half) as f32;
            *one = (cos(angle), -sin(angle));
        }
        Ok(waves)
    }
    /// `lines` — частоты, их половина блока; на их же место ложится середина звука. Остальное в блоке — её отражения (см. [`Waves::sample`]).
    pub fn sound(&self, lines: &mut [f32], work: &mut [Vec<Point>; 2]) {
        let lines = &mut lines[..self.size / 2];
        work[0].resize(self.around.len(), (0.0, 0.0));
        // Чётные частоты берём с начала, нечётные — с конца: пара за парой.
        for (((to, by), front), back) in work[0].iter_mut().zip(&self.around).zip(lines.chunks_exact(2)).zip(lines.rchunks_exact(2)) {
            *to = turn((front[0], back[1]), *by);
        }
        self.fourier.run(work);
        // И кладём так же. Две точки — из начала и из конца — дают четыре соседних места: два с начала и два с конца.
        let (half, middle) = (self.around.len() / 2, self.size / 4);
        let ((first, last), (first_by, last_by), (front, back)) = (work[0].split_at(half), self.around.split_at(half), lines.split_at_mut(middle));
        let (first, last) = (first.iter().zip(first_by), last.iter().zip(last_by).rev());
        for (((one, one_by), (two, two_by)), (front, back)) in first.zip(last).zip(front.chunks_exact_mut(2).zip(back.rchunks_exact_mut(2))) {
            let (one, two) = (turn(*one, *one_by), turn(*two, *two_by));
            (front[0], front[1], back[0], back[1]) = (one.0, -two.1, two.0, -one.1);
        }
    }
    /// Отсчёт блока по его середине, которую посчитал [`Waves::sound`]: начало и конец блока — её отражения.
    #[inline(always)]
    pub fn sample(&self, middle: &[f32], at: usize) -> f32 {
        let quarter = self.size / 4;
        if at < quarter {
            middle[at + quarter]
        } else if at < 3 * quarter {
            -middle[3 * quarter - 1 - at]
        } else {
            -middle[at - 3 * quarter]
        }
    }
}
