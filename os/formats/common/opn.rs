//! Семейство Yamaha OPN: YM2203 — три голоса частотной модуляции, YM2608 — шесть.
//!
//! Голос — четыре ОПЕРАТОРА, четыре генератора синуса со своей огибающей. Выход одного сдвигает фазу другого: так из двух синусов
//! получается колокол, бас или труба. Кто кого сдвигает, задаёт АЛГОРИТМ — их восемь. Первый оператор может сдвигать и сам
//! себя: это обратная связь.
//!
//! Огибающая здесь — затухание: 0 — в полную силу, 1023 — тишина. Нажали клавишу — АТАКА ведёт его к нулю; потом СПАД до заданного
//! уровня, медленное УДЕРЖАНИЕ, а когда клавишу отпустили — ОТПУСКАНИЕ.
//!
//! У YM2608 каждый голос можно поставить слева или справа, а ещё у неё есть ДРОЖАНИЕ — общая медленная волна, которая качает высоту и
//! громкость голосов.
//!
//! Счёт взят из библиотеки ymfm Аарона Джайлса (BSD-3-Clause) и совпадает с ней до последнего бита. Второй половины микросхемы —
//! своего AY — здесь нет: он в `psg`. Нет и таймеров: звука в них нет.
use crate::{
    smooth::{Flow, Smooth},
    yamaha::{POWER, SIN, STEPS, converter},
};
use os::{alloc::vec::Vec, float};

const SILENT: i32 = 0x3FF;
/// Тише этого оператор не слышен.
const QUIET: i32 = 0x380;

/// Расстройка оператора: на сколько сдвинуть высоту. Чем выше нота, тем больше.
const DETUNE: [[u8; 4]; 32] = [
    [0, 0, 1, 2],
    [0, 0, 1, 2],
    [0, 0, 1, 2],
    [0, 0, 1, 2],
    [0, 1, 2, 2],
    [0, 1, 2, 3],
    [0, 1, 2, 3],
    [0, 1, 2, 3],
    [0, 1, 2, 4],
    [0, 1, 3, 4],
    [0, 1, 3, 4],
    [0, 1, 3, 5],
    [0, 2, 4, 5],
    [0, 2, 4, 6],
    [0, 2, 4, 6],
    [0, 2, 5, 7],
    [0, 2, 5, 8],
    [0, 3, 6, 8],
    [0, 3, 6, 9],
    [0, 3, 7, 10],
    [0, 4, 8, 11],
    [0, 4, 8, 12],
    [0, 4, 9, 13],
    [0, 5, 10, 14],
    [0, 5, 11, 16],
    [0, 6, 12, 17],
    [0, 6, 13, 19],
    [0, 7, 14, 20],
    [0, 8, 16, 22],
    [0, 8, 16, 22],
    [0, 8, 16, 22],
    [0, 8, 16, 22],
];

#[derive(Clone, Copy, Default, PartialEq)]
enum Stage {
    Attack,
    Decay,
    Sustain,
    #[default]
    Release,
}
/// Огибающая ходит ещё и сама собой, пилой или треугольником: такие кривые делал AY, и микросхема их повторяет.
#[derive(Clone, Copy, Default)]
struct Saw {
    on: bool,
    hold: bool,
    swap: bool,
    up: bool,
}
/// Высота оператора: октава с номером частоты, расстройка и множитель.
#[derive(Clone, Copy, Default)]
struct Pitch {
    number: u32,
    detune: u32,
    /// Ноль в регистре значит «половина», поэтому считаем половинами.
    halves: u32,
}
impl Pitch {
    /// Шаг фазы за отсчёт. `shift` — насколько номер частоты сдвинуло дрожание.
    #[inline(always)]
    fn step(self, shift: i32) -> u32 {
        let number = ((self.number & 0x7FF) << 1).wrapping_add(shift as u32) & 0xFFF;
        let step = number << (self.number >> 11 & 7) >> 2;
        (step.wrapping_add(self.detune) & 0x1FFFF) * self.halves >> 1
    }
}
#[derive(Clone, Copy, Default)]
struct Operator {
    phase: u32,
    fade: i32,
    stage: Stage,
    /// Затухание перевёрнуто: так пила идёт в другую сторону.
    flipped: bool,
    key: bool,
    /// Клавиша по последней записи; `dropped` — между отсчётами её успели отпустить.
    live: bool,
    dropped: bool,
    // Дальше — то, что посчитано по регистрам.
    step: u32,
    total: i32,
    /// Для дрожания: из чего сложился шаг фазы, общий уровень без него и слушается ли его громкость.
    pitch: Pitch,
    still: i32,
    trembles: bool,
    sustain: i32,
    rates: [u32; 4],
    saw: Saw,
    /// Затухание вместе с общим уровнем, как его ждёт таблица.
    level: u32,
}
impl Operator {
    fn attack(&mut self, again: bool) {
        if self.stage == Stage::Attack {
            return;
        }
        self.stage = Stage::Attack;
        if !again {
            self.flipped = self.saw.on && self.saw.up;
            self.phase = 0;
        }
        if self.rates[0] >= 62 {
            self.fade = 0;
        }
    }
    fn turn(&mut self, on: bool) {
        if self.key == on {
            return;
        }
        self.key = on;
        if on {
            self.attack(false);
        } else if self.stage != Stage::Release {
            self.stage = Stage::Release;
            if self.flipped {
                self.fade = (0x200 - self.fade) & SILENT;
                self.flipped = false;
            }
        }
    }
    /// Клавиши после записи в регистры. Ответ — будет ли оператор слышен.
    fn prepare(&mut self) -> bool {
        if self.dropped {
            self.turn(false);
            self.dropped = false;
        }
        self.turn(self.live);
        self.measure();
        self.stage != Stage::Release || self.fade < QUIET
    }
    fn measure(&mut self) {
        let fade = if self.flipped { (0x200 - self.fade) & SILENT } else { self.fade };
        self.level = ((fade + self.total).min(SILENT) << 2) as u32;
    }
    /// Молчит, и так будет до следующей клавиши.
    fn asleep(&self) -> bool {
        self.stage == Stage::Release && self.fade == SILENT && !self.saw.on && !self.flipped
    }
    fn saw(&mut self) {
        if self.fade & 0x200 == 0 {
            return;
        }
        if self.saw.hold {
            self.flipped = self.saw.up != self.saw.swap;
            if self.stage != Stage::Attack {
                self.fade = if self.flipped { 0x200 } else { SILENT };
            }
        } else {
            self.flipped ^= self.saw.swap;
            if matches!(self.stage, Stage::Decay | Stage::Sustain) {
                self.attack(true);
            }
            if !self.saw.swap {
                self.phase = 0;
            }
        }
        if self.stage == Stage::Release {
            self.fade = SILENT;
        }
    }
    /// Шаг огибающей: раз в три отсчёта.
    fn envelope(&mut self, counter: u32) {
        if self.stage == Stage::Attack && self.fade == 0 {
            self.stage = Stage::Decay;
        }
        if self.stage == Stage::Decay && self.fade >= self.sustain {
            self.stage = Stage::Sustain;
        }
        // Медленные огибающие меняются не на каждом шаге: младшие одиннадцать битов должны дойти до нуля.
        let rate = self.rates[self.stage as usize];
        let shift = rate >> 2;
        let counter = counter << shift;
        if counter & 0x7FF != 0 {
            return;
        }
        let place = counter >> shift.max(11) & 7;
        let step = (STEPS[rate as usize] >> (4 * place) & 15) as i32;
        if self.stage == Stage::Attack {
            if rate < 62 {
                self.fade += (!self.fade * step) >> 4; // чем громче, тем медленнее
            }
        } else {
            if !self.saw.on {
                self.fade += step;
            } else if self.fade < 0x200 {
                self.fade += 4 * step;
            }
            self.fade = self.fade.min(SILENT);
        }
    }
    #[inline(always)]
    fn clock(&mut self, step: bool, counter: u32) {
        if self.saw.on {
            self.saw();
        } else if self.flipped {
            self.flipped = false;
            self.measure();
        }
        if step {
            self.envelope(counter);
        }
        if step || self.saw.on {
            self.measure();
        }
        self.phase = self.phase.wrapping_add(self.step);
    }
    /// Синус в этой фазе; `push` — насколько её сдвинул другой оператор.
    #[inline(always)]
    fn wave(&self, push: i32) -> i32 {
        if self.fade > QUIET {
            return 0;
        }
        let phase = (self.phase >> 10).wrapping_add(push as u32);
        let place = if phase & 0x100 != 0 { !phase } else { phase } & 0xFF;
        let fade = u32::from(SIN[place as usize]) + self.level;
        let value = i32::from(POWER[(fade & 0xFF) as usize]) >> (fade >> 8);
        if phase & 0x200 != 0 { -value } else { value }
    }
}

/// Дрожание: одна медленная волна на всю микросхему.
#[derive(Clone, Copy, Default)]
struct Shake {
    on: bool,
    /// Отсчётов на шаг волны.
    limit: u32,
    counter: u32,
}
impl Shake {
    /// Следующий отсчёт. Ответ — убавка громкости, 0–63, и сдвиг высоты, от −7 до 7.
    #[inline(always)]
    fn next(&mut self) -> (u32, i32) {
        let part = self.counter & 0xFF;
        self.counter = self.counter.wrapping_add(1);
        if part >= self.limit {
            self.counter = self.counter.wrapping_add(0x101 - part);
        }
        let bits = |from: u32, mask: u32| self.counter >> from & mask;
        let fade = bits(8, 63) ^ if bits(14, 1) == 0 { 63 } else { 0 };
        let shift = (bits(10, 7) ^ if bits(13, 1) != 0 { 7 } else { 0 }) as i32;
        (fade, if bits(14, 1) != 0 { -shift } else { shift })
    }
}
/// Насколько дрожание двигает номер частоты: зависит от него самого, от чувствительности голоса и от места на волне. Микросхема не
/// умножает, а складывает два сдвинутых числа; здесь записано, на сколько битов сдвигать каждое.
const SHIFTS: [[u8; 8]; 8] = [
    [0x77; 8],
    [0x77, 0x77, 0x77, 0x77, 0x72, 0x72, 0x72, 0x72],
    [0x77, 0x77, 0x77, 0x72, 0x72, 0x72, 0x17, 0x17],
    [0x77, 0x77, 0x72, 0x72, 0x17, 0x17, 0x12, 0x12],
    [0x77, 0x77, 0x72, 0x17, 0x17, 0x17, 0x12, 0x07],
    [0x77, 0x77, 0x17, 0x12, 0x07, 0x07, 0x02, 0x01],
    [0x77, 0x77, 0x17, 0x12, 0x07, 0x07, 0x02, 0x01],
    [0x77, 0x77, 0x17, 0x12, 0x07, 0x07, 0x02, 0x01],
];
fn bend(number: u32, depth: u8, shift: i32) -> i32 {
    let (high, pair) = (number >> 4 & 127, SHIFTS[usize::from(depth)][(shift.unsigned_abs() & 7) as usize]);
    let sum = (high >> (pair & 15)) + (high >> (pair >> 4));
    let sum = (sum << depth.saturating_sub(5) >> 2) as i32;
    if shift < 0 { -sum } else { sum }
}
/// Убавка громкости при этой чувствительности.
fn dim(fade: u32, depth: u8) -> i32 {
    (fade << 1 >> [7, 3, 1, 0][usize::from(depth & 3)]) as i32
}

#[derive(Clone, Copy, Default)]
struct Voice {
    operators: [Operator; 4],
    algorithm: u8,
    feedback: u8,
    /// Последние выходы первого оператора: ими он сдвигает себя.
    echo: [i32; 2],
    last: i32,
    audible: bool,
    /// Насколько голос слушается дрожания: громкость и высота.
    depth: (u8, u8),
    /// Слышен ли он слева и справа.
    sides: (bool, bool),
}
impl Voice {
    fn sound(&mut self) -> i32 {
        let push = if self.feedback == 0 { 0 } else { (self.echo[0] + self.echo[1]) >> (10 - self.feedback) };
        let [one, two, three, four] = &self.operators;
        let a = one.wave(push);
        self.last = a;
        if self.sides == (false, false) {
            return 0; // голос заглушён с обеих сторон, но первый оператор продолжает сдвигать себя
        }
        // Стрелка — «сдвигает фазу»; наружу идёт то, что ни в кого не упёрлось.
        match self.algorithm {
            0 => four.wave(three.wave(two.wave(a >> 1) >> 1) >> 1),         // a → b → c → d
            1 => four.wave(three.wave((a + two.wave(0)) >> 1) >> 1),        // a и b → c → d
            2 => four.wave((a + three.wave(two.wave(0) >> 1)) >> 1),        // b → c; a и c → d
            3 => four.wave((two.wave(a >> 1) + three.wave(0)) >> 1),        // a → b; b и c → d
            4 => two.wave(a >> 1) + four.wave(three.wave(0) >> 1),          // a → b, c → d
            5 => two.wave(a >> 1) + three.wave(a >> 1) + four.wave(a >> 1), // a → b, c и d
            6 => two.wave(a >> 1) + three.wave(0) + four.wave(0),           // a → b
            _ => a + two.wave(0) + three.wave(0) + four.wave(0),            // каждый сам
        }
    }
    fn add(&mut self, mut counter: u32, out: &mut [i32]) {
        if self.operators.iter().all(Operator::asleep) {
            for _ in 0..out.len().min(3) {
                self.echo = [self.echo[1], self.last];
                self.last *= i32::from(!self.audible);
            }
            return;
        }
        for out in out {
            let step = tick(&mut counter);
            self.echo = [self.echo[1], self.last];
            self.operators.iter_mut().for_each(|operator| operator.clock(step, counter >> 2));
            if self.audible {
                *out += self.sound();
            }
        }
    }
    /// То же, но с дрожанием: высота и громкость меняются каждый отсчёт.
    fn add_shaking(&mut self, mut counter: u32, mut shake: Shake, out: &mut [i32]) {
        for out in out {
            let step = tick(&mut counter);
            let (fade, shift) = shake.next();
            let fade = dim(fade, self.depth.0);
            self.echo = [self.echo[1], self.last];
            for operator in &mut self.operators {
                if self.depth.1 != 0 {
                    operator.step = operator.pitch.step(bend(operator.pitch.number, self.depth.1, shift));
                }
                operator.total = operator.still + if operator.trembles { fade } else { 0 };
                operator.clock(step, counter >> 2);
                operator.measure();
            }
            if self.audible {
                *out += self.sound();
            }
        }
    }
}
/// Счётчик огибающих: считает до трёх и прибавляет единицу в старшие разряды. Пора ли огибающим сделать шаг?
fn tick(counter: &mut u32) -> bool {
    *counter = counter.wrapping_add(1);
    let step = *counter & 3 == 3;
    *counter = counter.wrapping_add(step.into());
    step
}

/// Голоса микросхемы: `VOICES` — три или шесть. Вторая тройка живёт во второй половине регистров.
pub struct Voices<const VOICES: usize> {
    regs: [u8; 512],
    voices: [Voice; VOICES],
    counter: u32,
    shake: Shake,
    /// В регистры писали; иначе голоса проверяем раз в 4096 отсчётов.
    news: bool,
    since: usize,
    /// Звучат ли голоса второй тройки: пока программа не включит их, YM2608 притворяется старой YM2203.
    more: bool,
    /// Делитель частоты: шесть, три или два.
    pub divider: u32,
    /// Последний кусок звука: то, что слышно с обеих сторон, только слева и только справа.
    pub middle: Vec<i32>,
    pub left: Vec<i32>,
    pub right: Vec<i32>,
}
impl<const VOICES: usize> Voices<VOICES> {
    pub fn new() -> Self {
        let voice = Voice { operators: [Operator { fade: SILENT, ..Default::default() }; 4], ..Default::default() };
        let mut regs = [0; 512];
        for half in [0, 256] {
            regs[half + 0xB4..half + 0xB7].fill(0xC0); // пока не сказано иное, голос слышен с обеих сторон
        }
        let (middle, left, right) = (Vec::new(), Vec::new(), Vec::new());
        Voices { regs, voices: [voice; VOICES], counter: 0, shake: Shake::default(), news: true, since: 0, more: false, divider: 6, middle, left, right }
    }
    /// `second` — запись во вторую половину регистров.
    pub fn set(&mut self, second: bool, register: u8, value: u8) {
        self.news |= register >= 0x10;
        let half = if second { 256 } else { 0 };
        match register {
            0x28 if !second => {
                let number = usize::from(value & 3) + if value & 4 != 0 { 3 } else { 0 };
                let Some(voice) = self.voices.get_mut(number).filter(|_| value & 3 < 3) else { return };
                for (i, operator) in voice.operators.iter_mut().enumerate() {
                    let on = value >> (4 + i) & 1 != 0;
                    operator.dropped |= operator.live && !on;
                    operator.live = on;
                }
            }
            0x29 if !second => self.more = value & 0x80 != 0,
            0x2D if !second => self.divider = 6,
            0x2E if !second && self.divider == 6 => self.divider = 3,
            0x2F if !second => self.divider = 2,
            // Высоту меняют двумя записями: старшая половина ждёт в стороне, пока не запишут младшую.
            0xA0..=0xAF if register & 3 == 3 => return,
            0xA0..=0xAF => {
                let wait = half | usize::from(0xB8 | register >> 3 & 1);
                if register & 4 != 0 {
                    self.regs[wait] = value & 0x3F;
                } else {
                    self.regs[half | usize::from(register | 4)] = self.regs[wait];
                    self.regs[half | usize::from(register)] = value;
                }
                return;
            }
            0xB8..=0xBF => return,
            _ => {}
        }
        self.regs[half | usize::from(register)] = value;
    }
    fn pitch(&self, low: usize) -> u32 {
        u32::from(self.regs[low + 4] & 0x3F) << 8 | u32::from(self.regs[low])
    }
    /// Посчитать по регистрам всё, что от них зависит.
    fn prepare(&mut self) {
        // Дрожание есть только у YM2608. Выключенным оно стоит в самом начале волны, где громкость убавлена сильнее всего.
        let shakes = VOICES > 3;
        self.shake.on = shakes && self.regs[0x22] & 8 != 0;
        self.shake.limit = [109, 78, 72, 68, 63, 45, 9, 6][usize::from(self.regs[0x22] & 7)];
        if !self.shake.on {
            self.shake.counter = 0;
        }
        for number in 0..VOICES {
            let mut voice = self.voices[number];
            let first = if number < 3 { number } else { 256 + number - 3 };
            voice.algorithm = self.regs[0xB0 + first] & 7;
            voice.feedback = self.regs[0xB0 + first] >> 3 & 7;
            let sides = self.regs[0xB4 + first];
            voice.sides = if shakes { (sides & 0x80 != 0, sides & 0x40 != 0) } else { (true, true) };
            voice.depth = if shakes { (sides >> 4 & 3, sides & 7) } else { (0, 0) };
            for (i, operator) in voice.operators.iter_mut().enumerate() {
                // Операторы в регистрах стоят в порядке 1, 3, 2, 4.
                let place = first + [0, 8, 4, 12][i];
                let reg = |group: usize| u32::from(self.regs[group + place]);
                // В особом режиме у трёх операторов последнего голоса высота своя.
                let special = number == 2 && self.regs[0x27] & 0xC0 != 0;
                let pitch = self.pitch(match i {
                    0 if special => 0xA9,
                    1 if special => 0xAA,
                    2 if special => 0xA8,
                    _ => 0xA0 + first,
                });
                let high = (pitch >> 10 & 15) << 1 | 0xFE80 >> (pitch >> 7 & 15) & 1;
                let detune = u32::from(DETUNE[high as usize][(reg(0x30) >> 4 & 3) as usize]);
                let detune = if reg(0x30) & 0x40 != 0 { detune.wrapping_neg() } else { detune };
                operator.pitch = Pitch { number: pitch, detune, halves: ((reg(0x30) & 15) * 2).max(1) };
                operator.step = operator.pitch.step(0);
                operator.trembles = shakes && reg(0x60) & 0x80 != 0;
                operator.still = (reg(0x40) as i32 & 127) << 3;
                operator.total = operator.still + if operator.trembles && !self.shake.on { dim(63, voice.depth.0) } else { 0 };
                let sustain = reg(0x80) >> 4;
                operator.sustain = ((sustain | (sustain + 1) & 16) << 5) as i32;
                // Высокие ноты затухают быстрее.
                let extra = high >> (reg(0x50) >> 6 ^ 3);
                let rate = |raw: u32| if raw == 0 { 0 } else { (raw + extra).min(63) };
                operator.rates = [rate((reg(0x50) & 31) * 2), rate((reg(0x60) & 31) * 2), rate((reg(0x70) & 31) * 2), rate((reg(0x80) & 15) * 4 + 2)];
                let saw = reg(0x90);
                operator.saw = Saw { on: saw & 8 != 0, hold: saw & 1 != 0, swap: saw & 2 != 0, up: saw & 4 != 0 };
            }
            voice.audible = voice.operators.iter_mut().fold(false, |any, operator| operator.prepare() | any);
            self.voices[number] = voice;
        }
        (self.news, self.since) = (false, 0);
    }
    /// Следующие `count` отсчётов на частоте самой микросхемы: в `middle`, `left` и `right`.
    pub fn run(&mut self, count: usize) {
        const CHECK: usize = 4097;
        for out in [&mut self.middle, &mut self.left, &mut self.right] {
            out.clear();
            out.resize(count, 0);
        }
        let mut done = 0;
        while done < count {
            if self.news || self.since == CHECK {
                self.prepare();
            }
            let piece = (count - done).min(CHECK - self.since);
            for (number, voice) in self.voices.iter_mut().enumerate() {
                let out = match voice.sides {
                    (true, false) => &mut self.left,
                    (false, true) => &mut self.right,
                    _ => &mut self.middle,
                };
                let heard = voice.audible;
                voice.audible &= number < 3 || self.more;
                if self.shake.on && voice.depth != (0, 0) {
                    voice.add_shaking(self.counter, self.shake, &mut out[done..done + piece]);
                } else {
                    voice.add(self.counter, &mut out[done..done + piece]);
                }
                voice.audible = heard;
            }
            if self.shake.on {
                (0..piece).for_each(|_| _ = self.shake.next());
            }
            self.counter = self.counter.wrapping_add((piece / 3 * 4) as u32);
            (0..piece % 3).for_each(|_| _ = tick(&mut self.counter));
            self.since += piece;
            done += piece;
        }
    }
}

/// Что записано в регистры голосов: по этому рисуют столбики и судят о громкости, не делая звука.
#[derive(Clone)]
pub struct Notes {
    pub regs: [u8; 512],
    /// Нажатые клавиши голосов: по биту на оператор.
    pub keys: [u8; 6],
}
impl Default for Notes {
    fn default() -> Notes {
        let mut regs = [0; 512];
        for half in [0, 256] {
            regs[half + 0xB4..half + 0xB7].fill(0xC0);
        }
        Notes { regs, keys: [0; 6] }
    }
}
impl Notes {
    pub fn set(&mut self, second: bool, register: u8, value: u8) {
        self.regs[usize::from(register) + if second { 256 } else { 0 }] = value;
        if register == 0x28 && !second && value & 3 < 3 {
            self.keys[usize::from(value & 3) + if value & 4 != 0 { 3 } else { 0 }] = value >> 4;
        }
    }
    fn reg(&self, group: usize, voice: usize) -> u8 {
        self.regs[group + if voice < 3 { voice } else { 256 + voice - 3 }]
    }
    /// Операторы, которые слышны сами, а не сдвигают других: по биту на оператор в порядке регистров.
    fn heard(&self, voice: usize) -> impl Iterator<Item = usize> + use<> {
        let heard = [8, 8, 8, 8, 12, 14, 14, 15][usize::from(self.reg(0xB0, voice) & 7)];
        (0..4).filter(move |operator| heard >> operator & 1 != 0)
    }
    /// На сколько ступеней по 0,75 дБ убавлен оператор.
    fn fade(&self, voice: usize, operator: usize) -> u8 {
        self.reg(0x40 + 4 * operator, voice) & 127
    }
    /// Звучит ли вторая тройка голосов YM2608.
    #[allow(dead_code)]
    pub fn more(&self) -> bool {
        self.regs[0x29] & 0x80 != 0
    }
    #[allow(dead_code)]
    pub fn sides(&self, voice: usize) -> [bool; 2] {
        [0x80, 0x40].map(|side| self.reg(0xB4, voice) & side != 0)
    }
    /// Громкость голоса для столбика, 0–255.
    pub fn level(&self, voice: usize) -> u8 {
        let loudest = self.heard(voice).map(|operator| 255 - self.fade(voice, operator) * 2).max().unwrap_or(0);
        if self.keys[voice] == 0 { 0 } else { loudest }
    }
    /// Мощность и пик голоса.
    pub fn power(&self, voice: usize) -> (f32, f32) {
        let (mut power, mut peak) = (0.0, 0.0);
        if self.keys[voice] != 0 {
            for operator in self.heard(voice) {
                // Общий уровень — по 0,75 дБ на ступень; уровень удержания — по 3 дБ, берём половину: нота начинается громче.
                let fade = 0.75 * f32::from(self.fade(voice, operator));
                let hold = 1.5 * f32::from(self.reg(0x80 + 4 * operator, voice) >> 4);
                let sound = 0.25 * float::from_decibels(-fade - hold);
                power += 0.5 * sound * sound;
                peak += 0.8 * 0.25 * float::from_decibels(-fade); // голоса складываются не в такт
            }
        }
        (power, peak)
    }
}

/// YM2203. Звук у неё один на обе стороны.
pub struct Fm {
    voices: Voices<3>,
    clock: u32,
    flow: Flow<1>,
}
impl Fm {
    /// `clock` — тактов в секунду: от них зависит высота.
    pub fn new(rate: u32, clock: u32) -> Fm {
        Fm { voices: Voices::new(), clock, flow: Flow::new(rate) }
    }
    pub fn set(&mut self, register: u8, value: u8) {
        self.voices.set(false, register, value);
    }
    #[allow(dead_code)]
    pub fn divider(&self) -> u32 {
        self.voices.divider
    }
    /// Прибавить к `out` следующий кусок звука; `shares` — насколько громко слева и справа.
    pub fn play(&mut self, smooth: &Smooth, out: &mut [[f32; 2]], shares: [f32; 2]) {
        let need = self.flow.need(self.clock, self.voices.divider * 12, out.len());
        self.voices.run(need);
        self.flow.feed(self.voices.middle.iter().map(|&value| [converter(value) as f32 * (1.0 / 32768.0)]));
        self.flow.play(smooth, |at, [sum]| {
            out[at][0] += sum * shares[0];
            out[at][1] += sum * shares[1];
        });
    }
}
