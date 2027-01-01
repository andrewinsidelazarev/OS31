//! Столбики спектра и уровней: как быстро они растут и опадают. Числа — от 0 до 255, как их даёт проигрыватель; скорости дал дизайнер
//! (`design/export/os_music.h`), и такие же были у плеера на ESP32-S3.
use os::alloc::{vec, vec::Vec};

/// На столько в секунду растёт столбик, опадает он сам и опадает отметка пика — после того, как постояла.
const ATTACK: f32 = 1800.0;
const RELEASE: f32 = 380.0;
const PEAK_RELEASE: f32 = 220.0;
const PEAK_STAYS: u64 = 240_000;
/// Больших шагов не бывает: окно могло быть закрыто другими, и прошла минута.
const LONGEST: u64 = 250_000;

#[derive(Default)]
pub struct Meter {
    level: Vec<f32>,
    peak: Vec<f32>,
    /// До какого времени стоит отметка пика.
    stays: Vec<u64>,
    last: u64,
    /// Что сейчас на экране: высота столбика и низ отметки пика, в точках. Рисуются только перемены.
    pub shown: Vec<(i32, i32)>,
}
impl Meter {
    /// Столько будет столбиков. Прежние высоты не годятся, если число сменилось.
    pub fn set(&mut self, count: usize) {
        if self.level.len() != count {
            *self = Meter { level: vec![0.0; count], peak: vec![0.0; count], stays: vec![0; count], last: self.last, shown: Vec::new() };
        }
    }
    pub fn count(&self) -> usize {
        self.level.len()
    }
    /// Один шаг к новым громкостям.
    pub fn step(&mut self, goals: &[u8], now: u64) {
        let past = (now - core::mem::replace(&mut self.last, now).min(now)).min(LONGEST) as f32 / 1_000_000.0;
        for (at, &goal) in goals.iter().enumerate().take(self.level.len()) {
            let (goal, level) = (f32::from(goal), &mut self.level[at]);
            *level = if goal > *level { goal.min(*level + ATTACK * past) } else { goal.max(*level - RELEASE * past) };
            if *level >= self.peak[at] {
                (self.peak[at], self.stays[at]) = (*level, now + PEAK_STAYS);
            } else if now > self.stays[at] {
                self.peak[at] = level.max(self.peak[at] - PEAK_RELEASE * past);
            }
        }
    }
    /// Высоты в точках при высоте рисунка `high`: столбик и низ отметки над ним.
    pub fn heights(&self, high: i32) -> Vec<(i32, i32)> {
        let dots = |value: f32| (value * (high - 2) as f32 / 255.0) as i32;
        self.level.iter().zip(&self.peak).map(|(level, peak)| (dots(*level), dots(*peak))).collect()
    }
    /// Всё опало: смотреть не на что.
    pub fn quiet(&self) -> bool {
        self.peak.iter().all(|peak| *peak < 1.0)
    }
}
