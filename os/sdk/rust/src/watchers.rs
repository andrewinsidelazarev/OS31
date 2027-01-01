//! Подписчики службы: клиент отдал свой порт и получает в него события, пока не уйдёт.
use crate::{Error, Request, Result, Sender, abi::OS_KIND_PROGRAM};
use alloc::vec::Vec;
use core::cell::Cell;

/// Чьё это место в таблице службы: номер процесса и программа ли это.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Owner {
    process: u32,
    program: bool,
}
impl Owner {
    pub fn of(request: &Request) -> Owner {
        Owner { process: request.process(), program: request.kind() == OS_KIND_PROGRAM }
    }
    /// Дать ли ему ещё одно место в таблице на `most`. `taken` — кто держит остальные. Места делятся: программа держит не больше трети
    /// того, что программам осталось (а им — три четверти таблицы), служба — не больше половины свободного. Поэтому даже жадный клиент
    /// оставляет место следующим.
    pub fn may_take(self, taken: impl Iterator<Item = Owner>, most: usize) -> bool {
        let (mut all, mut his, mut programs) = (0, 0, 0);
        for other in taken {
            all += 1;
            his += usize::from(other == self);
            programs += usize::from(other.program);
        }
        his + all < most && !(self.program && 3 * his + programs >= most * 3 / 4)
    }
}

/// Столько подписок у службы всего.
const MOST: usize = 64;

struct Row {
    client: u32,
    owner: Owner,
    port: Sender,
    /// Порт закрыт: подписчик завёл себе другой.
    closed: Cell<bool>,
}
#[derive(Default)]
pub struct Watchers(Vec<Row>);
impl Watchers {
    pub const fn new() -> Watchers {
        Watchers(Vec::new())
    }
    /// Подписать порт, который пришёл с вызовом.
    pub fn add(&mut self, request: &mut Request) -> Result {
        let port = request.take_sender().ok_or(Error::BAD_VALUE)?;
        self.0.retain(|row| !row.closed.get());
        let owner = Owner::of(request);
        if !owner.may_take(self.0.iter().map(|row| row.owner), MOST) {
            return Err(Error::FULL);
        }
        self.0.push(Row { client: request.client(), owner, port, closed: Cell::new(false) });
        Ok(())
    }
    pub fn tell(&self, code: u32, arg: [u32; 4]) {
        for row in &self.0 {
            if row.port.post(code, arg) == Err(Error::STOPPED) {
                row.closed.set(true); // а если просто не читает — его дело
            }
        }
    }
    /// Никто не подписан.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn gone(&mut self, client: u32) {
        self.0.retain(|row| row.client != client);
    }
}
