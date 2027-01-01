//! VTX: запись четырнадцати регистров AY, снятая пятьдесят раз в секунду и сжатая.
//!
//! Перед записью — о какой микросхеме речь, как расставить её голоса, частоты, место повтора и подписи. Сама запись разложена по
//! регистрам: сначала все значения нулевого, потом все значения первого и так далее — так она сжимается лучше.
use super::{Chips, Length, Put, SPECTRUM, Score, Step, Track, lh5};
use crate::{
    psg::{LEFT, MIDDLE, RIGHT, Tuning},
    tags,
};
use os::alloc::{boxed::Box, rc::Rc, string::String, vec::Vec};

const REGISTERS: usize = 14;
/// В регистре формы огибающей это значит «на этом тике не писали».
const SILENT: u8 = 255;
/// Длиннее записей не бывает.
const LIMIT: usize = 4 << 20;

#[derive(Clone)]
struct Vtx {
    bytes: Rc<Vec<u8>>,
    ticks: usize,
    at: usize,
    again: usize,
}
pub fn open(bytes: &[u8]) -> Option<Track> {
    let short = |at: usize| Some(u16::from_le_bytes(*bytes.get(at..)?.first_chunk()?));
    let long = |at: usize| Some(u32::from_le_bytes(*bytes.get(at..)?.first_chunk()?));
    // Большими буквами подписаны первые записи: в них нет ни года, ни трёх последних подписей.
    let (ym, old) = match bytes.get(..2)? {
        b"ay" => (false, false),
        b"ym" => (true, false),
        b"AY" => (false, true),
        b"YM" => (true, true),
        _ => return None,
    };
    let (places, again, clock, rate) = (bytes.get(2)? & 7, short(3)?, long(5)?, u32::from(*bytes.get(9)?));
    let at = if old { 10 } else { 12 };
    let size = long(at)? as usize;
    if size == 0 || size > LIMIT || !size.is_multiple_of(REGISTERS) || rate == 0 {
        return None;
    }
    let mut rest = &bytes[at + 4..];
    let mut text = || {
        let end = rest.iter().position(|&letter| letter == 0)?;
        let text = tags::unknown(&rest[..end]);
        rest = &rest[end + 1..];
        Some(text)
    };
    let (title, author): (String, String) = (text()?, text()?);
    if !old {
        (0..3).try_for_each(|_| text().map(drop))?; // чем записано, в каком редакторе написано и заметка
    }
    let bytes = Rc::new(lh5::unpack(rest, size)?);
    let ticks = size / REGISTERS;
    // Место повтора — ноль у большинства записей: это значит «сначала».
    let again = if usize::from(again) < ticks { again.into() } else { 0 };
    let score = Vtx { bytes, ticks, at: 0, again };
    let mut track = Track::new(score, Chips::Ay(1), rate, Length { ticks: ticks as u32, again: again as u32, ends: false }, title, author)?;
    let clock = if (500_000..=4_000_000).contains(&clock) { clock } else { SPECTRUM.clock };
    track.tuning = Tuning { clock, ym, sides: sides(places) };
    Some(track)
}
/// Какой голос слева, какой посередине, какой справа.
fn sides(places: u8) -> [[f32; 2]; 3] {
    let (left, middle, right) = match places {
        0 => return [MIDDLE; 3], // всё посередине
        2 => (0, 2, 1),
        3 => (1, 0, 2),
        4 => (1, 2, 0),
        5 => (2, 0, 1),
        6 => (2, 1, 0),
        _ => (0, 1, 2),
    };
    let mut sides = [MIDDLE; 3];
    (sides[left], sides[middle], sides[right]) = (LEFT, MIDDLE, RIGHT);
    sides
}
impl Score for Vtx {
    fn tick(&mut self, put: Put) -> Step {
        let step = if self.at == self.ticks {
            self.at = self.again;
            Step::Again
        } else {
            Step::Go
        };
        for register in 0..REGISTERS {
            let value = |tick: usize| self.bytes[register * self.ticks + tick];
            let now = value(self.at);
            let news = if register == 13 { now != SILENT } else { self.at == 0 || step == Step::Again || value(self.at - 1) != now };
            if news {
                put(0, register as u8, now);
            }
        }
        self.at += 1;
        step
    }
    fn copy(&self) -> Box<dyn Score> {
        Box::new(self.clone())
    }
}
