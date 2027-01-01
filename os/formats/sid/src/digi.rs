//! Записанный звук в файлах PSID. Настоящие песни играли его, быстро меняя громкость SID, и для этого нужна точная машина. Поэтому сборщики
//! коллекций переделали такие песни: программа только называет, где лежит запись и с какой скоростью её играть, а играет проигрыватель.
//! Называет она это в адресах SID, которых у настоящей микросхемы нет.
use crate::c64::Bus;

const START: usize = 0x41D;
const FROM: usize = 0x41E;
const TO: usize = 0x43D;
const REPEATS: usize = 0x43F;
const PERIOD: usize = 0x45D;
const HIGH_FIRST: usize = 0x47D;
const AGAIN: usize = 0x47E;

#[derive(Clone, Default)]
pub struct Digi {
    plays: bool,
    /// Следующая половина байта — вторая.
    second: bool,
    repeats: u8,
    at: u16,
    /// Сколько прошло до следующего числа записи.
    passed: u32,
    level: i32,
}
impl Digi {
    /// Уровень в этом отсчёте звука. `clock` — тактов в секунде, `rate` — отсчётов.
    pub fn play(&mut self, bus: &mut Bus, clock: u32, rate: u32) -> i32 {
        let pair = |written: &[u8], low: usize, high: usize| u16::from_le_bytes([written[low], written[high]]);
        let order = core::mem::take(&mut bus.written[START]);
        let written = &bus.written[..];
        if order != 0 {
            *self = Digi { plays: order >= 0xFE, repeats: written[REPEATS], at: pair(written, FROM, FROM + 1), level: self.level, ..Digi::default() };
        }
        if !self.plays {
            return self.level;
        }
        self.passed += clock.checked_div(pair(written, PERIOD, PERIOD + 1).into()).unwrap_or(0);
        if self.passed < rate {
            return self.level;
        }
        self.passed -= rate;
        if self.at < pair(written, TO, TO + 1) {
            // В байте два числа по четыре бита; какое из них первое, говорит песня.
            let byte = bus.ram[usize::from(self.at)];
            let value = if self.second == (written[HIGH_FIRST] == 0) { byte >> 4 } else { byte & 15 };
            self.level = (i32::from(value) - 8) * 6553;
            self.at += u16::from(self.second);
            self.second = !self.second;
        } else if self.repeats > 0 {
            self.at = pair(written, AGAIN + 1, AGAIN);
            self.repeats -= u8::from(self.repeats < 0xFF); // 255 — без конца
        }
        self.level
    }
}
