//! Звук FM: из регистров — отсчёты. Арифметика — из библиотеки ymfm Аарона Джайлса (BSD-3-Clause, файл LICENSE.ymfm), отсчёт в отсчёт.
//!
//! Микросхема обходит все голоса за один свой отсчёт. Здесь наоборот: каждый голос считает сразу кусок до 64 отсчётов. Дрожь громкости и высоты
//! меняется не чаще, поэтому внутри куска всё, кроме огибающей и фазы, стоит на месте, и работы на отсчёт остаётся мало.
use crate::{
    regs::{Make, Regs, Tone},
    yamaha::{POWER, SIN, STEPS},
};

/// Совсем тихо: дальше затухать некуда.
const SILENT: u32 = 0x3FF;
/// Отсчётов в куске.
const PIECE: usize = 64;

/// Восемь волн: логарифм четверти синуса, разложенный на весь период, а в старшем бите — знак. Счёт — при сборке программы.
static WAVES: [[u16; 1024]; 8] = {
    const MINUS: u16 = 0x8000;
    let mut waves = [[SIN[0]; 1024]; 8]; // SIN[0] — «почти ноль»: так микросхема молчит
    let mut i = 0;
    while i < 1024 {
        let (second, below) = (i & 0x100 != 0, i & 0x200 != 0);
        let sine = SIN[if second { !i } else { i } & 0xFF];
        let twice = SIN[if i & 0x80 != 0 { !(i * 2) } else { i * 2 } & 0xFF];
        waves[0][i] = if below { sine | MINUS } else { sine }; // синус
        waves[2][i] = sine; // горбы: синус без знака
        if !second {
            waves[3][i] = sine; // от каждого горба — первая половина
        }
        if !below {
            waves[1][i] = sine; // только верхняя половина синуса
            waves[4][i] = if second { twice | MINUS } else { twice }; // синус вдвое чаще, потом тишина
            waves[5][i] = twice; // он же без знака
        }
        waves[6][i] = if below { MINUS } else { 0 }; // прямоугольная
        waves[7][i] = if below { (0x3FF - i as u16) << 3 | MINUS } else { (i as u16) << 3 }; // спадает вдвое за каждую 1/32 периода
        i += 1;
    }
    waves
};

/// Что делает огибающая. Номера — места в [`Tone::rates`].
#[derive(Clone, Copy, Default, PartialEq)]
enum Stage {
    Attack,
    Decay,
    Sustain,
    #[default]
    Release,
    /// OPLL перед новой нотой быстро гасит старую.
    Depress,
}
#[derive(Clone, Copy)]
struct Operator {
    tone: Tone,
    wave: &'static [u16; 1024],
    phase: u32,
    fade: u32,
    stage: Stage,
    key: bool,
    /// Кто держит клавишу по последней записи: бит 0 — голос, бит 1 — ударные.
    live: u8,
    /// Между отсчётами её успели отпустить. Записи одного мига приходят разом, а настоящая микросхема увидела бы и отпускание.
    dropped: bool,
    // Огибающая сейчас: на каких отсчётах она меняется, какой разряд счётчика выбирает шаг и сами восемь шагов.
    mask: u32,
    place: u32,
    steps: u32,
    // На этот кусок: сдвиг фазы и затухание без огибающей.
    step: u32,
    total: u32,
}
impl Operator {
    fn attack(&mut self) {
        if self.stage != Stage::Attack {
            self.stage = Stage::Attack;
            self.phase = 0;
            if self.tone.rates[0] >= 62 {
                self.fade = 0;
            }
        }
    }
    fn turn(&mut self, on: bool, small: bool) {
        if self.key == on {
            return;
        }
        self.key = on;
        if !on {
            self.stage = Stage::Release;
        } else if small && self.fade < 0x200 {
            self.stage = Stage::Depress;
        } else {
            self.attack();
        }
    }
    /// Перейти к следующей стадии, если пора, и посчитать, как огибающая пойдёт дальше.
    fn pace(&mut self) {
        if self.stage == Stage::Attack && self.fade == 0 {
            self.stage = Stage::Decay;
        }
        if self.stage == Stage::Decay && self.fade >= self.tone.sustain {
            self.stage = Stage::Sustain;
        }
        // Медленные огибающие меняются не на каждом отсчёте: младшие биты счётчика должны быть нулями. Чем больше скорость, тем их меньше.
        let rate = u32::from(self.tone.rates[self.stage as usize]);
        let shift = (rate >> 2).min(11);
        let still = rate < 2 || self.stage == Stage::Attack && rate >= 62;
        (self.mask, self.place, self.steps) = if still { (!0, 0, 0) } else { (0x7FF >> shift, 11 - shift, STEPS[rate as usize]) };
    }
    #[inline(always)]
    fn clock(&mut self, counter: u32) {
        if counter & self.mask == 0 {
            self.envelope(counter);
        }
        self.phase = self.phase.wrapping_add(self.step);
    }
    #[inline]
    fn envelope(&mut self, counter: u32) {
        if self.reached() {
            self.pace();
            if counter & self.mask != 0 {
                return;
            }
        }
        let step = self.steps >> (4 * (counter >> self.place & 7)) & 15;
        if self.stage == Stage::Attack {
            self.fade -= ((self.fade + 1) * step).div_ceil(16).min(self.fade); // чем громче, тем медленнее
        } else {
            self.fade = (self.fade + step).min(SILENT);
        }
        if self.stage == Stage::Depress && self.fade >= 0x200 {
            self.attack();
            self.pace();
        } else if self.reached() {
            self.mask = 0; // к новой стадии микросхема переходит на следующем отсчёте, и до него уровень удержания могут поменять
        }
    }
    /// Огибающая дошла до конца своей стадии.
    #[inline(always)]
    fn reached(&self) -> bool {
        self.stage == Stage::Attack && self.fade == 0 || self.stage == Stage::Decay && self.fade >= self.tone.sustain
    }
    /// Волна в этой фазе. Громкость в логарифмах — сложение.
    #[inline(always)]
    fn at(&self, phase: u32) -> i32 {
        let wave = u32::from(self.wave[(phase & 0x3FF) as usize]);
        let fade = (wave & 0x7FFF) + ((self.fade + self.total).min(SILENT) << 2);
        let value = i32::from(POWER[(fade & 0xFF) as usize]) >> (fade >> 8);
        if wave & 0x8000 != 0 { -value } else { value }
    }
    /// `push` — насколько фазу сдвинул другой оператор.
    #[inline(always)]
    fn sound(&self, push: i32) -> i32 {
        self.at((self.phase >> 10).wrapping_add_signed(push))
    }
    /// Молчит, и так будет до следующей клавиши.
    fn asleep(&self) -> bool {
        self.stage == Stage::Release && self.fade == SILENT
    }
}

#[derive(Clone, Copy)]
struct Voice {
    operators: [Operator; 2],
    /// Прошлые выходы первого оператора: ими он сдвигает себя.
    echo: [i32; 2],
    last: i32,
    feedback: Option<u32>,
}
impl Voice {
    #[inline(always)]
    fn clock(&mut self, counter: u32) {
        self.echo = [self.echo[1], self.last];
        self.operators[0].clock(counter);
        self.operators[1].clock(counter);
    }
    /// Первый оператор: он помнит себя.
    #[inline(always)]
    fn first(&mut self) -> i32 {
        self.last = self.operators[0].sound(self.feedback.map_or(0, |shift| (self.echo[0] + self.echo[1]) >> shift));
        self.last
    }
    fn asleep(&self) -> bool {
        self.operators.iter().all(Operator::asleep)
    }
    /// Проспать `count` отсчётов.
    fn sleep(&mut self, count: usize) {
        for _ in 0..count.min(2) {
            self.echo = [self.echo[1], self.last];
        }
    }
}

pub struct Fm {
    pub regs: Regs,
    voices: [Voice; 18],
    /// Отсчёт с начала. По нему идут и огибающие, и дрожь.
    time: u32,
    noise: u32,
    /// В регистры писали: голоса надо посчитать заново.
    news: bool,
}
impl Fm {
    pub fn new(make: Make) -> Fm {
        let operator = Operator {
            tone: Tone::default(),
            wave: &WAVES[0],
            phase: 0,
            fade: SILENT,
            stage: Stage::Release,
            key: false,
            live: 0,
            dropped: false,
            mask: !0,
            place: 0,
            steps: 0,
            step: 0,
            total: 0,
        };
        let voice = Voice { operators: [operator; 2], echo: [0; 2], last: 0, feedback: None };
        Fm { regs: Regs::new(make), voices: [voice; 18], time: 0, noise: 1, news: true }
    }
    pub fn set(&mut self, half: u8, register: u8, value: u8) {
        self.news = true;
        let voices = &mut self.voices;
        self.regs.set(self.regs.index(half, register), value, |voice, which, keys, drum| {
            for (i, operator) in voices[voice].operators.iter_mut().enumerate().filter(|(i, _)| which >> i & 1 != 0) {
                let was = operator.live;
                operator.live = operator.live & !(1 << u8::from(drum)) | (keys >> i & 1) << u8::from(drum);
                operator.dropped |= was != 0 && operator.live == 0;
            }
        });
    }
    /// Посчитать по регистрам всё, что от них зависит.
    fn prepare(&mut self) {
        let small = self.regs.make.small();
        for (number, voice) in self.voices[..self.regs.make.voices()].iter_mut().enumerate() {
            voice.feedback = self.regs.feedback(number);
            for (i, operator) in voice.operators.iter_mut().enumerate() {
                operator.tone = self.regs.tone(number, i);
                operator.wave = &WAVES[usize::from(operator.tone.wave)];
                if operator.dropped {
                    operator.turn(false, small);
                    operator.dropped = false;
                }
                operator.turn(operator.live != 0, small);
                operator.pace();
            }
        }
    }
    /// Песню перемотали: поставить огибающие туда, где их застал набросок. `state` — затухание и номер стадии у голоса и оператора.
    pub fn settle(&mut self, state: impl Fn(usize, usize) -> (u32, usize)) {
        self.prepare();
        for (number, voice) in self.voices.iter_mut().enumerate() {
            for (i, operator) in voice.operators.iter_mut().enumerate() {
                let (fade, stage) = state(number, i);
                (operator.fade, operator.stage) = (fade, [Stage::Attack, Stage::Decay, Stage::Sustain, Stage::Release][stage]);
                operator.pace();
            }
        }
    }
    /// Прибавить к `out` следующие отсчёты: левый и правый; у OPLL — мелодия и ударные, у OPL и OPL2 — всё в левом.
    pub fn play(&mut self, mut out: &mut [[i32; 2]]) {
        if core::mem::take(&mut self.news) {
            self.prepare();
        }
        while !out.is_empty() {
            let count = out.len().min(PIECE - self.time as usize % PIECE);
            let (piece, rest) = out.split_at_mut(count);
            self.piece(piece);
            out = rest;
        }
    }
    /// Кусок, внутри которого дрожь стоит на месте.
    fn piece(&mut self, out: &mut [[i32; 2]]) {
        const PERIOD: u32 = 210 * 64;
        const BEND: [i32; 8] = [8, 4, 0, -4, -8, -4, 0, 4];
        let Fm { regs, voices, time, noise, .. } = self;
        let (three, small) = (regs.make == Make::Opl3, regs.make.small());
        let [trembles, bends] = regs.deep();
        let place = *time % PERIOD;
        let tremolo = if place < PERIOD / 2 { place } else { PERIOD + 63 - place } >> if trembles { 7 } else { 9 };
        let bend = BEND[(*time >> 10 & 7) as usize] >> u32::from(!bends);
        let voices = &mut voices[..regs.make.voices()];
        for operator in voices.iter_mut().flat_map(|voice| &mut voice.operators) {
            operator.step = operator.tone.step(bend);
            operator.total = operator.tone.total + if operator.tone.tremolo { tremolo } else { 0 };
        }
        let mut hiss = 0u64; // шум на весь кусок, по биту на отсчёт
        for i in 0..out.len() {
            let bit = |bit: u32| *noise >> (bit - 1) & 1;
            *noise = *noise << 1 | bit(23) ^ bit(9) ^ bit(8) ^ bit(1);
            hiss |= u64::from(*noise >> 23 & 1) << i;
        }
        // Первый отсчёт куска огибающие видят уже с новым счётчиком.
        let from = *time + 1;
        *time = time.wrapping_add(out.len() as u32);
        let drums = regs.drums();
        // Старые микросхемы сдвигают второго оператора прошлым отсчётом первого, а на выходе теряют младшие биты.
        let shift = if three {
            0
        } else if small {
            5
        } else {
            1
        };
        let mut line = [0; PIECE];
        let line = &mut line[..out.len()];
        for number in 0..voices.len() {
            if regs.taken(number) {
                continue;
            }
            if drums && matches!(number, 6..=8) {
                if number == 6 {
                    let link = regs.link(6);
                    let sides = [6, 7, 8].map(|voice| if small { [false, true] } else { regs.sides(voice) });
                    let [bass, middle, high] = &mut voices[6..9] else { continue };
                    let most = if small { 256 } else { 32767 };
                    for (i, out) in out.iter_mut().enumerate() {
                        let sounds = self::drums([bass, middle, high], from + i as u32, (hiss >> i & 1) as u32, link, shift, most);
                        for (sound, sides) in sounds.into_iter().zip(sides) {
                            out[0] += if sides[0] { sound } else { 0 };
                            out[1] += if sides[1] { sound } else { 0 };
                        }
                    }
                }
                continue;
            }
            let (one, more) = voices[number..].split_first_mut().unwrap();
            let link = regs.link(number);
            if regs.four(number) {
                let two = &mut more[2];
                if one.asleep() && two.asleep() {
                    one.sleep(out.len());
                    continue;
                }
                let (mut a, mut b) = (*one, *two);
                for (i, line) in line.iter_mut().enumerate() {
                    a.clock(from + i as u32);
                    b.clock(from + i as u32);
                    let first = a.first();
                    let [_, two] = &a.operators;
                    let [three, four] = &b.operators;
                    // Стрелка — «сдвигает фазу»; наружу идёт то, что ни в кого не упёрлось.
                    *line = match link {
                        0 => four.sound(three.sound(two.sound(first >> 1) >> 1) >> 1), // 1 → 2 → 3 → 4
                        1 => first + four.sound(three.sound(two.sound(0) >> 1) >> 1),  // 1; 2 → 3 → 4
                        2 => two.sound(first >> 1) + four.sound(three.sound(0) >> 1),  // 1 → 2; 3 → 4
                        _ => first + three.sound(two.sound(0) >> 1) + four.sound(0),   // 1; 2 → 3; 4
                    };
                }
                (*one, *two) = (a, b);
            } else {
                // Фазы седьмого и восьмого голосов нужны ударным, даже если сами голоса молчат.
                if one.asleep() && !matches!(number, 7 | 8) {
                    one.sleep(out.len());
                    continue;
                }
                let mut voice = *one;
                for (i, line) in line.iter_mut().enumerate() {
                    voice.clock(from + i as u32);
                    let first = voice.first();
                    let first = if three { first } else { voice.echo[1] };
                    let second = &voice.operators[1];
                    *line = if link == 0 { second.sound(first >> 1) >> shift } else { (first >> shift) + (second.sound(0) >> shift) };
                }
                *one = voice;
            }
            let [left, right] = if three { regs.sides(number) } else { [true, false] };
            for (out, line) in out.iter_mut().zip(&*line) {
                out[0] += if left { *line } else { 0 };
                out[1] += if right { *line } else { 0 };
            }
        }
    }
}
/// Отсчёт пяти ударных из трёх голосов. Хай-хэт, малый барабан и тарелка берут фазу не свою: её складывают из шума и из фаз двух операторов.
#[inline(always)]
fn drums(voices: [&mut Voice; 3], counter: u32, hiss: u32, link: u8, shift: u32, most: i32) -> [i32; 3] {
    let [bass, middle, high] = voices;
    bass.clock(counter);
    middle.clock(counter);
    high.clock(counter);
    let (one, two) = (middle.operators[0].phase >> 10, high.operators[1].phase >> 10);
    let mix = (one >> 2 ^ one >> 7 | one >> 3 | (two >> 5 ^ two >> 3)) & 1;
    // У большого барабана первый оператор либо сдвигает второго, либо не слышен вовсе.
    let first = bass.first();
    let boom = bass.operators[1].sound(if link == 0 { first >> 1 } else { 0 }) >> shift;
    let hat = middle.operators[0].at(mix << 9 | 0xD0 >> (2 * (hiss ^ mix)));
    let snare = middle.operators[1].at(0x100 << (one >> 8 & 1) ^ hiss << 8);
    let tom = high.operators[0].sound(0);
    (middle.last, high.last) = (hat, tom); // вернётся мелодия — первые операторы вспомнят и эти отсчёты
    let cymbal = high.operators[1].at(0x100 | mix << 9);
    let both = |a: i32, b: i32| ((a >> shift) + (b >> shift)).clamp(-most - 1, most);
    [boom, both(hat, snare), both(tom, cymbal)].map(|sound| sound * 2) // ударные вдвое громче
}
