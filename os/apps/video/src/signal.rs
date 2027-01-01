//! Проверка тестового сигнала в режиме --bench. Считаем только принятые AUDIO_WRITE
//! пары F32. Тишина в начале и конце MP3 в измерение пауз не входит.
#[derive(Default)]
pub struct Signal {
    pub bursts: u32,
    pub longest: u32,
    pub cycles: u64,
    quiet: u32,
    high: bool,
}

impl Signal {
    pub fn add(&mut self, data: &[u8], rate: u32) {
        let split = rate.div_ceil(100); // пауза хотя бы 10 мс разделяет сигналы
        for pair in data.chunks_exact(8) {
            let left = f32::from_le_bytes(pair[..4].try_into().unwrap());
            let right = f32::from_le_bytes(pair[4..].try_into().unwrap());
            const LEVEL: f32 = 0.002;
            if left.abs() < LEVEL && right.abs() < LEVEL {
                self.quiet = self.quiet.saturating_add(1);
                continue;
            }
            if self.bursts != 0 {
                self.longest = self.longest.max(self.quiet);
            }
            if self.bursts == 0 || self.quiet >= split {
                self.bursts = self.bursts.saturating_add(1);
                self.high = false;
            }
            self.quiet = 0;
            // Положительные переходы тона в левом канале с гистерезисом.
            if left >= LEVEL && !self.high {
                self.cycles += 1;
                self.high = true;
            } else if left <= -LEVEL {
                self.high = false;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn across_writes() {
        let mut s = Signal::default();
        let pair = |v: f32| [v.to_le_bytes(), v.to_le_bytes()].concat();
        s.add(&[0; 320], 1000);
        s.add(&pair(0.01), 1000);
        s.add(&pair(-0.01), 1000);
        s.add(&[0; 72], 1000);
        s.add(&pair(0.01), 1000);
        assert_eq!((s.bursts, s.longest, s.cycles), (1, 9, 2));
        s.add(&[0; 80], 1000);
        s.add(&pair(0.01), 1000);
        s.add(&[0; 320], 1000);
        assert_eq!((s.bursts, s.longest, s.cycles), (2, 10, 3));
    }
}
