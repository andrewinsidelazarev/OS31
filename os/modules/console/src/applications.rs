//! Команды `run`, `programs`, `stop`, `rights`: приложения с дисков и то, что им разрешено.
use crate::{common::*, line::Console, say};
use core::time::Duration;
use os::{
    Call, Error, Result, Service,
    abi::*,
    alloc::{format, string::String, vec::Vec},
    evorun::{self, Choice, Evorun},
    net::Access,
    passport::Passport,
    settings::Settings,
};

/// Права словами. Каких здесь нет, показываем как есть.
const RIGHTS: [(&str, &str); 10] = [
    ("files", "read any file on your disks"),
    ("files.write", "change and delete any file on your disks"),
    ("net", "use the network"),
    ("net.listen", "accept connections from other computers on a port it chooses"),
    ("input", "see joysticks and gamepads; the keyboard and the mouse only in its own window"),
    ("bluetooth.listen", "hear what Bluetooth sensors around you announce"),
    ("bluetooth.data", "connect to Bluetooth sensors, read them and send them data; keyboards and mice are not shown"),
    ("clock", "set the time"),
    ("wc", "give the Evo to Wild Commander: the OS loses its disks, keyboard, mouse and sound"),
    ("programs", "start and stop applications and manage their system cache"),
];

/// Рассказать, о чём просит приложение, и спросить. `true` — пользователь разрешил, и служба это запомнила.
fn ask_rights(c: &mut Console, programs: &Service, path: &str) -> Result<bool> {
    let about: programs_about = programs.read(Call::new(PROGRAMS_LOOK).send(path.as_bytes()))?;
    if about.answer == 0 {
        return Ok(true);
    }
    let doubt = matches!(about.answer, PROGRAMS_MOVED | PROGRAMS_ALTERED);
    if doubt {
        ask_doubt(c, programs, path, about.answer)?;
    }
    if !name(&about.rights).is_empty() {
        say!(c, "\"{}\" {} wants to:\n", name(&about.name), Version(about.version));
    }
    for right in name(&about.rights).split_whitespace() {
        say!(c, "  - {}\n", RIGHTS.iter().find(|known| known.0 == right).map_or(right, |known| known.1));
    }
    let own = name(&about.about);
    if !own.is_empty() {
        say!(c, "It says about itself: {own}\n");
    }
    let program = name(&about.name);
    let settings = Settings::open()?;
    let was = Access::of(&settings, &program)?;
    let access = if name(&about.rights).split_whitespace().any(|right| right == "net") { ask_access(c, was) } else { Some(was) };
    let agreed = access.is_some() && c.agree(if doubt { "Start it anyway? yes or no: " } else { "Allow this? yes or no: " });
    let Some(access) = access.filter(|_| agreed) else {
        say!(c, "Not started.\n");
        return Ok(false);
    };
    // Сперва правило, потом разрешение: иначе программа успела бы выйти в сеть раньше, чем ей это запретили.
    if access != was {
        access.give(&settings, &program)?;
    }
    // Разрешаем именно ту программу, о которой рассказали: её узнают по отпечатку.
    match programs.call(Call::new(PROGRAMS_ALLOW).send(&[&about.mark[..], path.as_bytes()].concat())) {
        Ok(_) => Ok(true),
        Err(why) => {
            if access != was {
                was.give(&settings, &program)?; // не разрешили — и правило остаётся прежним
            }
            if why != Error::CHANGED {
                return Err(why);
            }
            say!(c, "The application has just changed. Nothing is allowed; try again.\n");
            Ok(false)
        }
    }
}
/// Насколько далеко пускать в сеть. Просто Enter — как сейчас; `None` — человек передумал.
fn ask_access(c: &mut Console, now: Access) -> Option<Access> {
    for (place, access) in Access::ALL.into_iter().enumerate() {
        say!(c, "  {}  {}\n", place + 1, crate::network::far(access));
    }
    let usual = Access::ALL.iter().position(|access| *access == now).map_or(1, |place| place + 1);
    loop {
        let answer = c.ask(&format!("How far may it go? 1, 2 or 3 [{usual}]: "))?;
        let place = if answer.is_empty() { usual } else { answer.parse().unwrap_or(0) };
        if let Some(access) = place.checked_sub(1).and_then(|place| Access::ALL.get(place)) {
            return Some(*access);
        }
    }
}

/// Под знакомым именем пришла другая программа: сказать, что изменилось.
fn ask_doubt(c: &mut Console, programs: &Service, path: &str, why: u32) -> Result {
    let mut text = [0; 2048];
    let size = programs.call(Call::new(PROGRAMS_ORIGIN).send(path.as_bytes()).receive(&mut text))?.size;
    let known = Passport::parse(&String::from_utf8_lossy(&text[..size]));
    let here = Passport::of(programs, path)?;
    let place = |papers: &Passport| if papers.get("download").is_empty() { "no address".into() } else { String::from(papers.get("download")) };
    if why == PROGRAMS_ALTERED {
        say!(c, "The file of \"{}\" has changed, but its version and build have not: it is damaged or replaced.\n", here.get("name"));
    } else {
        say!(c, "\"{}\" now comes from another address. If you did not update it yourself, it may have been replaced.\n", here.get("name"));
        say!(c, "  before: {}\n  now:    {}\n", place(&known), place(&here));
    }
    Ok(say!(c, "Compare it with the author's file: verify \"{path}\"\n"))
}

pub fn verify(c: &mut Console, rest: &str) -> Result {
    let (path, _) = word(rest);
    if path.is_empty() {
        return Ok(say!(c, "Usage: verify PATH, for example: verify /evo/GAMES/Hello.app\n"));
    }
    let programs = Service::open("programs")?;
    let here = Passport::of(&programs, path)?;
    say!(c, "Downloading the author's file...\n");
    let mut text = [0; 2048];
    let answer = programs.call(Call::new(PROGRAMS_CHECK).send(path.as_bytes()).receive(&mut text).timeout(Duration::from_secs(1800)))?;
    let there = Passport::parse(&String::from_utf8_lossy(&text[..answer.size]));
    let host = there.get("host");
    match answer.ret[0] {
        PROGRAMS_CHECK_SAME => say!(c, "The file is exactly the same as at {host}.\n"),
        PROGRAMS_CHECK_OTHER => {
            let of = |papers: &Passport| format!("{} ({})", papers.get("version"), papers.get("build"));
            say!(c, "{host} has another version: {}, and this one is {}. Only equal versions can be compared.\n", of(&there), of(&here));
        }
        PROGRAMS_CHECK_DIFFERS => say!(c, "NOT the same as at {host}: the version is equal, but the file is damaged or replaced.\n"),
        PROGRAMS_CHECK_NO_LINK => say!(c, "Its author gives no secure download address, so there is nothing to compare with.\n"),
        _ => say!(c, "{host} does not have this program.\n"),
    }
    Ok(())
}

/// Программа Evo: игра, дискета.
fn run_on_evo(c: &mut Console, path: &str, arguments: &str) -> Result {
    let evorun = Evorun::open()?;
    let mut choice = Choice::default();
    for one in arguments.split_whitespace() {
        match one {
            "boot" => choice.way = EVORUN_BOOT as u8,
            "trdos" => choice.way = EVORUN_TRDOS as u8,
            "basic" => choice.way = EVORUN_BASIC as u8,
            "3.5" => choice.clock = EVORUN_3_5 as u8,
            "7" => choice.clock = EVORUN_7 as u8,
            "14" => choice.clock = EVORUN_14 as u8,
            "14+" => choice.clock = EVORUN_14_PLUS as u8,
            "cache" => choice.cache = true,
            "128" => choice.memory = EVORUN_128K as u8,
            "512" => choice.memory = EVORUN_512K as u8,
            "1024" => choice.memory = EVORUN_1024K as u8,
            "auto" => choice.memory = EVORUN_AUTO as u8,
            _ => return Ok(say!(c, "What is \"{one}\"? Known words: help run\n")),
        }
    }
    crate::guard::before(c, "Start a program on Evo", |c| launch(c, &evorun, path, arguments, choice)).map(drop)
}

fn launch(c: &mut Console, evorun: &Evorun, path: &str, arguments: &str, choice: Choice) -> Result {
    let about = evorun.look(path)?;
    if !arguments.is_empty() && !evorun::is_disk(about.kind) {
        return Ok(say!(c, "Only disk images (TRD, SCL) can be started in different ways. This one: run \"{path}\"\n"));
    }
    if about.problem == 0 {
        let title = about.title();
        say!(c, "Loading{}{title}. The Evo goes to it; its Reset button brings the OS back.\n", if title.is_empty() { "" } else { " " });
        if evorun::is_disk(about.kind) && about.saves == 0 {
            say!(c, "This disk is copied to the memory of the Evo: what the game saves is lost at Reset.\n");
        }
    }
    match evorun.start(path, choice, false) {
        Ok(()) => say!(c, "Started.\n"),
        Err(trouble) if trouble.error == Error::BUSY => return Err(trouble.error),
        Err(trouble) => say!(c, "Failed: {}.\n", trouble.text()),
    }
    Ok(())
}

pub fn run(c: &mut Console, rest: &str) -> Result {
    let (path, arguments) = word(rest);
    if path.is_empty() {
        return Ok(say!(c, "Usage: run PATH, run \"PATH WITH SPACES\" ARGUMENTS\n"));
    }
    if evorun::kind(path) != 0 {
        return run_on_evo(c, path, arguments);
    }
    let programs = Service::open("programs")?;
    let order = [path, arguments].join("\0");
    let mut asked = false;
    loop {
        let mut missing = [0; 32];
        let (status, answer) = programs.attempt(Call::new(PROGRAMS_START).send(order.as_bytes()).receive(&mut missing));
        let (number, missing) = (answer.ret[0], name(&missing[..answer.size]));
        return match status {
            Ok(_) => Ok(say!(c, "Started, number {number}. Stop it: stop {number}\n")),
            Err(Error::ABSENT) if !missing.is_empty() => Ok(say!(c, "Failed: it needs {missing}, and this OS does not have it.\n")),
            Err(Error::DENIED) if number == PROGRAMS_NEVER => {
                Ok(say!(c, "Failed: it asks for the right \"{missing}\". The OS never gives it to applications.\n"))
            }
            Err(Error::DENIED) if matches!(number, PROGRAMS_ASKS | PROGRAMS_MOVED | PROGRAMS_ALTERED) && !asked => {
                asked = true;
                if ask_rights(c, &programs, path)? {
                    continue;
                }
                Ok(())
            }
            Err(why) => Err(why),
        };
    }
}

pub fn programs(c: &mut Console, _: &str) -> Result {
    let programs = Service::open("programs")?;
    let mut after = 0;
    loop {
        let one: programs_running = match programs.read(Call::new(PROGRAMS_LIST).args([after, 0, 0, 0])) {
            Err(Error::NOT_FOUND) => break,
            one => one?,
        };
        after = one.number;
        let (version, time) = (Version(one.version), Span(one.seconds));
        say!(c, "{after:5}  {:<16} {version}  memory {} KB, threads {}, running for {time}\n", name(&one.name), one.kbytes, one.threads);
        say!(c, "       {}{}\n", name(&one.app), if one.cached == 0 { "" } else { ", from the system cache" });
    }
    if after == 0 {
        say!(c, "No applications are running. Start one: run PATH\n");
    }
    Ok(())
}

pub fn stop(c: &mut Console, rest: &str) -> Result {
    let Ok(number) = rest.parse() else { return Ok(say!(c, "Usage: stop NUMBER. The numbers: programs\n")) };
    match Service::open("programs")?.call(Call::new(PROGRAMS_STOP).args([number, 0, 0, 0])) {
        Err(Error::NOT_FOUND) => say!(c, "No application has this number. The numbers: programs\n"),
        done => {
            done?;
            say!(c, "Stopped.\n");
        }
    }
    Ok(())
}

/// Разрешение служба помнит для каждой версии программы отдельно, а человек думает о программе целиком. Поэтому и в списке, и в `forget` она одна.
pub fn rights(c: &mut Console, rest: &str) -> Result {
    let (order, whom) = word(rest);
    if !(order.is_empty() || order == "forget" && !whom.is_empty()) {
        return Ok(say!(c, "Usage: rights, rights forget NAME\n"));
    }
    let programs = Service::open("programs")?;
    let allowed: Vec<programs_consent> = programs.all(PROGRAMS_ALLOWED)?;
    if !order.is_empty() {
        let versions: Vec<_> = allowed.iter().filter(|one| name(&one.name) == whom).collect();
        for one in &versions {
            programs.call(Call::new(PROGRAMS_FORGET).send(&one.mark))?;
        }
        return Ok(match versions.len() {
            0 => say!(c, "Nothing is allowed to \"{whom}\". The list: rights\n"),
            1 => say!(c, "\"{whom}\" will ask again.\n"),
            count => say!(c, "\"{whom}\" will ask again: all {count} versions of it.\n"),
        });
    }
    let mut names: Vec<_> = allowed.iter().map(|one| name(&one.name)).collect();
    names.sort_unstable();
    names.dedup();
    for program in &names {
        let mut rights: Vec<String> = Vec::new();
        for one in allowed.iter().filter(|one| name(&one.name) == *program) {
            rights.extend(name(&one.rights).split_whitespace().map(String::from));
        }
        rights.sort_unstable();
        rights.dedup();
        say!(c, "  {program:<16} {}\n", rights.join(" "));
    }
    if names.is_empty() {
        say!(c, "No application has asked for rights yet.\n");
    }
    Ok(())
}
