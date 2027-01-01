//! Текст XML — в дерево элементов. Ничего не копирует: имена и значения — куски самого текста.
use os::codec::add;
use os::{
    Result,
    alloc::{collections::BTreeMap, vec::Vec},
};

pub const NONE: u32 = u32::MAX;

pub struct Node<'a> {
    /// Имя без приставки: `svg:path` — это `path`.
    pub name: &'a str,
    pub first: u32,
    pub next: u32,
    /// Текст внутри: он нужен только у `<style>`.
    pub text: &'a str,
    last: u32,
    parent: u32,
    /// Свойства лежат в общем списке: откуда и докуда.
    from: u32,
    to: u32,
}
pub struct Tree<'a> {
    pub nodes: Vec<Node<'a>>,
    attributes: Vec<(&'a str, &'a str)>,
    names: BTreeMap<&'a str, u32>,
    /// Текст кончился, а элементы не закрыты: файл оборван.
    pub torn: bool,
}

/// Что идёт после `end`. Его нет — текст кончился.
fn after<'a>(text: &'a str, end: &str) -> &'a str {
    text.find(end).map_or("", |at| &text[at + end.len()..])
}
fn bare(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

impl<'a> Tree<'a> {
    pub fn read(mut text: &'a str) -> Result<Tree<'a>> {
        let mut tree = Tree { nodes: Vec::new(), attributes: Vec::new(), names: BTreeMap::new(), torn: false };
        let mut open = NONE; // элемент, внутри которого мы сейчас
        while let Some(at) = text.find('<') {
            text = &text[at + 1..];
            if let Some(rest) = text.strip_prefix("!--") {
                text = after(rest, "-->");
            } else if let Some(rest) = text.strip_prefix("![CDATA[") {
                text = after(rest, "]]>");
            } else if text.starts_with('!') {
                // <!DOCTYPE … [ … ]>
                let end = text.find(['[', '>']).unwrap_or(text.len());
                text = if text[end..].starts_with('[') { after(&text[end..], "]") } else { &text[end..] };
            } else if text.starts_with('?') {
                text = after(text, "?>");
            } else if text.starts_with('/') {
                if let Some(node) = tree.nodes.get(open as usize) {
                    open = node.parent;
                }
            } else {
                let number = tree.nodes.len() as u32;
                let closed;
                (closed, text) = tree.element(text, open)?;
                let name = tree.nodes[number as usize].name;
                if closed {
                    continue;
                }
                if matches!(name, "style" | "script") {
                    let end = text.find("</").unwrap_or(text.len()); // внутри не разметка
                    tree.nodes[number as usize].text = &text[..end];
                    text = after(&text[end..], ">");
                } else {
                    open = number;
                }
            }
        }
        tree.torn = open != NONE;
        Ok(tree)
    }
    /// Открывающий тег: имя и свойства. Возвращает, закрыт ли он сам («/>»), и что за ним.
    fn element(&mut self, mut text: &'a str, parent: u32) -> Result<(bool, &'a str)> {
        let stop = |c: char| c.is_ascii_whitespace() || matches!(c, '/' | '>' | '=');
        let number = self.nodes.len() as u32;
        let end = text.find(stop).unwrap_or(text.len());
        let from = self.attributes.len() as u32;
        let name = bare(&text[..end]);
        text = &text[end..];
        let closed = loop {
            text = text.trim_ascii_start();
            match text.as_bytes().first() {
                None => break true,
                Some(b'>') => {
                    text = &text[1..];
                    break false;
                }
                Some(b'/') if text[1..].starts_with('>') => {
                    text = &text[2..];
                    break true;
                }
                Some(b'/' | b'=') => {
                    text = &text[1..];
                    continue;
                }
                _ => {}
            }
            let end = text.find(stop).unwrap_or(text.len());
            let name = bare(&text[..end]);
            text = text[end..].trim_ascii_start();
            let Some(rest) = text.strip_prefix('=') else { continue };
            text = rest.trim_ascii_start();
            let Some(quote) = text.chars().next().filter(|c| matches!(c, '"' | '\'')) else { continue };
            let end = text[1..].find(quote).map_or(text.len(), |at| at + 1);
            let value = &text[1..end];
            text = text.get(end + 1..).unwrap_or("");
            if name == "id" {
                self.names.entry(value).or_insert(number);
            }
            add(&mut self.attributes, (name, value))?;
        };
        add(&mut self.nodes, Node { name, first: NONE, next: NONE, text: "", last: NONE, parent, from, to: self.attributes.len() as u32 })?;
        if let Some(up) = self.nodes.get_mut(parent as usize) {
            let before = core::mem::replace(&mut up.last, number);
            if before == NONE { up.first = number } else { self.nodes[before as usize].next = number }
        }
        Ok((closed, text))
    }
    pub fn attributes(&self, node: u32) -> &[(&'a str, &'a str)] {
        let node = &self.nodes[node as usize];
        &self.attributes[node.from as usize..node.to as usize]
    }
    pub fn get(&self, node: u32, name: &str) -> Option<&'a str> {
        self.attributes(node).iter().find(|a| a.0 == name).map(|a| a.1)
    }
    pub fn find(&self, id: &str) -> Option<u32> {
        self.names.get(id).copied()
    }
    pub fn children(&self, node: u32) -> impl Iterator<Item = u32> {
        let first = self.nodes[node as usize].first;
        core::iter::successors(Some(first).filter(|&n| n != NONE), |&n| Some(self.nodes[n as usize].next).filter(|&n| n != NONE))
    }
}
