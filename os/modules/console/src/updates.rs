//! Команда `update`: какая ОС стоит, есть ли новее, поставить, вернуться.
use crate::{common::*, line::Console, say};
use core::time::Duration;
use os::{Call, Error, Result, Service, abi::*, alloc::format, alloc::string::String, bytes_of_mut};

fn read_state(update: &Service) -> Result<update_state> {
    update.read(Call::new(UPDATE_STATE))
}

/// Какое ядро в Tang: `UPDATE_TANG_UNKNOWN`… Служба занята или постарше — неизвестно.
fn tang(update: &Service) -> u32 {
    update.call(Call::new(UPDATE_TANG)).map_or(UPDATE_TANG_UNKNOWN, |answer| answer.ret[0])
}

fn show(c: &mut Console, update: &Service) -> Result {
    let s = read_state(update)?;
    let trial = if s.phase == UPDATE_TRIAL { " On trial: within two minutes it either stays or the previous version returns." } else { "" };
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
        UPDATE_CORE => say!(c, "Writing the core to Tang.\n"),
        UPDATE_RESTARTING => say!(c, "Restarting.\n"),
        _ => {}
    }
    match tang(update) {
        UPDATE_TANG_SAME => say!(c, "The OS core in Tang is the one of this OS.\n"),
        UPDATE_TANG_OTHER | UPDATE_TANG_KEPT => say!(c, "Tang has another OS core, not the one of this OS. Write it: update core\n"),
        _ => {}
    }
    Ok(())
}

/// Спросить сервер: новее ли там и какая это сборка. `None` — не вышло, и об этом сказано.
fn check(c: &mut Console, update: &Service) -> Result<Option<(bool, u32)>> {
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
    Ok(Some((fresh, offer.build)))
}

/// Показывать, как идёт дело, пока плата не перезапустится.
fn watch(c: &mut Console, update: &Service) -> Result {
    let (mut shown, mut phase) = (0, UPDATE_ASKING);
    loop {
        let s = read_state(update)?;
        if s.phase == UPDATE_IDLE && s.status == 0 {
            let tried = if s.more == SCREEN_CORE_UNTRIED { "is written. It starts together with the OS on Evo" } else { "works" };
            return Ok(say!(c, "Done: the new core of Tang {tried}.\n"));
        }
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
                UPDATE_CORE => say!(c, "Writing the core to Tang. The screen of the OS goes off for half a minute.\n"),
                UPDATE_RESTARTING => return Ok(say!(c, "Restarting into the new version. If it does not work, the previous one returns by itself.\n")),
                _ => {}
            }
        }
        os::sleep(Duration::from_millis(200));
    }
}

fn install(c: &mut Console, update: &Service, path: &str) -> Result {
    let mut agreed = 0; // человек согласился на эту сборку, а не на ту, что окажется на сервере через минуту
    if path.is_empty() {
        let Some((fresh, build)) = check(c, update)? else { return Ok(()) };
        agreed = build;
        if !c.agree(if fresh { "Install it? (yes/no): " } else { "Install it anyway? (yes/no): " }) {
            return Ok(());
        }
    }
    if !crate::guard::before(c, "Install the update", |_| {
        update.call(Call::new(UPDATE_INSTALL).args([agreed, 0, 0, 0]).send(path.as_bytes())).map(drop)
    })? {
        return Ok(());
    }
    watch(c, update)
}
/// Записать в Tang ядро этой ОС.
fn core(c: &mut Console, update: &Service) -> Result {
    if tang(update) == UPDATE_TANG_SAME {
        return Ok(say!(c, "The OS core in Tang is the one of this OS already.\n"));
    }
    if !c.agree("The screen of the OS goes off for half a minute, and its windows close. Write the core? (yes/no): ") {
        return Ok(());
    }
    if !crate::guard::before(c, "Write the Tang core", |_| {
        update.call(Call::new(UPDATE_TANG).args([UPDATE_TANG_WRITE, 0, 0, 0])).map(drop)
    })? {
        return Ok(());
    }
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
    if !crate::guard::before(c, "Return to the previous OS", |_| {
        let now = read_state(update)?;
        if now.other_state != SLOTS_GOOD || now.other_build != s.other_build {
            return Err(Error::CHANGED);
        }
        update.call(Call::new(UPDATE_BACK)).map(drop)
    })? {
        return Ok(());
    }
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
        return Ok(say!(c, "Access from computers of the home network is off. Turn it on: update lan on\n"));
    }
    let code = code.as_bytes().chunks(4).map(String::from_utf8_lossy).collect::<os::alloc::vec::Vec<_>>().join("-");
    say!(c, "Access from computers of the home network is on: updates, the console, the keyboard and the mouse.\n");
    say!(c, "Code of this board:\n  {code}\n");
    Ok(say!(c, "On any computer in this network run send.ps1 with the release file or console.ps1, and enter the code.\n"))
}

pub fn update(c: &mut Console, rest: &str) -> Result {
    let (order, name) = word(rest);
    let update = Service::open("update")?;
    match order {
        "" => show(c, &update),
        "check" => {
            if check(c, &update)?.is_some_and(|(fresh, _)| fresh) {
                say!(c, "Install it: update install\n");
            }
            Ok(())
        }
        "install" => install(c, &update, name),
        "back" => back(c, &update),
        "core" => core(c, &update),
        "lan" => lan(c, &update, name),
        _ => {
            say!(c, "Usage: update, update check, update install, update install FILE, update back, update core, ");
            Ok(say!(c, "update lan on, update lan off, update lan new\n"))
        }
    }
}
