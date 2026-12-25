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
    icons::{self, Icon},
    settings::Settings,
    words::Words,
};

/// Темы в том порядке, в каком их группы стоят в «Пуске». Имена придумала служба `programs`, последняя — для тех, у кого темы нет.
pub const THEMES: [(&str, Icon); 8] = [
    ("games", &icons::GAME),
    ("media", &icons::MUSIC),
    ("pictures", &icons::PICTURE),
    ("internet", &icons::GLOBE),
    ("documents", &icons::TEXT),
    ("tools", &icons::TUNE),
    ("demo", &icons::MOVIE),
    (OTHER, &icons::PLAY),
];
pub const OTHER: &str = "other";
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
}
impl App {
    /// Имя для человека — имя папки или файла.
    pub fn name(&self) -> &str {
        let file = self.path.rsplit('/').next().unwrap_or("");
        let short = if self.evo() == 0 { app_name(file) } else { file.rsplit_once('.').map(|(name, _)| name) };
        short.filter(|name| !name.is_empty()).unwrap_or(file)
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
        icon(self.theme())
    }
}
pub fn icon(group: &str) -> Icon {
    THEMES.iter().find(|(theme, _)| *theme == group).map_or(&icons::APPS, |(_, icon)| *icon)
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
        let app = App { path, mark, program, theme, choice };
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
}
impl Shelf {
    pub fn load(&mut self, settings: &Settings) {
        if let Ok(all) = settings.list("shell.app.") {
            self.links = all.iter().filter_map(|one| Link::read(&one.key, &one.value)).collect();
        }
        let lines = |key| settings.get(key).unwrap_or_default().lines().map(String::from).collect();
        (self.last, self.folded, self.pins) = (lines("shell.last"), lines("shell.folded"), lines("shell.pins"));
    }
    /// Что нашлось на дисках.
    pub fn seen(&mut self, found: Vec<App>, places: Vec<(String, Place)>) {
        (self.found, self.places) = (found, places);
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

    fn save(settings: &Settings, link: &Link) {
        if let Err(error) = settings.set(&link.key(), &link.text()) {
            os::error!("cannot save the shortcut of {}: {error}", link.app.path);
        }
    }
    fn remove(&mut self, settings: &Settings, gone: impl Fn(&Link) -> bool) {
        self.links.retain(|link| {
            let goes = gone(link);
            if goes && let Err(error) = settings.remove(&link.key()) {
                os::error!("cannot remove the shortcut of {}: {error}", link.app.path);
            }
            !goes
        });
    }
    /// Положить программу в группу; ярлыка у неё ещё нет — завести.
    pub fn put(&mut self, settings: &Settings, app: &App, group: &str) {
        let at = self.links.iter().position(|link| link.app.path == app.path).unwrap_or_else(|| {
            let number = self.links.iter().map(|link| link.number + 1).max().unwrap_or(1);
            self.links.push(Link { number, app: App::default(), group: String::new() });
            self.links.len() - 1
        });
        let link = &mut self.links[at];
        if link.app != *app || link.group != group {
            (link.app, link.group) = (app.clone(), group.into());
            Self::save(settings, link);
        }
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
        self.remove(settings, |link| link.app.path == from || link.app.path == to);
        self.found.retain(|app| app.path != from);
        self.put(settings, &App { path: to.into(), ..app }, &group);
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
        for link in self.links.iter_mut().filter(|link| link.group == from) {
            link.group = to.unwrap_or(link.app.theme()).into();
            Self::save(settings, link);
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
