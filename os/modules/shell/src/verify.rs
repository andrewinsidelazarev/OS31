//! Та ли это программа: вопросы перед запуском и пункт меню «Проверить».
//!
//! ОС помнит, откуда взялась каждая программа, и замечает, если под знакомым именем пришла другая (`PROGRAMS_MOVED`, `PROGRAMS_ALTERED`). Решает человек:
//! окно говорит, что именно изменилось, и предлагает сверить файл с тем, что выложил автор. Всю работу делает служба programs, здесь — только разговор.
use crate::{ask::with, work::Done};
use core::{result::Result, time::Duration};
use os::{
    Call, Error, Service,
    abi::*,
    alloc::{format, string::String, vec, vec::Vec},
    icons::{self, Icon},
    passport::{Passport, place},
    words::Words,
    worker::Worker,
};

/// Проверка ждёт сеть и может идти минуты, поэтому у неё своя очередь: диски и Wi-Fi её не ждут.
pub static VERIFY: Worker<String, Done> = Worker::new();

pub fn verify(path: String, tell: &dyn Fn(Done)) {
    let call = || {
        let programs = Service::open("programs").map_err(|error| Trouble { error, here: false })?;
        let here = Passport::of(&programs, &path).map_err(|error| Trouble { error, here: true })?;
        let mut text = vec![0; 2048];
        let order = Call::new(PROGRAMS_CHECK).send(path.as_bytes()).receive(&mut text).timeout(Duration::from_secs(1800));
        let (status, answer) = programs.attempt(order);
        status.map_err(|error| Trouble { error, here: answer.ret[0] == 1 })?;
        text.truncate(answer.size);
        Ok(Verdict { number: answer.ret[0], here, there: Passport::parse(&String::from_utf8_lossy(&text)) })
    };
    tell(Done::Verified(path.clone(), call()));
}

/// Сверить не вышло. `here` — дело в самой программе на диске, до сервера не дошло.
pub struct Trouble {
    error: Error,
    here: bool,
}
impl Trouble {
    fn key(&self) -> &'static str {
        match self.error {
            Error::ABSENT | Error::STOPPED | Error::RESTARTED | Error::NO_MEMORY | Error::FULL => "check.broken",
            _ if self.here => "check.gone",
            _ => "check.failed",
        }
    }
}
/// Что показала сверка.
pub struct Verdict {
    pub number: u32,
    here: Passport,
    there: Passport,
}
impl Verdict {
    pub fn same(&self) -> bool {
        self.number == PROGRAMS_CHECK_SAME
    }
}
/// Окно с ответом: значок, заголовок и строки.
pub fn answer(words: &Words, name: &str, verdict: &Result<Verdict, Trouble>) -> (&'static Icon, String, Vec<String>) {
    let (icon, key, lines) = match verdict {
        Err(why) => (&icons::WARNING, "failed", vec![format!("{} ({})", words.say(why.key()).trim_end_matches('.'), why.error)]),
        Ok(verdict) => {
            let host = format!("{} {}", words.say("check.host"), verdict.there.get("host"));
            match verdict.number {
                PROGRAMS_CHECK_SAME => (&icons::TICK, "same", vec![words.say("check.same").into(), host]),
                PROGRAMS_CHECK_OTHER => {
                    let (theirs, ours) = versions(&verdict.there, &verdict.here);
                    let both = format!("{} {theirs}. {} {ours}.", words.say("check.theirs"), words.say("check.ours"));
                    (&icons::UPDATE, "other", vec![both, words.say("check.other").into(), host])
                }
                PROGRAMS_CHECK_DIFFERS => (&icons::WARNING, "differs", vec![words.say("check.differs").into(), host]),
                PROGRAMS_CHECK_NO_LINK => (&icons::SEARCH, "nothing", vec![words.say("check.nolink").into()]),
                _ => (&icons::SEARCH, "nothing", vec![words.say("check.nothing").into(), host]),
            }
        }
    };
    (icon, with(words, &format!("check.{key}.title"), name), lines)
}
/// Две версии словами. Номера одинаковые — отличаются сборки, их и покажем.
fn versions(there: &Passport, here: &Passport) -> (String, String) {
    let same = there.get("version") == here.get("version");
    let one = |papers: &Passport| if same { format!("{} ({})", papers.get("version"), papers.get("build")) } else { papers.get("version").into() };
    (one(there), one(here))
}

/// Почему программа не похожа на ту, что ОС знает под этим именем.
#[derive(Clone)]
pub struct Doubt {
    /// Адрес тот же, а файл другой при тех же версии и сборке; иначе изменился сам адрес.
    altered: bool,
    /// Есть ли с чем сверить: это говорит служба.
    checks: bool,
    /// Откуда она была и откуда теперь; пусто — адреса нет.
    was: String,
    now: String,
}
impl Doubt {
    pub fn of(programs: &Service, path: &str, answer: u32, papers: &Passport) -> Option<Doubt> {
        if !matches!(answer, PROGRAMS_MOVED | PROGRAMS_ALTERED) {
            return None;
        }
        let mut text = vec![0; 2048];
        let size = programs.call(Call::new(PROGRAMS_ORIGIN).send(path.as_bytes()).receive(&mut text)).map_or(0, |answer| answer.size);
        let known = Passport::parse(&String::from_utf8_lossy(&text[..size]));
        let checks = !papers.get("check").is_empty();
        Some(Doubt { altered: answer == PROGRAMS_ALTERED, checks, was: place(known.get("download")), now: place(papers.get("download")) })
    }
    pub fn checks(&self) -> bool {
        self.checks
    }
    pub fn text(&self, words: &Words, name: &str) -> (String, Vec<String>) {
        if self.altered {
            return (with(words, "doubt.altered.title", name), vec![words.say("doubt.altered").into()]);
        }
        let line = |key: &str, place: &str| format!("{} {}", words.say(key), if place.is_empty() { words.say("doubt.none") } else { place });
        let lines = vec![line("doubt.was", &self.was), line("doubt.now", &self.now), words.say("doubt.moved").into()];
        (with(words, "doubt.moved.title", name), lines)
    }
}
