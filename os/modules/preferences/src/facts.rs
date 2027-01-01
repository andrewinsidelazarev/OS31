//! Что сейчас на самом деле: какие устройства подключены, какие сети слышно, сколько места на дисках.
//!
//! Спрашивают об этом службы, а отвечают они не всегда быстро, поэтому вопросы задаёт отдельный поток. Он приносит новость — маленькую
//! функцию, которая вписывает узнанное сюда. Спрашиваем только то, что показывает открытая вкладка.
use crate::{places::volumes, tabs, work::Done};
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use os::{
    Call, Error, Result, Service,
    abi::*,
    alloc::{boxed::Box, format, string::String, vec, vec::Vec},
    bytes_of_mut,
    files::{Files, Volume},
    input::{Device, Devices, Layout},
    net::{Net, Talk},
    passport::Passport,
    settings::Setting,
    time::{Clock, Now},
};

/// Что изменить в `Facts`.
pub type News = Box<dyn FnOnce(&mut Facts) + Send>;

/// Системный кэш на одном из дисков, где ему можно лежать.
#[derive(Clone, PartialEq)]
pub struct Cache {
    pub disk: String,
    pub folder: String,
    pub kbytes: u32,
    /// Сколько в нём копий приложений.
    pub count: u32,
    /// Кэш живёт здесь.
    pub home: bool,
    /// Диск выбран, но сейчас его нет.
    pub away: bool,
    /// Сколько копий ещё переносится сюда.
    pub moving: u32,
}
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
    pub icon: os::icons::Icon,
    pub kbytes: u32,
    pub seconds: u32,
}

/// Программа, которой нужна сеть.
pub struct Walker {
    /// Имя модуля: по нему её знает служба `net`.
    pub program: String,
    pub papers: Passport,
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
    /// Погода: что сейчас знает служба и из каких служб погоды выбирать — значение настройки и название.
    pub weather: Option<os::weather::Forecast>,
    pub sources: Vec<(String, String)>,
    pub wifi: Option<Wifi>,
    /// Слышные сети; `None` — ещё не слушали.
    pub heard: Option<Vec<wifi_network>>,
    pub links: Vec<net_info>,
    /// Программы, которым нужна сеть, и кто в ней сейчас.
    pub walkers: Vec<Walker>,
    pub talks: Vec<Talk>,
    pub shares: [Share; 2],
    pub air: Option<Air>,
    /// Диски и сколько на них КБ: всего и свободно.
    pub volumes: Vec<(Volume, Option<(u32, u32)>)>,
    /// Диски, где может лежать системный кэш.
    pub cache: Option<Vec<Cache>>,
    pub running: Vec<Running>,
    pub consents: Vec<programs_consent>,
    pub certificates: Vec<tls_certificate>,
    /// Какое ядро в Tang: `UPDATE_TANG_UNKNOWN`…
    pub tang: u32,
    /// Приём с компьютеров домашней сети: включён ли и код.
    pub lan: Option<(bool, String)>,
    pub update: Option<Box<update_state>>,
    /// Что ответил сервер обновлений: новее ли там, версия, что нового.
    /// Что на сервере: новее ли нашего (так считает служба), версия, номер сборки и что нового.
    pub offer: Option<(bool, String, u32, String)>,
    pub modules: Vec<os_module_info>,
    pub memory: Option<os_memory_info>,
    /// Диск самой ОС на flash-памяти: его размер и сколько на нём свободно, КБ.
    pub flash: Option<(u32, u32)>,
    /// Температура самой микросхемы, °C.
    pub heat: Option<i32>,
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
        tabs::NETWORK => network(whole, &news),
        tabs::DISKS => {
            let Ok(files) = Files::open() else { return };
            let space = |volume: &Volume| files.space(&(String::from("/") + &volume.name)).ok();
            let volumes: Vec<_> = volumes(&files).into_iter().map(|volume| (space(&volume), volume)).map(|(space, volume)| (volume, space)).collect();
            // Вставили или вынули диск — у кэша другой выбор: строка «Где хранить» появится или уйдёт сама.
            let ready = |(volume, _): &&(Volume, _)| volume.state == FILES_VOLUME_READY;
            let ready = volumes
                .iter()
                .filter(ready)
                .fold(0u32, |sum, (volume, _)| volume.name.bytes().fold(sum.wrapping_add(1), |sum, byte| sum.wrapping_mul(31).wrapping_add(byte.into())));
            let changed = DISKS.swap(ready, Ordering::Relaxed) != ready;
            news(Box::new(move |f| f.volumes = volumes));
            if whole || changed || MOVING.load(Ordering::Relaxed) {
                news(cache());
            }
        }
        tabs::APPS => {
            let Ok(programs) = Service::open("programs") else { return };
            let running = running(&programs);
            news(Box::new(move |f| f.running = running));
            // Не прочлось — остаётся то, что показывали: пустой список сказал бы, что человек никому ничего не разрешал.
            match programs.all::<programs_consent>(PROGRAMS_ALLOWED) {
                Ok(consents) => news(Box::new(move |f| f.consents = consents)),
                Err(why) => os::warn!("the permissions were not read: {why}"),
            }
        }
        tabs::TRUST => {
            let lan = lan(UPDATE_LAN_SHOW).ok();
            news(Box::new(move |f| f.lan = lan));
            if whole {
                // Не прочлось — остаётся то, что показывали: пустой список сказал бы, что своих сертификатов у человека нет.
                match Service::open("tls").and_then(|tls| tls.all::<tls_certificate>(TLS_LIST)) {
                    Ok(certificates) => news(Box::new(move |f| f.certificates = certificates)),
                    Err(why) => os::warn!("the certificates were not read: {why}"),
                }
            }
        }
        tabs::UPDATE => {
            let state = Service::open("update").and_then(|update| update.read::<update_state>(Call::new(UPDATE_STATE))).ok().map(Box::new);
            let tang = Service::open("update").and_then(|update| update.call(Call::new(UPDATE_TANG))).map(|answer| answer.ret[0]);
            news(Box::new(move |f| (f.update, f.tang) = (state, tang.unwrap_or(f.tang)))); // служба занята — в Tang то же, что было
        }
        tabs::ABOUT => {
            let state = Service::open("update").and_then(|update| update.read::<update_state>(Call::new(UPDATE_STATE))).ok().map(Box::new);
            let (modules, memory) = ((0..).map_while(os::module).collect(), os::memory().ok());
            // Свободная flash-память — это свободное место на диске самой ОС (`/sys`).
            let flash = Files::open().and_then(|files| files.space("/sys")).ok();
            let heat = Service::open("thermometer").and_then(|sensor| sensor.call(Call::new(THERMOMETER_READ))).ok();
            let heat = heat.map(|answer| (answer.ret[0].cast_signed() + 5).div_euclid(10)); // датчик отвечает десятыми долями
            news(Box::new(move |f| (f.update, f.modules, f.memory, f.flash, f.heat) = (state, modules, memory, flash, heat)));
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
    if let Ok(weather) = os::weather::Weather::open() {
        let forecast = weather.now().ok();
        news(Box::new(move |f| f.weather = forecast));
        if whole {
            let sources: Vec<_> = weather.sources().iter().map(|one| (word(&one.key), word(&one.title))).collect();
            news(Box::new(move |f| f.sources = sources));
        }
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
fn network(whole: bool, news: &dyn Fn(News)) {
    let links = Service::open("net").and_then(|net| net.all::<net_info>(NET_INFO)).unwrap_or_default();
    news(Box::new(move |f| f.links = links));
    let wifi = wifi().ok();
    news(Box::new(move |f| f.wifi = wifi));
    let shares = ["share.smb", "share.ftp"].map(|name| share(name).unwrap_or_default());
    news(Box::new(move |f| f.shares = shares));
    let talks = Net::open().and_then(|net| net.talks()).unwrap_or_default();
    // Порядок строк выбираем один раз, когда вкладку открыли: иначе список прыгал бы под рукой.
    let walkers = whole.then(|| walkers(&talks));
    news(Box::new(move |f| {
        f.talks = talks;
        if let Some(walkers) = walkers {
            f.walkers = walkers;
        }
    }));
}
/// Кому нужна сеть: приложения самой ОС и программы с дисков, которым её разрешили. Кто в сети сейчас — раньше.
fn walkers(talks: &[Talk]) -> Vec<Walker> {
    const OWN: &str = "/sys/SYSTEM31/APPS";
    let Ok(programs) = Service::open("programs") else { return Vec::new() };
    let wants = |rights: &[u8]| word(rights).split_whitespace().any(|right| right == "net");
    let own = Files::open().and_then(|files| files.list(OWN)).unwrap_or_default().into_iter().filter(|(name, info)| info.folder && name.ends_with(".app"));
    let own = own.filter_map(|(name, _)| {
        let path = format!("{OWN}/{name}");
        let about = programs.read::<programs_about>(Call::new(PROGRAMS_ABOUT).send(path.as_bytes())).ok()?;
        wants(&about.rights).then(|| Walker { program: word(&about.name), papers: Passport::of(&programs, &path).unwrap_or_default() })
    });
    // Где лежит программа с диска, помнит «Пуск»: в его настройке — путь, группа и отпечаток.
    let links = os::settings::Settings::open().and_then(|settings| settings.list("shell.app.")).unwrap_or_default();
    let place = |mark: &[u8; 32]| {
        let mark: String = mark.iter().map(|byte| format!("{byte:02x}")).collect();
        links.iter().map(|link| link.value.split('\n')).find_map(|mut lines| lines.next().filter(|_| lines.nth(1) == Some(&mark)).map(String::from))
    };
    let allowed = programs.all::<programs_consent>(PROGRAMS_ALLOWED).unwrap_or_default().into_iter().filter(|one| wants(&one.rights));
    let allowed = allowed.map(|one| {
        let papers = place(&one.mark).and_then(|path| Passport::of(&programs, &path).ok()).unwrap_or_default();
        Walker { program: word(&one.name), papers }
    });
    let mut all: Vec<Walker> = Vec::new();
    for one in own.chain(allowed) {
        // Разрешение дано каждой версии программы отдельно, а правило у них общее.
        match all.iter_mut().find(|known| known.program == one.program) {
            Some(known) if known.papers == Passport::default() => known.papers = one.papers,
            Some(_) => {}
            None => all.push(one),
        }
    }
    all.sort_by_key(|one| !talks.iter().any(|talk| talk.client == one.program && talk.with().is_some()));
    all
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
/// Копии переносятся на другой диск: пока это так, сведения о кэше меняются сами.
static MOVING: AtomicBool = AtomicBool::new(false);
/// Какие диски были на месте, когда спрашивали в прошлый раз: число, сложенное из их имён.
static DISKS: AtomicU32 = AtomicU32::new(0);

/// Где системный кэш и сколько занимает.
pub fn cache() -> News {
    let homes = Service::open("programs").map_or(Vec::new(), |programs| {
        let home = |number| {
            let mut path = [0; 256];
            let answer = programs.call(Call::new(PROGRAMS_CACHE).args([number, 0, 0, 0]).receive(&mut path)).ok()?;
            let path = word(&path[..answer.size]);
            let (disk, folder) = path.trim_start_matches('/').split_once('/')?;
            let [kbytes, count, marks, moving] = answer.ret;
            let (home, away) = (marks & PROGRAMS_CACHE_HOME != 0, marks & PROGRAMS_CACHE_AWAY != 0);
            Some(Cache { disk: disk.into(), folder: folder.into(), kbytes, count, home, away, moving })
        };
        (0..).map_while(home).collect::<Vec<_>>()
    });
    MOVING.store(homes.iter().any(|one| one.moving > 0), Ordering::Relaxed);
    Box::new(move |f| f.cache = Some(homes))
}
fn running(programs: &Service) -> Vec<Running> {
    let (mut found, mut after) = (Vec::new(), 0);
    while let Ok(one) = programs.read::<programs_running>(Call::new(PROGRAMS_LIST).args([after, 0, 0, 0])) {
        after = one.number;
        let icon = Passport::of(programs, &word(&one.app)).unwrap_or_default().icon();
        found.push(Running { number: one.number, name: word(&one.name), icon, kbytes: one.kbytes, seconds: one.seconds });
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
