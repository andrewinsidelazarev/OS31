//! Волна, которой дрожит громкость или высота ноты: медленная, несколько раз в секунду.
use crate::{player::Player, song::Tracker};

const STEPS: i32 = 64;
static SINE: [i16; 64] = [
    0, 24, 49, 74, 97, 120, 141, 161, 180, 197, 212, 224, 235, 244, 250, 253, 255, 253, 250, 244, 235, 224, 212, 197, 180, 161, 141, 120, 97, 74, 49, 24, 0,
    -24, -49, -74, -97, -120, -141, -161, -180, -197, -212, -224, -235, -244, -250, -253, -255, -253, -250, -244, -235, -224, -212, -197, -180, -161, -141,
    -120, -97, -74, -49, -24,
];

#[derive(Clone, Copy, Default)]
pub struct Wave {
    /// Форма: 0 — плавная, 1 — пила, 2 — прямоугольник, 3 — случайная.
    pub kind: i32,
    pub speed: i32,
    pub depth: i32,
    pub phase: i32,
}
impl Wave {
    /// Новые скорость и глубина; ноль — оставить прежнюю.
    pub fn set(&mut self, depth: i32, speed: i32) {
        if depth != 0 {
            self.depth = depth;
        }
        if speed != 0 {
            self.speed = speed;
        }
    }
    pub fn step(&mut self) {
        self.phase = (self.phase + self.speed) & (STEPS - 1);
    }
}

impl Player {
    /// Случайное число от нуля до `range` − 1.
    pub fn random(&mut self, range: u32) -> i32 {
        let mut state = self.seed.max(1);
        state ^= state << 13;
        state ^= state >> 17;
        state <<= 5;
        self.seed = state;
        (u64::from(range) * u64::from(state) >> 32) as i32
    }
    /// Отклонение волны сейчас. `pitch` — она качает высоту, а не громкость: у Fasttracker 2 это разные таблицы.
    pub fn wave(&mut self, wave: Wave, pitch: bool) -> i32 {
        if wave.speed == 0 {
            return 0;
        }
        let first_half = wave.phase < STEPS / 2;
        let scream = matches!(self.m.tracker, Tracker::ScreamTracker | Tracker::ImpulseTracker);
        let value = match wave.kind {
            0 => i32::from(SINE[wave.phase as usize]),
            1 if pitch && self.m.tracker == Tracker::FastTracker => ((wave.phase + STEPS / 2) % STEPS << 3) - 255,
            1 => 255 - (wave.phase << 3),
            2 if scream => {
                if first_half {
                    255
                } else {
                    0
                }
            }
            2 => {
                if first_half {
                    255
                } else {
                    -255
                }
            }
            3 => self.random(512) - 256,
            _ => 0,
        };
        value * wave.depth
    }
}
