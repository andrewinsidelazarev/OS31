//! Дорожка — то, что пятьдесят раз в секунду пишет в регистры своих микросхем.
//!
//! Обычно она в песне одна. Но у TurboSound и TurboSound FM микросхем несколько, и песню для них часто хранят несколькими дорожками:
//! каждая звучит на своих микросхемах, все — одновременно. Какая дорожка короче остальных, та начинается снова.
//!
//! Откуда берутся записи, решает [`Score`]: проигрыватель редактора (`editor`), песня TurboFM (`tfc`, `tfe`), запись регистров
//! (`tfd`, `psg`, `vtx`) или программа для ZX Spectrum, которую надо выполнить (`zxay`). Файлы, в которых дорожек несколько, разбирает `container`.
pub mod container;
mod editor;
mod lh5;
mod psg;
mod tfc;
mod tfd;
mod tfe;
mod vtx;
mod zxay;

use crate::psg::{LEFT, MIDDLE, RIGHT, Tuning};
use os::alloc::{boxed::Box, string::String, vec::Vec};

/// Запись в регистр: микросхема дорожки, регистр, значение.
pub type Put<'a> = &'a mut dyn FnMut(usize, u8, u8);

/// Чем кончился тик.
#[derive(Clone, Copy, PartialEq)]
pub enum Step {
    Go,
    /// Песня дошла до конца и сама пошла с места повтора.
    Again,
    /// Дальше в файле чепуха.
    Broken,
}
pub trait Score {
    /// Один тик: сделать записи, которые на него приходятся.
    fn tick(&mut self, put: Put) -> Step;
    fn copy(&self) -> Box<dyn Score>;
    /// Что случится внутри последнего тика не в самом его начале.
    fn later(&self) -> Option<&Later> {
        None
    }
}
/// Пятидесятой доли секунды хватает музыке, но не речи и не барабанам: их программы играют, меняя громкость голоса тысячи раз в
/// секунду. А гудок самого ZX Spectrum — это один провод, который программа дёргает, когда захочет.
#[derive(Clone, Default)]
pub struct Later {
    /// Записи в регистры первой микросхемы: доля тика, регистр, значение.
    pub puts: Vec<(f32, u8, u8)>,
    /// Провод гудка: доля тика и есть ли на нём напряжение.
    pub beeps: Vec<(f32, bool)>,
}

/// Микросхемы, для которых написана дорожка.
#[derive(Clone, Copy, PartialEq)]
pub enum Chips {
    /// AY-3-8910: три гудка, шум и огибающая.
    Ay(usize),
    /// YM2203: три голоса FM.
    Fm(usize),
}
/// Длина дорожки.
#[derive(Clone, Copy)]
pub struct Length {
    pub ticks: u32,
    /// С какого тика она повторяется.
    pub again: u32,
    /// Своего повтора у дорожки нет: после конца её начинают сначала.
    pub ends: bool,
}
/// AY в ZX Spectrum 128. Голос A слева, C справа, B посередине: так паяли звук у нас.
pub const SPECTRUM: Tuning = Tuning { clock: 1_773_400, ym: false, sides: [LEFT, MIDDLE, RIGHT] };
#[derive(Clone, Copy, PartialEq)]
pub enum Beeper {
    Alone,
    WithAy,
}
pub struct Track {
    pub chips: Chips,
    /// Тиков в секунду.
    pub rate: u32,
    pub ticks: u32,
    pub again: u32,
    pub title: String,
    pub author: String,
    pub tuning: Tuning,
    /// Песня звучит гудком ZX Spectrum: одним им или вместе с AY.
    pub beeper: Option<Beeper>,
    /// Последние столько тиков песня стихает.
    pub fade: u32,
    /// Настоящая длина неизвестна: замолчала надолго — значит, кончилась.
    pub guess: bool,
    /// Чтобы узнать, что звучит в середине, надо выполнить всю программу с начала: это долго, поэтому по дороге оставляем метки.
    pub slow: bool,
    /// Карта Evo такую песню целиком не сыграет: гудка у неё нет, а записи она принимает только пятьдесят раз в секунду.
    pub alone: bool,
    ends: bool,
    at: u32,
    start: Box<dyn Score>,
    now: Box<dyn Score>,
}
/// Длиннее часа песен не бывает: это испорченный файл водит нас по кругу.
const HOUR: u32 = 3600;

impl Track {
    fn new(score: impl Score + 'static, chips: Chips, rate: u32, length: Length, title: String, author: String) -> Option<Track> {
        let Length { ticks, again, ends } = length;
        let start: Box<dyn Score> = Box::new(score);
        (ticks > 0 && ticks <= HOUR * rate).then(|| Track {
            chips,
            rate,
            ticks,
            again: again.min(ticks),
            title,
            author,
            tuning: SPECTRUM,
            beeper: None,
            fade: 0,
            guess: false,
            slow: false,
            alone: false,
            ends,
            at: 0,
            now: start.copy(),
            start,
        })
    }
    pub fn restart(&mut self) {
        self.at = 0;
        self.now = self.start.copy();
    }
    /// Запомнить это место дорожки — и вернуться к нему.
    pub fn mark(&self) -> (u32, Box<dyn Score>) {
        (self.at, self.now.copy())
    }
    pub fn back(&mut self, (at, score): &(u32, Box<dyn Score>)) {
        (self.at, self.now) = (*at, score.copy());
    }
    pub fn tick(&mut self, put: Put) {
        if self.ends && self.at == self.ticks {
            self.restart();
        }
        self.at += 1;
        self.now.tick(put);
    }
    pub fn later(&self) -> Option<&Later> {
        self.now.later()
    }
}
