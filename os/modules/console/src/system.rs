//! Настройки, модули, память.
use crate::{common::*, line::Console, say};
use os::{Result, settings::Settings};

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

pub fn modules(c: &mut Console, _: &str) -> Result {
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
pub fn memory(c: &mut Console, _: &str) -> Result {
    let m = os::memory()?;
    let page = m.page_size / 1024;
    let (free, internal) = ((m.kernel_free + m.kernel_internal_free) / 1024, m.kernel_internal_free / 1024);
    Ok(say!(c, "Programs: {} of {} KB free. Kernel: {free} KB free, {internal} KB of it internal.\n", m.pages_free * page, m.pages * page))
}
