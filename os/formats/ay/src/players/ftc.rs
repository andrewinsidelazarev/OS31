//! Fast Tracker для ZX Spectrum (не путать с FastTracker для PC: у того файлы XM).
use super::{COMMANDS, Chip, FAST_TRACKER, MIXER, NOISE, Opened, Order, PRO_TRACKER, Player, SHAPE, SOUND_TRACKER, Tempo, loudness};
use crate::memory::Memory;
use os::alloc::boxed::Box;

const TITLE: i32 = 8;
const TABLE: i32 = 50;
const DELAY: i32 = 69;
const AGAIN: i32 = 70;
const PATTERNS: i32 = 75;
const SAMPLES: i32 = 82;
const ORNAMENTS: i32 = 146;
const ORDER: i32 = 212;

/// Сдвиг: разовый или копится от тика к тику.
fn shift(sum: &mut i32, step: i32, keep: bool) -> i32 {
    let now = i32::from((*sum + step) as i16);
    if keep {
        *sum = now;
    }
    now
}
/// Эффекты строки: они применяются, когда нота, образец и орнамент уже известны.
#[derive(Clone, Copy)]
enum Effect {
    Envelope { shape: i32, period: i32 },
    NoEnvelope,
    Slide(i32),
    SlideTo(i32),
    Noise(i32),
}
#[derive(Clone, Copy, Default)]
struct Voice {
    line: i32,
    skip: i32,
    wait: i32,
    note: i32,
    sample: i32,
    at: i32,
    ornament: i32,
    ornament_at: i32,
    volume: i32,
    envelope: i32,
    envelope_on: bool,
    noise: i32,
    /// Накопленные сдвиги: громкости, ноты и шума орнаментом, периода и шума образцом, огибающей.
    louder: i32,
    note_shift: i32,
    noise_shift: i32,
    detune: i32,
    sample_noise: i32,
    envelope_shift: i32,
    last_detune: i32,
    slide: i32,
    slide_step: i32,
    /// В какую сторону идём к ноте; ноль — ход бесконечный.
    way: i32,
}
#[derive(Clone)]
struct Ftc {
    /// Адрес, по которому песню собирали: его вычитаем из всех адресов.
    base: i32,
    table: &'static [u16; 96],
    order: Order,
    tempo: Tempo,
    row: i32,
    higher: i32,
    voices: [Voice; 3],
}

pub fn open(m: &mut Memory) -> Option<Opened> {
    if m.size() < 220 || m.byte(DELAY) < 3 {
        return None;
    }
    // Таблица узоров кончается числом 65535, а сразу за ней — первый узор. Отсюда и узнаём, куда песню собирали.
    let (mut at, mut first) = (m.word(PATTERNS), 0);
    while m.word(at) != 0xFFFF && !m.bad() {
        if first == 0 {
            first = m.word(at);
        }
        at += 6;
    }
    let base = first - at - 2;
    let count = (0..256).take_while(|i| m.byte(ORDER + 2 * i) != 255).count() as i32;
    if base < 0 || count == 0 || m.bad() {
        return None;
    }
    let table = match m.byte(TABLE) {
        1 => &SOUND_TRACKER,
        2 => &FAST_TRACKER,
        _ => &PRO_TRACKER,
    };
    let mut song =
        Ftc { base, table, order: Order::new(count, m.byte(AGAIN)), tempo: Tempo::new(m.byte(DELAY)), row: 0, higher: 0, voices: [Voice::default(); 3] };
    let (sample, ornament) = (song.address(m, SAMPLES), song.address(m, ORNAMENTS));
    song.voices = [Voice { volume: 15, sample, at: size(m, sample), ornament, ..Voice::default() }; 3];
    song.lines(m);
    if m.bad() {
        return None;
    }
    let mut opened = Opened::new(song);
    if m.says(0, b"Module: ") {
        opened.title = m.text(TITLE, 42);
    }
    Some(opened)
}
/// Длина образца или орнамента: у обоих она в третьем байте, а место повтора — во втором.
fn size(m: &Memory, at: i32) -> i32 {
    m.byte(at + 2) + 1
}

impl Ftc {
    fn address(&self, m: &Memory, at: i32) -> i32 {
        let address = m.word(at) - self.base;
        if address < 0 {
            m.fail();
        }
        address
    }
    fn lines(&mut self, m: &Memory) {
        let place = ORDER + 2 * self.order.place;
        let pattern = m.byte(place);
        if pattern >= 32 {
            return m.fail();
        }
        self.higher = m.signed(place + 1);
        let pattern = m.word(PATTERNS) + 6 * pattern;
        for i in 0..3 {
            self.voices[i].line = self.address(m, pattern + 2 * i as i32);
            (self.voices[i].skip, self.voices[i].wait) = (0, 0);
        }
        self.row = 0;
    }
    fn period(&self, note: i32) -> i32 {
        self.table[note.clamp(0, 95) as usize].into()
    }
    fn commands(&mut self, m: &Memory, chip: &mut Chip, voice: usize) {
        const MOST: usize = 32;
        let mut v = self.voices[voice];
        let (mut note, mut sample, mut ornament, mut on) = (None, None, None, None);
        let mut effects = [Effect::NoEnvelope; MOST];
        let mut count = 0;
        for step in 0.. {
            if step == COMMANDS || count == MOST {
                return m.fail();
            }
            let code = m.byte(v.line);
            let (byte, word) = (m.byte(v.line + 1), || m.word(v.line + 1));
            let (effect, size) = match code {
                0..=0x1F => {
                    sample = Some(code);
                    v.line += 1;
                    continue;
                }
                0x20..=0x2F => {
                    v.volume = code - 0x20;
                    v.line += 1;
                    continue;
                }
                0x30 => {
                    (on, v.skip) = (Some(false), 0);
                    break;
                }
                0x31..=0x3E => (Effect::Envelope { shape: code - 0x30, period: word() }, 3),
                0x3F => (Effect::NoEnvelope, 1),
                0x40..=0x5F => {
                    v.skip = code - 0x40;
                    break;
                }
                0x60..=0xCB => {
                    (note, on, v.skip) = (Some(code - 0x60), Some(true), 0);
                    break;
                }
                0xCC..=0xEC => {
                    ornament = Some(code - 0xCC);
                    v.line += 1;
                    continue;
                }
                0xED => (Effect::Slide(i32::from(word() as i16)), 3),
                0xEE => (Effect::SlideTo(byte), 2),
                0xEF => (Effect::Noise(byte), 2),
                _ => {
                    if byte == 0 {
                        return m.fail();
                    }
                    self.tempo.delay = byte as u8;
                    v.line += 2;
                    continue;
                }
            };
            effects[count] = effect;
            count += 1;
            v.line += size;
        }
        v.line += 1;
        if let Some(on) = on {
            v.at = if on { 0 } else { size(m, v.sample) };
            (v.ornament_at, v.louder) = (0, 0);
            (v.note_shift, v.noise_shift, v.detune, v.sample_noise, v.envelope_shift) = (0, 0, 0, 0, 0);
            (v.slide, v.slide_step, v.way) = (0, 0, 0);
        }
        let effects = &effects[..count];
        if let Some(note) = note
            && !effects.iter().any(|effect| matches!(effect, Effect::SlideTo(_)))
        {
            v.note = note + self.higher;
        }
        if let Some(sample) = sample {
            v.sample = self.address(m, SAMPLES + 2 * sample);
        }
        if let Some(ornament) = ornament {
            v.ornament = self.address(m, ORNAMENTS + 2 * ornament);
            (v.ornament_at, v.note_shift, v.noise_shift) = (0, 0, 0);
        }
        for effect in effects {
            match *effect {
                Effect::Envelope { shape, period } => {
                    chip.set(SHAPE, shape);
                    (v.envelope, v.envelope_on) = (period, true);
                }
                Effect::NoEnvelope => v.envelope_on = false,
                Effect::Slide(step) => v.slide_step = step,
                Effect::SlideTo(step) => {
                    let target = note.unwrap_or(0);
                    v.slide = self.period(v.note) - self.period(target);
                    (v.slide_step, v.way) = if v.slide >= 0 { (-step, -1) } else { (step, 1) };
                    v.note = target + self.higher;
                }
                Effect::Noise(noise) => v.noise = noise,
            }
        }
        v.wait = v.skip;
        self.voices[voice] = v;
    }
    /// Один тик голоса. Ответ — что у него выключить: бит 0 — тон, бит 3 — шум.
    fn sound(&mut self, m: &Memory, chip: &mut Chip, number: usize) -> i32 {
        let v = &mut self.voices[number];
        let steps = size(m, v.ornament);
        if v.ornament_at >= steps {
            m.fail();
        }
        let at = v.ornament + 3 + 2 * v.ornament_at;
        let flags = m.byte(at);
        let note = shift(&mut v.note_shift, m.signed(at + 1), flags & 64 != 0);
        let noise = shift(&mut v.noise_shift, flags & 31, flags & 128 != 0);
        v.ornament_at += 1;
        if v.ornament_at == steps {
            v.ornament_at = m.byte(v.ornament + 1);
        }
        let steps = size(m, v.sample);
        let mut off = 0;
        if v.at < steps {
            let at = v.sample + 3 + 5 * v.at;
            let [hiss, low, high, level] = [0, 1, 2, 3].map(|i| m.byte(at + i));
            let own = shift(&mut v.sample_noise, hiss & 31, hiss & 128 != 0);
            if hiss & 64 != 0 {
                off |= 8;
            } else {
                chip.set(NOISE, v.noise + noise + own);
            }
            v.last_detune = shift(&mut v.detune, (high & 15) << 8 | low, high & 128 != 0);
            off |= high >> 6 & 1;
            if level & 32 != 0 {
                v.louder += if level & 16 != 0 { -1 } else { 1 };
            }
            let volume = loudness(v.volume, ((level & 15) + v.louder).clamp(0, 15), 128);
            let bend = shift(&mut v.envelope_shift, m.signed(at + 4), level & 128 != 0);
            let by_envelope = level & 64 != 0 && v.envelope_on;
            if by_envelope {
                chip.envelope(v.envelope - bend);
            }
            chip.volume(number, volume | if by_envelope { 16 } else { 0 });
            v.at += 1;
            if v.at == steps {
                v.at = m.byte(v.sample + 1);
            }
        } else {
            chip.volume(number, 0);
            off = 9;
        }
        v.slide = i32::from((v.slide + v.slide_step) as i16);
        if v.way > 0 && v.slide >= 0 || v.way < 0 && v.slide < 0 {
            (v.slide, v.slide_step) = (0, 0);
        }
        let v = self.voices[number];
        chip.tone(number, self.period(v.note + note) + v.last_detune + v.slide);
        off
    }
}
impl Player for Ftc {
    fn tick(&mut self, m: &Memory, chips: &mut [Chip]) -> bool {
        let chip = &mut chips[0];
        let mut again = false;
        if self.tempo.row() {
            if self.row >= 64 || self.voices[0].wait == 0 && m.byte(self.voices[0].line) == 255 {
                again = self.order.next();
                self.lines(m);
            }
            for i in 0..3 {
                if self.voices[i].wait > 0 {
                    self.voices[i].wait -= 1;
                } else {
                    self.commands(m, chip, i);
                }
            }
            self.row += 1;
            self.tempo.start();
        }
        let off = (0..3).fold(0, |off, i| off | m.forgive(|| self.sound(m, chip, i)) << i);
        chip.set(MIXER, off);
        again
    }
    fn place(&self) -> i32 {
        self.order.place
    }
    fn copy(&self) -> Box<dyn Player> {
        Box::new(self.clone())
    }
}
