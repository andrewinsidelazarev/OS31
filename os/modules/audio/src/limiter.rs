//! Ограничитель: сумма нескольких программ бывает громче, чем может выход, а срезанные верхушки слышны как хрип.
//!
//! Он видит звук на 64 кадра (полторы миллисекунды) раньше, чем тот прозвучит. Впереди слишком громкое место — громкость заранее и плавно
//! убавляется ровно до того, чтобы оно поместилось, а потом так же плавно возвращается. Пока всё помещается, отсчёты не меняются совсем.
use crate::resample::Frame;

const AHEAD: usize = 64;
/// Громкость 1 в целых числах: сумма целых не накапливает ошибку.
const ONE: i32 = 1 << 24;

pub struct Limiter {
    late: [Frame; AHEAD],
    /// Какая громкость нужна каждому из ожидающих кадров, и она же со спуском и подъёмом.
    need: [i32; AHEAD],
    slope: [i32; AHEAD],
    sum: i64,
    now: i32,
    at: usize,
    /// Столько кадров назад всё ещё помещалось.
    calm: usize,
}
impl Limiter {
    pub const fn new() -> Limiter {
        Limiter { late: [[0.0; 2]; AHEAD], need: [ONE; AHEAD], slope: [ONE; AHEAD], sum: ONE as i64 * AHEAD as i64, now: ONE, at: 0, calm: AHEAD + 1 }
    }
    pub fn pass(&mut self, sound: &mut [Frame], rate: u32) {
        // Обратно громкость идёт около 0,2 секунды.
        let back = (ONE as u32 / (rate / 5).max(1)).max(1) as i32;
        for frame in sound {
            let peak = frame[0].abs().max(frame[1].abs());
            let at = self.at;
            self.at = (at + 1) % AHEAD;
            self.late[at] = *frame;
            let old = self.late[self.at]; // пришёл 63 кадра назад
            if peak <= 1.0 && self.calm > AHEAD && self.sum == ONE as i64 * AHEAD as i64 {
                *frame = old; // громких мест нет ни впереди, ни позади
                continue;
            }
            self.calm = if peak > 1.0 { 0 } else { self.calm + 1 };
            self.need[at] = if peak > 1.0 { (ONE as f32 / peak) as i32 - 2 } else { ONE };
            let lowest = self.need.iter().copied().fold(ONE, i32::min);
            self.now = lowest.min(self.now.saturating_add(back)).min(ONE);
            self.sum += i64::from(self.now) - i64::from(core::mem::replace(&mut self.slope[at], self.now));
            // Среднее за 64 кадра: к громкому месту громкость приходит прямой линией и ровно вовремя.
            let gain = (self.sum / AHEAD as i64) as f32 / ONE as f32;
            *frame = [old[0] * gain, old[1] * gain];
        }
    }
}
