//! Что вокруг документа: погода, громкость и Wi-Fi — для плиток в углу (`corner.rs`).
//!
//! Обо всём этом рассказывают службы ОС. Они запускаются и перезапускаются сами по себе, поэтому службы может и не быть: тогда нет и
//! её плитки. О переменах службы звука и Wi-Fi говорят сами, в порт `news`; сила сигнала меняется молча, и её мы спрашиваем раз в пять
//! секунд. Прогноз служба погоды обновляет раз в час — её спрашиваем раз в пять минут.
use core::time::Duration;
use os::{
    Call, Message, Port, PortId, Result, Service,
    abi::*,
    alloc::{string::String, vec},
    bytes_of_mut,
    weather::{Forecast, Weather},
};

/// Дольше ждать ответа нельзя: в это время программа не печатает.
const PATIENCE: Duration = Duration::from_millis(300);
const OFTEN: u64 = 5_000_000;
const RARELY: u64 = 300_000_000;
/// Служба погоды молчит дольше — её градусы уже не правда. Секунды.
const OLD: u32 = 3 * 3600;

/// Громкость того выхода, который человек слушает.
#[derive(Clone, Copy, PartialEq)]
pub struct Sound {
    pub volume: i32,
    pub muted: bool,
    pub ears: bool,
}
impl Sound {
    pub fn silent(&self) -> bool {
        self.muted || self.volume == 0
    }
}
#[derive(Clone, PartialEq)]
pub struct Wifi {
    /// `WIFI_OFF`…
    pub state: u32,
    pub signal: i32,
    pub name: String,
}

pub struct Around {
    news: Port,
    audio: Option<Service>,
    air: Option<Service>,
    /// Когда спросить снова: о звуке и сети, о погоде.
    next: (u64, u64),
    pub sound: Option<Sound>,
    pub wifi: Option<Wifi>,
    forecast: Forecast,
}
impl Around {
    pub fn new() -> Result<Around> {
        Ok(Around { news: Port::new()?, audio: None, air: None, next: (0, 0), sound: None, wifi: None, forecast: Forecast::default() })
    }
    /// Сообщение от одной из этих служб? Тогда на них пора взглянуть.
    pub fn hears(&mut self, from: PortId, message: &Message) -> bool {
        let mine = from == self.news.id();
        if mine {
            self.next.0 = 0;
            if matches!(message, Message::Gone(_)) {
                (self.audio, self.air) = (None, None); // чья именно служба ушла, не сказано: открываем обе заново
            }
        }
        mine
    }
    /// Спросить то, что пора.
    pub fn look(&mut self) {
        let now = os::clock_us();
        if now >= self.next.1 {
            self.next.1 = now + RARELY;
            self.forecast = Weather::open().and_then(|weather| weather.now()).unwrap_or_default();
        }
        if now < self.next.0 {
            return;
        }
        self.next.0 = now + OFTEN;
        let open = |name: &str, watch: u32| {
            let service = Service::open(name).ok()?;
            service.call(Call::new(watch).events_to(&self.news).timeout(PATIENCE)).ok()?;
            Some(service)
        };
        self.audio = self.audio.take().or_else(|| open("audio", AUDIO_WATCH));
        self.air = self.air.take().or_else(|| open("wifi", WIFI_WATCH));
        self.sound = self.audio.as_ref().and_then(|audio| heard(audio).ok()).flatten();
        self.wifi = self.air.as_ref().and_then(|air| network(air).ok());
    }
    /// Прогноз, если он ещё годится: `now` — время часов в секундах, без пояса.
    pub fn weather(&self, now: u32) -> Option<&weather_report> {
        self.forecast.report.as_ref().filter(|_| now <= self.forecast.when.saturating_add(OLD))
    }
}
fn heard(audio: &Service) -> Result<Option<Sound>> {
    let mut all = vec![audio_output::default(); 8];
    let size = audio.call(Call::new(AUDIO_OUTPUTS).receive(bytes_of_mut(&mut all)).timeout(PATIENCE))?.size;
    all.truncate(size / size_of::<audio_output>());
    let one = all.iter().find(|one| u32::from(one.flags) & AUDIO_HEARD != 0).or(all.first());
    Ok(one.map(|one| Sound { volume: one.volume.into(), muted: u32::from(one.flags) & AUDIO_MUTED != 0, ears: u32::from(one.kind) == AUDIO_HEADPHONES }))
}
fn network(air: &Service) -> Result<Wifi> {
    let mut name = [0; WIFI_NAME_SIZE as usize];
    let answer = air.call(Call::new(WIFI_STATE).receive(&mut name).timeout(PATIENCE))?;
    let end = name.iter().position(|&byte| byte == 0).unwrap_or(name.len());
    Ok(Wifi { state: answer.ret[0], signal: answer.ret[2] as i32, name: String::from_utf8_lossy(&name[..end]).into_owned() })
}
