//! Команда `update`: какая ОС стоит, есть ли новее, поставить, вернуться.
use crate::{common::*, line::Console, say};
use core::time::Duration;
use os::{Call, Error, Result, Service, abi::*, alloc::format, alloc::string::String, bytes_of_mut};

fn read_state(update: &Service) -> Result<update_state> {
    update.read(Call::new(UPDATE_STATE))
}

fn show(c: &mut Console, update: &Service) -> Result {
    let s = read_state(update)?;
    let trial = if s.phase == UPDATE_TRIAL { " On trial: in a minute it either stays or the previous version returns." } else { "" };
    say!(c, "{OS_TITLE} {}, build {:08X}.{trial}\n", name(&s.version), s.build);
    let other = name(&s.other_version);
    match s.other_state {
        SLOTS_GOOD => say!(c, "Previous: {other}, build {:08X}. Return to it: update back\n", s.other_build),
        SLOTS_REFUSED => say!(c, "The other copy, {other}, did not pass its trial.\n"),
        _ => {}
    }
    let (last, why) = (name(&s.last_version), name(&s.last_text));
    match s.last {
        UPDATE_KEPT => say!(c, "Last update: {last}, successful.\n"),
        UPDATE_RETURNED => say!(c, "Last update: {last} did not pass the trial, the previous version is back. Reason: {why}.\n"),
        UPDATE_STOPPED => say!(c, "Last update: {last} was not installed: {why}.\n"),
        _ => {}
    }
    match s.phase {
        UPDATE_ASKING => say!(c, "Asking the server now.\n"),
        UPDATE_LOADING => say!(c, "Installing now: {} of {} KB.\n", s.done / 1024, s.total / 1024),
        UPDATE_CHECKING => say!(c, "Checking what was written.\n"),
        UPDATE_RESTARTING => say!(c, "Restarting.\n"),
        _ => {}
    }
    Ok(())
}

/// Спросить сервер. `Some(true)` — там новее, `None` — не вышло, и об этом сказано.
fn check(c: &mut Console, update: &Service) -> Result<Option<bool>> {
    say!(c, "Asking the server…\n");
    let mut offer = [update_offer::default()];
    let fresh = match update.call(Call::new(UPDATE_CHECK).receive(bytes_of_mut(&mut offer))) {
        Err(Error::IO) => {
            say!(c, "Failed: {}.\n", name(&read_state(update)?.text));
            return Ok(None);
        }
        answer => answer?.ret[0] != 0,
    };
    let [offer] = offer;
    let have = if fresh { "" } else { " You already have this version or a newer one." };
    say!(c, "On the server: {}, {} KB.{have}\n", name(&offer.version), offer.size / 1024);
    let notes = name(&offer.notes);
    if !notes.is_empty() {
        say!(c, "{notes}\n");
    }
    Ok(Some(fresh))
}

/// Показывать, как идёт дело, пока плата не перезапустится.
fn watch(c: &mut Console, update: &Service) -> Result {
    let (mut shown, mut phase) = (0, UPDATE_ASKING);
    loop {
        let s = read_state(update)?;
        if s.phase == UPDATE_IDLE {
            return Ok(say!(c, "Failed: {}.\nThe OS stays as it was.\n", name(&s.text)));
        }
        if s.phase == UPDATE_LOADING && s.total != 0 {
            let part = u64::from(s.done) * 10 / u64::from(s.total) * 10;
            if part > shown {
                shown = part;
                say!(c, "{part}%\n");
            }
        }
        if s.phase != phase {
            phase = s.phase;
            match phase {
                UPDATE_CHECKING => say!(c, "Checking what was written…\n"),
                UPDATE_RESTARTING => return Ok(say!(c, "Restarting into the new version. If it does not work, the previous one returns by itself.\n")),
                _ => {}
            }
        }
        os::sleep(Duration::from_millis(200));
    }
}

fn install(c: &mut Console, update: &Service, path: &str) -> Result {
    if path.is_empty() {
        let Some(fresh) = check(c, update)? else { return Ok(()) };
        if !c.agree(if fresh { "Install it? (yes/no): " } else { "Install it anyway? (yes/no): " }) {
            return Ok(());
        }
    }
    update.call(Call::new(UPDATE_INSTALL).send(path.as_bytes()))?;
    watch(c, update)
}
fn back(c: &mut Console, update: &Service) -> Result {
    let s = read_state(update)?;
    if s.other_state != SLOTS_GOOD {
        return Ok(say!(c, "There is no other version to return to.\n"));
    }
    if !c.agree(&format!("Return to {}, build {:08X}? (yes/no): ", name(&s.other_version), s.other_build)) {
        return Ok(());
    }
    update.call(Call::new(UPDATE_BACK))?;
    watch(c, update)
}
fn lan(c: &mut Console, update: &Service, what: &str) -> Result {
    let order = match what {
        "" => UPDATE_LAN_SHOW,
        "on" => UPDATE_LAN_ON,
        "off" => UPDATE_LAN_OFF,
        "new" => UPDATE_LAN_NEW,
        _ => return Ok(say!(c, "Usage: update lan, update lan on, update lan off, update lan new\n")),
    };
    let (code, [on, ..]) = answer(update, Call::new(UPDATE_LAN).args([order, 0, 0, 0]), 40)?;
    if on == 0 {
        return Ok(say!(c, "Updates from the home network are off. Turn them on: update lan on\n"));
    }
    let code = code.as_bytes().chunks(4).map(String::from_utf8_lossy).collect::<os::alloc::vec::Vec<_>>().join("-");
    say!(c, "Updates from the home network are on. Code of this board:\n  {code}\n");
    Ok(say!(c, "On any computer in this network run send.ps1 with the release file and enter the code.\n"))
}

pub fn update(c: &mut Console, rest: &str) -> Result {
    let (order, name) = word(rest);
    let update = Service::open("update")?;
    match order {
        "" => show(c, &update),
        "check" => {
            if check(c, &update)? == Some(true) {
                say!(c, "Install it: update install\n");
            }
            Ok(())
        }
        "install" => install(c, &update, name),
        "back" => back(c, &update),
        "lan" => lan(c, &update, name),
        _ => {
            say!(c, "Usage: update, update check, update install, update install FILE, update back, ");
            Ok(say!(c, "update lan on, update lan off, update lan new\n"))
        }
    }
}
