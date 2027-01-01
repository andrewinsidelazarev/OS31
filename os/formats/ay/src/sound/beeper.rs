//! Гудок ZX Spectrum: провод, на котором то есть напряжение, то нет.
//!
//! Всё остальное делает программа: дёргает его чаще — звук выше. Хорошая программа переключает провод так часто, что на нём слышны
//! сразу несколько голосов, поэтому время каждого щелчка нужно знать точно.
use crate::smooth::{Jumps, Smooth};

/// Громче самого громкого голоса AY он не бывает.
pub const LOUD: f32 = 0.8;

pub struct Wire(Jumps);
impl Wire {
    pub fn new(rate: u32) -> Wire {
        Wire(Jumps::new(rate))
    }
    /// Прибавить к `out` следующий кусок. `beeps` — в какой его доле провод переключили и как.
    pub fn play(&mut self, smooth: &Smooth, out: &mut [[f32; 2]], beeps: &[(f32, bool)]) {
        let count = out.len() as f32;
        self.0.begin(out.len());
        for &(part, on) in beeps {
            self.0.to(smooth, part * count, [if on { LOUD } else { 0.0 }; 2]);
        }
        self.0.end(out, 1.0);
    }
}
