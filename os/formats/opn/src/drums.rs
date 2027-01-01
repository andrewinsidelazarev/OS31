//! Барабаны YM2608: шесть коротких звуков, которые Yamaha записала прямо в микросхему.
//!
//! Сами эти записи принадлежат Yamaha, поэтому здесь их нет: звуки той же длины и того же характера мы составляем сами. Барабан — это гул,
//! который быстро понижается и стихает; тарелка и хлопок — шум.
use os::{
    alloc::{boxed::Box, vec::Vec},
    float,
};

/// Отсчётов записи в секунду — если микросхема делает 8 МГц.
const RATE: f32 = 18_500.0;
/// Самый громкий отсчёт записи.
const LOUD: f32 = 1900.0;

/// Из чего составлен звук барабана.
struct Recipe {
    /// Длина, отсчётов.
    size: usize,
    /// Тон в начале и в конце, Гц, и сколько его в звуке.
    tone: (f32, f32, f32),
    /// Сколько в звуке шума и сколько в нём верхов: 0 — глухой, 1 — шипит.
    noise: (f32, f32),
    /// Во сколько раз звук стихает к концу, дБ.
    fall: f32,
}
/// Большой барабан, малый, тарелка, закрытая тарелочка, том и удар по ободу.
const DRUMS: [Recipe; 6] = [
    Recipe { size: 896, tone: (160.0, 60.0, 1.0), noise: (0.12, 0.2), fall: 24.0 },
    Recipe { size: 1280, tone: (230.0, 170.0, 0.45), noise: (0.8, 0.55), fall: 30.0 },
    Recipe { size: 11_904, tone: (4700.0, 4600.0, 0.12), noise: (0.9, 1.0), fall: 42.0 },
    Recipe { size: 768, tone: (6100.0, 6000.0, 0.1), noise: (0.9, 1.0), fall: 40.0 },
    Recipe { size: 2560, tone: (170.0, 90.0, 1.0), noise: (0.08, 0.3), fall: 38.0 },
    Recipe { size: 512, tone: (1700.0, 1500.0, 0.8), noise: (0.35, 0.7), fall: 44.0 },
];
impl Recipe {
    fn sound(&self) -> Vec<i16> {
        let (mut phase, mut seed, mut low) = (0.0f32, 0x2F6E_2B1u32, 0.0f32);
        let raw: Vec<f32> = (0..self.size)
            .map(|i| {
                let part = i as f32 / self.size as f32;
                let (from, to, tone) = self.tone;
                // Тон падает сначала быстро, потом медленно.
                phase += (to + (from - to) * float::exp2(-8.0 * part)) / RATE;
                phase -= phase as i32 as f32;
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                let noise = seed as i32 as f32 / 2_147_483_648.0;
                low += (noise - low) * 0.35;
                let (loud, high) = self.noise;
                let noise = low * (1.0 - high) * 2.0 + (noise - low) * high;
                (float::sin(phase * core::f32::consts::TAU) * tone + noise * loud) * float::from_decibels(-self.fall * part) * ((1.0 - part) * 40.0).min(1.0)
            })
            .collect();
        let most = raw.iter().fold(0.01f32, |most, value| most.max(value.abs()));
        raw.into_iter().map(|value| (value / most * LOUD) as i16).collect()
    }
}

#[derive(Clone, Copy)]
struct Drum {
    /// Который отсчёт звучит; `None` — барабан молчит.
    at: Option<usize>,
    /// Регистр: стороны и громкость, 31 — самая большая.
    level: u8,
}
pub struct Drums {
    sounds: Box<[Vec<i16>; 6]>,
    drums: [Drum; 6],
    /// Общая громкость, 63 — самая большая.
    total: u8,
    /// Отсчёт записи длится три отсчёта микросхемы.
    third: u8,
    now: [i32; 2],
}
impl Drums {
    pub fn new() -> Drums {
        Drums { sounds: Box::new(DRUMS.map(|recipe| recipe.sound())), drums: [Drum { at: None, level: 0xDF }; 6], total: 0, third: 0, now: [0; 2] }
    }
    pub fn set(&mut self, register: u8, value: u8) {
        match register {
            0 => {
                for (_, drum) in self.drums.iter_mut().enumerate().filter(|(i, _)| value >> i & 1 != 0) {
                    drum.at = (value & 0x80 == 0).then_some(0);
                }
            }
            1 => self.total = value & 63,
            8..=13 => self.drums[usize::from(register - 8)].level = value,
            _ => {}
        }
    }
    /// Следующий отсчёт на частоте самой микросхемы, слева и справа.
    #[inline(always)]
    pub fn next(&mut self) -> [i32; 2] {
        self.third += 1;
        if self.third == 3 {
            self.third = 0;
            self.step();
        }
        self.now
    }
    fn step(&mut self) {
        self.now = [0; 2];
        for (drum, sound) in self.drums.iter_mut().zip(&*self.sounds) {
            let Some(at) = &mut drum.at else { continue };
            let Some(&value) = sound.get(*at) else {
                drum.at = None;
                continue;
            };
            *at += 1;
            // Убавка — по 0,75 дБ: каждые восемь ступеней звук вдвое тише.
            let fade = i32::from(drum.level & 31 ^ 31) + i32::from(self.total ^ 63);
            if fade < 63 {
                let value = (i32::from(value) * 16 * (15 - (fade & 7))) >> (5 + (fade >> 3));
                self.now[0] += if drum.level & 0x80 != 0 { value } else { 0 };
                self.now[1] += if drum.level & 0x40 != 0 { value } else { 0 };
            }
        }
    }
}
