//! Команда `share`: файлы платы на компьютерах домашней сети.
use crate::{common::*, line::Console, say};
use core::time::Duration;
use os::{Call, Error, Result, Service, abi::*, alloc::format, alloc::string::String, settings::Settings};

struct Share {
    /// Так его пишут в команде, и так же начинаются его настройки.
    name: &'static str,
    title: &'static str,
    /// Как открыть его в Проводнике Windows: начало перед адресом платы.
    link: &'static str,
}
static SHARES: [Share; 2] = [Share { name: "ftp", title: "FTP", link: "ftp://" }, Share { name: "smb", title: "SMB", link: r"\\" }];

impl Share {
    fn open(&self) -> Result<Service> {
        Service::open(&format!("share.{}", self.name))
    }
    fn key(&self, what: &str) -> String {
        format!("{}.{what}", self.name)
    }
    /// Убрать настройку. Её и не было — тоже хорошо.
    fn clear(&self, settings: &Settings, what: &str) -> Result {
        match settings.remove(&self.key(what)) {
            Err(Error::NOT_FOUND) => Ok(()),
            done => done,
        }
    }
    /// Служба узнаёт о новых настройках сама, чуть позже нас. Дождаться, пока она включится или выключится: до 3 секунд.
    fn wait(&self, on: bool) -> bool {
        (0..30).any(|_| {
            // Службы нет — значит, выключена.
            let state = self.open().and_then(|share| share.call(Call::new(SHARE_STATE))).map_or(SHARE_OFF, |answer| answer.ret[0]);
            let there = if on { state == SHARE_ON } else { state == SHARE_OFF };
            if !there {
                os::sleep(Duration::from_millis(100));
            }
            there
        })
    }
    fn show(&self, c: &mut Console) -> Result {
        let (title, name) = (self.title, self.name);
        let share = self.open()?;
        let [state, port, ..] = share.call(Call::new(SHARE_STATE))?.ret;
        match state {
            SHARE_OFF => return Ok(say!(c, "{title}: off. Turn it on: share on {name}\n")),
            SHARE_WAITS => return Ok(say!(c, "{title}: port {port} cannot be opened yet, trying again.\n")),
            _ => say!(c, "{title}: on, port {port}"),
        }
        if let Ok(user) = Settings::open()?.get(&self.key("user")) {
            say!(c, ", name \"{user}\"");
        }
        if let Some(address) = board_address() {
            say!(c, ", in Explorer: {}{address}", self.link);
        }
        say!(c, "\n");
        for guest in (0..).map_while(|i| share.call(Call::new(SHARE_GUEST).args([i, 0, 0, 0])).ok()) {
            let [from, time, entered, _] = guest.ret;
            say!(c, "  {}, connected for {}{}\n", Ip(from.to_le_bytes()), Span(time), if entered == 0 { ", no password yet" } else { "" });
        }
        Ok(())
    }
}
/// Адрес, по которому плату видит местная сеть.
fn board_address() -> Option<Ip> {
    let links = Service::open("net").ok()?.all::<net_info>(NET_INFO).ok()?;
    let online = || links.iter().filter(|link| link.flags & NET_ONLINE != 0);
    online().find(|link| link.flags & NET_MAIN != 0).or_else(|| online().last()).map(|link| Ip(link.address))
}

/// Имя и пароль человек набирает сам. Пароль — дважды: звёздочки опечатку не покажут.
fn turn_on(c: &mut Console, shares: &[Share]) -> Result {
    let Some(user) = c.ask("Name: ") else { return Ok(()) };
    let Some(password) = c.password("Password: ") else { return Ok(()) };
    if c.password("Password again: ").is_none_or(|again| *again != *password) {
        return Ok(say!(c, "The passwords differ. Nothing is changed.\n"));
    }
    if user.is_empty() || password.is_empty() {
        return Ok(say!(c, "Both the name and the password are needed. Nothing is changed.\n"));
    }
    let settings = Settings::open()?;
    for share in shares {
        // Старый пароль сперва убираем: иначе был бы миг, когда новое имя подходит к старому паролю.
        share.clear(&settings, "password")?;
        settings.set(&share.key("user"), &user)?;
        share.clear(&settings, "open")?;
        settings.set_secret(&share.key("password"), &password)?;
        share.wait(true);
        share.show(c)?;
    }
    Ok(())
}
fn turn_off(c: &mut Console, shares: &[Share]) -> Result {
    let settings = Settings::open()?;
    for share in shares {
        for what in ["password", "user", "open"] {
            share.clear(&settings, what)?;
        }
        if share.wait(false) {
            say!(c, "{}: off, everyone is disconnected. The name and password are erased.\n", share.title);
        } else {
            say!(c, "{}: the name and password are erased, but it has not closed yet. Check with: share\n", share.title);
        }
    }
    Ok(())
}

pub fn share(c: &mut Console, rest: &str) -> Result {
    let (order, which) = word(rest);
    let which = SHARES.iter().position(|share| share.name == which).map(|i| i..i + 1).or(which.is_empty().then_some(0..SHARES.len())); // не сказано — все
    match (order, which) {
        ("", _) => {
            for share in &SHARES {
                if let Err(why) = share.show(c) {
                    say!(c, "{}: ", share.title);
                    c.complain(why);
                }
            }
            Ok(())
        }
        ("on", Some(which)) => turn_on(c, &SHARES[which]),
        ("off", Some(which)) => turn_off(c, &SHARES[which]),
        _ => Ok(say!(c, "Usage: share, share on, share on ftp, share on smb, share off, share off ftp, share off smb\n")),
    }
}
