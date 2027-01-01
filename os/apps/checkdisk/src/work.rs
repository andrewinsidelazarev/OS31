//! Все обращения к дискам идут в одном рабочем потоке. На время проверки сохраняем
//! подключение к files и номер задания, в том числе пока служба выполняет отмену.
use super::Mode;
use core::{
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use os::{
    Error, Result,
    abi::*,
    alloc::{boxed::Box, format, string::String, vec::Vec},
    files::{Files, Volume},
    worker::Worker,
};

pub static WORK: Worker<Job, Done> = Worker::new();
static STOP: AtomicBool = AtomicBool::new(false);

pub enum Job {
    List,
    Check(Volume, Mode),
    Smart(String),
    Surface(String, bool),
    Prepare(Volume, u32, String),
    Format(Ticket),
    Save(String, String),
}
pub enum Done {
    Listed(Result<Vec<Volume>>),
    Prepared(Result<Ticket>),
    Refreshed(Result<Vec<Volume>>),
    Progress(files_audit),
    Smart(Box<block_smart>),
    Failed(Error),
    Busy(files_busy),
    Saved(Result),
}

/// Билет принадлежит клиенту files. При возврате назад закрываем соединение
/// вместе с билетом, при подтверждении передаём его обратно в рабочий поток.
pub struct Ticket {
    files: Files,
    path: String,
    number: u32,
    pub expires: u64,
}

pub fn protected(disk: &Volume) -> bool {
    let name = disk.name.to_ascii_lowercase();
    let partition = name.strip_prefix("evo-p").is_some_and(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()));
    name == "sys" || name == "evo" || partition || disk.read_only || disk.shelf || !matches!(disk.system, FILES_FAT32 | FILES_EXFAT)
}

pub fn valid_label(label: &str) -> bool {
    label.len() <= 11 && !label.starts_with(' ') && !label.ends_with(' ') && label.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b' ' | b'_' | b'-'))
}

pub fn start(job: Job) {
    STOP.store(false, Ordering::Release);
    WORK.give(job);
}
pub fn cancel() {
    STOP.store(true, Ordering::Release);
}

fn failed(error: Error, volume: &str, include_open: bool) -> Done {
    if error == Error::BUSY
        && let Ok(owner) = Files::open().and_then(|files| files.busy(volume, include_open))
    {
        return Done::Busy(owner);
    }
    Done::Failed(error)
}

pub fn work(job: Job, tell: &dyn Fn(Done)) {
    match job {
        Job::List => tell(Done::Listed(list())),
        Job::Smart(path) => match Files::open().and_then(|files| files.smart(&path)) {
            Ok(data) => tell(Done::Smart(Box::new(data))),
            Err(error) => tell(failed(error, &path, false)),
        },
        Job::Surface(path, sample) => {
            if let Err(error) = surface(&path, sample, tell) {
                tell(failed(error, &path, true));
            }
        }
        Job::Check(disk, mode) => {
            if let Err(error) = check(&disk, mode, tell) {
                tell(failed(error, &format!("/{}", disk.name), true));
            }
        }
        Job::Prepare(disk, system, label) => match prepare(&disk, system, &label) {
            Err(Error::BUSY) => tell(failed(Error::BUSY, &format!("/{}", disk.name), true)),
            result => tell(Done::Prepared(result)),
        },
        Job::Format(ticket) => {
            let path = ticket.path.clone();
            if let Err(error) = format_disk(ticket, tell) {
                tell(failed(error, &path, true));
            }
            tell(Done::Refreshed(list()));
        }
        Job::Save(path, text) => tell(Done::Saved(save(&path, &text))),
    }
}

fn list() -> Result<Vec<Volume>> {
    let files = Files::open()?;
    // У только что подключённого устройства ещё может не быть списка разделов.
    for disk in files.volumes()? {
        if !disk.shelf && disk.system != FILES_LITTLEFS {
            let _ = files.check(&format!("/{}", disk.name));
        }
    }
    let mut disks = files.disks()?;
    disks.retain(|d| matches!(d.system, FILES_FAT12 | FILES_FAT16 | FILES_FAT32 | FILES_EXFAT));
    // FAT12 и FAT16 служат только для выбора физического диска.
    disks.sort_by_key(|d| !matches!(d.system, FILES_FAT32 | FILES_EXFAT));
    Ok(disks)
}

// Не полагаемся на старую строку в окне, если носитель успели заменить.
fn verify(files: &Files, path: &str, disk: &Volume) -> Result {
    files.check(path)?;
    let current = files.disks()?.into_iter().find(|d| d.name == disk.name).ok_or(Error::NO_MEDIA)?;
    if current.read_only {
        return Err(Error::READ_ONLY);
    }
    if current.label != disk.label || current.device != disk.device || current.system != disk.system || current.kbytes != disk.kbytes {
        return Err(Error::CHANGED);
    }
    Ok(())
}

fn prepare(disk: &Volume, system: u32, label: &str) -> Result<Ticket> {
    if protected(disk) {
        return Err(Error::DENIED);
    }
    if !matches!(system, FILES_FAT32 | FILES_EXFAT) || !valid_label(label) {
        return Err(Error::BAD_VALUE);
    }
    let files = Files::open()?;
    let path = format!("/{}", disk.name);
    verify(&files, &path, disk)?;
    let expires = os::clock_us() + 120_000_000;
    let number = files.format_prepare(&path, system, label)?;
    Ok(Ticket { files, path, number, expires })
}

fn format_disk(ticket: Ticket, tell: &dyn Fn(Done)) -> Result {
    let Ticket { files, path, number, expires } = ticket;
    if os::clock_us() >= expires {
        return Err(Error::TIMEOUT);
    }
    let token = files.format_start(&path, number)?;
    poll(&files, &path, token, false, tell)
}

fn check(disk: &Volume, mode: Mode, tell: &dyn Fn(Done)) -> Result {
    let files = Files::open()?;
    let path = format!("/{}", disk.name);
    if mode == Mode::Repair {
        verify(&files, &path, disk)?;
    }
    if STOP.load(Ordering::Acquire) {
        return Err(Error::STOPPED);
    }
    let token = files.audit_start(&path, mode == Mode::Full, mode == Mode::Repair)?;
    poll(&files, &path, token, true, tell)
}

fn surface(path: &str, sample: bool, tell: &dyn Fn(Done)) -> Result {
    let files = Files::open()?;
    if STOP.load(Ordering::Acquire) {
        return Err(Error::STOPPED);
    }
    let token = if sample { files.surface_sample(path)? } else { files.surface_start(path)? };
    poll(&files, path, token, true, tell)
}

fn poll(files: &Files, path: &str, token: u32, cancellable: bool, tell: &dyn Fn(Done)) -> Result {
    let mut stopping = false;
    loop {
        if cancellable && !stopping && STOP.load(Ordering::Acquire) {
            stopping = files.audit_cancel(path, token).is_ok();
        }
        match files.audit_poll(path, token) {
            Ok(data) => {
                tell(Done::Progress(data));
                if data.done != 0 {
                    return Ok(());
                }
            }
            Err(Error::TIMEOUT | Error::BUSY | Error::FULL | Error::NO_MEMORY) if !cancellable => {}
            Err(error) => {
                if cancellable {
                    let _ = files.audit_cancel(path, token);
                }
                return Err(error);
            }
        }
        os::sleep(Duration::from_millis(200));
    }
}

fn save(path: &str, text: &str) -> Result {
    if !path.starts_with('/') || path.ends_with('/') || path.chars().any(char::is_control) {
        return Err(Error::BAD_VALUE);
    }
    let files = Files::open()?;
    let file = files.file(path, FILES_FOR_WRITE | FILES_CREATE | FILES_NEW | FILES_ITSELF)?;
    file.write_at(0, text.as_bytes())?;
    file.sync()?;
    file.close()
}
