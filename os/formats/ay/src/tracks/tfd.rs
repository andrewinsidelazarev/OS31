//! TurboFM Dump: запись всего, что программа писала в регистры двух YM2203.
//!
//! Записи идут парами «регистр, значение». Между ними — метки: FF — прошла пятидесятая доля секунды, FE n — их прошло 3+n, FD и FC —
//! дальше пишем во вторую или в первую микросхему, FA — место повтора, FB — конец.
use super::{Chips, HOUR, Length, Put, Score, Step, Track};
use crate::tags;
use os::alloc::{boxed::Box, rc::Rc, vec::Vec};

const RATE: u32 = 50;

#[derive(Clone)]
struct Tfd {
    bytes: Rc<Vec<u8>>,
    at: usize,
    /// Сколько ещё тиков без записей.
    empty: u32,
    /// Место повтора: байт и сколько пустых тиков впереди.
    again: (usize, u32),
}
pub fn open(bytes: &[u8]) -> Option<Track> {
    let mut at = 4;
    let mut text = |limit: usize| {
        let rest = &bytes[at..];
        let size = rest.iter().take(limit + 1).position(|&letter| letter == 0)?;
        at += size + 1;
        Some(tags::unknown(&rest[..size]))
    };
    let (title, author, _) = (text(64)?, text(64)?, text(384)?);

    // Проходим запись до конца. Всё, что стоит до первой метки времени, не звучит.
    let (mut ticks, mut start, mut frame, mut again) = (0, None, at, None);
    loop {
        let code = *bytes.get(at)?;
        at += 1;
        let passed = match code {
            0xFF => 1,
            0xFE => {
                at += 1;
                3 + u32::from(*bytes.get(at - 1)?)
            }
            0xFB => break,
            0xFA => {
                if ticks > 0 {
                    again = Some((frame, ticks - 1));
                }
                0
            }
            0xFC | 0xFD => 0,
            _ => {
                at += 1;
                0
            }
        };
        if passed > 0 {
            ticks += passed;
            start.get_or_insert((at, passed - 1));
            frame = at;
        }
        if ticks > HOUR * RATE {
            return None;
        }
    }
    let (at, empty) = start?;
    let (again, tick) = again.map_or(((at, empty), 0), |(place, tick)| ((place, 0), tick));
    let mut bytes = bytes.to_vec();
    bytes.push(0); // метка конца бывает последним байтом, а читаем мы всегда по два
    let score = Tfd { bytes: Rc::new(bytes), at, empty, again };
    Track::new(score, Chips::Fm(2), RATE, Length { ticks: ticks - 1, again: tick, ends: false }, title, author)
}
impl Score for Tfd {
    fn tick(&mut self, put: Put) -> Step {
        if self.empty > 0 {
            self.empty -= 1;
            return Step::Go;
        }
        let (mut chip, mut step) = (0, Step::Go);
        loop {
            let Some(&[code, value]) = self.bytes.get(self.at..self.at + 2) else { return Step::Broken };
            self.at += 1;
            match code {
                0xFF => return step,
                0xFE => {
                    self.at += 1;
                    self.empty = 2 + u32::from(value);
                    return step;
                }
                0xFD => chip = 1,
                0xFC => chip = 0,
                0xFB if step == Step::Again => return Step::Broken, // повторять нечего
                0xFB => {
                    (self.at, self.empty) = self.again;
                    step = Step::Again;
                    if self.empty > 0 {
                        self.empty -= 1;
                        return step;
                    }
                }
                0xFA => {}
                _ => {
                    self.at += 1;
                    put(chip, code, value);
                }
            }
        }
    }
    fn copy(&self) -> Box<dyn Score> {
        Box::new(self.clone())
    }
}
