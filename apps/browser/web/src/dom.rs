//! Дерево страницы.
//!
//! Узлы лежат одним списком и ссылаются друг на друга номерами. Номер 0 значит «никого». Освободившийся номер достаётся
//! следующему новому узлу, поэтому список не растёт без конца.
use crate::{css::style::Style, names::{Name, Names, n}};
use alloc::{boxed::Box, rc::Rc, string::String, vec::Vec};

pub type Id = u32;
/// Сам документ всегда лежит под этим номером.
pub const DOCUMENT: Id = 1;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Free,
    Document,
    Element,
    Text,
    Comment,
    Fragment,
    /// Внутреннее дерево элемента (shadow root); его хозяин — в `host`.
    Shadow,
    Doctype,
}
/// Чей это тег: `<a>` из HTML и `<a>` из SVG — разные вещи.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Space {
    Html,
    Svg,
    Math,
    /// Документы XML со своими именами: лента новостей, ответ сервера. Таким же помечен и сам документ.
    Other,
}
pub mod flag {
    /// Узел стоит в документе, а не сам по себе.
    pub const CONNECTED: u16 = 1;
    /// Стиль узла пора посчитать заново.
    pub const RESTYLE: u16 = 2;
    /// То же нужно кому-то внутри.
    pub const RESTYLE_BELOW: u16 = 4;
    /// Скрипт уже исполняли (или пробовали).
    pub const STARTED: u16 = 8;
    /// Объекту JavaScript этого узла что-то дописали: пока узел жив, объект терять нельзя.
    pub const KEEP: u16 = 16;
    /// Узел помечен при уборке мусора.
    pub const MARKED: u16 = 32;
    /// Элемент создала программа, а не разбор HTML.
    pub const BY_SCRIPT: u16 = 64;
    /// Свой элемент (`customElements`), и его класс уже запущен.
    pub const UPGRADED: u16 = 128;
    /// Скрипт стоит в тексте страницы: его запустит разбор HTML, когда дочитает до конца.
    pub const PARSED: u16 = 256;
    /// Программа сказала `script.async = false`: исполнять в том порядке, в каком вставили.
    pub const IN_ORDER: u16 = 512;
    /// Коробки этого узла пора собрать заново.
    pub const RESHAPE: u16 = 1024;
    /// То же нужно кому-то внутри.
    pub const RESHAPE_BELOW: u16 = 2048;
    /// Стоит в верхнем слое: модальное окно (`dialog.showModal()`) или всплывающее (`popover`). Рисуется поверх всей страницы.
    pub const TOP: u16 = 4096;
    /// Свой элемент, у которого класс уже был (`:defined`). В отличие от `UPGRADED` остаётся, даже когда программы страницы остановлены.
    pub const DEFINED: u16 = 8192;
}
pub struct Attr {
    pub name: Name,
    /// У сотен элементов значения одни и те же, поэтому одинаковые лежат в памяти один раз: см. `Dom::value`.
    pub value: Rc<str>,
}
/// То, что есть у немногих узлов.
#[derive(Default)]
pub struct Extra {
    /// Содержимое `<template>`: оно лежит отдельно и на странице не видно.
    pub content: Id,
    pub shadow: Id,
    /// Хозяин внутреннего дерева.
    pub host: Id,
    /// Набранное в поле. `None` — его ещё не меняли, действует атрибут `value`.
    pub value: Option<String>,
    pub checked: Option<bool>,
    pub selected: Option<bool>,
    /// Курсор и выделение в поле, в знаках.
    pub caret: (u32, u32),
    pub scroll: (f32, f32),
    pub indeterminate: bool,
    /// Номер картинки в списке страницы.
    pub image: u32,
    /// Свойства, которые сейчас ведёт `element.animate()`: описания CSS через точку с запятой. Они сильнее атрибута `style`.
    pub moving: String,
}
pub struct Node {
    pub kind: Kind,
    pub space: Space,
    pub flags: u16,
    pub tag: Name,
    pub parent: Id,
    pub first: Id,
    pub last: Id,
    pub prev: Id,
    pub next: Id,
    /// Объект JavaScript этого узла; 0 — ещё не понадобился.
    pub wrapper: u32,
    /// Коробка этого элемента в раскладке; 0 — её нет: он невидим или стоит в строке.
    pub layout: u32,
    /// Готовый стиль; у невидимых его нет.
    pub style: Option<Rc<Style>>,
    pub attrs: Vec<Attr>,
    /// Имена из атрибута `class`: по ним стили ищут элементы чаще всего.
    pub classes: Vec<Name>,
    pub text: String,
    pub extra: Option<Box<Extra>>,
}
/// Что изменилось — для `MutationObserver`.
pub struct Record {
    pub what: What,
    pub target: Id,
    pub added: Vec<Id>,
    pub removed: Vec<Id>,
    pub prev: Id,
    pub next: Id,
    pub attr: Name,
    pub old: Option<String>,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum What {
    Children,
    Attributes,
    Text,
}
pub struct Dom {
    pub names: Names,
    pub nodes: js::Chunks<Node>,
    free: Vec<Id>,
    /// Страница без `<!doctype html>`: у таких браузеры сохраняют старые странности.
    pub quirks: bool,
    /// Строка, в которой нет букв, не выше своей картинки. Так заведено и у старых страниц, и у переходных.
    pub loose: bool,
    /// Кто-то ждёт сообщений об изменениях: только тогда их и записывают.
    pub watched: bool,
    pub records: Vec<Record>,
    /// Узлы, которые вошли в документ и вышли из него: скрипты, стили, картинки, свои элементы.
    pub arrived: Vec<Id>,
    pub left: Vec<Id>,
    /// Растёт при любой перемене, от которой зависит вид страницы.
    pub changes: u32,
    /// Растёт, когда меняется состав дерева: живые списки по нему узнают, что пора собраться заново.
    pub shape: u32,
    /// Внутренние деревья элементов. Какое-то из них вошло в документ или вышло — пора пересмотреть, чьи где стили.
    pub shadows: Vec<Id>,
    pub shadows_changed: bool,
    /// Слоты, в которых теперь показано другое: каждому положено событие `slotchange`.
    pub slots_changed: Vec<Id>,
    /// Верхний слой по порядку: последний — самый верхний.
    pub top: Vec<Id>,
    recent: Box<[Option<Rc<str>>; RECENT]>,
}
/// Сколько значений атрибутов помним, чтобы не хранить одинаковые дважды.
const RECENT: usize = 256;
const NOBODY: Node = Node {
    kind: Kind::Free,
    space: Space::Html,
    flags: 0,
    tag: n::empty,
    parent: 0,
    first: 0,
    last: 0,
    prev: 0,
    next: 0,
    wrapper: 0,
    layout: 0,
    style: None,
    attrs: Vec::new(),
    classes: Vec::new(),
    text: String::new(),
    extra: None,
};
impl Default for Dom {
    fn default() -> Dom {
        let mut dom = Dom {
            names: Names::default(),
            nodes: js::Chunks::new(),
            free: Vec::new(),
            quirks: false,
            loose: false,
            watched: false,
            records: Vec::new(),
            arrived: Vec::new(),
            left: Vec::new(),
            shadows: Vec::new(),
            shadows_changed: false,
            slots_changed: Vec::new(),
            top: Vec::new(),
            changes: 1,
            shape: 1,
            recent: Box::new([const { None }; RECENT]),
        };
        dom.nodes.push(NOBODY);
        dom.nodes.push(Node { kind: Kind::Document, flags: flag::CONNECTED, ..NOBODY });
        dom
    }
}
impl Dom {
    /// По каким правилам живёт страница: 0 — нынешним, 1 — переходным, 2 — старым.
    pub fn set_rules(&mut self, rules: u8) {
        (self.quirks, self.loose, self.names.old) = (rules == 2, rules > 0, rules == 2);
    }
}
impl core::ops::Index<Id> for Dom {
    type Output = Node;
    fn index(&self, id: Id) -> &Node {
        &self.nodes[id as usize]
    }
}
impl core::ops::IndexMut<Id> for Dom {
    fn index_mut(&mut self, id: Id) -> &mut Node {
        &mut self.nodes[id as usize]
    }
}
impl Node {
    pub fn is_element(&self) -> bool {
        self.kind == Kind::Element
    }
    /// Элемент HTML с этим тегом.
    pub fn is(&self, tag: Name) -> bool {
        self.kind == Kind::Element && self.tag == tag && self.space == Space::Html
    }
    pub fn is_text(&self) -> bool {
        self.kind == Kind::Text
    }
    /// Может ли у узла быть что-то внутри.
    pub fn is_parent(&self) -> bool {
        matches!(self.kind, Kind::Document | Kind::Element | Kind::Fragment | Kind::Shadow)
    }
    pub fn attr(&self, name: Name) -> Option<&str> {
        self.attrs.iter().find(|attr| attr.name == name).map(|attr| &*attr.value)
    }
    pub fn has_attr(&self, name: Name) -> bool {
        self.attrs.iter().any(|attr| attr.name == name)
    }
    pub fn connected(&self) -> bool {
        self.flags & flag::CONNECTED != 0
    }
}

impl Dom {
    fn new_node(&mut self, node: Node) -> Id {
        match self.free.pop() {
            Some(id) => {
                self[id] = node;
                id
            }
            None => {
                self.nodes.push(node);
                self.nodes.len() as Id - 1
            }
        }
    }
    /// Узел больше никому не нужен: место — следующему.
    pub fn release(&mut self, id: Id) {
        if self[id].kind == Kind::Shadow {
            self.shadows.retain(|one| *one != id);
        }
        self.slots_changed.retain(|one| *one != id);
        self[id] = NOBODY;
        self.free.push(id);
    }
    /// Временный узел, в котором разбирали текст, отдал содержимое и больше не нужен. Запись о том, что он опустел, никого не касается:
    /// страница такого узла не видела, а его номер сейчас достанется другому.
    pub fn drop_fragment(&mut self, id: Id) {
        self.records.retain(|record| record.target != id);
        self.release(id);
    }
    pub fn element(&mut self, tag: Name, space: Space) -> Id {
        let id = self.new_node(Node { kind: Kind::Element, space, tag, flags: flag::RESTYLE, ..NOBODY });
        if tag == n::template && space == Space::Html {
            let content = self.fragment();
            self.extra(id).content = content;
        }
        id
    }
    pub fn text_node(&mut self, text: String) -> Id {
        self.new_node(Node { kind: Kind::Text, text, ..NOBODY })
    }
    pub fn comment(&mut self, text: String) -> Id {
        self.new_node(Node { kind: Kind::Comment, text, ..NOBODY })
    }
    pub fn fragment(&mut self) -> Id {
        self.new_node(Node { kind: Kind::Fragment, ..NOBODY })
    }
    pub fn doctype(&mut self, name: String) -> Id {
        self.new_node(Node { kind: Kind::Doctype, text: name, ..NOBODY })
    }
    pub fn attach_shadow(&mut self, host: Id) -> Id {
        let shadow = self.new_node(Node { kind: Kind::Shadow, ..NOBODY });
        self.extra(shadow).host = host;
        self.extra(host).shadow = shadow;
        self.shadows.push(shadow);
        if self[host].connected() {
            self[shadow].flags |= flag::CONNECTED;
            self.shadows_changed = true;
        }
        self.restyle(host);
        shadow
    }
    pub fn extra(&mut self, id: Id) -> &mut Extra {
        self[id].extra.get_or_insert_with(Box::default)
    }
    pub fn shadow(&self, id: Id) -> Id {
        self[id].extra.as_ref().map_or(0, |extra| extra.shadow)
    }
    pub fn host(&self, id: Id) -> Id {
        self[id].extra.as_ref().map_or(0, |extra| extra.host)
    }
    pub fn content(&self, id: Id) -> Id {
        self[id].extra.as_ref().map_or(0, |extra| extra.content)
    }

    // ───────── Обход ─────────

    pub fn children(&self, id: Id) -> impl Iterator<Item = Id> + '_ {
        let mut at = self[id].first;
        core::iter::from_fn(move || {
            let now = at;
            if now == 0 {
                return None;
            }
            at = self[now].next;
            Some(now)
        })
    }
    pub fn elements(&self, id: Id) -> impl Iterator<Item = Id> + '_ {
        self.children(id).filter(|child| self[*child].is_element())
    }
    pub fn ancestors(&self, id: Id) -> impl Iterator<Item = Id> + '_ {
        let mut at = self[id].parent;
        core::iter::from_fn(move || {
            let now = at;
            if now == 0 {
                return None;
            }
            at = self[now].parent;
            Some(now)
        })
    }
    /// Следующий узел в порядке текста, не выходя за `top`. Внутрь `at` заходим, только если `inside`.
    pub fn follow(&self, at: Id, top: Id, inside: bool) -> Id {
        if inside && self[at].first != 0 {
            return self[at].first;
        }
        let mut at = at;
        while at != top && at != 0 {
            if self[at].next != 0 {
                return self[at].next;
            }
            at = self[at].parent;
        }
        0
    }
    /// Все узлы внутри `top`, кроме него самого, в порядке текста.
    pub fn below(&self, top: Id) -> impl Iterator<Item = Id> + '_ {
        let mut at = self.follow(top, top, true);
        core::iter::from_fn(move || {
            let now = at;
            if now == 0 {
                return None;
            }
            at = self.follow(now, top, true);
            Some(now)
        })
    }
    pub fn contains(&self, outer: Id, inner: Id) -> bool {
        outer == inner || self.ancestors(inner).any(|up| up == outer)
    }
    /// `<slot>`, в котором показан ребёнок элемента с внутренним деревом. 0 — ни в каком.
    pub fn slot_of(&self, id: Id) -> Id {
        let shadow = self.shadow(self[id].parent);
        if shadow == 0 {
            return 0;
        }
        let name = self[id].attr(n::slot).unwrap_or("");
        self.below(shadow).find(|one| self[*one].is(n::slot) && self[*one].attr(n::name).unwrap_or("") == name).unwrap_or(0)
    }
    /// Внутри чего узел видно на странице: ребёнок элемента с внутренним деревом показан в `<slot>`.
    fn shown_in(&self, id: Id) -> Id {
        match self.slot_of(id) {
            0 => self.parent_or_host(id),
            slot => slot,
        }
    }
    /// Узлы встают под `parent` или уходят оттуда: слотам, в которых они показаны, надо собраться заново.
    fn reslot(&mut self, parent: Id, nodes: &[Id]) {
        if self.shadows.is_empty() {
            return;
        }
        if self.shadow(parent) != 0 {
            for node in nodes {
                self.slot_changed(self.slot_of(*node));
            }
        }
        if self[self.root_of(parent)].kind == Kind::Shadow {
            let host = self.host(self.root_of(parent));
            for node in nodes {
                let slots: Vec<Id> = core::iter::once(*node).chain(self.below(*node)).filter(|one| self[*one].is(n::slot)).collect();
                for slot in slots {
                    if self.children(host).any(|one| self.slot_of(one) == slot) {
                        self.slot_changed(slot);
                    }
                }
            }
        }
    }
    /// В каких слотах показаны те, кого может переставить перемена атрибута `name` у узла `id`.
    fn given(&self, id: Id, name: Name) -> Vec<Id> {
        if self.shadows.is_empty() {
            return Vec::new();
        }
        match name {
            n::slot => alloc::vec![self.slot_of(id)],
            n::name if self[id].is(n::slot) => self.children(self.host(self.root_of(id))).map(|one| self.slot_of(one)).collect(),
            _ => Vec::new(),
        }
    }
    fn slot_changed(&mut self, slot: Id) {
        if slot != 0 {
            self.reshape(slot);
            if !self.slots_changed.contains(&slot) {
                self.slots_changed.push(slot);
            }
        }
    }
    /// Верх дерева, в котором стоит узел.
    pub fn root_of(&self, id: Id) -> Id {
        self.ancestors(id).last().unwrap_or(id)
    }
    /// `parent`, а у внутреннего дерева — его хозяин.
    pub fn parent_or_host(&self, id: Id) -> Id {
        if self[id].kind == Kind::Shadow { self.host(id) } else { self[id].parent }
    }
    pub fn html(&self) -> Id {
        self.elements(DOCUMENT).next().unwrap_or(0)
    }
    /// `<head>` или `<body>` документа `document`: их бывает несколько, если программа завела ещё один.
    pub fn part_of(&self, document: Id, tag: Name) -> Id {
        let html = self.elements(document).next().unwrap_or(0);
        if html == 0 { 0 } else { self.elements(html).find(|id| self[*id].is(tag)).unwrap_or(0) }
    }
    pub fn part(&self, tag: Name) -> Id {
        self.part_of(DOCUMENT, tag)
    }
    /// Заголовок страницы: лишние пробелы убираются.
    pub fn title(&self, document: Id) -> String {
        let tag = self.below(document).find(|node| self[*node].is(n::title)).unwrap_or(0);
        if tag == 0 { String::new() } else { self.text_of(tag).split_ascii_whitespace().collect::<Vec<_>>().join(" ") }
    }
    /// Отдельный документ: его заводят программы, чтобы разобрать HTML в стороне от страницы.
    pub fn new_document(&mut self) -> Id {
        self.new_node(Node { kind: Kind::Document, ..NOBODY })
    }
    pub fn head(&self) -> Id {
        self.part(n::head)
    }
    pub fn body(&self) -> Id {
        self.part(n::body)
    }
    pub fn by_id(&self, top: Id, id: &str) -> Id {
        if id.is_empty() {
            return 0;
        }
        self.below(top).find(|node| self[*node].attr(n::id) == Some(id)).unwrap_or(0)
    }
    /// Весь текст внутри узла.
    pub fn text_of(&self, id: Id) -> String {
        match self[id].kind {
            Kind::Text | Kind::Comment => self[id].text.clone(),
            _ => self.below(id).filter(|node| self[*node].is_text()).map(|node| self[node].text.as_str()).collect(),
        }
    }

    // ───────── Перемены ─────────

    /// Поставить элемент в верхний слой или убрать оттуда.
    pub fn raise(&mut self, id: Id, yes: bool) {
        self.top.retain(|one| *one != id);
        if yes {
            self.top.push(id);
            self[id].flags |= flag::TOP;
        } else {
            self[id].flags &= !flag::TOP;
        }
        self.restyle(id);
    }
    /// Стиль узла и всего, что в нём, устарел.
    pub fn restyle(&mut self, id: Id) {
        self.changes += 1;
        self[id].flags |= flag::RESTYLE;
        let mut up = self.parent_or_host(id);
        while up != 0 && self[up].flags & flag::RESTYLE_BELOW == 0 {
            self[up].flags |= flag::RESTYLE_BELOW;
            up = self.parent_or_host(up);
        }
    }
    /// Состав или размеры узла поменялись: раскладку вокруг него пора обновить.
    pub fn reshape(&mut self, id: Id) {
        if id == 0 || self[id].flags & flag::RESHAPE != 0 {
            return;
        }
        self[id].flags |= flag::RESHAPE;
        let mut up = self.shown_in(id);
        while up != 0 {
            // У самого внутреннего дерева коробки нет: пометка нужна его хозяину.
            if self[up].kind != Kind::Shadow {
                if self[up].flags & flag::RESHAPE_BELOW != 0 {
                    return;
                }
                self[up].flags |= flag::RESHAPE_BELOW;
            }
            up = self.shown_in(up);
        }
    }
    fn record(&mut self, what: What, target: Id) -> Option<&mut Record> {
        if !self.watched {
            return None;
        }
        self.records.push(Record { what, target, added: Vec::new(), removed: Vec::new(), prev: 0, next: 0, attr: n::empty, old: None });
        self.records.last_mut()
    }
    /// Узлы, о которых странице надо знать особо, когда они появляются в документе или уходят из него.
    fn notable(&self, id: Id) -> bool {
        let node = &self[id];
        node.kind == Kind::Element
            && (matches!(node.tag, n::script | n::style | n::link | n::img | n::iframe | n::source | n::title | n::base | n::meta | n::video | n::audio | n::object | n::embed)
                || node.flags & flag::UPGRADED != 0
                || self.names.text(node.tag).contains('-'))
    }
    fn set_connected(&mut self, top: Id, yes: bool) {
        let mut at = top;
        while at != 0 {
            let was = self[at].connected();
            if was != yes {
                self[at].flags ^= flag::CONNECTED;
                if !yes && self[at].flags & flag::TOP != 0 {
                    self.raise(at, false);
                }
                self.shadows_changed |= self[at].kind == Kind::Shadow;
                if self.notable(at) {
                    if yes { self.arrived.push(at) } else { self.left.push(at) }
                }
                let shadow = self.shadow(at);
                if shadow != 0 {
                    self.set_connected(shadow, yes);
                }
            }
            at = self.follow(at, top, true);
        }
    }
    fn link(&mut self, parent: Id, child: Id, before: Id) {
        let prev = if before == 0 { self[parent].last } else { self[before].prev };
        let node = &mut self[child];
        (node.parent, node.prev, node.next) = (parent, prev, before);
        if prev == 0 { self[parent].first = child } else { self[prev].next = child }
        if before == 0 { self[parent].last = child } else { self[before].prev = child }
    }
    fn unlink(&mut self, child: Id) {
        let (parent, prev, next) = (self[child].parent, self[child].prev, self[child].next);
        if prev == 0 { self[parent].first = next } else { self[prev].next = next }
        if next == 0 { self[parent].last = prev } else { self[next].prev = prev }
        let node = &mut self[child];
        (node.parent, node.prev, node.next) = (0, 0, 0);
    }
    /// Поставить узел в `parent` перед `before` (0 — в конец). Фрагмент отдаёт своё содержимое, сам остаётся пустым.
    pub fn insert(&mut self, parent: Id, child: Id, before: Id) {
        self.shape += 1;
        let mut moved = Vec::new();
        if self[child].kind == Kind::Fragment {
            moved.extend(self.children(child));
            for node in &moved {
                self.unlink(*node);
            }
            if let Some(record) = self.record(What::Children, child) {
                record.removed = moved.clone();
            }
        } else {
            self.remove(child);
            moved.push(child);
        }
        if moved.is_empty() {
            return;
        }
        let prev = if before == 0 { self[parent].last } else { self[before].prev };
        let connected = self[parent].connected();
        for node in &moved {
            self.link(parent, *node, before);
            if connected {
                self.set_connected(*node, true);
            }
            self.restyle(*node);
        }
        self.reslot(parent, &moved);
        self.reshape(parent);
        self.restyle_around(parent);
        if let Some(record) = self.record(What::Children, parent) {
            (record.added, record.prev, record.next) = (moved, prev, before);
        }
    }
    pub fn append(&mut self, parent: Id, child: Id) {
        self.insert(parent, child, 0);
    }
    pub fn remove(&mut self, child: Id) {
        let (parent, prev, next) = (self[child].parent, self[child].prev, self[child].next);
        if parent == 0 {
            return;
        }
        self.shape += 1;
        self.reslot(parent, &[child]);
        self.unlink(child);
        if self[child].connected() {
            self.set_connected(child, false);
        }
        self.changes += 1;
        self.reshape(parent);
        self.restyle_around(parent);
        if let Some(record) = self.record(What::Children, parent) {
            (record.removed, record.prev, record.next) = (alloc::vec![child], prev, next);
        }
    }
    /// Состав детей поменялся: от него зависят правила вроде `:first-child`, `:empty` и `a + b`.
    fn restyle_around(&mut self, parent: Id) {
        if self[parent].kind != Kind::Element || !self[parent].connected() {
            return;
        }
        self.restyle(parent);
    }
    pub fn clear(&mut self, parent: Id) {
        while self[parent].first != 0 {
            let child = self[parent].first;
            self.remove(child);
        }
    }
    /// Скриптов больше не будет: то, что страница приготовила на такой случай в `<noscript>`, встаёт на его место.
    pub fn open_noscripts(&mut self) {
        let list: Vec<Id> = self.below(DOCUMENT).filter(|id| self[*id].is(n::noscript)).collect();
        for id in list {
            let (parent, text) = (self[id].parent, self.text_of(id));
            let fragment = crate::html::Parser::fragment(self, &text, parent);
            self.insert(parent, fragment, id);
            self.drop_fragment(fragment);
            self.remove(id);
        }
    }
    /// Содержимое `parent` заменили целиком (`innerHTML`, `textContent`). Для наблюдателя это одно событие, а не по событию на каждого
    /// ребёнка: сложить в одно все записи, начиная с `mark`.
    pub fn one_record(&mut self, mark: usize, parent: Id) {
        let (mut added, mut removed) = (Vec::new(), Vec::new());
        for record in self.records.split_off(mark.min(self.records.len())) {
            if record.what == What::Children && record.target == parent {
                added.extend(record.added);
                removed.extend(record.removed);
            } else {
                self.records.push(record);
            }
        }
        if !(added.is_empty() && removed.is_empty()) && let Some(record) = self.record(What::Children, parent) {
            (record.added, record.removed) = (added, removed);
        }
    }
    pub fn set_text(&mut self, id: Id, text: String) {
        let old = core::mem::replace(&mut self[id].text, text);
        self.changes += 1;
        self.shape += 1;
        let up = self[id].parent;
        self.reshape(up);
        if let Some(record) = self.record(What::Text, id) {
            record.old = Some(old);
        }
    }
    /// Строка для значения атрибута: если такую брали недавно — та же самая.
    fn value(&mut self, text: &str) -> Rc<str> {
        let place = text.bytes().fold(text.len(), |sum, byte| sum.wrapping_mul(31).wrapping_add(byte as usize)) % RECENT;
        match &self.recent[place] {
            Some(known) if **known == *text => known.clone(),
            _ => {
                let fresh = Rc::<str>::from(text);
                // Длинные значения — это `style` или `d` у рисунков: они не повторяются.
                if text.len() <= 64 {
                    self.recent[place] = Some(fresh.clone());
                }
                fresh
            }
        }
    }
    /// Поменять атрибут; `None` — убрать.
    pub fn set_attr(&mut self, id: Id, name: Name, value: Option<&str>) {
        let text = value;
        // Где узел был показан до того, как поменялся его слот.
        let before = self.given(id, name);
        let value = value.map(|value| self.value(value));
        let node = &mut self[id];
        let at = node.attrs.iter().position(|attr| attr.name == name);
        let old: Option<Rc<str>> = match (at, value) {
            (Some(at), Some(value)) => Some(core::mem::replace(&mut node.attrs[at].value, value)),
            (Some(at), None) => Some(node.attrs.remove(at).value),
            (None, Some(value)) => {
                node.attrs.reserve_exact(1); // у большинства элементов один-два атрибута, а место про запас — на четыре
                node.attrs.push(Attr { name, value });
                None
            }
            (None, None) => return,
        };
        let value = text;
        if name == n::class {
            let mut classes = Vec::new();
            for word in value.unwrap_or("").split_ascii_whitespace() {
                let word = self.names.class(word);
                if !classes.contains(&word) {
                    classes.reserve_exact(1);
                    classes.push(word);
                }
            }
            self[id].classes = classes;
        }
        if old.as_deref() != value {
            self.shape += 1;
            self.restyle(id);
            if !before.is_empty() {
                for (old, new) in before.into_iter().zip(self.given(id, name)).filter(|one| one.0 != one.1) {
                    self.slot_changed(old);
                    self.slot_changed(new);
                }
            }
        }
        if let Some(record) = self.record(What::Attributes, id) {
            (record.attr, record.old) = (name, old.map(|old| (&*old).into()));
        }
    }
    pub fn clone_node(&mut self, id: Id, deep: bool) -> Id {
        let node = &self[id];
        let copy = Node {
            kind: node.kind,
            space: node.space,
            tag: node.tag,
            flags: if node.kind == Kind::Element { flag::RESTYLE | node.flags & flag::STARTED } else { 0 },
            attrs: node.attrs.iter().map(|attr| Attr { name: attr.name, value: attr.value.clone() }).collect(),
            classes: node.classes.clone(),
            text: node.text.clone(),
            extra: node.extra.as_ref().filter(|extra| extra.value.is_some() || extra.checked.is_some()).map(|extra| {
                Box::new(Extra { value: extra.value.clone(), checked: extra.checked, selected: extra.selected, ..Extra::default() })
            }),
            ..NOBODY
        };
        let content = self.content(id);
        let copy = self.new_node(copy);
        if content != 0 {
            let content = if deep { self.clone_node(content, true) } else { self.fragment() };
            self.extra(copy).content = content;
        }
        if deep {
            let mut child = self[id].first;
            while child != 0 {
                let twin = self.clone_node(child, true);
                self.link(copy, twin, 0);
                child = self[child].next;
            }
        }
        copy
    }

    // ───────── Обратно в HTML ─────────

    /// Содержимое узла текстом HTML.
    pub fn inner_html(&self, id: Id) -> String {
        let mut text = String::new();
        let content = self.content(id);
        for child in self.children(if content != 0 { content } else { id }) {
            self.write(child, &mut text);
        }
        text
    }
    /// Узел текстом XML: пустой элемент закрыт сразу (`<path/>`), а у верхнего написано, чей это язык.
    pub fn xml_text(&self, id: Id, space: Option<Space>, to: &mut String) {
        let node = &self[id];
        if node.kind != Kind::Element {
            if matches!(node.kind, Kind::Text | Kind::Comment | Kind::Doctype) {
                return if node.kind == Kind::Text { escape(&node.text, false, to) } else { self.write(id, to) };
            }
            return self.children(id).for_each(|child| self.xml_text(child, space, to));
        }
        let tag = self.names.text(node.tag);
        to.push('<');
        to.push_str(tag);
        if space != Some(node.space) && !node.has_attr(n::xmlns) {
            let address = match node.space {
                Space::Html => "http://www.w3.org/1999/xhtml",
                Space::Svg => "http://www.w3.org/2000/svg",
                Space::Math => "http://www.w3.org/1998/Math/MathML",
                Space::Other => "",
            };
            if !address.is_empty() {
                to.push_str(" xmlns=\"");
                to.push_str(address);
                to.push('"');
            }
        }
        self.write_attrs(node, to);
        let content = self.content(id);
        let inside = if content != 0 { content } else { id };
        if self[inside].first == 0 && (node.space != Space::Html || is_void(node.tag)) {
            return to.push_str(if node.space == Space::Html { " />" } else { "/>" });
        }
        to.push('>');
        self.children(inside).for_each(|child| self.xml_text(child, Some(node.space), to));
        to.push_str("</");
        to.push_str(tag);
        to.push('>');
    }
    fn write_attrs(&self, node: &Node, to: &mut String) {
        for attr in &node.attrs {
            to.push(' ');
            to.push_str(self.names.text(attr.name));
            to.push_str("=\"");
            escape(&attr.value, true, to);
            to.push('"');
        }
    }
    pub fn outer_html(&self, id: Id) -> String {
        let mut text = String::new();
        self.write(id, &mut text);
        text
    }
    fn write(&self, id: Id, to: &mut String) {
        let node = &self[id];
        match node.kind {
            Kind::Text => {
                let raw = matches!(self[node.parent].tag, n::script | n::style | n::xmp | n::iframe | n::noembed | n::noframes | n::plaintext);
                if raw && self[node.parent].space == Space::Html { to.push_str(&node.text) } else { escape(&node.text, false, to) }
            }
            Kind::Comment => {
                to.push_str("<!--");
                to.push_str(&node.text);
                to.push_str("-->");
            }
            Kind::Doctype => {
                to.push_str("<!DOCTYPE ");
                to.push_str(&node.text);
                to.push('>');
            }
            Kind::Element => {
                let tag = self.names.text(node.tag);
                to.push('<');
                to.push_str(tag);
                self.write_attrs(node, to);
                to.push('>');
                if node.space == Space::Html && is_void(node.tag) {
                    return;
                }
                to.push_str(&self.inner_html(id));
                to.push_str("</");
                to.push_str(tag);
                to.push('>');
            }
            _ => to.push_str(&self.inner_html(id)),
        }
    }
}
/// Теги, у которых не бывает содержимого и закрывающего тега.
pub fn is_void(tag: Name) -> bool {
    matches!(
        tag,
        n::area | n::base | n::br | n::col | n::embed | n::hr | n::img | n::input | n::link | n::meta | n::param | n::source | n::track | n::wbr | n::frame | n::keygen | n::basefont | n::bgsound
    )
}
fn escape(text: &str, attribute: bool, to: &mut String) {
    for letter in text.chars() {
        match letter {
            '&' => to.push_str("&amp;"),
            '\u{A0}' => to.push_str("&nbsp;"),
            '"' if attribute => to.push_str("&quot;"),
            '<' => to.push_str("&lt;"),
            '>' => to.push_str("&gt;"),
            _ => to.push(letter),
        }
    }
}
