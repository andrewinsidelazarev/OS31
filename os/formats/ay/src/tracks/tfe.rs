//! TFM Music Maker: редактор музыки для TurboSound FM. Шесть голосов, у каждого ноты, инструменты и до четырёх команд на строку.
//!
//! Редактор хранит всё, что в него помещается: 256 узоров, большинство из которых пустые. Файл — это четыре мегабайта, сжатые самым
//! простым способом: «повтори последний байт столько-то раз». Нам нужны только узоры, которые стоят в порядке, их и собираем.
use super::{Chips, HOUR, Length, Put, Score, Step, Track};
use crate::tags;
use os::alloc::{boxed::Box, collections::BTreeMap, rc::Rc, vec::Vec};

const RATE: u32 = 50;
const VOICES: usize = 6;
/// Где что лежит в распакованном файле.
const SPEEDS: usize = 8;
const AUTHOR: usize = 19;
const TITLE: usize = 83;
const ORDER: usize = 531;
const INSTRUMENTS: usize = 4867;
const SIZES: usize = 15577;
const PATTERNS: usize = 15833;
/// Узор — шесть голосов; голос — одиннадцать столбцов: нота, громкость, инструмент и четыре команды с числом; столбец — 256 строк.
const COLUMNS: usize = 11;
const LINES: usize = 256;
const PATTERN: usize = VOICES * COLUMNS * LINES;
const INSTRUMENT: usize = 42;
/// Записи о голосе и клавишах.
const KEY: u8 = 0x28;
/// Высота меряется тридцать вторыми долями полутона.
const FINE: i32 = 32;
const HIGHEST: i32 = 96 * FINE - 1;
/// Самый громкий голос. Скользит громкость восьмыми долями.
const LOUDEST: i32 = 31 * 8;

/// Частоты нот октавы и ещё одной за ней.
const NOTES: [i32; 13] = [707, 749, 793, 840, 890, 943, 999, 1059, 1122, 1189, 1259, 1334, 1413];
/// Громкость голоса — во сколько раз (из 127) громче становится оператор.
const LEVELS: [i32; 32] = [
    0x00, 0x00, 0x58, 0x5A, 0x5B, 0x5D, 0x5F, 0x60, 0x61, 0x62, 0x64, 0x66, 0x68, 0x6A, 0x6B, 0x6D, 0x6E, 0x70, 0x71, 0x72, 0x73, 0x74, 0x76, 0x77, 0x78, 0x79,
    0x7A, 0x7B, 0x7C, 0x7D, 0x7E, 0x7F,
];
/// Какие операторы слышны сами — по биту на оператор. Только их и надо делать громче и тише. По одной записи на схему соединения.
const HEARD: [u8; 8] = [8, 8, 8, 8, 12, 14, 14, 15];
/// Дрожание высоты: половина волны, вторая — такая же, но вниз.
const WAVE: [i32; 16] = [0, 49, 97, 142, 181, 212, 236, 251, 256, 251, 236, 212, 181, 142, 97, 49];

struct Music {
    order: Vec<u8>,
    again: usize,
    /// Узоры: сколько строк и сами клетки, строка за строкой.
    patterns: BTreeMap<u8, (usize, Vec<u8>)>,
    instruments: Vec<u8>,
}
impl Music {
    fn line(&self, place: Place) -> &[u8] {
        let (_, cells) = &self.patterns[&self.order[place.at]];
        &cells[place.line * VOICES * COLUMNS..][..VOICES * COLUMNS]
    }
}

/// Где мы в песне и как быстро идём.
#[derive(Clone, Copy, PartialEq)]
struct Place {
    at: usize,
    line: usize,
    /// Тиков в строке — по очереди: `period` строк одно число, `period` строк другое.
    even: u8,
    odd: u8,
    period: u8,
    count: u8,
}
#[derive(Clone, Copy)]
struct Walk {
    place: Place,
    /// Повтор куска внутри песни: откуда и сколько раз уже повторили.
    from: Option<Place>,
    repeats: u8,
}
impl Walk {
    /// Прочитать команды строки, от которых зависит, куда и как быстро идти. Ответ — сколько тиков она длится и надо ли с неё вернуться.
    fn read(&mut self, line: &[u8]) -> (u32, bool) {
        let mut back = false;
        for (code, value) in line.chunks_exact(COLUMNS).flat_map(commands) {
            match (code, value >> 4, value & 15) {
                (15, 0, period) => self.place.period = period,
                (15, even, odd) => (self.place.even, self.place.odd) = (even, odd),
                (14, 6, 0) => {
                    if self.from.is_none_or(|from| (from.at, from.line) != (self.place.at, self.place.line)) {
                        (self.from, self.repeats) = (Some(self.place), 0);
                    }
                }
                (14, 6, repeats) if self.from.is_some() && self.repeats < repeats => {
                    self.repeats += 1;
                    if self.repeats == repeats {
                        self.repeats = 16;
                    }
                    back = true;
                }
                _ => {}
            }
        }
        let place = self.place;
        (u32::from(if place.count >= place.period { place.odd } else { place.even }).max(1), back)
    }
    /// Шагнуть на следующую строку. Ответ — песня кончилась и пошла с места повтора.
    fn next(&mut self, music: &Music, back: bool) -> bool {
        if let (true, Some(from)) = (back, self.from) {
            self.place = from;
            return false;
        }
        let place = &mut self.place;
        place.count = (place.count + 1).checked_rem(2 * place.period).unwrap_or(0);
        place.line += 1;
        if place.line < music.patterns[&music.order[place.at]].0 {
            return false;
        }
        (place.line, place.at) = (0, place.at + 1);
        let over = place.at == music.order.len();
        if over {
            place.at = music.again;
        }
        over
    }
}
fn commands(cell: &[u8]) -> impl Iterator<Item = (u8, u8)> + '_ {
    cell[3..].chunks_exact(2).map(|command| (command[0], command[1])).filter(|&command| command != (0, 0))
}

/// Распаковать. `each` получает место, байт и сколько раз он повторён.
fn unpack(bytes: &[u8], mut each: impl FnMut(usize, u8, usize)) -> Option<()> {
    let (mut at, mut last) = (0, 0);
    let mut bytes = bytes.iter().copied().enumerate();
    while at < PATTERNS + PATTERN * 256 {
        let Some((place, byte)) = bytes.next() else { return (at >= PATTERNS).then_some(()) };
        let mut count = 1;
        if place < SPEEDS || byte != 0x80 {
            last = byte;
            each(at, byte, 1);
        } else {
            let mut value = 0;
            for shift in (0..28).step_by(7) {
                let (_, part) = bytes.next()?;
                value |= usize::from(part & 127) << shift;
                if part & 128 != 0 {
                    break;
                }
            }
            if value == 0 {
                each(at, 0x80, 1); // сам байт 128
            } else {
                count = value - 1;
                each(at, last, count);
            }
        }
        at += count;
    }
    Some(())
}
pub fn open(bytes: &[u8]) -> Option<Track> {
    let mut head = Vec::with_capacity(PATTERNS);
    let mut patterns: BTreeMap<u8, (usize, Vec<u8>)> = BTreeMap::new();
    let mut order = Vec::new();
    unpack(bytes, |at, byte, count| {
        let own = count.min(PATTERNS.saturating_sub(at));
        head.resize(head.len() + own, byte);
        if head.len() < PATTERNS || own == count && own > 0 {
            return;
        }
        if order.is_empty() {
            // Ноль — это 256: в один байт столько не записать.
            let many = |byte: u8| if byte == 0 { 256 } else { usize::from(byte) };
            order = head[ORDER..][..many(head[SPEEDS + 3])].to_vec();
            for &number in &order {
                let lines = many(head[SIZES + usize::from(number)]);
                patterns.entry(number).or_insert_with(|| (lines, os::alloc::vec![0; lines * VOICES * COLUMNS]));
            }
        }
        if byte == 0 {
            return; // клетки и так пустые
        }
        for place in at + own - PATTERNS..at + count - PATTERNS {
            let Some((lines, cells)) = patterns.get_mut(&((place / PATTERN) as u8)) else { continue };
            let (column, line) = (place % PATTERN / LINES, place % LINES);
            if line < *lines {
                cells[line * VOICES * COLUMNS + column] = byte;
            }
        }
    })?;
    if patterns.is_empty() {
        return None;
    }
    let text = |at: usize| tags::unknown(head[at..at + 64].split(|&letter| letter == 0).next().unwrap_or(&[]));
    let (title, author) = (text(TITLE), text(AUTHOR));
    let again = usize::from(head[SPEEDS + 4]);
    let music = Rc::new(Music { again: if again < order.len() { again } else { 0 }, order, patterns, instruments: head[INSTRUMENTS..SIZES].to_vec() });
    let place = Place { at: 0, line: 0, even: head[SPEEDS], odd: head[SPEEDS + 1], period: head[SPEEDS + 2].min(127), count: 0 };
    let walk = Walk { place, from: None, repeats: 0 };

    // Проходим песню без звука: сколько она длится и когда дошла до места повтора.
    let (mut run, mut ticks, mut begin) = (walk, 0, None);
    loop {
        if run.place.at == music.again && run.place.line == 0 {
            begin.get_or_insert(ticks);
        }
        let (time, back) = run.read(music.line(run.place));
        ticks += time;
        if run.next(&music, back) {
            break;
        }
        if ticks > HOUR * RATE {
            return None;
        }
    }
    let score = Tfe { music, walk, tick: 0, time: 0, back: false, voices: [Voice::default(); VOICES], special: false, offsets: [0; 3] };
    Track::new(score, Chips::Fm(2), RATE, Length { ticks, again: begin.unwrap_or(0), ends: false }, title, author)
}

/// Скольжение: на сколько вверх и на сколько вниз за тик. Числа помнятся с прошлых строк, а действует оно, только если строка его просит.
#[derive(Clone, Copy, Default)]
struct Slide {
    up: i32,
    down: i32,
    on: bool,
}
impl Slide {
    fn set(&mut self, up: u8, down: u8) {
        self.on = true;
        if up != 0 {
            self.up = up.into();
        }
        if down != 0 {
            self.down = down.into();
        }
    }
    fn step(&self, value: i32, most: i32) -> i32 {
        (value + self.up - self.down).clamp(0, most)
    }
}
#[derive(Clone, Copy)]
struct Voice {
    /// Номер инструмента; ноль — ещё не выбран.
    instrument: usize,
    algorithm: u8,
    /// Громкость четырёх операторов: меньше — громче.
    totals: [u8; 4],
    volume: i32,
    tone: i32,
    target: Option<i32>,
    glide: Slide,
    portamento: (i32, bool),
    fade: Slide,
    chord: [i32; 3],
    chord_at: usize,
    /// Дрожание: скорость, размах, место на волне, сдвиг сейчас.
    vibrato: (i32, i32, i32, i32),
    shaking: bool,
    /// На каком тике строки ноту повторить, прервать или начать.
    retrigger: u8,
    cut: u8,
    delay: u8,
}
impl Default for Voice {
    fn default() -> Voice {
        Voice {
            instrument: 0,
            algorithm: 0,
            totals: [127; 4],
            volume: LOUDEST,
            tone: 0,
            target: None,
            glide: Slide::default(),
            portamento: (0, false),
            fade: Slide::default(),
            chord: [0; 3],
            chord_at: 0,
            vibrato: (0, 0, 0, 0),
            shaking: false,
            retrigger: 0,
            cut: 0,
            delay: 0,
        }
    }
}
#[derive(Clone)]
struct Tfe {
    music: Rc<Music>,
    walk: Walk,
    /// Тик строки и сколько их в ней.
    tick: u32,
    time: u32,
    back: bool,
    voices: [Voice; VOICES],
    /// Особый режим третьего голоса: у каждого его оператора своя высота, на столько полутонов выше ноты.
    special: bool,
    offsets: [i32; 3],
}
/// Номер частоты с октавой — для пары регистров.
fn frequency(tone: i32) -> [u8; 2] {
    let (note, part) = (tone / FINE, tone % FINE);
    let at = (note % 12) as usize;
    let number = NOTES[at] + (NOTES[at + 1] - NOTES[at]) * part / FINE;
    [(note / 12 * 8 + (number >> 8)) as u8, number as u8]
}
/// Регистр множителя и расстройки: расстройка вниз пишется числами 5–7.
fn multiple(operator: &[u8], multiple: u8) -> u8 {
    let detune = operator[1] as i8;
    (if detune < 0 { 4 - detune } else { detune } as u8 & 7) << 4 | multiple & 15
}
impl Tfe {
    /// Начало строки: ноты и команды одного голоса.
    fn cell(&mut self, number: usize, cell: &[u8], put: Put) {
        let (chip, at) = (number / 3, (number % 3) as u8);
        let music = self.music.clone();
        let instrument = |number: usize| &music.instruments[(number.max(1) - 1) * INSTRUMENT..][..INSTRUMENT];
        let voice = &mut self.voices[number];
        (voice.glide.on, voice.fade.on, voice.portamento.1, voice.shaking) = (false, false, false, false);
        (voice.retrigger, voice.cut, voice.delay) = (0, 0, 0);

        let (mut fresh, mut mask, mut feedback, mut multiples) = (false, None, None, [None; 4]);
        for (code, value) in commands(cell) {
            let (high, low) = (value >> 4, value & 15);
            match code {
                0 => voice.chord = if value == 0xFF { [0; 3] } else { [0, high.into(), low.into()] },
                1 => voice.glide.set(value, 0),
                2 => voice.glide.set(0, value),
                3 | 5 => {
                    let step = if code == 3 && value != 0 { value.into() } else { voice.portamento.0 };
                    voice.portamento = (step, true);
                    if code == 5 {
                        voice.fade.set(high, low);
                    }
                }
                4 | 6 => {
                    voice.shaking = true;
                    if code == 6 {
                        voice.fade.set(high, low);
                    } else {
                        let (speed, depth, ..) = &mut voice.vibrato;
                        *speed = if high != 0 { high.into() } else { *speed };
                        *depth = if low != 0 { i32::from(low) * 2 } else { *depth };
                    }
                }
                8 | 9 => voice.totals[usize::from(code) - 8] = value & 127,
                12 | 13 => voice.totals[usize::from(code) - 10] = value & 127,
                10 => voice.fade.set(high, low),
                11 if high == 0 => {
                    if self.special != (low != 0) {
                        self.special = low != 0;
                        put(0, 0x27, if self.special { 0x40 } else { 0 });
                    }
                }
                11 if high <= 3 => self.offsets[usize::from(high) - 1] = low.into(),
                14 => match high {
                    0..=3 => multiples[usize::from(high)] = Some(low),
                    5 => mask = Some(low),
                    9 => voice.retrigger = low,
                    12 => voice.cut = low,
                    13 => voice.delay = low,
                    14 => fresh = true,
                    15 => feedback = Some(low & 7),
                    _ => {}
                },
                _ => {}
            }
        }
        // Ноты записаны наоборот: чем меньше байт, тем выше. Ноль — ноты нет, единица — отпустить клавишу.
        let note = match cell[0] {
            0 => None,
            1 => {
                put(chip, KEY, at);
                None
            }
            byte => Some(i32::from(!byte).saturating_sub(12).clamp(0, 95) * FINE),
        };
        if cell[1] != 0 {
            voice.volume = i32::from(cell[1].min(31)) * 8;
        }
        if let Some(note) = note {
            let gliding = voice.portamento.1;
            if !gliding {
                put(chip, KEY, at);
            }
            let chosen = if cell[2] == 0 { voice.instrument.max(1) } else { cell[2].into() };
            if chosen != voice.instrument || fresh {
                let record = instrument(chosen);
                (voice.instrument, voice.algorithm) = (chosen, record[0] & 7);
                put(chip, 0xB0 + at, voice.algorithm | (record[1] & 7) << 3);
                for (number, operator) in record[2..].chunks_exact(10).enumerate() {
                    let register = at + 4 * number as u8;
                    put(chip, 0x30 + register, multiple(operator, multiples[number].unwrap_or(operator[0])));
                    put(chip, 0x50 + register, operator[3] << 6 | (operator[4] ^ 31) & 31);
                    put(chip, 0x60 + register, (operator[5] ^ 31) & 31);
                    put(chip, 0x70 + register, (operator[6] ^ 31) & 31);
                    put(chip, 0x80 + register, operator[8] << 4 | (operator[7] ^ 15) & 15);
                    put(chip, 0x90 + register, operator[9] & 15);
                    voice.totals[number] = operator[2] & 127 ^ 127;
                }
                // Команды громкости операторов этой же строки сильнее инструмента.
                for (code, value) in commands(cell) {
                    match code {
                        8 | 9 => voice.totals[usize::from(code) - 8] = value & 127,
                        12 | 13 => voice.totals[usize::from(code) - 10] = value & 127,
                        _ => {}
                    }
                }
            }
            if gliding {
                voice.target = Some(note);
            } else {
                (voice.tone, voice.target, voice.chord_at, voice.vibrato.3) = (note, None, 0, 0);
                if voice.delay == 0 && mask.is_none() {
                    put(chip, KEY, at | 0xF0);
                }
            }
        }
        let operators = &instrument(voice.instrument)[2..];
        for (number, value) in multiples.into_iter().enumerate() {
            if let Some(value) = value {
                put(chip, 0x30 + at + 4 * number as u8, multiple(&operators[10 * number..], value));
            }
        }
        if let Some(mask) = mask {
            put(chip, KEY, at | mask << 4);
        }
        if let Some(feedback) = feedback {
            put(chip, 0xB0 + at, voice.algorithm | feedback << 3);
        }
    }
    /// Каждый тик: сдвинуть высоту и громкость голоса и записать их.
    fn sound(&mut self, number: usize, put: Put) {
        let (chip, at) = (number / 3, (number % 3) as u8);
        let voice = &mut self.voices[number];
        if let (step, true, Some(target)) = (voice.portamento.0, voice.portamento.1, voice.target) {
            voice.tone = if voice.tone < target { (voice.tone + step).min(target) } else { (voice.tone - step).max(target) };
        }
        if voice.shaking {
            let (speed, depth, place, shift) = &mut voice.vibrato;
            let part = (*place / 2) as usize;
            *shift = if part < 16 { WAVE[part] } else { -WAVE[part - 16] } * *depth / 256;
            *place = *place + *speed & 63;
        }
        if voice.glide.on {
            voice.tone = voice.glide.step(voice.tone, HIGHEST);
        }
        let chord = voice.chord[voice.chord_at];
        voice.chord_at = (voice.chord_at + 1) % 3;
        let shifted = |offset: i32| frequency((voice.tone + (chord + offset) * FINE + voice.vibrato.3).clamp(0, HIGHEST));
        let [high, low] = shifted(0);
        put(chip, 0xA4 + at, high);
        put(chip, 0xA0 + at, low);
        if self.special && number == 2 {
            for (offset, register) in self.offsets.into_iter().zip([0xA8, 0xAA, 0xA9]) {
                let [high, low] = shifted(offset);
                put(0, register + 4, high);
                put(0, register, low);
            }
        }
        if voice.fade.on {
            voice.volume = voice.fade.step(voice.volume, LOUDEST);
        }
        if voice.instrument != 0 {
            let scale = LEVELS[(voice.volume / 8) as usize];
            for (number, total) in voice.totals.into_iter().enumerate() {
                let heard = HEARD[usize::from(voice.algorithm)] >> number & 1 != 0;
                let total = if heard { 127 - (127 - i32::from(total)) * scale / 127 } else { total.into() };
                put(chip, 0x40 + at + 4 * number as u8, total as u8);
            }
        }
        let again = voice.retrigger != 0 && self.tick.is_multiple_of(voice.retrigger.into());
        let start = voice.delay != 0 && self.tick == voice.delay.into();
        if again || start || voice.cut != 0 && self.tick == voice.cut.into() {
            put(chip, KEY, at);
        }
        if again || start {
            put(chip, KEY, at | 0xF0);
        }
    }
}
impl Score for Tfe {
    fn tick(&mut self, put: Put) -> Step {
        let mut step = Step::Go;
        if self.tick == self.time {
            if self.time > 0 && self.walk.next(&self.music, self.back) {
                step = Step::Again;
            }
            let music = self.music.clone();
            let line = music.line(self.walk.place);
            (self.time, self.back) = self.walk.read(line);
            self.tick = 0;
            line.chunks_exact(COLUMNS).enumerate().for_each(|(number, cell)| self.cell(number, cell, put));
        }
        (0..VOICES).for_each(|number| self.sound(number, put));
        self.tick += 1;
        step
    }
    fn copy(&self) -> Box<dyn Score> {
        Box::new(self.clone())
    }
}
