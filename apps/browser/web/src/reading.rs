//! Читаемая копия готового документа. В разметке нет кода сайта и значений полей.
use crate::{dom::{DOCUMENT, Id, Kind, Space, is_void}, names::n, page::Page, world::World};
use alloc::string::String;

const LIMIT: usize = 768 << 10;
struct Writer(String);
impl Writer {
    fn add(&mut self, text: &str) -> Option<()> {
        if text.len() > LIMIT - self.0.len() {
            return None;
        }
        self.0.try_reserve(text.len()).ok()?;
        self.0.push_str(text);
        Some(())
    }
    fn quoted(&mut self, text: &str) -> Option<()> {
        let mut start = 0;
        for (i, byte) in text.bytes().enumerate() {
            let code = match byte {
                b'&' => "&amp;", b'<' => "&lt;", b'>' => "&gt;", b'"' => "&quot;",
                _ => continue,
            };
            self.add(&text[start..i])?;
            self.add(code)?;
            start = i + 1;
        }
        self.add(&text[start..])
    }
    fn node(&mut self, w: &World, id: Id, depth: usize) -> Option<()> {
        if depth > 192 { return None }
        let dom = &w.dom;
        let node = &dom[id];
        match node.kind {
            Kind::Text => return self.quoted(&node.text),
            Kind::Element => (),
            _ => return Some(()),
        }
        if matches!(node.tag, n::script | n::noscript | n::template | n::meta | n::iframe | n::object | n::embed | n::frame) {
            return Some(());
        }
        // Внутренние деревья и таблицы CSSStyleSheet теряются при обычной сериализации.
        if dom.shadow(id) != 0 { return None }
        let tag = dom.names.text(node.tag);
        self.add("<")?;
        self.add(tag)?;
        for attr in &node.attrs {
            let name = dom.names.text(attr.name);
            if name.get(..2).is_some_and(|s| s.eq_ignore_ascii_case("on"))
                || matches!(name, "nonce" | "srcdoc" | "autofocus" | "formaction" | "action" | "ping")
                || (node.tag == n::input && matches!(name, "value" | "checked"))
                || (node.tag == n::option && name == "selected")
                || attr.value.trim_start().get(..11).is_some_and(|s| s.eq_ignore_ascii_case("javascript:"))
            {
                continue;
            }
            self.add(" ")?;
            self.add(name)?;
            self.add("=\"")?;
            self.quoted(&attr.value)?;
            self.add("\"")?;
        }
        self.add(">")?;
        if node.space == Space::Html && is_void(node.tag) {
            return Some(());
        }
        if node.tag == n::head && w.languages_removed && let Some(entries) = &w.languages
            && w.languages_from.as_ref().is_some_and(|url| *url == w.url.without_hash())
        {
            for (code, address) in entries.iter() {
                self.add("<link rel=\"alternate\" hreflang=\"")?;
                self.quoted(code)?;
                self.add("\" href=\"")?;
                self.quoted(address)?;
                self.add("\">")?;
            }
        }
        if node.tag == n::style {
            let text = w.sheet_texts.get(&id);
            let raw;
            let source = if let Some(text) = text { text } else { raw = dom.text_of(id); &raw };
            if source.as_bytes().windows(7).any(|s| s.eq_ignore_ascii_case(b"</style")) { return None }
            self.add(source)?;
        } else if node.tag != n::textarea {
            for child in dom.children(id) {
                self.node(w, child, depth + 1)?;
            }
        }
        self.add("</")?;
        self.add(tag)?;
        self.add(">")
    }
}
impl Page {
    /// Один выходной буфер, без временных строк размером с каждое поддерево.
    pub fn reading_html(&mut self) -> Option<String> {
        if !self.is_loaded() || self.is_filling() { return None }
        let w = self.world();
        if !w.may_record || !w.adopted.is_empty() || w.sheets_wait() || w.dom.body() == 0 { return None }
        let mut out = Writer(String::new());
        if !w.dom.quirks { out.add("<!doctype html>\n")?; }
        for child in w.dom.children(DOCUMENT) {
            out.node(w, child, 0)?;
        }
        Some(out.0)
    }
}
