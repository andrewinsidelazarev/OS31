//! Нормализатор: одна песня записана громко, другая тихо, а слушать их хочется с одной громкостью.
//!
//! Как это устроено. Громкость «на слух» меряют по правилу R128, им же пользуются радио и телевидение: звук проходит через фильтр, похожий на
//! ухо, — низкие слышны хуже, высокие чуть лучше, — и у каждых 0,4 секунды считается мощность. Тишина и самые тихие места не в счёт, остальное
//! усредняется. Так выходит одно число на песню, LUFS. Чем больше песни прослушано, тем оно точнее.
//!
//! Дальше песню усиливают или убавляют до [`TARGET`]. Громкость меняется медленно, поэтому тихие и громкие места внутри песни остаются тихими и
//! громкими. Усиление никогда не поднимает пик выше предела: срезанные верхушки слышны как хрип.
//!
//! Программа присылает звук наперёд, до полутора секунд. Меряем его сразу, а играем потом — вот откуда служба заранее знает о громком месте и
//! убавляет плавно, до него.
use crate::resample::Frame;
use os::{alloc::collections::VecDeque, float};

/// К какой громкости ведём, LUFS: той же, до которой модули форматов ровняют MIDI и музыку микросхем.
const TARGET: f32 = -12.0;
/// Больше этого не убавляем и не прибавляем, дБ.
const MOST: f32 = 12.0;
/// Песня только началась, и громкость её почти не известна: прибавлять можно столько дБ, а с каждой измеренной секундой — ещё столько.
const FIRST: f32 = 3.0;
const TRUST: f32 = 1.5;
/// Быстрее громкость не меняется, дБ в секунду: вниз и вверх.
const DOWN: f32 = 6.0;
const UP: f32 = 1.0;
/// Усиленный пик — не выше этого, дБ.
const PEAK: f32 = -0.45;
/// Тише этого — тишина, LUFS; на столько ниже среднего — «самое тихое место».
const SILENCE: f32 = -70.0;
const QUIET: f32 = 10.0;
/// Мощности раскладываем по полочкам в полдецибела: чтобы убрать тихие места, не надо помнить всю песню.
const SHELVES: usize = 160;

/// Амплитуда → дБ.
fn decibels(peak: f32) -> f32 {
    float::power_decibels((peak * peak).max(1e-12))
}
/// На сколько дБ можно усилить место с таким пиком. Пик и сам выше края — на столько его надо убавить.
fn room(peak: f32) -> f32 {
    (PEAK - peak).max(0.0).min(-peak)
}
fn loudness(power: f32) -> f32 {
    float::power_decibels(power.max(1e-12)) - 0.691
}

/// Что известно об одной песне.
struct Song {
    /// С какого кадра потока она начинается.
    start: u64,
    /// Громкость уже подобрал модуль формата.
    ready: bool,
    shelves: [(u32, f32); SHELVES],
    blocks: u32,
    peak: f32,
}
impl Song {
    fn new(start: u64, ready: bool) -> Song {
        Song { start, ready, shelves: [(0, 0.0); SHELVES], blocks: 0, peak: 0.0 }
    }
    /// Мощность очередных 0,4 секунды.
    fn add(&mut self, power: f32) {
        self.blocks += 1;
        let above = loudness(power) - SILENCE;
        if above > 0.0 {
            let (count, sum) = &mut self.shelves[((above * 2.0) as usize).min(SHELVES - 1)];
            (*count, *sum) = (*count + 1, *sum + power);
        }
    }
    /// Громкость песни, насколько она уже измерена. Одна тишина — `None`.
    fn loud(&self) -> Option<f32> {
        let mean = |from: usize| {
            let (count, sum) = self.shelves[from..].iter().fold((0, 0.0), |(count, sum), one| (count + one.0, sum + one.1));
            (count > 0).then(|| loudness(sum / count as f32))
        };
        let floor = mean(0)? - QUIET - SILENCE;
        mean(((floor * 2.0).max(0.0) as usize).min(SHELVES - 1))
    }
    /// На сколько дБ менять громкость.
    fn goal(&self) -> f32 {
        let Some(loud) = self.loud().filter(|_| !self.ready) else { return 0.0 };
        let most = (FIRST + TRUST * self.blocks as f32 / 10.0).min(MOST);
        (TARGET - loud).clamp(-MOST, most).min(room(decibels(self.peak)).max(0.0))
    }
}

/// Фильтр уха для одного канала.
#[derive(Default, Clone, Copy)]
struct Ear {
    shelf: [f32; 2],
    low: [f32; 2],
}

pub struct Even {
    on: bool,
    rate: f32,
    /// Подъём высоких: числа фильтра. И какую долю пути к отсчёту проходит за кадр низкое, которое вычитаем.
    shelf: [f32; 5],
    slow: f32,
    ears: [Ear; 2],
    /// Десятая доля секунды в кадрах, сколько от неё прошло, её мощность и пик. И мощности трёх прошлых.
    step: u64,
    passed: u64,
    power: f32,
    peak: f32,
    last: [f32; 3],
    known: usize,
    /// Песни: первая звучит, остальные ещё в запасе. С каких кадров начнутся те, до которых не домерили.
    songs: VecDeque<Song>,
    marks: VecDeque<(u64, bool)>,
    /// Пики впереди: с какого кадра десятая доля секунды и какой он в ней.
    ahead: VecDeque<(u64, f32)>,
    /// Сколько кадров потока измерено.
    pub measured: u64,
    /// На сколько дБ громкость изменена сейчас. `leap` — к нужной перейти сразу: песня новая или нажали кнопку.
    now: f32,
    leap: bool,
}
impl Even {
    pub fn new(rate: u32, measured: u64) -> Even {
        let rate = rate as f32;
        // Числа фильтра из R128, пересчитанные на нашу частоту: подъём на 4 дБ выше 1682 Гц.
        let turn = core::f32::consts::PI * 1681.97 / rate;
        let (k, high, middle) = (float::sin(turn) / float::cos(turn), 1.584_864_7, 1.258_720_9);
        let (wide, all) = (k * core::f32::consts::SQRT_2, 1.0 + k * core::f32::consts::SQRT_2 + k * k);
        let shelf =
            [high + middle * wide + k * k, 2.0 * (k * k - high), high - middle * wide + k * k, 2.0 * (k * k - 1.0), 1.0 - wide + k * k].map(|one| one / all);
        Even {
            on: true,
            rate,
            shelf,
            slow: 1.0 - float::exp2(-core::f32::consts::LOG2_E * core::f32::consts::TAU * 38.13 / rate),
            ears: [Ear::default(); 2],
            step: (rate / 10.0) as u64,
            passed: 0,
            power: 0.0,
            peak: 0.0,
            last: [0.0; 3],
            known: 0,
            songs: VecDeque::new(),
            marks: VecDeque::new(),
            ahead: VecDeque::new(),
            measured,
            now: 0.0,
            leap: true,
        }
    }
    pub fn turn(&mut self, on: bool) {
        self.leap |= self.on != on;
        self.on = on;
    }
    /// С кадра `frame` начнётся новая песня.
    pub fn song(&mut self, frame: u64, ready: bool) {
        self.marks.retain(|mark| mark.0 < frame);
        self.marks.push_back((frame, ready));
    }
    /// На сколько дБ громкость изменена сейчас.
    pub fn gain(&self) -> f32 {
        self.now
    }
    /// Всё присланное забыто, счёт кадров — с нуля. Дальше пойдёт та песня, о которой сказали последней: её перемотали, и громкость её уже известна.
    pub fn forget(&mut self) {
        let last = self.marks.pop_back().map(|(_, ready)| Song::new(0, ready)).or_else(|| self.songs.pop_back());
        self.marks.clear();
        self.songs.clear();
        self.songs.extend(last.map(|song| Song { start: 0, ..song }));
        self.skip(0);
        self.leap = true;
    }
    /// Кадры до этого пропали неизмеренными.
    pub fn skip(&mut self, to: u64) {
        self.ears = [Ear::default(); 2];
        self.ahead.clear();
        self.fresh();
        self.measured = to;
    }
    fn fresh(&mut self) {
        (self.passed, self.power, self.peak, self.known) = (0, 0.0, 0.0, 0);
    }

    // ---- Измерить ----

    pub fn measure(&mut self, mut sound: &[Frame]) {
        while !sound.is_empty() {
            while let Some(&(frame, ready)) = self.marks.front().filter(|mark| mark.0 <= self.measured) {
                self.marks.pop_front();
                self.ahead.push_back((self.measured - self.passed, self.peak)); // последний кусочек прошлой песни
                self.songs.push_back(Song::new(frame, ready));
                self.fresh();
            }
            if self.songs.is_empty() {
                self.songs.push_back(Song::new(self.measured, false));
            }
            let mark = self.marks.front().map_or(u64::MAX, |mark| mark.0 - self.measured);
            let count = (self.step - self.passed).min(mark).min(sound.len() as u64) as usize;
            let (part, rest) = sound.split_at(count);
            self.hear(part);
            sound = rest;
            self.passed += count as u64;
            self.measured += count as u64;
            if self.passed == self.step {
                self.close();
            }
        }
    }
    /// Провести кадры через фильтры и прибавить их мощность.
    fn hear(&mut self, sound: &[Frame]) {
        let ([b0, b1, b2, a1, a2], slow) = (self.shelf, self.slow);
        let (mut power, mut peak) = (0.0, self.peak);
        for (side, ear) in self.ears.iter_mut().enumerate() {
            let Ear { shelf: [mut one, mut two], low: [mut deep, mut deeper] } = *ear;
            for frame in sound {
                let x = frame[side];
                peak = peak.max(x.abs());
                let y = float::fma(b0, x, one);
                one = float::fma(b1, x, two) - a1 * y;
                two = b2 * x - a2 * y;
                // Два раза вычесть низкое, до 38 Гц: его почти не слышно.
                deep = float::fma(slow, y - deep, deep);
                let y = y - deep;
                deeper = float::fma(slow, y - deeper, deeper);
                let y = y - deeper;
                power = float::fma(y, y, power);
            }
            *ear = Ear { shelf: [one, two], low: [deep, deeper] };
        }
        (self.power, self.peak) = (self.power + power, peak);
    }
    /// Десятая доля секунды прошла.
    fn close(&mut self) {
        let power = self.power / self.step as f32;
        if let Some(song) = self.songs.back_mut() {
            song.peak = song.peak.max(self.peak);
            if self.known == 3 {
                song.add((self.last.iter().sum::<f32>() + power) / 4.0);
            }
        }
        self.ahead.push_back((self.measured - self.step, self.peak));
        self.last = [self.last[1], self.last[2], power];
        (self.passed, self.power, self.peak, self.known) = (0, 0.0, 0.0, (self.known + 1).min(3));
    }

    // ---- Применить ----

    /// Кадры, которые прозвучат сейчас: первый из них — кадр потока `at`, а играют их с частотой `rate`.
    pub fn apply(&mut self, mut sound: &mut [Frame], mut at: u64, rate: u32) {
        // Посреди куска может начаться другая песня. Ни одного её кадра с прежней громкостью: после тихой песни громкая оглушила бы.
        while let Some(start) = self.songs.get(1).map(|next| next.start) {
            let before = (start.saturating_sub(at) as f32 * rate as f32 / self.rate) as usize;
            if before >= sound.len() {
                break;
            }
            let (old, new) = sound.split_at_mut(before);
            self.turn_up(old, at, rate);
            self.songs.pop_front();
            (sound, at) = (new, start.max(at));
            let goal = self.songs[0].goal();
            self.now = if self.on { self.now.min(goal) } else { 0.0 };
            self.leap = true;
        }
        self.turn_up(sound, at, rate);
    }
    /// Кадры одной песни.
    fn turn_up(&mut self, sound: &mut [Frame], at: u64, rate: u32) {
        while self.ahead.front().is_some_and(|piece| piece.0 + self.step <= at) {
            self.ahead.pop_front();
        }
        let Some(song) = self.songs.front().filter(|_| !sound.is_empty()) else { return };
        let (old, time) = (self.now, sound.len() as f32 / rate.max(1) as f32);
        let on = self.on && !song.ready;
        let goal = if on { song.goal() } else { 0.0 };
        let mut new = if core::mem::take(&mut self.leap) { goal } else { goal.clamp(old - DOWN * time, old + UP * time) };
        if on {
            // Громкому месту впереди нужна громкость поменьше: прийти к ней вовремя, даже если это быстрее обычного.
            let end = self.songs.get(1).map_or(u64::MAX, |next| next.start);
            let last = (self.measured - self.passed, self.peak); // эта десятая доля секунды ещё не вся
            for (place, peak) in self.ahead.iter().copied().chain([last]).take_while(|piece| piece.0 < end) {
                let (most, left) = (room(decibels(peak)), place.saturating_sub(at) as f32 / self.rate);
                if new > most {
                    new = if left <= time { most } else { new.min(old + (most - old) * time / left) };
                }
            }
        }
        self.now = new;
        if old == 0.0 && new == 0.0 {
            return; // отсчёты уходят такими, какими пришли
        }
        let (from, to) = (float::from_decibels(old), float::from_decibels(new));
        let slope = (to - from) / sound.len() as f32;
        for (i, frame) in sound.iter_mut().enumerate() {
            let gain = from + slope * i as f32;
            *frame = [frame[0] * gain, frame[1] * gain];
        }
    }
}
