//! Записанный звук Y8950 (MSX-AUDIO) и YM2608: ещё один голос, который играет ADPCM. На отсчёт — четыре бита: не сам уровень, а на сколько
//! шагов он изменился; шаг растёт на громких местах и убывает на тихих. Арифметика — из библиотеки ymfm Аарона Джайлса.
use os::alloc::vec::Vec;

/// Самый маленький и самый большой шаг.
const STEP: (i32, i32) = (127, 24576);

pub struct Adpcm {
    regs: [u8; 17],
    pub memory: Vec<u8>,
    playing: bool,
    /// Сначала старшие четыре бита байта, потом младшие.
    second: bool,
    byte: u8,
    place: usize,
    /// Время внутри отсчёта ADPCM, в 1/65536.
    phase: u32,
    step: i32,
    now: i32,
    before: i32,
    /// Адрес ещё не взят из регистров: возьмём при первой записи в память.
    fresh: bool,
}
impl Adpcm {
    pub fn new(memory: Vec<u8>) -> Adpcm {
        let mut regs = [0; 17];
        regs[0x0C..0x0E].fill(0xFF); // пределом служит вся память
        Adpcm { regs, memory, playing: false, second: false, byte: 0, place: 0, phase: 0, step: STEP.0, now: 0, before: 0, fresh: false }
    }
    fn pair(&self, low: usize) -> usize {
        usize::from(u16::from_le_bytes([self.regs[low], self.regs[low + 1]]))
    }
    fn control(&self, bit: u8) -> bool {
        self.regs[0] >> bit & 1 != 0
    }
    /// Адреса в регистрах — кусками по 4 или 32 байта: зависит от того, какая память стоит.
    fn piece(&self) -> usize {
        if self.regs[1] & 3 != 0 { 32 } else { 4 }
    }
    /// Последний байт куска, на который указывает пара регистров.
    fn last(&self, low: usize) -> usize {
        (self.pair(low) + 1) * self.piece() - 1
    }
    fn start(&mut self) {
        self.playing = true;
        self.place = if self.control(5) { self.pair(2) * self.piece() } else { 0 };
        (self.second, self.byte, self.phase, self.step, self.now, self.before) = (false, 0, 0, STEP.0, 0, 0);
    }
    pub fn set(&mut self, register: u8, value: u8) {
        let Some(place) = self.regs.get_mut(usize::from(register)) else { return };
        *place = value;
        match register {
            0 => {
                if self.control(7) {
                    self.start();
                }
                if self.control(0) {
                    self.playing = false;
                    (self.second, self.byte, self.phase, self.place, self.step, self.now, self.before) = (false, 0, 0, 0, STEP.0, 0, 0);
                }
                self.fresh |= self.control(5);
            }
            // Память заполняют через этот регистр: включена запись, а игра — нет.
            8 if self.regs[0] & 0xE0 == 0x60 => {
                if core::mem::take(&mut self.fresh) {
                    self.start();
                }
                if self.place != self.last(4) {
                    if let Some(byte) = self.memory.get_mut(self.place) {
                        *byte = value;
                    }
                    self.place += 1;
                }
            }
            _ => {}
        }
    }
    /// Следующий отсчёт на частоте самой микросхемы, умноженный на громкость: 32768 × 255 — самый большой.
    pub fn next(&mut self) -> i32 {
        if !self.control(7) || self.control(6) {
            self.playing = false;
        }
        if self.playing {
            self.phase += self.pair(9) as u32;
            if self.phase >= 0x1_0000 {
                self.phase -= 0x1_0000;
                self.decode();
            }
        }
        let place = self.phase as i32;
        let value = (self.before * (0x1_0000 - place) + self.now * place) >> 16;
        value * i32::from(self.regs[0x0B])
    }
    fn decode(&mut self) {
        let outside = self.control(5); // звук лежит в памяти; иначе его подаёт процессор
        if !self.second && outside {
            self.byte = self.memory.get(self.place).copied().unwrap_or(0);
        }
        let data = i32::from(if self.second { self.byte & 15 } else { self.byte >> 4 });
        self.second = !self.second;
        if !self.second {
            if !outside {
                self.byte = self.regs[8];
            } else if self.place == self.last(4) {
                if !self.control(4) {
                    (self.playing, self.now, self.before) = (false, 0, 0);
                    return;
                }
                self.start(); // повтор
            } else {
                self.place = if self.place == self.last(0x0C) { 0 } else { self.place + 1 & 0xFF_FFFF };
            }
        }
        let change = (2 * (data & 7) + 1) * self.step / 8;
        self.before = self.now;
        self.now = (self.now + if data & 8 != 0 { -change } else { change }).clamp(-32768, 32767);
        self.step = (self.step * [57, 57, 57, 57, 77, 102, 128, 153][(data & 7) as usize] / 64).clamp(STEP.0, STEP.1);
    }
}
