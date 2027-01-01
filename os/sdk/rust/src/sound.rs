//! Выходы звука (`abi/audio.h`): ЦАП, наушники, колонки. В описании модуля нужно `needs audio 1.1`; права не нужны.
//! Куда играть своему проигрывателю — [`crate::music::Player::route`].
//!
//! [`cards`] — звуковые карты Evo (`abi/evo_sound.h`): для них в описании модуля нужно `wants evo.sound 1.2`, а играть на них —
//! [`crate::music::Player::cards`].
use crate::{Call, Port, Result, Service, abi::*, bytes_of_mut, exchange::word};
use alloc::{string::String, vec, vec::Vec};
use core::time::Duration;

/// Какую музыку сыграют звуковые карты Evo: числа из `EVO_CARD_...`.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct EvoCards {
    /// Эти карты стоят в Evo.
    pub found: u32,
    /// Этих не видно — из них нечего прочитать, — но они могут там быть. Знает только человек.
    pub blind: u32,
    /// Эти стоят, но программа OS.SPG, которая сейчас работает в Evo, для них стара. Новую Evo возьмёт со своей карты после сброса.
    pub old: u32,
}
/// Какие карты стоят в Evo. Ошибка — Evo не на связи. Первый раз после её включения карты ищут, это до десяти секунд: зовите из
/// своего потока.
pub fn cards() -> Result<EvoCards> {
    let answer = Service::open("evo.sound")?.call(Call::new(SOUND_CARDS).timeout(Duration::from_secs(30)))?;
    Ok(EvoCards { found: answer.ret[0], blind: answer.ret[3] & 0xFF, old: answer.ret[3] >> 8 & 0xFF })
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Output {
    /// Номер действует, пока выход есть: у снова включённых наушников он другой.
    pub number: u32,
    /// `AUDIO_DAC`, `AUDIO_HEADPHONES`, `AUDIO_SPEAKER`.
    pub kind: u32,
    /// Сюда идёт весь звук ОС.
    pub current: bool,
    pub muted: bool,
    pub volume: u32,
    pub name: String,
}
pub struct Sound(Service);
impl Sound {
    pub fn open() -> Result<Sound> {
        Service::open("audio").map(Sound)
    }
    pub fn outputs(&self) -> Result<Vec<Output>> {
        let mut all = vec![audio_output::default(); 8];
        let size = self.0.call(Call::new(AUDIO_OUTPUTS).receive(bytes_of_mut(&mut all)))?.size;
        let has = |flags: u8, mark: u32| u32::from(flags) & mark != 0;
        let output = |one: &audio_output| Output {
            number: one.number,
            kind: one.kind.into(),
            current: has(one.flags, AUDIO_CURRENT),
            muted: has(one.flags, AUDIO_MUTED),
            volume: one.volume.into(),
            name: word(&one.name).into(),
        };
        Ok(all[..size / size_of::<audio_output>()].iter().map(output).collect())
    }
    /// В порт придёт `AUDIO_EV_CHANGED`, когда выход появится, пропадёт или сменится громкость.
    pub fn watch(&self, port: &Port) -> Result {
        self.0.watch(AUDIO_WATCH, &[], port)
    }
}
