//! Соседи оболочки, о которых рассказывают маленькие виджеты: язык ввода, звук и Bluetooth.
//!
//! Службы запускаются и перезапускаются сами по себе, поэтому связь с каждой открывается заново, как только прежняя перестала отвечать.
//! Нет службы — нет и виджета: он не занимает места.
use core::time::Duration;
use os::{
    Call, Message, Port, PortId, Result, Service,
    abi::*,
    alloc::{string::String, vec, vec::Vec},
    bytes_of_mut,
    input::{Devices, Layout},
    weather::{Forecast, Weather},
};

/// Дольше ждать нельзя: оболочка в это время не рисует.
const PATIENCE: Duration = Duration::from_millis(500);

#[derive(Default, Clone, PartialEq)]
pub struct Side {
    /// Метка языка ввода большими буквами: «RU». Пусто — выбирать не из чего: язык один.
    pub language: String,
    /// Язык ввода большими буквами — всегда, даже когда он один, — и что включено у клавиатуры (`INPUT_LIGHT_…`). Это
    /// показывают анкеты с паролем: набранное там скрыто точками.
    pub typing: String,
    pub locks: u32,
    pub sound: Option<Sound>,
    /// Сколько устройств Bluetooth на связи; `None` — он выключен.
    pub air: Option<u32>,
    /// Погода: что знает служба `weather`; `None` — службы нет. И названия служб погоды по номерам: от какой прогноз.
    pub weather: Option<Forecast>,
    pub sources: Vec<String>,
}
#[derive(Clone, PartialEq)]
pub struct Sound {
    pub name: String,
    pub volume: i32,
    pub muted: bool,
    pub ears: bool,
}

/// Связь со службой и порт, куда она пишет, что у неё что-то стало другим. Живут вместе: закрыли связь — закрыт и порт, и запоздалое
/// «служба ушла» от прежней связи новую уже не тронет.
struct Link<T> {
    service: T,
    port: Port,
}
impl<T> Link<T> {
    fn new(service: Result<T>, watch: impl FnOnce(&T, &Port) -> Result) -> Option<Link<T>> {
        let (service, port) = (service.ok()?, Port::new().ok()?);
        watch(&service, &port).ok()?;
        Some(Link { service, port })
    }
    fn open(name: &str, code: u32) -> Option<Link<Service>> {
        Link::new(Service::open(name), |service, port| service.call(Call::new(code).events_to(port).timeout(PATIENCE)).map(drop))
    }
}

#[derive(Default)]
pub struct Sides {
    input: Option<Link<Devices>>,
    audio: Option<Link<Service>>,
    air: Option<Link<Service>>,
    weather: Option<Link<Weather>>,
    /// Названия служб погоды: спрашиваем один раз, когда открываем связь.
    sources: Vec<String>,
}
impl Sides {
    /// Сообщение из порта `from` — от одной из этих служб? Тогда на неё пора взглянуть. Перезапустилась — связь откроется заново.
    pub fn hears(&mut self, from: PortId, message: &Message) -> bool {
        fn heard<T>(link: &mut Option<Link<T>>, from: PortId, gone: bool) -> bool {
            let mine = link.as_ref().is_some_and(|link| link.port.id() == from);
            if mine && gone {
                *link = None;
            }
            mine
        }
        let gone = matches!(message, Message::Gone(_));
        heard(&mut self.input, from, gone) || heard(&mut self.audio, from, gone) || heard(&mut self.air, from, gone) || heard(&mut self.weather, from, gone)
    }
    fn devices(&self) -> Option<&Devices> {
        self.input.as_ref().map(|link| &link.service)
    }
    pub fn look(&mut self) -> Side {
        if self.input.is_none() {
            self.input = Link::new(Devices::open(), Devices::watch);
        }
        if self.audio.is_none() {
            self.audio = Link::<Service>::open("audio", AUDIO_WATCH);
        }
        if self.air.is_none() {
            self.air = Link::<Service>::open("bluetooth", BLUETOOTH_WATCH);
        }
        if self.weather.is_none() {
            self.weather = Link::new(Weather::open(), Weather::watch);
            self.sources = self.weather.as_ref().map_or(Vec::new(), |link| link.service.sources().iter().map(|one| os::weather::text(&one.title)).collect());
        }
        let weather = self.weather.as_ref().map(|link| link.service.now());
        if matches!(weather, Some(Err(_))) {
            self.weather = None;
        }
        let language = self.devices().map(Devices::mark);
        if matches!(language, Some(Err(_))) {
            self.input = None;
        }
        let sound = self.audio.as_ref().map(|audio| outputs(&audio.service));
        if matches!(sound, Some(Err(_))) {
            self.audio = None;
        }
        let air = self.air.as_ref().map(|air| air.service.call(Call::new(BLUETOOTH_STATE).timeout(PATIENCE)));
        if matches!(air, Some(Err(_))) {
            self.air = None;
        }
        // Громкость — у того выхода, который человек слушает: музыка в наушниках, хотя весь остальной звук ОС идёт в ЦАП.
        let current = |all: &[audio_output]| all.iter().find(|one| u32::from(one.flags) & AUDIO_HEARD != 0).or(all.first()).map(heard);
        let typing = language.and_then(Result::ok).unwrap_or_default().to_uppercase();
        Side {
            language: if self.languages().len() > 1 { typing.clone() } else { String::new() },
            locks: self.devices().and_then(|input| input.locks().ok()).map_or(0, |(_, on)| on),
            typing,
            sound: sound.and_then(Result::ok).and_then(|all| current(&all)),
            air: air.and_then(Result::ok).filter(|state| state.ret[0] == BLUETOOTH_READY).map(|state| state.ret[2]),
            weather: weather.and_then(Result::ok),
            sources: self.sources.clone(),
        }
    }
    /// С кем-то связи нет: стоит попробовать ещё раз.
    pub fn alone(&self) -> bool {
        self.input.is_none() || self.audio.is_none() || self.air.is_none() || self.weather.is_none()
    }
    /// Спросить прогноз сейчас, не дожидаясь часа.
    pub fn refresh_weather(&self) {
        let _ = self.weather.as_ref().map(|link| link.service.refresh());
    }
    /// Языки, которые выбрал человек, в его порядке.
    pub fn languages(&self) -> Vec<Layout> {
        let mut all = self.devices().map(Devices::layouts).unwrap_or_default();
        all.retain(|layout| layout.place != 0);
        all.sort_by_key(|layout| layout.place);
        all
    }
    pub fn set_language(&self, number: u32) {
        let _ = self.devices().map(|input| input.set_language(number));
    }
    pub fn next_language(&self) {
        let _ = self.devices().map(Devices::next_language);
    }
    /// Громкость того, что сейчас играет, и «без звука»; `None` — оставить как есть. Ответ — сменилась ли.
    pub fn volume(&self, volume: Option<i32>, mute: Option<bool>) -> bool {
        let Some(audio) = &self.audio else { return false };
        let arg = [0, volume.map_or(AUDIO_SAME, |volume| volume.clamp(0, 100) as u32), mute.map_or(AUDIO_SAME, u32::from), 0];
        let done = audio.service.call(Call::new(AUDIO_VOLUME).args(arg).timeout(PATIENCE));
        done.inspect_err(|error| os::warn!("cannot change the volume: {error}")).is_ok()
    }
}
fn outputs(audio: &Service) -> Result<Vec<audio_output>> {
    let mut all = vec![audio_output::default(); 8];
    let size = audio.call(Call::new(AUDIO_OUTPUTS).receive(bytes_of_mut(&mut all)).timeout(PATIENCE))?.size;
    all.truncate(size / size_of::<audio_output>());
    Ok(all)
}
fn heard(output: &audio_output) -> Sound {
    let end = output.name.iter().position(|&byte| byte == 0).unwrap_or(output.name.len());
    Sound {
        name: String::from_utf8_lossy(&output.name[..end]).into_owned(),
        volume: output.volume.into(),
        muted: u32::from(output.flags) & AUDIO_MUTED != 0,
        ears: u32::from(output.kind) == AUDIO_HEADPHONES,
    }
}
