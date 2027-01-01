//! ZX Evolution: приказы программе OS.SPG — служба `evo` (`abi/evo.h`). В описании модуля нужно `needs evo 1.0`, а для приказов — `right evo`.
use crate::{Call, Error, Port, Result, Service, abi::*};

pub struct Evo(Service);

/// Сеанс: от приветствия OS.SPG до сброса или выключения Evo.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Session {
    /// 0 — Evo не на связи.
    pub number: u32,
    pub boot_device: u32,
    /// 1.2 — это 0x0102.
    pub version: u32,
}

/// Почему приказ не исполнен: `EVO_E_...`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Refusal(pub u32);
impl Refusal {
    /// Теми же словами, что в остальной ОС: по-английски, для журнала и консоли.
    pub fn text(self) -> &'static str {
        match self.0 {
            EVO_E_TIMEOUT => "Evo does not answer",
            EVO_E_SUM => "sector data arrived damaged",
            EVO_E_SESSION => "Evo is not connected or was reset",
            EVO_E_PARAM => "bad call",
            EVO_E_READ_ONLY => "writing to the disk is locked",
            EVO_E_CHANGED => "disk was changed",
            EVO_E_VERIFY => "written data does not match",
            EVO_E_MEMORY => "out of memory",
            EVO_E_CLOCK => "Evo clock is not set",
            EVO_E_NO_DEVICE => "no such device",
            EVO_E_COUNT => "bad number of sectors",
            EVO_E_NO_DMA => "channel does not accept DMA blocks",
            EVO_E_PULL => "Evo did not get the data to write",
            EVO_E_ORDER => "Evo did not understand the order",
            EVO_E_WAIT => "port wait timed out",
            EVO_E_FULL => "music buffer is full",
            EVO_E_WC_FILE => "WC file is damaged or unreadable",
            EVO_E_SD_SILENT => "SD card does not answer",
            EVO_E_SD_ANSWER => "SD card reported an error",
            EVO_E_SD_RANGE => "sector is beyond the end of the card",
            EVO_E_IDE_SILENT => "IDE disk does not answer",
            EVO_E_IDE_ANSWER => "IDE disk reported an error",
            EVO_E_IDE_RANGE => "sector is beyond the end of the disk",
            _ => "unknown error",
        }
    }
}

impl Evo {
    pub fn open() -> Result<Evo> {
        Service::open("evo").map(Evo)
    }
    /// Что сейчас с Evo. Нет связи — нули.
    pub fn session(&self) -> Session {
        self.0.call(Call::new(EVO_STATE)).map_or(Session::default(), |answer| Session {
            number: answer.ret[0],
            boot_device: answer.ret[1],
            version: answer.ret[2],
        })
    }
    /// В порт придёт `EVO_CHANGED`, когда сеанс начнётся или кончится.
    pub fn watch(&self, port: &Port) -> Result {
        self.0.watch(EVO_WATCH, &[], port)
    }
    /// Отдать приказ `EVO_ORDER_...`. `session` — в каком сеансе он имеет смысл, 0 — в любом. Возвращает длину ответа.
    ///
    /// Срока нет: сколько ждать Evo, решает служба `evo`; она упала — ядро закончит вызов само.
    pub fn order(&self, code: u32, session: u32, data: &[u8], answer: &mut [u8]) -> Result<usize, Refusal> {
        let (status, answer) = self.0.attempt(Call::new(EVO_ORDER).args([code, session, 0, 0]).send(data).receive(answer));
        match status {
            Ok(_) => Ok(answer.size),
            Err(Error::IO) if answer.ret[0] != 0 => Err(Refusal(answer.ret[0])),
            Err(Error::BAD_VALUE) => Err(Refusal(EVO_E_PARAM)),
            Err(Error::NO_MEMORY | Error::FULL) => Err(Refusal(EVO_E_MEMORY)),
            Err(_) => Err(Refusal(EVO_E_SESSION)), // служба evo перезапустилась: связь с Evo начнётся заново
        }
    }
}
