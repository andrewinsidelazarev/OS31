//! Эффекты: реверберация (отзвук зала), хорус (звук будто от нескольких инструментов сразу) и эхо.
//!
//! Все три — линии задержки. Звук кладём в кольцо и достаём из него позже; достанем одно и то же много раз с разными задержками — выйдет
//! зал. Реверберация устроена по открытой программе Freeverb: на каждую сторону восемь колец, где звук ходит по кругу и гаснет, и ещё
//! четыре, которые размазывают его во времени.
//!
//! НАСТРОЙКИ. Песни для Roland (GS) и Yamaha (XG) сами заказывают зал и хорус ([`Orders`]). Устройства эффектов обе фирмы не раскрывают,
//! поэтому заказ переводим в обычные величины — секунды отзвука, частоту и глубину качания — и меняем свой эффект во столько же раз, во
//! сколько он изменился бы у них.
use crate::{
    play::Mode,
    voice::{BLOCK, Mix},
};
use os::{
    Result,
    alloc::vec::Vec,
    codec::room,
    float::{exp2, fma, log2},
};

/// Кольца реверберации, кадров при частоте 44100; у правой стороны каждое чуть длиннее.
const ROUND: [u32; 8] = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];
const SMEAR: [u32; 4] = [556, 441, 341, 225];
const RIGHT: u32 = 23;
/// Какая доля звука возвращается на следующий круг и какая доля высоких на нём теряется.
const BACK: f32 = 0.84;
const DAMP: f32 = 0.2;
const BACK_MOST: f32 = 0.985;
const INPUT: f32 = 0.03;
/// Хорус: задержка и размах качания, секунды, частота, Гц, громкость. Кольцо длиной в 46 мс.
const DELAY: f32 = 0.013;
const DEPTH: f32 = 0.004;
const SWING: f32 = 0.5;
const CHORUS: f32 = 0.8;
const CHORUS_LINE: f32 = 0.0464;
/// Эхо: слева через 0,3 секунды, справа через 0,2.
const ECHO: [f32; 2] = [0.3, 0.2];
const ECHO_BACK: f32 = 0.35;
const ECHO_LEVEL: f32 = 0.7;
const ECHO_MOST: f32 = 1.5;

/// Куда идёт ручка 94. У Roland это эхо, у Yamaha — эффект, который выбрала песня, а в General MIDI её нет.
#[derive(Clone, Copy, PartialEq)]
enum Route {
    Nowhere,
    Reverb,
    Chorus,
    Echo,
}

/// Что песня заказала. Числа лежат так же, как в самих синтезаторах, — по их адресам.
#[derive(Clone)]
pub struct Orders {
    mode: Mode,
    /// Чей заказ был последним.
    yamaha: bool,
    /// Roland, адреса `40 01 30`…`3F`: восемь чисел реверберации, восемь — хоруса.
    gs: [u8; 16],
    /// Yamaha, адреса `02 01 00`…`5F`: реверберация, хорус и третий эффект на выбор.
    xg: [u8; 0x60],
}
/// Готовые наборы Roland: какой зал, сколько срезать высоких, громкость, время.
const ROLAND_ROOMS: [[u8; 4]; 8] =
    [[0, 3, 64, 80], [1, 4, 64, 56], [2, 0, 64, 64], [3, 4, 64, 72], [4, 0, 64, 64], [5, 0, 64, 88], [6, 0, 64, 32], [7, 0, 64, 64]];
/// Готовые хорусы: срез, громкость, возврат, задержка, частота, глубина, доля в реверберацию.
const ROLAND_CHORUS: [[u8; 7]; 8] = [
    [0, 64, 0, 112, 3, 5, 0],
    [0, 64, 5, 80, 9, 19, 0],
    [0, 64, 8, 80, 3, 19, 0],
    [0, 64, 16, 64, 9, 16, 0],
    [0, 64, 64, 127, 2, 24, 0],
    [0, 64, 112, 127, 1, 5, 0],
    [0, 64, 0, 127, 0, 127, 0],
    [0, 64, 80, 127, 0, 127, 0],
];
/// Во сколько раз отзвук зала короче и тише, чем у большого: три комнаты, два зала, пластина и две задержки.
const ROOMS: [(f32, f32); 8] = [(0.5, 0.75), (1.0, 1.2), (0.7, 0.85), (0.9, 1.05), (1.0, 1.0), (0.55, 0.85), (1.0, 1.0), (1.0, 1.0)];
/// Отзвук большого зала Roland, секунды.
const HALL: f32 = 1.82;

impl Orders {
    pub fn new(mode: Mode) -> Orders {
        let mut orders = Orders { mode, yamaha: mode == Mode::Yamaha, gs: [0; 16], xg: [0; 0x60] };
        let yamaha = orders.yamaha;
        orders.roland(0, 4);
        orders.roland(8, 2);
        for (at, value) in [(0x00, 1), (0x0C, 64), (0x20, 0x41), (0x2C, 64), (0x40, 5)] {
            orders.yamaha(at, value);
        }
        orders.yamaha = yamaha;
        orders
    }
    pub fn roland(&mut self, at: u8, value: u8) {
        self.yamaha = false;
        self.gs[usize::from(at)] = value;
        match (at, usize::from(value)) {
            (0, room @ 0..8) => self.gs[1..5].copy_from_slice(&ROLAND_ROOMS[room]),
            (8, chorus @ 0..8) => self.gs[9..16].copy_from_slice(&ROLAND_CHORUS[chorus]),
            _ => {}
        }
    }
    pub fn yamaha(&mut self, at: u8, value: u8) {
        // Третий эффект залом и хорусом не управляет: чей у них заказ, он не решает.
        self.yamaha |= at < 0x40;
        let at = usize::from(at);
        self.xg[at] = value;
        match at {
            // Другой тип — и настройки у него свои. Время зала ставим «какое положено», у задержек третьего эффекта — тоже.
            0x00 => (self.xg[1], self.xg[2]) = (0, 0xFF),
            0x01 => self.xg[2] = 0xFF,
            0x20 | 0x21 => {
                if at == 0x20 {
                    self.xg[0x21] = 0;
                }
                // Частота, глубина, возврат, задержка: хорус, «челеста», «флэнжер», «симфонический».
                let usual = match self.xg[0x20] {
                    0x42 => [12, 32, 64, 0],
                    0x43 => [14, 14, 104, 2],
                    0x44 => [12, 25, 64, 0],
                    _ => [6, 54, 77, 106],
                };
                self.xg[0x22..0x26].copy_from_slice(&usual);
            }
            0x40 => self.xg[0x41..0x56].fill(0),
            _ => {}
        }
    }
    /// Перевести заказ в настройки эффектов.
    fn settings(&self, rate: f32) -> Settings {
        // Хвост отзвука: сколько секунд и насколько громкий — сейчас и у зала по умолчанию.
        let ((seconds, wet), (usual, usual_wet), soft) = match self.yamaha {
            true => {
                let (room, time) = match (self.xg[0], self.xg[1]) {
                    (1 | 3, 1) | (0x10 | 0x11, _) => (4, None),
                    (1 | 3, _) => (3, None),
                    (2, kind @ 0..=2) => (usize::from(kind), None),
                    (2, _) => (0, None),
                    (4, _) => (5, None),
                    (0x12, _) => (4, Some(12.0)), // каньон
                    (0x13, _) => (4, Some(0.6)),  // подвал
                    _ => (4, Some(0.0)),
                };
                let time = if self.xg[2] == 0xFF || time == Some(0.0) { time } else { Some(yamaha_seconds(self.xg[2])) };
                let of = |room: usize| (roland_seconds(ROLAND_ROOMS[room][3]) * ROOMS[room].0, ROOMS[room].1);
                let (own, level) = of(room);
                ((time.unwrap_or(own), level * f32::from(self.xg[0x0C]) / 64.0), of(3), 0)
            }
            false => {
                let (short, level) = ROOMS[usize::from(self.gs[1] & 7)];
                ((roland_seconds(self.gs[4]) * short, level * f32::from(self.gs[3]) / 64.0), (HALL, 1.0), self.gs[2] & 7)
            }
        };
        // Время отзвука обратно логарифму возврата: чтобы хвост стал вдвое длиннее, из возврата берут квадратный корень.
        let back = if seconds > 0.0 { exp2(log2(BACK) * usual / seconds).min(BACK_MOST) } else { BACK };
        let wet = if seconds > 0.0 { wet / usual_wet } else { 0.0 };
        let cutoff = f32::from(7 - soft) / 7.0 * 16000.0 + 200.0;
        let soften = if soft == 0 { 0.0 } else { 1.0 - exp2(-core::f32::consts::TAU * core::f32::consts::LOG2_E * cutoff / rate) };

        // Хорус: частота, глубина, задержка, возврат — тоже сейчас и по умолчанию.
        let number = |at: usize| f32::from(self.xg[at]);
        let roland = |at: usize| f32::from(self.gs[at]);
        let (now, usual, level, to_reverb) = match self.yamaha {
            true => (
                [yamaha_hertz(self.xg[0x22]), number(0x23) + 1.0, yamaha_delay(self.xg[0x25]), (number(0x24) - 64.0) / 65.5],
                [yamaha_hertz(6), 55.0, yamaha_delay(106), 13.0 / 65.5],
                if matches!(self.xg[0x20], 0x41..=0x44 | 0x48 | 0x57) { number(0x2C) / 64.0 } else { 0.0 },
                number(0x2E) / 64.0,
            ),
            false => (
                [roland(13), roland(14) + 1.0, roland_delay(self.gs[12]), roland(11) / 131.0],
                [3.0, 20.0, roland_delay(80), 8.0 / 131.0],
                roland(10) / 64.0,
                roland(15) / 127.0,
            ),
        };
        // Задержка с размахом не должна ни обогнать запись, ни выйти за кольцо.
        let depth = (DEPTH * now[1] / usual[1]).min(CHORUS_LINE / 2.0 - 0.0001);
        let delay = (DELAY * now[2] / usual[2]).min(CHORUS_LINE - 0.0001 - depth).max(depth + 2.0 / rate);

        let mut settings = Settings {
            back,
            wet,
            soften,
            // Отзвук кончился — реверберацию не считаем.
            tail: 3.0 * (log2(BACK) / log2(back)).max(1.0),
            delay,
            depth,
            swing: SWING * now[0] / usual[0],
            chorus: CHORUS * level,
            chorus_back: (now[3] - usual[3]).clamp(-0.9, 0.9),
            to_reverb,
            echo: [ECHO[0], ECHO[1], ECHO[0]],
            echo_back: ECHO_BACK,
            route: Route::Echo,
        };
        match self.mode {
            Mode::General | Mode::General2 => settings.route = Route::Nowhere,
            Mode::Yamaha => self.third(&mut settings),
            Mode::Any | Mode::Roland => {}
        }
        settings
    }
    /// Третий эффект Yamaha — любой на выбор. Из него умеем задержки; залы и хорусы отдаём своим залу и хорусу.
    fn third(&self, settings: &mut Settings) {
        settings.route = match self.xg[0x40] {
            _ if self.xg[0x5A] == 0 => Route::Nowhere, // включён в разрыв одной партии: ручка 94 ни при чём
            kind @ 5..=8 => {
                // Настройки стоят по две на число. Какие из них — задержки слева, справа, возврата и какая — сила возврата, зависит от вида.
                let places = [[1, 2, 4, 5], [1, 2, 3, 5], [1, 3, 1, 2], [1, 2, 1, 3]][usize::from(kind) - 5];
                let [left, right, back, power] = places.map(|number| {
                    let at = 0x40 + number * 2;
                    u16::from(self.xg[at]) << 7 | u16::from(self.xg[at + 1])
                });
                let seconds = |tenths: u16, usual: f32| if tenths == 0 { usual } else { (f32::from(tenths) / 10_000.0).min(ECHO_MOST) };
                let left = seconds(left, ECHO[0]);
                settings.echo = [left, seconds(right, ECHO[1]), seconds(back, left)];
                if power != 0 {
                    settings.echo_back = ((f32::from(power & 0x7F) - 64.0) / 64.0).clamp(-0.9, 0.9);
                }
                Route::Echo
            }
            1..=4 | 9..=0x13 => Route::Reverb,
            0x41..=0x44 => Route::Chorus,
            _ => Route::Nowhere,
        };
    }
}
/// Время отзвука у Roland: каждые тридцать два деления — вдвое дольше.
fn roland_seconds(value: u8) -> f32 {
    (HALL * exp2((f32::from(value) - 64.0) / 32.0)).min(6.4)
}
fn roland_delay(value: u8) -> f32 {
    let value = f32::from(value);
    if value < 100.0 { value * 0.0787 } else { 10.0 + (value - 100.0) * 0.556 }
}
/// Таблицы Yamaha: время — по 0,1 секунды, потом по 0,5, по секунде и по пять.
fn yamaha_seconds(value: u8) -> f32 {
    let value = f32::from(value.min(69));
    match value {
        _ if value < 48.0 => 0.3 + value * 0.1,
        _ if value < 58.0 => 5.5 + (value - 48.0) * 0.5,
        _ if value < 68.0 => 11.0 + value - 58.0,
        _ => 25.0 + (value - 68.0) * 5.0,
    }
}
/// Частота качания: 64 деления по 0,042 Гц, а дальше каждые двенадцать деление вдвое крупнее.
fn yamaha_hertz(value: u8) -> f32 {
    let (mut left, mut step, mut hertz) = (value, 0.042, 0.0);
    let mut most = 64;
    while left > 0 {
        let now = left.min(most);
        hertz += f32::from(now) * step;
        (left, step, most) = (left - now, step * 2.0, 12);
    }
    hertz
}
fn yamaha_delay(value: u8) -> f32 {
    let value = f32::from(value);
    if value < 100.0 { value * 0.1 } else { 10.0 + (value - 100.0) * 1.48 }
}

struct Settings {
    back: f32,
    wet: f32,
    soften: f32,
    tail: f32,
    delay: f32,
    depth: f32,
    swing: f32,
    chorus: f32,
    chorus_back: f32,
    to_reverb: f32,
    echo: [f32; 3],
    echo_back: f32,
    route: Route,
}

/// Кольцо: сюда пишем и отсюда же, с самого старого места, читаем.
struct Ring {
    line: Vec<f32>,
    at: usize,
    /// Прошлый выход: с ним смешиваем новый, и высокие гаснут быстрее низких.
    low: f32,
}
impl Ring {
    fn new(size: f32) -> Result<Ring> {
        Ok(Ring { line: room(size as usize)?, at: 0, low: 0.0 })
    }
    /// Пройти кольцо кусками до его конца: внутри куска проверок нет.
    fn each(&mut self, count: usize, mut part: impl FnMut(&mut [f32], core::ops::Range<usize>)) {
        let mut done = 0;
        while done < count {
            let now = (count - done).min(self.line.len() - self.at);
            part(&mut self.line[self.at..self.at + now], done..done + now);
            self.at = if self.at + now == self.line.len() { 0 } else { self.at + now };
            done += now;
        }
    }
    fn clear(&mut self) {
        self.line.fill(0.0);
        self.low = 0.0;
    }
}

/// Эффект, в который давно ничего не приходило, не считаем.
#[derive(Default)]
struct Sleep {
    quiet: u32,
    asleep: bool,
}
enum Work {
    Go,
    /// Только что уснул: кольца надо очистить.
    Stop,
    Skip,
}
impl Sleep {
    fn step(&mut self, input: &[f32], tail: f32) -> Work {
        if input.iter().any(|&one| one != 0.0) {
            (self.quiet, self.asleep) = (0, false);
            return Work::Go;
        }
        if self.asleep {
            return Work::Skip;
        }
        self.quiet += input.len() as u32;
        if (self.quiet as f32) < tail {
            return Work::Go;
        }
        self.asleep = true;
        Work::Stop
    }
}

pub struct Effects {
    rate: f32,
    now: Settings,
    round: Vec<[Ring; 2]>,
    smear: Vec<[Ring; 2]>,
    soft: f32,
    chorus: Ring,
    phase: f32,
    echo: Ring,
    sleep: [Sleep; 3],
}
impl Effects {
    pub fn new(rate: f32) -> Result<Effects> {
        let scale = rate / 44100.0;
        let pair = |size: u32| Ok([Ring::new(size as f32 * scale)?, Ring::new((size + RIGHT) as f32 * scale)?]);
        Ok(Effects {
            rate,
            now: Orders::new(Mode::Any).settings(rate),
            round: ROUND.into_iter().map(pair).collect::<Result<_>>()?,
            smear: SMEAR.into_iter().map(pair).collect::<Result<_>>()?,
            soft: 0.0,
            chorus: Ring::new(CHORUS_LINE * rate)?,
            phase: 0.0,
            echo: Ring::new(ECHO_MOST * rate + BLOCK as f32)?,
            sleep: [const { Sleep { quiet: 0, asleep: true } }; 3],
        })
    }
    pub fn order(&mut self, orders: &Orders) {
        self.now = orders.settings(self.rate);
    }
    /// Забыть всё, что ещё звучит: песню продолжат с другого места.
    pub fn clear(&mut self) {
        self.round.iter_mut().chain(&mut self.smear).flatten().chain([&mut self.chorus, &mut self.echo]).for_each(Ring::clear);
        (self.soft, self.phase) = (0.0, 0.0); // и хорус качается с начала: иначе одно и то же место звучит каждый раз чуть по-другому
        self.sleep = [const { Sleep { quiet: 0, asleep: true } }; 3];
    }
    /// Прибавить эффекты к куску звука.
    pub fn play(&mut self, mix: &mut Mix, count: usize) {
        let [reverb, chorus, echo] = &mut mix.sends;
        let (reverb, chorus, echo) = (&mut reverb[..count], &mut chorus[..count], &mut echo[..count]);
        let dry = &mut mix.dry[..count];
        match self.now.route {
            Route::Reverb => reverb.iter_mut().zip(&*echo).for_each(|(to, one)| *to += one),
            Route::Chorus => chorus.iter_mut().zip(&*echo).for_each(|(to, one)| *to += one),
            Route::Echo | Route::Nowhere => {}
        }
        if self.now.route != Route::Echo {
            echo.fill(0.0);
        }
        // Хорус — первым: песня может попросить пустить и его в реверберацию.
        self.play_chorus(chorus, dry, reverb);
        self.play_reverb(reverb, dry);
        self.play_echo(echo, dry);
    }
    fn play_reverb(&mut self, input: &mut [f32], dry: &mut [[f32; 2]]) {
        if self.now.wet == 0.0 {
            input.fill(0.0);
        }
        match self.sleep[0].step(input, self.now.tail * self.rate) {
            Work::Go => {}
            Work::Stop => {
                self.soft = 0.0;
                return self.round.iter_mut().chain(&mut self.smear).flatten().for_each(Ring::clear);
            }
            Work::Skip => return,
        }
        let Settings { back, wet, soften, .. } = self.now;
        for one in input.iter_mut() {
            *one *= INPUT;
            if soften != 0.0 {
                self.soft += soften * (*one - self.soft);
                *one = self.soft;
            }
        }
        for side in 0..2 {
            let mut sum = [0.0f32; BLOCK];
            let sum = &mut sum[..input.len()];
            for ring in &mut self.round {
                let ring = &mut ring[side];
                let mut low = ring.low;
                ring.each(input.len(), |line, place| {
                    for ((slot, sum), &one) in line.iter_mut().zip(&mut sum[place.clone()]).zip(&input[place]) {
                        let old = *slot;
                        *sum += old;
                        low = fma(low, DAMP, old * (1.0 - DAMP));
                        *slot = fma(low, back, one);
                    }
                });
                ring.low = low;
            }
            for ring in &mut self.smear {
                ring[side].each(sum.len(), |line, place| {
                    for (slot, one) in line.iter_mut().zip(&mut sum[place]) {
                        let old = *slot;
                        *slot = fma(old, 0.5, *one);
                        *one = old - *one;
                    }
                });
            }
            for (to, &one) in dry.iter_mut().zip(&*sum) {
                to[side] = fma(one, wet, to[side]);
            }
        }
    }
    fn play_chorus(&mut self, input: &mut [f32], dry: &mut [[f32; 2]], reverb: &mut [f32]) {
        let Settings { delay, depth, swing, chorus, chorus_back, to_reverb, .. } = self.now;
        if chorus == 0.0 {
            input.fill(0.0);
        }
        // С возвратом звук ходит по кругу, пока не ослабнет в тысячу раз.
        let rounds = if chorus_back == 0.0 { 1.0 } else { 2.0 + 10.0 / -log2(chorus_back.abs()) };
        match self.sleep[1].step(input, CHORUS_LINE * rounds * self.rate) {
            Work::Go => {}
            Work::Stop => return self.chorus.clear(),
            Work::Skip => return,
        }
        let (delay, depth, step) = (delay * self.rate, depth * self.rate, swing / self.rate);
        let size = self.chorus.line.len();
        for ((to, &one), reverb) in dry.iter_mut().zip(&*input).zip(reverb) {
            // Две задержки медленно качаются, правая отстаёт от левой на четверть качания.
            let mut sum = 0.0;
            for (side, shift) in [0.0, 0.25].into_iter().enumerate() {
                let phase = if self.phase + shift < 1.0 { self.phase + shift } else { self.phase + shift - 1.0 };
                let wave = 4.0 * if phase < 0.5 { phase } else { 1.0 - phase } - 1.0;
                let back = fma(depth, wave, delay);
                let whole = back as usize;
                let near = |back: usize| if self.chorus.at >= back { self.chorus.at - back } else { self.chorus.at + size - back };
                // Место между двумя отсчётами: ближний свежее дальнего.
                let (fresh, old) = (self.chorus.line[near(whole)], self.chorus.line[near(whole + 1)]);
                let tap = fma(old - fresh, back - whole as f32, fresh);
                to[side] = fma(tap, chorus, to[side]);
                sum += tap;
            }
            self.chorus.line[self.chorus.at] = fma(sum, 0.5 * chorus_back, one);
            *reverb = fma(sum, 0.5 * chorus * to_reverb, *reverb);
            self.chorus.at = if self.chorus.at + 1 == size { 0 } else { self.chorus.at + 1 };
            self.phase += step;
            if self.phase >= 1.0 {
                self.phase -= 1.0;
            }
        }
    }
    fn play_echo(&mut self, input: &[f32], dry: &mut [[f32; 2]]) {
        match self.sleep[2].step(input, 3.0 * self.rate) {
            Work::Go => {}
            Work::Stop => return self.echo.clear(),
            Work::Skip => return,
        }
        let size = self.echo.line.len();
        let mut places = self.now.echo.map(|time| {
            let back = ((time * self.rate) as usize).clamp(1, size - 1);
            (self.echo.at + size - back) % size
        });
        for (to, &one) in dry.iter_mut().zip(input) {
            let [left, right, back] = places.map(|place| self.echo.line[place]);
            self.echo.low += 0.4 * (back - self.echo.low);
            self.echo.line[self.echo.at] = fma(self.echo.low, self.now.echo_back, one);
            to[0] = fma(left, ECHO_LEVEL, to[0]);
            to[1] = fma(right, ECHO_LEVEL, to[1]);
            let next = |place: usize| if place + 1 == size { 0 } else { place + 1 };
            (places, self.echo.at) = (places.map(next), next(self.echo.at));
        }
    }
}
