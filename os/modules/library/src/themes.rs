//! Категории и жанры программ: «Игры › Стратегии».
//!
//! Приложение ОС называет их само, в паспорте (`abi/programs.h`). Файл игры Evo о себе не говорит ничего — о нём говорит человек, а служба запоминает:
//! о самом файле или о целой папке. Слово человека важнее паспорта: он знает, где будет искать.
//!
//! ГДЕ ЭТО ЛЕЖИТ. В `/sys/categories.txt`, на диске самой ОС, а не в кэше: кэш можно удалить в любой миг, а выбор человека терять нельзя. В файлы игр
//! ничего не пишется. Строка — правило: каким диском оно названо (метка и размер), путь на нём, категория с жанром и, если оно для папки, `all` или `rest`:
//! для всех программ в ней или только для тех, о которых больше ничего не известно.
use os::{
    Error, Result,
    abi::*,
    alloc::{format, string::String, vec::Vec},
    files::Files,
};

/// Категории в том порядке, в каком их видит человек. Последняя — для программ, о которых ничего не известно.
pub const THEMES: [&str; 8] = ["games", "media", "pictures", "internet", "documents", "tools", "demo", OTHER];
pub const OTHER: &str = "other";

const FILE: &str = "/sys/categories.txt";
const NEW: &str = "/sys/categories.new";

#[derive(Clone)]
pub struct Rule {
    /// Диск: его метка и размер. Имя тома не годится: одну и ту же карту сегодня зовут `usb`, а завтра `usb2`.
    disk: String,
    /// Путь на этом диске, с чертой впереди. Пусто — весь диск.
    path: String,
    /// «games/strategy» или «games/», если о жанре не сказано.
    theme: String,
    /// Папка: правило и для тех, кто назвал свою категорию сам.
    all: bool,
}
#[derive(Clone, Default)]
pub struct Rules {
    list: Vec<Rule>,
    /// Файл прочитан или его точно нет. Иначе правила в нём, может быть, есть, и записать поверх них новые нельзя: прежние бы пропали.
    pub known: bool,
}

/// «games/strategy» → категория и жанр, если такое сочетание возможно.
pub fn split(theme: &str) -> Option<(&str, &str)> {
    let (theme, genre) = theme.split_once('/').unwrap_or((theme, ""));
    let good = genre.len() < 24 && genre.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-');
    (THEMES.contains(&theme) && good).then_some((theme, genre))
}

impl Rules {
    pub fn load(files: &Files) -> Result<Rules> {
        let text = match files.read(FILE) {
            Err(Error::NOT_FOUND) => String::new(), // человек ещё ничего не говорил
            text => String::from_utf8_lossy(&text?).into_owned(),
        };
        let rule = |line: &str| {
            let mut parts = line.split('\t');
            let (disk, path, theme, how) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
            split(theme)?;
            Some(Rule { disk: disk.into(), path: path.into(), theme: theme.into(), all: how == "all" })
        };
        Ok(Rules { list: text.lines().filter_map(rule).collect(), known: true })
    }
    pub fn save(&self, files: &Files) -> Result {
        let text: String =
            self.list.iter().map(|rule| format!("{}\t{}\t{}\t{}\n", rule.disk, rule.path, rule.theme, if rule.all { "all" } else { "rest" })).collect();
        let file = files.file(NEW, FILES_FOR_WRITE | FILES_CREATE | FILES_EMPTY)?;
        file.write_at(0, text.as_bytes())?;
        file.close()?;
        files.replace(NEW, FILE)
    }
    /// Слово человека о программе или папке. Пустая категория — «забудь, что я говорил». `all` — и о тех, что внутри: сказанное о них раньше
    /// больше не действует.
    pub fn set(&mut self, disk: &str, path: &str, theme: &str, all: bool) {
        self.list.retain(|rule| rule.disk != disk || !(rule.path == path || all && inside(&rule.path, path)));
        if let Some((theme, genre)) = split(theme) {
            self.list.push(Rule { disk: disk.into(), path: path.into(), theme: format!("{theme}/{genre}"), all });
        }
    }
    /// Категория и жанр программы, которая лежит на диске `disk` по пути `path`. `own` — что она говорит о себе сама; пусто — ничего.
    pub fn of(&self, disk: &str, path: &str, own: &str) -> String {
        let ours = || self.list.iter().filter(|rule| rule.disk == disk);
        // Ближняя папка важнее дальней: её путь длиннее.
        let folder =
            |all: bool| ours().filter(|rule| (rule.all || !all) && inside(path, &rule.path)).max_by_key(|rule| rule.path.len()).map(|rule| &rule.theme);
        let said = ours().find(|rule| rule.path == path).map(|rule| &rule.theme).or_else(|| folder(true));
        let own = split(own).map(|(theme, genre)| format!("{theme}/{genre}"));
        said.cloned().or(own).or_else(|| folder(false).cloned()).unwrap_or_else(|| format!("{OTHER}/"))
    }
}
/// Лежит ли `path` внутри папки `folder`.
fn inside(path: &str, folder: &str) -> bool {
    path.strip_prefix(folder).is_some_and(|rest| rest.starts_with('/'))
}
