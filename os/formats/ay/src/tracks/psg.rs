//! PSG: запись регистров одного AY, какую делают эмуляторы ZX Spectrum.
//!
//! После шестнадцати байтов заголовка идут пары «регистр, значение» и метки: FF — прошла пятидесятая доля секунды, FE n — их прошло
//! 4·n, FD — конец.
use super::{Chips, HOUR, Length, Put, Score, Step, Track};
use os::alloc::{boxed::Box, rc::Rc, string::String, vec::Vec};

const RATE: u32 = 50;
const HEAD: usize = 16;
/// Регистров у AY четырнадцать; ещё два — порты, звука в них нет.
const REGISTERS: u8 = 14;

#[derive(Clone)]
struct Psg {
    bytes: Rc<Vec<u8>>,
    at: usize,
    empty: u32,
}
/// Что стоит в этом месте записи.
enum Item {
    Put(u8, u8),
    /// Прошло столько тиков.
    Wait(u32),
    End,
}
fn item(bytes: &[u8], at: &mut usize) -> Item {
    let (code, value) = (bytes.get(*at).copied().unwrap_or(0xFD), bytes.get(*at + 1).copied());
    *at += 2;
    match (code, value) {
        (0xFF, _) => {
            *at -= 1;
            Item::Wait(1)
        }
        (0xFE, Some(value)) => Item::Wait(4 * u32::from(value)),
        (0..16, Some(value)) => Item::Put(code, value),
        _ => Item::End,
    }
}
pub fn open(bytes: &[u8]) -> Option<Track> {
    // Первая метка стоит перед первым тиком, а не после него.
    let mut at = HEAD + usize::from(bytes.get(HEAD) == Some(&0xFF));
    let (start, mut ticks) = (at, 0);
    let mut last = 0; // записи после последней метки — ещё один тик
    loop {
        match item(bytes, &mut at) {
            Item::Put(..) => last = 1,
            Item::Wait(passed) => (ticks, last) = (ticks + passed, 0),
            Item::End => break,
        }
        if ticks > HOUR * RATE {
            return None;
        }
    }
    ticks += last;
    let score = Psg { bytes: Rc::new(bytes.to_vec()), at: start, empty: 0 };
    Track::new(score, Chips::Ay(1), RATE, Length { ticks, again: 0, ends: true }, String::new(), String::new())
}
impl Score for Psg {
    fn tick(&mut self, put: Put) -> Step {
        if self.empty > 0 {
            self.empty -= 1;
            return Step::Go;
        }
        loop {
            match item(&self.bytes, &mut self.at) {
                Item::Put(register, value) if register < REGISTERS => put(0, register, value),
                Item::Put(..) | Item::Wait(0) => {}
                Item::Wait(passed) => {
                    self.empty = passed - 1;
                    return Step::Go;
                }
                Item::End => return Step::Go,
            }
        }
    }
    fn copy(&self) -> Box<dyn Score> {
        Box::new(self.clone())
    }
}
