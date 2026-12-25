//! Вкладки: какие есть и что на них лежит.
//!
//! Вкладка — функция: получает, что сейчас известно (`Facts`), и перечисляет строки. Ни рисовать, ни хранить ей ничего не надо: сменилось
//! что-нибудь — функция просто выполнится ещё раз.
use crate::{
    facts::Facts,
    options::{self, TABS},
    page::{Kind, Page},
};
use os::{
    alloc::{string::String, vec::Vec},
    words::Words,
};

mod looks;
mod outside;
mod people;
mod system;
pub use looks::near;
pub use outside::{main_link, zone_text};
pub use people::why;
pub use system::size;

/// Номера вкладок в `TABS`: по ним `facts` знает, о чём спрашивать. Рабочему столу и экрану хватает настроек.
pub const SOUND: usize = 2;
pub const LANGUAGE: usize = 3;
pub const MOUSE: usize = 4;
pub const BLUETOOTH: usize = 5;
pub const NETWORK: usize = 6;
pub const TIME: usize = 7;
pub const DISKS: usize = 8;
pub const APPS: usize = 9;
pub const TRUST: usize = 10;
pub const UPDATE: usize = 11;
pub const ABOUT: usize = 12;

/// Чем вкладки наполняются — в том же порядке, что и в `options::TABS`.
static FILLS: [fn(&mut Page); TABS.len()] = [
    looks::desk,
    looks::screen,
    looks::sound,
    people::language,
    people::mouse,
    people::bluetooth,
    outside::network,
    outside::time,
    system::disks,
    system::apps,
    system::trust,
    system::update,
    system::about,
];

pub fn page<'a>(tab: usize, words: &'a Words, facts: &'a Facts) -> Page<'a> {
    let mut page = Page::new(words, facts);
    FILLS[tab](&mut page);
    page
}

/// Поиск по всем вкладкам: вкладка, строка, её название. Постоянные строки знает таблица; то, чего в ней нет, — сеть, наушники, диск —
/// ищется среди того, что уже известно.
pub fn search(query: &str, words: &Words, facts: &Facts) -> Vec<(usize, &'static str, String)> {
    let wanted = options::plain(query);
    let mut found: Vec<_> = options::search(query, words)
        .into_iter()
        .map(|(rank, tab, row)| (rank, tab, row, String::from(words.say(if row.is_empty() { TABS[tab].title } else { row }))))
        .collect();
    for (tab, all) in TABS.iter().enumerate() {
        for row in page(tab, words, facts).rows.into_iter().filter(|row| !all.rows.contains(&row.id) && row.kind != Kind::Head) {
            found.extend(options::rank(&wanted, &row.title, &row.about).map(|rank| (rank, tab, row.id, row.title)));
        }
    }
    found.sort_by_key(|(rank, ..)| *rank);
    found.into_iter().map(|(_, tab, id, title)| (tab, id, title)).collect()
}
