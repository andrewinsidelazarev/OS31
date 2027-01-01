//! Куда проигрыватель отдаёт прочитанное: в поток службы звука ОС или на звуковую карту Evo.
//!
//! Песня приходит в одном из двух видов (`abi/music.h`): отсчётами или записями в регистры микросхем. Отсчёты играет служба `audio`, записи —
//! служба `evo.sound`. Договоры у служб разные, а проигрывателю нужно одно и то же: отдать кусок, замолчать, встать на паузу, узнать, что
//! уже прозвучало. Это и есть [`Sink`].
//!
//! МЕСТО. У потока звука счёт идёт в кадрах, у карты — в миллисекундах: столько таких единиц отдано и столько прозвучало. Сколько их в
//! секунде, говорит [`Sink::rate`].
use super::About;
use crate::{Call, Error, Port, Result, Service, abi::*, bytes_of};
use alloc::sync::Arc;

/// Запас звука в службе, мс: столько диск может молчать, и песня не прервётся.
pub const RESERVE: u32 = 1500;

pub enum Sink {
    Sound(Stream),
    Card(Card),
}
/// Что прозвучало. `over` — всё отданное до конца.
pub struct Heard {
    pub units: u64,
    pub over: bool,
}

/// Поток службы `audio`.
pub struct Stream {
    audio: Arc<Service>,
    number: u32,
    rate: u32,
    sample: u32,
    /// Байтов в кадре.
    frame: usize,
    given: u64,
    /// Чья громкость сейчас меряется: песня и её номер в файле.
    song: Option<(u32, u32)>,
}
impl Stream {
    /// `title` — как поток назван в списке громкостей; в порт `moved` служба скажет, что звук перешёл на другой выход.
    pub fn open(audio: &Arc<Service>, about: &About, title: &str, moved: &Port) -> Result<Stream> {
        let call = Call::new(AUDIO_OPEN).args([about.rate, about.sample, RESERVE, 0]).send(title.as_bytes()).events_to(moved);
        let number = audio.call(call)?.ret[0];
        let one = if about.sample & 0xFF == AUDIO_S16 { 2 } else { 4 };
        let frame = if about.sample & AUDIO_MONO != 0 { one } else { one * 2 };
        Ok(Stream { audio: audio.clone(), number, rate: about.rate, sample: about.sample, frame, given: 0, song: None })
    }
    fn ask(&self, code: u32, second: u32) -> Result<[u32; 4]> {
        self.audio.call(Call::new(code).args([self.number, second, 0, 0])).map(|answer| answer.ret)
    }
    pub fn level(&self, level: u32) -> Result {
        self.ask(AUDIO_LEVEL, level).map(drop)
    }
    /// Нормализатор: сводить громкость песен к одной.
    pub fn even(&self, on: bool) {
        let _ = self.ask(AUDIO_EVEN, on.into());
    }
    /// Дальше пойдёт эта песня — та же, что была, или другая. `ready` — её громкость уже подобрал модуль формата.
    pub fn song(&mut self, on: bool, song: (u32, u32), ready: bool) {
        let flags = if self.song.replace(song) == Some(song) { 0 } else { AUDIO_EVEN_SONG | if ready { AUDIO_EVEN_READY } else { 0 } };
        let _ = self.audio.call(Call::new(AUDIO_EVEN).args([self.number, on.into(), flags, 0]));
    }
    /// Играть на этот выход; 0 — туда же, куда весь звук ОС. Такого выхода уже может не быть — тогда играем со всеми.
    pub fn route(&self, output: u32) {
        let _ = self.ask(AUDIO_DIRECT, output);
    }
}
impl Drop for Stream {
    fn drop(&mut self) {
        let _ = self.ask(AUDIO_CLOSE, 0);
    }
}

/// Звуковая карта Evo.
pub struct Card {
    service: Service,
    /// Единиц времени в секунде.
    rate: u32,
    /// Сколько единиц времени уже отдано.
    given: u64,
    /// Записи уже есть, и играть их велено: пустой буфер Evo играть не просим.
    loaded: bool,
    started: bool,
    paused: bool,
    /// Служба знает, что песня кончилась.
    ended: bool,
    /// Ещё грузится: General Sound получила не весь файл, и песня пока не звучит.
    loading: bool,
}
impl Card {
    /// Прежний звук карт смолкает, микросхемы сброшены.
    pub fn open(about: &About, level: u32) -> Result<Card> {
        let service = Service::open("evo.sound")?;
        let rate = about.rate.max(1);
        service.call(Call::new(SOUND_OPEN).args([about.cards, rate, about.step, 0]))?;
        let card = Card { service, rate, given: 0, loaded: false, started: false, paused: false, ended: false, loading: about.module() };
        card.level(level)?;
        Ok(card)
    }
    fn tell(&self, code: u32) -> Result {
        self.service.call(Call::new(code)).map(drop)
    }
    fn level(&self, level: u32) -> Result {
        self.service.call(Call::new(SOUND_LEVEL).args([level, 0, 0, 0])).map(drop)
    }
    /// Отдать записи. Ответ — сколько взято.
    fn put(&self, items: &[u8]) -> Result<usize> {
        Ok(self.service.call(Call::new(SOUND_PUT).args([1, 0, 0, 0]).send(items))?.ret[0] as usize)
    }
    fn start(&mut self) -> Result {
        if self.loaded && !self.paused && !self.started {
            self.tell(SOUND_PLAY)?;
            self.started = true;
        }
        Ok(())
    }
}
impl Drop for Card {
    fn drop(&mut self) {
        let _ = self.tell(SOUND_CLOSE);
    }
}

impl Sink {
    /// Единиц места в секунде.
    pub fn rate(&self) -> u32 {
        match self {
            Sink::Sound(stream) => stream.rate,
            Sink::Card(_) => 1000,
        }
    }
    /// Можно ли эту песню пустить следом за прежней, без перерыва. На карте нельзя: у каждой песни свой счёт времени и чистые микросхемы.
    pub fn suits(&self, about: &About) -> bool {
        matches!(self, Sink::Sound(stream) if (stream.rate, stream.sample) == (about.rate, about.sample))
    }
    /// Карта ещё принимает файл.
    pub fn loading(&self) -> bool {
        matches!(self, Sink::Card(card) if card.loading)
    }
    pub fn level(&self, level: u32) -> Result {
        match self {
            Sink::Sound(stream) => stream.level(level),
            Sink::Card(card) => card.level(level),
        }
    }
    /// Сколько уже отдано.
    pub fn given(&self) -> u64 {
        match self {
            Sink::Sound(stream) => stream.given,
            Sink::Card(card) => card.given * 1000 / u64::from(card.rate),
        }
    }
    /// Отдать сколько возьмут. Ответ — сколько байтов взято.
    pub fn write(&mut self, piece: &[u8]) -> Result<usize> {
        match self {
            Sink::Sound(stream) => {
                let frames = stream.audio.call(Call::new(AUDIO_WRITE).args([stream.number, AUDIO_NOW, 0, 0]).send(piece))?.ret[0];
                stream.given += u64::from(frames);
                Ok(frames as usize * stream.frame)
            }
            Sink::Card(card) => {
                const ONE: usize = size_of::<sound_item>();
                let taken = card.put(piece)?.min(piece.len() / ONE);
                for item in piece[..taken * ONE].chunks_exact(ONE) {
                    match item[0].into() {
                        SOUND_WAIT => card.given += u64::from(u32::from_le_bytes([item[1], item[2], item[3], 0])),
                        SOUND_GS_PLAY => card.loading = false,
                        _ => {}
                    }
                }
                card.loaded |= taken > 0;
                card.start()?;
                Ok(taken * ONE)
            }
        }
    }
    /// Песня отдана вся. `false` — сказать об этом пока не вышло: места нет.
    pub fn finish(&mut self) -> Result<bool> {
        let Sink::Card(card) = self else { return Ok(true) };
        if !card.ended {
            card.ended = card.put(bytes_of(&[sound_item { chip: SOUND_END as u8, ..Default::default() }]))? > 0;
            card.loaded |= card.ended;
            card.start()?;
        }
        Ok(card.ended)
    }
    pub fn heard(&self) -> Result<Heard> {
        match self {
            Sink::Sound(stream) => {
                let [low, high, ..] = stream.ask(AUDIO_STATE, 0)?;
                let units = u64::from(high) << 32 | u64::from(low);
                Ok(Heard { units, over: units >= stream.given })
            }
            Sink::Card(card) => {
                let [state, place, ..] = card.service.call(Call::new(SOUND_STATE))?.ret;
                match state & 0xFFFF {
                    SOUND_IS_FINISHED => Ok(Heard { units: self.given(), over: true }),
                    SOUND_IS_PLAYING | SOUND_IS_PAUSED => Ok(Heard { units: place.into(), over: false }),
                    _ => Err(Error::IO), // Evo сбросили, выключили или отдали другой программе
                }
            }
        }
    }
    pub fn pause(&mut self, paused: bool) -> Result {
        match self {
            Sink::Sound(stream) => stream.ask(AUDIO_PAUSE, paused.into()).map(drop),
            Sink::Card(card) => {
                card.paused = paused;
                if paused && card.started {
                    card.started = false;
                    return card.tell(SOUND_PAUSE);
                }
                card.start()
            }
        }
    }
    /// Замолчать и забыть всё отданное. Карта, которая не получила файл целиком, так не умеет: её открывают заново.
    pub fn flush(&mut self) -> Result {
        match self {
            Sink::Sound(stream) => {
                stream.given = 0;
                stream.ask(AUDIO_FLUSH, 0).map(drop)
            }
            Sink::Card(card) => {
                (card.given, card.loaded, card.started, card.ended) = (0, false, false, false);
                card.tell(SOUND_FLUSH)
            }
        }
    }
}
