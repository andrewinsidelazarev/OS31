//! Разбор XML: картинки SVG, ленты новостей, ответы серверов, которые скрипт просит разобрать через `DOMParser`.
//!
//! От HTML отличается строгостью. Каждый тег закрыт, большие и маленькие буквы — разные, а ошибка — это ошибка: вместо дерева
//! страница получает элемент `<parsererror>` с объяснением и по нему узнаёт, что текст негодный.
use crate::{
    dom::{Dom, Id, Space},
    html,
};
use alloc::{format, string::String, vec::Vec};

/// Чей это тег, решает адрес в атрибуте `xmlns`.
fn space_of(address: &str) -> Space {
    match address {
        "http://www.w3.org/1999/xhtml" => Space::Html,
        "http://www.w3.org/2000/svg" => Space::Svg,
        "http://www.w3.org/1998/Math/MathML" => Space::Math,
        _ => Space::Other,
    }
}
/// Открытый элемент: он сам, его имя, как оно написано, и сколько приставок было известно до него.
struct Open<'a> {
    id: Id,
    name: &'a str,
    known: usize,
}
/// Дочитать до `end`; то, что до него, — в ответе.
fn upto<'a>(rest: &mut &'a str, end: &str, what: &str) -> Result<&'a str, String> {
    let at = rest.find(end).ok_or_else(|| format!("{what} is not closed"))?;
    let found = &rest[..at];
    *rest = &rest[at + end.len()..];
    Ok(found)
}
fn name<'a>(rest: &mut &'a str) -> Result<&'a str, String> {
    let end = rest.find(|letter: char| letter.is_whitespace() || matches!(letter, '/' | '>' | '=' | '<' | '"' | '\'')).unwrap_or(rest.len());
    let found = &rest[..end];
    if !found.starts_with(|letter: char| letter.is_alphabetic() || matches!(letter, '_' | ':')) {
        return Err("invalid element name".into());
    }
    *rest = &rest[end..];
    Ok(found)
}
/// Имя без приставки: `svg:path` → `path`.
fn local(name: &str) -> &str {
    name.rsplit_once(':').map_or(name, |one| one.1)
}

/// Прочитать `text` в пустой документ `document`.
pub fn read(dom: &mut Dom, document: Id, text: &str) {
    dom[document].space = Space::Other;
    let Err(why) = tree(dom, document, text) else { return };
    let kids: Vec<Id> = dom.children(document).collect();
    kids.into_iter().for_each(|id| dom.remove(id));
    let tag = dom.names.add("parsererror");
    let (error, about) = (dom.element(tag, Space::Html), dom.text_node(why));
    dom.append(error, about);
    dom.append(document, error);
}
fn tree(dom: &mut Dom, document: Id, text: &str) -> Result<(), String> {
    let mut rest = text.trim_start_matches('\u{FEFF}');
    let mut open: Vec<Open> = Vec::new();
    // Приставки имён и чьи они; пустая — для имён без приставки.
    let mut known: Vec<(&str, Space)> = Vec::new();
    let mut root = false;
    while !rest.is_empty() {
        let up = open.last().map_or(document, |one| one.id);
        let letters = &rest[..rest.find('<').unwrap_or(rest.len())];
        if !letters.is_empty() {
            rest = &rest[letters.len()..];
            if up != document {
                let node = dom.text_node(html::unescape(letters, false));
                dom.append(up, node);
            } else if !letters.trim().is_empty() {
                return Err("text outside of the root element".into());
            }
            continue;
        }
        if let Some(after) = rest.strip_prefix("<!--") {
            rest = after;
            let node = dom.comment(upto(&mut rest, "-->", "comment")?.into());
            dom.append(up, node);
        } else if let Some(after) = rest.strip_prefix("<![CDATA[") {
            rest = after;
            let node = dom.text_node(upto(&mut rest, "]]>", "CDATA section")?.into());
            dom.append(up, node);
        } else if rest.starts_with("<?") {
            upto(&mut rest, "?>", "processing instruction")?;
        } else if rest.starts_with("<!") {
            // Описание типа документа: внутри квадратных скобок бывают свои `>`.
            let (square, end) = (rest.find('['), rest.find('>'));
            if square.is_some_and(|square| end.is_some_and(|end| square < end)) {
                upto(&mut rest, "]", "DOCTYPE")?;
            }
            upto(&mut rest, ">", "DOCTYPE")?;
        } else if let Some(after) = rest.strip_prefix("</") {
            rest = after;
            let name = name(&mut rest)?;
            if !upto(&mut rest, ">", "tag")?.trim().is_empty() {
                return Err(format!("wrong closing tag: {name}"));
            }
            match open.pop() {
                Some(one) if one.name == name => known.truncate(one.known),
                Some(one) => return Err(format!("opening and ending tag mismatch: {} and {name}", one.name)),
                None => return Err(format!("closing tag without an opening one: {name}")),
            }
        } else {
            rest = &rest[1..];
            if up == document && core::mem::replace(&mut root, true) {
                return Err("extra content after the root element".into());
            }
            let (tag, before) = (name(&mut rest)?, known.len());
            let mut attrs: Vec<(&str, String)> = Vec::new();
            let closed = loop {
                let start = rest.len();
                rest = rest.trim_start();
                if let Some(after) = rest.strip_prefix("/>") {
                    rest = after;
                    break true;
                }
                if let Some(after) = rest.strip_prefix('>') {
                    rest = after;
                    break false;
                }
                if rest.len() == start {
                    return Err(format!("attributes of {tag} are not separated"));
                }
                let key = name(&mut rest)?;
                let value = rest.trim_start().strip_prefix('=').map(str::trim_start).ok_or_else(|| format!("attribute {key} has no value"))?;
                let quote = value.get(..1).filter(|one| matches!(*one, "\"" | "'")).ok_or_else(|| format!("value of {key} is not quoted"))?;
                rest = &value[1..];
                let value = html::unescape(upto(&mut rest, quote, "attribute value")?, false);
                if key == "xmlns" {
                    known.push(("", space_of(&value)));
                } else if let Some(prefix) = key.strip_prefix("xmlns:") {
                    known.push((prefix, space_of(&value)));
                }
                if attrs.iter().any(|one| one.0 == key) {
                    return Err(format!("attribute {key} redefined"));
                }
                attrs.push((key, value));
            };
            let prefix = tag.split_once(':').map_or("", |one| one.0);
            let space = known.iter().rev().find(|one| one.0 == prefix).map_or(Space::Other, |one| one.1);
            let kind = dom.names.add(if space == Space::Other { tag } else { local(tag) });
            let id = dom.element(kind, space);
            for (key, value) in attrs {
                let key = dom.names.add(key);
                dom.set_attr(id, key, Some(&value));
            }
            dom.append(up, id);
            if closed {
                known.truncate(before);
            } else {
                open.push(Open { id, name: tag, known: before });
            }
        }
    }
    match open.last() {
        Some(one) => Err(format!("tag {} is not closed", one.name)),
        None if !root => Err("document is empty".into()),
        None => Ok(()),
    }
}
