//! Дела, которые нельзя делать в главном потоке: войти в сеть, спросить сервер обновлений, прочитать папку на медленном диске.
//!
//! Потоков два: один всё время узнаёт, что нового (`facts`), другой делает то, о чём попросил человек. Вход в сеть длится до полуминуты, и
//! всё это время вкладка живая.
use crate::{
    account::Account,
    copy::{self, Copy},
    facts::{self, News, word},
    interrupt,
    page::Files as Purpose,
    places::volumes,
    trial::{self, Change},
};
use os::{
    Call, Error, Mutex, Result, Service,
    abi::*,
    alloc::{boxed::Box, format, string::String, vec::Vec},
    bytes_of, bytes_of_mut,
    files::Files,
    input::Devices,
    settings::Settings,
    worker::Worker,
};

#[derive(Clone, PartialEq, Debug)]
pub enum Job {
    /// Узнать, что нужно вкладке. Второе — всё или только то, что меняется само.
    Look(usize, bool),
    Scan,
    WifiSwitch(bool),
    /// Имя и пароль.
    Join(String, String),
    Forget(String),
    /// Служба доступа к файлам: новые имя и пароль.
    Share(usize, String, String),
    /// Открыть её с прежними или закрыть.
    ShareOpen(usize, bool),
    /// Забыть имя и пароль.
    ShareForget(usize),
    AirSwitch(bool),
    AirSearch(bool),
    AirPair([u8; 6], u8),
    AirForget([u8; 6], u8),
    AirConnect([u8; 6], u8, bool),
    AirVisible(bool),
    AirAnswer(bool, u32),
    Output(u32),
    Volume(u32, u32),
    Mute(u32, bool),
    Program(String, u32),
    Beep,
    Sync,
    /// Найти место для погоды: название и язык ответа.
    Places(String, String),
    /// Спросить прогноз сейчас.
    Weather,
    /// Поставить часы: секунды по местному времени.
    Clock(u32),
    /// Прочитать папку, чтобы выбрать в ней.
    Folder(Purpose, String),
    /// Файл или папка выбраны.
    Chosen(Purpose, String),
    CleanCache,
    /// Кэш теперь на этом диске; перенести ли туда готовые копии.
    CacheHome(String, bool),
    Stop(u32),
    /// Отозвать разрешение: метка приложения.
    /// Отпечатки всех версий программы, которым что-то разрешали.
    Revoke(Vec<[u8; 32]>),
    /// Не верить: отпечаток и имя сервера.
    Distrust([u8; 32], String),
    /// Верить снова. `None` — всем встроенным.
    Restore(Option<[u8; 32]>),
    /// Взять сертификат у сервера и показать.
    Meet(String),
    /// Верить этому сертификату этого сервера.
    Trust(String, Vec<u8>),
    Lan(u32),
    Check,
    /// Поставить с сервера эту сборку: её человек видел и на неё согласился.
    Install(u32),
    Back,
    /// Записать в Tang ядро этой ОС.
    Tang,
    Restart,
    Reset,
}
pub enum Done {
    News(News),
    Blocked(Job, files_guard),
    /// Дело сделано, хорошо или плохо: снять его из списка начатых.
    Finished(&'static str),
    /// Сказать человеку: ключ слов и подробность.
    Say(&'static str, String),
    /// Кэш очищен: сколько килобайтов освободилось.
    Cleaned(u32),
    /// Места с таким названием — или справочник не ответил.
    Places(String, Result<Vec<weather_place>>),
    /// Что в папке: имя и папка ли это.
    Folder(Purpose, String, Result<Vec<(String, bool)>>),
    /// Вход в сеть: причина неудачи, 0 — вошли.
    Joined(u32),
    /// Показать сертификат сервера и спросить, верить ли.
    Met(String, Vec<u8>, Box<tls_certificate>),
    /// Настройки взяты из файла: перечитать их.
    Changed,
    /// Осталось то, с чем могут пропасть картинка или сеть: записать первое и спросить, оставить ли. Второе — всё прежнее, если нет.
    Risky(Vec<Change>, Vec<Change>),
}

pub static LOOK: Worker<Job, Done> = Worker::new();
pub static WORK: Worker<Job, Done> = Worker::new();
/// Звук и Bluetooth не должны ждать, пока радио входит в сеть.
pub static QUICK: Worker<Job, Done> = Worker::new();

impl Job {
    pub fn interruption(&self) -> Option<&'static str> {
        match self {
            Job::Install(_) | Job::Chosen(Purpose::Release, _) => Some("install"),
            Job::Back => Some("back"),
            Job::Tang => Some("core"),
            Job::Restart => Some("restart"),
            _ => None,
        }
    }

    /// Под каким именем дело видно на странице, пока оно идёт.
    pub fn name(&self) -> &'static str {
        match self {
            Job::Scan => "scan",
            Job::Join(..) => "join",
            Job::Sync => "sync",
            Job::Check => "check",
            Job::Install(_) | Job::Back | Job::Tang => "install",
            Job::CleanCache => "cache",
            Job::CacheHome(..) => "cache.home",
            Job::Beep => "beep",
            Job::Meet(_) => "meet",
            // Имя им нужно, чтобы список сертификатов перечитался, как только дело сделано.
            Job::Distrust(..) | Job::Restore(_) | Job::Trust(..) => "certs",
            _ => "",
        }
    }
    pub fn quick(&self) -> bool {
        use Job::*;
        matches!(
            self,
            Output(_)
                | Volume(..)
                | Mute(..)
                | Program(..)
                | AirSwitch(_)
                | AirSearch(_)
                | AirPair(..)
                | AirForget(..)
                | AirConnect(..)
                | AirVisible(_)
                | AirAnswer(..)
                | WifiSwitch(_)
        )
    }
}

/// Службы доступа к файлам: так начинаются их настройки.
pub const SHARES: [&str; 2] = ["smb", "ftp"];

/// Связь со звуком держим: ползунок двигают быстро.
static AUDIO: Mutex<Option<Service>> = Mutex::new(None);

pub fn work(job: Job, tell: &dyn Fn(Done)) {
    let name = job.name();
    if let Job::Look(tab, whole) = job {
        return facts::look(tab, whole, tell);
    }
    let result = if job.interruption().is_some() {
        guarded(job, tell)
    } else {
        act(job, tell)
    };
    if let Err(error) = result {
        tell(failure(error));
    }
    if !name.is_empty() {
        tell(Done::Finished(name));
    }
}
fn guarded(job: Job, tell: &dyn Fn(Done)) -> Result {
    let info = match interrupt::check()? {
        Some(info) => info,
        None => match act(job.clone(), tell) {
            Ok(()) => return Ok(()),
            Err(error) => interrupt::conflict(error).ok_or(error)?,
        },
    };
    tell(Done::Blocked(job, info));
    Ok(())
}
fn failure(error: Error) -> Done {
    let key = match error {
        Error::ABSENT => "error.absent",
        Error::DENIED => "error.denied",
        Error::NO_MEDIA => "error.media",
        Error::READ_ONLY => "error.readonly",
        Error::NO_SPACE => "error.space",
        Error::NOT_FOUND => "error.lost",
        _ => "error.other",
    };
    Done::Say(key, if key == "error.other" { format!("{error}") } else { String::new() })
}

fn audio(call: Call) -> Result {
    let mut kept = AUDIO.lock();
    let service = match &*kept {
        Some(service) => service,
        None => kept.insert(Service::open("audio")?),
    };
    service.call(call).map(|_| ())
}
fn air(code: u32, args: [u32; 4], input: &[u8]) -> Result {
    Service::open("bluetooth")?.call(Call::new(code).args(args).send(input)).map(|_| ())
}
fn device(address: [u8; 6], kind: u8) -> [bluetooth_address; 1] {
    [bluetooth_address { address, r#type: kind }]
}

fn act(job: Job, tell: &dyn Fn(Done)) -> Result {
    match job {
        Job::Look(..) => Ok(()),
        Job::Scan => {
            let mut found = os::alloc::vec![wifi_network::default(); 48];
            let answer = Service::open("wifi")?.call(Call::new(WIFI_SCAN).receive(bytes_of_mut(&mut found)))?;
            found.truncate(answer.size / size_of::<wifi_network>());
            tell(Done::News(Box::new(move |f| f.heard = Some(found))));
            Ok(())
        }
        Job::WifiSwitch(on) => Service::open("wifi")?.call(Call::new(WIFI_SWITCH).args([on.into(), 0, 0, 0])).map(|_| ()),
        Job::Join(name, password) => {
            let (status, answer) = Service::open("wifi")?.attempt(Call::new(WIFI_JOIN).send(format!("{name}\0{password}").as_bytes()));
            tell(Done::Joined(match status {
                Ok(_) => 0,
                Err(Error::IO) => answer.ret[0].max(1),
                Err(error) => return Err(error),
            }));
            Ok(())
        }
        Job::Forget(name) => Service::open("wifi")?.call(Call::new(WIFI_FORGET).send(name.as_bytes())).map(|_| ()),
        Job::Share(which, user, password) => Account(&Settings::open()?, SHARES[which]).set(&user, &password),
        Job::ShareOpen(which, on) => {
            let settings = Settings::open()?;
            let account = Account(&settings, SHARES[which]);
            if on { account.open() } else { account.close() }
        }
        Job::ShareForget(which) => Account(&Settings::open()?, SHARES[which]).forget(),

        Job::AirSwitch(on) => air(BLUETOOTH_SWITCH, [on.into(), 0, 0, 0], &[]),
        Job::AirSearch(on) => air(BLUETOOTH_SEARCH, [if on { 30 } else { 0 }, 0, 0, 0], &[]),
        Job::AirVisible(on) => air(BLUETOOTH_VISIBLE, [if on { 120 } else { 0 }, 0, 0, 0], &[]),
        Job::AirPair(address, kind) => air(BLUETOOTH_PAIR, [0; 4], bytes_of(&device(address, kind))),
        Job::AirForget(address, kind) => air(BLUETOOTH_FORGET, [0; 4], bytes_of(&device(address, kind))),
        Job::AirConnect(address, kind, on) => air(BLUETOOTH_CONNECT, [on.into(), 0, 0, 0], bytes_of(&device(address, kind))),
        Job::AirAnswer(yes, code) => air(BLUETOOTH_ANSWER, [yes.into(), code, 0, 0], &[]),

        Job::Output(number) => audio(Call::new(AUDIO_CHOOSE).args([number, 0, 0, 0])),
        Job::Volume(number, level) => audio(Call::new(AUDIO_VOLUME).args([number, level, AUDIO_SAME, 0])),
        Job::Mute(number, on) => audio(Call::new(AUDIO_VOLUME).args([number, AUDIO_SAME, on.into(), 0])),
        Job::Program(name, level) => audio(Call::new(AUDIO_PROGRAM).args([level, 0, 0, 0]).send(name.as_bytes())),
        Job::Beep => beep(),
        Job::Places(name, language) => {
            let found = os::weather::Weather::open().and_then(|weather| weather.find(&name, &language));
            tell(Done::Places(name, found));
            Ok(())
        }
        Job::Weather => os::weather::Weather::open()?.refresh(),

        Job::Sync => {
            let answer = Service::open("nettime")?.call(Call::new(NETTIME_SYNC));
            tell(match answer {
                Ok(_) => return Ok(()),
                Err(Error::ABSENT) => Done::Say("time.nonet", String::new()),
                Err(Error::IO) => Done::Say("time.silent", String::new()),
                Err(error) => return Err(error),
            });
            Ok(())
        }
        Job::Clock(seconds) => {
            Service::open("clock")?.call(Call::new(CLOCK_SET).args([seconds, 0, CLOCK_FROM_USER | CLOCK_LOCAL | CLOCK_ASKED, 0])).map(|_| ())
        }

        Job::Folder(purpose, path) => {
            let found = folder(purpose, &path);
            tell(Done::Folder(purpose, path, found));
            Ok(())
        }
        Job::Chosen(purpose, path) => chosen(purpose, &path, tell),
        Job::CleanCache => {
            let freed = Service::open("programs")?.call(Call::new(PROGRAMS_CLEAN))?.ret[0];
            tell(Done::Cleaned(freed));
            tell(Done::News(facts::cache()));
            Ok(())
        }
        Job::CacheHome(disk, take) => {
            let done = Service::open("programs")
                .and_then(|programs| programs.call(Call::new(PROGRAMS_HOME).args([take.into(), 0, 0, 0]).send(disk.as_bytes())).map(drop));
            tell(Done::News(facts::cache())); // не вышло — тоже: диск могли как раз вынуть
            done
        }
        Job::Stop(number) => Service::open("programs")?.call(Call::new(PROGRAMS_STOP).args([number, 0, 0, 0])).map(|_| ()),
        Job::Revoke(marks) => {
            let programs = Service::open("programs")?;
            marks.iter().try_for_each(|mark| programs.call(Call::new(PROGRAMS_FORGET).send(mark)).map(drop))
        }

        Job::Distrust(print, host) => Service::open("tls")?.call(Call::new(TLS_DISTRUST).send(&[host.as_bytes(), &print[..]].join(&0))).map(|_| ()),
        Job::Restore(print) => {
            let print = print.as_ref().map_or(&[][..], |print| &print[..]);
            Service::open("tls")?.call(Call::new(TLS_RESTORE).send(print)).map(|_| ())
        }
        Job::Meet(server) => meet(&server, tell),
        Job::Trust(host, certificate) => trust(&host, &certificate),
        Job::Lan(order) => {
            let lan = facts::lan(order)?;
            tell(Done::News(Box::new(move |f| f.lan = Some(lan))));
            Ok(())
        }

        Job::Check => check(tell),
        Job::Install(build) => Service::open("update")?.call(Call::new(UPDATE_INSTALL).args([build, 0, 0, 0])).map(|_| ()),
        Job::Back => Service::open("update")?.call(Call::new(UPDATE_BACK)).map(|_| ()),
        Job::Tang => Service::open("update")?.call(Call::new(UPDATE_TANG).args([UPDATE_TANG_WRITE, 0, 0, 0])).map(|_| ()),
        Job::Restart => {
            let _guard = os::files::guard(FILES_BUSY_RESTART)?;
            let _ = Service::open("lastlog").and_then(|service| service.call(Call::new(LASTLOG_SAVE)));
            _guard.flush()?;
            Service::open("slots")?.call(Call::new(SLOTS_RESTART)).map(|_| ())
        }
        Job::Reset => {
            let settings = Settings::open()?;
            for one in settings.list("")?.iter().filter(|one| portable(&one.key) && !one.secret) {
                forgiven(settings.remove(&one.key))?;
            }
            Ok(())
        }
    }
}
/// Убирали то, чего и не было, — тоже хорошо.
fn forgiven(done: Result) -> Result {
    if done == Err(Error::NOT_FOUND) { Ok(()) } else { done }
}

/// Полсекунды звука слева, потом справа: видно, что стороны не перепутаны.
fn beep() -> Result {
    const RATE: usize = 48_000;
    const LENGTH: usize = RATE / 2;
    const FADE: usize = RATE / 100;
    let audio = Service::open("audio")?;
    let stream = audio.call(Call::new(AUDIO_OPEN).args([RATE as u32, AUDIO_S16, 0, 0]).send(b"sound test"))?.ret[0];
    for side in 0..2 {
        let sound: Vec<i16> = (0..LENGTH)
            .flat_map(|at| {
                let turn = (at * 440 % RATE) as f32 / RATE as f32; // доля оборота: 440 Гц
                let edge = at.min(LENGTH - at).min(FADE) as f32 / FADE as f32; // края плавные, чтобы не щёлкало
                let mut pair = [0; 2];
                pair[side] = (os::sin(turn * core::f32::consts::TAU) * 6000.0 * edge) as i16;
                pair
            })
            .collect();
        for part in sound.chunks(512) {
            audio.call(Call::new(AUDIO_WRITE).args([stream, 0, 0, 0]).send(bytes_of(part)))?;
        }
        audio.call(Call::new(AUDIO_DRAIN).args([stream, 0, 0, 0]))?;
    }
    audio.call(Call::new(AUDIO_CLOSE).args([stream, 0, 0, 0])).map(|_| ())
}

// ---- Обновление ----

fn check(tell: &dyn Fn(Done)) -> Result {
    let update = Service::open("update")?;
    let mut offer = [update_offer::default()];
    match update.call(Call::new(UPDATE_CHECK).receive(bytes_of_mut(&mut offer))) {
        Ok(answer) => {
            let (fresh, [offer]) = (answer.ret[0] != 0, offer);
            let found = Some((fresh, word(&offer.version), offer.build, word(&offer.notes)));
            tell(Done::News(Box::new(move |f| f.offer = found)));
            Ok(())
        }
        Err(Error::IO) => {
            let state = update.read::<update_state>(Call::new(UPDATE_STATE))?;
            tell(Done::Say("update.failed", word(&state.text)));
            Ok(())
        }
        Err(error) => Err(error),
    }
}

// ---- Сертификаты ----

/// Соединиться с сервером и взять его сертификат, даже если ему не верим: решать человеку.
fn meet(text: &str, tell: &dyn Fn(Done)) -> Result {
    let (host, port) = match text.rsplit_once(':') {
        Some((host, port)) => (host, port.parse::<u16>().map_err(|_| Error::BAD_VALUE)?),
        None => (text, 443),
    };
    let tls = Service::open("tls")?;
    let socket = tls.call(Call::new(NET_OPEN).args([NET_TCP, 0, 0, 0]))?.ret[0];
    let _ = tls.attempt(Call::new(NET_CONNECT_TO).args([socket, 30_000, port.into(), 0]).send(host.as_bytes()));
    let mut certificate = os::alloc::vec![0; 32 * 1024];
    let answer = tls.call(Call::new(TLS_PRESENTED).args([socket, 0, 0, 0]).receive(&mut certificate));
    let _ = tls.call(Call::new(NET_CLOSE).args([socket, 0, 0, 0]));
    let Ok(answer) = answer else {
        tell(Done::Say("trust.silent", host.into()));
        return Ok(());
    };
    certificate.truncate(answer.size);
    let about = tls.read::<tls_certificate>(Call::new(TLS_LOOK).send(&certificate))?;
    tell(Done::Met(host.into(), certificate, Box::new(about)));
    Ok(())
}
fn trust(host: &str, certificate: &[u8]) -> Result {
    let mut about = [tls_certificate::default()];
    Service::open("tls")?.call(Call::new(TLS_TRUST).send(&[host.as_bytes(), certificate].join(&0)).receive(bytes_of_mut(&mut about))).map(|_| ())
}

// ---- Файлы ----

/// Какие файлы подходят. Папки показываются всегда: в них заходят.
fn suits(purpose: Purpose, name: &str) -> bool {
    let kinds: &[&str] = match purpose {
        Purpose::Wall => &["jpg", "jpeg", "png", "webp", "gif", "bmp", "svg"],
        Purpose::Garden | Purpose::Layout | Purpose::Restore => &["txt"],
        Purpose::Certificate => &["pem", "crt", "cer", "der"],
        Purpose::Release => &["bin"],
        Purpose::Desk | Purpose::Save => &[],
    };
    name.rsplit_once('.').is_some_and(|(_, tail)| kinds.iter().any(|kind| tail.eq_ignore_ascii_case(kind)))
}
fn folder(purpose: Purpose, path: &str) -> Result<Vec<(String, bool)>> {
    let files = Files::open()?;
    if path == "/" {
        // Дискам Evo запись может быть запрещена, а свои настройки сохранить где-то надо: для них диск ОС виден всегда.
        let system = matches!(purpose, Purpose::Save | Purpose::Restore) || Settings::open()?.get("explorer.system").is_ok_and(|value| value == "yes");
        return Ok(volumes(&files)
            .into_iter()
            .filter(|volume| (system || volume.name != "sys") && !(volume.shelf && matches!(purpose, Purpose::Save)))
            .map(|volume| (volume.name, true))
            .collect());
    }
    let mut found: Vec<_> = files
        .list(path)?
        .into_iter()
        .filter(|(name, info)| !name.starts_with('.') && (info.folder || suits(purpose, name)))
        .map(|(name, info)| (name, info.folder))
        .collect();
    found.sort_by_key(|(name, folder)| (!folder, name.to_lowercase()));
    Ok(found)
}
/// Имя файла, в который ложатся настройки.
pub const SAVED: &str = "os-settings.txt";
/// Больше копия настроек не бывает: это другой файл.
const COPY_MOST: usize = 256 * 1024;

fn chosen(purpose: Purpose, path: &str, tell: &dyn Fn(Done)) -> Result {
    let settings = Settings::open()?;
    let files = Files::open()?;
    match purpose {
        Purpose::Wall => settings.set("shell.wallpaper", path),
        Purpose::Garden => settings.set("shell.garden", path),
        Purpose::Desk => settings.set("shell.folder", path),
        Purpose::Layout => {
            let text = match files.read_most(path, SETTINGS_VALUE_SIZE as usize) {
                Ok(data) => String::from_utf8(data).ok().filter(|text| text.contains('\n')),
                Err(Error::TOO_BIG) => None,
                Err(error) => return Err(error),
            };
            let Some(text) = text else {
                tell(Done::Say("layout.bad", String::new()));
                return Ok(());
            };
            let devices = Devices::open()?;
            if devices.check(&text) == Err(Error::BAD_VALUE) {
                tell(Done::Say("layout.bad", String::new())); // прежняя своя раскладка остаётся
                return Ok(());
            }
            // Свою раскладку берут, чтобы ею пользоваться: сразу и добавим к тем, что выбраны сейчас, — в настройках их может ещё не быть.
            let mut now = devices.layouts();
            now.retain(|layout| layout.place != 0);
            now.sort_by_key(|layout| layout.place);
            let mut marks: Vec<&str> = now.iter().map(|layout| layout.mark.as_str()).collect();
            let former = settings.get("input.own").ok();
            settings.set("input.own", &text)?;
            if marks.contains(&"own") {
                return Ok(());
            }
            marks.push("own");
            settings.set("input.languages", &marks.join(" ")).inspect_err(|_| {
                let _ = trial::put(&settings, "input.own", former.as_deref()); // не выбрать её — незачем и держать
            })
        }
        Purpose::Certificate => {
            // Сразу не верим: сертификат показывают, и человек говорит, какому серверу с ним верить.
            let certificate = match files.read_most(path, 64 * 1024) {
                Err(Error::TOO_BIG) => {
                    tell(Done::Say("trust.bad", String::new()));
                    return Ok(());
                }
                read => read?,
            };
            tell(match Service::open("tls")?.read::<tls_certificate>(Call::new(TLS_LOOK).send(&certificate)) {
                Ok(about) => Done::Met(String::new(), certificate, Box::new(about)),
                Err(Error::BAD_VALUE | Error::TOO_BIG) => Done::Say("trust.bad", String::new()),
                Err(error) => return Err(error),
            });
            Ok(())
        }
        Purpose::Release => Service::open("update")?.call(Call::new(UPDATE_INSTALL).send(path.as_bytes())).map(|_| ()),
        Purpose::Save => {
            let text = copy::pack(&settings)?;
            let path = format!("{}/{SAVED}", path.trim_end_matches('/'));
            // Пишем рядом, а на место прежней копии ставим, когда новая уже цела на диске. Иначе вынутая карта или кончившееся место
            // оставили бы человека и без новой копии, и без старой.
            let (file, part) = files.fresh(&path)?;
            let written = file.write_at(0, text.as_bytes()).and_then(|()| file.sync()).and_then(|()| file.close()).and_then(|()| files.replace(&part, &path));
            if let Err(error) = written {
                let _ = files.remove(&part);
                return Err(error);
            }
            tell(Done::Say("save.done", path));
            Ok(())
        }
        Purpose::Restore => {
            let copy = match files.read_most(path, COPY_MOST) {
                Err(Error::TOO_BIG) => Err("restore.bad"),
                data => String::from_utf8(data?).map_err(|_| "restore.bad").and_then(|text| Copy::read(&text)),
            };
            let copy = match copy {
                Ok(copy) => copy,
                Err(why) => {
                    tell(Done::Say(why, String::new()));
                    return Ok(());
                }
            };
            let (risky, back) = match copy.apply(&settings) {
                Ok(done) => done,
                Err(why) => {
                    tell(Done::Say("restore.failed", format!("{why}")));
                    return Ok(());
                }
            };
            tell(match (risky.is_empty(), back.is_empty()) {
                (true, true) => Done::Say("restore.same.done", String::new()),
                (true, false) => Done::Say("restore.done", format!("{}", back.len())),
                _ => Done::Risky(risky, back),
            });
            tell(Done::Changed);
            Ok(())
        }
    }
}
/// Это выбирал человек, и на другой такой же плате оно значит то же. Сети, пары Bluetooth, пароли и дела обновления — не для файла и не для «вернуть всё
/// обычное»: без них плата пропала бы из сети. Правила, кому можно в сеть, — тоже: закрытое человеком само собой не откроется. И ярлыки программ: на
/// другой плате другие диски, а здесь их собирали долго.
pub fn portable(key: &str) -> bool {
    const APART: [&str; 16] = [
        "evoclock.zone",
        "preferences.trial.",
        "programs.",
        "wifi.",
        "update.code",
        "update.last",
        "update.trial",
        "update.tang.",
        "smb.",
        "ftp.",
        "net.proxy.password",
        "net.access.",
        "shell.app.",
        "shell.last",
        "shell.folded",
        "shell.pins",
    ];
    !APART.iter().any(|apart| key.starts_with(apart)) && !key.strip_prefix("bluetooth.").is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
}
