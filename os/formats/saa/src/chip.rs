//! SAA1099: шесть гудков, два шума и две огибающие, а у каждого голоса — своя громкость слева и справа.
//!
//! Внутри микросхемы одни счётчики. Досчитал гудок до половины своего периода — перевернулся с единицы на ноль или обратно. Шум вместо этого
//! сдвигает регистр сдвига, огибающая — делает шаг. Между такими событиями на выходе ничего не меняется, поэтому и мы прыгаем от события к
//! событию, а скачки уровня сглаживаем (`smooth`).
//!
//! Как микросхема ведёт себя в мелочах — когда новая высота вступает в силу, что делает огибающая, если её переписали на полпути, —
//! выяснили авторы SAASound (Дейв Хупер и Саймон Оуэн, лицензия BSD-3-Clause, текст — в файле LICENSE.SAASound рядом). Отсюда взяты эти правила.
use crate::smooth::{Jumps, Smooth};

/// Микросхема работает на 8 МГц, но никто в ней не шагает чаще, чем раз в два такта: такой шаг и берём.
const CLOCK: u32 = 4_000_000;
/// Самый громкий голос: громкость 15, на выходе единица всё время.
const VOICE: u32 = 15 * 2 * 16;

/// Высота гудка: октава и место в ней.
#[derive(Clone, Copy, PartialEq, Default)]
struct Pitch {
    octave: u8,
    offset: u8,
}
impl Pitch {
    /// Сколько шагов длится половина волны.
    fn half(self) -> u32 {
        (511 - u32::from(self.offset)) << (7 - self.octave)
    }
}
struct Tone {
    /// Шагов до конца половины волны.
    left: u32,
    high: bool,
    now: Pitch,
    next: Pitch,
    /// Новая высота ждёт конца половины волны.
    waits: bool,
    /// Но место в октаве записали уже после неё самой: его очередь — ещё через половину волны.
    skip: bool,
}
impl Tone {
    fn new() -> Tone {
        Tone { left: Pitch::default().half(), high: true, now: Pitch::default(), next: Pitch::default(), waits: false, skip: false }
    }
    fn begin(&mut self) {
        (self.high, self.waits, self.skip, self.now) = (true, false, false, self.next);
        self.left = self.now.half();
    }
    fn offset(&mut self, offset: u8, still: bool) {
        self.next.offset = offset;
        if still {
            self.begin();
        } else {
            self.waits = true;
            self.skip |= self.next.octave == self.now.octave;
        }
    }
    fn octave(&mut self, octave: u8, still: bool) {
        self.next.octave = octave & 7;
        if still {
            self.begin();
        } else {
            (self.waits, self.skip) = (true, false);
        }
    }
    /// Прошло столько шагов, но не больше, чем оставалось. Перевернулся ли гудок?
    fn pass(&mut self, steps: u32) -> bool {
        self.left -= steps;
        if self.left > 0 {
            return false;
        }
        self.high = !self.high;
        if self.waits {
            self.now.octave = self.next.octave;
            if !self.skip {
                (self.now.offset, self.waits) = (self.next.offset, false);
            }
            self.skip = false;
        }
        self.left = self.now.half();
        true
    }
}

struct Noise {
    /// Регистр сдвига: младший бит — сам шум.
    bits: u32,
    /// Откуда шаги: 0–2 — свои часы, 31 250 раз в секунду, вдвое и вчетверо реже; 3 — каждый поворот соседнего гудка.
    source: u8,
    passed: u32,
}
impl Noise {
    const STEP: u32 = 512;

    fn new() -> Noise {
        Noise { bits: u32::MAX, source: 0, passed: 0 }
    }
    /// На сколько приближается сдвиг за один шаг.
    fn speed(&self) -> u32 {
        4 >> self.source
    }
    fn left(&self) -> u32 {
        if self.source == 3 { u32::MAX } else { (Self::STEP - self.passed).div_ceil(self.speed()) }
    }
    fn pass(&mut self, steps: u32) -> bool {
        if self.source == 3 {
            return false;
        }
        self.passed += steps * self.speed();
        let done = self.passed >= Self::STEP;
        if done {
            self.passed -= Self::STEP;
            self.shift();
        }
        done
    }
    fn shift(&mut self) {
        self.bits = self.bits >> 1 ^ if self.bits & 1 != 0 { 0x20400 } else { 0 };
    }
}

/// Огибающая: лесенка из шестнадцати ступеней, которая умножается на громкость третьего голоса своей тройки.
struct Envelope {
    on: bool,
    /// Последняя записанная команда, которая уже в силе: форма, зеркало справа, чьи шаги.
    order: u8,
    /// Команда, которая ждёт конца лесенки.
    next: Option<u8>,
    /// Ступени через одну: лесенка идёт вдвое быстрее, но грубее.
    coarse: bool,
    phase: u8,
    place: u8,
    ended: bool,
}
impl Envelope {
    fn new() -> Envelope {
        Envelope { on: false, order: 0, next: None, coarse: false, phase: 0, place: 0, ended: true }
    }
    fn shape(&self) -> u8 {
        self.order >> 1 & 7
    }
    /// Нечётные формы повторяются без конца.
    fn repeats(&self) -> bool {
        self.shape() & 1 != 0
    }
    /// У треугольников два хода — вверх и вниз, у остальных один.
    fn phases(&self) -> u8 {
        if self.shape() / 2 == 2 { 2 } else { 1 }
    }
    fn outside(&self) -> bool {
        self.order & 0x20 != 0
    }
    fn begin(&mut self, order: u8) {
        *self = Envelope { on: true, order, next: None, coarse: order & 0x10 != 0, phase: 0, place: 0, ended: false };
    }
    fn set(&mut self, order: u8) {
        if order & 0x80 == 0 {
            (self.on, self.ended) = (false, true);
            return;
        }
        self.on = true;
        // Грубость меняется сразу, остальное — в конце лесенки.
        let coarse = order & 0x10 != 0;
        if coarse != self.coarse {
            self.place = if coarse { self.place & 14 } else { self.place | 1 };
        }
        self.coarse = coarse;
        if self.ended { self.begin(order) } else { self.next = Some(order) }
    }
    fn step(&mut self) {
        if !self.on || self.ended {
            return;
        }
        self.place += if self.coarse { 2 } else { 1 };
        if self.place < 16 {
            return;
        }
        self.place -= 16;
        self.phase += 1;
        if self.phase < self.phases() {
            return;
        }
        self.phase = 0;
        self.ended = !self.repeats();
        if let Some(order) = self.next.take() {
            self.begin(order);
        }
    }
    /// Высота ступени слева и справа, 0–15.
    fn level(&self) -> [u32; 2] {
        let up = self.place;
        let left = match self.shape() {
            0 => 0,
            _ if self.ended && !self.repeats() => 0,
            1 => 15,
            2 | 3 => 15 - up,
            4 | 5 if self.phase == 1 => 15 - up,
            _ => up,
        };
        let (left, top) = if self.coarse { (left & 14, 14) } else { (left, 15) };
        let right = if self.order & 1 != 0 { top - left } else { left };
        [left.into(), right.into()]
    }
}

pub struct Saa {
    rate: u32,
    tones: [Tone; 6],
    noises: [Noise; 2],
    envelopes: [Envelope; 2],
    /// Громкость голосов: младшая половина байта — слева, старшая — справа.
    loud: [u8; 6],
    /// Каким голосам слышен гудок и каким шум: по биту на голос.
    with_tone: u8,
    with_noise: u8,
    on: bool,
    /// Разряд «стоять»: все счётчики держатся в начале.
    still: bool,
    /// Уровни голосов сейчас.
    voices: [[u32; 2]; 6],
    /// Остаток от деления: доля шага, прошедшая к началу куска.
    rest: u64,
    jumps: Jumps,
}
impl Saa {
    pub fn new(rate: u32) -> Saa {
        Saa {
            rate,
            tones: core::array::from_fn(|_| Tone::new()),
            noises: [Noise::new(), Noise::new()],
            envelopes: [Envelope::new(), Envelope::new()],
            loud: [0; 6],
            with_tone: 0,
            with_noise: 0,
            on: false,
            still: false,
            voices: [[0; 2]; 6],
            rest: 0,
            jumps: Jumps::new(rate),
        }
    }
    pub fn set(&mut self, register: u8, value: u8) {
        let still = self.still;
        match register {
            0..6 => self.loud[usize::from(register)] = value,
            8..14 => self.tones[usize::from(register - 8)].offset(value, still),
            16..=18 => {
                let first = usize::from(register - 16) * 2;
                self.tones[first].octave(value, still);
                self.tones[first + 1].octave(value >> 4, still);
            }
            20 => self.with_tone = value,
            21 => self.with_noise = value,
            22 => (self.noises[0].source, self.noises[1].source) = (value & 3, value >> 4 & 3),
            24 | 25 => {
                // Уже сам выбор этого регистра — шаг для огибающей, которую шагает программа.
                let envelope = &mut self.envelopes[usize::from(register - 24)];
                if envelope.outside() {
                    envelope.step();
                }
                envelope.set(value);
            }
            28 => {
                self.on = value & 1 != 0;
                self.still = value & 2 != 0;
                if self.still {
                    self.tones.iter_mut().for_each(Tone::begin);
                    self.noises.iter_mut().for_each(|noise| noise.passed = 0);
                }
            }
            _ => {}
        }
        (0..6).for_each(|voice| self.level(voice));
    }
    /// Посчитать уровень голоса заново.
    #[inline]
    fn level(&mut self, voice: usize) {
        self.voices[voice] = if !self.on || self.still {
            [0; 2]
        } else {
            let (tone, noise) = (u32::from(self.tones[voice].high), self.noises[voice / 3].bits & 1);
            // Гудок и шум вместе — это гудок, который шум то и дело ослабляет вдвое.
            let wave = match (self.with_tone >> voice & 1, self.with_noise >> voice & 1) {
                (0, 0) => 0,
                (1, 0) => tone * 2,
                (0, _) => noise * 2,
                _ => tone * (2 - noise),
            };
            let loud = [u32::from(self.loud[voice] & 15), u32::from(self.loud[voice] >> 4)];
            let envelope = &self.envelopes[voice / 3];
            if voice % 3 == 2 && envelope.on {
                // Громкость и огибающая — частые импульсы, и на выходе остаются только совпавшие. Младший разряд громкости тут не работает.
                let steps = envelope.level();
                core::array::from_fn(|side| (loud[side] / 2 * steps[side]).div_ceil(2) * 4 * (2 - wave))
            } else {
                loud.map(|loud| loud * wave * 16)
            }
        };
    }
    /// Громкость на выходе: шесть голосов вместе дают не больше единицы.
    fn now(&self) -> [f32; 2] {
        let [left, right] = self.voices.iter().fold([0; 2], |sum, voice| [sum[0] + voice[0], sum[1] + voice[1]]);
        const SHARE: f32 = 1.0 / (6 * VOICE) as f32;
        [left as f32 * SHARE, right as f32 * SHARE]
    }
    fn left(&self) -> u32 {
        let first = self.tones.iter().map(|tone| tone.left).min().unwrap_or(1);
        first.min(self.noises[0].left()).min(self.noises[1].left())
    }
    /// Прошло столько шагов, но не больше, чем до ближайшего события. Изменилось ли что-нибудь?
    fn pass(&mut self, steps: u32) -> bool {
        let mut news = 0;
        for (number, noise) in self.noises.iter_mut().enumerate() {
            if noise.pass(steps) {
                news |= self.with_noise & 7 << (3 * number);
            }
        }
        for voice in 0..6 {
            if !self.tones[voice].pass(steps) {
                continue;
            }
            news |= 1 << voice;
            let group = voice / 3;
            match voice % 3 {
                0 if self.noises[group].source == 3 => {
                    self.noises[group].shift();
                    news |= self.with_noise & 7 << (3 * group);
                }
                1 if !self.envelopes[group].outside() => {
                    self.envelopes[group].step();
                    news |= 4 << (3 * group);
                }
                _ => {}
            }
        }
        (0..6).filter(|voice| news >> voice & 1 != 0).for_each(|voice| self.level(voice));
        news != 0
    }
    /// Прибавить к `out` следующий кусок звука.
    pub fn play(&mut self, smooth: &Smooth, out: &mut [[f32; 2]]) {
        // Шагов в отсчёте — не целое число; остаток держим точно, чтобы песня не расстраивалась.
        let (clock, whole) = (u64::from(CLOCK), u64::from(self.rate));
        let total = clock * out.len() as u64 + self.rest;
        let (steps, begin) = ((total / whole) as u32, self.rest as f32 / whole as f32);
        let step = whole as f32 / clock as f32;
        self.rest = total % whole;

        self.jumps.begin(out.len());
        self.jumps.to(smooth, 0.0, self.now()); // между кусками могли переменить регистры
        let mut done = 0;
        while !self.still {
            let next = self.left();
            if done + next > steps {
                if steps > done {
                    self.pass(steps - done);
                }
                break;
            }
            done += next;
            if self.pass(next) {
                let now = self.now();
                self.jumps.to(smooth, ((done as f32 - begin) * step).clamp(0.0, out.len() as f32), now);
            }
        }
        self.jumps.end(out, 1.0);
    }
}
