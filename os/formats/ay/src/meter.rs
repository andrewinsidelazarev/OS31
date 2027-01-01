//! Какую мощность и какой пик дают микросхемы, если в их регистрах стоят такие числа. Звука при этом не делаем — на то, чтобы пробежать так всю
//! песню, уходят доли секунды. Что с этими числами делают дальше — в `loud`.
use crate::{
    psg,
    sound::{Regs, beeper},
    tracks::{Chips, Track},
};

/// Ухо слышит высокие звуки громче, чем говорит их мощность. Поправки подобраны по сыгранным песням: у прямоугольных волн AY
/// верхов много, у FM мало. Здесь они уже не в децибелах, а в разах: +1,9 дБ и −3,1 дБ.
const AY: f32 = 1.549;
const FM: f32 = 0.49;

/// Мощность и пик всех микросхем вместе.
pub fn power(tracks: &[Track], regs: &Regs) -> (f32, f32) {
    let (mut power, mut left, mut right) = (0.0, 0.0, 0.0);
    let (mut ay, mut fm) = (0, 0);
    for track in tracks {
        match track.chips {
            Chips::Ay(count) => {
                for regs in &regs.ay[ay..ay + count] {
                    let sound = psg::power(regs, 1.0 / count as f32, &track.tuning);
                    (power, left, right) = (power + sound.0 * AY, left + sound.1, right + sound.2);
                }
                if track.later().is_some_and(|later| later.beeps.len() > 2) {
                    let level = beeper::LOUD * 0.5;
                    (power, left, right) = (power + 2.0 * level * level * AY, left + beeper::LOUD, right + beeper::LOUD);
                }
                ay += count;
            }
            Chips::Fm(count) => {
                for (number, regs) in regs.fm[fm..fm + count].iter().enumerate() {
                    let (sound, peak) = (0..3).map(|voice| regs.power(voice)).fold((0.0, 0.0), |sum, one| (sum.0 + one.0, sum.1 + one.1));
                    let near = if number == 0 { 0.75 } else { 0.25 };
                    power += sound * (0.75 * 0.75 + 0.25 * 0.25) * FM;
                    (left, right) = (left + peak * near, right + peak * (1.0 - near));
                }
                fm += count;
            }
        }
    }
    let share = 1.0 / tracks.len() as f32;
    (power * share * share, left.max(right) * share)
}
