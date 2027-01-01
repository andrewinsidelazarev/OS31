//! Обход дисков — в своём потоке: сначала найти файлы, потом прочитать подписи песен. Первое быстро, второе — минуты.
use crate::{
    Shared,
    index::{Index, Item, Tags, Volume, pack},
    store,
};
use core::time::Duration;
use os::{
    Error, Result, Service,
    abi::*,
    alloc::{collections::BTreeMap, format, string::String, sync::Arc, vec, vec::Vec},
    evorun,
    files::{Files, Info},
    formats::Formats,
    info, music,
    passport::Passport,
    playlist,
};

/// Глубже этого папок не бывает: дальше — чья-то ошибка.
const DEEPEST: usize = 24;
/// Видео и документы, для которых модуля формата может и не быть. Списки песен называет `os::playlist`.
const VIDEO: &[&str] = &["avi", "mjpg", "mjpeg", "mp4", "m4v", "mkv", "mov", "webm", "mpg", "mpeg", "wmv", "flv", "3gp", "ts", "tgv"];
const DOCUMENTS: &[&str] = &["txt", "text", "md", "nfo", "diz", "htm", "html", "rtf", "pdf", "doc", "docx", "odt", "fb2", "epub"];

/// Какие расширения имён к какому виду относятся. Музыку и картинки называют сами модули форматов: появился новый модуль —
/// появились в списке и его файлы.
#[derive(Default, PartialEq, Eq)]
pub struct Kinds(BTreeMap<String, u32>);
impl Kinds {
    /// `None` — служба форматов есть, но сейчас не ответила. Принять это за «форматов нет» нельзя: вся музыка пропала бы из списка.
    pub fn learn() -> Option<Kinds> {
        let mut formats = Err(Error::ABSENT);
        for _ in 0..5 {
            formats = Formats::open().and_then(|formats| formats.list());
            if matches!(formats, Ok(_) | Err(Error::ABSENT)) {
                break;
            }
            os::sleep(Duration::from_millis(200));
        }
        let formats = match formats {
            Ok(formats) => formats,
            Err(Error::ABSENT) => Vec::new(), // её выключили: остаются программы и документы
            Err(_) => return None,
        };
        let mut all = BTreeMap::new();
        for format in formats {
            let kind = match format.kind {
                FORMATS_PICTURE => LIBRARY_PICTURES,
                FORMATS_SOUND => LIBRARY_MUSIC,
                FORMATS_VIDEO => LIBRARY_VIDEO,
                _ => continue, // среди текстов — и программы, и настройки: документы названы здесь
            };
            all.extend(format.names.into_iter().map(|name| (name, kind)));
        }
        for (names, kind) in [(VIDEO, LIBRARY_VIDEO), (DOCUMENTS, LIBRARY_DOCUMENTS), (playlist::NAMES, LIBRARY_PLAYLISTS)] {
            for name in names {
                all.entry((*name).into()).or_insert(kind);
            }
        }
        Some(Kinds(all))
    }
    fn of(&self, name: &str) -> Option<u32> {
        if evorun::kind(name) != 0 {
            return Some(LIBRARY_PROGRAMS);
        }
        let (_, extension) = name.rsplit_once('.')?;
        self.0.get(&extension.to_lowercase()).copied()
    }
}

/// Папка приложения: внутрь не заходим, само оно — программа.
pub fn is_app(name: &str) -> bool {
    name.len() > 4 && name.is_char_boundary(name.len() - 4) && name[name.len() - 4..].eq_ignore_ascii_case(".app")
}
/// Папка программ самой ОС: «Музыка», «Просмотр» и другие. Она есть на диске ОС и может быть на любом другом. Всё остальное в `SYSTEM31` и
/// на диске ОС — её собственные файлы, а не библиотека человека.
const OWN_APPS: &str = "/SYSTEM31/APPS";

fn passed_by(folder: &str, name: &str, info: &Info) -> bool {
    /// Служебные папки в корне диска: наша; `SYSTEM` — прошивки ESP32-S3, она держит там копии банков и музыки; и папка Windows.
    const SERVICE: [&str; 3] = ["SYSTEM31", "SYSTEM", "System Volume Information"];
    let top = folder.matches('/').count() == 1; // в корне диска
    info.link
        || info.marks & (FILES_HIDDEN | FILES_SYSTEM) != 0
        || name.starts_with('.')
        || top && info.folder && (name.starts_with('$') || SERVICE.iter().any(|service| name.eq_ignore_ascii_case(service)))
}

pub struct Walker {
    shared: &'static Shared,
    files: Files,
    kinds: Kinds,
    /// Служба `programs`: она читает паспорта приложений.
    programs: Option<Service>,
    /// Есть что записать в кэш.
    fresh: bool,
}
impl Walker {
    pub fn new(shared: &'static Shared) -> Result<Walker> {
        Ok(Walker { shared, files: Files::open()?, kinds: Kinds::default(), programs: None, fresh: false })
    }
    pub fn run(&mut self) {
        let mut heard = 0;
        self.shared.bell.wait(heard, os::FOREVER); // первого, кому нужен список
        let old = store::load(&self.files);
        self.shared.change(|index| {
            for mut volume in old {
                volume.here = index.volumes.iter().any(|now| now.here && (&now.name, &now.id) == (&volume.name, &volume.id));
                index.volumes.retain(|now| (&now.name, &now.id) != (&volume.name, &volume.id));
                index.volumes.push(volume);
            }
            index.dress();
        });
        loop {
            heard = self.shared.bell.count();
            self.round();
            if self.shared.bell.count() == heard {
                self.shared.doing(0);
            }
            self.shared.bell.wait(heard, os::FOREVER);
        }
    }
    fn round(&mut self) {
        let Some(kinds) = Kinds::learn() else {
            return info!("the format list is not available; the library stays as it is");
        };
        if kinds != self.kinds {
            self.kinds = kinds;
            self.shared.index.lock().volumes.iter_mut().for_each(|volume| volume.stale = true);
        }
        loop {
            let next = self.shared.index.lock().volumes.iter().position(|volume| volume.here && volume.stale);
            let Some(at) = next else { break };
            self.shared.doing(LIBRARY_LOOKING);
            self.volume(at);
        }
        if next_unread(&self.shared.index.lock(), (0, 0)).is_some() {
            self.shared.doing(LIBRARY_READING);
            self.tags();
        }
        if core::mem::take(&mut self.fresh) {
            store::save(&self.files, &self.shared.index);
        }
    }
    /// Обойти один диск. `at` — его место в списке: диски из списка не пропадают, так что оно не сменится.
    fn volume(&mut self, at: usize) {
        let (name, id, old, taste) = {
            let mut index = self.shared.index.lock();
            let taste = index.taste.clone();
            let volume = &mut index.volumes[at];
            volume.stale = false;
            (volume.name.clone(), volume.id.clone(), volume.items.clone(), taste)
        };
        let started = os::clock_us();
        let known: BTreeMap<(&str, &str), &Arc<Item>> = old.iter().map(|item| ((&*item.folder, &*item.name), item)).collect();
        // На диске ОС лежит она сама, а не файлы человека: там ищем только её программы.
        let (mut found, mut folders) = (Vec::new(), if name == "sys" { Vec::new() } else { vec![format!("/{name}")] });
        let own_apps = format!("/{name}{OWN_APPS}");
        folders.push(own_apps.clone());
        while let Some(folder) = folders.pop() {
            let own = folder == own_apps;
            let list = match self.files.list(&folder) {
                Ok(list) => list,
                Err(Error::NO_MEDIA) => return,           // вынули: что знали о нём, то и остаётся
                Err(Error::NOT_FOUND) if own => continue, // программ ОС на этом диске нет — так обычно и бывает
                Err(Error::NOT_FOUND) => continue,        // удалили, пока мы шли к ней
                Err(why) => {
                    // Не прочиталась сейчас — не значит, что файлов в ней больше нет: что знали о них, то и остаётся.
                    info!("{folder} cannot be read: {why}");
                    let inside = |item: &Item| item.folder.strip_prefix(&*folder).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'));
                    found.extend(old.iter().filter(|item| inside(item)).cloned());
                    continue;
                }
            };
            let (from, folder): (usize, Arc<str>) = (found.len(), folder.into());
            let mut inner = Vec::new();
            for (name, info) in &list {
                if passed_by(&folder, name, info) {
                    continue;
                }
                let kind = match info.folder {
                    true if is_app(name) => LIBRARY_PROGRAMS,
                    _ if own => continue, // здесь — только программы
                    true => {
                        if folder.matches('/').count() < DEEPEST {
                            inner.push(format!("{folder}/{name}"));
                        }
                        continue;
                    }
                    false => match self.kinds.of(name) {
                        Some(kind) => kind,
                        None => continue,
                    },
                };
                let before = known.get(&(&*folder, &**name));
                if kind == LIBRARY_PROGRAMS {
                    let item = self.program(&folder, name, info, before);
                    found.push(
                        before
                            .filter(|before| before.same(&item) && before.papers() == item.papers())
                            .map_or_else(|| Arc::new(item.dressed(&id, &taste)), |before| (*before).clone()),
                    );
                    continue;
                }
                let tags = (kind != LIBRARY_MUSIC).then(Arc::default);
                let item = Item::new(kind, &folder, name, info.size, info.modified, tags);
                found.push(before.filter(|before| before.same(&item)).map_or_else(|| Arc::new(item), |before| (*before).clone()));
            }
            inner.reverse();
            folders.append(&mut inner);
            // Диск обходится впервые: показываем найденное, не дожидаясь конца.
            if old.is_empty() && found.len() > from {
                self.shared.change(|index| index.volumes[at].items.extend_from_slice(&found[from..]));
            }
        }
        let same = found.len() == old.len() && found.iter().zip(&old).all(|(a, b)| Arc::ptr_eq(a, b));
        if !same {
            self.fresh = true;
            info!("/{name}: {} files, {} ms", found.len(), (os::clock_us() - started) / 1000);
            self.shared.change(|index| {
                index.volumes[at].items = found;
                if !Arc::ptr_eq(&index.taste, &taste) {
                    index.dress(); // пока мы ходили по диску, человек сменил язык или категорию
                }
            });
        }
    }
    /// Программа: файл самой Evo или папка приложения. У приложения размер и время — его файла `program.elf`: у папки они не меняются, когда
    /// программу заменили новой. Паспорт перечитываем, только если файл стал другим; на диске самой ОС времени у файлов нет, там — всегда.
    fn program(&mut self, folder: &Arc<str>, name: &str, info: &Info, before: Option<&&Arc<Item>>) -> Item {
        let item = |size, modified, papers: String| {
            Item::new(LIBRARY_PROGRAMS, folder, name, size, modified, Some(Arc::new(Tags { album: papers, ..Tags::default() })))
        };
        if !info.folder {
            return item(info.size, info.modified, String::new());
        }
        let path = format!("{folder}/{name}");
        let (size, modified) = self.files.info(&format!("{path}/program.elf")).map_or((0, 0), |info| (info.size, info.modified));
        let known = before.filter(|before| modified != 0 && (before.size, before.modified) == (size, modified) && !before.papers().is_empty());
        item(size, modified, known.map_or_else(|| self.papers(&path), |before| before.papers().into()))
    }
    fn papers(&mut self, path: &str) -> String {
        for _ in 0..2 {
            if self.programs.is_none() {
                self.programs = Service::open("programs").ok();
            }
            let Some(programs) = &self.programs else { break };
            match Passport::of(programs, path) {
                Ok(papers) => return pack(&papers),
                Err(Error::RESTARTED | Error::BAD_HANDLE | Error::ABSENT) => self.programs = None,
                Err(_) => break, // это не программа или её файл испорчен: в списке останется имя папки
            }
        }
        String::new()
    }
    /// Прочитать подписи песен, у которых их ещё нет. Диск при этом занят не больше половины времени: он нужен и другим.
    fn tags(&mut self) {
        let mut from = (0, 0);
        loop {
            let next = next_unread(&self.shared.index.lock(), from); // отдельной строкой: дальше замок нужен свободным
            let Some((at, number, item)) = next else { return };
            from = (at, number + 1);
            let started = os::clock_us();
            let tags = match music::about(&item.path()) {
                Ok(about) => Tags {
                    length: about.length / 1000,
                    title: clean(&about.title),
                    artist: clean(&about.artist),
                    album: clean(&about.album),
                    year: clean(&about.year),
                },
                Err(Error::ABSENT) => return, // модулей форматов не стало
                // Диск вынули или он сейчас не ответил, не хватило памяти: спросим в следующий раз.
                Err(Error::NO_MEDIA | Error::IO | Error::TIMEOUT | Error::NO_MEMORY | Error::RESTARTED | Error::FULL) => continue,
                Err(_) => Tags::default(), // испорчен: останется в списке под именем файла
            };
            let new = Arc::new(item.with(tags));
            // Пока читали подпись, из списка могли удалить другие файлы, и номера сдвинулись, — или удалить этот самый.
            let put = self.shared.change(|index| {
                let items = &mut index.volumes[at].items;
                let place = items.get(number).filter(|now| Arc::ptr_eq(now, &item)).map(|_| number);
                let place = place.or_else(|| items.iter().position(|now| Arc::ptr_eq(now, &item)))?;
                items[place] = new;
                Some(place)
            });
            from = (at, put.map_or(0, |place| place + 1));
            self.fresh = true;
            if self.shared.index.lock().volumes.iter().any(|volume| volume.here && volume.stale) {
                return self.again(); // вставили диск: сначала посмотреть, что на нём
            }
            let took = Duration::from_micros(os::clock_us() - started);
            os::sleep(took.min(Duration::from_millis(500)));
        }
    }
    /// Начать круг сначала: колокол уже звонил, но мы его не ждали.
    fn again(&self) {
        self.shared.bell.ring();
    }
}
fn next_unread(index: &Index, from: (usize, usize)) -> Option<(usize, usize, Arc<Item>)> {
    for (at, volume) in index.volumes.iter().enumerate().skip(from.0).filter(|(_, volume)| volume.here) {
        let skip = if at == from.0 { from.1 } else { 0 };
        if let Some(number) = volume.items.iter().skip(skip).position(|item| item.tags.is_none()) {
            return Some((at, skip + number, volume.items[skip + number].clone()));
        }
    }
    None
}
/// Подпись одной строкой: переводы строк и табуляции в ней ни к чему, а в кэше ими разделены записи.
fn clean(text: &str) -> String {
    text.split(char::is_control).map(str::trim).filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" ")
}

/// Какие диски сейчас на месте: имя и чем этот носитель отличается от другого с тем же именем. `None` — служба files не ответила.
pub fn present(files: &Files) -> Option<Vec<(String, String)>> {
    let ready = |state| matches!(state, FILES_VOLUME_READY | FILES_VOLUME_UNKNOWN);
    let list = files.volumes().ok()?.into_iter().filter(|volume| ready(volume.state) && !volume.shelf);
    Some(list.map(|volume| (volume.name, format!("{} {}", clean(&volume.label), volume.kbytes))).collect())
}
/// Отметить, какие диски на месте. Ответ — появился ли такой, которого не было.
pub fn notice(now: Option<Vec<(String, String)>>, index: &mut Index) -> bool {
    let Some(now) = now else { return false };
    let (mut new, mut gone) = (false, false);
    for volume in &mut index.volumes {
        let here = now.iter().any(|(name, id)| (name, id) == (&volume.name, &volume.id));
        new |= here && !volume.here;
        gone |= !here && volume.here;
        volume.stale |= here && !volume.here;
        volume.here = here;
    }
    for (name, id) in now {
        if !index.volumes.iter().any(|volume| (&volume.name, &volume.id) == (&name, &id)) {
            index.volumes.push(Volume { name, id, here: true, stale: true, items: Vec::new() });
            new = true;
        }
    }
    if new || gone {
        index.change += 1;
    }
    new
}
