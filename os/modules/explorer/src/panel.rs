//! Панель: какая папка открыта, что в ней, где курсор и что отмечено.
use crate::{
    places::Item,
    work::{DISKS, Job, Listed, name_of, parent},
};
use os::{
    alloc::{string::String, vec, vec::Vec},
    files::Info,
};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Column {
    Name,
    Size,
    Time,
}
pub struct Panel {
    pub number: usize,
    pub path: String,
    pub items: Vec<Item>,
    pub marks: Vec<bool>,
    pub cursor: usize,
    /// Первая видная строка и сколько их помещается.
    pub top: usize,
    pub rows: usize,
    pub sort: (Column, bool),
    /// Папку ещё читают.
    pub loading: bool,
    /// Прочитать хоть раз успели.
    pub known: bool,
    pub read_only: bool,
    pub free: Option<u32>,
    /// Откуда пришли: по одному шагу назад.
    pub past: Vec<String>,
}
impl Panel {
    pub fn new(number: usize) -> Panel {
        Panel {
            number,
            path: "/".into(),
            items: Vec::new(),
            marks: Vec::new(),
            cursor: 0,
            top: 0,
            rows: 1,
            sort: (Column::Name, false),
            loading: false,
            known: false,
            read_only: true,
            free: None,
            past: Vec::new(),
        }
    }
    pub fn root(&self) -> bool {
        self.path == "/"
    }

    // ---- Куда идём ----

    fn ask(&mut self, path: String, select: Option<String>, back: bool) {
        self.loading = true;
        DISKS.give(Job::List { panel: self.number, path, select, back });
    }
    pub fn go(&mut self, path: &str) {
        self.ask(path.into(), None, false);
    }
    /// В папку выше; курсор встанет на ту, из которой вышли.
    pub fn up(&mut self) {
        if !self.root() {
            self.ask(parent(&self.path).into(), Some(name_of(&self.path).into()), false);
        }
    }
    pub fn back(&mut self) {
        if let Some(path) = self.past.last().cloned() {
            self.ask(path, Some(name_of(&self.path).into()), true);
        }
    }
    /// Прочитать ту же папку заново. `select` — на каком имени стоять, если не на прежнем.
    pub fn again(&mut self, select: Option<String>) {
        self.ask(self.path.clone(), select, false);
    }
    /// Папку прочитали.
    pub fn take(&mut self, listed: Listed) {
        self.loading = false;
        let Ok(items) = listed.items else { return };
        let same = listed.path == self.path && self.known;
        let marked: Vec<String> = if same { self.marked().map(|item| item.path.clone()).collect() } else { Vec::new() };
        let stood = self.items.get(self.cursor).map(|item| item.path.clone()).filter(|_| same);
        if listed.back {
            self.past.pop();
        } else if !same && self.known {
            self.past.push(core::mem::take(&mut self.path));
            if self.past.len() > 50 {
                self.past.remove(0);
            }
        }
        self.known = true;
        (self.path, self.items, self.read_only, self.free) = (listed.path, items, listed.read_only, listed.free);
        self.order();
        self.marks = self.items.iter().map(|item| marked.contains(&item.path)).collect();
        let place = |path: &dyn Fn(&Item) -> bool| self.items.iter().position(path);
        let wanted = listed.select.and_then(|name| place(&|item| name_of(&item.path) == name));
        let before = self.cursor;
        self.cursor = wanted
            .or_else(|| place(&|item| Some(&item.path) == stood.as_ref()))
            .unwrap_or(if same { before } else { 0 })
            .min(self.items.len().saturating_sub(1));
        if !same {
            self.top = 0;
        }
        self.follow();
    }

    // ---- Порядок, курсор, отметки ----

    fn order(&mut self) {
        let (column, backward) = self.sort;
        if self.root() {
            return; // диски стоят так, как их знает ОС
        }
        self.items.sort_by(|a, b| {
            let by_name = || a.name.to_lowercase().cmp(&b.name.to_lowercase());
            let order = match column {
                Column::Name => by_name(),
                Column::Size => a.info.size.cmp(&b.info.size).then_with(by_name),
                Column::Time => a.info.modified.cmp(&b.info.modified).then_with(by_name),
            };
            // Папки — всегда сверху.
            b.info.folder.cmp(&a.info.folder).then(if backward { order.reverse() } else { order })
        });
    }
    /// Нажали на заголовок столбика: второй раз на тот же — в обратном порядке.
    pub fn sort_by(&mut self, column: Column) {
        // Большие и новые человеку обычно нужнее.
        self.sort = if self.sort.0 == column { (column, !self.sort.1) } else { (column, column != Column::Name) };
        let stood = self.items.get(self.cursor).map(|item| item.path.clone());
        let marked: Vec<String> = self.marked().map(|item| item.path.clone()).collect();
        self.order();
        self.marks = self.items.iter().map(|item| marked.contains(&item.path)).collect();
        self.cursor = self.items.iter().position(|item| Some(&item.path) == stood.as_ref()).unwrap_or(0);
        self.follow();
    }
    pub fn marked(&self) -> impl Iterator<Item = &Item> {
        self.items.iter().zip(&self.marks).filter(|(_, marked)| **marked).map(|(item, _)| item)
    }
    /// С чем работать: отмеченное, а если отметок нет — то, на чём курсор.
    pub fn chosen(&self) -> Vec<&Item> {
        let marked: Vec<&Item> = self.marked().collect();
        if marked.is_empty() { self.items.get(self.cursor).into_iter().collect() } else { marked }
    }
    pub fn paths(&self) -> Vec<String> {
        self.chosen().into_iter().map(|item| item.path.clone()).collect()
    }
    pub fn mark(&mut self, place: usize) {
        if !self.root()
            && let Some(mark) = self.marks.get_mut(place)
        {
            *mark ^= true;
        }
    }
    pub fn mark_range(&mut self, to: usize) {
        if !self.root() {
            let (from, to) = (self.cursor.min(to), self.cursor.max(to).min(self.marks.len().saturating_sub(1)));
            self.marks[from..=to].fill(true);
        }
    }
    pub fn mark_all(&mut self) {
        let all = !self.root() && !self.marks.iter().all(|mark| *mark);
        self.marks.fill(all);
    }
    pub fn unmark(&mut self) {
        self.marks = vec![false; self.items.len()];
    }
    /// Передвинуть курсор.
    pub fn step(&mut self, by: isize) {
        self.cursor = self.cursor.saturating_add_signed(by).min(self.items.len().saturating_sub(1));
        self.follow();
    }
    /// Курсор должен быть виден.
    pub fn follow(&mut self) {
        self.top = self.top.clamp((self.cursor + 1).saturating_sub(self.rows), self.cursor).min(self.last_top());
    }
    pub fn last_top(&self) -> usize {
        self.items.len().saturating_sub(self.rows)
    }
    pub fn scroll(&mut self, by: isize) {
        self.top = self.top.saturating_add_signed(by).min(self.last_top());
    }
    /// Найти имя по первым буквам.
    pub fn seek(&mut self, start: &str) -> bool {
        let start = start.to_lowercase();
        let found = self.items.iter().position(|item| item.name.to_lowercase().starts_with(&start));
        if let Some(place) = found {
            self.cursor = place;
            self.follow();
        }
        found.is_some()
    }
    pub fn size_of_marked(&self) -> u64 {
        self.marked().map(|item| &item.info).filter(|info| !info.folder).map(|info: &Info| info.size).sum()
    }
}
