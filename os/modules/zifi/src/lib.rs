//! Служба zifi: если ОС сменила настройку, которая есть и в `zifi.ini` на карте Evo, она записывает её и туда. Этот файл читают
//! прошивка ESP32-S3 и программы Evo. Сама ОС его не читает и не создаёт: нет файла — нет и дела.
//!
//! Таких настроек три: сеть Wi-Fi, в которую вошли; пояс выбранного города вместе с летним временем; прокси HTTP. Чем их сменили —
//! «Настройками», виджетом или консолью, — службе всё равно: она слушает сами службы.
//!
//! Записывается только перемена. Поэтому служба помнит, каким было каждое из трёх, когда о нём позаботились в последний раз, —
//! тайная настройка `zifi.done`. Впервые увиденное переменой не считается. Карты нет или запись на неё выключена — перемена ждёт.
#![no_std]

mod ini;
#[path = "../../common/sha256.rs"]
mod sha256;

use core::time::Duration;
use ini::{Ini, Refusal};
use os::{
    Call, Error, FOREVER, Message, Port, Result, Service,
    abi::*,
    alloc::{format, string::String, string::ToString, vec, vec::Vec},
    files::Files,
    info,
    settings::{News, Settings},
    time::Clock,
    warn, wipe,
};

os::program!(main);

const VOLUME: &str = "evo";
const PATH: &str = "/evo/zifi/zifi.ini";
const DONE: &str = "zifi.done";
/// Прокси, порт которого не назван (так же решает служба net).
const PROXY_PORT: &str = "3128";
/// Пояс прошивка S3 понимает только в целых часах и не больше этого.
const HOURS: i32 = 14;
/// Перемены часто идут подряд: столько тишины ждём, прежде чем писать.
const QUIET: Duration = Duration::from_secs(1);
/// Как часто пробовать снова, пока карты нет.
const RETRY: core::ops::RangeInclusive<u64> = 5..=60;

/// Почему сейчас не записать: подождать.
struct Later;

/// Строка файла: имена ключа, значение (`None` — ключ не нужен) и число ли это.
type Line = (&'static [&'static str], Option<String>, bool);

/// То, за чем следим: как оно зовётся в журнале и в `zifi.done`, его след — по нему видно перемену — и что писать в файл.
struct State {
    name: &'static str,
    mark: String,
    lines: Result<Vec<Line>, Refusal>,
}
impl Drop for State {
    fn drop(&mut self) {
        for (_, value, _) in self.lines.iter_mut().flatten() {
            wipe(unsafe { value.as_mut().map_or(&mut [], |value| value.as_bytes_mut()) }); // среди них пароль Wi-Fi
        }
    }
}

struct Zifi {
    settings: Settings,
    files: Files,
    wifi: Option<Service>,
    clock: Option<Clock>,
    /// Следы, о которых уже позаботились: имя и след.
    done: Vec<(String, String)>,
    /// О каждой беде — одна строка в журнале.
    said: String,
}

impl Zifi {
    fn text(&self, key: &str) -> String {
        self.settings.get(key).unwrap_or_default()
    }
    /// Сеть, в которой мы. `None` — её ещё ищут или радио выключено: это не перемена.
    fn network(&self) -> Option<State> {
        let wifi = self.wifi.as_ref()?;
        let state = |mark, lines| Some(State { name: "wifi", mark, lines });
        match wifi.call(Call::new(WIFI_STATE)).ok()?.ret[0] {
            WIFI_ALONE => return state(String::new(), Ok(Vec::new())),
            WIFI_JOINED => {}
            _ => return None,
        }
        let mut both = vec![0; (WIFI_NAME_SIZE + WIFI_PASSWORD_SIZE) as usize];
        let size = wifi.call(Call::new(WIFI_PASSWORD).receive(&mut both)).ok()?.size;
        // Не сам пароль, а его след: по нему видно, тот ли он, что был.
        let mark = sha256::sha256(&[&both[..size]])[..8].iter().map(|byte| format!("{byte:02x}")).collect();
        let mut parts = both[..size].splitn(2, |&byte| byte == 0).map(|part| core::str::from_utf8(part).map(String::from));
        let (name, password) = (parts.next(), parts.next());
        wipe(&mut both);
        let (Some(Ok(name)), Some(Ok(password))) = (name, password) else { return state(mark, Err(Refusal::Letters)) };
        // Прошивка S3 берёт пароли до 63 букв; 64 — это готовый ключ.
        let fits = password.len() < 64;
        let lines: Vec<Line> = vec![(&["SSID"], Some(name), false), (&["password"], Some(password), false)];
        state(mark, if fits { Ok(lines) } else { Err(Refusal::Size) })
    }
    /// Пояс выбранного города. Часы ещё не знают времени — неизвестно и то, летнее ли оно.
    fn time(&self) -> Option<State> {
        let state = |mark, lines| Some(State { name: "time", mark, lines });
        if self.text("clock.zone").is_empty() {
            return state(String::new(), Ok(Vec::new()));
        }
        let minutes = self.clock.as_ref()?.now()?.zone / 60;
        let whole = minutes % 60 == 0 && (minutes / 60).abs() <= HOURS;
        state(minutes.to_string(), if whole { Ok(vec![(&["time"], Some((minutes / 60).to_string()), true)]) } else { Err(Refusal::Letters) })
    }
    /// Прокси. SOCKS прошивка S3 не знает: для неё это «без прокси».
    fn proxy(&self) -> State {
        let address = self.text("net.proxy.address");
        let on = self.text("net.proxy.on") == "yes" && self.text("net.proxy.kind") != "socks" && !address.is_empty();
        let (host, port) = address.rsplit_once(':').unwrap_or((&address, PROXY_PORT));
        let value = |text: &str| on.then(|| String::from(text));
        let lines: Vec<Line> = vec![(&["proxy_ip", "proxy_host"], value(host), false), (&["proxy_port"], value(port), true)];
        State { name: "proxy", mark: if on { format!("{host}:{port}") } else { "off".into() }, lines: Ok(lines) }
    }
    fn say(&mut self, line: String) {
        if !line.is_empty() && line != self.said {
            warn!("zifi.ini: {line}");
        }
        self.said = line;
    }
    /// Можно ли сейчас писать на карту.
    fn ready(&self) -> bool {
        let good =
            || self.files.volumes().is_ok_and(|all| all.iter().any(|volume| volume.name == VOLUME && volume.state == FILES_VOLUME_READY && !volume.read_only));
        // Запись могли разрешить только что: пусть служба files спросит диск ещё раз.
        self.text("evodisk.write") == "yes" && (good() || (self.files.check(&format!("/{VOLUME}")).is_ok() && good()))
    }
    /// Записать перемены. `Ok` — о них можно больше не думать.
    fn write(&mut self, changes: &[State]) -> Result<(), Later> {
        if !self.ready() {
            return Err(Later);
        }
        let old = match self.files.info(PATH).and_then(|info| if info.size > ini::LIMIT as u64 { Err(Error::TOO_BIG) } else { self.files.read(PATH) }) {
            Ok(text) => text,
            Err(Error::NOT_FOUND) => return Ok(()),
            Err(error) => {
                self.say(format!("not read: {error}"));
                return Err(Later);
            }
        };
        let (mut text, mut names) = (old.clone(), Vec::new());
        for State { name, lines, .. } in changes {
            let mut ini = Ini::new(text.clone());
            let put = |lines: &Vec<Line>| lines.iter().try_for_each(|(keys, value, number)| ini.set(keys, value.as_deref(), *number));
            match lines.as_ref().map_err(|why| *why).and_then(put) {
                Ok(()) if ini.text() == text => {}
                Ok(()) => {
                    names.push(*name);
                    text = ini.text().to_vec();
                }
                Err(Refusal::Size) => warn!("zifi.ini: {name} is not changed: it would be longer than the ESP32-S3 reads"),
                Err(Refusal::Letters) => warn!("zifi.ini: {name} is not changed: this file has no way to write such a value"),
            }
        }
        if text != old {
            if let Err(error) = self.store(&text) {
                self.say(format!("not written: {error}"));
                return Err(Later);
            }
            info!("zifi.ini on the Evo card: {} updated", names.join(", "));
        }
        self.said.clear();
        Ok(())
    }
    /// Файл — это один-два сектора. Поэтому он пишется на своё же место: так на карте меняется меньше всего, и что бы ни случилось с
    /// питанием, файл с этим именем есть.
    fn store(&self, text: &[u8]) -> Result {
        let file = self.files.file(PATH, FILES_FOR_READ | FILES_FOR_WRITE)?;
        file.write_at(0, text)?;
        if file.size() > text.len() as u64 {
            file.resize(text.len() as u64)?;
        }
        file.close()?;
        if self.files.read(PATH)? == text { Ok(()) } else { Err(Error::IO) }
    }
    /// Сравнить с тем, что было, и записать новое. Ответ — осталось ли что-то ждать.
    fn agree(&mut self) -> bool {
        let before = self.done.clone();
        let mut changes = Vec::new();
        for state in [self.network(), self.time(), Some(self.proxy())].into_iter().flatten() {
            match self.done.iter().find(|(name, _)| name == state.name) {
                None => self.done.push((state.name.into(), state.mark.clone())), // видим впервые
                Some((_, mark)) if *mark != state.mark => changes.push(state),
                Some(_) => {}
            }
        }
        let waits = !changes.is_empty() && self.write(&changes).is_err();
        if !waits {
            for (name, mark) in &mut self.done {
                if let Some(state) = changes.iter().find(|state| state.name == *name) {
                    mark.clone_from(&state.mark);
                }
            }
        }
        if self.done != before {
            let lines: Vec<String> = self.done.iter().map(|(name, mark)| format!("{name} {mark}")).collect();
            let _ = self.settings.set_secret(DONE, &lines.join("\n"));
        }
        waits
    }
}

fn main() -> Result {
    let (settings, files) = (Settings::open()?, Files::open()?);
    let (networks, ticks) = (Port::new()?, Port::new()?);
    let news = News::new(&settings, &["net.proxy.", "clock.zone", "evodisk.write"])?;
    let (wifi, clock) = (Service::open("wifi").ok(), Clock::open().ok());
    let known = settings.get(DONE).unwrap_or_default();
    let done = known.lines().filter_map(|line| line.split_once(' ')).map(|(name, mark)| (name.into(), mark.into())).collect();
    let mut it = Zifi { settings, files, wifi, clock, done, said: String::new() };
    let watch_wifi = |it: &Zifi| it.wifi.as_ref().map_or(Ok(()), |wifi| wifi.watch(WIFI_WATCH, &[], &networks));
    let watch_clock = |it: &Zifi| it.clock.as_ref().map_or(Ok(()), |clock| clock.watch(&ticks));
    let _ = (watch_wifi(&it), watch_clock(&it));
    let mut pause = *RETRY.start();
    loop {
        // Пробовать снова есть смысл, только если писать разрешено; а разрешат — придёт событие.
        let mut wait = if it.agree() && it.text("evodisk.write") == "yes" { Duration::from_secs(pause) } else { FOREVER };
        pause = (pause * 2).min(*RETRY.end());
        while let Ok((port, message)) = os::receive_any(&mut [], wait) {
            (wait, pause) = (QUIET, *RETRY.start());
            if !news.hears(&it.settings, port, &message)
                && let Message::Gone(_) = message
            {
                // Служба перезапустилась и не знает, что мы ждём её событий.
                let _ = if port == networks.id() { watch_wifi(&it) } else { watch_clock(&it) };
            }
        }
    }
}
