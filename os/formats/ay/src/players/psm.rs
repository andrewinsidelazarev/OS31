//! Pro Sound Maker.
//!
//! Подписи у файла нет: проверяем то, на что указывает заголовок. Ноты в лентах записаны разностями: число — на сколько полутонов
//! опуститься от прошлой ноты. Кусок ленты может звать другой кусок на столько-то строк, как подпрограмму.
use super::{COMMANDS, Chip, MIXER, NOISE, Opened, PRO_SOUND_MAKER, Player, SHAPE, Tempo};
use crate::memory::Memory;
use os::alloc::boxed::Box;

const POSITIONS: i32 = 0;
const SAMPLES: i32 = 2;
const ORNAMENTS: i32 = 4;
const PATTERNS: i32 = 6;

#[derive(Clone, Copy, Default)]
struct Voice {
    line: i32,
    skip: i32,
    wait: i32,
    /// Куда вернуться из позванного куска и через сколько строк.
    back: i32,
    calls: i32,
    last: i32,
    note: i32,
    sample: i32,
    at: i32,
    ornament: i32,
    ornament_at: i32,
    volume: i32,
    first_volume: i32,
    /// Сколько раз повторить круг образца, прежде чем переменить громкость.
    loops: i32,
    slide: i32,
    shape: i32,
    period: i32,
    /// Огибающая играет ноту: на столько полутонов выше ноты голоса.
    envelope_note: Option<i32>,
    envelope: bool,
    /// С каждой нотой огибающая начинается сначала.
    restarts: bool,
    on: bool,
    finished: bool,
    ornament_finished: bool,
    no_ornament: bool,
}
#[derive(Clone)]
struct Psm {
    place: i32,
    tempo: Tempo,
    row: i32,
    higher: i32,
    voices: [Voice; 3],
}

pub fn open(m: &mut Memory) -> Option<Opened> {
    let positions = m.word(POSITIONS);
    if m.size() < 128 || positions < 8 || positions >= m.size() {
        return None;
    }
    let first = |table: i32| m.word(m.word(table));
    let ornament = if m.word(ORNAMENTS) != m.word(PATTERNS) { first(ORNAMENTS) } else { 0 };
    let voice = Voice { sample: first(SAMPLES), ornament, ..Voice::default() };
    let mut song = Psm { place: 0, tempo: Tempo::new(1), row: 0, higher: 0, voices: [voice; 3] };
    song.lines(m);
    if m.bad() {
        return None;
    }
    let mut opened = Opened::new(song);
    let start = if m.says(8, b"psm1") { 13 } else { 8 };
    if positions > start {
        opened.title = m.text(start, (positions - start) as usize);
    }
    Some(opened)
}

impl Psm {
    /// Взять узор с этого места порядка. Ответ `true` — порядок кончился, и песня пошла с повтора.
    fn lines(&mut self, m: &Memory) -> bool {
        let at = |place: i32| m.word(POSITIONS) + 2 * place;
        let again = m.byte(at(self.place)) == 255;
        if again {
            let to = m.byte(at(self.place) + 1);
            self.place = if to == 255 { 0 } else { to };
        }
        let pattern = m.byte(at(self.place));
        self.higher = m.signed(at(self.place) + 1);
        let pattern = m.word(PATTERNS) + 7 * if pattern < 32 { pattern } else { return self.broken(m) };
        if !(2..=50).contains(&m.byte(pattern)) {
            return self.broken(m);
        }
        self.tempo.delay = m.byte(pattern) as u8;
        for (i, voice) in self.voices.iter_mut().enumerate() {
            voice.line = m.word(pattern + 1 + 2 * i as i32);
            (voice.wait, voice.skip, voice.back, voice.calls, voice.last, voice.note) = (0, 0, 0, 0, 48, 0);
        }
        self.row = 0;
        again
    }
    fn broken(&self, m: &Memory) -> bool {
        m.fail();
        true
    }
}
impl Voice {
    fn start(&mut self, chip: &mut Chip, note: i32, higher: i32) {
        self.note = note + higher;
        self.volume = self.first_volume;
        (self.at, self.ornament_at, self.finished, self.slide, self.loops) = (0, 0, false, 0, 1);
        self.ornament_finished = self.no_ornament;
        if self.envelope && self.restarts {
            let period = match self.envelope_note {
                Some(higher) => {
                    let note = match self.note + higher {
                        note @ 96.. => note - 96,
                        note @ 48..=95 => note - 48,
                        note => note,
                    };
                    i32::from(PRO_SOUND_MAKER[((note & 127) + 48).min(95) as usize]) & 255
                }
                None => self.period,
            };
            chip.set(SHAPE, self.shape);
            chip.envelope(period);
        }
    }
    fn commands(&mut self, m: &Memory, chip: &mut Chip, higher: i32) {
        if self.calls > 0 {
            self.calls -= 1;
            if self.calls == 0 {
                (self.line, self.back) = (self.back, 0);
            }
        }
        for step in 0.. {
            if step == COMMANDS {
                return m.fail();
            }
            let code = m.byte(self.line);
            self.line += 1;
            match code {
                0..=0x5F => {
                    self.last = if self.last >= code { self.last - code } else { self.last + 96 - code & 255 };
                    self.on = self.last & 128 == 0;
                    self.start(chip, self.last & 127, higher);
                    break;
                }
                0x60 => {
                    self.on = false;
                    break;
                }
                0x61..=0x6F => self.sample = m.word(m.word(SAMPLES) + 2 * (code - 0x61)),
                0x70..=0x8F => {
                    self.ornament = m.word(m.word(ORNAMENTS) + 2 * (code - 0x70));
                    (self.ornament_at, self.ornament_finished, self.no_ornament) = (0, false, false);
                    (self.envelope, self.restarts) = (false, false);
                }
                0x90 => break,
                0x91..=0x9F => self.first_volume = code - 0x90,
                0xA0 => {
                    (self.ornament_finished, self.no_ornament, self.ornament_at, self.envelope) = (true, true, 0, false);
                }
                0xA1..=0xB0 => {
                    let packed = code - 0xA1;
                    self.shape = 8 + ((packed & 3) << 1);
                    self.envelope_note = Some(3 * (packed & 12));
                    (self.restarts, self.envelope) = (true, true);
                }
                0xB1..=0xB7 => {
                    self.shape = code - 0xA9;
                    let value = m.byte(self.line);
                    self.line += 1;
                    self.period = if value >= 0xF1 { 256 * (value & 15) } else { value };
                    (self.envelope_note, self.envelope) = (None, true);
                    chip.set(SHAPE, self.shape);
                    chip.envelope(self.period);
                }
                0xB8..=0xF8 => self.skip = code - 0xB8,
                0xF9 => {
                    // Позвать кусок ленты: его адрес и сколько строк из него играть.
                    let (to, rows) = (m.word(self.line), m.byte(self.line + 2));
                    if self.calls > 0 || rows == 0 {
                        return m.fail();
                    }
                    (self.back, self.line, self.calls) = (self.line + 3, to, rows);
                }
                0xFA | 0xFB => (self.restarts, self.ornament) = (code == 0xFB, 0),
                _ => break,
            }
        }
        self.wait = self.skip;
    }
    /// Один тик голоса. Ответ — что у него выключить: бит 0 — тон, бит 3 — шум.
    fn sound(&mut self, m: &Memory, chip: &mut Chip, number: usize) -> i32 {
        // У образца и орнамента в первом байте — длина без единицы, во втором — где начинается круг.
        let (sample, ornament) = (self.sample, self.ornament);
        let size = if sample != 0 { 1 + (m.byte(sample) & 31) } else { 0 };
        let mut shift = 0;
        if !self.envelope && !self.ornament_finished && ornament != 0 && self.ornament_at <= m.byte(ornament) {
            shift = m.signed(ornament + 2 + (self.ornament_at & 255));
        }
        let (mut flags, mut second, mut slide) = (0x90, 0, 0);
        if self.at < size {
            let at = sample + 2 + 3 * self.at;
            (flags, second) = (m.byte(at), m.byte(at + 1));
            slide = (second & 7) << 8 | m.byte(at + 2);
            slide -= (slide & 0x400) << 1; // одиннадцать битов со знаком
        }
        self.slide = i32::from((self.slide + slide) as i16);
        let note = i32::from(PRO_SOUND_MAKER[(self.note + shift).clamp(0, 95) as usize]);
        chip.tone(number, (note + self.slide).clamp(0, 4095));
        let level = (flags & 15 | if self.envelope { 16 } else { 0 }) + self.volume - 15;
        let level = if self.on { level.max(0) } else { 0 };
        chip.volume(number, level);
        let mut off = flags >> 4 & 1;
        if flags & 128 == 0 && self.on {
            if level != 0 {
                chip.set(NOISE, second >> 3);
            }
        } else {
            off |= 8;
        }
        if !self.finished {
            self.at += 1;
            if self.at >= size {
                let again = if sample != 0 { m.byte(sample + 1) } else { 0 };
                if again >> 5 != 0 && again & 31 < size {
                    self.at = again & 31;
                    self.loops -= 1;
                    if self.loops == 0 {
                        self.loops = again >> 5;
                        let value = m.byte(sample);
                        self.volume = (self.volume + if value & 32 != 0 { -(value >> 6) - 1 } else { value >> 6 }).clamp(0, 15);
                    }
                } else {
                    (self.on, self.finished) = (false, true);
                }
            }
        }
        if !self.ornament_finished {
            self.ornament_at += 1;
            let (last, again) = if ornament != 0 { (m.byte(ornament), m.byte(ornament + 1)) } else { (-1, 0) };
            if self.ornament_at > last {
                if again & 128 != 0 && again & 31 <= last {
                    self.ornament_at = again & 31;
                } else {
                    self.ornament_finished = true;
                }
            }
        }
        off
    }
}
impl Player for Psm {
    fn tick(&mut self, m: &Memory, chips: &mut [Chip]) -> bool {
        let chip = &mut chips[0];
        let mut again = false;
        if self.tempo.row() {
            if self.row >= 64 || self.voices.iter().any(|voice| voice.wait == 0 && m.byte(voice.line) >= 0xFC) {
                self.place += 1;
                again = self.lines(m);
            }
            for voice in self.voices.iter_mut().rev() {
                if voice.wait > 0 {
                    voice.wait -= 1;
                } else {
                    voice.commands(m, chip, self.higher);
                }
            }
            self.row += 1;
            self.tempo.start();
        }
        let off = (0..3).fold(0, |off, i| off | m.forgive(|| self.voices[i].sound(m, chip, i)) << i);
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
