//! Pro Tracker 3 и Vortex Tracker II — на них написана большая часть музыки для AY.
//!
//! У этих редакторов несколько версий, и одинаковые песни они играют чуть по-разному: свои периоды нот, своя таблица громкости, своё
//! поведение плавного хода тона. Номер версии стоит в подписи: «ProTracker 3.5 compilation of…».
//!
//! TURBOSOUND — это две микросхемы AY и шесть голосов. Песню для них хранят тремя способами: две песни в одном файле подряд, две песни с
//! подписью в конце (это разбирает `container`) или шесть голосов под одним порядком — тогда вторая микросхема берёт узоры с конца.
use super::{COMMANDS, Chip, MIXER, NOISE, Opened, Order, Player, SHAPE, Tempo, loudness, tables::*};
use crate::memory::Memory;
use os::alloc::boxed::Box;

/// Где в песне что лежит.
const TITLE: i32 = 30;
const AUTHOR: i32 = 66;
const PATTERNS_TOTAL: i32 = 98;
const TABLE: i32 = 99;
const DELAY: i32 = 100;
const COUNT: i32 = 101;
const AGAIN: i32 = 102;
const PATTERNS: i32 = 103;
const SAMPLES: i32 = 105;
const ORNAMENTS: i32 = 169;
const ORDER: i32 = 201;

#[derive(Clone, Copy, Default)]
struct Voice {
    line: i32,
    ornament: i32,
    ornament_size: u8,
    ornament_at: u8,
    ornament_again: u8,
    sample: i32,
    size: u8,
    at: u8,
    again: u8,
    volume: i32,
    skip: u8,
    wait: i8,
    note: u8,
    envelope: bool,
    on: bool,
    /// Насколько громче записанного в образце; сдвиги шума и огибающей; сдвиг периода. Копятся от тика к тику.
    louder: i32,
    noise: u8,
    envelope_shift: u8,
    detune: u16,
    /// Плавный ход тона: раз во сколько тиков, сколько осталось, шаг и сколько уже прошли.
    slide_delay: i16,
    slide_left: i16,
    slide_step: i16,
    slide: i16,
    /// Ход до ноты: к какой и сколько всего идти. Иначе он бесконечный.
    to_note: bool,
    target: u8,
    way: i16,
    /// Дрожание: сколько тиков голос слышен, сколько молчит и сколько осталось до перемены.
    loud: i16,
    mute: i16,
    turn: i16,
}
/// Одна микросхема: три голоса.
#[derive(Clone, Copy)]
struct Half {
    /// Где в файле начинается песня.
    base: i32,
    version: i32,
    table: i32,
    order: Order,
    tempo: Tempo,
    voices: [Voice; 3],
    /// Огибающая: период, плавный ход и раз во сколько тиков он идёт.
    envelope: i32,
    envelope_slide: i16,
    envelope_step: i16,
    envelope_delay: i8,
    envelope_left: i8,
    noise_base: i32,
    noise: u8,
}
#[derive(Clone)]
struct Pt3 {
    half: Half,
}
/// Шесть голосов под одним порядком. Второй тройке узоры отсчитываются с конца: её узор — `mirror` минус номер.
#[derive(Clone)]
struct Six {
    halves: [Half; 2],
    mirror: i32,
}

/// Песня, начинающаяся с байта `base`.
pub fn open_at(m: &Memory, base: i32) -> Option<Opened> {
    if !fits(m, base) {
        return None;
    }
    let half = Half::new(m, base);
    let total = m.byte(base + PATTERNS_TOTAL);
    let mut opened = if total != 0x20 && (1..=85).contains(&total) {
        let mirror = total * 3 - 3;
        let second = (0..m.byte(base + COUNT)).map(|i| mirror - m.byte(base + ORDER + i));
        if second.clone().any(|pattern| pattern < 0) {
            return None;
        }
        let mut other = half;
        other.lines(m, mirror - m.byte(base + ORDER));
        Opened::new(Six { halves: [half, other], mirror })
    } else {
        Opened::new(Pt3 { half })
    };
    opened.title = m.text(base + TITLE, 32);
    opened.author = m.text(base + AUTHOR, 32);
    Some(opened)
}
pub fn open(m: &mut Memory) -> Option<Opened> {
    open_at(m, 0)
}
/// Где в этом же файле начинается вторая песня — для второй микросхемы.
pub fn second(m: &Memory) -> Option<i32> {
    let signs: [&[u8]; 2] = [b"ProTracker 3.", b"Vortex Tracker II"];
    (99..m.size() - ORDER).find(|&at| signs.iter().any(|sign| m.says(at, sign)) && fits(m, at))
}
fn fits(m: &Memory, base: i32) -> bool {
    let size = m.size() - base;
    if size < 202 {
        return false;
    }
    let patterns = m.word(base + PATTERNS);
    if patterns == 0 || patterns > size || m.byte(base + patterns - 1) != 255 {
        return false;
    }
    // Первый орнамент пустой: повтор с нуля, длина один, сдвиг ноль.
    let ornament = m.word(base + ORNAMENTS);
    if ornament + 3 > size || m.word(base + ornament) != 0x100 || m.byte(base + ornament + 2) != 0 {
        return false;
    }
    let first = m.word(base + patterns);
    if first > size || first <= patterns {
        return false;
    }
    let mut last = 0;
    for i in 0..256.min(size - 200) {
        let pattern = m.byte(base + ORDER + i);
        if pattern == 255 {
            break;
        }
        last = last.max(pattern);
        if last % 3 != 0 {
            return false;
        }
    }
    if (first - patterns) / 6 < last / 3 + 1 {
        return false;
    }
    let ornament = (1..16).rev().map(|i| m.word(base + ORNAMENTS + 2 * i)).find(|&at| at != 0).unwrap_or(ornament);
    ornament + 1 < size && ornament + m.byte(base + ornament + 1) + 2 <= size + 1
}

impl Voice {
    fn take_ornament(&mut self, m: &Memory, base: i32, number: i32) {
        let at = base + m.word(base + ORNAMENTS + 2 * number);
        (self.ornament_again, self.ornament_size, self.ornament) = (m.byte(at) as u8, m.byte(at + 1) as u8, at + 2);
        self.ornament_at = 0;
    }
    fn take_sample(&mut self, m: &Memory, base: i32, number: i32) {
        let at = base + m.word(base + SAMPLES + 2 * number);
        (self.again, self.size, self.sample) = (m.byte(at) as u8, m.byte(at + 1) as u8, at + 2);
    }
    /// Новая нота или молчание: всё накопленное забыть.
    fn start(&mut self, on: bool) {
        (self.at, self.ornament_at, self.on) = (0, 0, on);
        (self.louder, self.noise, self.envelope_shift, self.detune) = (0, 0, 0, 0);
        (self.slide_left, self.slide, self.turn) = (0, 0, 0);
    }
}
impl Half {
    fn new(m: &Memory, base: i32) -> Half {
        let mut voice = Voice { volume: 15, wait: 1, ..Voice::default() };
        voice.take_ornament(m, base, 0);
        voice.take_sample(m, base, 1);
        let digit = m.byte(base + 13) - i32::from(b'0');
        let mut half = Half {
            base,
            version: if (0..10).contains(&digit) { digit } else { 6 },
            table: m.byte(base + TABLE),
            order: Order::new(m.byte(base + COUNT), m.byte(base + AGAIN)),
            tempo: Tempo::new(m.byte(base + DELAY)),
            voices: [voice; 3],
            envelope: 0,
            envelope_slide: 0,
            envelope_step: 0,
            envelope_delay: 0,
            envelope_left: 0,
            noise_base: 0,
            noise: 0,
        };
        half.lines(m, m.byte(base + ORDER));
        half
    }
    fn lines(&mut self, m: &Memory, pattern: i32) {
        let pattern = self.base + m.word(self.base + PATTERNS) + pattern * 2;
        for (i, voice) in self.voices.iter_mut().enumerate() {
            voice.line = self.base + m.word(pattern + 2 * i as i32);
        }
    }
    fn period(&self, note: u8) -> i32 {
        let old = self.version <= 3;
        let table = match self.table {
            0 if old => &PRO_TRACKER_33,
            0 => &PRO_TRACKER_34,
            1 => &PRO_TRACKER,
            2 if old => &SOUND_MASTER_33,
            2 => &SOUND_MASTER_34,
            _ if old => &REAL_33,
            _ => &REAL_34,
        };
        table[usize::from(note).min(95)].into()
    }
    fn commands(&mut self, m: &Memory, chip: &mut Chip, voice: usize) {
        let mut v = self.voices[voice];
        let base = self.base;
        let (last_note, last_slide) = (v.note, v.slide);
        // Команды с числами стоят до ноты, а сами числа — после неё и в обратном порядке: проигрывателю на Z80 так было быстрее.
        let mut later = [0; 7];
        let mut count = 0;
        for step in 0.. {
            if step == COMMANDS {
                return m.fail();
            }
            let code = m.byte(v.line);
            v.line += 1;
            let mut envelope = |v: &mut Voice, shape: i32| {
                chip.set(SHAPE, shape);
                self.envelope = m.byte(v.line) << 8 | m.byte(v.line + 1); // здесь старший байт первый
                v.line += 2;
                v.envelope = true;
                (self.envelope_slide, self.envelope_left) = (0, 0);
            };
            match code {
                0xF0.. => {
                    v.take_ornament(m, base, code - 0xF0);
                    v.take_sample(m, base, m.byte(v.line) / 2);
                    v.line += 1;
                    v.envelope = false;
                }
                0xD1..=0xEF => v.take_sample(m, base, code - 0xD0),
                0xD0 => break,
                0xC1..=0xCF => v.volume = code - 0xC0,
                0xC0 => {
                    v.start(false);
                    break;
                }
                0xB2..=0xBF => {
                    envelope(&mut v, code - 0xB1);
                    v.ornament_at = 0;
                }
                0xB1 => {
                    v.skip = m.byte(v.line) as u8;
                    v.line += 1;
                }
                0xB0 => (v.envelope, v.ornament_at) = (false, 0),
                0x50..=0xAF => {
                    v.note = (code - 0x50) as u8;
                    v.start(true);
                    break;
                }
                0x40..=0x4F => v.take_ornament(m, base, code - 0x40),
                0x20..=0x3F => self.noise_base = code - 0x20,
                0x10..=0x1F => {
                    if code == 0x10 {
                        v.envelope = false;
                    } else {
                        envelope(&mut v, code - 0x10);
                    }
                    v.take_sample(m, base, m.byte(v.line) / 2);
                    v.line += 1;
                    v.ornament_at = 0;
                }
                1..=5 | 8 | 9 => {
                    // Повторённая команда затирает прежнюю.
                    if let Some(before) = later[..count].iter().position(|&one| one == code) {
                        later.copy_within(before + 1..count, before);
                        count -= 1;
                    }
                    later[count] = code;
                    count += 1;
                }
                _ => {}
            }
        }
        for &command in later[..count].iter().rev() {
            let (byte, at) = (|at: i32| m.byte(at), v.line);
            match command {
                1 => {
                    v.slide_delay = byte(at) as i16;
                    v.slide_left = v.slide_delay;
                    v.slide_step = m.signed_word(at + 1) as i16;
                    v.line += 3;
                    (v.to_note, v.turn) = (false, 0);
                    if v.slide_left == 0 && self.version >= 7 {
                        v.slide_left = 1;
                    }
                }
                2 => {
                    (v.to_note, v.turn) = (true, 0);
                    v.slide_delay = byte(at) as i16;
                    v.slide_left = v.slide_delay;
                    // За задержкой — готовая длина пути; она бывает неверной, поэтому считаем сами.
                    v.slide_step = (m.signed_word(at + 3) as i16).wrapping_abs();
                    v.line += 5;
                    v.way = (self.period(v.note) - self.period(last_note)) as i16;
                    v.target = v.note;
                    v.note = last_note;
                    if self.version >= 6 {
                        v.slide = last_slide;
                    }
                    if i32::from(v.way) - i32::from(v.slide) < 0 {
                        v.slide_step = v.slide_step.wrapping_neg();
                    }
                }
                3 => {
                    v.at = byte(at) as u8;
                    v.line += 1;
                }
                4 => {
                    v.ornament_at = byte(at) as u8;
                    v.line += 1;
                }
                5 => {
                    (v.loud, v.mute) = (byte(at) as i16, byte(at + 1) as i16);
                    v.turn = v.loud;
                    v.line += 2;
                    (v.slide_left, v.slide) = (0, 0);
                }
                8 => {
                    self.envelope_delay = byte(at) as i8;
                    self.envelope_left = self.envelope_delay;
                    self.envelope_step = m.signed_word(at + 1) as i16;
                    v.line += 3;
                }
                9 => {
                    self.tempo.delay = byte(at) as u8;
                    v.line += 1;
                }
                _ => {}
            }
        }
        v.wait = v.skip as i8;
        self.voices[voice] = v;
    }
    /// Один тик голоса. Ответ — что у него выключить и сдвиг огибающей.
    fn sound(&mut self, m: &Memory, chip: &mut Chip, voice: usize) -> (i32, u8) {
        let mut v = self.voices[voice];
        let (mut off, mut envelope) = (0, 0);
        if v.on {
            let at = v.sample + i32::from(v.at) * 4;
            let (b0, b1) = (m.byte(at), m.byte(at + 1));
            let detune = v.detune.wrapping_add(m.word(at + 2) as u16);
            if b1 & 0x40 != 0 {
                v.detune = detune;
            }
            let note = v.note.wrapping_add(m.byte(v.ornament + i32::from(v.ornament_at)) as u8);
            let note = (note as i8).clamp(0, 95) as u8;
            chip.tone(voice, i32::from(detune) + i32::from(v.slide) + self.period(note));
            if v.slide_left > 0 {
                v.slide_left -= 1;
                if v.slide_left == 0 {
                    v.slide = v.slide.wrapping_add(v.slide_step);
                    v.slide_left = v.slide_delay;
                    if v.to_note && if v.slide_step < 0 { v.slide <= v.way } else { v.slide >= v.way } {
                        (v.note, v.slide_left, v.slide) = (v.target, 0, 0);
                    }
                }
            }
            if b0 & 0x80 != 0 {
                v.louder = (v.louder + if b0 & 0x40 != 0 { 1 } else { -1 }).clamp(-15, 15);
            }
            let level = ((b1 & 15) + v.louder).clamp(0, 15);
            let level = if self.version <= 4 { (v.volume + 1) * level >> 4 } else { loudness(v.volume, level, 128) };
            chip.volume(voice, level | if b0 & 1 == 0 && v.envelope { 16 } else { 0 });
            if b1 & 0x80 != 0 {
                // Пять битов со знаком: сдвиг огибающей.
                envelope = ((b0 >> 1 & 15 | if b0 & 0x20 != 0 { 0xF0 } else { 0 }) as u8).wrapping_add(v.envelope_shift);
                if b1 & 0x20 != 0 {
                    v.envelope_shift = envelope;
                }
            } else {
                self.noise = ((b0 >> 1) as u8).wrapping_add(v.noise);
                if b1 & 0x20 != 0 {
                    v.noise = self.noise;
                }
            }
            off = b1 >> 4 & 9;
            v.at = v.at.wrapping_add(1);
            if v.at >= v.size {
                v.at = v.again;
            }
            v.ornament_at = v.ornament_at.wrapping_add(1);
            if v.ornament_at >= v.ornament_size {
                v.ornament_at = v.ornament_again;
            }
        } else {
            chip.volume(voice, 0);
        }
        if v.turn > 0 {
            v.turn -= 1;
            if v.turn == 0 {
                v.on = !v.on;
                v.turn = if v.on { v.loud } else { v.mute };
            }
        }
        self.voices[voice] = v;
        (off, envelope)
    }
    fn due(&mut self, voice: usize) -> bool {
        let voice = &mut self.voices[voice];
        voice.wait = voice.wait.wrapping_sub(1);
        voice.wait == 0
    }
    /// Новая строка всех трёх голосов. `follows` — порядком и темпом правит другая тройка. Ответ `true` — песня пошла с повтора.
    fn row(&mut self, m: &Memory, chip: &mut Chip, follows: bool) -> bool {
        let mut again = false;
        for voice in 0..3 {
            if !self.due(voice) {
                continue;
            }
            if voice == 0 && m.byte(self.voices[0].line) == 0 {
                if follows {
                    // Узор второй тройки кончился раньше первого: ждём, пока место переменит первая.
                    self.voices[0].wait = 1;
                    return false;
                }
                again = self.order.next();
                self.lines(m, m.byte(self.base + ORDER + self.order.place));
                self.noise_base = 0;
            }
            self.commands(m, chip, voice);
        }
        self.tempo.start();
        again
    }
    /// Звук одного тика: три голоса, шум и огибающая.
    fn sounds(&mut self, m: &Memory, chip: &mut Chip) {
        let (mut off, mut shift) = (0, 0u8);
        for voice in 0..3 {
            let (quiet, envelope) = m.forgive(|| self.sound(m, chip, voice));
            off |= quiet << voice;
            shift = shift.wrapping_add(envelope);
        }
        chip.set(MIXER, off);
        chip.set(NOISE, self.noise_base + i32::from(self.noise));
        chip.envelope(self.envelope + i32::from(shift as i8) + i32::from(self.envelope_slide));
        if self.envelope_left > 0 {
            self.envelope_left -= 1;
            if self.envelope_left == 0 {
                self.envelope_left = self.envelope_delay;
                self.envelope_slide = self.envelope_slide.wrapping_add(self.envelope_step);
            }
        }
    }
}
impl Player for Pt3 {
    fn tick(&mut self, m: &Memory, chips: &mut [Chip]) -> bool {
        let half = &mut self.half;
        let row = half.tempo.row();
        let again = row && half.row(m, &mut chips[0], false);
        half.sounds(m, &mut chips[0]);
        again
    }
    fn place(&self) -> i32 {
        self.half.order.place
    }
    fn copy(&self) -> Box<dyn Player> {
        Box::new(self.clone())
    }
}
impl Player for Six {
    fn chips(&self) -> usize {
        2
    }
    fn tick(&mut self, m: &Memory, chips: &mut [Chip]) -> bool {
        let [first, second] = &mut self.halves;
        let place = first.order.place;
        let row = first.tempo.row();
        let again = row && first.row(m, &mut chips[0], false);
        first.sounds(m, &mut chips[0]);
        // Порядок и темп у обеих троек общие, их ведёт первая.
        if again || first.order.place != place {
            second.lines(m, self.mirror - m.byte(first.base + ORDER + first.order.place));
            second.voices.iter_mut().for_each(|voice| voice.wait = 1);
            second.noise_base = 0;
        }
        if row {
            second.row(m, &mut chips[1], true);
        }
        second.sounds(m, &mut chips[1]);
        again
    }
    fn place(&self) -> i32 {
        self.halves[0].order.place
    }
    fn copy(&self) -> Box<dyn Player> {
        Box::new(self.clone())
    }
}
