//! Команды `run`, `programs`, `stop`, `rights`: приложения с дисков и то, что им разрешено.
use crate::{common::*, line::Console, say};
use os::{
    Call, Error, Result, Service,
    abi::*,
    evorun::{self, Choice, Evorun},
};

/// Права словами. Каких здесь нет, показываем как есть.
const RIGHTS: [(&str, &str); 10] = [
    ("files", "read any file on your disks"),
    ("files.write", "change and delete any file on your disks"),
    ("net", "use the network and the Internet"),
    ("net.listen", "accept connections from other computers"),
    ("input", "see everything you type and every move of the mouse"),
    ("bluetooth.listen", "hear what Bluetooth sensors around you announce"),
    ("bluetooth.data", "connect to Bluetooth sensors and read them; keyboards and mice are not shown"),
    ("clock", "set the time"),
    ("wc", "leave the OS for Wild Commander"),
    ("programs", "start and stop applications"),
];

/// Рассказать, о чём просит приложение, и спросить. `true` — пользователь разрешил, и служба это запомнила.
fn ask_rights(c: &mut Console, programs: &Service, path: &str) -> Result<bool> {
    let about: programs_about = programs.read(Call::new(PROGRAMS_LOOK).send(path.as_bytes()))?;
    if about.answer == 0 {
        return Ok(true);
    }
    say!(c, "\"{}\" {} wants to:\n", name(&about.name), Version(about.version));
    for right in name(&about.rights).split_whitespace() {
        say!(c, "  - {}\n", RIGHTS.iter().find(|known| known.0 == right).map_or(right, |known| known.1));
    }
    let own = name(&about.about);
    if !own.is_empty() {
        say!(c, "It says about itself: {own}\n");
    }
    if !c.agree("Allow this? yes or no: ") {
        say!(c, "Not started.\n");
        return Ok(false);
    }
    // Разрешаем именно ту программу, о которой рассказали: её узнают по отпечатку.
    match programs.call(Call::new(PROGRAMS_ALLOW).send(&[&about.mark[..], path.as_bytes()].concat())) {
        Err(Error::CHANGED) => {
            say!(c, "The application has just changed. Nothing is allowed; try again.\n");
            Ok(false)
        }
        done => done.map(|_| true),
    }
}

/// Программа Evo: игра, дискета.
fn run_on_evo(c: &mut Console, path: &str, arguments: &str) -> Result {
    let evorun = Evorun::open()?;
    let about = evorun.look(path)?;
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
    match evorun.start(path, choice) {
        Ok(()) => say!(c, "Started.\n"),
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
            Err(Error::DENIED) if number == PROGRAMS_ASKS && !asked => {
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

pub fn rights(c: &mut Console, rest: &str) -> Result {
    let (order, number) = word(rest);
    let wanted = number.parse::<usize>().ok();
    if !(order.is_empty() || order == "forget" && wanted.is_some()) {
        return Ok(say!(c, "Usage: rights, rights forget NUMBER\n"));
    }
    let programs = Service::open("programs")?;
    let allowed: os::alloc::vec::Vec<programs_consent> = programs.all(PROGRAMS_ALLOWED)?;
    if let Some(wanted) = wanted {
        let Some(one) = wanted.checked_sub(1).and_then(|i| allowed.get(i)) else { return Ok(say!(c, "No such number. The list: rights\n")) };
        programs.call(Call::new(PROGRAMS_FORGET).send(&one.mark))?;
        return Ok(say!(c, "\"{}\" will ask again.\n", name(&one.name)));
    }
    for (i, one) in allowed.iter().enumerate() {
        say!(c, "{:3}  {:<16} {}\n", i + 1, name(&one.name), name(&one.rights));
    }
    if allowed.is_empty() {
        say!(c, "No application has asked for rights yet.\n");
    }
    Ok(())
}
