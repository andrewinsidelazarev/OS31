//! Файлы, которых нет в самой ОС, но без которых чего-то не сыграть: ОС знает, где они лежат, и по просьбе человека скачивает.
//!
//! С собой она их не возит: права на них у других (решение пользователя 30.12.2026). Поэтому здесь только адрес, размер и контрольная сумма: по
//! ним видно, что пришёл тот самый файл и целиком. Пока сумма не сошлась, под своим именем файл на диске не появляется.
//!
//! Просит программа (`SHELL_NEED`), а спрашивает человека, качает и сверяет оболочка: так вопрос всегда выглядит одинаково.
use crate::work::Done;
use os::{
    Error,
    abi::*,
    alloc::{format, string::String, vec, vec::Vec},
    crc32::crc32,
    download::{self, Grip, Trouble},
    files::Files,
    http::Url,
    worker::Worker,
};

pub struct Known {
    pub name: &'static str,
    /// Папка в `SYSTEM31`, где его ищут.
    pub folder: &'static str,
    /// О чём спросить человека: ключ слов.
    pub about: &'static str,
    /// Архив, в котором он лежит, и имя внутри.
    link: &'static str,
    inside: &'static str,
    size: u64,
    sum: u32,
}
const KNOWN: &[Known] = &[Known {
    name: "YRW801.ROM",
    folder: "SOUNDFONTS",
    about: "spare.yrw801",
    link: "https://www.msxarchive.nl/pub/msx/games/roms/system/Extensions/Moonsound/yrw801.rom.zip",
    inside: "yrw801.rom",
    size: 2_097_152,
    sum: 0x2A9D_8D43,
}];
pub fn known(name: &str) -> Option<&'static Known> {
    KNOWN.iter().find(|known| known.name == name)
}
impl Known {
    /// Уже лежит на каком-нибудь диске.
    pub fn here(&self, files: &Files) -> bool {
        files.system_folders(self.folder).iter().any(|folder| files.info(&format!("{folder}/{}", self.name)).is_ok())
    }
    /// Сколько килобайтов нужно на диске: какое-то время рядом лежат и архив, и сам файл.
    pub fn room(&self) -> u32 {
        (self.size / 1024 * 2) as u32 + 64
    }
    /// Папка, которая для него уже есть и куда он поместится.
    pub fn home(&self, files: &Files) -> Option<String> {
        let volumes = files.volumes().unwrap_or_default();
        let open = |folder: &str| volumes.iter().any(|volume| !volume.read_only && folder.split('/').nth(1) == Some(&volume.name));
        files.system_folders(self.folder).into_iter().find(|folder| open(folder) && self.fits(files, folder))
    }
    pub fn fits(&self, files: &Files, path: &str) -> bool {
        files.space(path).is_ok_and(|(_, free)| free >= self.room())
    }
}

/// Качают минутами, а диски и Wi-Fi нужны всё это время: очередь своя.
pub static SPARE: Worker<(&'static Known, String), Done> = Worker::new();

/// Скачать файл в папку `folder`. Получилось — говорить не о чем: ход показал виджет передачи, а программа увидит файл сама.
pub fn fetch((known, folder): (&'static Known, String), tell: &dyn Fn(Done)) {
    if let Err((key, more)) = bring(known, &folder) {
        tell(Done::Failed(key, more));
    }
}
fn bring(known: &Known, folder: &str) -> Result<(), (&'static str, String)> {
    static GRIP: Grip = Grip::new();
    let disk = |error: Error| ("spare.disk", format!("{folder} ({error})"));
    let files = Files::open().map_err(disk)?;
    let make = |path: &str| match files.create_folder(path) {
        Ok(()) | Err(Error::EXISTS) => Ok(()),
        Err(error) => Err(disk(error)),
    };
    make(folder.rsplit_once('/').map_or("/", |(above, _)| above))?;
    make(folder)?;
    let link = Url::parse(known.link).ok_or_else(|| ("spare.gone", String::from(known.link)))?;
    let host = || link.host.clone();
    let archive = download::fetch(&files, &link, folder, &GRIP).map_err(|trouble| match trouble {
        Trouble::Disk(error) => disk(error),
        Trouble::Broken | Trouble::Stopped => ("spare.broken", host()),
        Trouble::Net(_) => ("spare.net", host()),
        Trouble::Answer(_) | Trouble::Open => ("spare.gone", host()),
    })?;
    let done = unpack(&files, known, &format!("{archive}/{}", known.inside), &format!("{folder}/{}", known.name));
    let _ = files.patiently(|| files.remove(&archive));
    done.map_err(|error| error.map_or_else(|| ("spare.other", host()), disk))
}
/// Достать файл из архива, сверяя сумму. На место он встаёт, только когда всё сошлось. Отказ `None` — дело не в диске: пришло не то, что нужно.
fn unpack(files: &Files, known: &Known, from: &str, to: &str) -> Result<(), Option<Error>> {
    let source = files.file(from, FILES_FOR_READ).ok().filter(|source| source.size() == known.size).ok_or(None)?;
    let (target, part) = files.fresh(to)?;
    let fill = || {
        os::spare(65536)?;
        let (mut block, mut at, mut sum): (Vec<u8>, _, _) = (vec![0; 65536], 0, 0);
        while at < known.size {
            let size = source.read_at(at, &mut block)?;
            if size == 0 {
                return Err(None);
            }
            sum = crc32(sum, &block[..size]);
            target.write_at(at, &block[..size])?;
            at += size as u64;
        }
        if sum == known.sum { Ok(target.close()?) } else { Err(None) }
    };
    let done = fill().and_then(|()| Ok(files.replace(&part, to)?));
    if done.is_err() {
        let _ = files.remove(&part);
    }
    done
}
