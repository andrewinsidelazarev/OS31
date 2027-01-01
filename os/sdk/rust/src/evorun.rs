//! Программы ZX Evolution: SPG, hobeta, дискеты TRD и SCL — служба `evorun` (`abi/evorun.h`). В описании модуля: `needs evorun 1.0` и
//! `right evorun`.
use crate::{Call, Error, Result, Service, abi::*, evo::Refusal};
use alloc::{format, string::String};

/// Что это за файл, по имени: `EVORUN_SPG` и другие; 0 — не программа Evo.
pub fn kind(path: &str) -> u32 {
    let kinds = [("spg", EVORUN_SPG), ("$c", EVORUN_HOBETA), ("trd", EVORUN_TRD), ("scl", EVORUN_SCL)];
    let end = path.rsplit('/').next().and_then(|name| name.rsplit_once('.')).map_or("", |(_, end)| end);
    kinds.iter().find(|(known, _)| known.eq_ignore_ascii_case(end)).map_or(0, |(_, kind)| *kind)
}
/// Дискета: ей при запуске можно выбрать способ, частоту и память.
pub fn is_disk(kind: u32) -> bool {
    matches!(kind, EVORUN_TRD | EVORUN_SCL)
}

/// Как запускать дискету.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Choice {
    /// `EVORUN_BOOT` и другие.
    pub way: u8,
    /// `EVORUN_3_5` и другие.
    pub clock: u8,
    pub cache: bool,
    /// `EVORUN_128K` и другие.
    pub memory: u8,
}
impl Default for Choice {
    fn default() -> Choice {
        Choice::of(EVORUN_USUAL)
    }
}
impl Choice {
    /// Из числа, каким выбор едет в службу. Чего не бывает, становится обычным.
    pub fn of(packed: u32) -> Choice {
        let [way, clock, cache, memory] = packed.to_le_bytes();
        let known = u32::from(way) <= EVORUN_BASIC && u32::from(clock) <= EVORUN_14_PLUS && cache <= 1 && u32::from(memory) <= EVORUN_1024K;
        if known { Choice { way, clock, cache: cache == 1, memory } } else { Choice::of(EVORUN_USUAL) }
    }
    pub fn packed(self) -> u32 {
        u32::from_le_bytes([self.way, self.clock, self.cache.into(), self.memory])
    }
}

/// Почему не запустилось: ошибка, `EVORUN_E_...` и подробность. `why` — 0: дело не в программе и не в Evo.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Trouble {
    pub error: Error,
    pub why: u32,
    pub detail: u32,
}
impl Trouble {
    /// Теми же словами, что в остальной ОС: по-английски, для журнала и консоли.
    pub fn text(&self) -> String {
        match self.why {
            EVORUN_E_KIND => "this is not a ZX Evolution program".into(),
            EVORUN_E_OLD_SPG => "this is an old SPG 0.x; neither the OS nor Wild Commander can start it".into(),
            EVORUN_E_NEW_SPG => "this SPG is of an unknown version".into(),
            EVORUN_E_BROKEN => "the file is damaged or incomplete".into(),
            EVORUN_E_TOO_LONG => "the program is too long to fit in memory".into(),
            EVORUN_E_TOO_LOW => "the program loads below #6000, where the screen is".into(),
            EVORUN_E_NO_EVO => "ZX Evolution is not connected".into(),
            EVORUN_E_OLD_AGENT => "OS.SPG on the disk of the Evo is too old; version 0.3 or newer is needed".into(),
            EVORUN_E_ORDER => Refusal(self.detail).text().into(),
            EVORUN_E_DISK => "the last writes to a disk of the Evo could not be saved, so the Evo stays with the OS; the journal names the disk".into(),
            EVORUN_E_FILE => format!("the file cannot be read: {}", self.error),
            _ if self.error == Error::BUSY => "another program is being loaded".into(),
            _ => format!("{}", self.error),
        }
    }
}

pub struct Evorun(Service);
impl Evorun {
    pub fn open() -> Result<Evorun> {
        Service::open("evorun").map(Evorun)
    }
    /// Что это за файл. Он не читается — ошибка.
    pub fn look(&self, path: &str) -> Result<evorun_about> {
        self.0.read(Call::new(EVORUN_LOOK).send(path.as_bytes()))
    }
    /// Запустить. Возвращается, когда Evo уже отдана программе; полная дискета грузится несколько секунд.
    /// `sure` — запустить, даже если последнее записанное на диски Evo не сохранилось (`EVORUN_E_DISK`).
    pub fn start(&self, path: &str, choice: Choice, sure: bool) -> Result<(), Trouble> {
        let (status, answer) = self.0.attempt(Call::new(EVORUN_START).args([choice.packed(), sure.into(), 0, 0]).send(path.as_bytes()));
        status.map(drop).map_err(|error| Trouble { error, why: answer.ret[0], detail: answer.ret[1] })
    }
    /// Сколько уже загружено и сколько всего, КБ. Ничего не загружается — `None`.
    pub fn state(&self) -> Result<Option<(u32, u32)>> {
        let [going, done, total, _] = self.0.call(Call::new(EVORUN_STATE))?.ret;
        Ok((going != 0).then_some((done, total)))
    }
    pub fn stop(&self) -> Result {
        self.0.call(Call::new(EVORUN_STOP)).map(drop)
    }
}
impl evorun_about {
    pub fn title(&self) -> &str {
        let end = self.title.iter().position(|&byte| byte == 0).unwrap_or(self.title.len());
        core::str::from_utf8(&self.title[..end]).unwrap_or("")
    }
}
