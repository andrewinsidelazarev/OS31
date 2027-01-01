//! Настройки, модули, память.
use crate::{common::*, line::Console, say};
use os::{Call, Result, Service, abi::*, alloc::vec::Vec, settings::Settings};

pub fn settings(c: &mut Console, prefix: &str) -> Result {
    let found = Settings::open()?.list(prefix)?;
    for one in &found {
        say!(c, "{} = {}\n", one.key, if one.secret { "(secret)" } else { &one.value });
    }
    if found.is_empty() {
        say!(c, "No such settings.\n");
    }
    Ok(())
}
pub fn set(c: &mut Console, rest: &str) -> Result {
    let Some((key, value)) = rest.split_once(' ') else { return Ok(say!(c, "Usage: set KEY VALUE. Examples: help set\n")) };
    Settings::open()?.set(key, value)?;
    Ok(say!(c, "Saved: {key} = {value}\n"))
}
pub fn unset(c: &mut Console, key: &str) -> Result {
    Settings::open()?.remove(key)?;
    Ok(say!(c, "Forgotten.\n"))
}

pub fn modules(c: &mut Console, rest: &str) -> Result {
    if let Some(rest) = rest.strip_prefix("load") {
        return load(c, rest.trim());
    }
    for one in (0..).map_while(os::module) {
        let kind = ["?", "driver", "service", "program"].get(one.kind as usize).unwrap_or(&"?");
        let state = ["not needed", "waiting", "running", "broken"].get(one.state as usize).unwrap_or(&"?");
        say!(c, "{:<12} {kind:<9} {state:<10} {}", one.name(), Version(one.version));
        if one.threads > 0 {
            say!(c, "  memory {} KB, threads {}", one.pages * 4, one.threads);
        }
        if one.starts > 1 {
            say!(c, "  starts {}", one.starts);
        }
        say!(c, "\n");
    }
    Ok(())
}
/// `reboot`: перезапустить ОС. Сначала конец журнала — в файл: после перезапуска в памяти его уже не будет.
pub fn reboot(c: &mut Console, _: &str) -> Result {
    crate::guard::before(c, "Restart the OS", |c| {
        let _guard = os::files::guard(FILES_BUSY_RESTART)?;
        say!(c, "Restarting the OS...\n");
        os::sleep(core::time::Duration::from_millis(300)); // чтобы эти слова успели дойти до экрана
        let _ = Service::open("lastlog").and_then(|service| service.call(Call::new(LASTLOG_SAVE)));
        _guard.flush()?;
        Service::open("slots")?.call(Call::new(SLOTS_RESTART)).map(drop)
    }).map(drop)
}
/// `exit` и `quit`: выходить из консоли некуда — она и есть разговор с ОС. Говорим, что сделать вместо этого.
pub fn no_exit(c: &mut Console, _: &str) -> Result {
    Ok(say!(c, "The console does not end. Close its window with Alt+F4. Restart the OS: reboot\n"))
}
/// `modules load`: кто сколько процессора занимает. Ядро знает, сколько миллисекунд каждый проработал с запуска; спрашиваем дважды и вычитаем.
pub fn load(c: &mut Console, rest: &str) -> Result {
    let seconds = if rest.is_empty() { Some(2) } else { rest.parse().ok().filter(|seconds| (1..=30).contains(seconds)) };
    let Some(seconds) = seconds else { return Ok(say!(c, "Usage: modules load [SECONDS]: how long to watch, 1 to 30\n")) };
    let rows = || -> Vec<os_load> { (0..).map_while(os::load).collect() };
    let (before, since) = (rows(), os::clock_us());
    os::sleep(core::time::Duration::from_secs(seconds));
    let (after, passed) = (rows(), (os::clock_us() - since) / 1000);
    // Тот же процесс — это то же имя и тот же номер: пока мы смотрели, кто-то мог закончиться, а кто-то начаться.
    let was = |row: &os_load| before.iter().find(|old| old.process == row.process && old.name == row.name).map_or(0, |old| old.busy);
    let mut found: Vec<(u32, &str)> = after.iter().map(|row| (row.busy.saturating_sub(was(row)), row.name())).collect();
    found.sort_by_key(|row| core::cmp::Reverse(row.0));
    say!(c, "The processor has two cores; 100 % is one of them.\n");
    for (busy, name) in found.into_iter().filter(|row| row.0 > 0) {
        let tenths = u64::from(busy) * 1000 / passed.max(1);
        say!(c, "{:>5}.{} %  {name}\n", tenths / 10, tenths % 10);
    }
    Ok(())
}
pub fn memory(c: &mut Console, _: &str) -> Result {
    let m = os::memory()?;
    let page = m.page_size / 1024;
    let (free, internal) = ((m.kernel_free + m.kernel_internal_free) / 1024, m.kernel_internal_free / 1024);
    Ok(say!(c, "Programs: {} of {} KB free. Kernel: {free} KB free, {internal} KB of it internal.\n", m.pages_free * page, m.pages * page))
}
