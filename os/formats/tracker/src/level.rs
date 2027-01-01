//! ГРОМКОСТЬ. Голоса сложены целыми числами с запасом: у тихой песни он не нужен, а громкая вышла бы за край, и звук захрипел бы.
//! Поэтому всё делаем громче примерно втрое (так трекерная музыка звучит вровень с MP3), а то, что подошло к краю, мягко прижимаем.

/// Девять децибел сверх обычного для libxmp уровня: 10^(9/20) ≈ 2,818.
const LOUDER: f32 = 2.818_383 / (1 << 27) as f32;
/// Выше этого — прижимаем: кривая плавно идёт к единице и никогда её не достигает.
const KNEE: f32 = 0.75;

pub fn soft(value: f32) -> f32 {
    let size = value.abs();
    if size <= KNEE {
        return value;
    }
    let over = (size - KNEE) / (1.0 - KNEE);
    let size = KNEE + (1.0 - KNEE) * over / (1.0 + over);
    if value < 0.0 { -size } else { size }
}
pub fn set(sum: &[i32], to: &mut [f32]) {
    for (to, &from) in to.iter_mut().zip(sum) {
        *to = soft(from as f32 * LOUDER);
    }
}
