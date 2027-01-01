//! Общий диалог для команд, способных оборвать текущую работу.
//! Само право начать операцию служба получает атомарно непосредственно перед ней.
use crate::{line::Console, say};
use core::time::Duration;
use os::{Error, Result, files::Files};

/// true — команда принята, false — пользователь отказался. Повторять можно
/// только этап запуска. Ожидание уже принятого обновления остаётся у вызывающего.
pub fn before(c: &mut Console, title: &str, mut start: impl FnMut(&mut Console) -> Result) -> Result<bool> {
    let files = Files::open()?;
    let mut pending = files.guard_info()?;
    loop {
        let Some(info) = pending else {
            // Между снимком и действием мог появиться новый владелец.
            return match start(c) {
                Err(Error::BUSY) => {
                    pending = files.guard_info()?;
                    if pending.is_some() {
                        continue;
                    }
                    Err(Error::BUSY)
                }
                result => result.map(|_| true),
            };
        };
        say!(c, "{title} would interrupt work. Active operations: {}.\n{}\n", info.count, info.description("en"));
        let prompt = if info.can_stop != 0 {
            "Type wait to continue when free, stop to end this operation, or Enter to cancel.\n> "
        } else {
            "This operation cannot be stopped safely. Type wait to continue when free, or Enter to cancel.\n> "
        };
        match c.confirm(prompt).as_deref() {
            Some("wait") => {}
            Some("stop") if info.can_stop != 0 => match files.guard_stop(info.cookie) {
                Ok(()) | Err(Error::NOT_FOUND) => {}
                Err(why) => return Err(why),
            },
            _ => {
                say!(c, "Cancelled.\n");
                return Ok(false);
            }
        }
        say!(c, "Waiting. Esc cancels the pending command.\n");
        loop {
            if c.cancel_wait() {
                say!(c, "Cancelled.\n");
                return Ok(false);
            }
            pending = files.guard_info()?;
            if !pending.is_some_and(|next| next.cookie == info.cookie && next.process == info.process && next.operation == info.operation) {
                break;
            }
            os::sleep(Duration::from_millis(200));
        }
    }
}
