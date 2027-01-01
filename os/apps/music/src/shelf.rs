//! Вкладка «Библиотека»: музыка со всех дисков. Искать умеет служба `library`, здесь — что спросить и какие строки показать.
use crate::work::{Find, Found, SHELF};
use os::{
    abi::*,
    alloc::{string::String, vec::Vec},
    library::{List, Row, State, Wish},
    ui::Line,
};

/// Разделы в том порядке, в каком они стоят в списке, и их слова.
pub struct Section {
    kind: u32,
    what: u32,
    pub word: &'static str,
}
const fn section(kind: u32, what: u32, word: &'static str) -> Section {
    Section { kind, what, word }
}
pub const SECTIONS: [Section; 6] = [
    section(LIBRARY_MUSIC, LIBRARY_ITEMS, "songs"),
    section(LIBRARY_MUSIC, LIBRARY_ARTISTS, "artists"),
    section(LIBRARY_MUSIC, LIBRARY_ALBUMS, "albums"),
    section(LIBRARY_PLAYLISTS, LIBRARY_ITEMS, "playlists"),
    section(LIBRARY_MUSIC, LIBRARY_FOLDERS, "folders"),
    section(LIBRARY_MUSIC, LIBRARY_TYPES, "types"),
];

#[derive(Default)]
pub struct Shelf {
    /// Какой раздел открыт: номер в `SECTIONS`.
    pub section: usize,
    pub search: Line,
    pub typing: bool,
    order: u32,
    list: Option<List>,
    /// Ищем: ответа ещё нет. За это время могло понадобиться искать ещё раз.
    waiting: bool,
    again: bool,
    pub state: State,
    /// Службы библиотеки нет.
    pub absent: bool,
    /// Прочитанные строки списка: с какой и они сами. Весь список в памяти не нужен: песен бывают тысячи.
    page: (usize, Vec<Row>),
    /// Что в строках списка, который на экране, и в том, который уже спросили.
    shown: u32,
    asked: u32,
    pub top: usize,
    pub pick: Option<usize>,
}
impl Shelf {
    /// Что сейчас в строках: `LIBRARY_ITEMS` — сами файлы, остальное — группы песен.
    pub fn what(&self) -> u32 {
        self.shown
    }
    /// Что просить у библиотеки. Набрали слово — ищут песню, как бы список ни был разложен: среди расширений или папок её не найти.
    fn wanted(&self) -> u32 {
        if self.search.text.trim().is_empty() { SECTIONS[self.section].what } else { LIBRARY_ITEMS }
    }
    /// Строки — файлы-списки, а не песни.
    pub fn playlists(&self) -> bool {
        SECTIONS[self.section].kind == LIBRARY_PLAYLISTS
    }
    pub fn count(&self) -> usize {
        self.list.as_ref().map_or(0, |list| list.count)
    }
    pub fn busy(&self) -> bool {
        self.waiting
    }
    /// Ни разу ещё не спрашивали.
    pub fn fresh(&self) -> bool {
        self.order == 0
    }
    pub fn wish(&self) -> Wish {
        Wish { kind: SECTIONS[self.section].kind, what: self.wanted(), order: LIBRARY_BY_NAME, words: self.search.text.trim().into(), inside: None }
    }
    /// Что искать, чтобы получить все песни этой строки: песня — она сама, группа — всё, что в ней.
    pub fn inside(&self, row: &Row) -> Wish {
        Wish { what: LIBRARY_ITEMS, words: String::new(), inside: Some((self.what(), row.key.clone())), ..self.wish() }
    }
    /// Спросить службу. `keep` — список тот же, просто подрос: держать на месте то, что человек видит.
    pub fn find(&mut self, keep: bool) {
        if !keep {
            (self.top, self.pick) = (0, None);
        }
        if self.waiting && keep {
            self.again = true;
            return;
        }
        let anchor = self.pick.unwrap_or(self.top);
        let near = if keep { self.row(anchor).map(|row| (anchor, if row.key.is_empty() { row.path } else { row.key })) } else { None };
        self.order += 1;
        self.waiting = true;
        self.asked = self.wanted();
        SHELF.give(Find { order: self.order, wish: self.wish(), near });
    }
    pub fn found(&mut self, found: Found) {
        if found.order != self.order {
            return;
        }
        self.waiting = false;
        self.state = found.state;
        self.shown = self.asked;
        match found.list {
            Ok(list) => {
                let anchor = self.pick.unwrap_or(self.top);
                if let Some(near) = found.near {
                    self.top = (self.top + near).saturating_sub(anchor);
                    self.pick = self.pick.map(|_| near);
                }
                self.pick = self.pick.filter(|pick| *pick < list.count);
                (self.list, self.absent) = (Some(list), false);
            }
            Err(why) => (self.list, self.absent) = (None, why != os::Error::TIMEOUT),
        }
        self.page = (0, Vec::new());
        if core::mem::take(&mut self.again) {
            self.find(true);
        }
    }
    /// Строка списка. Читаем сразу много вокруг неё: дальше почти всегда нужны соседние.
    pub fn row(&mut self, at: usize) -> Option<Row> {
        let list = self.list.as_ref().filter(|list| at < list.count)?;
        let (from, rows) = &self.page;
        if at < *from || at >= from + rows.len() {
            let from = at.saturating_sub(24);
            self.page = (from, list.rows(from, 24576).unwrap_or_default());
        }
        self.page.1.get(at - self.page.0).cloned()
    }
    /// То же, но только из уже прочитанного: для рисунка.
    pub fn seen(&self, at: usize) -> Option<&Row> {
        self.page.1.get(at.checked_sub(self.page.0)?)
    }
}
