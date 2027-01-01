//! Момент отправки готового кадра в службу экрана, в микросекундах.
//! Опорное время даёт AUDIO_STATE. Отдельные вызовы могут задерживаться,
//! поэтому при непрерывном показе поправку вносим постепенно.

#[derive(Default)]
pub struct Timing {
    last: Option<(u32, u64)>,
}

impl Timing {
    pub fn start(&mut self, frame: u32, period: u64, audio: u64, cost: u64) -> u64 {
        let mut target = audio;
        if let Some((old, stamp)) = self.last && old.checked_add(1) == Some(frame) {
            let expected = stamp + period;
            if expected.abs_diff(audio) < period {
                // После пропуска берём звуковые часы сразу. Иначе движение
                // указателя или долгое чтение карты не сдвинет один кадр на полпериода.
                let step = (period / 32).min(1_500);
                target = audio.clamp(expected - step, expected + step);
            }
        }
        self.last = Some((frame, target));
        target.saturating_sub(cost.min(period * 2 / 3))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_audio_despite_late_samples() {
        let mut timing = Timing::default();
        let mut previous = 0;
        for i in 1..=1440u32 {
            let nominal = 1_000_000 + u64::from(i) * 1_000_000 / 24;
            let audio = nominal + if i % 7 == 0 { 23_000 } else { 0 };
            let begin = timing.start(i, 41_666, audio, 24_000);
            if i > 1 { assert!((40_000..43_000).contains(&(begin - previous))) }
            assert!((begin + 24_000).abs_diff(nominal) < 1_500);
            previous = begin;
        }
    }

    #[test]
    fn reanchors_after_jump_or_stall() {
        let mut timing = Timing::default();
        assert_eq!(timing.start(1, 41_666, 200_000, 15_000), 185_000);
        assert_eq!(timing.start(2, 41_666, 810_000, 15_000), 795_000);
        assert_eq!(timing.start(75, 41_666, 825_000, 15_000), 810_000);
        assert_eq!(timing.start(2, 41_666, 921_000, 15_000), 906_000);
        assert_eq!(timing.start(8, 12_000, 999_000, 24_000), 991_000);
    }
}
