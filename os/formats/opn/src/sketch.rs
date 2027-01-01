//! Набросок звука: что сейчас звучит и насколько громко — по одним регистрам, без отсчётов. По нему рисуют столбики голосов и решают, на
//! сколько усилить песню.
use crate::{
    chips::{Kind, Part},
    opn::Notes,
    psg,
};

/// Поправки на слух: у гудков верхов много, у FM мало. Подобраны для песен AY и TurboSound FM.
const BEEPS: f32 = 1.549;
const FM: f32 = 0.49;
/// Места в столбиках: шесть голосов FM, три гудка, барабаны и записанный звук.
const FIRST_BEEP: usize = 6;
const DRUMS: usize = 9;
const RECORD: usize = 10;

pub struct Sketch {
    part: Part,
    notes: Notes,
    beeps: [u8; 16],
    /// Барабаны: сколько ещё кусков звука виден удар и насколько он громкий.
    hit: u8,
    drums: u8,
    record: bool,
    record_level: u8,
    /// Голоса, которые хоть раз звучали.
    pub used: u32,
}
impl Sketch {
    pub fn new(part: &Part) -> Sketch {
        Sketch { part: *part, notes: Notes::default(), beeps: [0; 16], hit: 0, drums: 63, record: false, record_level: 0, used: 0 }
    }
    /// Сколько голосов FM может звучать.
    fn heard(&self) -> usize {
        if self.notes.more() { self.part.fm() } else { self.part.fm().min(3) }
    }
    pub fn set(&mut self, second: bool, register: u8, value: u8) {
        match (second, register) {
            (false, 0..=0x0F) => {
                self.beeps[usize::from(register)] = value;
                if let 7..=10 = register {
                    (0..3).filter(|&voice| psg::level(&self.beeps, voice) != 0).for_each(|voice| self.used |= 1 << (FIRST_BEEP + voice));
                }
            }
            (false, 0x10) if self.part.kind == Kind::Opna && value & 0x80 == 0 && value & 63 != 0 => {
                self.hit = 20;
                self.used |= 1 << DRUMS;
            }
            (false, 0x11) => self.drums = value & 63,
            (true, 0) => {
                // Старший бит — «играй», следующий — «записывай в память».
                self.record = value & 0xC1 == 0x80;
                self.used |= u32::from(self.record) << RECORD;
            }
            (true, 0x0B) => self.record_level = value,
            (_, 0x20..) => {
                self.notes.set(second, register, value);
                if register == 0x28 {
                    (0..self.heard()).filter(|&voice| self.notes.keys[voice] != 0).for_each(|voice| self.used |= 1 << voice);
                }
            }
            _ => {}
        }
    }
    /// Мощность звука и самые большие отсчёты слева и справа.
    pub fn power(&self) -> (f32, [f32; 2]) {
        let beeps = psg::power(&self.beeps, self.part.share(), &self.part.tuning(6));
        let (mut power, mut peaks) = (beeps.0 * BEEPS, [beeps.1, beeps.2]);
        for voice in 0..self.heard() {
            let (sound, peak) = self.notes.power(voice);
            let sides = if self.part.kind == Kind::Opna { self.notes.sides(voice) } else { [true; 2] };
            for side in (0..2).filter(|&side| sides[side]) {
                power += sound * FM;
                peaks[side] += peak;
            }
        }
        if self.record {
            let loud = 0.3 * f32::from(self.record_level) / 255.0;
            (power, peaks) = (power + 2.0 * loud * loud, peaks.map(|peak| peak + loud));
        }
        (power, peaks)
    }
    /// Столбики голосов, которые в этой песне звучат: `used` — какие это. Зовут раз на кусок звука.
    pub fn levels(&mut self, used: u32) -> impl Iterator<Item = u8> + '_ {
        self.hit = self.hit.saturating_sub(1);
        (0..=RECORD).filter(move |voice| used >> voice & 1 != 0).map(|voice| match voice {
            0..FIRST_BEEP => self.notes.level(voice),
            FIRST_BEEP..DRUMS => psg::level(&self.beeps, voice - FIRST_BEEP),
            DRUMS => (u32::from(self.hit) * u32::from(self.drums) / 5) as u8,
            _ => {
                if self.record {
                    self.record_level
                } else {
                    0
                }
            }
        })
    }
}
