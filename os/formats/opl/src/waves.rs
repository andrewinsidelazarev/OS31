//! Волновая часть OPL4 (YMF278B): двадцать четыре голоса, и каждый играет записанный звук. Звуки лежат в ПЗУ и в ОЗУ рядом с микросхемой, у
//! каждого — заголовок в двенадцать байтов. Арифметика — из библиотеки ymfm Аарона Джайлса, отсчёт в отсчёт.
use crate::yamaha::{POWER, STEPS};
use os::alloc::vec::Vec;

const SILENT: u32 = 0x3FF;
/// Тише этого голос не слышен.
const QUIET: u32 = 0x200;

/// Память микросхемы: ПЗУ — с нуля, ОЗУ — с двух мегабайтов. Здесь только занятое её начало, а дальше — нули.
#[derive(Default)]
pub struct Memory {
    pub rom: Vec<u8>,
    pub ram: Vec<u8>,
}
impl Memory {
    pub const RAM: u32 = 0x20_0000;
    /// Память с этого адреса и до конца микросхемы.
    fn from(&self, address: u32) -> &[u8] {
        let address = address & 0x3F_FFFF;
        let (part, start) = if address < Memory::RAM { (&self.rom, address) } else { (&self.ram, address - Memory::RAM) };
        part.get(start as usize..).unwrap_or_default()
    }
    fn at(&self, address: u32) -> u8 {
        self.from(address).first().copied().unwrap_or(0)
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Stage {
    Attack,
    Decay,
    Sustain,
    #[default]
    Release,
    /// Отголосок: тихая нота затухает медленно.
    Reverb,
}
#[derive(Clone, Copy, Default)]
struct Voice {
    // Звук: где он лежит, где кончается, откуда повторяется и как записан. Места — в 1/65536 отсчёта.
    start: u32,
    end: u32,
    again: u32,
    format: u8,
    place: u32,
    next: u32,
    fade: u32,
    stage: Stage,
    /// Уровень идёт к заданному плавно, поэтому помним его точнее: в 1/256.
    level: u32,
    wobble: u32,
    key: bool,
    /// Клавиша по последней записи; `dropped` — между отсчётами её успели отпустить.
    live: bool,
    dropped: bool,
    // Дальше — то, что посчитано по регистрам.
    step: u32,
    goal: u32,
    sides: [u32; 2],
    sustain: u32,
    rates: [u8; 5],
    pace: u32,
    tremolo: u32,
    vibrato: i32,
}

pub struct Waves {
    regs: [u8; 256],
    voices: [Voice; 24],
    time: u32,
    news: bool,
    pub memory: Memory,
}
impl Waves {
    pub fn new() -> Waves {
        let voice = Voice { fade: SILENT, level: 0x7F << 10, ..Voice::default() };
        let mut regs = [0; 256];
        regs[0xF8] = 0x1B; // громкость FM в общей смеси
        Waves { regs, voices: [voice; 24], time: 0, news: true, memory: Memory::default() }
    }
    /// Доли FM и волн в общей смеси: слева и справа.
    pub fn mix(&self) -> [[f32; 2]; 2] {
        const SHARES: [u16; 8] = [0x7FA, 0x5A4, 0x3FD, 0x2D2, 0x1FE, 0x169, 0xFF, 0];
        [0xF8, 0xF9].map(|register: usize| [0, 3].map(|shift| f32::from(SHARES[usize::from(self.regs[register] >> shift & 7)]) / 2048.0))
    }
    pub fn set(&mut self, register: u8, value: u8) {
        let index = usize::from(register);
        // Через шестой регистр пишут в память: адрес — в третьем, четвёртом и пятом, и он растёт сам.
        if register == 6 && self.regs[2] & 1 != 0 {
            let address = u32::from_be_bytes([0, self.regs[3] & 0x3F, self.regs[4], self.regs[5]]);
            [_, self.regs[3], self.regs[4], self.regs[5]] = (address + 1 & 0x3F_FFFF).to_be_bytes();
            if let Some(byte) = address.checked_sub(Memory::RAM).and_then(|place| self.memory.ram.get_mut(place as usize)) {
                *byte = value;
            }
            return;
        }
        self.news = true;
        self.regs[index] = value;
        match register {
            0x08..=0x1F => self.take(index - 8),
            0x68..=0x7F => {
                let voice = &mut self.voices[index - 0x68];
                let on = value & 0x80 != 0;
                voice.dropped |= voice.live && !on;
                voice.live = on;
            }
            _ => {}
        }
    }
    /// Голосу назвали номер звука: микросхема сама читает его заголовок и заполняет остальные регистры голоса.
    fn take(&mut self, number: usize) {
        let sound = u32::from(self.regs[8 + number]) | u32::from(self.regs[0x20 + number] & 1) << 8;
        let bank = u32::from(self.regs[2] >> 2 & 7);
        let place = if sound >= 384 && bank != 0 { bank << 19 | (sound - 384) * 12 } else { sound * 12 };
        let head: [u8; 12] = core::array::from_fn(|i| self.memory.at(place + i as u32));
        let voice = &mut self.voices[number];
        voice.format = head[0] >> 6;
        voice.start = u32::from_be_bytes([0, head[0] & 0x3F, head[1], head[2]]);
        voice.again = u32::from_be_bytes([head[3], head[4], 0, 0]);
        voice.end = u32::from_be_bytes([head[5], head[6], 0, 0]).wrapping_neg();
        voice.fade = SILENT;
        for (group, value) in [0x80, 0x98, 0xB0, 0xC8, 0xE0].into_iter().zip(&head[7..]) {
            self.regs[group + number] = *value;
        }
    }
    fn prepare(&mut self) {
        for (number, voice) in self.voices.iter_mut().enumerate() {
            let reg = |group: usize| u32::from(self.regs[group + number]);
            let octave = (reg(0x38) as i32) << 24 >> 28; // четыре бита со знаком
            let pitch = reg(0x20) >> 1 | (reg(0x38) & 7) << 7;
            voice.step = (0x400 | pitch) << (octave + 7 & 31) >> 2;
            voice.goal = (reg(0x50) >> 1) << 10;
            voice.sides = match reg(0x68) & 15 {
                side @ 0..7 => [0x20 * side, 0],
                7 => [SILENT, 0],
                8 => [SILENT; 2],
                9 => [0, SILENT],
                side => [0, 0x20 * (16 - side)],
            };
            voice.pace = [1, 12, 19, 25, 31, 35, 37, 42][(reg(0x80) >> 3 & 7) as usize];
            voice.vibrato = [0, 2, 3, 4, 6, 12, 24, 48][(reg(0x80) & 7) as usize];
            voice.tremolo = [0, 0x14, 0x20, 0x28, 0x30, 0x40, 0x50, 0x80][(reg(0xE0) & 7) as usize];
            let sustain = reg(0xB0) >> 4;
            voice.sustain = (sustain | (sustain + 1) & 16) << 5;
            let extra = match reg(0xC8) as i32 >> 4 {
                15 => 0,
                extra => (octave + extra) * 2 + (pitch >> 9 & 1) as i32,
            };
            let rate = |raw: u32| match raw & 15 {
                0 => 0,
                15 => 63,
                raw => (raw as i32 * 4 + extra).clamp(0, 63) as u8,
            };
            voice.rates = [rate(reg(0x98) >> 4), rate(reg(0x98)), rate(reg(0xB0)), rate(reg(0xC8)), 5];
            if reg(0x68) & 0x40 != 0 {
                // Демпфер: быстро до −12 дБ, а дальше ещё быстрее.
                (voice.rates[1], voice.rates[2], voice.rates[3], voice.sustain) = (48, 63, 63, 0x80);
            }
            if core::mem::take(&mut voice.dropped) {
                voice.turn(false, false);
            }
            voice.turn(voice.live, reg(0x68) & 0x20 != 0);
            if reg(0x50) & 1 != 0 {
                voice.level = voice.goal; // сразу, без плавного хода
            }
        }
    }
    /// Прибавить к `out` следующие отсчёты: левый и правый.
    pub fn play(&mut self, out: &mut [[i32; 2]]) {
        if core::mem::take(&mut self.news) {
            self.prepare();
        }
        for (number, voice) in self.voices.iter_mut().enumerate() {
            let reverb = self.regs[0x38 + number] & 8 != 0;
            // Второй выход микросхемы у MoonSound никуда не подключён.
            let heard = self.regs[0x68 + number] & 0x10 == 0;
            voice.play(&self.memory, self.time, reverb, heard, out);
        }
        self.time = self.time.wrapping_add(out.len() as u32);
    }
}
impl Voice {
    /// `again` — дрожь начать сначала.
    fn turn(&mut self, on: bool, again: bool) {
        if self.key == on {
            return;
        }
        self.key = on;
        if !on {
            self.stage = if self.stage == Stage::Reverb { Stage::Reverb } else { Stage::Release };
        } else if self.stage != Stage::Attack {
            self.stage = Stage::Attack;
            (self.place, self.next) = (0, 0);
            if again {
                self.wobble = 0;
            }
            if self.rates[0] == 63 {
                self.fade = 0;
            }
        }
    }
    /// Плавный ход уровня за `count` отсчётов.
    fn slide(&mut self, count: u32) {
        self.level = if self.level < self.goal { (self.level + 19 * count).min(self.goal) } else { self.level.saturating_sub(38 * count).max(self.goal) };
    }
    fn play(&mut self, memory: &Memory, time: u32, reverb: bool, heard: bool, out: &mut [[i32; 2]]) {
        if matches!(self.stage, Stage::Release | Stage::Reverb) && self.fade == SILENT {
            // Молчит до следующей клавиши: идут только дрожь и уровень.
            self.wobble = self.wobble.wrapping_add(self.pace * out.len() as u32);
            self.slide(out.len() as u32);
            return;
        }
        let sound = memory.from(self.start);
        let byte = |place: usize| sound.get(place).copied().unwrap_or(0);
        // Дрожь и громкость меняются редко: считаем их, только когда сменилось то, от чего они зависят.
        let (mut step, mut tremolo, mut wobble) = (0, 0, !0);
        let (mut volumes, mut faded) = ([0; 2], !0);
        for (i, out) in out.iter_mut().enumerate() {
            self.wobble = self.wobble.wrapping_add(self.pace);
            if self.wobble >> 10 != wobble {
                wobble = self.wobble >> 10;
                // Треугольник: семь бит вверх, потом семь вниз.
                let wave = |place: u32| if place & 0x80 != 0 { !place & 0x7F } else { place & 0x7F };
                step = self.step.wrapping_add_signed((wave(wobble + 0x40) as i32 - 0x40) * self.vibrato >> 7);
                tremolo = wave(wobble) * self.tremolo >> 7;
            }
            self.envelope(time.wrapping_add(i as u32 + 1) >> 1, reverb);
            self.place = self.next;
            self.next = self.place.wrapping_add(step);
            if self.next >= self.end {
                self.next = self.next.wrapping_add(self.again.wrapping_sub(self.end));
            }
            self.slide(1);
            if self.fade > QUIET || !heard {
                continue;
            }
            let fade = self.fade + tremolo + (self.level >> 8);
            if fade != faded {
                faded = fade;
                volumes = self.sides.map(|side| {
                    let fade = (fade + side).min(SILENT) << 2;
                    i32::from(POWER[(fade & 0xFF) as usize]) >> (fade >> 8)
                });
            }
            let place = (self.place >> 16) as usize;
            let value = match self.format {
                0 => [byte(place), 0],
                2 => [byte(2 * place), byte(2 * place + 1)],
                // Двенадцать бит: два отсчёта в трёх байтах, средний байт — общий.
                _ if place & 1 == 0 => [byte(place / 2 * 3), byte(place / 2 * 3 + 1) << 4],
                _ => [byte(place / 2 * 3 + 2), byte(place / 2 * 3 + 1) & 0xF0],
            };
            let value = i32::from(i16::from_be_bytes(value));
            for (out, volume) in out.iter_mut().zip(volumes) {
                *out += volume * value >> 15;
            }
        }
    }
    #[inline(always)]
    fn envelope(&mut self, counter: u32, reverb: bool) {
        if self.stage == Stage::Attack && self.fade == 0 {
            self.stage = Stage::Decay;
        }
        if self.stage == Stage::Decay && self.fade >= self.sustain {
            self.stage = Stage::Sustain;
        }
        // Медленные огибающие меняются не на каждом отсчёте: младшие биты счётчика должны быть нулями.
        let rate = self.rates[self.stage as usize];
        let shift = u32::from(rate >> 2).min(11);
        if counter & 0x7FF >> shift != 0 {
            return;
        }
        let step = STEPS[usize::from(rate)] >> (4 * (counter >> (11 - shift) & 7)) & 15;
        if self.stage == Stage::Attack {
            self.fade -= ((self.fade + 1) * step).div_ceil(16).min(self.fade);
        } else {
            self.fade = (self.fade + step).min(SILENT);
            if self.fade >= 0xC0 && reverb {
                self.stage = Stage::Reverb;
            }
        }
    }
}
