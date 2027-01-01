//! Фильтры, которые делят звук на 64 полосы частот и собирают обратно (в стандарте — QMF).
//!
//! HE-AAC кладёт в файл только нижнюю половину частот и с половиной отсчётов. Чтобы дорисовать верхнюю, звук раскладывают на полосы: каждые
//! 32 отсчёта превращаются в один СТОЛБИК — по числу на каждую из 32 полос. Над ними дорисовывают ещё 32, и из столбика в 64 полосы
//! собирают 64 отсчёта — вдвое больше, чем было.
//!
//! Число полосы — пара: сила и сдвиг волны. Прямой счёт дорог, поэтому и здесь работает быстрое преобразование Фурье. Из 64 отсчётов на
//! входе делаем 32 пары (второй половиной служат мнимые части), а нечётные полосы — это отражения чётных.
use crate::{
    tables::WINDOW,
    waves::{Fourier, Point, turn},
};
use core::f32::consts::PI;
use os::{
    Result,
    alloc::{boxed::Box, vec::Vec},
    float::{cos, fma, sin},
};

pub const BANDS: usize = 64;
/// Столбиков в кадре.
pub const SLOTS: usize = 32;
pub type Slot = [Point; BANDS];

fn point(angle: f32) -> Point {
    (cos(angle), sin(angle))
}

pub struct Filters {
    /// Окно разбора: пять его кусков по 64 числа.
    thin: Box<[f32; 320]>,
    /// Окно сборки, разложенное так, как оно нужно: у каждого из 64 отсчётов — десять чисел подряд.
    window: Vec<[f32; 10]>,
    small: Fourier,
    large: Fourier,
    /// Повороты до и после преобразований: для разбора и для сборки.
    split: [Vec<Point>; 2],
    merge: [Vec<Point>; 2],
    work: [Vec<Point>; 2],
}
impl Filters {
    pub fn new() -> Result<Filters> {
        // Вторая половина окна — отражение первой; только два числа в ней стоят с обратным знаком.
        let whole = |at: usize| WINDOW[if at > 320 { 640 - at } else { at }] * if at == 384 || at == 512 { -1.0 } else { 1.0 };
        let window = (0..64).map(|at| core::array::from_fn(|part| whole(64 * part + at))).collect();
        let turns = |count: usize, angle: fn(f32) -> f32| (0..count).map(|at| point(angle(at as f32))).collect::<Vec<Point>>();
        let mut filters = Filters {
            thin: Box::new(core::array::from_fn(|at| whole(2 * at))),
            window,
            small: Fourier::new(32)?,
            large: Fourier::new(64)?,
            split: [turns(32, |at| PI * at / 64.0), turns(32, |at| -PI * (at + 0.5) / 128.0)],
            // 255 оборотов полосы — много: остаток считаем целыми числами, иначе у синуса не хватит точности.
            merge: [(0..64).map(|at| point(-PI * (255 * (2 * at + 1) % 512) as f32 / 256.0)).collect(), turns(64, |at| PI * at / 128.0)],
            work: [Vec::new(), Vec::new()],
        };
        // Считают здесь в громкостях шестнадцатиразрядного звука, а приходит и уходит он от -1 до 1.
        filters.split[1].iter_mut().for_each(|one| *one = (one.0 * 65536.0, one.1 * 65536.0));
        filters.merge[0].iter_mut().for_each(|one| *one = (one.0 / 64.0 / 32768.0, one.1 / 64.0 / 32768.0));
        Ok(filters)
    }
    /// Разделить. `sound` — 288 прежних отсчётов и за ними новые; `slot` — который по счёту столбик.
    pub fn split(&mut self, sound: &[f32], slot: usize, out: &mut [Point; 32]) {
        let window = &*self.thin;
        let Some(sound) = sound.get(32 * slot..).and_then(<[f32]>::first_chunk::<320>) else { return };
        // Пять кусков прошлого, умноженных на окно, складываются в один.
        let sum = |at: usize| {
            let (one, two) = (sound[319 - at] * window[at], sound[255 - at] * window[64 + at]);
            let (one, two) = (fma(sound[191 - at], window[128 + at], one), fma(sound[127 - at], window[192 + at], two));
            fma(sound[63 - at], window[256 + at], one) + two
        };
        self.work[0].resize(32, (0.0, 0.0));
        for (at, (to, by)) in (0..32).zip(self.work[0].iter_mut().zip(&self.split[0])) {
            let (re, im) = turn((sum(at), sum(at + 32)), *by);
            *to = (im, re); // обратное преобразование — это прямое, у которого поменяли местами половинки чисел
        }
        self.small.run(&mut self.work);
        // Чётные полосы стоят в ответе с начала, нечётные — с конца и отражены.
        let pairs = self.work[0].iter().zip(self.work[0].iter().rev());
        for ((out, by), (even, odd)) in out.chunks_exact_mut(2).zip(self.split[1].chunks_exact(2)).zip(pairs) {
            (out[0], out[1]) = (turn((even.1, even.0), by[0]), turn((odd.1, -odd.0), by[1]));
        }
    }
    pub fn merge_all(&mut self, slots: &[Slot], past: &mut Merge, out: &mut [f32]) {
        slots.iter().zip(out.chunks_exact_mut(64)).for_each(|(slot, out)| self.merge(slot, past, out));
    }
    /// Собрать 64 отсчёта.
    fn merge(&mut self, slot: &Slot, past: &mut Merge, out: &mut [f32]) {
        self.work[0].resize(64, (0.0, 0.0));
        let (front, back) = self.work[0].split_at_mut(32);
        for ((bands, by), (front, back)) in slot.chunks_exact(2).zip(self.merge[0].chunks_exact(2)).zip(front.iter_mut().zip(back.iter_mut().rev())) {
            let (even, odd) = (turn(bands[0], by[0]), turn(bands[1], by[1]));
            (*front, *back) = ((even.1, even.0), (-odd.1, odd.0));
        }
        self.large.run(&mut self.work);
        past.now = (past.now + 9) % 10;
        let now = past.now;
        for ((((out, value), by), window), row) in out.iter_mut().zip(&self.work[0]).zip(&self.merge[1]).zip(&self.window).zip(&mut past.rows) {
            let (re, im) = turn((value.1, value.0), *by);
            let Some(row) = row[now..].first_chunk_mut::<31>() else { return };
            (row[0], row[10], row[20], row[30]) = (re, re, -im, -im);
            // Из чётных столбиков берётся первая половина, из нечётных — вторая.
            let one = fma(row[2], window[2], row[0] * window[0]);
            let two = fma(row[23], window[3], row[21] * window[1]);
            let (one, two) = (fma(row[4], window[4], one), fma(row[25], window[5], two));
            let (one, two) = (fma(row[6], window[6], one), fma(row[27], window[7], two));
            *out = fma(row[8], window[8], one) + fma(row[29], window[9], two);
        }
    }
}

/// Десять последних столбиков для сборки: по кругу, самый свежий — `now`. У каждого из 64 отсчётов своя строка: в ней двадцать чисел первой
/// половины и двадцать второй. Каждое записано дважды, через десять мест: тогда десять последних всегда лежат подряд, с любого места круга.
#[derive(Clone)]
pub struct Merge {
    rows: Vec<[f32; 40]>,
    now: usize,
}
impl Merge {
    pub fn new() -> Merge {
        Merge { rows: os::alloc::vec![[0.0; 40]; 64], now: 0 }
    }
}
