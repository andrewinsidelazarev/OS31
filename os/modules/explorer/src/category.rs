//! «Категория…»: куда положить программу в библиотеке — «Игры › Стратегии».
//!
//! Приложение ОС называет себя само, а файл игры Evo о себе ничего не говорит: это знает только человек. Он говорит — запоминает служба `library`
//! (`LIBRARY_THEME`), в сами файлы ничего не пишется. О папке — сразу обо всех программах, которые в ней лежат.
use os::{
    Error, Result,
    abi::*,
    alloc::{format, string::String, vec::Vec},
    evorun,
    files::Files,
    library::{Library, Wish},
    words::Words,
};

/// Категории по порядку и жанры, которые предлагает список. Автор программы может назвать в паспорте и другой — он покажется как есть.
pub const THEMES: [(&str, &str, &[&str]); 8] = [
    (
        "games",
        "game",
        &["arcade", "adventure", "strategy", "puzzle", "racing", "role-playing", "sport", "platformer", "shooter", "logic", "simulator", "board"],
    ),
    ("media", "music", &["player", "music-editor", "video-player"]),
    ("pictures", "picture", &["viewer", "graphics-editor"]),
    ("internet", "globe", &["browser", "messenger", "network-tool"]),
    ("documents", "text", &["text-editor", "spreadsheet", "reader"]),
    ("tools", "tune", &["archiver", "file-manager", "system", "programming"]),
    ("demo", "movie", &["intro", "music-disk", "magazine"]),
    ("other", "play", &[]),
];

#[derive(Clone, Debug, PartialEq)]
pub struct Category {
    /// Настоящий путь: на полках лежат ссылки.
    pub path: String,
    pub name: String,
    /// Это папка; сколько в ней программ и сколько из них — программы Evo.
    pub folder: bool,
    pub count: usize,
    pub evo: usize,
    pub theme: String,
    pub genre: String,
    /// И для тех программ в папке, о которых уже что-то сказано.
    pub all: bool,
}

/// Что известно об этой программе или папке.
pub fn look(files: &Files, path: &str, name: &str) -> Result<Category> {
    let path = files.real(path)?;
    let library = Library::open()?;
    let find = || library.find(&Wish { kind: LIBRARY_PROGRAMS, ..Wish::default() })?.all();
    let mut rows = find()?;
    let folder = evorun::kind(&path) == 0 && !path.to_lowercase().ends_with(".app");
    let ours = |row: &os::library::Row| if folder { row.path.strip_prefix(&path).is_some_and(|rest| rest.starts_with('/')) } else { row.path == path };
    // Библиотека обходит диски, только когда её о чём-то спросили. Первый раз — сейчас: подождём, пока она дойдёт до этой папки.
    let end = os::clock_us() + 8_000_000;
    let looking = || library.state(0).is_ok_and(|state| state.doing == LIBRARY_LOOKING);
    while (folder || !rows.iter().any(ours)) && looking() && os::clock_us() < end {
        os::sleep(core::time::Duration::from_millis(100));
        rows = find()?;
    }
    let found: Vec<_> = rows.iter().filter(|row| ours(row)).collect();
    if found.is_empty() {
        // В папке нет ни одной программы, или библиотека до неё так и не дошла.
        return Err(if folder && !looking() { Error::NOT_FOUND } else { Error::BUSY });
    }
    // У программ папки категория может быть одна на всех — тогда её и показываем; разные — пусть человек выберет.
    let same = found.iter().all(|row| row.artist == found[0].artist);
    let (theme, genre) = found[0].artist.split_once('/').filter(|_| same).unwrap_or(("other", ""));
    let evo = found.iter().filter(|row| evorun::kind(&row.path) != 0).count();
    Ok(Category { path, name: name.into(), folder, count: found.len(), evo, theme: theme.into(), genre: genre.into(), all: true })
}
pub fn say(chosen: &Category) -> Result {
    Library::open()?.theme(&chosen.path, &format!("{}/{}", chosen.theme, chosen.genre), chosen.folder && chosen.all)
}

impl Category {
    /// Жанры, из которых можно выбрать. Тот, что назвал автор, тоже в списке, даже если он незнакомый.
    pub fn genres(&self) -> Vec<String> {
        let known = THEMES.iter().find(|(theme, ..)| *theme == self.theme).map_or(&[][..], |(.., genres)| genres);
        let own = Some(&*self.genre).filter(|genre| !genre.is_empty() && !known.contains(genre));
        known.iter().copied().chain(own).map(String::from).collect()
    }
    /// Что это: «Программа Evo · SPG», «Приложение OS31», «37 программ Evo».
    pub fn about(&self, words: &Words) -> String {
        if self.folder {
            let key = if self.evo == self.count { "category.count.evo" } else { "category.count" };
            return format!("{}: {}", words.say(key), self.count);
        }
        system(&self.path)
            .filter(|system| *system != "OS31")
            .map_or_else(|| words.say("category.app").into(), |system| format!("{}{}", words.say("category.evo"), &system[3..]))
    }
}
/// Для чего программа: «OS31» или «Evo · TRD». `None` — это не программа.
pub fn system(name: &str) -> Option<&'static str> {
    match evorun::kind(name) {
        EVORUN_SPG => Some("Evo · SPG"),
        EVORUN_TRD => Some("Evo · TRD"),
        EVORUN_SCL => Some("Evo · SCL"),
        EVORUN_HOBETA => Some("Evo · $C"),
        _ => name.to_lowercase().ends_with(".app").then_some("OS31"),
    }
}
pub fn theme_name(words: &Words, theme: &str) -> String {
    words.maybe(&format!("theme.{theme}")).unwrap_or(theme).into()
}
pub fn genre_name(words: &Words, genre: &str) -> String {
    if genre.is_empty() { words.say("category.none").into() } else { words.maybe(&format!("genres.{genre}")).unwrap_or(genre).into() }
}
