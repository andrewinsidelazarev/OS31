//! Программы «Пуска»: ярлыки, группы, последние запущенные.
//!
//! ЯРЛЫК — это запись «такая-то программа лежит там-то». Она живёт в настройке `shell.app.N`, по строке на каждое поле `Link::text`; на
//! карте ничего не появляется. Программы из папок `APPS` и из корня дисков видны и без ярлыка: их ОС находит сама. Ярлык появится и у них,
//! когда их запустят, — тогда, если программа пропадёт, человек увидит, что она была, и сможет её найти.
//!
//! ГРУППА — слово. У готовых тем это `games`, `media` и другие из `THEMES`: их названия переводятся. У своих групп — имя, которое дал
//! человек, со знаком `=` впереди: так своя группа «games» не спутается с готовой. Списка групп нигде нет: группа есть, пока в ней кто-то есть.
//!
//! ИГРЫ EVO — файлы SPG, TRD, SCL и hobeta — такие же программы, но сама ОС их в «Пуск» не кладёт: на картах их сотни. Туда попадает та, которую
//! запустили и велели добавить.
//!
//! УЗНАТЬ ПРОГРАММУ, если её перенесли или переименовали папку, помогает отпечаток — SHA-256 её файла.
use crate::{
    hex::{Mark, from_letters, letters},
    places::app_name,
};
use os::{
    Error,
    abi::*,
    alloc::{format, string::String, vec::Vec},
    evorun::{self, Choice},
    icons::Icon,
    passport::{Passport, app_icon},
    settings::Settings,
    words::Words,
};

pub use os::passport::{OTHER, THEMES};
/// Не группа, но в «Пуске» стоит под таким же заголовком: последние запущенные.
pub const LAST: &str = "last";
/// Группа тех, кого человек видеть в «Пуске» не хочет. Помним и их: иначе спрашивали бы при каждом запуске.
pub const AWAY: &str = "-";
/// Сколько последних запущенных показывать.
const RECENT: usize = 4;
/// Столько программ ещё видно без прокрутки: заголовки ни к чему.
const PLAIN: usize = 9;

/// Программа с диска: приложение ОС или файл самой Evo.
#[derive(Clone, PartialEq, Default, Debug)]
pub struct App {
    pub path: String,
    /// Как программа назвала себя сама: папку-то могли и переименовать.
    pub program: String,
    pub theme: String,
    /// Отпечаток. Нули — ещё не считали.
    pub mark: Mark,
    /// С чем запускать дискету: так её запустили в прошлый раз.
    pub choice: Choice,
    /// Что она рассказала о себе. Не записывается: спросим снова.
    pub papers: Passport,
}
impl App {
    /// Имя для человека — имя папки или файла.
    pub fn name(&self) -> &str {
        let file = self.path.rsplit('/').next().unwrap_or("");
        let short = if self.evo() == 0 { app_name(file) } else { file.rsplit_once('.').map(|(name, _)| name) };
        short.filter(|name| !name.is_empty()).unwrap_or(file)
    }
    /// Имя, которым она назвалась на языке человека. Но если её папку переименовали, человек назвал её сам, и его имя важнее.
    pub fn title(&self, words: &Words) -> String {
        let folder = self.name();
        let same = |name: &str| name.to_lowercase() == folder.to_lowercase();
        let own = self.papers.title(words.mark());
        let renamed = !self.papers.titles().chain([self.program.as_str(), self.papers.get("name")]).any(same);
        if own.is_empty() || renamed { folder.into() } else { own.into() }
    }
    /// Вид программы Evo, `EVORUN_SPG` и другие; 0 — это приложение ОС.
    pub fn evo(&self) -> u32 {
        evorun::kind(&self.path)
    }
    /// Дискета: ей можно выбрать, как запускаться.
    pub fn disk(&self) -> bool {
        evorun::is_disk(self.evo())
    }
    pub fn theme(&self) -> &'static str {
        THEMES.iter().map(|(theme, _)| *theme).find(|theme| *theme == self.theme).unwrap_or(OTHER)
    }
    pub fn icon(&self) -> Icon {
        self.papers.own_icon().unwrap_or_else(|| app_icon(self.theme(), self.evo() != 0))
    }
}
/// Название группы для человека.
pub fn title(words: &Words, group: &str) -> String {
    group.strip_prefix('=').map_or_else(|| words.say(&format!("theme.{group}")).into(), String::from)
}

/// На месте ли программа.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Place {
    Here,
    /// Диск вынут.
    NoDisk,
    /// Диск на месте, а её на нём нет.
    Gone,
}
#[derive(Clone)]
pub struct Link {
    /// Номер в имени настройки.
    number: u32,
    pub app: App,
    pub group: String,
}
impl Link {
    fn key(&self) -> String {
        format!("shell.app.{}", self.number)
    }
    fn text(&self) -> String {
        let app = &self.app;
        let choice = if app.disk() { format!("\n{:08x}", app.choice.packed()) } else { String::new() };
        [app.path.as_str(), &self.group, &letters(&app.mark), &app.program, &app.theme].join("\n") + &choice
    }
    fn read(key: &str, text: &str) -> Option<Link> {
        let number = key.rsplit('.').next()?.parse().ok()?;
        let mut lines = text.split('\n').map(String::from);
        let (path, group, mark) = (lines.next()?, lines.next()?, from_letters(&lines.next()?)?);
        let (program, theme) = (lines.next()?, lines.next()?);
        let choice = lines.next().and_then(|text| u32::from_str_radix(&text, 16).ok()).map_or_else(Choice::default, Choice::of);
        let app = App { path, mark, program, theme, choice, papers: Passport::default() };
        app.path.starts_with('/').then_some(Link { number, app, group })
    }
}
/// Программа, какой её видно в «Пуске».
pub struct Tile<'a> {
    pub app: &'a App,
    pub group: &'a str,
    pub place: Place,
}

#[derive(Default)]
pub struct Shelf {
    links: Vec<Link>,
    /// Что лежит в `APPS` и в корне дисков.
    found: Vec<App>,
    /// На месте ли те, у кого есть ярлык: по пути. Не знаем — считаем, что на месте.
    places: Vec<(String, Place)>,
    /// Пути последних запущенных, свежие впереди.
    last: Vec<String>,
    /// Свёрнутые группы.
    folded: Vec<String>,
    /// Группы, которые стоят на панели.
    pins: Vec<String>,
    /// Что программы рассказали о себе: имена на разных языках, теги, жанр. По пути.
    papers: Vec<(String, Passport)>,
    /// Ярлыки прочитаны. Пока нет, новых не заводим: их номера легли бы поверх прежних.
    loaded: bool,
    /// Что-то не записалось, и человек об этом ещё не знает.
    pub failed: bool,
    /// Диски уже просмотрены: пустой список — это «программ нет», а не «ещё не знаем».
    pub scanned: bool,
}
impl Shelf {
    /// Приложение по имени его модуля: так его зовут службы.
    pub fn called(&self, module: &str) -> Option<&App> {
        self.found.iter().find(|app| app.papers.get("name") == module || app.program == module)
    }
    /// Значок программы, о которой известны путь и категория: собственный знак важнее.
    pub fn icon(&self, path: &str, theme: &str) -> Icon {
        self.papers(path).and_then(Passport::own_icon).unwrap_or_else(|| app_icon(theme, evorun::kind(path) != 0))
    }
    pub fn papers(&self, path: &str) -> Option<&Passport> {
        self.papers.iter().find(|(known, _)| known == path).map(|(_, papers)| papers)
    }
    /// Имя программы для человека: то, которым она назвалась на его языке. Но если её папку переименовали, человек назвал её сам, и его имя важнее.
    pub fn name(&self, words: &Words, app: &App) -> String {
        self.papers(&app.path).map_or_else(|| app.title(words), |papers| App { papers: papers.clone(), ..app.clone() }.title(words))
    }
    pub fn load(&mut self, settings: &Settings) {
        match settings.list("shell.app.") {
            Ok(all) => {
                self.links = all.iter().filter_map(|one| Link::read(&one.key, &one.value)).collect();
                self.loaded = true;
            }
            Err(error) => os::error!("cannot read the shortcuts: {error}"),
        }
        let lines = |key| settings.get(key).unwrap_or_default().lines().map(String::from).collect();
        (self.last, self.folded, self.pins) = (lines("shell.last"), lines("shell.folded"), lines("shell.pins"));
    }
    /// Что нашлось на дисках.
    pub fn seen(&mut self, found: Vec<App>, places: Vec<(String, Place)>, papers: Vec<(String, Passport)>) {
        (self.found, self.places, self.papers, self.scanned) = (found, places, papers, true);
    }
    /// Пути всех ярлыков: проверить, на месте ли программы.
    pub fn paths(&self) -> Vec<String> {
        self.links.iter().map(|link| link.app.path.clone()).collect()
    }
    pub fn place(&self, path: &str) -> Place {
        self.places.iter().find(|(other, _)| other == path).map_or(Place::Here, |(_, place)| *place)
    }
    fn link(&self, path: &str) -> Option<&Link> {
        self.links.iter().find(|link| link.app.path == path)
    }
    /// Программа из «Пуска», которая лежала здесь.
    pub fn app(&self, path: &str) -> Option<&App> {
        self.link(path).map(|link| &link.app).or_else(|| self.found.iter().find(|app| app.path == path))
    }
    /// Знаем ли мы её: видели на этом месте или, по отпечатку, на другом. О тех, что лежат в обычных местах, спрашивать нечего: они и так
    /// в «Пуске».
    pub fn knows(&self, app: &App) -> bool {
        usual(&app.path) || self.app(&app.path).is_some() || self.twin(app).is_some()
    }
    /// Где лежала та же самая программа, если здесь мы её ещё не видели.
    pub fn twin(&self, app: &App) -> Option<String> {
        let twin = self.links.iter().find(|link| link.app.mark == app.mark).filter(|_| self.link(&app.path).is_none());
        twin.map(|link| link.app.path.clone())
    }
    /// Видна ли она в «Пуске».
    pub fn shows(&self, path: &str) -> bool {
        self.tiles().iter().any(|tile| tile.app.path == path)
    }
    /// Точно ли она на месте: так сказал последний обход дисков.
    pub fn here(&self, path: &str) -> bool {
        self.places.iter().any(|(other, place)| other == path && *place == Place::Here)
    }

    // ---- Что показать ----

    /// Все программы «Пуска» по алфавиту.
    pub fn tiles(&self) -> Vec<Tile<'_>> {
        let links = self.links.iter().filter(|link| link.group != AWAY);
        let mut all: Vec<Tile> = links.map(|link| Tile { app: &link.app, group: &link.group, place: self.place(&link.app.path) }).collect();
        let fresh = self.found.iter().filter(|app| self.link(&app.path).is_none());
        all.extend(fresh.map(|app| Tile { app, group: app.theme(), place: Place::Here }));
        all.sort_by_cached_key(|tile| tile.app.name().to_lowercase());
        all
    }
    /// Нужны ли заголовки: всё сразу не помещается или человек завёл свою группу.
    pub fn grouped(&self) -> bool {
        let tiles = self.tiles();
        tiles.len() > PLAIN || tiles.iter().any(|tile| tile.group.starts_with('='))
    }
    /// Группы, в которых кто-то есть: сначала свои, по алфавиту, потом темы.
    pub fn groups(&self) -> Vec<String> {
        let tiles = self.tiles();
        let mut own: Vec<String> = tiles.iter().filter(|tile| tile.group.starts_with('=')).map(|tile| tile.group.into()).collect();
        own.sort_by_cached_key(|group| group.to_lowercase());
        own.dedup();
        own.extend(THEMES.iter().filter(|(theme, _)| tiles.iter().any(|tile| tile.group == *theme)).map(|(theme, _)| String::from(*theme)));
        own
    }
    pub fn group(&self, path: &str) -> String {
        self.link(path)
            .map(|link| link.group.clone())
            .filter(|group| group != AWAY)
            .or_else(|| self.app(path).map(|app| app.theme().into()))
            .unwrap_or_default()
    }
    pub fn last(&self) -> Vec<Tile<'_>> {
        let mut tiles = self.tiles();
        let mut take = |path: &String| tiles.iter().position(|tile| tile.app.path == *path).map(|at| tiles.remove(at));
        self.last.iter().filter_map(&mut take).collect()
    }
    pub fn folded(&self, group: &str) -> bool {
        self.folded.iter().any(|one| one == group)
    }
    pub fn pinned(&self, group: &str) -> bool {
        self.pins.iter().any(|one| one == group)
    }
    /// Группы на панели — те, в которых сейчас кто-то есть.
    pub fn pins(&self) -> Vec<String> {
        let groups = self.groups();
        self.pins.iter().filter(|pin| groups.contains(pin)).cloned().collect()
    }
    pub fn has_pins(&self) -> bool {
        !self.pins.is_empty()
    }

    // ---- Что изменить ----

    // Меняется сначала запись, потом то, что на экране. Записать не вышло — «Пуск» остаётся прежним и сейчас, и после перезапуска, а человеку об
    // этом говорит оболочка (`failed`).

    fn save(&mut self, settings: &Settings, link: &Link) -> bool {
        let done = settings.set(&link.key(), &link.text());
        if let Err(error) = &done {
            os::error!("cannot save the shortcut of {}: {error}", link.app.path);
            self.failed = true;
        }
        done.is_ok()
    }
    fn remove(&mut self, settings: &Settings, gone: impl Fn(&Link) -> bool) {
        let failed = &mut self.failed;
        self.links.retain(|link| match gone(link).then(|| settings.remove(&link.key())) {
            None => true,
            Some(Ok(()) | Err(Error::NOT_FOUND)) => false,
            Some(Err(error)) => {
                os::error!("cannot remove the shortcut of {}: {error}", link.app.path);
                *failed = true;
                true
            }
        });
    }
    /// Положить программу в группу; ярлыка у неё ещё нет — завести.
    pub fn put(&mut self, settings: &Settings, app: &App, group: &str) {
        let _ = self.replace(settings, &app.path, app, group);
    }
    /// То же, но прежний ярлык ищется по пути `path`. Номер ярлыка; `None` — не записался.
    fn replace(&mut self, settings: &Settings, path: &str, app: &App, group: &str) -> Option<u32> {
        if !self.loaded {
            self.load(settings);
            if !self.loaded {
                self.failed = true;
                return None;
            }
        }
        let at = self.links.iter().position(|link| link.app.path == path);
        let number = at.map(|at| self.links[at].number).or_else(|| self.links.iter().map(|link| link.number + 1).max()).unwrap_or(1);
        let link = Link { number, app: app.clone(), group: group.into() };
        if at.is_none_or(|at| self.links[at].text() != link.text()) && !self.save(settings, &link) {
            return None;
        }
        match at {
            Some(at) => self.links[at] = link,
            None => self.links.push(link),
        }
        Some(number)
    }
    /// Программа запустилась. `group` — куда её велели положить, если спрашивали.
    pub fn started(&mut self, settings: &Settings, app: &App, group: Option<&str>) {
        let own = self.link(&app.path).map(|link| link.group.clone());
        let usual = || usual(&app.path).then(|| app.theme().into());
        if let Some(group) = group.map(String::from).or(own).or_else(usual) {
            self.put(settings, app, &group);
        }
        if self.shows(&app.path) {
            let before = self.last.clone();
            self.last.retain(|path| *path != app.path);
            self.last.insert(0, app.path.clone());
            self.last.truncate(RECENT);
            if self.last != before {
                keep(settings, "shell.last", &mut self.last);
            }
        }
    }
    /// Нашлась на новом месте.
    pub fn moved(&mut self, settings: &Settings, from: &str, to: &str) {
        let Some(app) = self.app(from).cloned() else { return };
        let group = self.link(from).map_or_else(|| app.theme().into(), |link| link.group.clone()); // убранная из «Пуска» и останется убранной
        // Тот же ярлык получает новый путь: одна запись, и между «прежнего уже нет» и «нового ещё нет» ничего не потеряется.
        let Some(number) = self.replace(settings, from, &App { path: to.into(), ..app }, &group) else { return };
        self.remove(settings, |link| link.app.path == to && link.number != number);
        self.found.retain(|app| app.path != from);
        if let Some(path) = self.last.iter_mut().find(|path| *path == from) {
            *path = to.into();
            keep(settings, "shell.last", &mut self.last);
        }
    }
    /// Убрать из «Пуска» и больше не спрашивать.
    pub fn hide(&mut self, settings: &Settings, path: &str) {
        if let Some(app) = self.app(path).cloned() {
            self.put(settings, &app, AWAY);
        }
    }
    /// Забыть совсем: программы больше нет.
    pub fn forget(&mut self, settings: &Settings, path: &str) {
        self.remove(settings, |link| link.app.path == path);
        self.found.retain(|app| app.path != path);
    }
    /// Дать своей группе другое имя. `None` — распустить её: каждый вернётся в свою тему.
    pub fn rename(&mut self, settings: &Settings, from: &str, to: Option<&str>) {
        if to == Some(from) {
            return;
        }
        let before: Vec<Link> = self.links.iter().filter(|link| link.group == from).cloned().collect();
        for (at, old) in before.iter().enumerate() {
            let link = Link { group: to.unwrap_or(old.app.theme()).into(), ..old.clone() };
            if !self.save(settings, &link) {
                // Группа не делится надвое: те, кто уже записан с новым именем, возвращаются.
                before[..at].iter().for_each(|link| _ = self.save(settings, link));
                return;
            }
        }
        for link in self.links.iter_mut().filter(|link| link.group == from) {
            link.group = to.unwrap_or(link.app.theme()).into();
        }
        for (key, list) in [("shell.folded", &mut self.folded), ("shell.pins", &mut self.pins)] {
            if let Some(at) = list.iter().position(|one| one == from) {
                match to {
                    Some(to) if !list.iter().any(|one| one == to) => list[at] = to.into(),
                    _ => _ = list.remove(at),
                }
                keep(settings, key, list);
            }
        }
    }
    pub fn fold(&mut self, settings: &Settings, group: &str) {
        turn(&mut self.folded, group);
        keep(settings, "shell.folded", &mut self.folded);
    }
    pub fn pin(&mut self, settings: &Settings, group: &str) {
        turn(&mut self.pins, group);
        keep(settings, "shell.pins", &mut self.pins);
    }
}
/// Лежит ли приложение там, где ОС находит его сама: в папке `APPS` или в корне диска.
fn usual(path: &str) -> bool {
    let folders: Vec<&str> = path[1..].split('/').collect();
    app_name(path).is_some() && (folders.len() == 2 || folders.len() == 3 && folders[1].eq_ignore_ascii_case("APPS"))
}
/// Программа самой ОС — «Просмотр», «Музыка»: они лежат в папке `SYSTEM31/APPS`, и открывает их сама оболочка. Ни спрашивать, куда такую
/// положить, ни ставить её в «Пуск» ярлыком не нужно.
pub fn system(path: &str) -> bool {
    let mut folders = path[1..].split('/').skip(1);
    folders.next() == Some("SYSTEM31") && folders.next() == Some("APPS")
}
/// Было в списке — убрать, не было — добавить.
fn turn(list: &mut Vec<String>, what: &str) {
    match list.iter().position(|one| one == what) {
        Some(at) => _ = list.remove(at),
        None => list.push(what.into()),
    }
}
/// Записать список. Не помещается — без последних.
fn keep(settings: &Settings, key: &str, list: &mut Vec<String>) {
    while list.join("\n").len() >= SETTINGS_VALUE_SIZE as usize {
        list.pop();
    }
    let done = if list.is_empty() { settings.remove(key) } else { settings.set(key, &list.join("\n")) };
    if let Err(error) = done
        && error != Error::NOT_FOUND
    {
        os::error!("cannot save {key}: {error}");
    }
}

/// Имя новой группы так, как его набрал человек → группа. Набрали название темы или группы, которая уже есть, — она и будет.
pub fn named(words: &Words, groups: &[String], text: &str) -> Option<String> {
    let name = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let same = |group: &str| title(words, group).to_lowercase() == name.to_lowercase();
    let known = THEMES.iter().map(|(theme, _)| *theme).chain(groups.iter().map(String::as_str)).find(|group| same(group));
    if name.is_empty() { None } else { Some(known.map_or_else(|| format!("={name}"), String::from)) }
}
