//! Что лежит на дисках, глазами службы `library`: сколько чего и какие есть программы. Из этого «Пуск» берёт числа вкладки «Библиотека», ссылки «Все · 124»
//! у групп и находки «На дисках».
//!
//! Список программ здесь весь: их сотни, а не тысячи, и поиск отвечает на каждую букву сразу, никого не спрашивая.
use crate::{options::plain, places, shelf::OTHER};
use os::{
    Port, Result,
    abi::*,
    alloc::{format, string::String, vec::Vec},
    evorun,
    library::{Library, Wish},
    words::Words,
};

pub struct Program {
    pub path: String,
    /// Имя для человека, без `.app` и расширения.
    pub title: String,
    pub theme: String,
    pub genre: String,
    /// Имена на всех языках, теги и имя файла строчными буквами.
    low: String,
}
impl Program {
    pub fn evo(&self) -> bool {
        evorun::kind(&self.path) != 0
    }
}
#[derive(Default)]
pub struct Census {
    /// Песен, картинок, видео и документов.
    pub files: [u32; 4],
    pub programs: Vec<Program>,
    /// Диски ещё обходят: числа вырастут.
    pub looking: bool,
}
impl Census {
    /// Спросить службу. `again` — если диски обходили давно, пусть обойдёт снова.
    pub fn take(again: bool) -> Result<Census> {
        let library = Library::open()?;
        if again {
            library.watch(&Port::new()?)?; // подписка тут же кончится, а обход начнётся
        }
        // Сначала — ищут ли ещё, потом — что нашли: наоборот обход мог бы кончиться между двумя вопросами, и мы сочли бы половину списка всем.
        let busy = |library: &Library| library.state(0).is_ok_and(|state| state.doing == LIBRARY_LOOKING);
        let before = busy(&library);
        let list = library.find(&Wish { kind: LIBRARY_PROGRAMS, ..Wish::default() })?;
        let program = |row: os::library::Row| {
            let file = row.path.rsplit('/').next().unwrap_or("");
            // Подписи нет — в названии стоит имя файла.
            let title = if row.title == file { file.rsplit_once('.').map_or(file, |(name, _)| name).into() } else { row.title.clone() };
            let (theme, genre) = row.artist.split_once('/').unwrap_or((OTHER, ""));
            Program { low: plain(&format!("{title}\n{}\n{file}", row.album)), title, theme: theme.into(), genre: genre.into(), path: row.path.clone() }
        };
        let programs = list.all()?.into_iter().map(program).collect();
        let mut files = [0; 4];
        for (count, kind) in files.iter_mut().zip([LIBRARY_MUSIC, LIBRARY_PICTURES, LIBRARY_VIDEO, LIBRARY_DOCUMENTS]) {
            *count = library.state(kind)?.count;
        }
        Ok(Census { files, programs, looking: before || busy(&library) })
    }
    pub fn of(&self, path: &str) -> Option<&Program> {
        self.programs.iter().find(|program| program.path == path)
    }
    pub fn evo(&self) -> usize {
        self.programs.iter().filter(|program| program.evo()).count()
    }
    pub fn theme(&self, theme: &str) -> usize {
        self.programs.iter().filter(|program| program.theme == theme).count()
    }
    /// Найти по имени, тегам, категории и жанру: «страт» — это и «Стратегия!», и все стратегии. `wanted` прошло через `plain`.
    pub fn find(&self, words: &Words, wanted: &str) -> Vec<&Program> {
        let mut found: Vec<(bool, &Program)> =
            self.programs.iter().filter(|program| fits(words, program, wanted)).map(|program| (!plain(&program.title).starts_with(wanted), program)).collect();
        found.sort_by_key(|(rank, _)| *rank);
        found.into_iter().map(|(_, program)| program).collect()
    }
}
fn fits(words: &Words, program: &Program, wanted: &str) -> bool {
    program.low.contains(wanted) || plain(&kinds(words, &program.theme, &program.genre)).contains(wanted)
}
/// Категория и жанр словами, строчными буквами: по ним программу тоже ищут.
pub fn kinds(words: &Words, theme: &str, genre: &str) -> String {
    let theme = if theme == OTHER { "" } else { theme };
    [("one", theme), ("theme", theme), ("genre", genre), ("genres", genre)]
        .iter()
        .filter(|(_, what)| !what.is_empty())
        .map(|(key, what)| format!("{}\n", words.maybe(&format!("{key}.{what}")).unwrap_or(what).to_lowercase()))
        .collect()
}
/// Что это за программа, одной строкой: «Игра Evo · стратегия».
pub fn what(words: &Words, evo: bool, theme: &str, genre: &str) -> String {
    let known = words.maybe(&format!("one.{theme}")).filter(|_| theme != OTHER && !theme.is_empty());
    let mut text = match (known, evo) {
        (Some(one), true) => format!("{one} Evo"),
        (Some(one), false) => one.into(),
        (None, true) => words.say("evo.program").into(),
        (None, false) => words.say("kind.app").into(),
    };
    if !genre.is_empty() {
        text += &format!(" · {}", words.maybe(&format!("genre.{genre}")).unwrap_or(genre));
    }
    text
}
/// Где она лежит: «Карта Evo / GAMES».
pub fn place(words: &Words, path: &str) -> String {
    let mut parts = path.split('/').skip(1);
    let disk = places::disk_title(words, &format!("/{}", parts.next().unwrap_or("")), "");
    let folders: Vec<&str> = parts.collect();
    let inside = folders.split_last().map_or(&[][..], |(_, folders)| folders);
    [&[disk.as_str()][..], inside].concat().join(" / ")
}
