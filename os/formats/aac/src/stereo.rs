//! Стерео из одного канала (HE-AAC v2, в стандарте — PS).
//!
//! На самых малых скоростях файл хранит один канал — сумму левого и правого — и два ряда чисел о каждой группе частот: насколько левый громче
//! правого и насколько они похожи. По первому числу звук встаёт на своё место между колонками. По второму к нему подмешивается ДВОЙНИК —
//! тот же звук, «размазанный» по времени так, что на слух он тот же, а форма волны другая. Одинаковые волны в двух колонках слышны как точка
//! посередине, разные — как простор.
//!
//! Внизу ухо различает место звука тоньше, чем шаг полос, поэтому три нижние полосы делятся ещё: на шесть, две и две.
use crate::{
    bits::{Bits, Book},
    filters::{Merge, SLOTS, Slot},
    tables::STEREO,
    waves::{Point, turn},
};
use core::f32::consts::{FRAC_1_SQRT_2, PI, SQRT_2};
use os::{
    Error, Result,
    alloc::{vec, vec::Vec},
    float::{atan2, cos, fma, from_decibels, sin, sqrt},
};

/// Групп частот, у которых своё место; полос после деления нижних; у скольких из них двойник делают сложно, а у скольких — задержкой.
const GROUPS: usize = 20;
const LANES: usize = 71;
const SMEARED: usize = 30;
const DELAYED: usize = 42;
const LONGEST: usize = 14;
/// Задержки трёх ступеней размазывания.
const LINKS: [usize; 3] = [3, 4, 5];

type Lane = [Point; SLOTS];
/// Как из звука и двойника сложить левый и правый: четыре множителя.
type Mix = [f32; 4];

pub struct Stereo {
    /// Групп в записи: 10, 20 или 34, и крупность шага. Нет — значит, этого в файле нет.
    place: Option<(usize, bool)>,
    likeness: Option<usize>,
    second_way: bool,
    /// Последние прочитанные числа и отрезки этого кадра: где кончается и какие в нём числа.
    now: ([i8; 34], [i8; 34]),
    parts: Vec<(usize, [i8; 34], [i8; 34])>,
    started: bool,
    mix: [Mix; GROUPS],
    /// Нижние полосы: шесть прежних столбиков, этот кадр и шесть наперёд.
    lows: Vec<[Point; SLOTS + 12]>,
    main: Vec<Lane>,
    twin: Vec<Lane>,
    delays: Vec<[Point; LONGEST + SLOTS]>,
    links: Vec<[[Point; 5 + SLOTS]; 3]>,
    /// Наибольшая недавняя громкость группы, средняя, и на сколько первая бывает выше.
    peak: [f32; GROUPS],
    middle: [f32; GROUPS],
    above: [f32; GROUPS],
    turns: Vec<[Point; 4]>,
    pub merge: Merge,
}
/// Какой группе принадлежит полоса.
fn group(lane: usize) -> usize {
    const FIRST: [u8; 42] = [
        1, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 14, 15, 15, 15, 16, 16, 16, 16, 17, 17, 17, 17, 17, 18, 18, 18, 18, 18, 18, 18, 18, 18, 18, 18,
        18,
    ];
    FIRST.get(lane).map_or(GROUPS - 1, |group| usize::from(*group))
}
impl Stereo {
    pub fn new() -> Result<Stereo> {
        const NIL: Point = (0.0, 0.0);
        let turns = (0..SMEARED).map(|lane| {
            const LOW: [f32; 10] = [-3.0, -1.0, 1.0, 3.0, 5.0, 7.0, 10.0, 14.0, 18.0, 22.0];
            let center = LOW.get(lane).map_or(lane as f32 - 6.5, |eighths| eighths / 8.0);
            [0.39, 0.43, 0.75, 0.347].map(|delay| (cos(PI * delay * center), -sin(PI * delay * center)))
        });
        Ok(Stereo {
            place: None,
            likeness: None,
            second_way: false,
            now: ([0; 34], [0; 34]),
            parts: Vec::new(),
            started: false,
            mix: [[0.0; 4]; GROUPS],
            lows: vec![[NIL; SLOTS + 12]; 3],
            main: vec![[NIL; SLOTS]; LANES],
            twin: vec![[NIL; SLOTS]; LANES],
            delays: vec![[NIL; LONGEST + SLOTS]; LANES],
            links: vec![[[NIL; 5 + SLOTS]; 3]; SMEARED],
            peak: [0.0; GROUPS],
            middle: [0.0; GROUPS],
            above: [0.0; GROUPS],
            turns: turns.collect(),
            merge: Merge::new(),
        })
    }
    /// Известно ли уже, как делить звук. Пока нет — оба канала одинаковы.
    pub fn started(&self) -> bool {
        self.started
    }
    /// В кадре о стерео ничего не сказано: всё остаётся по-прежнему.
    pub fn quiet(&mut self) {
        self.parts.clear();
    }
    pub fn read(&mut self, bits: &mut Bits, books: &[Book], end: usize) {
        self.parts.clear();
        if self.take(bits, books, end).is_err() {
            self.parts.clear();
        }
    }
    fn take(&mut self, bits: &mut Bits, books: &[Book], end: usize) -> Result {
        const COUNTS: [usize; 3] = [10, 20, 34];
        if bits.flag() {
            let mode = |bits: &mut Bits| if bits.flag() { Some(bits.take(3) as usize) } else { None };
            let (place, likeness) = (mode(bits), mode(bits));
            if place.is_some_and(|mode| mode > 5) || likeness.is_some_and(|mode| mode > 5) {
                return Err(Error::BAD_VALUE);
            }
            self.place = place.map(|mode| (COUNTS[mode % 3], mode > 2));
            self.likeness = likeness.map(|mode| COUNTS[mode % 3]);
            self.second_way = likeness.is_some_and(|mode| mode > 2);
            bits.take(1); // сдвиг волн между каналами: добавка, без которой стандарт разрешает играть
            self.started = true;
        }
        if !self.started {
            return Err(Error::NOT_FOUND);
        }
        let uneven = bits.flag();
        let number = bits.take(2) as usize;
        let count = if uneven { number + 1 } else { [0, 1, 2, 4][number] };
        let mut ends = [0; 4];
        for (at, end) in ends[..count].iter_mut().enumerate() {
            *end = if uneven { bits.take(5) as usize + 1 } else { (at + 1) * SLOTS / count };
        }
        if ends[..count].windows(2).any(|pair| pair[0] > pair[1]) {
            return Err(Error::BAD_VALUE);
        }
        let mut parts = [([0; 34], [0; 34]); 4];
        let mut now = self.now;
        now.0 = if self.place.is_some() { now.0 } else { [0; 34] };
        now.1 = if self.likeness.is_some() { now.1 } else { [0; 34] };
        if let Some((bands, fine)) = self.place {
            for part in &mut parts[..count] {
                numbers(bits, books, if fine { 0 } else { 2 }, &mut now.0[..bands], if fine { -15..=15 } else { -7..=7 })?;
                part.0 = now.0;
            }
        }
        if let Some(bands) = self.likeness {
            for part in &mut parts[..count] {
                numbers(bits, books, 4, &mut now.1[..bands], 0..=7)?;
                part.1 = now.1;
            }
        }
        if bits.at > end {
            return Err(Error::BAD_VALUE);
        }
        self.now = now;
        self.parts.extend(ends.iter().zip(&parts).take(count).map(|(end, part)| (*end, part.0, part.1)));
        Ok(())
    }
    /// Множители для каждой группы по числам файла.
    fn mixes(&self, places: &[i8; 34], likes: &[i8; 34]) -> [Mix; GROUPS] {
        let spread = |list: &[i8; 34], count: Option<usize>| match count {
            Some(10) => core::array::from_fn(|at| i32::from(list[at / 2])),
            Some(34) => narrow(list),
            Some(_) => core::array::from_fn(|at| i32::from(list[at])),
            None => [0; GROUPS],
        };
        let fine = self.place.is_some_and(|(_, fine)| fine);
        let (places, likes) = (spread(places, self.place.map(|(count, _)| count)), spread(likes, self.likeness));
        core::array::from_fn(|at| {
            const ROUGH: [u8; 8] = [0, 2, 4, 7, 10, 14, 18, 25];
            const FINE: [u8; 16] = [0, 2, 4, 6, 8, 10, 13, 16, 19, 22, 25, 30, 35, 40, 45, 50];
            const LIKE: [f32; 8] = [1.0, 0.937, 0.84118, 0.60092, 0.36764, 0.0, -0.589, -1.0];
            let step = places[at].unsigned_abs() as usize;
            let decibels = f32::from(if fine { FINE[step.min(15)] } else { ROUGH[step.min(7)] });
            let louder = from_decibels(if places[at] < 0 { -decibels } else { decibels });
            let like = LIKE[likes[at].clamp(0, 7) as usize];
            if self.second_way {
                let like = like.max(0.05);
                let mut angle = 0.5 * atan2(2.0 * louder * like, louder * louder - 1.0);
                let sum = louder + 1.0 / louder;
                let part = sqrt((1.0 + (4.0 * like * like - 4.0) / (sum * sum)).max(0.0));
                let tilt = atan2(sqrt(((1.0 - part) / (1.0 + part)).max(0.0)), 1.0);
                angle += if angle < 0.0 { PI / 2.0 } else { 0.0 };
                [SQRT_2 * cos(angle) * cos(tilt), SQRT_2 * sin(angle) * cos(tilt), -SQRT_2 * sin(angle) * sin(tilt), SQRT_2 * cos(angle) * sin(tilt)]
            } else {
                // Правый и левый: вместе они той же силы, что и сам звук.
                let right = SQRT_2 / sqrt(1.0 + louder * louder);
                let left = louder * right;
                let angle = 0.5 * atan2(sqrt((1.0 - like * like).max(0.0)), like);
                let shift = angle * (right - left) * FRAC_1_SQRT_2;
                [left * cos(shift + angle), right * cos(shift - angle), left * sin(shift + angle), right * sin(shift - angle)]
            }
        })
    }
    /// Сделать два канала. `low` — нижние полосы на шесть столбиков дальше кадра, `left` — весь звук; в него же ляжет левый. `top` — выше этой
    /// полосы звука нет.
    pub fn spread(&mut self, low: &[[Point; 32]], left: &mut [Slot], right: &mut [Slot], top: usize) {
        self.divide(low, left);
        self.double(top + LANES - 64);
        self.place_all();
        for (sums, out) in [(&self.main, left), (&self.twin, right)] {
            for (at, out) in out.iter_mut().enumerate() {
                let add = |range: core::ops::Range<usize>| sums[range].iter().fold((0.0, 0.0), |sum: Point, lane| (sum.0 + lane[at].0, sum.1 + lane[at].1));
                (out[0], out[1], out[2]) = (add(0..6), add(6..8), add(8..10));
                for (out, lane) in out[3..].iter_mut().zip(&sums[10..]) {
                    *out = lane[at];
                }
            }
        }
    }
    /// Разделить три нижние полосы, остальные — как есть.
    fn divide(&mut self, low: &[[Point; 32]], all: &[Slot]) {
        // Половина окна: вторая — её отражение.
        const WIDE: [f32; 7] = [0.007_460_83, 0.022_704_21, 0.045_468_66, 0.072_661_14, 0.098_851_09, 0.117_937_1, 0.125];
        const NARROW: [f32; 3] = [0.018_994_875, -0.072_931_39, 0.305_966_3];
        for (band, history) in self.lows.iter_mut().enumerate() {
            history.copy_within(SLOTS..SLOTS + 6, 0);
            history[6..].iter_mut().zip(&low[2..]).for_each(|(one, slot)| *one = slot[band]);
        }
        for at in 0..SLOTS {
            let near = |band: usize, away: usize| self.lows[band][at + away];
            let pair = |band: usize, away: usize| {
                let (a, b) = (near(band, away), near(band, 12 - away));
                ((a.0 + b.0, a.1 + b.1), (a.0 - b.0, a.1 - b.1))
            };
            let mut eight = [(0.0, 0.0); 8];
            for (part, out) in eight.iter_mut().enumerate() {
                let middle = near(0, 6);
                *out = (middle.0 * WIDE[6], middle.1 * WIDE[6]);
                for (away, by) in WIDE[..6].iter().enumerate() {
                    let angle = turn_of(part, away);
                    let (sum, other) = pair(0, away);
                    let (re, im) = (by * angle.0, by * angle.1);
                    *out = (out.0 + re * sum.0 - im * other.1, out.1 + re * sum.1 + im * other.0);
                }
            }
            let joined = |a: Point, b: Point| (a.0 + b.0, a.1 + b.1);
            let six = [eight[6], eight[7], eight[0], eight[1], joined(eight[2], eight[5]), joined(eight[3], eight[4])];
            for (lane, one) in six.iter().enumerate() {
                self.main[lane][at] = *one;
            }
            for (band, first) in [(1, 6), (2, 8)] {
                let middle = near(band, 6);
                let mut odd = (0.0, 0.0);
                for (by, away) in NARROW.iter().zip([1, 3, 5]) {
                    let (sum, _) = pair(band, away);
                    odd = (fma(sum.0, *by, odd.0), fma(sum.1, *by, odd.1));
                }
                let half = (middle.0 * 0.5, middle.1 * 0.5);
                let two = [(half.0 + odd.0, half.1 + odd.1), (half.0 - odd.0, half.1 - odd.1)];
                // У первой полосы частоты идут наоборот.
                self.main[first + usize::from(band == 1)][at] = two[0];
                self.main[first + usize::from(band == 2)][at] = two[1];
            }
            for (lane, one) in self.main[10..].iter_mut().zip(&all[at][3..]) {
                lane[at] = *one;
            }
        }
    }
    /// Двойник: задержка, а внизу — ещё три ступени, которые размазывают звук. На ударах он тише: размазанный удар был бы слышен как эхо.
    fn double(&mut self, top: usize) {
        let mut powers = [[0.0f32; SLOTS]; GROUPS];
        for (lane, sound) in self.main.iter().enumerate() {
            for (sum, one) in powers[group(lane)].iter_mut().zip(sound) {
                *sum += one.0 * one.0 + one.1 * one.1;
            }
        }
        for (at, powers) in powers.iter_mut().enumerate() {
            for power in powers {
                self.peak[at] = (self.peak[at] * 0.765_928_34).max(*power);
                self.middle[at] += 0.25 * (*power - self.middle[at]);
                self.above[at] += 0.25 * (self.peak[at] - *power - self.above[at]);
                let burst = 1.5 * self.above[at];
                *power = if burst > self.middle[at] { self.middle[at] / burst } else { 1.0 };
            }
        }
        for (lane, (sound, twin)) in self.main.iter().zip(&mut self.twin).enumerate() {
            let (delay, quiet) = (&mut self.delays[lane], &powers[group(lane)]);
            delay.copy_within(SLOTS.., 0);
            if lane >= top {
                delay.fill((0.0, 0.0));
            }
            delay[LONGEST..].copy_from_slice(sound);
            let Some((links, turns)) = self.links.get_mut(lane).zip(self.turns.get(lane)) else {
                let from = LONGEST - if lane < DELAYED { LONGEST } else { 1 };
                for ((twin, one), quiet) in twin.iter_mut().zip(&delay[from..]).zip(quiet) {
                    *twin = (one.0 * quiet, one.1 * quiet);
                }
                continue;
            };
            let fade = (1.0 - 0.05 * (lane as f32 - 10.0)).clamp(0.0, 1.0);
            let by = [0.651_439_07, 0.564_718_13, 0.489_541_65].map(|one: f32| one * fade);
            for link in &mut *links {
                link.copy_within(SLOTS.., 0);
                if lane >= top {
                    link.fill((0.0, 0.0));
                }
            }
            for at in 0..SLOTS {
                let mut one = turn(delay[LONGEST - 2 + at], turns[0]);
                for (number, link) in links.iter_mut().enumerate() {
                    let old = turn(link[5 + at - LINKS[number]], turns[number + 1]);
                    let next = (old.0 - by[number] * one.0, old.1 - by[number] * one.1);
                    link[5 + at] = (one.0 + by[number] * next.0, one.1 + by[number] * next.1);
                    one = next;
                }
                twin[at] = (one.0 * quiet[at], one.1 * quiet[at]);
            }
        }
    }
    /// Сложить левый и правый. Множители плавно переходят от прежних к новым.
    fn place_all(&mut self) {
        let mut from = 0;
        let parts = core::mem::take(&mut self.parts);
        let last = parts.last().map_or(0, |part| part.0);
        let mut mixes: Vec<(usize, [Mix; GROUPS])> = parts.iter().map(|(end, places, likes)| (*end, self.mixes(places, likes))).collect();
        if last < SLOTS {
            // О конце кадра ничего не сказано: там всё как было.
            mixes.push((SLOTS, self.mixes(&self.now.0, &self.now.1)));
        }
        for (end, mix) in &mixes {
            let part = 1.0 / (end - from).max(1) as f32;
            for (lane, (main, twin)) in self.main.iter_mut().zip(&mut self.twin).enumerate() {
                let (old, new) = (&self.mix[group(lane)], &mix[group(lane)]);
                let step: Mix = core::array::from_fn(|at| (new[at] - old[at]) * part);
                let mut now = *old;
                for (main, twin) in main[from..*end].iter_mut().zip(&mut twin[from..*end]) {
                    now.iter_mut().zip(&step).for_each(|(one, step)| *one += step);
                    let (a, b) = (*main, *twin);
                    *main = (fma(a.0, now[0], b.0 * now[2]), fma(a.1, now[0], b.1 * now[2]));
                    *twin = (fma(a.0, now[1], b.0 * now[3]), fma(a.1, now[1], b.1 * now[3]));
                }
            }
            self.mix = *mix;
            from = *end;
        }
        self.parts = parts;
        self.parts.clear();
    }
}
/// Поворот для деления полосы на восемь.
fn turn_of(part: usize, away: usize) -> Point {
    // Угол — (2·part + 1)·(away − 6) восьмых долей половины оборота: считаем остаток целыми.
    let eighths = ((2 * part + 1) * (away + 10)) % 16;
    const COS: [f32; 16] = {
        const A: f32 = 0.923_879_5;
        const B: f32 = 0.382_683_43;
        [1.0, A, FRAC_1_SQRT_2, B, 0.0, -B, -FRAC_1_SQRT_2, -A, -1.0, -A, -FRAC_1_SQRT_2, -B, 0.0, B, FRAC_1_SQRT_2, A]
    };
    (COS[eighths], -COS[(eighths + 12) % 16])
}
/// Числа одного отрезка: разностью с соседней группой или с прежним отрезком.
fn numbers(bits: &mut Bits, books: &[Book], book: usize, list: &mut [i8], fits: core::ops::RangeInclusive<i8>) -> Result {
    let by_time = bits.flag();
    let book = book + usize::from(by_time);
    let middle = (STEREO[book].signs.len() / 2) as i8;
    let mut value = 0;
    for one in list {
        value = if by_time { *one } else { value } + books[book].take(bits) as i8 - middle;
        if !fits.contains(&value) {
            return Err(Error::BAD_VALUE);
        }
        *one = value;
    }
    Ok(())
}
/// Тридцать четыре группы → двадцать.
fn narrow(list: &[i8; 34]) -> [i32; GROUPS] {
    let one = |at: usize| i32::from(list[at]);
    let two = |at: usize| (one(at) + one(at + 1)) / 2;
    let (first, second) = (|a: usize, b: usize| (2 * one(a) + one(b)) / 3, |at: usize| one(at));
    [
        first(0, 1),
        first(2, 1),
        first(3, 4),
        first(5, 4),
        two(6),
        two(8),
        second(10),
        second(11),
        two(12),
        two(14),
        second(16),
        second(17),
        second(18),
        second(19),
        two(20),
        two(22),
        two(24),
        two(26),
        (one(28) + one(29) + one(30) + one(31)) / 4,
        two(32),
    ]
}
