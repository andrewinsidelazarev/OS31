//! Проверка и форматирование идут в службе files. От выбора тома до отчёта держим одно соединение.
use crate::{common::word, disks::busy, line::Console, say};
use core::time::Duration;
use os::{
    Error, Result,
    abi::{FILES_EXFAT, FILES_FAT32},
    files::{Files, audit_phase, audit_report, smart_report},
};

const USAGE: &str = "Usage: checkdisk /evo [--full] [--repair]\nChoose a FAT32 or exFAT disk listed by files.\n";

pub fn smart(c: &mut Console, rest: &str) -> Result {
    let path = rest.trim();
    if !path.starts_with('/') || path.len() < 2 || path[1..].contains(['/', ' ', '\t']) {
        return Ok(say!(c, "Usage: smart /DISK\n"));
    }
    let data = match Files::open()?.smart(path) {
        Err(Error::BUSY) => return Ok(busy(c, path, false)),
        result => result?,
    };
    c.print(&smart_report(path, &data, "en"));
    Ok(())
}

pub fn surface(c: &mut Console, rest: &str) -> Result {
    let usage = "Usage: surface /DISK [--quick]\n";
    let (mut path, mut quick) = ("", false);
    for arg in rest.split_ascii_whitespace() {
        match arg {
            "--quick" if !quick => quick = true,
            _ if path.is_empty() && arg.starts_with('/') && arg.len() > 1 && !arg[1..].contains('/') => path = arg,
            _ => return Ok(say!(c, "{usage}")),
        }
    }
    if path.is_empty() {
        return Ok(say!(c, "{usage}"));
    }
    let files = Files::open()?;
    let start = if quick { files.surface_sample(path) } else { files.surface_start(path) };
    let token = match start {
        Err(Error::BUSY) => return Ok(busy(c, path, true)),
        Err(Error::BAD_VALUE | Error::NO_OPERATION) if quick => return Ok(say!(c, "Quick surface tests require files 2.7.\n")),
        started => started?,
    };
    if quick {
        say!(c, "Sampling up to 512 blocks across the disk containing {path}. Press Esc to stop.\n");
    } else {
        say!(c, "Reading the entire physical disk containing {path}. Press Esc to stop.\n");
    }
    wait(c, &files, path, token, true)
}

pub fn checkdisk(c: &mut Console, rest: &str) -> Result {
    let (mut path, mut full, mut repair) = ("", false, false);
    for arg in rest.split_ascii_whitespace() {
        match arg {
            "--full" if !full => full = true,
            "--repair" if !repair => repair = true,
            _ if path.is_empty() && arg.len() > 1 && arg.starts_with('/') => path = arg.strip_suffix('/').unwrap_or(arg),
            _ => return Ok(say!(c, "{USAGE}")),
        }
    }
    let Some(name) = path.strip_prefix('/').filter(|name| !name.is_empty() && !name.contains('/')) else {
        return Ok(say!(c, "{USAGE}"));
    };
    let files = Files::open()?;
    let Some(disk) = files.disks()?.into_iter().find(|disk| disk.name == name) else {
        return Ok(say!(c, "No disk ready at {path}. List disks with files.\n"));
    };
    if !matches!(disk.system, FILES_FAT32 | FILES_EXFAT) {
        return Ok(say!(c, "CheckDisk supports FAT32 and exFAT.\n"));
    }
    if repair {
        if disk.read_only {
            return Err(Error::READ_ONLY);
        }
        say!(c, "Repair may update the space counter on {path}. Back up important files first.\n");
        if !c.agree("Allow repairs? [y/N] ") {
            return Ok(say!(c, "Cancelled. No changes made.\n"));
        }
    }
    let token = match files.audit_start(path, full, repair) {
        Err(Error::BUSY) => return Ok(busy(c, path, true)),
        started => started?,
    };
    say!(c, "Checking {path}. Press Esc to stop.\n");
    wait(c, &files, path, token, true)
}

const FORMAT_USAGE: &str = "Usage: format /DISK fat32|exfat [LABEL]\n\
    A quick format erases all files on the selected volume.\n\
    Use up to 11 ASCII letters, digits, spaces, _ or - in a label.\n\
    Put labels containing spaces in quotes.\n";

pub fn format(c: &mut Console, rest: &str) -> Result {
    let (path, rest) = word(rest);
    let (kind, rest) = word(rest);
    let (label, extra) = word(rest);
    let Some(name) = path.strip_prefix('/').filter(|name| !name.is_empty() && !name.contains('/')) else {
        return Ok(say!(c, "{FORMAT_USAGE}"));
    };
    if !extra.is_empty() || rest.starts_with('-') || (rest.starts_with('"') && !rest[1..].ends_with('"')) {
        return Ok(say!(c, "{FORMAT_USAGE}"));
    }
    let (system, target) = if kind.eq_ignore_ascii_case("fat32") {
        (FILES_FAT32, "FAT32")
    } else if kind.eq_ignore_ascii_case("exfat") {
        (FILES_EXFAT, "exFAT")
    } else {
        return Ok(say!(c, "{FORMAT_USAGE}"));
    };
    if matches!(name, "sys" | "evo") || name.strip_prefix("evo-p").is_some_and(|part| !part.is_empty() && part.bytes().all(|c| c.is_ascii_digit())) {
        return Ok(say!(c, "Boot and system disks are protected.\n"));
    }
    let files = Files::open()?;
    let ticket = match files.format_prepare(path, system, label) {
        Err(Error::BUSY) => return Ok(busy(c, path, true)),
        Err(Error::NOT_FOUND) => return Ok(say!(c, "No disk ready at {path}. List disks with files.\n")),
        Err(Error::BAD_VALUE) => return Ok(say!(c, "Check the volume, size and label.\n{FORMAT_USAGE}")),
        Err(Error::NO_OPERATION) => return Ok(say!(c, "This partition layout or volume size is unsupported.\n")),
        ready => ready?,
    };
    // Сведения о диске читаем после того, как служба опросила устройство и запомнила носитель.
    let Some(mut disk) = files.disks()?.into_iter().find(|disk| disk.name == name) else {
        return Ok(say!(c, "No disk ready at {path}. List disks with files.\n"));
    };
    if disk.read_only {
        return Err(Error::READ_ONLY);
    }
    let current = match disk.system {
        FILES_FAT32 => "FAT32",
        FILES_EXFAT => "exFAT",
        _ => return Ok(say!(c, "Choose an existing FAT32 or exFAT volume.\n")),
    };
    // Управляющие символы с носителя не должны менять показанное предупреждение.
    disk.device.retain(|c| !c.is_control());
    disk.label.retain(|c| !c.is_control());
    say!(c, "Device  {}   Current capacity  {} KiB\n", disk.device, disk.kbytes);
    say!(c, "Current  {current} \"{}\"\nNew      {target} \"{}\"\n", disk.label, label.to_ascii_uppercase());
    say!(c, "Quick format will erase ALL files on {path}.\n");
    if !c.confirm_volume(path) {
        return Ok(say!(c, "Cancelled. No changes made.\n"));
    }
    let token = match files.format_start(path, ticket) {
        Err(Error::BUSY) => return Ok(busy(c, path, true)),
        Err(Error::BAD_HANDLE | Error::CHANGED | Error::TIMEOUT) => {
            return Ok(say!(c, "Volume changed or confirmation expired. Check the disk before trying again.\n"));
        }
        started => started?,
    };
    say!(c, "Formatting {path}. Keep power on and leave the disk connected.\n");
    wait(c, &files, path, token, false)
}

fn wait(c: &mut Console, files: &Files, path: &str, token: u32, can_cancel: bool) -> Result {
    let (mut last, mut stopping) = (None, false);
    loop {
        let data = match files.audit_poll(path, token) {
            Err(error) if !can_cancel => {
                say!(c, "Format status unknown. Leave the disk connected until it is idle.\n");
                return Err(error);
            }
            poll => poll?,
        };
        if data.done != 0 {
            c.print(&audit_report(path, &data, "en"));
            return Ok(());
        }
        let interrupted = c.interrupted();
        if interrupted && !can_cancel {
            say!(c, "Formatting cannot be interrupted. Please wait.\n");
        } else if interrupted && !stopping {
            // Отмена и конец проверки могут совпасть. В любом случае ждём окончательного ответа службы.
            match files.audit_cancel(path, token) {
                Ok(()) => {
                    stopping = true;
                    say!(c, "^C Stopping…\n");
                }
                Err(error) => c.complain(error),
            }
        }
        let percent = data.permille / 10;
        let progress = (data.phase, percent, data.elapsed_ms / 60_000);
        if !stopping && last != Some(progress) {
            say!(c, "{percent:3}%  {}  ({} KiB read)\n", audit_phase(data.phase, "en"), data.read_kb);
            last = Some(progress);
        }
        os::sleep(Duration::from_millis(200));
    }
}
