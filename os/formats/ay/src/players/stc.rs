//! Sound Tracker — первый из них: песни, которые он собрал для игр.
//!
//! Образцы и орнаменты здесь по 32 тика и лежат подряд, у каждого впереди его номер: нужный ищем, перебирая.
use super::{COMMANDS, Chip, ENVELOPE, NOISE, Opened, Order, Rows, SHAPE, SOUND_TRACKER, Tempo};
use crate::memory::Memory;
use os::alloc::string::String;

const SAMPLES: i32 = 0x1B;
const SAMPLE: i32 = 0x63;
const ORNAMENT: i32 = 0x21;
const PATTERN: i32 = 7;

#[derive(Clone, Copy, Default)]
struct Voice {
    line: i32,
    sample: i32,
    ornament: i32,
    note: u8,
    /// Место в образце — следующее за тем, что звучит.
    at: i32,
    /// Сколько тиков осталось до конца образца; меньше нуля — голос молчит.
    left: i32,
    skip: u8,
    wait: i8,
    envelope: bool,
}
#[derive(Clone)]
struct Stc {
    positions: i32,
    ornaments: i32,
    patterns: i32,
    /// На сколько полутонов поднять весь узор.
    higher: u8,
    order: Order,
    tempo: Tempo,
    voices: [Voice; 3],
}

pub fn open(m: &mut Memory) -> Option<Opened> {
    if !fits(m) {
        return None;
    }
    let (positions, ornaments, patterns) = (m.word(1), m.word(3), m.word(5));
    let voice = Voice { ornament: ornaments + 1, left: -1, ..Voice::default() };
    // Число в начале порядка — номер последнего места, а не их количество. Песня всегда повторяется с начала.
    let mut song =
        Stc { positions, ornaments, patterns, higher: 0, order: Order::new(m.byte(positions) + 1, 0), tempo: Tempo::new(m.byte(0)), voices: [voice; 3] };
    song.lines(m);
    let mut opened = Opened::new(song);
    opened.title = title(m);
    Some(opened)
}
/// Название — 18 букв, и ещё две в поле длины, если там буквы. Когда автор песню не назвал, там стоит имя программы.
fn title(m: &Memory) -> String {
    const NAME: i32 = 7;
    let programs: [&[u8]; 5] = [b"SONG BY ST COMPILE", b"SONG BY MB COMPILE", b"SONG BY ST-COMPILE", b"SOUND TRACKER v1.1", b"S.T.FULL EDITION "];
    if programs.iter().any(|program| m.says(NAME, program)) {
        return String::new();
    }
    let letter = |at: i32| (32..128).contains(&m.byte(at));
    m.text(NAME, 18 + if letter(25) { 1 + usize::from(letter(26)) } else { 0 })
}
fn fits(m: &Memory) -> bool {
    let size = m.size();
    if size < 27 {
        return false;
    }
    let (positions, ornaments, patterns) = (m.word(1), m.word(3), m.word(5));
    if positions >= ornaments || ornaments >= patterns || patterns > size || (patterns - ornaments) % ORNAMENT != 0 {
        return false;
    }
    if m.byte(positions) * 2 + 3 + positions != ornaments {
        return false;
    }
    // Первый орнамент — нулевой: в нём одни нули.
    if (0..ORNAMENT).any(|i| m.byte(ornaments + i) != 0) {
        return false;
    }
    // Узоры: номер и три адреса; за последним — байт 255.
    let mut at = patterns;
    let mut last = 0;
    while at + 6 <= size && m.byte(at) != 255 {
        last = (0..3).map(|i| m.word(at + 1 + 2 * i)).fold(last, i32::max);
        at += PATTERN;
    }
    if at >= size || m.byte(at) != 255 || last > size || last == 0 || m.byte(last - 1) != 255 {
        return false;
    }
    !m.bad()
}

/// Найти кусок с этим номером: куски одинаковой длины лежат подряд.
fn find(m: &Memory, from: i32, step: i32, number: i32) -> i32 {
    let mut at = from;
    while m.byte(at) != number && !m.bad() {
        at += step;
    }
    at
}
impl Stc {
    fn lines(&mut self, m: &Memory) {
        let place = self.positions + 1 + self.order.place * 2;
        self.higher = m.byte(place + 1) as u8;
        let pattern = find(m, self.patterns, PATTERN, m.byte(place));
        for (i, voice) in self.voices.iter_mut().enumerate() {
            voice.line = m.word(pattern + 1 + 2 * i as i32);
        }
    }
}
impl Rows for Stc {
    fn tempo(&mut self) -> &mut Tempo {
        &mut self.tempo
    }
    fn order(&self) -> &Order {
        &self.order
    }
    fn due(&mut self, voice: usize) -> bool {
        let voice = &mut self.voices[voice];
        voice.wait = voice.wait.wrapping_sub(1);
        voice.wait < 0
    }
    fn over(&self, m: &Memory) -> bool {
        m.byte(self.voices[0].line) == 255
    }
    fn next(&mut self, m: &Memory) -> bool {
        let again = self.order.next();
        self.lines(m);
        again
    }
    fn commands(&mut self, m: &Memory, chip: &mut Chip, voice: usize) {
        let v = &mut self.voices[voice];
        for step in 0.. {
            if step == COMMANDS {
                return m.fail();
            }
            let code = m.byte(v.line);
            v.line += 1;
            match code {
                0..=0x5F => {
                    (v.note, v.left, v.at) = (code as u8, 32, 0);
                    break;
                }
                0x60..=0x6F => v.sample = find(m, SAMPLES, SAMPLE, code - 0x60) + 1,
                0x70..=0x7F | 0x82 => {
                    let number = if code == 0x82 { 0 } else { code - 0x70 };
                    v.ornament = find(m, self.ornaments, ORNAMENT, number) + 1;
                    v.envelope = false;
                }
                0x80 => {
                    v.left = -1;
                    break;
                }
                0x81 => break,
                0x83..=0x8E => {
                    chip.set(SHAPE, code - 0x80);
                    chip.set(ENVELOPE, m.byte(v.line));
                    v.line += 1;
                    v.envelope = true;
                    v.ornament = find(m, self.ornaments, ORNAMENT, 0) + 1;
                }
                _ => v.skip = code.wrapping_sub(0xA1) as u8,
            }
        }
        v.wait = v.skip as i8;
    }
    fn sound(&mut self, m: &Memory, chip: &mut Chip, voice: usize) -> i32 {
        let v = &mut self.voices[voice];
        if v.left >= 0 {
            v.left -= 1;
            v.at = v.at + 1 & 31;
            if v.left == 0 {
                let again = m.byte(v.sample + 0x60);
                if again != 0 {
                    v.at = again & 31;
                    v.left = i32::from((m.byte(v.sample + 0x61) + 1) as i8);
                } else {
                    v.left = -1;
                }
            }
        }
        if v.left < 0 {
            chip.volume(voice, 0);
            return 0;
        }
        let step = v.at - 1 & 31;
        let at = v.sample + step * 3;
        let (level, flags) = (m.byte(at), m.byte(at + 1));
        if flags & 0x80 == 0 {
            chip.set(NOISE, flags);
        }
        let note = v.note.wrapping_add(m.byte(v.ornament + step) as u8).wrapping_add(self.higher).min(95);
        let detune = m.byte(at + 2) + ((level & 0xF0) << 4);
        chip.tone(voice, i32::from(SOUND_TRACKER[note as usize]) + if flags & 0x20 != 0 { detune } else { -detune });
        chip.volume(voice, level & 15 | if v.envelope { 16 } else { 0 });
        flags >> 4 & 8 | flags >> 6 & 1
    }
}
