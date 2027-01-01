//! Оглавление архива деревом.
//!
//! В архиве папок, по сути, нет: он хранит полные пути файлов, «GAMES/ELITE/readme.txt», а о папках часто и вовсе молчит. Дерево собираем из путей.
//! Имён мы не копируем: список, каким его прислала служба `formats`, остаётся в памяти как есть, а узел помнит, где в нём лежит его имя.
//!
//! ПОИСК. Чтобы дойти до файла, надо в каждой папке найти следующее имя, а файлов в архиве бывает и шестьдесят тысяч. Поэтому рядом лежит таблица: из
//! номера папки и имени получается число, оно — место в таблице, а там — номер узла. Занято другим — смотрим следующее место.
//!
//! БОЛЬШИЕ И МАЛЫЕ БУКВЫ. На дисках FAT это одно и то же, и программа может спросить README.TXT, когда в архиве readme.txt. Поэтому и здесь имена
//! сравниваем без учёта букв, а число для таблицы считаем по малым.
//!
//! ОДИНАКОВЫЕ ИМЕНА в одной папке архива бывают, а в папке на диске — нет. Второй файл получает имя «readme (2).txt». Так же и «Makefile» рядом с
//! «makefile»: иначе, распаковывая на диск, второй молча лёг бы на место первого.
use crate::{
    Error, Result,
    abi::*,
    codec::{add, room},
    files,
};
use alloc::{format, string::String, vec::Vec};
use core::ops::Range;

const NONE: u32 = u32::MAX;
/// Столько раз подбираем «(2)», «(3)»… Дальше берём номер, который точно свободен: в нарочно испорченном архиве одно имя может стоять и тысячи раз.
const TRIES: usize = 20;

pub struct Node {
    /// Имя — кусок `Tree::text`.
    name: Range<u32>,
    pub folder: bool,
    /// Признаки из архива: `ARCHIVE_LOCKED`, `ARCHIVE_UNKNOWN`.
    pub marks: u16,
    pub modified: u32,
    pub size: u64,
    /// Который он в архиве. У папки, о которой архив промолчал, — `NONE`.
    pub entry: u32,
    pub(super) parent: u32,
    first: u32,
    last: u32,
    next: u32,
}
pub struct Tree {
    /// Список из архива, а за ним — имена, которые придумали мы.
    text: Vec<u8>,
    /// Нулевой — сам архив.
    nodes: Vec<Node>,
    /// Таблица поиска; её размер — степень двойки, и занята она не больше чем наполовину.
    places: Vec<u32>,
    /// Своё у каждого дерева: иначе имена, у которых числа совпадут, можно было бы подобрать заранее.
    salt: u32,
}

fn small(name: &str) -> impl Iterator<Item = char> {
    name.chars().flat_map(char::to_lowercase)
}

impl Tree {
    /// `list` — `struct archive_entry` подряд, `zone` — на сколько секунд местное время впереди Гринвича.
    pub fn new(list: Vec<u8>, zone: i32) -> Result<Tree> {
        let end = list.len();
        let mut tree = Tree { text: list, nodes: Vec::new(), places: table(1024)?, salt: crate::clock_us() as u32 };
        add(&mut tree.nodes, Node { name: 0..0, folder: true, marks: 0, modified: 0, size: 0, entry: NONE, parent: 0, first: NONE, last: NONE, next: NONE })?;
        let (mut at, mut entry) = (0, 0);
        while at < end {
            let head: [u8; 16] = tree.text[at..end].first_chunk().copied().ok_or(Error::BAD_VALUE)?;
            let four = |at: usize| u32::from_le_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]);
            let two = |at: usize| u16::from_le_bytes([head[at], head[at + 1]]);
            let (size, time, flags, name) = (u64::from(four(4)) << 32 | u64::from(four(0)), four(8), two(12), at + 16..at + 16 + usize::from(two(14)));
            if name.is_empty() || name.end > end || core::str::from_utf8(&tree.text[name.clone()]).is_err() {
                return Err(Error::BAD_VALUE);
            }
            at = name.end.next_multiple_of(4);
            // Каким был пояс у того, кто собирал архив, никто не знает: считаем, что наш.
            let modified = if u32::from(flags) & ARCHIVE_LOCAL_TIME != 0 && time != 0 { time.saturating_add_signed(-zone) } else { time };
            tree.take(name, size, modified, flags, entry)?;
            entry += 1;
        }
        Ok(tree)
    }
    fn take(&mut self, path: Range<usize>, size: u64, modified: u32, flags: u16, entry: u32) -> Result {
        let is_folder = u32::from(flags) & ARCHIVE_FOLDER != 0;
        let (mut parent, mut from) = (0, path.start);
        loop {
            let end = self.text[from..path.end].iter().position(|&byte| byte == b'/').map_or(path.end, |size| from + size);
            let (name, last) = (from..end, end == path.end);
            // Служба форматов таких частей не присылает, но по этим именам пишут на диск: «..» вывело бы файл из папки, куда распаковывают.
            if matches!(self.word(&name), "" | "." | "..") {
                return Err(Error::BAD_VALUE);
            }
            let old = self.find(parent, self.word(&name));
            if last && !is_folder {
                let name = if old.is_some() { self.other(parent, name)? } else { name };
                let marks = flags & (ARCHIVE_LOCKED | ARCHIVE_UNKNOWN) as u16;
                self.put(Node { name: short(&name), folder: false, marks, modified, size, entry, parent, first: NONE, last: NONE, next: NONE })?;
                return Ok(());
            }
            let folder = match old {
                Some(old) if self.nodes[old as usize].folder => old,
                old => {
                    // Файл с именем папки: в архиве бывает и такое. Папка важнее — в ней другие файлы.
                    if let Some(file) = old {
                        let name = self.other(parent, name.clone())?;
                        self.nodes[file as usize].name = short(&name);
                        self.note(file)?;
                    }
                    self.put(Node {
                        name: short(&name),
                        folder: true,
                        marks: 0,
                        modified: 0,
                        size: 0,
                        entry: NONE,
                        parent,
                        first: NONE,
                        last: NONE,
                        next: NONE,
                    })?
                }
            };
            if last {
                (self.nodes[folder as usize].modified, self.nodes[folder as usize].entry) = (modified, entry);
                return Ok(());
            }
            (parent, from) = (folder, end + 1);
        }
    }
    /// Имя, которого в этой папке ещё нет: «readme (2).txt».
    fn other(&mut self, parent: u32, name: Range<usize>) -> Result<Range<usize>> {
        let whole = self.word(&name);
        let (stem, tail) = whole.rfind('.').filter(|&dot| dot != 0).map_or((whole, ""), |dot| whole.split_at(dot));
        let new = (2..2 + TRIES).chain(self.nodes.len()..).map(|number| format!("{stem} ({number}){tail}")).find(|new| self.find(parent, new).is_none());
        let new = new.ok_or(Error::BAD_VALUE)?;
        self.text.try_reserve(new.len()).map_err(|_| Error::NO_MEMORY)?;
        crate::spare(new.len())?;
        let from = self.text.len();
        self.text.extend(new.as_bytes());
        Ok(from..self.text.len())
    }
    /// Новый узел: последний в своей папке.
    fn put(&mut self, node: Node) -> Result<u32> {
        let (number, parent) = (self.nodes.len() as u32, node.parent as usize);
        add(&mut self.nodes, node)?;
        match self.nodes[parent].last {
            NONE => self.nodes[parent].first = number,
            last => self.nodes[last as usize].next = number,
        }
        self.nodes[parent].last = number;
        self.note(number)?;
        Ok(number)
    }
    /// Записать узел в таблицу.
    fn note(&mut self, number: u32) -> Result {
        // Прежнее место файла, которому сменили имя, остаётся занятым: отсюда запас.
        if self.nodes.len() * 2 >= self.places.len() {
            let mut places = table(self.places.len() * 2)?;
            for number in 1..self.nodes.len() as u32 {
                self.settle(&mut places, number);
            }
            self.places = places;
            return Ok(());
        }
        let mut places = core::mem::take(&mut self.places);
        self.settle(&mut places, number);
        self.places = places;
        Ok(())
    }
    fn settle(&self, places: &mut [u32], number: u32) {
        let node = &self.nodes[number as usize];
        let mut place = self.place(node.parent, self.name(node));
        while places[place & places.len() - 1] != NONE {
            place += 1;
        }
        let place = place & places.len() - 1;
        places[place] = number;
    }
    fn place(&self, parent: u32, name: &str) -> usize {
        small(name).fold(self.salt ^ parent.wrapping_mul(0x9E37_79B1), |sum, sign| (sum ^ sign as u32).wrapping_mul(0x0100_0193).rotate_left(5)) as usize
    }
    fn find(&self, parent: u32, name: &str) -> Option<u32> {
        let mut place = self.place(parent, name);
        loop {
            let number = self.places[place & self.places.len() - 1];
            if number == NONE {
                return None;
            }
            let node = &self.nodes[number as usize];
            if node.parent == parent && small(self.name(node)).eq(small(name)) {
                return Some(number);
            }
            place += 1;
        }
    }
    fn word(&self, name: &Range<usize>) -> &str {
        core::str::from_utf8(&self.text[name.clone()]).unwrap_or("") // проверено в new
    }
    fn name(&self, node: &Node) -> &str {
        self.word(&(node.name.start as usize..node.name.end as usize))
    }

    /// Что лежит по пути внутри архива: «/ELITE/readme.txt», «/» — сам архив.
    pub fn look(&self, path: &str) -> Option<&Node> {
        self.walk(path).map(|number| self.node(number))
    }
    pub(super) fn node(&self, number: u32) -> &Node {
        &self.nodes[number as usize]
    }
    /// Путь узла от узла `top`: «ELITE/readme.txt». У него самого — пусто.
    pub(super) fn way(&self, top: u32, mut number: u32) -> String {
        let mut names = Vec::new();
        while number != top && number != 0 {
            let node = self.node(number);
            names.push(self.name(node));
            number = node.parent;
        }
        names.reverse();
        names.join("/")
    }
    /// Обойти всё, что лежит в узле `top`, начиная с него самого: папка — раньше того, что в ней.
    pub(super) fn each(&self, top: u32, mut see: impl FnMut(u32) -> Result) -> Result {
        let mut number = top;
        loop {
            see(number)?;
            let first = self.node(number).first;
            if first != NONE {
                number = first;
                continue;
            }
            // Папка кончилась — к той, что стоит за нею.
            while number != top && self.node(number).next == NONE {
                number = self.node(number).parent;
            }
            if number == top {
                return Ok(());
            }
            number = self.node(number).next;
        }
    }
    pub(super) fn walk(&self, path: &str) -> Option<u32> {
        let parts = path.split('/').filter(|part| !part.is_empty());
        parts.into_iter().try_fold(0, |folder, part| if self.nodes[folder as usize].folder { self.find(folder, part) } else { None })
    }
    /// Записи папки, начиная с узла `from` (0 — с первой), сколько поместится в `room` байтов. Ответ — и с какого узла продолжить.
    pub fn list(&self, path: &str, from: u32, room: usize) -> Result<(Vec<u8>, u32)> {
        let folder = self.walk(path).ok_or(Error::NOT_FOUND)?;
        let mut number = match (&self.nodes[folder as usize], from) {
            (node, _) if !node.folder => return Err(Error::BAD_VALUE),
            (node, 0) => node.first,
            _ if self.nodes.get(from as usize).is_none_or(|node| node.parent != folder) => return Err(Error::BAD_VALUE),
            _ => from,
        };
        let mut out = Vec::new();
        while number != NONE {
            let node = &self.nodes[number as usize];
            if !files::entry(&mut out, room, self.name(node), node.folder, node.size, node.modified) {
                return if out.is_empty() { Err(Error::TOO_BIG) } else { Ok((out, number)) };
            }
            number = node.next;
        }
        Ok((out, 0))
    }
}

fn short(name: &Range<usize>) -> Range<u32> {
    name.start as u32..name.end as u32
}
fn table(size: usize) -> Result<Vec<u32>> {
    let mut table: Vec<u32> = room(size)?;
    table.fill(NONE);
    Ok(table)
}
