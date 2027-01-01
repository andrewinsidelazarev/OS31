//! SQ-Tracker.
//!
//! Место порядка — семь байтов: для каждого голоса узор, его громкость и сдвиг в полутонах, а в конце темп. Голоса идут с третьего.
//! Команда узора может повторить последнюю ноту вместе с её образцом и орнаментом: поэтому голос помнит, где в ленте она стояла.
use super::{Chip, ENVELOPE, MIXER, NOISE, Opened, Player, SHAPE, SQ_TRACKER, Tempo};
use crate::memory::Memory;
use os::alloc::boxed::Box;

const SAMPLES: i32 = 2;
const ORNAMENTS: i32 = 4;
const PATTERNS: i32 = 6;
const POSITIONS: i32 = 8;
const AGAIN: i32 = 10;

#[derive(Clone, Copy, Default)]
struct Voice {
    line: i32,
    /// Где в ленте стояла последняя нота.
    last: i32,
    sample: i32,
    at: i32,
    left: u8,
    ornament: i32,
    ornament_at: i32,
    ornament_left: u8,
    note: u8,
    higher: i8,
    quieter: i32,
    /// Сколько строк ещё ждать и повторять ли на каждой из них последнюю ноту.
    wait: u8,
    repeats: bool,
    slide: i16,
    slide_step: i16,
    slides: bool,
    envelope: bool,
    ornament_on: bool,
    on: bool,
    /// Голосу разрешены команды для всей песни: темп и громкость.
    leads: bool,
    /// Эта команда ленты ещё не сказала, где следующая.
    moves: bool,
    noise_on: bool,
    tone_on: bool,
}
#[derive(Clone)]
struct Sqt {
    samples: i32,
    ornaments: i32,
    patterns: i32,
    again: i32,
    place: i32,
    rows: u8,
    tempo: Tempo,
    voices: [Voice; 3],
}

pub fn open(m: &mut Memory) -> Option<Opened> {
    if !fits(m) {
        return None;
    }
    let song = Sqt {
        samples: m.word(SAMPLES),
        ornaments: m.word(ORNAMENTS),
        patterns: m.word(PATTERNS),
        again: m.word(AGAIN),
        place: m.word(POSITIONS),
        rows: 1,
        tempo: Tempo::new(1),
        voices: [Voice::default(); 3],
    };
    Some(Opened::new(song))
}
/// Похож ли файл на песню. В таблицах — адреса памяти Spectrum: пересчитываем их на начало файла.
fn fits(m: &mut Memory) -> bool {
    let size = m.size();
    if size < 17 {
        return false;
    }
    let [samples, ornaments, patterns, positions, again] = [SAMPLES, ORNAMENTS, PATTERNS, POSITIONS, AGAIN].map(|at| m.word(at));
    let base = samples - 10;
    if base < 0 || ornaments <= samples || patterns < ornaments || positions <= patterns || again < positions || again - base >= size {
        return false;
    }
    let mut at = positions - base;
    if m.byte(at) == 0 {
        return false;
    }
    let mut last = 0;
    while m.byte(at) != 0 {
        if at + 7 >= size {
            return false;
        }
        last = [0, 2, 4].map(|i| m.byte(at + i) & 0x7F).into_iter().fold(last, i32::max);
        at += 7;
    }
    if m.word(12) - patterns - 2 != last * 2 {
        return false;
    }
    // Образцы и орнаменты постоянной длины, и адреса их идут ровными шагами.
    let mut at = 12;
    for (count, step) in [((ornaments - samples) / 2, 0x62), ((patterns - ornaments) / 2, 0x22)] {
        for _ in 0..count {
            if m.word(at + 2) - m.word(at) != step {
                return false;
            }
            at += 2;
        }
    }
    for i in 0..(patterns - base + last * 2) / 2 {
        let address = m.word(SAMPLES + 2 * i);
        if address < base {
            return false;
        }
        m.set_word(SAMPLES + 2 * i, address - base);
    }
    !m.bad()
}

impl Sqt {
    fn effect(&mut self, m: &Memory, chip: &mut Chip, voice: usize, at: &mut i32, code: i32) {
        *at += 1;
        let value = m.byte(*at);
        let v = &mut self.voices[voice];
        if v.moves {
            (v.line, v.moves) = (*at + 1, false);
        }
        let leads = v.leads;
        match code {
            1 | 2 if leads => v.quieter = value + if code == 1 { 0 } else { v.quieter } & 15,
            3 if leads => self.voices.iter_mut().for_each(|voice| voice.quieter = value),
            4 if leads => self.voices.iter_mut().for_each(|voice| voice.quieter = voice.quieter + value & 15),
            5 | 6 if leads => {
                let delay = value + if code == 5 { 0 } else { i32::from(self.tempo.left) } & 31;
                self.tempo.left = if delay == 0 { 32 } else { delay as u8 };
                self.tempo.delay = self.tempo.left;
            }
            1..=6 => {}
            7 | 8 => {
                (v.slide, v.slides) = (0, true);
                v.slide_step = if code == 7 { -value } else { value } as i16;
            }
            _ => {
                v.envelope = true;
                chip.set(SHAPE, code - 1);
                chip.set(ENVELOPE, value);
            }
        }
    }
    fn take_sample(&mut self, m: &Memory, voice: usize, number: i32) {
        let v = &mut self.voices[voice];
        (v.envelope, v.ornament_on, v.slides, v.on) = (false, false, false, true);
        v.sample = m.word(self.samples + number * 2);
        (v.at, v.left) = (v.sample + 2, 32);
        (v.noise_on, v.tone_on) = (true, true);
    }
    /// То, что стоит за нотой: образец, орнамент и эффект.
    fn note(&mut self, m: &Memory, chip: &mut Chip, voice: usize, at: &mut i32) {
        let code = m.byte(*at);
        if code < 0x80 {
            self.effect(m, chip, voice, at, code);
        } else {
            if code >> 1 & 31 != 0 {
                self.take_sample(m, voice, code >> 1 & 31);
            }
            if code & 64 != 0 {
                let next = m.byte(*at + 1);
                let number = next >> 4 | (code & 1) << 4;
                if number != 0 {
                    let v = &mut self.voices[voice];
                    v.ornament = m.word(self.ornaments + number * 2);
                    (v.ornament_at, v.ornament_left, v.ornament_on) = (v.ornament + 2, 32, true);
                }
                *at += 1;
                if next & 15 != 0 {
                    self.effect(m, chip, voice, at, next & 15);
                }
            }
        }
        *at += 1;
    }
    fn repeat(&mut self, m: &Memory, chip: &mut Chip, voice: usize) {
        self.voices[voice].moves = false;
        let mut at = self.voices[voice].last;
        let code = m.byte(at);
        if code < 0x80 {
            at += 1;
            self.note(m, chip, voice, &mut at);
        } else {
            self.take_sample(m, voice, code & 31);
        }
    }
    fn commands(&mut self, m: &Memory, chip: &mut Chip, voice: usize) {
        let v = &mut self.voices[voice];
        if v.wait != 0 {
            v.wait -= 1;
            if v.repeats {
                self.repeat(m, chip, voice);
            }
            return;
        }
        let mut at = v.line;
        (v.moves, v.repeats) = (true, false);
        let code = m.byte(at);
        match code {
            0..=0x5F => {
                (v.note, v.last) = (code as u8, at);
                at += 1;
                self.note(m, chip, voice, &mut at);
                let v = &mut self.voices[voice];
                if v.moves {
                    v.line = at;
                }
            }
            0x60..=0x6E => self.effect(m, chip, voice, &mut at, code - 0x60),
            0x6F..=0x7F => {
                (v.noise_on, v.tone_on, v.on) = (false, false, false);
                if code == 0x6F {
                    v.line = at + 1;
                } else {
                    self.effect(m, chip, voice, &mut at, code - 0x6F);
                }
            }
            0x80..=0xBF => {
                v.line = at + 1;
                let few = (code & 15) as u8;
                if code < 0xA0 {
                    v.note = if code & 16 == 0 { v.note.wrapping_add(few) } else { v.note.wrapping_sub(few) };
                } else {
                    v.wait = few;
                    if code & 16 == 0 {
                        return;
                    }
                    v.repeats |= few != 0;
                }
                self.repeat(m, chip, voice);
            }
            _ => {
                (v.line, v.last) = (at + 1, at);
                self.take_sample(m, voice, code & 31);
            }
        }
    }
    /// Следующее место порядка. Ответ `true` — порядок кончился и пошёл с повтора.
    fn next(&mut self, m: &Memory) -> bool {
        let mut again = false;
        for i in (0..3).rev() {
            if m.byte(self.place) == 0 {
                (self.place, again) = (self.again, true);
            }
            let (pattern, tune) = (m.byte(self.place), m.byte(self.place + 1));
            self.place += 2;
            let v = &mut self.voices[i];
            v.leads = pattern & 0x80 != 0;
            v.line = m.word((pattern * 2 & 0xFF) + self.patterns) + 1;
            v.quieter = tune & 15;
            v.higher = if tune >> 4 < 9 { tune >> 4 } else { 8 - (tune >> 4) } as i8;
            v.wait = 0;
            if i == 2 {
                self.rows = m.byte(v.line - 1) as u8;
            }
        }
        self.tempo = Tempo { delay: m.byte(self.place) as u8, left: m.byte(self.place) as u8 };
        self.place += 1;
        again
    }
}
impl Voice {
    fn sound(&mut self, m: &Memory, chip: &mut Chip, number: usize) -> i32 {
        let mut off = if self.noise_on { 0 } else { 8 } | if self.tone_on { 0 } else { 1 };
        if !self.on {
            chip.volume(number, 0);
            return off | 9;
        }
        let (b0, b1) = (m.byte(self.at), m.byte(self.at + 1));
        let volume = match b0 & 15 {
            0 if self.envelope => 16,
            level => (level - self.quieter).max(0),
        };
        chip.volume(number, volume);
        if b1 & 32 != 0 {
            chip.set(NOISE, b0 >> 3 & 0x1E | b1 >> 7);
        } else {
            off |= 8;
        }
        if b1 & 64 == 0 {
            off |= 1;
        }
        let mut note = self.note;
        if self.ornament_on {
            note = note.wrapping_add(m.byte(self.ornament_at) as u8);
            self.ornament_left = self.ornament_left.wrapping_sub(1);
            if self.ornament_left == 0 {
                // Орнамент без повтора берёт круг у образца.
                let from = if m.byte(self.ornament) != 32 { self.ornament } else { self.sample };
                self.ornament_left = m.byte(from + 1) as u8;
                self.ornament_at = self.ornament + 2 + m.byte(from);
            } else {
                self.ornament_at += 1;
            }
        }
        let note = note.wrapping_add_signed(self.higher).min(0x5F);
        let detune = ((b1 & 15) << 8) + m.byte(self.at + 2);
        let mut period = i32::from(SQ_TRACKER[note as usize]) + if b1 & 16 == 0 { -detune } else { detune };
        self.left = self.left.wrapping_sub(1);
        if self.left == 0 {
            self.left = m.byte(self.sample + 1) as u8;
            if m.byte(self.sample) == 32 {
                (self.on, self.ornament_on) = (false, false);
            }
            self.at = self.sample + 2 + m.byte(self.sample) * 3;
        } else {
            self.at += 3;
        }
        if self.slides {
            period += i32::from(self.slide);
            self.slide = self.slide.wrapping_add(self.slide_step);
        }
        chip.tone(number, period);
        off
    }
}
impl Player for Sqt {
    fn tick(&mut self, m: &Memory, chips: &mut [Chip]) -> bool {
        let chip = &mut chips[0];
        let mut again = false;
        if self.tempo.row() {
            self.tempo.start(); // до команд: они меняют и темп, и сам этот отсчёт
            self.rows = self.rows.wrapping_sub(1);
            if self.rows == 0 {
                again = self.next(m);
            }
            (0..3).rev().for_each(|voice| self.commands(m, chip, voice));
        }
        let off = (0..3).rev().fold(0, |off, i| off | m.forgive(|| self.voices[i].sound(m, chip, i)) << i);
        chip.set(MIXER, off);
        again
    }
    fn place(&self) -> i32 {
        self.place
    }
    fn copy(&self) -> Box<dyn Player> {
        Box::new(self.clone())
    }
}
