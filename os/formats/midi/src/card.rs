//! Песню играет сам синтезатор карты Evo: SAM2695 на ZX-MultiSound. Банк не нужен — инструменты у него свои, а мы только передаём
//! ноты: каждое событие песни — это сообщение из двух или трёх байтов.
//!
//! Перед песней и после перемотки служба evosound сбрасывает синтезатор: ручки у него стоят так, как велит General MIDI. Поэтому
//! после перемотки повторяем всё, что песня успела накрутить к этому месту, — кроме нот.
//!
//! ГРОМКОСТЬ синтезатора общая, и ею распоряжается программа: ползунок. Но и песня вправе её менять — обычно чтобы плавно
//! затихнуть. Чтобы они не мешали друг другу, просьбу песни исполняем ручкой 11 каждого канала: громкость синтезатор считает
//! одинаково по обеим, и канал, прикрученный вдвое, звучит как всё вместе вдвое тише.
//!
//! СБРОС посреди песни синтезатору не передаём по той же причине — он вернул бы громкость на полную, — а ставим ручки на место
//! сами. В начале же песни всё и так стоит на месте.
use crate::{
    channel::{MIDDLE, ruler},
    smf::{Score, UNITS, What},
    song::TAIL,
};
use os::{
    alloc::{vec, vec::Vec},
    codec::{Out, Song},
};

/// За раз отдаём столько: сотую долю секунды.
const STEP: u32 = UNITS / 100;
/// Ручка 11, повёрнутая до конца, — не 127, а на 6 дБ тише. Инструменты синтезатор складывает внутри себя, и если их много и все громкие,
/// полной громкости в сумму не поместить: верхушки звука срезаются, и песня хрипит. Поэтому тише делаем каждый инструмент, до сложения.
const FULL: u8 = 90;
/// Ручку песня не трогала.
const UNTOUCHED: u8 = 0xFF;
const DRUMS: usize = 9;

#[derive(Clone)]
struct Channel {
    rulers: [u8; 128],
    program: u8,
    bend: u16,
    pressure: u8,
    /// Параметры, у которых своей ручки нет: свой ли список, номер, число — старшая и младшая части.
    parameters: Vec<(bool, u16, [u8; 2])>,
    parameter: (bool, [u8; 2]),
    /// Сколько клавиш нажато и как громко звучит — для столбика.
    down: u8,
    loud: f32,
}
impl Default for Channel {
    fn default() -> Channel {
        Channel {
            rulers: [UNTOUCHED; 128],
            program: UNTOUCHED,
            bend: MIDDLE,
            pressure: 0,
            parameters: Vec::new(),
            parameter: (false, [0x7F; 2]),
            down: 0,
            loud: 0.0,
        }
    }
}
impl Channel {
    fn ruler(&self, number: u8, usual: u8) -> u8 {
        match self.rulers[usize::from(number)] {
            UNTOUCHED => usual,
            value => value,
        }
    }
    /// Крутят ручку 6 или 38: это число для параметра, который выбрали раньше.
    fn data(&mut self, low: bool, value: u8) {
        let (own, [high, less]) = self.parameter;
        let number = u16::from(high) << 7 | u16::from(less);
        if number == 0x3FFF {
            return;
        }
        let at = self.parameters.iter().position(|one| (one.0, one.1) == (own, number)).unwrap_or(self.parameters.len());
        if at == self.parameters.len() {
            self.parameters.push((own, number, [0; 2]));
        }
        self.parameters[at].2[usize::from(low)] = value;
    }
}

pub struct Speaker {
    score: Score,
    channels: Vec<Channel>,
    /// Общая громкость, как её хочет песня.
    volume: u8,
    /// Особые сообщения, которые синтезатор уже услышал.
    special: Vec<u16>,
    /// Каналы, у которых есть ноты.
    heard: u16,
    now: u32,
    next: usize,
    /// Ещё не было ни одной ноты.
    fresh: bool,
    /// Начало или перемотка: синтезатор ничего не помнит.
    news: bool,
    /// Ноты кончились: осталось дождаться, пока отзвучат.
    over: bool,
}

impl Speaker {
    pub fn new(score: Score) -> Speaker {
        let heard = score.events.iter().fold(0, |heard, event| match event.what {
            What::On { channel, .. } => heard | 1 << channel,
            _ => heard,
        });
        Speaker {
            score,
            channels: vec![Channel::default(); 16],
            volume: 127,
            special: Vec::new(),
            heard,
            now: 0,
            next: 0,
            fresh: true,
            news: true,
            over: false,
        }
    }
    pub fn tell(&self, song: &mut Song) {
        (song.rate, song.step, song.sample) = (UNITS, STEP, 0); // не отсчёты, а записи для карты
        song.voices = self.heard.count_ones() as u8;
        song.chip = "SAM2695".into();
        let mut programs: Vec<(bool, u8)> = Vec::new();
        let mut now = [0; 16];
        for event in &self.score.events {
            match event.what {
                What::Program { channel, number } => now[usize::from(channel)] = number,
                What::On { channel, .. } => {
                    let one = (usize::from(channel) == DRUMS, now[usize::from(channel)]);
                    if !programs.contains(&one) {
                        programs.push(one);
                    }
                }
                _ => {}
            }
        }
        song.instruments = programs.len() as u16;
    }
    fn end(&self) -> u32 {
        self.score.end + (TAIL * UNITS as f32) as u32
    }

    /// Сотая доля секунды песни. `false` — песня кончилась.
    pub fn more(&mut self, out: &mut Out) -> bool {
        if self.now >= self.end() {
            return false;
        }
        if core::mem::take(&mut self.news) {
            self.remind(out);
        }
        let bars = (0..16).filter(|channel| self.heard >> channel & 1 != 0).map(|channel| (self.channels[channel].loud * 255.0) as u8);
        out.levels(&bars.collect::<Vec<u8>>());
        let until = (self.now + STEP).min(self.end());
        while let Some(&event) = self.score.events.get(self.next).filter(|event| event.at < until) {
            self.go(event.at, out);
            self.apply(event.what, Some(out));
            self.next += 1;
        }
        if !self.over && self.score.end < until {
            // Нот больше не будет: отпускаем всё, что забыли отпустить.
            self.over = true;
            self.go(self.score.end, out);
            for channel in self.playing() {
                out.midi(&[0xB0 | channel, ruler::PEDAL, 0]);
                out.midi(&[0xB0 | channel, ruler::RELEASE, 0]);
                self.channels[usize::from(channel)].down = 0;
            }
        }
        self.go(until, out);
        for (number, channel) in self.channels.iter_mut().enumerate() {
            // Настоящей громкости синтезатор не говорит. Рисуем, как звучит струна: нота затухает, а отпущенная — быстро.
            channel.loud *= if number == DRUMS || channel.down == 0 { 0.9 } else { 0.985 };
        }
        true
    }
    fn go(&mut self, to: u32, out: &mut Out) {
        if to > self.now {
            out.wait(to - self.now);
            self.now = to;
        }
    }
    fn playing(&self) -> impl Iterator<Item = u8> + use<> {
        let heard = self.heard;
        (0..16).filter(move |channel| heard >> channel & 1 != 0)
    }

    /// Перейти к этому месту: прожить всё до него молча.
    pub fn seek(&mut self, ms: u32) {
        let to = (u64::from(ms) * u64::from(UNITS) / 1000).min(self.end().into()) as u32;
        self.channels.fill(Channel::default());
        self.special.clear();
        (self.volume, self.fresh, self.next) = (127, true, 0);
        while let Some(&event) = self.score.events.get(self.next).filter(|event| event.at < to) {
            self.apply(event.what, None);
            self.next += 1;
        }
        for channel in &mut self.channels {
            (channel.down, channel.loud) = (0, 0.0);
        }
        (self.now, self.news, self.over) = (to, true, self.score.end < to);
    }

    /// Событие песни. Без `out` — только запомнить.
    fn apply(&mut self, what: What, mut out: Option<&mut Out>) {
        let mut say = |bytes: &[u8]| {
            if let Some(out) = &mut out {
                out.midi(bytes);
            }
        };
        match what {
            What::On { channel, key, speed } => {
                say(&[0x90 | channel, key, speed]);
                self.fresh = false;
                let volume = f32::from(self.volume) / 127.0;
                let one = &mut self.channels[usize::from(channel)];
                let part = |value: u8| f32::from(value) / 127.0;
                let loud = part(speed) * part(one.ruler(ruler::VOLUME, 100)) * part(one.ruler(ruler::EXPRESSION, 127)) * volume;
                (one.loud, one.down) = (one.loud.max(loud), one.down.saturating_add(1));
            }
            What::Off { channel, key } => {
                say(&[0x80 | channel, key, 64]);
                let one = &mut self.channels[usize::from(channel)];
                one.down = one.down.saturating_sub(1);
            }
            What::Touch { .. } => {} // давления на одну клавишу синтезатор не знает
            What::Press { channel, value } => {
                say(&[0xD0 | channel, value]);
                self.channels[usize::from(channel)].pressure = value;
            }
            What::Program { channel, number } => {
                say(&[0xC0 | channel, number]);
                self.channels[usize::from(channel)].program = number;
            }
            What::Bend { channel, value } => {
                say(&bend(channel, value));
                self.channels[usize::from(channel)].bend = value;
            }
            What::Control { channel, number, value } => {
                let volume = self.volume;
                let one = &mut self.channels[usize::from(channel)];
                match number {
                    ruler::DATA | ruler::DATA_LOW => one.data(number == ruler::DATA_LOW, value),
                    ruler::OTHER | ruler::PARAMETER => (one.parameter.0, one.parameter.1[0]) = (number == ruler::OTHER, value),
                    ruler::OTHER_LOW | ruler::PARAMETER_LOW => (one.parameter.0, one.parameter.1[1]) = (number == ruler::OTHER_LOW, value),
                    ruler::EXPRESSION => {
                        one.rulers[usize::from(number)] = value;
                        return say(&[0xB0 | channel, number, quiet(value, volume)]);
                    }
                    ruler::DATA_UP | ruler::DATA_DOWN => {}
                    ruler::RESET => {
                        for ruler in [ruler::MODULATION, ruler::EXPRESSION, ruler::PEDAL, ruler::GLIDE, ruler::MIDDLE_PEDAL, ruler::SOFT_PEDAL] {
                            one.rulers[usize::from(ruler)] = UNTOUCHED;
                        }
                        (one.bend, one.pressure, one.parameter) = (MIDDLE, 0, (false, [0x7F; 2]));
                        say(&[0xB0 | channel, number, value]);
                        return say(&[0xB0 | channel, ruler::EXPRESSION, quiet(127, volume)]);
                    }
                    ruler::SILENCE.. => one.down = 0,
                    // Повторять то, что и так стоит, незачем: провод у синтезатора узкий.
                    _ if one.rulers[usize::from(number)] == value => return,
                    _ => one.rulers[usize::from(number)] = value,
                }
                say(&[0xB0 | channel, number, value]);
            }
            What::Special(number) => match Order::of(self.score.specials.get(number)) {
                Order::Reset if self.fresh && self.special.is_empty() => {}
                Order::Reset => {
                    self.special.clear();
                    self.volume = 127;
                    for (channel, one) in (0..).zip(&mut self.channels) {
                        for (number, value) in USUAL {
                            say(&[0xB0 | channel, number, value]);
                        }
                        say(&[0xC0 | channel, 0]);
                        for &(own, number, _) in &one.parameters {
                            choose(channel, own, number).iter().for_each(|turn| say(turn));
                            // Первый параметр — размах колеса высоты, полутоны. У остальных «как обычно» — посередине.
                            say(&[0xB0 | channel, ruler::DATA, if !own && number == 0 { 2 } else { 64 }]);
                        }
                        if !one.parameters.is_empty() {
                            choose(channel, false, 0x3FFF).iter().for_each(|turn| say(turn));
                        }
                        *one = Channel::default();
                    }
                }
                Order::Volume(volume) => {
                    self.volume = volume;
                    for channel in self.playing() {
                        let value = self.channels[usize::from(channel)].ruler(ruler::EXPRESSION, 127);
                        say(&[0xB0 | channel, ruler::EXPRESSION, quiet(value, volume)]);
                    }
                }
                Order::Tune => {
                    self.special.push(number);
                    if let Some(out) = out {
                        speak(self.score.specials.get(number), out);
                    }
                }
                Order::Foreign => {}
            },
        }
    }

    /// Синтезатор только что сбросили: рассказать ему, что накрутила песня на каналах, где есть ноты.
    fn remind(&self, out: &mut Out) {
        for &number in &self.special {
            speak(self.score.specials.get(number), out);
        }
        for channel in self.playing() {
            let one = &self.channels[usize::from(channel)];
            // Сначала банк, потом инструмент: банк действует только со следующим выбором инструмента.
            let banks = [ruler::BANK, ruler::BANK_LOW];
            let rest = (0..ruler::SILENCE).filter(|number| !banks.contains(number) && *number != ruler::EXPRESSION);
            let mut turn = |number: u8| match one.rulers[usize::from(number)] {
                UNTOUCHED => {}
                value => out.midi(&[0xB0 | channel, number, value]),
            };
            banks.into_iter().for_each(&mut turn);
            rest.for_each(&mut turn);
            out.midi(&[0xB0 | channel, ruler::EXPRESSION, quiet(one.ruler(ruler::EXPRESSION, 127), self.volume)]);
            if one.program != UNTOUCHED {
                out.midi(&[0xC0 | channel, one.program]);
            }
            for &(own, number, [high, low]) in &one.parameters {
                choose(channel, own, number).iter().for_each(|turn| out.midi(turn));
                out.midi(&[0xB0 | channel, ruler::DATA, high]);
                if low != 0 {
                    out.midi(&[0xB0 | channel, ruler::DATA_LOW, low]);
                }
            }
            let (own, [high, low]) = one.parameter;
            if !one.parameters.is_empty() || (high, low) != (0x7F, 0x7F) {
                choose(channel, own, u16::from(high) << 7 | u16::from(low)).iter().for_each(|turn| out.midi(turn));
            }
            if one.bend != MIDDLE {
                out.midi(&bend(channel, one.bend));
            }
            if one.pressure != 0 {
                out.midi(&[0xD0 | channel, one.pressure]);
            }
        }
    }
}

/// Куда ставит ручки General MIDI. Первая — «замолчать».
const USUAL: [(u8, u8); 9] = [
    (ruler::SILENCE, 0),
    (ruler::RESET, 0),
    (ruler::BANK, 0),
    (ruler::BANK_LOW, 0),
    (ruler::VOLUME, 100),
    (ruler::PAN, 64),
    (ruler::EXPRESSION, FULL),
    (ruler::REVERB, 40),
    (93, 0), // хорус
];

/// Выбрать параметр, который повернёт ручка 6. own — из списка самого производителя.
fn choose(channel: u8, own: bool, number: u16) -> [[u8; 3]; 2] {
    let [high, low] = if own { [ruler::OTHER, ruler::OTHER_LOW] } else { [ruler::PARAMETER, ruler::PARAMETER_LOW] };
    [[0xB0 | channel, high, (number >> 7) as u8], [0xB0 | channel, low, (number & 0x7F) as u8]]
}
fn bend(channel: u8, value: u16) -> [u8; 3] {
    [0xE0 | channel, (value & 0x7F) as u8, (value >> 7) as u8]
}
/// Число для ручки 11: чего хочет песня — от этого канала и от всех вместе, — и запас.
fn quiet(value: u8, volume: u8) -> u8 {
    ((u32::from(value) * u32::from(volume) * u32::from(FULL) + 8064) / 16129) as u8
}
/// Особое сообщение целиком, со своими первым и последним байтами.
fn speak(data: &[u8], out: &mut Out) {
    let whole: Vec<u8> = core::iter::once(0xF0).chain(data.iter().copied()).chain([0xF7]).collect();
    out.midi(&whole);
}

/// О чём особое сообщение.
pub enum Order {
    /// «Всё с начала»: General MIDI, Roland GS или Yamaha XG.
    Reset,
    /// Общая громкость, 0–127.
    Volume(u8),
    /// Настройка, которую синтезатор поймёт: общая или Roland GS.
    Tune,
    /// Чужому синтезатору: этот промолчал бы, а провод занят.
    Foreign,
}
impl Order {
    pub fn of(data: &[u8]) -> Order {
        match *data {
            [0x7E, _, 9, 1..=3] | [0x41, _, 0x42, 0x12, 0x40 | 0, 0, 0x7F, ..] | [0x43, 0x10..=0x1F, 0x4C, 0, 0, 0x7E, ..] => Order::Reset,
            [0x7F, _, 4, 1, _, value] | [0x41, _, 0x42, 0x12, 0x40, 0, 4, value, ..] | [0x43, 0x10..=0x1F, 0x4C, 0, 0, 4, value, ..] => {
                Order::Volume(value & 0x7F)
            }
            [0x7E | 0x7F, ..] | [0x41, _, 0x42, 0x12, ..] => Order::Tune,
            _ => Order::Foreign,
        }
    }
}
