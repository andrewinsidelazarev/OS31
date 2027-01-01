//! Что лежит на дисках: файлы, их подписи и выборки из них. Диски здесь никто не читает — этим занят `walk.rs`.
use crate::{themes::Rules, walk::is_app};
use os::{
    abi::*,
    alloc::{borrow::Cow, boxed::Box, collections::BTreeMap, format, string::String, sync::Arc, vec::Vec},
    names::natural,
    passport::Passport,
};

/// Подписи песни. Пустая строка — в файле этого нет.
///
/// У программы здесь то, что она сказала о себе сама и что о ней сказал человек: `title` — имя на языке ОС, `artist` — категория и жанр
/// («games/strategy»), `year` — версия, а `album` — её паспорт, как он прочитан: из него всё это получается заново, если сменился язык или правила.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Tags {
    /// Сколько идёт, секунды; 0 — неизвестно.
    pub length: u32,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub year: String,
}

/// Файл. Не меняется: узнали о нём новое — на его место встаёт другой. Поэтому выборки держат те же самые записи, а не их копии.
pub struct Item {
    pub kind: u8,
    /// Папка, полный путь. Одна на все её файлы.
    pub folder: Arc<str>,
    pub name: Box<str>,
    pub size: u64,
    pub modified: u32,
    /// `None` — ещё не прочитаны. У всего, кроме песен, они сразу пустые.
    pub tags: Option<Arc<Tags>>,
    /// Название, исполнитель, альбом и имя файла строчными буквами: по ним ищут и расставляют.
    low: Box<str>,
}
impl Item {
    pub fn new(kind: u32, folder: &Arc<str>, name: &str, size: u64, modified: u32, tags: Option<Arc<Tags>>) -> Item {
        let mut low = String::new();
        let known = tags.as_deref();
        let title = known.map_or("", |tags| &tags.title);
        // Программу ищут по именам на всех языках и по тегам, а не по словам, которыми подписаны строки паспорта.
        let album = match known.map_or("", |tags| &tags.album) {
            raw if kind == LIBRARY_PROGRAMS => passport(raw).words().into(),
            album => Cow::from(album),
        };
        for part in [if title.is_empty() { name } else { title }, known.map_or("", |tags| &tags.artist), &*album, name] {
            low.extend(part.chars().flat_map(char::to_lowercase));
            low.push('\0');
        }
        Item { kind: kind as u8, folder: folder.clone(), name: name.into(), size, modified, tags, low: low.into() }
    }
    pub fn with(&self, tags: Tags) -> Item {
        Item::new(self.kind.into(), &self.folder, &self.name, self.size, self.modified, Some(Arc::new(tags)))
    }
    pub fn path(&self) -> String {
        [&*self.folder, &*self.name].join("/")
    }
    /// Паспорт программы, как он прочитан. Пусто — это игра Evo или паспорта нет.
    pub fn papers(&self) -> &str {
        self.tags.as_deref().map_or("", |tags| &tags.album)
    }
    /// Приложение этой ОС, а не программа самой Evo.
    pub fn os31(&self) -> bool {
        is_app(&self.name)
    }
    /// Категория и жанр программы.
    pub fn theme(&self) -> (&str, &str) {
        self.part(1).split_once('/').unwrap_or((self.part(1), ""))
    }
    /// Та же программа под именем на этом языке и в той категории, где ей место. `disk` — метка и размер её диска.
    pub fn dressed(&self, disk: &str, taste: &Taste) -> Item {
        let papers = passport(self.papers());
        let own = papers.get("theme");
        let own = if own.is_empty() { String::new() } else { format!("{own}/{}", papers.get("genre")) };
        let path = self.path();
        let place = path.get(1..).and_then(|path| path.find('/')).map_or("", |at| &path[at + 1..]);
        self.with(Tags {
            length: 0,
            title: papers.title(&taste.language).into(),
            artist: taste.rules.of(disk, place, &own),
            album: self.papers().into(),
            year: papers.get("version").into(),
        })
    }
    /// Тот же ли это файл, что и раньше: тогда подписи можно не перечитывать.
    pub fn same(&self, other: &Item) -> bool {
        (self.size, self.modified, self.kind) == (other.size, other.modified, other.kind) && self.name == other.name && self.folder == other.folder
    }
    /// Расширение имени строчными буквами: «mp3».
    fn tail(&self) -> &str {
        self.part(3).rsplit_once('.').map_or("", |(_, tail)| tail)
    }
    fn part(&self, number: usize) -> &str {
        self.low.split('\0').nth(number).unwrap_or("")
    }
    /// Ключ группы, в которую входит файл. У альбомов в нём и папка: «Greatest Hits» есть у многих.
    fn key(&self, what: u32) -> Cow<'_, str> {
        match what {
            LIBRARY_ARTISTS => self.part(1).into(),
            LIBRARY_ALBUMS => [self.part(2), &*self.folder].join("\u{1}").into(),
            LIBRARY_TYPES => self.tail().into(),
            LIBRARY_THEMES => self.theme().0.into(),
            LIBRARY_GENRES => self.part(1).into(),
            LIBRARY_SYSTEMS => if self.os31() { "os31" } else { "evo" }.into(),
            _ => (&*self.folder).into(),
        }
    }
}
/// Паспорт в одну строку: переводы строк в кэше — границы записей.
pub fn pack(papers: &Passport) -> String {
    papers
        .lines()
        .filter(|(key, _)| matches!(key.split('.').next(), Some("theme" | "genre" | "version" | "title" | "tags")))
        .map(|(key, value)| format!("{key} {value}\u{1F}"))
        .collect()
}
fn passport(packed: &str) -> Passport {
    Passport::parse(&packed.replace('\u{1F}', "\n"))
}

/// От чего зависит, как программа зовётся и где стоит: язык человека и его правила.
#[derive(Default)]
pub struct Taste {
    pub language: String,
    pub rules: Rules,
}

/// Диск, который служба видела. Вынут — его файлы ждут здесь, и когда он вернётся, список готов сразу.
pub struct Volume {
    pub name: String,
    /// Чем этот носитель отличается от другого с тем же именем: метка и размер.
    pub id: String,
    pub here: bool,
    /// Его пора обойти.
    pub stale: bool,
    pub items: Vec<Arc<Item>>,
}

#[derive(Default)]
pub struct Index {
    pub volumes: Vec<Volume>,
    /// Растёт при каждой перемене.
    pub change: u32,
    /// `LIBRARY_LOOKING`, `LIBRARY_READING` или 0.
    pub doing: u32,
    pub taste: Arc<Taste>,
}
impl Index {
    /// Сменился язык или правила: программам — новые имена и места.
    pub fn dress(&mut self) {
        let taste = self.taste.clone();
        for volume in &mut self.volumes {
            for item in volume.items.iter_mut().filter(|item| u32::from(item.kind) == LIBRARY_PROGRAMS) {
                *item = Arc::new(item.dressed(&volume.id, &taste));
            }
        }
    }
    /// Файл удалили — или папку со всем, что в ней.
    pub fn gone(&mut self, path: &str) {
        let inside = |folder: &str| folder.strip_prefix(path).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'));
        let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
        for volume in &mut self.volumes {
            volume.items.retain(|item| !(*item.name == *name && *item.folder == *folder || inside(&item.folder)));
        }
    }
    pub fn items(&self, kind: u32) -> impl Iterator<Item = &Arc<Item>> {
        self.volumes.iter().filter(|volume| volume.here).flat_map(|volume| &volume.items).filter(move |item| kind == 0 || u32::from(item.kind) == kind)
    }
    /// Среди каких файлов ищут, когда просят группы `what` или файлы одной из групп `inside`. Музыка по расширениям — это и файлы, где записано,
    /// что играть: они не песни, но M3U человек ищет рядом с MP3.
    pub fn among(&self, kind: u32, what: u32, inside: u32) -> impl Iterator<Item = &Arc<Item>> {
        let lists = kind == LIBRARY_MUSIC && (what == LIBRARY_TYPES || inside == LIBRARY_TYPES);
        self.items(0).filter(move |item| u32::from(item.kind) == kind || lists && u32::from(item.kind) == LIBRARY_PLAYLISTS)
    }
}

/// Строка выборки: файл или группа.
pub struct Row {
    pub first: Arc<Item>,
    pub key: String,
    pub count: u32,
    length: u32,
    pub modified: u32,
    size: u64,
    /// Исполнитель у всех файлов группы один.
    pub one_artist: bool,
}
impl Row {
    fn new(item: &Arc<Item>, key: String) -> Row {
        let length = item.tags.as_ref().map_or(0, |tags| tags.length);
        Row { first: item.clone(), key, count: 1, length, modified: item.modified, size: item.size, one_artist: true }
    }
    fn add(&mut self, item: &Arc<Item>) {
        self.count += 1;
        self.length += item.tags.as_ref().map_or(0, |tags| tags.length);
        self.modified = self.modified.max(item.modified);
        self.size += item.size;
        self.one_artist &= self.first.part(1) == item.part(1);
        // Первый — тот, чьё имя раньше: по нему берут обложку.
        if natural(item.part(3), self.first.part(3)).is_lt() {
            self.first = item.clone();
        }
    }
    /// Записать строку в конец `out`, если она там поместится.
    pub fn put(&self, what: u32, out: &mut Vec<u8>, room: usize) -> bool {
        let (none, item) = (Tags::default(), &*self.first);
        let tags = item.tags.as_deref().unwrap_or(&none);
        let name = if tags.title.is_empty() { &*item.name } else { &tags.title };
        let folder = item.folder.rsplit('/').next().unwrap_or("");
        let kind = item.tail().to_uppercase();
        let (title, artist, album, year) = match what {
            LIBRARY_ITEMS if u32::from(item.kind) == LIBRARY_PROGRAMS => (name, &*tags.artist, "", &*tags.year),
            LIBRARY_ITEMS => (name, &*tags.artist, &*tags.album, &*tags.year),
            LIBRARY_ARTISTS => (&*tags.artist, "", "", ""),
            LIBRARY_ALBUMS => (&*tags.album, if self.one_artist { &*tags.artist } else { "" }, "", &*tags.year),
            LIBRARY_TYPES => (&*kind, "", "", ""),
            LIBRARY_THEMES | LIBRARY_GENRES | LIBRARY_SYSTEMS => (&*self.key, "", "", ""),
            _ => (folder, "", "", ""),
        };
        let path = item.path();
        let texts = [&*path, &*self.key, title, artist, album, year];
        let size = (size_of::<library_row>() + texts.iter().map(|text| text.len() + 1).sum::<usize>()).next_multiple_of(4);
        if out.len() + size > room || size > usize::from(u16::MAX) {
            return false;
        }
        let end = out.len() + size;
        let flags = if item.tags.is_none() && what == LIBRARY_ITEMS { LIBRARY_UNREAD } else { 0 };
        out.extend((size as u16).to_le_bytes());
        out.extend([item.kind, flags as u8]);
        for number in [self.count, self.length, self.modified, self.size as u32, (self.size >> 32) as u32] {
            out.extend(number.to_le_bytes());
        }
        for text in texts {
            out.extend(text.as_bytes());
            out.push(0);
        }
        out.resize(end, 0);
        true
    }
}

/// Что спросили.
pub struct Wish<'a> {
    pub what: u32,
    pub order: u32,
    /// Слова поиска строчными буквами.
    pub words: Vec<String>,
    /// Внутри какой группы: её вид и ключ.
    pub inside: Option<(u32, &'a str)>,
}
impl Wish<'_> {
    pub fn rows(&self, items: &[Arc<Item>]) -> Vec<Row> {
        let fits = |text: &str| self.words.iter().all(|word| text.contains(&**word));
        let ours = items.iter().filter(|item| self.inside.is_none_or(|(what, key)| item.key(what) == key));
        let mut rows: Vec<Row> = if self.what == LIBRARY_ITEMS {
            ours.filter(|item| fits(&item.low)).map(|item| Row::new(item, String::new())).collect()
        } else {
            let mut groups: BTreeMap<Cow<str>, Row> = BTreeMap::new();
            for item in ours {
                let key = item.key(self.what);
                match groups.get_mut(&key) {
                    Some(row) => row.add(item),
                    None => {
                        let row = Row::new(item, key.clone().into_owned());
                        groups.insert(key, row);
                    }
                }
            }
            groups.into_values().filter(|row| self.words.is_empty() || fits(&self.title(row))).collect()
        };
        rows.sort_by(|a, b| {
            let by_file = |a: &Item, b: &Item| natural(&a.folder, &b.folder).then_with(|| natural(a.part(3), b.part(3)));
            let by_name = || match (self.what, self.inside) {
                (LIBRARY_ITEMS, Some((LIBRARY_ALBUMS | LIBRARY_FOLDERS, _))) => by_file(&a.first, &b.first),
                (LIBRARY_ITEMS, Some((LIBRARY_ARTISTS, _))) => natural(a.first.part(2), b.first.part(2)).then_with(|| by_file(&a.first, &b.first)),
                (LIBRARY_ITEMS, _) => natural(a.first.part(0), b.first.part(0)).then_with(|| by_file(&a.first, &b.first)),
                _ => {
                    let (one, other) = (self.title(a), self.title(b));
                    // Песни без исполнителя и альбома — в конце.
                    one.is_empty().cmp(&other.is_empty()).then_with(|| natural(&one, &other)).then_with(|| a.key.cmp(&b.key))
                }
            };
            if self.order == LIBRARY_BY_TIME { b.modified.cmp(&a.modified).then_with(by_name) } else { by_name() }
        });
        rows
    }
    /// Название группы строчными буквами.
    fn title(&self, row: &Row) -> String {
        match self.what {
            LIBRARY_ARTISTS => row.first.part(1).into(),
            LIBRARY_ALBUMS => row.first.part(2).into(),
            LIBRARY_TYPES => row.first.tail().into(),
            LIBRARY_THEMES | LIBRARY_GENRES | LIBRARY_SYSTEMS => row.key.clone(),
            _ => row.first.folder.rsplit('/').next().unwrap_or("").to_lowercase(),
        }
    }
}
