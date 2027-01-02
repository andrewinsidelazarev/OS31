//! Приложение на диске: папка `Name.app` и программа `program.elf` в ней.
use crate::{cache::Cache, hex::Mark, running::Hold, sha256::sha256};
use os::{
    Error, Result,
    abi::*,
    alloc::{format, string::String, vec, vec::Vec},
    files::Files,
    time::Clock,
};

pub struct App {
    /// Настоящий путь папки: все ссылки пройдены.
    pub bundle: String,
    /// Копия, из которой оно прочитано.
    pub copy: Option<Hold>,
    pub image: Vec<u8>,
    pub mark: Mark,
    pub about: About,
    /// Паспорт: `PROGRAMS_PASSPORT`.
    pub papers: String,
    /// Размер и время `program.elf`: по ним видно, что прочитанное ещё годится.
    seen: (u64, u32),
}

/// Описание программы — то, что нужно показать пользователю. Остальное проверит ядро.
#[derive(Default, Debug, PartialEq, Eq)]
pub struct About {
    pub name: String,
    pub text: String,
    pub version: u32,
    /// Сколько памяти может занять, КБ.
    pub memory: u32,
    pub rights: Vec<String>,
    /// О чём оно: одна из `THEMES` или пусто.
    pub theme: &'static str,
}

/// Права, которые пользователь может разрешить приложению с диска. Остальными управляют самой ОС: диски напрямую, настройки, Wi-Fi,
/// обновление, сертификаты. Их у приложения не будет, что бы ни ответил пользователь.
const POSSIBLE: [&str; 10] = ["files", "files.write", "net", "net.listen", "input", "bluetooth.listen", "bluetooth.data", "clock", "wc", "programs"];

/// Темы, по которым «Пуск» раскладывает программы. Список один на всю ОС: иначе у каждого приложения была бы своя группа.
const THEMES: [&str; 7] = ["games", "media", "pictures", "internet", "documents", "tools", "demo"];

impl About {
    /// Право, которого не дают никогда.
    pub fn never(&self, own: bool) -> Option<&str> {
        self.rights.iter().map(String::as_str).find(|right| !POSSIBLE.contains(right) && !(own && self.name == "checkdisk" && *right == "disk.format"))
    }
    pub fn rights(&self) -> String {
        self.rights.join(" ")
    }

    /// Прочесть описание. Слова разделяем точно так же, как ядро (kernel/main/module.cpp), а повторов не прощаем: иначе пользователю
    /// показали бы одно, а ядро прочло другое.
    fn parse(text: &[u8]) -> Result<About> {
        let end = text.iter().position(|&byte| byte == 0).unwrap_or(text.len());
        let text = core::str::from_utf8(&text[..end]).map_err(|_| Error::BAD_MODULE)?;
        let (mut about, mut known) = (About { memory: 1024, ..About::default() }, Vec::new());
        for line in text.split('\n') {
            let mut words = line.split([' ', '\t', '\r']);
            let (key, value) = (words.next().unwrap_or(""), words.next().unwrap_or(""));
            if key.is_empty() || key.starts_with('#') {
                continue;
            }
            if value.is_empty() {
                return Err(Error::BAD_MODULE);
            }
            if !matches!(key, "needs" | "wants" | "provides" | "right") {
                if known.contains(&key) {
                    return Err(Error::BAD_MODULE);
                }
                known.push(key);
            }
            match key {
                "abi" if value.parse::<u32>().is_ok_and(|abi| abi > OS_ABI_VERSION) => return Err(Error::NEWER),
                "name" => about.name = value.into(),
                "about" => about.text = readable(line[key.len()..].trim()),
                "version" => about.version = version(value).ok_or(Error::BAD_MODULE)?,
                "memory" => about.memory = kilobytes(value).ok_or(Error::BAD_MODULE)?,
                "theme" => about.theme = THEMES.into_iter().find(|theme| *theme == value).unwrap_or(""),
                "right" if !about.rights.iter().any(|right| right == value) => about.rights.push(value.into()),
                _ => {}
            }
        }
        let fits = about.name.len() < OS_NAME_SIZE as usize && about.rights().len() < 256;
        if fits && !about.name.is_empty() && about.rights().chars().all(|c| c.is_ascii_graphic() || c == ' ') { Ok(about) } else { Err(Error::BAD_MODULE) }
    }
}

/// Текст, который можно показать: без управляющих букв и без тех, что переставляют буквы на экране.
fn readable(text: &str) -> String {
    let hidden = |c: char| c.is_control() || matches!(c, '\u{200B}'..='\u{200F}' | '\u{2028}'..='\u{202E}' | '\u{2060}'..='\u{206F}' | '\u{FEFF}');
    text.chars().map(|c| if hidden(c) { ' ' } else { c }).collect()
}
fn version(text: &str) -> Option<u32> {
    let parts: Vec<u32> = text.split('.').map(|part| part.parse().ok()).collect::<Option<_>>()?;
    let [major, minor, patch] = parts[..] else { return None };
    (major < 256 && minor < 256 && patch < 256).then_some(major << 16 | minor << 8 | patch)
}
/// «512K» и «4M» — в килобайты.
fn kilobytes(text: &str) -> Option<u32> {
    let (number, unit) = text.split_at_checked(text.len().checked_sub(1)?)?;
    let number: u32 = number.parse().ok()?;
    match unit {
        "K" => Some(number),
        "M" => number.checked_mul(1024),
        _ => Some(text.parse::<u32>().ok()?.div_ceil(1024)),
    }
}

/// Раздел файла ELF: `.osmodule` — описание для ядра, `.osabout` — паспорт. Двух таких быть не должно: ядро взяло бы первый. `read` отдаёт кусок файла — из памяти или
/// прямо с диска: всю программу ради описания читать незачем. Куски небольшие, сколько бы ни обещал испорченный файл.
fn section(size: u64, read: &dyn Fn(usize, usize) -> Result<Vec<u8>>, wanted: &[u8], most: usize) -> Result<Option<Vec<u8>>> {
    const HEAD: usize = 52;
    const ENTRY: usize = 40;
    let half = |bytes: &[u8], at: usize| usize::from(u16::from_le_bytes([bytes[at], bytes[at + 1]]));
    let word = |bytes: &[u8], at: usize| u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]) as usize;
    let piece =
        |at: usize, length: usize, most: usize| if length <= most && at as u64 + length as u64 <= size { read(at, length) } else { Err(Error::BAD_MODULE) };
    let head = piece(0, HEAD, HEAD)?;
    let (table, entry, count, names) = (word(&head, 32), half(&head, 46), half(&head, 48), half(&head, 50));
    if !head.starts_with(b"\x7FELF\x01\x01") || entry != ENTRY || names >= count {
        return Err(Error::BAD_MODULE);
    }
    let table = piece(table, count * ENTRY, 64 * 1024)?;
    let (entries, _) = table.as_chunks::<ENTRY>();
    let names = piece(word(&entries[names], 16), word(&entries[names], 20), 64 * 1024)?;
    let named = |entry: &&[u8; ENTRY]| names.get(word(*entry, 0)..).is_some_and(|name| name.split(|&byte| byte == 0).next() == Some(wanted));
    let mut found = entries.iter().filter(named);
    match (found.next(), found.next()) {
        (Some(entry), None) => piece(word(entry, 16), word(entry, 20), most).map(Some),
        (None, _) => Ok(None),
        _ => Err(Error::BAD_MODULE),
    }
}
fn description(size: u64, read: &dyn Fn(usize, usize) -> Result<Vec<u8>>) -> Result<Vec<u8>> {
    section(size, read, b".osmodule", 4096)?.ok_or(Error::BAD_MODULE)
}
/// Паспорт — рассказ программы о себе (`PROGRAMS_PASSPORT`). Он в своём разделе: ядро незнакомых слов в описании не прощает, и программа с паспортом
/// в прежних выпусках ОС не запустилась бы. Испорчен или его нет — остаётся то, что есть в описании: на запуск он не влияет.
fn passport(about: &About, text: Option<Vec<u8>>) -> String {
    let [_, major, minor, patch] = about.version.to_be_bytes();
    let mut out = format!("name {}\nversion {major}.{minor}.{patch}\ntheme {}\nabout {}\n", about.name, about.theme, about.text);
    let text = text.and_then(|text| String::from_utf8(text).ok()).unwrap_or_default();
    for line in text.lines() {
        let (key, value) = line.split_once(' ').unwrap_or((line, ""));
        let good =
            !key.is_empty() && key.len() < 32 && key.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'.' | b'-'));
        // О том, что уже сказано в описании, паспорт говорить не вправе: показали бы одно, а запустили другое.
        if good && !matches!(key, "name" | "version" | "theme" | "about") {
            out += &format!("{key} {}\n", readable(value.trim()));
        }
    }
    out
}

/// Найти приложение по пути, который назвал клиент.
pub fn find(files: &Files, path: &str) -> Result<String> {
    let real = files.real(path)?;
    let name = real.rsplit('/').next().unwrap_or("");
    let ending = name.len().checked_sub(4).and_then(|at| name.get(at..));
    let is_app = name.len() > 4 && ending.is_some_and(|ending| ending.eq_ignore_ascii_case(".app"));
    if is_app { Ok(real) } else { Err(Error::BAD_MODULE) }
}

/// На карте программа и её данные переезжают вместе. Для /data служба files
/// создаст каталог внутри .app при первой записи. До разрешения на запуск
/// (в частности, при чтении паспорта для «Пуска») ничего не перемещаем.
fn data_folder(files: &Files, bundle: &str) -> Result<String> {
    let (folder, name) = bundle.rsplit_once('/').unwrap_or(("", bundle));
    let stem = &name[..name.len() - 4];
    // В /sys/SYSTEM31/APPS обновление удаляет всё, чего нет в выпуске.
    if bundle.starts_with(OWN_APPS) {
        return Ok(format!("/sys/data/{stem}"));
    }
    let inside = format!("{bundle}/data");
    let parent = format!("{folder}/data");
    let old = format!("{parent}/{stem}");
    match files.info_itself(&inside) {
        Ok(info) if info.folder => return Ok(inside),
        Ok(_) => return Ok(old), // У старой программы бывает файл ресурсов с именем data.
        Err(Error::NOT_FOUND) => {}
        Err(why) => return Err(why),
    }
    // Если пользователь перенёс записи ссылкой, сохраняем прежний путь
    // с обычной проверкой прав службы files. Саму ссылку не перемещаем.
    for path in [&parent, &old] {
        match files.info_itself(path) {
            Ok(info) if info.link => return Ok(old.clone()),
            Ok(info) if !info.folder => return Ok(inside),
            Ok(_) => {}
            Err(Error::NOT_FOUND) => return Ok(inside),
            Err(why) => return Err(why),
        }
    }
    // Одно переименование на том же диске. При отказе (например, карта
    // защищена от записи) прежние записи остаются доступны. Ничего не затираем.
    if let Err(why) = files.rename(&old, &inside) {
        os::warn!("cannot move data into {bundle}: {why}");
        return Ok(old);
    }
    Ok(inside)
}
/// Здесь лежат приложения самой ОС.
pub const OWN_APPS: &str = "/sys/SYSTEM31/APPS/";

fn program(folder: &str) -> String {
    format!("{folder}/program.elf")
}
pub fn read(files: &Files, folder: &str) -> Result<Vec<u8>> {
    let file = files.file(&program(folder), FILES_FOR_READ)?;
    if file.size() > u64::from(PROGRAMS_FILE_LIMIT) {
        return Err(Error::TOO_BIG);
    }
    let mut image = Vec::new();
    image.try_reserve_exact(file.size() as usize).map_err(|_| Error::NO_MEMORY)?;
    image.resize(file.size() as usize, 0);
    let got = file.read_at(0, &mut image)?;
    if got == image.len() { Ok(image) } else { Err(Error::IO) }
}

/// По времени файла видно, менялся ли он, только если записан он не сейчас: FAT считает время по две секунды, и вторая запись, сделанная
/// сразу за первой, получит то же самое. Часов у ОС ещё нет — новая запись останется без времени, и её тоже видно.
pub fn settled(modified: u32) -> bool {
    Clock::open().ok().and_then(|clock| clock.now()).is_none_or(|now| now.seconds.abs_diff(modified) > 3)
}

/// Нет файла `program.elf` — значит, это просто папка с похожим именем.
fn no_program(why: Error) -> Error {
    if matches!(why, Error::NOT_FOUND | Error::BAD_VALUE) { Error::BAD_MODULE } else { why }
}
/// Описание и паспорт, без самой программы.
pub fn papers(files: &Files, bundle: &str) -> Result<String> {
    with_file(files, bundle, |size, read| Ok(passport(&About::parse(&description(size, read)?)?, section(size, read, b".osabout", 8192).unwrap_or(None))))
}
/// То же из программы, которая уже в памяти.
pub fn papers_of(image: &[u8]) -> Result<String> {
    let read = |at: usize, length: usize| image.get(at..at + length).map(Vec::from).ok_or(Error::BAD_MODULE);
    let size = image.len() as u64;
    Ok(passport(&About::parse(&description(size, &read)?)?, section(size, &read, b".osabout", 8192).unwrap_or(None)))
}
/// Одно описание, без самой программы.
pub fn glance(files: &Files, bundle: &str) -> Result<(About, u32)> {
    with_file(files, bundle, |size, read| Ok((About::parse(&description(size, read)?)?, size.try_into().unwrap_or(u32::MAX))))
}
fn with_file<T>(files: &Files, bundle: &str, work: impl FnOnce(u64, &dyn Fn(usize, usize) -> Result<Vec<u8>>) -> Result<T>) -> Result<T> {
    let file = files.file(&program(bundle), FILES_FOR_READ).map_err(no_program)?;
    let read = |at: usize, length: usize| {
        let mut piece = vec![0; length];
        let got = file.read_at(at as u64, &mut piece)?;
        if got == length { Ok(piece) } else { Err(Error::IO) }
    };
    work(file.size(), &read)
}

impl App {
    pub fn load(files: &Files, cache: &Cache, bundle: String) -> Result<App> {
        let info = files.info(&program(&bundle)).map_err(no_program)?;
        if info.folder {
            return Err(Error::BAD_MODULE);
        }
        let modified = if settled(info.modified) { info.modified } else { 0 };
        let mut found = None;
        if let Some((hold, mark)) = cache.find(&bundle) {
            match read(files, &format!("{}/app", hold.path())) {
                Ok(image) if sha256(&[&image]) == mark => found = Some((Some(hold), image, mark)),
                _ => cache.spoiled(hold), // копия испорчена: вернёмся к самому приложению
            }
        }
        let (copy, image, mark) = match found {
            Some(found) => found,
            None => {
                let image = read(files, &bundle)?;
                let mark = sha256(&[&image]);
                (None, image, mark)
            }
        };
        let read = |at: usize, length: usize| image.get(at..at + length).map(Vec::from).ok_or(Error::BAD_MODULE);
        let about = About::parse(&description(image.len() as u64, &read)?)?;
        let papers = papers_of(&image)?;
        Ok(App { bundle, copy, image, mark, about, papers, seen: (info.size, modified) })
    }
    /// На диске всё ещё то, что прочитано? Время неизвестно или слишком свежее — ответа нет, значит, «нет».
    pub fn is_fresh(&self, files: &Files, bundle: &str) -> bool {
        self.bundle == bundle && self.seen.1 != 0 && files.info(&program(bundle)).is_ok_and(|info| (info.size, info.modified) == self.seen)
    }
    /// Место, по которому служба files откроет приложению /app и /data.
    pub fn place(&self, files: &Files) -> Result<String> {
        let copy = self.copy.as_ref().map_or(String::new(), |hold| format!("{}/app", hold.path()));
        Ok(vec![self.bundle.clone(), copy, data_folder(files, &self.bundle)?].join("\0"))
    }
}
