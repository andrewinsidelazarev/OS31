//! Ограничитель, который смотрит вперёд. В MIDI ноты складываются как попало, и пики бывают вдвое выше обычного звука: срезать их нельзя,
//! слышен хрип. Поэтому звук задерживаем на шесть тысячных секунды и видим пик заранее: громкость плавно опускается к нему, держится, пока
//! пики рядом, и медленно возвращается.
use os::{
    alloc::{boxed::Box, vec},
    float::exp2,
};

/// Пики ищем в кусочках по столько кадров, а вперёд смотрим на столько кусочков.
const PIECE: usize = 16;
const AHEAD: usize = 16;
const DELAY: usize = PIECE * AHEAD;
/// Громче звук не пускаем: −1 дБ от предела.
const CEILING: f32 = 0.891;
/// Сколько секунд громкость не поднимаем после пика и на сколько децибелов в секунду поднимаем потом.
const HOLD: f32 = 0.1;
const RISE: f32 = 10.0;

pub struct Limiter {
    late: Box<[[f32; 2]]>,
    at: usize,
    /// Во сколько раз надо убавить каждый кусочек, который ещё не прозвучал.
    needs: [f32; AHEAD + 1],
    /// Убавление после удержания: его среднее и есть громкость.
    held: [f32; AHEAD],
    now: f32,
    last: f32,
    step: f32,
    wait: u32,
    peak: f32,
    hold: u32,
    rise: f32,
}
impl Limiter {
    pub fn new(rate: f32) -> Limiter {
        let pieces = rate / PIECE as f32;
        Limiter {
            late: vec![[0.0; 2]; DELAY].into(),
            at: 0,
            needs: [1.0; AHEAD + 1],
            held: [1.0; AHEAD],
            now: 1.0,
            last: 1.0,
            step: 0.0,
            wait: 0,
            peak: 0.0,
            hold: (HOLD * pieces) as u32,
            rise: exp2(RISE / 6.0206 / pieces),
        }
    }
    pub fn reset(&mut self) {
        self.late.fill([0.0; 2]);
        (self.at, self.needs, self.held) = (0, [1.0; AHEAD + 1], [1.0; AHEAD]);
        (self.now, self.last, self.step, self.wait, self.peak) = (1.0, 1.0, 0.0, 0, 0.0);
    }
    /// Кусочек набрался: решить, к какой громкости идти в следующем.
    fn piece(&mut self) {
        let turn = self.at / PIECE; // кусочек, который начнёт звучать следующим
        self.needs.rotate_left(1);
        self.needs[AHEAD] = if self.peak > CEILING { CEILING / self.peak } else { 1.0 };
        self.peak = 0.0;
        let need = self.needs.iter().fold(1.0, |least: f32, &need| least.min(need));
        if need <= self.now {
            (self.now, self.wait) = (need, self.hold);
        } else if self.wait > 0 {
            self.wait -= 1;
        } else {
            self.now = (self.now * self.rise).min(need);
        }
        self.held[turn % AHEAD] = self.now;
        let mean = self.held.iter().sum::<f32>() / AHEAD as f32;
        self.step = (mean - self.last) / PIECE as f32;
    }
    pub fn play(&mut self, sound: &mut [[f32; 2]]) {
        for one in sound {
            self.peak = self.peak.max(one[0].abs()).max(one[1].abs());
            self.last += self.step;
            let old = core::mem::replace(&mut self.late[self.at], *one);
            *one = old.map(|side| side * self.last);
            self.at = (self.at + 1) % DELAY;
            if self.at % PIECE == 0 {
                self.piece();
            }
        }
    }
}
