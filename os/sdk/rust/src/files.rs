//! Файлы: служба `files` (`abi/files.h`). В описании модуля нужно `needs files 2.1`, для ссылок и своих папок `/app` и `/data` — `2.2`.
use crate::{Call, Error, Port, Result, Service, abi::*, exchange::word};
use alloc::{format, string::String, vec, vec::Vec};
use core::time::Duration;

pub struct Files(Service);

/// Временная защита действия, которое прерывает работу ОС. Живёт на отдельном
/// соединении, поэтому закрытие других файлов процесса её не снимает.
#[must_use]
pub struct Guard(Files);

/// Вызывать непосредственно перед действием, даже если окно уже запрашивало guard_info.
/// Сохранять Guard до окончания операции. При BUSY решение принимает пользователь.
pub fn guard(reason: u32) -> Result<Guard> {
    let files = Files::open()?;
    files.0.call(Call::new(FILES_GUARD).args([FILES_GUARD_TAKE, reason, 0, 0]))?;
    Ok(Guard(files))
}

impl Guard {
    /// Перед перезапуском сбросить кэши через то же соединение. Если files
    /// перезапустилась и потеряла защиту, ошибка должна дойти до инициатора.
    pub fn flush(&self) -> Result {
        for volume in self.0.volumes()? {
            if volume.state == FILES_VOLUME_READY && !volume.shelf {
                self.0.flush(&format!("/{}", volume.name))?;
            }
        }
        Ok(())
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        let Self(files) = self;
        // Если ответ потерялся, служба снимет защиту при закрытии соединения.
        let _ = files.0.call(Call::new(FILES_GUARD).args([FILES_GUARD_DROP, 0, 0, 0]));
    }
}

mod diagnostics;
pub use diagnostics::{busy_message, smart_report};

/// Подписи для графической и консольной утилит CheckDisk.
pub fn audit_phase(phase: u32, lang: &str) -> &'static str {
    let phases = match lang {
        "ru" => [
            "Подготовка",
            "Загрузочная запись",
            "Таблицы размещения",
            "Файлы и папки",
            "Поиск потерь",
            "Чтение секторов",
            "Исправление",
            "Готово",
            "Форматирование",
        ],
        "it" => ["Preparazione", "Settore di avvio", "Tabelle", "File e cartelle", "Cluster persi", "Lettura settori", "Correzione", "Fine", "Formattazione"],
        _ => ["Preparing", "Boot record", "Allocation tables", "Files and folders", "Lost clusters", "Reading sectors", "Repairing", "Done", "Formatting"],
    };
    phases.get(phase as usize).copied().unwrap_or(phases[0])
}

pub fn audit_report(volume: &str, a: &files_audit, lang: &str) -> String {
    if a.flags & FILES_AUDIT_SURFACE != 0 {
        return diagnostics::surface_report(volume, a, lang);
    }
    use core::fmt::Write;
    let label = |ru: &'static str, en: &'static str, it: &'static str| match lang {
        "ru" => ru,
        "it" => it,
        _ => en,
    };
    let fat = a.system == FILES_FAT32;
    let kind = if fat { "FAT32" } else { "exFAT" };
    let formatting = a.flags & FILES_AUDIT_FORMAT != 0;
    let state = if formatting && a.status < 0 {
        label("Ошибка форматирования или проверки", "Format or verification failed", "Errore di formattazione o verifica")
    } else if a.status == OS_E_STOPPED {
        label("Отменено", "Cancelled", "Annullato")
    } else if a.status < 0 {
        label("Проверка прервана", "Check failed", "Verifica interrotta")
    } else if a.done == 0 {
        audit_phase(a.phase, lang)
    } else if a.complete == 0 {
        label("Неполная проверка", "Incomplete check", "Verifica incompleta")
    } else if a.fixed != 0 {
        label("Счётчик исправлен", "Counter repaired", "Contatore corretto")
    } else if a.errors != 0 || a.warnings != 0 {
        label("Есть замечания", "Issues found", "Problemi rilevati")
    } else if formatting {
        label("Том отформатирован и проверен", "Volume formatted and verified", "Volume formattato e verificato")
    } else {
        label("Ошибок нет", "No errors", "Nessun errore")
    };
    let mode = match (a.flags & FILES_AUDIT_FULL != 0, a.flags & FILES_AUDIT_REPAIR != 0) {
        (true, true) => label("Полная с исправлением", "Full + repair", "Completa con correzione"),
        (false, true) => label("Исправление", "Repair", "Correzione"),
        (true, false) => label("Полная", "Full", "Completa"),
        _ if formatting => label("Быстрое форматирование", "Quick format", "Formattazione rapida"),
        _ => label("Быстрая", "Quick", "Rapida"),
    };
    let mut out = format!("CheckDisk  {volume}  {kind}  {mode}\n{state}\n");
    if a.status < 0 {
        let _ = writeln!(out, "{}  {}", label("Код ОС", "OS status", "Codice OS"), a.status);
    }
    let hint = if fat { "FSInfo" } else { "PercentInUse" };
    let before = if a.fsinfo == u32::MAX || (!fat && a.fsinfo == 255) {
        String::from(label("неизвестно", "unknown", "ignoto"))
    } else {
        format!("{}", a.fsinfo)
    };
    if a.complete != 0 && a.clusters != 0 && a.free <= a.clusters && (a.fixed != 0 || a.fsinfo_errors != 0) {
        let expected = if fat { a.free } else { ((a.clusters - a.free) as u64 * 100 / a.clusters as u64) as u32 };
        if a.fixed != 0 {
            let _ = writeln!(out, "{hint}  {before} -> {expected}");
        } else {
            let by = if fat { label("по FAT", "FAT count", "da FAT") } else { label("по карте", "bitmap", "da bitmap") };
            let _ = writeln!(out, "{hint}  {before}   ·   {by}  {expected}");
        }
    }
    if a.flags & FILES_AUDIT_REPAIR != 0 && a.fixed == 0 {
        let why = if a.status < 0 {
            label("Исправление не подтверждено", "No repairs confirmed", "Nessuna correzione confermata")
        } else if a.errors != 0 || a.warnings != 0 || a.complete == 0 {
            label("Запись пропущена", "Write skipped", "Scrittura omessa")
        } else {
            label("Изменений нет", "No changes made", "Nessuna modifica")
        };
        let _ = writeln!(out, "{why}");
    }
    let mut row = |name: &str, n: u64| {
        let _ = writeln!(out, "{name}  {n}");
    };
    row(label("Ошибки", "Errors", "Errori"), a.errors as u64);
    row(label("Предупреждения", "Warnings", "Avvisi"), a.warnings as u64);
    row(label("Исправлено", "Repaired", "Correzioni"), a.fixed as u64);
    row(label("Размер сектора, байт", "Sector bytes", "Byte per settore"), a.sector_size as u64);
    row(label("Секторов", "Sectors", "Settori"), a.total_sectors as u64);
    row(label("Кластер, байт", "Cluster bytes", "Byte per cluster"), a.cluster_size as u64);
    row(label("Кластеров", "Clusters", "Cluster"), a.clusters as u64);
    if a.complete != 0 {
        row(label("Свободных", "Free clusters", "Cluster liberi"), a.free as u64);
        row(label("Свободно, байт", "Free bytes", "Byte liberi"), a.free as u64 * a.cluster_size as u64);
        row(label("Файлов", "Files", "File"), a.files as u64);
        row(label("Папок с корнем", "Folders incl. root", "Cartelle con radice"), a.dirs as u64);
        row(label("В файлах, байт", "File bytes", "Byte nei file"), (a.bytes_hi as u64) << 32 | a.bytes_lo as u64);
        row(label("Потерянных", "Lost clusters", "Cluster persi"), a.lost as u64);
    }
    row(label("Плохих кластеров", "Bad clusters", "Cluster danneggiati"), a.bad as u64);
    row(label("Пересечений", "Cross-links", "Incroci"), a.cross_links as u64);
    row(label("Циклов", "Loops", "Cicli"), a.cycles as u64);
    row(label("Ошибок цепочек", "Broken chains", "Catene interrotte"), a.broken as u64);
    row(label("Ошибок размеров", "Size errors", "Errori dimensioni"), a.sizes as u64);
    row(label("Ошибок имён", "Name errors", "Errori nomi"), a.names as u64);
    row(label("Расхождений FAT, секторов", "Mismatched FAT sectors", "Settori FAT diversi"), a.mismatch as u64);
    row(label("Ошибок загрузки", "Boot record errors", "Errori di avvio"), a.boot_errors as u64);
    if !fat {
        row(label("Ошибок карты занятости", "Bitmap errors", "Errori bitmap"), a.bitmap_errors as u64);
        row(label("Ошибок таблицы регистра", "Upcase errors", "Errori maiuscole"), a.upcase_errors as u64);
    }
    if a.dirty != 0 {
        row(label("Том не закрыт", "Dirty volume", "Volume non chiuso"), a.dirty as u64);
    }
    if a.first_cluster != 0 {
        row(label("Первый проблемный кластер", "First affected cluster", "Primo cluster anomalo"), a.first_cluster as u64);
    }
    if a.first_issue != u32::MAX {
        row(label("Первый сектор с ошибкой", "First affected sector", "Primo settore anomalo"), a.first_issue as u64);
    }
    if a.flags & FILES_AUDIT_FULL != 0 || a.unreadable != 0 {
        row(label("Нечитаемых секторов", "Unreadable sectors", "Settori illeggibili"), a.unreadable as u64);
        if a.first_bad != u32::MAX {
            row(label("Первый нечитаемый", "First unreadable", "Primo illeggibile"), a.first_bad as u64);
        }
    }
    row(label("Прочитано, КиБ", "Read, KiB", "Letti, KiB"), a.read_kb as u64);
    row(label("Время, мс", "Time, ms", "Tempo, ms"), a.elapsed_ms as u64);
    if a.fixed == 0 && (a.fsinfo_errors == 0 || a.complete == 0) {
        let _ = writeln!(out, "{hint}  {before}");
    }
    out
}

/// Что лежит по пути.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Info {
    pub folder: bool,
    /// Это сама символическая ссылка: так её показывают `list` и `info_itself`.
    pub link: bool,
    /// Признаки: `FILES_READ_ONLY`, `FILES_HIDDEN`, `FILES_SYSTEM`.
    pub marks: u32,
    pub size: u64,
    /// Когда изменён: секунды с 1970 года по Гринвичу; 0 — неизвестно.
    pub modified: u32,
}
impl Info {
    fn new(kind: u32, size: u64, modified: u32) -> Info {
        Info { folder: kind & FILES_KIND == FILES_IS_FOLDER, link: kind & FILES_KIND == FILES_IS_LINK, marks: kind & !FILES_KIND, size, modified }
    }
}

/// Том: `/sys`, `/evo` и другие.
#[derive(Clone, Debug)]
pub struct Volume {
    /// Имя без черты.
    pub name: String,
    /// Метка, которую дал пользователь.
    pub label: String,
    /// Название диска.
    pub device: String,
    /// `FILES_VOLUME_READY` и другие.
    pub state: u32,
    /// `FILES_FAT32` и другие.
    pub system: u32,
    pub read_only: bool,
    /// Читает меньше мегабайта в секунду.
    pub slow: bool,
    /// Это не диск, а полка: папки и ссылки на файлы других дисков.
    pub shelf: bool,
    pub kbytes: u32,
}

/// Как открыть файл: сложить `FILES_FOR_READ`, `FILES_FOR_WRITE`, `FILES_CREATE`, `FILES_NEW`, `FILES_EMPTY`, `FILES_ITSELF`, `FILES_OUTSIDE`.
pub type How = u32;

fn wide(low: u32, high: u32) -> u64 {
    u64::from(high) << 32 | u64::from(low)
}

/// Дописать в ответ на `FILES_LIST` одну запись, `struct files_entry`: так отвечают полки и архивы. `false` — в `room` байтов она не поместится.
pub fn entry(out: &mut Vec<u8>, room: usize, name: &str, folder: bool, size: u64, modified: u32) -> bool {
    let end = out.len() + (core::mem::size_of::<files_entry>() + name.len() + 1).next_multiple_of(4);
    if end > room {
        return false;
    }
    out.extend(((end - out.len()) as u16).to_le_bytes());
    out.extend((if folder { FILES_IS_FOLDER } else { FILES_IS_FILE } as u16).to_le_bytes());
    for number in [size as u32, (size >> 32) as u32, modified] {
        out.extend(number.to_le_bytes());
    }
    out.extend(name.as_bytes());
    out.resize(end, 0);
    true
}

impl Files {
    pub fn open() -> Result<Files> {
        Service::open("files").map(Files)
    }
    /// Кто препятствует прерыванию работы системы. Снимок для диалога, без захвата.
    pub fn guard_info(&self) -> Result<Option<files_guard>> {
        match self.0.read::<files_guard>(Call::new(FILES_GUARD).args([FILES_GUARD_LOOK, 0, 0, 0])) {
            Err(Error::NOT_FOUND) => Ok(None),
            Ok(info) if info.count == 0 || info.name[0] == 0 || (info.can_stop != 0 && info.cookie == 0) => Err(Error::BAD_VALUE),
            info => info.map(Some),
        }
    }
    /// Попросить остановить именно показанную проверку. Даже после успеха нужно дождаться освобождения.
    pub fn guard_stop(&self, cookie: u32) -> Result {
        self.0.call(Call::new(FILES_GUARD).args([FILES_GUARD_STOP, cookie, 0, 0])).map(drop)
    }
    /// Открыть файл. Закроется сам.
    pub fn file(&self, path: &str, how: How) -> Result<File<'_>> {
        let answer = self.0.call(Call::new(FILES_OPEN).args([how, 0, 0, 0]).send(path.as_bytes()))?;
        Ok(File { files: self, number: answer.ret[0], size: wide(answer.ret[1], answer.ret[2]) })
    }
    /// Прочитать файл целиком. Памяти на него нет — `NO_MEMORY`, а не падение программы.
    pub fn read(&self, path: &str) -> Result<Vec<u8>> {
        self.read_most(path, usize::MAX)
    }
    /// То же, но файл больше `most` байтов не читать вовсе: `TOO_BIG`. Для файла, который выбрал человек: по ошибке он укажет и на фильм.
    pub fn read_most(&self, path: &str, most: usize) -> Result<Vec<u8>> {
        let file = self.file(path, FILES_FOR_READ)?;
        let size = usize::try_from(file.size).ok().filter(|size| *size <= most).ok_or(Error::TOO_BIG)?;
        crate::fits(size)?;
        let mut data = vec![0; size];
        let got = file.read_at(0, &mut data)?;
        data.truncate(got);
        Ok(data)
    }
    pub fn info(&self, path: &str) -> Result<Info> {
        self.look(path, 0)
    }
    /// То же, но если путь кончается ссылкой, рассказать о ней самой, а не о том, на что она указывает.
    pub fn info_itself(&self, path: &str) -> Result<Info> {
        self.look(path, FILES_ITSELF)
    }
    /// Лежит ли `path` в архиве: настоящий путь самого архива и путь внутри него, «ELITE/readme.txt». Второй пуст — `path` и есть файл на диске, архив он
    /// или нет. `None` — это папка на диске.
    pub fn archive_of(&self, path: &str) -> Result<Option<(String, String)>> {
        let real = self.real(path)?;
        let mut end = real.len();
        loop {
            // Служба смотрит только на сам диск, а на нём архив — файл, и внутри него ничего нет.
            match self.look(&real[..end], FILES_OUTSIDE) {
                Ok(info) if info.folder => return Ok(None),
                Ok(_) => return Ok(Some((real[..end].into(), real[end..].trim_start_matches('/').into()))),
                Err(Error::NOT_FOUND) => {}
                Err(why) => return Err(why),
            }
            end = real[..end].rfind('/').filter(|&cut| cut != 0).ok_or(Error::NOT_FOUND)?;
        }
    }
    fn look(&self, path: &str, how: How) -> Result<Info> {
        let answer = self.0.call(Call::new(FILES_STAT).args([how, 0, 0, 0]).send(path.as_bytes()))?;
        Ok(Info::new(answer.ret[0], wide(answer.ret[1], answer.ret[2]), answer.ret[3]))
    }
    /// Всё, что лежит в папке.
    pub fn list(&self, path: &str) -> Result<Vec<(String, Info)>> {
        let mut found = Vec::new();
        self.each(path, |name, info| found.push((name.into(), info))).map(|()| found)
    }
    /// То же, но по одному: в папке может быть и больше, чем поместится в памяти.
    pub fn each(&self, path: &str, mut take: impl FnMut(&str, Info)) -> Result {
        let (mut from, mut buffer) = (0, vec![0; 16384]);
        loop {
            let answer = self.0.call(Call::new(FILES_LIST).args([from, 0, 0, 0]).send(path.as_bytes()).receive(&mut buffer))?;
            let mut rest = &buffer[..answer.size];
            // Запись — это files_entry: размер записи, вид, 64-битный размер файла, время, имя с нулём.
            while let Some((head, _)) = rest.split_first_chunk::<16>() {
                let half = |at: usize| u16::from_le_bytes([head[at], head[at + 1]]);
                let whole = |at: usize| u32::from_le_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]);
                let entry = rest.get(..usize::from(half(0))).ok_or(Error::IO)?;
                let name = entry.get(16..).ok_or(Error::IO)?;
                take(word(name), Info::new(u32::from(half(2)), wide(whole(4), whole(8)), whole(12)));
                rest = &rest[entry.len()..];
            }
            from = answer.ret[0];
            if from == 0 {
                return Ok(());
            }
        }
    }
    /// Новый файл рядом с `path` и путь к нему. Пишут в него, а когда он готов, `replace` ставит его на место `path`: прервали — прежний цел.
    /// Имя такое, какого в этой папке ещё нет. Чужой файл не пострадает, даже если назван похоже.
    pub fn fresh(&self, path: &str) -> Result<(File<'_>, String)> {
        self.aside(path, |part| self.file(part, FILES_FOR_WRITE | FILES_CREATE | FILES_NEW))
    }
    /// То же для ссылки: `~1.part`, `~2.part` — первое имя, под которым `make` смогла создать.
    pub fn aside<T>(&self, path: &str, make: impl Fn(&str) -> Result<T>) -> Result<(T, String)> {
        let folder = path.rsplit_once('/').map_or("", |(folder, _)| folder);
        for number in 1..100 {
            let part = format!("{folder}/~{number}.part");
            match make(&part) {
                Err(Error::EXISTS) => {}
                done => return done.map(|made| (made, part)),
            }
        }
        Err(Error::EXISTS)
    }
    /// Создать символическую ссылку `path`, которая ведёт в `target`: полный путь или путь от папки самой ссылки. Цели может ещё не быть.
    pub fn link(&self, path: &str, target: &str) -> Result {
        self.0.call(Call::new(FILES_LINK).send([path, target].join("\0").as_bytes())).map(drop)
    }
    /// Тот же путь, но все ссылки уже пройдены.
    pub fn real(&self, path: &str) -> Result<String> {
        self.way(path, 0)
    }
    /// Настоящее место имени `path`: ссылки в пути к папке пройдены, а само имя — как есть, даже если это ссылка. Маленькими буквами: диски их
    /// от больших не отличают, и места сравнивают именно так.
    pub fn place(&self, path: &str) -> Result<String> {
        let (folder, name) = path.rsplit_once('/').ok_or(Error::BAD_VALUE)?;
        Ok(format!("{}/{name}", self.real(folder)?).to_lowercase())
    }
    /// Ведёт ли ярлык `from` туда, куда его самого хотят положить. Положить нельзя: он стёр бы свой же файл и вёл бы на самого себя.
    pub fn leads_to(&self, from: &str, to: &str) -> bool {
        self.info_itself(from).is_ok_and(|info| info.link) && self.real(from).is_ok_and(|real| self.place(to).is_ok_and(|place| real.to_lowercase() == place))
    }
    /// Куда ведёт ссылка — как это записано в ней самой.
    pub fn target(&self, path: &str) -> Result<String> {
        self.way(path, FILES_ITSELF)
    }
    fn way(&self, path: &str, how: How) -> Result<String> {
        let mut text = vec![0; 1024];
        let answer = self.0.call(Call::new(FILES_REAL).args([how, 0, 0, 0]).send(path.as_bytes()).receive(&mut text))?;
        text.truncate(answer.size);
        String::from_utf8(text).map_err(|_| Error::IO)
    }
    /// Удалить файл, ссылку или пустую папку.
    pub fn remove(&self, path: &str) -> Result {
        self.0.call(Call::new(FILES_REMOVE).send(path.as_bytes())).map(drop)
    }
    /// Переименовать. Файл, который уже носит новое имя, заменяется целиком — на этом держится надёжная запись.
    pub fn rename(&self, from: &str, to: &str) -> Result {
        self.0.call(Call::new(FILES_RENAME).send([from, to].join("\0").as_bytes())).map(drop)
    }
    /// Поставить готовый файл `from` на место `to`: им заканчивается надёжная запись — рядом, под другим именем, а потом подмена. Прежний файл
    /// в этот миг может кто-то читать, хотя бы просмотр папки по сети.
    pub fn replace(&self, from: &str, to: &str) -> Result {
        self.patiently(|| self.rename(from, to))
    }
    /// Удалить или переименовать файл, который кто-то читает, нельзя: «занято». Чтение обычно недолгое — архив, например, держат ещё секунду после
    /// того, как из него вышли, — и мы его пережидаем.
    pub fn patiently(&self, action: impl Fn() -> Result) -> Result {
        for _ in 0..40 {
            match action() {
                Err(Error::BUSY) => crate::sleep(Duration::from_millis(50)),
                other => return other,
            }
        }
        action()
    }
    /// Записать, когда файл изменён (секунды с 1970 года) и его признаки. `None` — оставить как есть.
    pub fn set(&self, path: &str, modified: Option<u32>, marks: Option<u32>) -> Result {
        self.put(path, modified, marks, 0)
    }
    /// То же, но у самой ссылки.
    pub fn set_itself(&self, path: &str, modified: Option<u32>, marks: Option<u32>) -> Result {
        self.put(path, modified, marks, FILES_ITSELF)
    }
    fn put(&self, path: &str, modified: Option<u32>, marks: Option<u32>, how: How) -> Result {
        let what = how | if modified.is_some() { FILES_SET_TIME } else { 0 } | if marks.is_some() { FILES_SET_MARKS } else { 0 };
        self.0.call(Call::new(FILES_SET).args([what, modified.unwrap_or(0), marks.unwrap_or(0), 0]).send(path.as_bytes())).map(drop)
    }
    pub fn create_folder(&self, path: &str) -> Result {
        self.0.call(Call::new(FILES_FOLDER).send(path.as_bytes())).map(drop)
    }
    /// Все тома: и те, которые можно открыть, и те, где нет носителя.
    pub fn volumes(&self) -> Result<Vec<Volume>> {
        let mut found = Vec::new();
        loop {
            let mut view = [0; core::mem::size_of::<files_volume>()];
            match self.0.call(Call::new(FILES_VOLUME).args([found.len() as u32, 0, 0, 0]).receive(&mut view)) {
                Err(Error::NOT_FOUND) => return Ok(found),
                Err(error) => return Err(error),
                Ok(_) => {}
            }
            let field = |at: usize| u32::from_le_bytes([view[at], view[at + 1], view[at + 2], view[at + 3]]);
            let text = |from: usize, size: usize| String::from(word(&view[from..from + size]));
            found.push(Volume {
                state: field(0),
                system: field(4),
                read_only: field(8) & FILES_VOLUME_READ_ONLY != 0,
                slow: field(8) & FILES_VOLUME_SLOW != 0,
                shelf: field(8) & FILES_VOLUME_SHELF != 0,
                kbytes: field(12),
                name: text(16, 32),
                label: text(48, 48),
                device: text(96, 48),
            });
        }
    }
    /// Готовые диски, без полок: тому, кто обходит все файлы, на полки незачем — на них ссылки туда, где он и так побывает.
    pub fn disks(&self) -> Result<Vec<Volume>> {
        let mut all = self.volumes()?;
        all.retain(|volume| volume.state == FILES_VOLUME_READY && !volume.shelf);
        Ok(all)
    }
    /// Принести полку: тома `names`, о которых служба files будет спрашивать в `port` вызовами `shelf.h`. Нужно право `disk.source`.
    pub fn shelf(&self, names: &[&str], port: &Port) -> Result<u32> {
        self.0.call(Call::new(FILES_SHELF).send(names.join("\0").as_bytes()).events_to(port)).map(|answer| answer.ret[0])
    }
    /// Показывать, что внутри файлов: служба files будет спрашивать в `port` вызовами `inside.h`. Нужно право `disk.source`.
    pub fn inside(&self, port: &Port) -> Result<u32> {
        self.0.call(Call::new(FILES_INSIDE).events_to(port)).map(|answer| answer.ret[0])
    }
    /// Настоящий путь того, что стоит на полке; любой другой путь — он сам. Нужен тому, кто путь запоминает: полка — это сегодняшний
    /// список, и завтра та же песня может называться на ней иначе.
    pub fn from_shelf(&self, path: String) -> String {
        if self.on_shelf(&path) { self.real(&path).unwrap_or(path) } else { path }
    }
    /// Лежит ли это на полке, а не на настоящем диске.
    pub fn on_shelf(&self, path: &str) -> bool {
        let volume = path.split('/').nth(1).unwrap_or("");
        self.volumes().is_ok_and(|all| all.iter().any(|one| one.shelf && one.name == volume))
    }
    /// Системные папки одного рода на всех дисках: `kind` — `FORMATS`, `FONTS`… Всё большое лежит в папке `SYSTEM31/<род>`, и на
    /// каком диске — всё равно: во flash платы места мало, поэтому ОС ищет такую папку на каждом готовом диске. Диск самой ОС
    /// (`/sys`) — первым: что лежит на нём, главнее того, что на картах.
    pub fn system_folders(&self, kind: &str) -> Vec<String> {
        let ready = self.disks().unwrap_or_default().into_iter();
        let mut found: Vec<String> = ready.map(|volume| alloc::format!("/{}/SYSTEM31/{kind}", volume.name)).collect();
        found.retain(|path| self.info(path).is_ok_and(|info| info.folder));
        found.sort_by_key(|path| !path.starts_with("/sys/"));
        found
    }
    /// Спросить диск тома, на месте ли носитель. Что вышло, покажет `volumes`.
    pub fn check(&self, volume: &str) -> Result {
        self.0.call(Call::new(FILES_CHECK).send(volume.as_bytes())).map(drop)
    }
    /// Размер тома и свободное место, КБ.
    pub fn space(&self, path: &str) -> Result<(u32, u32)> {
        self.0.call(Call::new(FILES_SPACE).send(path.as_bytes())).map(|answer| (answer.ret[0], answer.ret[1]))
    }
    /// Дождаться, пока всё записанное на том ляжет на носитель.
    pub fn flush(&self, volume: &str) -> Result {
        self.0.call(Call::new(FILES_FLUSH).send(volume.as_bytes())).map(drop)
    }
    /// Снимок блокировки тома (files 2.7). Открытые файлы мешают началу проверки
    /// и форматирования, но сами по себе не мешают просмотру папки.
    pub fn busy(&self, volume: &str, include_open: bool) -> Result<files_busy> {
        let how = if include_open { FILES_BUSY_INCLUDE_OPEN } else { 0 };
        let owner: files_busy = self.0.read(Call::new(FILES_BUSY).args([how, 0, 0, 0]).send(volume.as_bytes()))?;
        if owner.name[0] == 0 || !matches!(owner.operation, FILES_BUSY_CHECK..=FILES_BUSY_WRITE) {
            return Err(Error::NOT_FOUND);
        }
        Ok(owner)
    }
    /// Прочитать S.M.A.R.T. физического устройства. Поддержка и состояние указаны в state.
    pub fn smart(&self, volume: &str) -> Result<block_smart> {
        self.0.read(Call::new(FILES_SMART).send(volume.as_bytes()))
    }
    /// Читать с нулевого до последнего сектора физического устройства, включая все его разделы.
    pub fn surface_start(&self, volume: &str) -> Result<u32> {
        self.0.call(Call::new(FILES_AUDIT_START).args([FILES_AUDIT_SURFACE, 0, 0, 0]).send(volume.as_bytes())).map(|answer| answer.ret[0])
    }
    /// Быстрый тест (files 2.7). Читаются только выбранные участки. Поле complete относится к выборке.
    pub fn surface_sample(&self, volume: &str) -> Result<u32> {
        let flags = FILES_AUDIT_SURFACE | FILES_AUDIT_SAMPLE;
        self.0.call(Call::new(FILES_AUDIT_START).args([flags, 0, 0, 0]).send(volume.as_bytes())).map(|answer| answer.ret[0])
    }
    /// Проверить том до подтверждения. Не записывает на диск. Билет действует 120 с на этом соединении.
    pub fn format_prepare(&self, volume: &str, system: u32, label: &str) -> Result<u32> {
        if !matches!(system, FILES_FAT32 | FILES_EXFAT) || label.len() > 11 || label.trim() != label {
            return Err(Error::BAD_VALUE);
        }
        let mut args = [system, 0, 0, 0];
        for (i, ch) in label.bytes().enumerate() {
            if !ch.is_ascii_alphanumeric() && !matches!(ch, b' ' | b'_' | b'-') {
                return Err(Error::BAD_VALUE);
            }
            args[1 + i / 4] |= u32::from(ch.to_ascii_uppercase()) << (8 * (i % 4));
        }
        self.0.call(Call::new(FILES_FORMAT_PREPARE).args(args).send(volume.as_bytes())).map(|answer| answer.ret[0])
    }
    /// Уничтожает содержимое тома! Вызывать только после явного подтверждения, затем ждать audit_poll().done.
    pub fn format_start(&self, volume: &str, ticket: u32) -> Result<u32> {
        self.0.call(Call::new(FILES_FORMAT_START).args([ticket, 0, 0, 0]).send(volume.as_bytes())).map(|answer| answer.ret[0])
    }
    /// Проверка раздела FAT32 или exFAT, files 2.5. Для исправления нужно согласие пользователя.
    pub fn audit_start(&self, volume: &str, full: bool, repair: bool) -> Result<u32> {
        let flags = (full as u32) * FILES_AUDIT_FULL | (repair as u32) * FILES_AUDIT_REPAIR;
        self.0.call(Call::new(FILES_AUDIT_START).args([flags, 0, 0, 0]).send(volume.as_bytes())).map(|answer| answer.ret[0])
    }
    pub fn audit_poll(&self, volume: &str, token: u32) -> Result<files_audit> {
        self.0.read(Call::new(FILES_AUDIT_POLL).args([token, 0, 0, 0]).send(volume.as_bytes()))
    }
    pub fn audit_cancel(&self, volume: &str, token: u32) -> Result {
        self.0.call(Call::new(FILES_AUDIT_CANCEL).args([token, 0, 0, 0]).send(volume.as_bytes())).map(drop)
    }
}

/// Открытый файл.
pub struct File<'a> {
    files: &'a Files,
    number: u32,
    size: u64,
}
impl File<'_> {
    /// Размер в тот миг, когда файл открыли.
    pub fn size(&self) -> u64 {
        self.size
    }
    /// Быстрое чтение, например для звука и видео. Диск может опустить контрольные суммы
    /// секторов. Не использовать для копирования, индексов и заголовков.
    pub fn read_fast_at(&self, offset: u64, buffer: &mut [u8]) -> Result<usize> {
        let args = [self.number, offset as u32, (offset >> 32) as u32, FILES_READ_FAST];
        self.files.0.call(Call::new(FILES_READ).args(args).receive(buffer)).map(|answer| answer.size)
    }
    /// Точное чтение со смещения. Прочитано меньше просимого — файл кончился.
    pub fn read_at(&self, offset: u64, buffer: &mut [u8]) -> Result<usize> {
        self.files.0.call(self.at(FILES_READ, offset).receive(buffer)).map(|answer| answer.size)
    }
    /// Записать всё со смещения.
    pub fn write_at(&self, offset: u64, data: &[u8]) -> Result {
        let answer = self.files.0.call(self.at(FILES_WRITE, offset).send(data))?;
        if answer.ret[0] as usize == data.len() { Ok(()) } else { Err(Error::IO) }
    }
    /// Где файл лежит на диске: первый блок и сколько их подряд, а ещё размер блока. Нужно право `disk`, а файл открыт только для чтения.
    pub fn pieces(&self) -> Result<(Vec<(u32, u32)>, u32)> {
        let (mut found, mut raw) = (Vec::new(), vec![0; 4096]);
        loop {
            let from = found.len() as u32;
            let answer = self.files.0.call(Call::new(FILES_WHERE).args([self.number, from, 0, 0]).receive(&mut raw))?;
            let word = |half: &[u8]| u32::from_le_bytes([half[0], half[1], half[2], half[3]]);
            found.extend(raw[..answer.size].as_chunks::<8>().0.iter().map(|piece| (word(&piece[..4]), word(&piece[4..]))));
            if answer.ret[0] == 0 {
                return Ok((found, answer.ret[1]));
            }
        }
    }
    pub fn resize(&self, size: u64) -> Result {
        self.files.0.call(self.at(FILES_RESIZE, size)).map(drop)
    }
    /// Дождаться, пока записанное ляжет на диск.
    pub fn sync(&self) -> Result {
        self.files.0.call(self.at(FILES_SYNC, 0)).map(drop)
    }
    /// Закрыть и узнать, всё ли записалось. `drop` тоже закрывает, но об ошибке сказать не может.
    pub fn close(self) -> Result {
        let done = self.files.0.call(self.at(FILES_CLOSE, 0)).map(drop);
        core::mem::forget(self);
        done
    }
    fn at(&self, code: u32, offset: u64) -> Call<'static> {
        Call::new(code).args([self.number, offset as u32, (offset >> 32) as u32, 0])
    }
}
impl Drop for File<'_> {
    fn drop(&mut self) {
        let _ = self.files.0.call(self.at(FILES_CLOSE, 0));
    }
}
