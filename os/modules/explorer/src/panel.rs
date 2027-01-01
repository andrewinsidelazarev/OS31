//! Панель: какая папка открыта, что в ней, где курсор и что отмечено.
use crate::{
    places::{Item, on_shelf},
    work::{DISKS, FIND, Job, Listed, Visit, name_of, parent},
};
use core::sync::atomic::Ordering;
use os::{
    alloc::{collections::BTreeMap, string::String, vec, vec::Vec},
    files::{Files, Info},
    words::Words,
};

/// Подходит ли имя под маску: `*` — сколько угодно любых знаков, `?` — один любой, остальное — буква в букву.
/// Идём по маске и имени вместе. Звёздочка сначала не съедает ничего; как только дальше не сошлось, возвращаемся к ней, и она съедает на
/// букву больше. Возвращаться нужно только к последней звёздочке: всё, что было до неё, уже сошлось. Поэтому и маска из десяти звёздочек
/// проверяется мгновенно, а не перебором всех способов разделить имя между ними.
pub fn fits(mask: &[char], name: &[char]) -> bool {
    let (mut at, mut here, mut star) = (0, 0, None);
    while here < name.len() {
        match mask.get(at) {
            Some('*') => {
                star = Some((at, here));
                at += 1;
            }
            Some(sign) if *sign == '?' || *sign == name[here] => (at, here) = (at + 1, here + 1),
            _ => {
                let Some((place, eaten)) = star else { return false };
                star = Some((place, eaten + 1));
                (at, here) = (place + 1, eaten + 1);
            }
        }
    }
    mask[at..].iter().all(|sign| *sign == '*')
}

/// Маски из того, что набрал человек: несколько — через `;` или `,`. Слово без звёздочек и вопросов — часть имени: «письмо»
/// находит и «Письмо другу.txt».
pub fn masks(text: &str) -> Vec<Vec<char>> {
    let whole = |mask: &str| if mask.contains(['*', '?']) { String::from(if mask == "*.*" { "*" } else { mask }) } else { os::alloc::format!("*{mask}*") };
    text.split([',', ';']).map(str::trim).filter(|mask| !mask.is_empty()).map(|mask| whole(mask).to_lowercase().chars().collect()).collect()
}

/// Панель показывает не папку, а найденное в ней и во вложенных.
pub struct Found {
    /// Что искали: как набрал человек.
    pub query: String,
    /// Поиск ещё идёт.
    pub going: bool,
    /// Найдено не всё: ключ слов, почему.
    pub short: Option<&'static str>,
    turn: u32,
    /// На каком имени в папке стоял курсор: из найденного человек вернётся туда же.
    stood: Option<String>,
}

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
    /// Номер последнего вопроса диску и куда по нему идём: путь, на каком имени встать, шаг ли это назад. Ответы на прежние вопросы не нужны:
    /// запоздавший список стёр бы найденное или вернул бы в папку, из которой человек уже ушёл.
    pub turn: u32,
    bound: Option<(String, Option<String>, Visit)>,
    /// Тихо сверяем папку с диском: на экране это не видно, пока там всё то же.
    checking: bool,
    /// Мы внутри архива: настоящий путь самого архива.
    pub archive: Option<String>,
    /// Прочитать хоть раз успели.
    pub known: bool,
    pub read_only: bool,
    pub free: Option<u32>,
    /// Диск библиотеки, и она ещё собирает его: файлов прибавится.
    pub looking: bool,
    /// Откуда пришли: по одному шагу назад.
    pub past: Vec<String>,
    /// Вместо папки показано найденное в ней. Тогда `path` — папка, где искали, а имена в списке — пути от неё.
    pub found: Option<Found>,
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
            turn: 0,
            bound: None,
            checking: false,
            known: false,
            archive: None,
            read_only: true,
            free: None,
            looking: false,
            past: Vec::new(),
            found: None,
        }
    }
    pub fn root(&self) -> bool {
        self.path == "/"
    }
    /// Открыт диск библиотеки: в нём не сами файлы, а ссылки на них.
    pub fn shelf(&self) -> bool {
        on_shelf(&self.path)
    }

    // ---- Куда идём ----

    fn ask(&mut self, path: String, select: Option<String>, way: Visit) {
        // Уходим из найденного: поиск, если он ещё идёт, больше не нужен.
        self.turn = FIND[self.number].fetch_add(1, Ordering::AcqRel) + 1;
        self.loading = true;
        self.bound = Some((path.clone(), select.clone(), way));
        DISKS.give(Job::List { panel: self.number, turn: self.turn, path, select, way, quiet: false });
    }
    pub fn go(&mut self, path: &str) {
        self.ask(path.into(), None, Visit::Go);
    }
    /// Показать то же, что показывала другая панель, и встать на то же имя.
    pub fn stand(&mut self, path: String, select: Option<String>) {
        self.ask(path, select, Visit::Go);
    }
    /// В папку выше; курсор встанет на ту, из которой вышли.
    pub fn up(&mut self) {
        let from = match &self.bound {
            // Папку ещё читают, а «вверх» нажали снова: на медленном диске так и бывает. Каждое нажатие — на ступень выше.
            Some((path, ..)) => path.clone(),
            // Из найденного «вверх» — обратно в папку, где искали.
            None if self.found.is_some() => return self.again(None),
            None => self.path.clone(),
        };
        if from != "/" {
            self.ask(parent(&from).into(), Some(name_of(&from).into()), Visit::Go);
        }
    }
    pub fn back(&mut self) {
        if let Some(path) = self.past.last().cloned() {
            self.ask(path, Some(name_of(&self.path).into()), Visit::Back);
        }
    }
    /// Прочитать ту же папку заново. `select` — на каком имени стоять, если не на прежнем. Уже идём в другую — читаем её: иначе перемена на диске
    /// вернула бы человека туда, откуда он ушёл.
    pub fn again(&mut self, select: Option<String>) {
        let (path, bound, way) = self.bound.take().unwrap_or_else(|| (self.path.clone(), None, Visit::Go));
        let before = || self.found.as_ref().and_then(|found| found.stood.clone());
        let select = bound.or(select).or_else(before);
        self.ask(path, select, way);
    }
    /// «Обновить». Найденное ищем снова, а не уходим из него в папку.
    pub fn refresh(&mut self) {
        match self.found.as_ref().map(|found| found.query.clone()) {
            Some(query) => self.find(&query),
            None => self.again(None),
        }
    }
    /// Окно снова перед человеком: пока он был в другой программе, та могла сохранить сюда файл. Сверяем молча — ни надписи «читаю», ни
    /// прыжка списка, если всё по-прежнему. О переменах на дисках библиотеки говорит она сама, а список дисков сверяется и без нас.
    pub fn check(&mut self) {
        let folder = self.known && !self.root() && !self.shelf() && self.found.is_none() && self.archive.is_none();
        if folder && !self.loading && !self.checking {
            self.checking = true;
            DISKS.give(Job::List { panel: self.number, turn: 0, path: self.path.clone(), select: None, way: Visit::Go, quiet: true });
        }
    }
    /// Ответ на `check`. `false` — он уже не нужен: человек ушёл в другую папку, ищет или папка прежняя.
    pub fn checked(&mut self, listed: &Listed) -> bool {
        self.checking = false;
        let ours = !self.loading && self.found.is_none() && listed.path == self.path;
        let was = |item: &Item| (item.path.clone(), item.info.clone());
        // Порядок в списке человек мог выбрать свой: сравниваем не по местам.
        let known: BTreeMap<_, _> = self.items.iter().map(was).collect();
        ours && listed.items.as_ref().map_or(true, |items| {
            items.len() != known.len() || items.iter().any(|item| known.get(&item.path) != Some(&item.info)) || listed.read_only != self.read_only
        })
    }
    /// Искать в этой папке и во вложенных. Список пустеет и наполняется по мере того, как поиск находит.
    pub fn find(&mut self, query: &str) {
        if self.root() || masks(query).is_empty() {
            return;
        }
        let turn = FIND[self.number].fetch_add(1, Ordering::AcqRel) + 1;
        let stood = match self.found.take() {
            Some(found) => found.stood, // ищем из найденного — папка всё та же
            None => self.items.get(self.cursor).map(|item| name_of(&item.path).into()),
        };
        self.found = Some(Found { query: query.into(), going: true, short: None, turn, stood });
        (self.turn, self.loading, self.bound) = (turn, false, None); // папку, если её как раз перечитывали, ждать больше незачем
        (self.items, self.marks, self.cursor, self.top) = (Vec::new(), Vec::new(), 0, 0);
        // В найденное нельзя вставить и в нём нечего создавать: это не папка.
        self.read_only = true;
        DISKS.give(Job::Find { panel: self.number, root: self.path.clone(), masks: query.into(), turn });
    }
    /// Есть ли здесь файл или папка с таким именем. Большие буквы и маленькие для диска одинаковы.
    pub fn has(&self, name: &str) -> bool {
        let name = name.to_lowercase();
        self.items.iter().any(|item| item.name.to_lowercase() == name)
    }
    /// Поиск нашёл ещё, и список пересортирован. Пока человек его не трогал, курсор — на первой строке: держись он за файл, который нашёлся
    /// раньше всех, тот увёз бы его хоть в самый конец. Выбрал строку, отметил или прокрутил — на экране остаётся то же, что было.
    pub fn found_more(&mut self, turn: u32, items: Vec<Item>, over: bool, short: Option<&'static str>) {
        let Some(found) = self.found.as_mut().filter(|found| found.turn == turn) else { return };
        (found.going, found.short) = (!over, short);
        let marked: Vec<String> = self.marked().map(|item| item.path.clone()).collect();
        let path = |place: usize| self.items.get(place).map(|item| item.path.clone());
        let (stood, first, seen) = (path(self.cursor), path(self.top), self.in_sight());
        let untouched = self.cursor == 0 && self.top == 0 && marked.is_empty();
        self.items.extend(items);
        self.order();
        self.marks = self.items.iter().map(|item| marked.contains(&item.path)).collect();
        if untouched {
            return;
        }
        let place = |path: Option<String>| path.and_then(|path| self.items.iter().position(|item| item.path == path)).unwrap_or(0);
        (self.cursor, self.top) = (place(stood), place(first).min(self.last_top()));
        if seen {
            self.follow(); // прокрутил колесом, и курсора не видно — не дёргаем список к нему
        }
    }
    /// К самому файлу — из найденного или с диска библиотеки: в его папку, курсор — на нём. `path` — настоящий путь файла.
    pub fn reveal(&mut self, path: &str) {
        self.ask(parent(path).into(), Some(name_of(path).into()), Visit::Go);
    }
    /// Цель ссылки узнаёт тот же поток, который читает папку. Медленный диск не задерживает окно.
    pub fn locate(&mut self, path: String) {
        self.ask(path, None, Visit::Locate);
    }
    /// Папку прочитали.
    pub fn take(&mut self, listed: Listed) {
        let located = matches!(self.bound, Some((_, _, Visit::Locate)));
        (self.loading, self.bound) = (false, None);
        let Ok(items) = listed.items else { return };
        let searched = self.found.take().is_some(); // места в найденном ничего не говорят о местах в папке
        let same = listed.path == self.path && self.known;
        let top = self.top;
        let marked: Vec<String> = if same && !located { self.marked().map(|item| item.path.clone()).collect() } else { Vec::new() };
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
        (self.path, self.items, self.read_only, self.free, self.looking) = (listed.path, items, listed.read_only, listed.free, listed.looking);
        self.archive = listed.archive;
        self.order();
        self.marks = self.items.iter().map(|item| marked.contains(&item.path)).collect();
        let place = |path: &dyn Fn(&Item) -> bool| self.items.iter().position(path);
        let wanted = listed.select.and_then(|name| place(&|item| name_of(&item.path) == name));
        let before = self.cursor;
        self.cursor = wanted
            .or_else(|| place(&|item| Some(&item.path) == stood.as_ref()))
            .unwrap_or(if same && !searched { before } else { 0 })
            .min(self.items.len().saturating_sub(1));
        if !same || searched {
            self.top = 0;
        }
        self.follow();
        if listed.quiet {
            self.top = top.min(self.last_top()); // человек мог прокрутить список колесом: оттуда, где он смотрит, не уводим
        }
    }

    // ---- Порядок, курсор, отметки ----

    fn order(&mut self) {
        let (column, backward) = self.sort;
        if self.root() {
            return; // диски стоят так, как их знает ОС
        }
        if self.shelf() && self.found.is_none() && self.sort == (Column::Name, false) {
            return; // порядок библиотеки: разделы — от главного, «Недавние» — от новых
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
        if self.shelf() && self.found.is_none() && self.sort == (Column::Name, false) {
            return self.again(None); // свой порядок знает только библиотека
        }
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
    /// Пути выбранного. С диска библиотеки — настоящие: копировать, удалять и помнить нужно сам файл, а не место в сегодняшнем списке.
    pub fn paths(&self) -> Vec<String> {
        let paths: Vec<String> = self.chosen().into_iter().map(|item| item.path.clone()).collect();
        if !self.shelf() {
            return paths;
        }
        match Files::open() {
            Ok(files) => paths.into_iter().map(|path| files.real(&path).unwrap_or(path)).collect(),
            Err(_) => paths,
        }
    }
    /// Всё выбранное — файлы и приложения с диска библиотеки: у них есть настоящее место, и их можно удалить. Папки на нём придуманы.
    pub fn real_things(&self) -> bool {
        let chosen = self.chosen();
        self.shelf() && !chosen.is_empty() && chosen.iter().all(|item| !item.info.folder || item.app().is_some())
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
        let all = !self.root();
        self.marks.fill(all);
    }
    /// Отметить всё, чьё имя подходит под маску; прежние отметки остаются. В маске `*` — сколько угодно любых знаков (и ни
    /// одного), `?` — ровно один; большие и маленькие буквы не различаются. Масок может быть несколько — через запятую или
    /// точку с запятой: `*.jpg;*.png`. Привычное `*.*` значит «всё», как в DOS, даже если точки в имени нет.
    pub fn mark_mask(&mut self, masks: &str) {
        if self.root() {
            return;
        }
        let masks: Vec<Vec<char>> = masks
            .split([',', ';'])
            .map(str::trim)
            .filter(|mask| !mask.is_empty())
            .map(|mask| if mask == "*.*" { "*" } else { mask })
            .map(|mask| mask.to_lowercase().chars().collect())
            .collect();
        for (item, mark) in self.items.iter().zip(&mut self.marks) {
            let name: Vec<char> = item.name.to_lowercase().chars().collect();
            *mark |= masks.iter().any(|mask| fits(mask, &name));
        }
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
    /// Видно ли то, на чём курсор: колесо мыши прокручивает список, а курсор оставляет на месте.
    pub fn in_sight(&self) -> bool {
        (self.top..self.top + self.rows).contains(&self.cursor)
    }
    /// Найти имя по первым буквам. Папки библиотеки называются по-русски, а на диске их имена английские: подходит и то и другое, но видимое —
    /// раньше.
    pub fn seek(&mut self, start: &str, words: &Words) -> bool {
        let start = start.to_lowercase();
        let place = |name: &dyn Fn(&Item) -> String| self.items.iter().position(|item| name(item).to_lowercase().starts_with(&start));
        let found = place(&|item| item.title(words)).or_else(|| place(&|item| item.name.clone()));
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
