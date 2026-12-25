//! Что сейчас на самом деле: какие устройства подключены, какие сети слышно, сколько места на дисках.
//!
//! Спрашивают об этом службы, а отвечают они не всегда быстро, поэтому вопросы задаёт отдельный поток. Он приносит новость — маленькую
//! функцию, которая вписывает узнанное сюда. Спрашиваем только то, что показывает открытая вкладка.
use crate::{places::volumes, tabs, work::Done};
use os::{
    Call, Error, Result, Service,
    abi::*,
    alloc::{boxed::Box, format, string::String, vec, vec::Vec},
    bytes_of_mut,
    files::{Files, Volume},
    input::{Device, Devices, Layout},
    settings::Setting,
    time::{Clock, Now},
};

/// Что изменить в `Facts`.
pub type News = Box<dyn FnOnce(&mut Facts) + Send>;

/// Город: имя, сколько минут от Гринвича там сейчас, переводят ли стрелки.
#[derive(Clone, PartialEq)]
pub struct City {
    pub name: String,
    pub zone: i32,
    pub summer: bool,
}
#[derive(Clone, Default, PartialEq)]
pub struct Wifi {
    pub state: u32,
    pub why: u32,
    pub signal: i32,
    pub channel: u32,
    pub name: String,
    pub known: Vec<String>,
}
#[derive(Clone, Default, PartialEq)]
pub struct Share {
    pub state: u32,
    pub guests: Vec<[u32; 3]>,
}
pub struct Air {
    pub state: u32,
    pub marks: u32,
    pub question: bluetooth_state,
    pub devices: Vec<bluetooth_device>,
}
pub struct Running {
    pub number: u32,
    pub name: String,
    pub kbytes: u32,
    pub seconds: u32,
}

#[derive(Default)]
pub struct Facts {
    pub settings: Vec<Setting>,
    pub outputs: Vec<audio_output>,
    pub streams: Vec<audio_stream>,
    pub devices: Vec<Device>,
    pub layouts: Vec<Layout>,
    pub cities: Vec<City>,
    pub now: Option<Now>,
    /// Время из интернета: состояние, когда сверяли, сервер.
    pub internet: (u32, u32, String),
    pub wifi: Option<Wifi>,
    /// Слышные сети; `None` — ещё не слушали.
    pub heard: Option<Vec<wifi_network>>,
    pub links: Vec<net_info>,
    pub shares: [Share; 2],
    pub air: Option<Air>,
    /// Диски и сколько на них КБ: всего и свободно.
    pub volumes: Vec<(Volume, Option<(u32, u32)>)>,
    pub running: Vec<Running>,
    pub consents: Vec<programs_consent>,
    pub certificates: Vec<tls_certificate>,
    /// Приём с компьютеров домашней сети: включён ли и код.
    pub lan: Option<(bool, String)>,
    pub update: Option<Box<update_state>>,
    /// Что ответил сервер обновлений: новее ли там, версия, что нового.
    pub offer: Option<(bool, String, String)>,
    pub modules: Vec<os_module_info>,
    pub memory: Option<os_memory_info>,
    pub journal: String,
    /// Какие дела сейчас делаются: их ключи.
    pub busy: Vec<&'static str>,
}
impl Facts {
    /// Настройка; нет её — пустая строка.
    pub fn get(&self, key: &str) -> &str {
        self.settings.iter().find(|one| one.key == key).map_or("", |one| &one.value)
    }
    pub fn has(&self, key: &str) -> bool {
        self.settings.iter().any(|one| one.key == key)
    }
}

pub fn word(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|&byte| byte == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}
/// Структуры подряд, сколько есть: служба отдаёт сразу все.
fn list<T: os::Plain + Default>(service: &Service, code: u32, most: usize) -> Result<Vec<T>> {
    let mut list = vec![T::default(); most];
    let size = service.call(Call::new(code).receive(bytes_of_mut(&mut list)))?.size;
    list.truncate(size / size_of::<T>());
    Ok(list)
}

/// Узнать, что нужно этой вкладке. Не `whole` — только то, что меняется само по себе: перечитывать каждые две секунды полторы сотни
/// сертификатов незачем.
/// Службы, которой нет, нет и в ответе: вкладка скажет об этом словами.
pub fn look(tab: usize, whole: bool, tell: &dyn Fn(Done)) {
    let news = |news: News| tell(Done::News(news));
    match tab {
        tabs::SOUND => {
            let audio = Service::open("audio");
            let outputs = audio.as_ref().map_or(Vec::new(), |audio| list(audio, AUDIO_OUTPUTS, 8).unwrap_or_default());
            let streams = audio.as_ref().map_or(Vec::new(), |audio| list(audio, AUDIO_STREAMS, 32).unwrap_or_default());
            news(Box::new(move |f| (f.outputs, f.streams) = (outputs, streams)));
        }
        tabs::LANGUAGE | tabs::MOUSE => {
            let Ok(input) = Devices::open() else { return };
            let (devices, layouts) = (input.list().collect(), input.layouts());
            news(Box::new(move |f| (f.devices, f.layouts) = (devices, layouts)));
        }
        tabs::TIME => time(whole, &news),
        tabs::BLUETOOTH => {
            let air = air().ok();
            news(Box::new(move |f| f.air = air));
        }
        tabs::NETWORK => network(&news),
        tabs::DISKS => {
            let Ok(files) = Files::open() else { return };
            let space = |volume: &Volume| files.space(&(String::from("/") + &volume.name)).ok();
            let volumes = volumes(&files).into_iter().map(|volume| (space(&volume), volume)).map(|(space, volume)| (volume, space)).collect();
            news(Box::new(move |f| f.volumes = volumes));
        }
        tabs::APPS => {
            let Ok(programs) = Service::open("programs") else { return };
            let (running, consents) = (running(&programs), programs.all::<programs_consent>(PROGRAMS_ALLOWED).unwrap_or_default());
            news(Box::new(move |f| (f.running, f.consents) = (running, consents)));
        }
        tabs::TRUST => {
            let lan = lan(UPDATE_LAN_SHOW).ok();
            news(Box::new(move |f| f.lan = lan));
            if whole {
                let certificates = Service::open("tls").and_then(|tls| tls.all::<tls_certificate>(TLS_LIST)).unwrap_or_default();
                news(Box::new(move |f| f.certificates = certificates));
            }
        }
        tabs::UPDATE => {
            let state = Service::open("update").and_then(|update| update.read::<update_state>(Call::new(UPDATE_STATE))).ok().map(Box::new);
            news(Box::new(move |f| f.update = state));
        }
        tabs::ABOUT => {
            let state = Service::open("update").and_then(|update| update.read::<update_state>(Call::new(UPDATE_STATE))).ok().map(Box::new);
            let (modules, memory) = ((0..).map_while(os::module).collect(), os::memory().ok());
            news(Box::new(move |f| (f.update, f.modules, f.memory) = (state, modules, memory)));
            if whole {
                let journal = journal().unwrap_or_default();
                news(Box::new(move |f| f.journal = journal));
            }
        }
        _ => {}
    }
}

fn time(whole: bool, news: &dyn Fn(News)) {
    let now = Clock::open().ok().and_then(|clock| clock.now());
    news(Box::new(move |f| f.now = now));
    if whole {
        let cities = cities().unwrap_or_default();
        news(Box::new(move |f| f.cities = cities));
    }
    let mut server = [0; 128];
    let state = Service::open("nettime").and_then(|service| service.call(Call::new(NETTIME_STATE).receive(&mut server)));
    if let Ok(answer) = state {
        let internet = (answer.ret[0], answer.ret[1], word(&server[..answer.size]));
        news(Box::new(move |f| f.internet = internet));
    }
}
fn cities() -> Result<Vec<City>> {
    let clock = Service::open("clock")?;
    let mut cities = Vec::new();
    loop {
        let mut name = [0; 40];
        match clock.call(Call::new(CLOCK_PLACE).args([cities.len() as u32, 0, 0, 0]).receive(&mut name)) {
            Ok(answer) => cities.push(City { name: word(&name[..answer.size]), zone: answer.ret[0] as i32, summer: answer.ret[1] != 0 }),
            Err(Error::NOT_FOUND) => return Ok(cities),
            Err(error) => return Err(error),
        }
    }
}
fn network(news: &dyn Fn(News)) {
    let links = Service::open("net").and_then(|net| net.all::<net_info>(NET_INFO)).unwrap_or_default();
    news(Box::new(move |f| f.links = links));
    let wifi = wifi().ok();
    news(Box::new(move |f| f.wifi = wifi));
    let shares = ["share.smb", "share.ftp"].map(|name| share(name).unwrap_or_default());
    news(Box::new(move |f| f.shares = shares));
}
fn wifi() -> Result<Wifi> {
    let service = Service::open("wifi")?;
    let mut name = [0; WIFI_NAME_SIZE as usize];
    let answer = service.call(Call::new(WIFI_STATE).receive(&mut name))?;
    let [state, why, signal, channel] = answer.ret;
    let known = (0..).map_while(|number| {
        let mut name = [0; WIFI_NAME_SIZE as usize];
        let answer = service.call(Call::new(WIFI_KNOWN).args([number, 0, 0, 0]).receive(&mut name)).ok()?;
        Some(word(&name[..answer.size]))
    });
    Ok(Wifi { state, why, signal: signal as i32, channel, known: known.collect(), name: word(&name[..answer.size]) })
}
fn share(name: &str) -> Result<Share> {
    let service = Service::open(name)?;
    let state = service.call(Call::new(SHARE_STATE))?.ret[0];
    let guest = |number| service.call(Call::new(SHARE_GUEST).args([number, 0, 0, 0])).ok().map(|answer| [answer.ret[0], answer.ret[1], answer.ret[2]]);
    Ok(Share { state, guests: (0..).map_while(guest).collect() })
}
fn air() -> Result<Air> {
    let service = Service::open("bluetooth")?;
    let mut question = [bluetooth_state::default()];
    let answer = service.call(Call::new(BLUETOOTH_STATE).receive(bytes_of_mut(&mut question)))?;
    let devices = list(&service, BLUETOOTH_DEVICES, 64)?;
    let [question] = question;
    Ok(Air { state: answer.ret[0], marks: answer.ret[1], question, devices })
}
fn running(programs: &Service) -> Vec<Running> {
    let (mut found, mut after) = (Vec::new(), 0);
    while let Ok(one) = programs.read::<programs_running>(Call::new(PROGRAMS_LIST).args([after, 0, 0, 0])) {
        after = one.number;
        found.push(Running { number: one.number, name: word(&one.name), kbytes: one.kbytes, seconds: one.seconds });
    }
    found
}
/// Приём обновлений и консоли с компьютеров домашней сети.
pub fn lan(order: u32) -> Result<(bool, String)> {
    let mut code = [0; 64];
    let answer = Service::open("update")?.call(Call::new(UPDATE_LAN).args([order, 0, 0, 0]).receive(&mut code))?;
    Ok((answer.ret[0] != 0, word(&code[..answer.size])))
}
/// Последние строки журнала.
fn journal() -> Result<String> {
    let service = Service::open("journal")?;
    let (mut at, mut text) = (0, Vec::new());
    loop {
        let mut part = vec![0; 4096];
        let answer = service.call(Call::new(JOURNAL_READ).args([at, 0, 0, 0]).receive(&mut part))?;
        if answer.size == 0 {
            break;
        }
        at = answer.ret[0];
        text.extend_from_slice(&part[..answer.size]);
    }
    let text = String::from_utf8_lossy(&text);
    let lines: Vec<&str> = text.lines().collect();
    Ok(lines[lines.len().saturating_sub(40)..].join("\n"))
}

/// Адрес числами через точку.
pub fn dotted(address: [u8; 4]) -> String {
    format!("{}.{}.{}.{}", address[0], address[1], address[2], address[3])
}
