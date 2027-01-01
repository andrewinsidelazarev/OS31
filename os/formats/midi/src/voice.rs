//! Голос: одна запись инструмента, которая сейчас звучит. Нота — это обычно один или два голоса: у рояля отдельно левая и правая сторона.
//!
//! Запись проигрываем быстрее или медленнее — выходит нужная высота. Две огибающие меняют её со временем: одна — громкость, другая —
//! высоту и фильтр. Два медленных качания (вибрато и второе, «для всего») добавляют дрожание. Всё это пересчитываем раз в кусок
//! ([`BLOCK`]), а внутри куска громкость и фильтр плавно идут от старого значения к новому.
use crate::{
    bank::{Bank, PART, Sound, Zone, set},
    channel::Channel,
    loops::{self, Walk},
};
use os::{alloc::boxed::Box, float};

/// Больше кадров за раз не считаем.
pub const BLOCK: usize = 64;

/// Звук одного куска: сам и то, что из него уйдёт в реверберацию, хорус и эхо.
pub struct Mix {
    pub dry: [[f32; 2]; BLOCK],
    pub sends: [[f32; BLOCK]; 3],
    /// Голоса складываем сперва в дорожки. Ноты одного инструмента идут в одни и те же стороны и эффекты, поэтому дорожка у них общая, и
    /// разливать её по пяти местам надо один раз, а не для каждой ноты.
    lanes: [Lane; LANES],
    busy: usize,
}
const LANES: usize = 12;
struct Lane {
    way: Way,
    sound: [f32; BLOCK],
}
/// Куда идёт звук: налево, направо и в три эффекта — с какой громкостью.
#[derive(Clone, Copy, PartialEq)]
struct Way {
    sides: [f32; 2],
    sends: [f32; 3],
}
impl Mix {
    pub fn new() -> Box<Mix> {
        const EMPTY: Lane = Lane { way: Way { sides: [0.0; 2], sends: [0.0; 3] }, sound: [0.0; BLOCK] };
        Box::new(Mix { dry: [[0.0; 2]; BLOCK], sends: [[0.0; BLOCK]; 3], lanes: [EMPTY; LANES], busy: 0 })
    }
    /// Новый кусок: тишина.
    pub fn begin(&mut self, count: usize) {
        self.dry[..count].fill([0.0; 2]);
        self.sends.iter_mut().for_each(|send| send[..count].fill(0.0));
        self.busy = 0;
    }
    /// Дорожка, которая идёт этим путём.
    fn lane(&mut self, way: Way, count: usize) -> &mut [f32] {
        let known = self.lanes[..self.busy].iter().position(|lane| lane.way == way);
        let at = known.unwrap_or_else(|| {
            if self.busy == LANES {
                self.pour(count);
            }
            self.lanes[self.busy].way = way;
            self.lanes[self.busy].sound[..count].fill(0.0);
            self.busy += 1;
            self.busy - 1
        });
        &mut self.lanes[at].sound[..count]
    }
    /// Разлить всё, что набралось.
    pub fn pour(&mut self, count: usize) {
        let [reverb, chorus, echo] = &mut self.sends;
        for Lane { way, sound } in &self.lanes[..self.busy] {
            let sound = &sound[..count];
            loops::pour(sound, &mut self.dry, reverb, way.sides, way.sends[0]);
            for (send, level) in [(&mut *chorus, way.sends[1]), (&mut *echo, way.sends[2])] {
                if level > 0.0 {
                    loops::send(sound, send, level);
                }
            }
        }
        self.busy = 0;
    }
}

/// Сколько раз по два раза в этом числе сотых полутона: 1200 сотых — октава, высота вдвое больше.
fn octaves(cents: f32) -> f32 {
    float::exp2(cents / 1200.0)
}

/// Огибающая: ожидание, атака, удержание, спад до постоянного уровня, а когда клавишу отпустили — затухание.
#[derive(Clone)]
struct Envelope {
    stage: Stage,
    /// Кадров до конца ступени.
    left: u32,
    level: f32,
    /// На сколько меняется за кадр: сам уровень — или, у громкости на спаде и затухании, его двоичный логарифм `power`. Громкость гаснет
    /// на столько-то децибелов в секунду, как у настоящей струны.
    slope: f32,
    power: f32,
    /// Кадров на ожидание, атаку, удержание, спад и затухание.
    times: [u32; 5],
    steady: f32,
    volume: bool,
}
#[derive(Clone, Copy, PartialEq, PartialOrd)]
enum Stage {
    Wait,
    Attack,
    Hold,
    Decay,
    Steady,
    Release,
    Done,
}
/// За время спада громкость падает на 96 дБ — в 2^15,95 раза.
const DROP: f32 = 15.945_3;
/// Тише этого голоса не слышно: −94 дБ.
const SILENT: f32 = 0.000_02;

fn frames(cents: f32, rate: f32) -> u32 {
    if cents < -11950.0 { 0 } else { (octaves(cents) * rate) as u32 }
}
impl Envelope {
    /// `numbers` — восемь настроек по порядку: пять времён (уровень — шестым числом из них) и как время зависит от клавиши.
    fn new(numbers: &[f32], key: u8, hurry: f32, volume: bool, rate: f32) -> Envelope {
        let far = 60.0 - f32::from(key);
        let time = |at: usize, plus: f32| frames((numbers[at] + plus).min(8000.0), rate);
        let steady = if volume { float::from_decibels(-numbers[4].clamp(0.0, 1440.0) / 10.0) } else { 1.0 - numbers[4].clamp(0.0, 1000.0) / 1000.0 };
        let mut envelope = Envelope {
            stage: Stage::Wait,
            left: time(0, 0.0),
            level: 0.0,
            slope: 0.0,
            power: 0.0,
            times: [0, (time(1, 0.0) as f32 * hurry) as u32, time(2, numbers[6] * far), time(3, numbers[7] * far), time(5, 0.0)],
            steady,
            volume,
        };
        if envelope.left == 0 {
            envelope.next();
        }
        envelope
    }
    /// Начать следующую ступень, у которой есть длина.
    fn next(&mut self) {
        loop {
            (self.stage, self.left, self.level, self.slope) = match self.stage {
                Stage::Wait => (Stage::Attack, self.times[1], 0.0, 1.0 / self.times[1].max(1) as f32),
                Stage::Attack => (Stage::Hold, self.times[2], 1.0, 0.0),
                Stage::Hold => {
                    let time = self.times[3];
                    self.power = 0.0;
                    let part = match self.volume {
                        true if self.steady > 0.0 => (float::log2(self.steady) / -DROP).min(1.0),
                        true => 1.0,
                        false => 1.0 - self.steady,
                    };
                    (Stage::Decay, (time as f32 * part) as u32, 1.0, if self.volume { -DROP } else { -1.0 } / time.max(1) as f32)
                }
                Stage::Decay => (Stage::Steady, u32::MAX, self.steady, 0.0),
                Stage::Steady | Stage::Release | Stage::Done => (Stage::Done, u32::MAX, 0.0, 0.0),
            };
            if self.left > 0 {
                return;
            }
        }
    }
    fn release(&mut self, shortest: u32) {
        self.stage = Stage::Release;
        self.left = if self.times[4] == 0 { shortest } else { self.times[4] };
        if self.level < 1e-9 && self.volume {
            self.left = 0;
            self.next();
        } else if self.volume {
            self.power = float::log2(self.level);
            self.slope = -DROP / self.left as f32;
        } else {
            self.slope = -self.level / self.left as f32;
        }
    }
    fn run(&mut self, mut time: u32) {
        while time > 0 {
            let now = time.min(self.left);
            if self.slope != 0.0 {
                if self.volume && self.stage >= Stage::Decay {
                    self.power += self.slope * now as f32;
                    self.level = float::exp2(self.power);
                } else {
                    self.level += self.slope * now as f32;
                }
            }
            time -= now;
            if self.left != u32::MAX {
                self.left -= now;
                if self.left == 0 {
                    self.next();
                }
            }
        }
    }
}

/// Качание: треугольник от −1 до 1, который начинается с нуля.
#[derive(Clone, Default)]
struct Wobble {
    wait: u32,
    /// Место в периоде, от 0 до 1, и на сколько оно сдвигается за кадр.
    phase: f32,
    step: f32,
    level: f32,
}
impl Wobble {
    fn new(numbers: &[f32], rate: f32) -> Wobble {
        // Частоту считают от самой низкой ноты: 8,176 Гц.
        Wobble { wait: frames(numbers[0].min(5000.0), rate), phase: 0.0, step: 8.176 * octaves(numbers[1].clamp(-16000.0, 4500.0)) / rate, level: 0.0 }
    }
    fn run(&mut self, time: u32) {
        if self.wait > time {
            self.wait -= time;
            return;
        }
        self.phase += self.step * time as f32;
        self.phase -= self.phase as u32 as f32;
        self.level = match self.phase {
            up if up < 0.25 => up * 4.0,
            down if down < 0.75 => 2.0 - down * 4.0,
            up => up * 4.0 - 4.0,
        };
    }
}

/// Фильтр: глушит всё выше среза, а около самого среза, если велик резонанс, звенит.
#[derive(Clone, Copy, Default)]
struct Filter {
    /// Множители и память: что они значат, сказано в `loops.rs` у [`loops::still`].
    now: [f32; 3],
    past: [f32; 2],
    on: bool,
    /// Фильтр сменила ручка, а не огибающая: перейти к нему сразу. Если от старого к далёкому новому идти плавно, на полпути он щёлкает.
    jump: bool,
    /// Громкость, когда фильтр выключен: резонанс убавляет её и тогда.
    flat: f32,
    cut: f32,
    resonance: f32,
}
impl Filter {
    /// Множители для среза в сотых полутона и резонанса в десятых долях децибела.
    fn tune(&mut self, cut: f32, resonance: f32, rate: f32) {
        (self.cut, self.resonance) = (cut, resonance);
        // Чем сильнее звон, тем тише всё остальное: так звучали карты, для которых придуман этот формат.
        let soft = float::from_decibels(-resonance / 10.0);
        self.flat = float::sqrt(soft);
        // Срез в 20 кГц и выше — фильтр открыт, считать нечего.
        let part = 8.176 * octaves(cut) / rate;
        self.on = part < 0.499 && cut < 13500.0;
        if self.on {
            let angle = core::f32::consts::PI * part;
            let k = float::sin(angle) / float::cos(angle);
            let norm = 1.0 / (1.0 + k * soft + k * k);
            self.now = [k * k * norm * self.flat, k * k * norm, 1.0 - 2.0 * k * soft * norm];
        }
    }
    /// Фильтр включился посреди звука: пусть думает, что до сих пор шёл такой же отсчёт, иначе начнёт с нуля и щёлкнет.
    fn begin(&mut self, one: f32) {
        let [a, _, keep] = self.now;
        let steady = one * self.flat;
        self.past = [steady * (1.0 - keep) * 0.25, steady * keep - one * a];
    }
}

#[derive(Clone)]
pub struct Voice {
    zone: u32,
    sound: u32,
    pub channel: u8,
    /// Какую клавишу нажали и какая звучит: песня может сдвинуть все ноты сразу.
    pub pressed: u8,
    /// Клавиша и сила удара для расчётов: зона может назначить свои.
    key: u8,
    force: u8,
    /// Давление на клавишу.
    pub touch: u8,
    /// Номер нажатия: у голосов одной ноты он общий.
    pub note: u32,
    pub down: bool,
    /// Клавишу держали, когда нажали среднюю педаль.
    pub caught: bool,
    /// Голос отдаёт своё место: гаснет за сотую долю секунды.
    pub leaving: bool,
    pub class: u16,
    /// Место в записи и шаг по ней: целые отсчёты — в старшей половине числа.
    at: u64,
    step: u64,
    volume: Envelope,
    sweep: Envelope,
    wobble: Wobble,
    vibrato: Wobble,
    filter: Filter,
    /// Настройки зоны вместе с правилами и ручками канала.
    gain: f32,
    sides: [f32; 2],
    pub sends: [f32; 2],
    pitch: f32,
    pitches: [f32; 3],
    cut: f32,
    resonance: f32,
    cuts: [f32; 2],
    shake: f32,
    /// Скольжение от прошлой ноты: сколько ещё сотых и сколько за кадр.
    pub glide: f32,
    pub glide_step: f32,
    /// Высота сейчас не та, что в `pitch`: её увели качание, огибающая или скольжение.
    moved: bool,
    /// Громкость в конце прошлого куска.
    last: f32,
}

/// Вогнутая кривая: громкость в децибелах, а ручка движется равномерно.
fn concave(x: f32) -> f32 {
    let x = (x * 127.0) as i32;
    if x >= 127 { 1.0 } else { float::log2((127 - x.max(0)) as f32 / 127.0) * (-400.0 / 960.0 * core::f32::consts::LOG10_2) }
}

impl Voice {
    pub fn new(bank: &Bank, zone: u32, channel: &Channel, number: u8, pressed: u8, key: u8, force: u8, note: u32, rate: f32) -> Voice {
        let Zone { set, sound, .. } = &bank.zones[zone as usize];
        let fixed = |what: usize, own: u8, least: i16| if (least..128).contains(&set[what]) { set[what] as u8 } else { own };
        let (key, force) = (fixed(set::FIXED_KEY, key, 0), fixed(set::FIXED_FORCE, force, 1));
        let nothing = Envelope::new(&[-12000.0; 8], 60, 1.0, true, rate);
        let mut voice = Voice {
            zone,
            sound: *sound,
            channel: number,
            pressed,
            key,
            force,
            touch: 0,
            note,
            down: true,
            caught: false,
            leaving: false,
            class: set[set::CLASS] as u16,
            at: 1 << 32,
            step: 0,
            volume: nothing.clone(),
            sweep: nothing,
            wobble: Wobble::default(),
            vibrato: Wobble::default(),
            filter: Filter::default(),
            gain: 0.0,
            sides: [0.0; 2],
            sends: [0.0; 2],
            pitch: 0.0,
            pitches: [0.0; 3],
            cut: 0.0,
            resonance: 0.0,
            cuts: [0.0; 2],
            shake: 0.0,
            glide: 0.0,
            glide_step: 0.0,
            moved: false,
            last: 0.0,
        };
        let sum = voice.turn(bank, channel, rate);
        voice.volume = Envelope::new(&sum[set::VOLUME..], key, 1.0, true, rate);
        // Чем сильнее удар, тем быстрее атака второй огибающей: до восьми раз.
        voice.sweep = Envelope::new(&sum[set::SWEEP..], key, (145.0 - f32::from(force)) / 144.0, false, rate);
        voice.wobble = Wobble::new(&sum[set::WOBBLE..], rate);
        voice.vibrato = Wobble::new(&sum[set::VIBRATO..], rate);
        voice.filter.tune(voice.cut, voice.resonance, rate);
        voice.filter.jump = false;
        voice.last = voice.gain * voice.volume.level;
        voice
    }
    /// Сложить настройки зоны с тем, что прибавляют правила: при нажатии и каждый раз, когда на канале повернули ручку.
    pub fn turn(&mut self, bank: &Bank, channel: &Channel, rate: f32) -> [f32; set::COUNT] {
        let zone = &bank.zones[self.zone as usize];
        let sound = &bank.sounds[self.sound as usize];
        let mut sum = zone.set.map(f32::from);
        // Банки сводили на слух на звуковых картах, которые понимали это число в два с половиной раза слабее, чем написано в описании.
        sum[set::QUIETER] *= 0.4;
        for rule in zone.rules.iter().filter(|rule| rule.most != 0) {
            let mut value = f32::from(rule.most) * self.source(channel, rule.from) * if rule.by == 0 { 1.0 } else { self.source(channel, rule.by) };
            if rule.positive {
                value = value.abs();
            }
            if rule.from == 0x0081 && usize::from(rule.to) == set::VIBRATO_PITCH {
                value *= channel.vibrato;
            }
            sum[usize::from(rule.to)] += value;
        }
        self.gain = float::from_decibels(-sum[set::QUIETER].clamp(0.0, 1440.0) / 10.0);
        let pan = (sum[set::PAN] / 1000.0).clamp(-0.5, 0.5);
        self.sides = [float::sqrt(0.5 - pan), float::sqrt(0.5 + pan)];
        self.sends = [set::REVERB, set::CHORUS].map(|what| (sum[what] / 1000.0).clamp(0.0, 1.0));
        self.pitch = (f32::from(self.key) - f32::from(sound.root)) * sum[set::SCALE]
            + sum[set::SEMITONES] * 100.0
            + sum[set::CENTS]
            + f32::from(sound.cents)
            + channel.shift();
        self.pitches = [sum[set::WOBBLE_PITCH], sum[set::VIBRATO_PITCH], sum[set::SWEEP_PITCH]];
        let filter = (sum[set::CUT].clamp(1500.0, 13500.0), sum[set::RESONANCE].clamp(0.0, 960.0));
        self.filter.jump |= filter != (self.cut, self.resonance);
        (self.cut, self.resonance) = filter;
        self.cuts = [sum[set::WOBBLE_CUT], sum[set::SWEEP_CUT]];
        self.shake = sum[set::WOBBLE_GAIN];
        if self.volume.stage < Stage::Release {
            self.volume.times[4] = frames(sum[set::VOLUME + 5].min(8000.0), rate);
        }
        self.pace(sound, 0.0, rate);
        sum
    }
    /// Значение источника правила: от 0 до 1, а у двустороннего — от −1 до 1.
    fn source(&self, channel: &Channel, from: u16) -> f32 {
        let number = usize::from(from & 0x7F);
        let x = match number {
            ruler if from & 0x80 != 0 => f32::from(channel.rulers[ruler]) / 128.0,
            0 => 1.0,
            2 => f32::from(self.force) / 128.0,
            3 => f32::from(self.key) / 128.0,
            10 => f32::from(self.touch) / 128.0,
            13 => f32::from(channel.pressure) / 128.0,
            14 => f32::from(channel.bend) / 16384.0,
            _ => channel.reach / 128.0,
        };
        let x = if from & 0x100 != 0 { 1.0 - x } else { x };
        let curve = |x: f32| match from >> 10 {
            0 => x,
            1 => concave(x),
            2 => 1.0 - concave(1.0 - x),
            _ => f32::from(u8::from(x >= 0.5)),
        };
        match from & 0x200 != 0 {
            false => curve(x),
            true if from >> 10 == 3 => curve(x) * 2.0 - 1.0,
            true if x > 0.5 => curve(x * 2.0 - 1.0),
            true => -curve(1.0 - x * 2.0),
        }
    }
    /// Шаг по записи для высоты, которая сейчас нужна.
    fn pace(&mut self, sound: &Sound, plus: f32, rate: f32) {
        self.step = ((octaves(self.pitch + plus) * sound.rate / rate).min(60.0) * 4_294_967_296.0) as u64;
    }

    pub fn released(&self) -> bool {
        self.volume.stage >= Stage::Release
    }
    /// Прошла ли атака: пока она идёт, голос не отбирают.
    pub fn settled(&self) -> bool {
        self.volume.stage >= Stage::Hold
    }
    pub fn loudness(&self) -> f32 {
        self.volume.level * self.gain
    }
    /// Отпустить: дальше голос гаснет сам.
    pub fn release(&mut self, bank: &Bank, rate: f32) {
        let shortest = (rate / 100.0) as u32;
        self.volume.release(shortest);
        self.sweep.release(shortest);
        let sound = &bank.sounds[self.sound as usize];
        if let Some(open) = sound.open {
            // Петля больше не нужна: запись доигрывает до конца. Короткая петля стояла в памяти несколько раз подряд — вернёмся в первый.
            if let Some(over) = ((self.at >> 32) as u32).checked_sub(sound.edge - sound.length) {
                self.at -= u64::from(over - over % sound.turn) << 32;
            }
            self.sound = open;
        }
    }
    /// Погасить быстро, но без щелчка.
    pub fn leave(&mut self, rate: f32) {
        self.leaving = true;
        for envelope in [&mut self.volume, &mut self.sweep] {
            envelope.times[4] = 0;
            envelope.release((rate / 100.0) as u32);
        }
    }

    /// Прожить кусок времени: огибающие, качание, высота. Ответ — громкость в его начале и в конце.
    fn live(&mut self, bank: &Bank, time: u32, rate: f32) -> [f32; 2] {
        let moves = self.pitches != [0.0; 3] || self.glide != 0.0;
        if core::mem::replace(&mut self.moved, moves) || moves {
            let [wobble, vibrato, sweep] = self.pitches;
            let plus = self.wobble.level * wobble + self.vibrato.level * vibrato + self.sweep.level * sweep;
            self.pace(&bank.sounds[self.sound as usize], plus + self.glide, rate);
            let step = self.glide_step * time as f32;
            self.glide = if self.glide.abs() <= step { 0.0 } else { self.glide - step.copysign(self.glide) };
        }
        self.volume.run(time);
        if self.pitches[2] != 0.0 || self.cuts[1] != 0.0 {
            self.sweep.run(time);
        }
        if self.pitches[0] != 0.0 || self.cuts[0] != 0.0 || self.shake != 0.0 {
            self.wobble.run(time);
        }
        if self.pitches[1] != 0.0 {
            self.vibrato.run(time);
        }
        let shake = if self.shake == 0.0 { 1.0 } else { float::from_decibels(self.wobble.level * self.shake / 10.0) };
        let gain = self.gain * self.volume.level * shake;
        [core::mem::replace(&mut self.last, gain), gain]
    }
    /// Слышно ли голос ещё: у многих зон громкость спадает до нуля, хотя клавишу держат.
    fn heard(&self) -> bool {
        let fallen = matches!(self.volume.stage, Stage::Decay | Stage::Steady) && self.volume.level < SILENT && self.volume.steady < SILENT;
        self.volume.stage != Stage::Done && !fallen
    }

    /// Прибавить к `mix` следующие `count` кадров. Ответ — звучит ли голос дальше.
    pub fn play(&mut self, bank: &Bank, mix: &mut Mix, count: usize, echo: f32, rate: f32) -> bool {
        let [mut from, mut to] = self.live(bank, count as u32, rate);
        let cut = self.cut + self.wobble.level * self.cuts[0] + self.sweep.level * self.cuts[1];
        let mut before = self.filter;
        if cut != before.cut || self.resonance != before.resonance {
            self.filter.tune(cut.min(20000.0), self.resonance, rate);
            if !before.on || before.jump {
                before.now = self.filter.now;
            }
            self.filter.jump = false;
        }
        if !self.filter.on {
            (from, to) = (from * self.filter.flat, to * self.filter.flat);
        }
        let part = 1.0 / count as f32;
        // Множители фильтра и громкость идут от прошлых к новым весь кусок.
        let steps = [0, 1, 2].map(|at| (self.filter.now[at] - before.now[at]) * part);
        let (gain, slope) = (from / loops::ONE, (to - from) * part / loops::ONE);

        let sound = &bank.sounds[self.sound as usize];
        let edge = u64::from(sound.edge) << 32;
        let lane = mix.lane(Way { sides: self.sides, sends: [self.sends[0], self.sends[1], echo] }, count);
        let mut done = 0;
        while done < count {
            while self.at >= edge {
                if sound.length == 0 {
                    return false; // запись без петли кончилась
                }
                self.at -= u64::from(sound.length) << 32;
            }
            // Сколько отсчётов до конца записи или петли: обычно — весь кусок.
            let step = (self.step >> (32 - loops::PART)) as u32;
            let mut now = count - done;
            if self.at + self.step * now as u64 > edge {
                now = now.min((((edge - self.at) >> (32 - loops::PART)) as u32 / step.max(1)) as usize + 1);
                while now > 1 && self.at + self.step * (now as u64 - 1) >= edge {
                    now -= 1;
                }
            }
            let (to, late) = (&mut lane[done..done + now], done as f32);
            let (data, place) = (&sound.data[(self.at >> 32) as usize - 1..], self.at as u32 >> (32 - loops::PART));
            let walk = Walk { data, place, step, gain: gain + slope * late, slope };
            if !self.filter.on {
                loops::plain(walk, to);
            } else {
                if !core::mem::replace(&mut before.on, true) {
                    self.filter.begin(loops::first(data, place));
                }
                if steps == [0.0; 3] {
                    loops::still(walk, to, self.filter.now, &mut self.filter.past);
                } else {
                    let now = [0, 1, 2].map(|at| before.now[at] + steps[at] * late);
                    loops::moving(walk, to, now, steps, &mut self.filter.past);
                }
            }
            self.at += self.step * now as u64;
            done += now;
        }
        self.heard()
    }

    /// Мощность сейчас: средняя в этой части записи, с громкостью голоса.
    pub fn power(&self, bank: &Bank) -> f32 {
        let sound = &bank.sounds[self.sound as usize];
        let part = ((self.at >> 32) as usize / PART).min(sound.power.len() - 1);
        sound.power[part] * self.last * self.last
    }
    /// Прожить кусок времени молча. Ответ — мощность, которая вышла бы, и звучит ли голос дальше.
    pub fn skip(&mut self, bank: &Bank, time: u32, rate: f32) -> (f32, bool) {
        let [from, to] = self.live(bank, time, rate);
        let sound = &bank.sounds[self.sound as usize];
        let part = ((self.at >> 32) as usize / PART).min(sound.power.len() - 1);
        self.at += self.step * u64::from(time);
        let over = ((self.at >> 32) as u32).checked_sub(sound.edge);
        if let (Some(over), true) = (over, sound.length > 0) {
            self.at -= u64::from(over / sound.length + 1) * u64::from(sound.length) << 32;
        }
        let gain = (from + to) / 2.0;
        (sound.power[part] * gain * gain, (over.is_none() || sound.length > 0) && self.heard())
    }
}
