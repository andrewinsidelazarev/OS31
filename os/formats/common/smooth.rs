//! Сглаживание: как показать отсчётами то, что происходит между ними. Общее для модулей старых звуковых микросхем.
//!
//! Микросхема перещёлкивается сотни тысяч раз в секунду и в любой момент, а отсчётов у нас 48 000. Если просто смотреть, что на выходе
//! в миг отсчёта, получится скрежет: частоты выше половины частоты отсчётов отражаются вниз. Поэтому каждый скачок уровня
//! раскладываем на 32 соседних отсчёта так, чтобы вышла та же ступенька, но без частот, которых отсчёты не держат. Волна такого
//! скачка — синус, делённый на свой угол, с плавно погашенными краями.
use os::{
    alloc::{vec, vec::Vec},
    float,
};

pub const TAPS: usize = 32;
/// Скачок бывает и между отсчётами: волна посчитана для 64 мест внутри одного.
pub const PLACES: usize = 64;

/// Частоты выше этой части частоты отсчётов убираем: при 44 100 — выше 19 800 Гц.
pub const EDGE: f32 = 0.449;

pub struct Smooth(Vec<[f32; TAPS]>);
impl Smooth {
    /// Перевод звука с одной частоты отсчётов на другую. `edge` — какую часть новой частоты оставить; до половины не доводим:
    /// фильтр не бывает мгновенным.
    #[allow(dead_code)] // такой звук есть не у каждой микросхемы
    pub fn sound(edge: f32) -> Smooth {
        let wave = wave(edge);
        Smooth::rows(|at| wave[at])
    }
    /// Скачки уровня: звук из них получают, складывая всё подряд. Сумма от отсчёта к отсчёту — не то же, что плавный ход: верхние
    /// частоты в ней громче, чем должны быть, на самом верху в полтора раза. Поэтому и волну берём усреднённой за один отсчёт —
    /// это убавит верх ровно во столько же.
    pub fn steps(edge: f32) -> Smooth {
        let mut sums = vec![0.0; 1];
        for one in wave(edge) {
            sums.push(sums[sums.len() - 1] + one);
        }
        let half = PLACES / 2;
        Smooth::rows(|at| sums[(at + half).min(sums.len() - 1)] - sums[at.saturating_sub(half)])
    }
    /// Разложить мелкую волну по местам. Сумма каждой строки — единица: какой скачок был, такой и останется.
    fn rows(wave: impl Fn(usize) -> f32) -> Smooth {
        let row = |place: usize| {
            let mut row: [f32; TAPS] = core::array::from_fn(|i| if i * PLACES < place { 0.0 } else { wave(i * PLACES - place) });
            let sum: f32 = row.iter().sum();
            row.iter_mut().for_each(|one| *one /= sum);
            row
        };
        Smooth((0..=PLACES).map(row).collect())
    }
    /// Волна для скачка, который случился через `part` отсчёта (от 0 до 1).
    #[inline(always)]
    pub fn at(&self, part: f32) -> &[f32; TAPS] {
        &self.0[((part * PLACES as f32 + 0.5) as usize).min(PLACES)]
    }
}
/// Перевод звука с частоты микросхемы на нашу. `SIDES` — сколько в нём каналов. Кусок звука — это `need`, `feed` и `play` по очереди.
#[allow(dead_code)] // так звучит не каждая микросхема
pub struct Flow<const SIDES: usize> {
    rate: u32,
    /// Место внутри отсчёта микросхемы, в долях `whole`.
    phase: u32,
    whole: u32,
    clock: u32,
    count: usize,
    wave: Vec<[f32; SIDES]>,
}
#[allow(dead_code)]
impl<const SIDES: usize> Flow<SIDES> {
    pub fn new(rate: u32) -> Flow<SIDES> {
        Flow { rate, phase: 0, whole: 1, clock: 0, count: 0, wave: vec![[0.0; SIDES]; TAPS] }
    }
    /// Сколько отсчётов микросхемы нужно на `count` наших. Своих в секунду она делает `clock / divider`.
    pub fn need(&mut self, clock: u32, divider: u32, count: usize) -> usize {
        let whole = self.rate * divider;
        if whole != self.whole {
            self.phase = (u64::from(self.phase) * u64::from(whole) / u64::from(self.whole)) as u32;
        }
        (self.whole, self.clock, self.count) = (whole, clock, count);
        ((u64::from(self.phase) + u64::from(clock) * count as u64) / u64::from(whole)) as usize
    }
    /// Те самые отсчёты.
    pub fn feed(&mut self, sound: impl Iterator<Item = [f32; SIDES]>) {
        self.wave.extend(sound);
    }
    /// `put` получит номер каждого нашего отсчёта и его самого.
    #[inline(always)]
    pub fn play(&mut self, smooth: &Smooth, mut put: impl FnMut(usize, [f32; SIDES])) {
        let (mut place, part) = (0, 1.0 / self.whole as f32);
        for at in 0..self.count {
            self.phase += self.clock;
            while self.phase >= self.whole {
                self.phase -= self.whole;
                place += 1;
            }
            let taps = smooth.at(self.phase as f32 * part);
            let mut sum = [0.0; SIDES];
            for (wave, part) in self.wave[place..place + TAPS].iter().zip(taps) {
                for side in 0..SIDES {
                    sum[side] = float::fma(wave[side], *part, sum[side]);
                }
            }
            put(at, sum);
        }
        self.wave.drain(..place);
    }
}
/// Звук из скачков уровня. Микросхема говорит, когда и каким стал уровень на выходе, а отсчёты получаются здесь. Кусок звука — это `begin`, сколько
/// угодно `to` и `end`.
pub struct Jumps {
    /// Уровень сейчас, слева и справа.
    level: [f32; 2],
    /// Скачки, которые ещё не прозвучали до конца, и сам звук.
    wave: Vec<[f32; 2]>,
    sound: [f32; 2],
    /// Спад постоянного уровня, как у конденсатора на выходе: всё ниже 10 Гц уходит.
    fall: f32,
}
impl Jumps {
    pub fn new(rate: u32) -> Jumps {
        Jumps { level: [0.0; 2], wave: vec![[0.0; 2]; TAPS], sound: [0.0; 2], fall: 1.0 - core::f32::consts::TAU * 10.0 / rate as f32 }
    }
    /// Начать кусок в `count` отсчётов.
    pub fn begin(&mut self, count: usize) {
        self.wave.resize(count + TAPS, [0.0; 2]);
    }
    /// На отсчёте `at` уровень стал таким. Если он и был таким, ничего не происходит.
    #[inline]
    pub fn to(&mut self, smooth: &Smooth, at: f32, now: [f32; 2]) {
        let jump = [now[0] - self.level[0], now[1] - self.level[1]];
        if jump == [0.0; 2] {
            return;
        }
        self.level = now;
        let first = at as usize;
        for (to, part) in self.wave[first..first + TAPS].iter_mut().zip(smooth.at(at - first as f32)) {
            to[0] += jump[0] * part;
            to[1] += jump[1] * part;
        }
    }
    /// Кусок готов: прибавить его к `out`, умножив на `share`.
    pub fn end(&mut self, out: &mut [[f32; 2]], share: f32) {
        for (to, jump) in out.iter_mut().zip(&self.wave) {
            for side in 0..2 {
                self.sound[side] = float::fma(self.sound[side], self.fall, jump[side]);
                to[side] += self.sound[side] * share;
            }
        }
        // Концы волн переходят в следующий кусок.
        self.wave.copy_within(out.len().., 0);
        self.wave.truncate(TAPS);
    }
}
/// Сама волна, мелко: по 64 точки на отсчёт.
fn wave(edge: f32) -> Vec<f32> {
    use core::f32::consts::PI;
    let count = TAPS * PLACES;
    let point = |i: usize| {
        let angle = 2.0 * PI * edge * (i as f32 / PLACES as f32 - TAPS as f32 / 2.0);
        let wave = if i * 2 == count { 1.0 } else { float::sin(angle) / angle };
        let turn = 2.0 * PI * i as f32 / count as f32;
        wave * (0.42 - 0.5 * float::cos(turn) + 0.08 * float::cos(2.0 * turn))
    };
    (0..=count).map(point).collect()
}
