//! Тексты DOCX, которые лежат в своих файлах: колонтитулы, сноски, примечания, — и поля «номер страницы».
//!
//! Файлы эти прочитаны заранее (`Extra`): разбор держит ссылки на их текст, пока не кончится. У каждого — свои связи: картинка
//! номер 1 в колонтитуле и картинка номер 1 в тексте — разные картинки.
use super::*;
use crate::doc::{Home, Remark};

/// Файл рядом с главным: номер связи, вид, его текст и связи.
pub(super) struct Extra {
    pub id: String,
    pub kind: &'static str,
    pub text: String,
    pub rels: String,
}
pub(super) const KINDS: [&str; 5] = ["header", "footer", "footnotes", "endnotes", "comments"];

/// Абзацы текста одной строкой каждый — для примечаний: в них оформления нет.
fn words(inner: &str) -> String {
    let mut out = String::new();
    let mut reader = Reader::new(inner);
    let mut first = true;
    while let Some(token) = reader.next() {
        let Token::Open { name, alone, .. } = token else { continue };
        match local(name) {
            "p" => {
                if !core::mem::take(&mut first) {
                    out.push('\n');
                }
            }
            "t" if !alone => out.push_str(&plain(reader.inner())),
            "tab" | "br" | "cr" => out.push(' '),
            "pPr" | "rPr" | "instrText" | "delText" if !alone => {
                reader.inner();
            }
            _ => {}
        }
    }
    out
}
impl<'a> Book<'a> {
    /// Прочитать отдельный текст в новое место. Всё, что относилось к недописанному абзацу, подождёт.
    pub(super) fn story(&mut self, kind: Home, inner: &'a str) -> u32 {
        let home = self.build.place(kind);
        let fields = core::mem::take(&mut self.fields);
        let (before, torn, under) = (core::mem::take(&mut self.before), core::mem::take(&mut self.torn), core::mem::take(&mut self.under));
        let (next, talks) = (core::mem::take(&mut self.break_page), core::mem::take(&mut self.talks));
        self.build.enter(home);
        self.deep += 1;
        self.blocks(&mut Reader::new(inner), 1);
        self.deep -= 1;
        self.build.leave();
        (self.fields, self.before, self.torn, self.under) = (fields, before, torn, under);
        (self.break_page, self.talks) = (next, talks);
        home
    }
    /// То же, но текст лежит в своём файле и картинки ищет по своим связям.
    fn apart(&mut self, kind: Home, extra: &'a Extra, inner: &'a str) -> u32 {
        let mine = core::mem::replace(&mut self.links, links(&extra.rels, ""));
        let home = self.story(kind, inner);
        self.links = mine;
        home
    }
    /// Колонтитулы раздела. Лист в документе один, поэтому и они — первого раздела, у которого есть; о других говорим.
    pub(super) fn heads(&mut self, section: &str) {
        let mut seen = [""; 6];
        for token in Reader::new(section) {
            let Token::Open { name, attrs, .. } = token else { continue };
            let foot = match local(name) {
                "headerReference" => 0,
                "footerReference" => 3,
                "titlePg" if !self.heads_known => {
                    self.build.doc.heads.first = on(attrs);
                    continue;
                }
                _ => continue,
            };
            let kind = match attrs.raw("type") {
                Some("first") => 1,
                Some("even") => 2,
                _ => 0,
            };
            seen[foot + kind] = attrs.raw("id").unwrap_or("");
        }
        if seen == [""; 6] {
            return;
        }
        if self.heads_known {
            // Те же самые колонтитулы — не потеря: разделы часто повторяют их один за другим.
            let text = |id: &str| self.extra.iter().find(|extra| extra.id == id).map_or(String::new(), |extra| words(&extra.text));
            if (0..6).any(|at| !seen[at].is_empty() && text(seen[at]) != self.heads_text[at]) {
                self.lost.add(Lost::HEADERS);
            }
            return;
        }
        self.heads_known = true;
        if self.page_known {
            self.lost.add(Lost::HEADERS); // на страницах до этого раздела колонтитулов не было, а теперь будут
        }
        for (at, id) in seen.into_iter().enumerate().filter(|(_, id)| !id.is_empty()) {
            let extras = self.extra;
            let Some(extra) = extras.iter().find(|extra| extra.id == id) else {
                self.lost.add(Lost::HEADERS);
                continue;
            };
            self.heads_text[at] = words(&extra.text);
            let inner = part(&extra.text, if at < 3 { "hdr" } else { "ftr" });
            let home = self.apart(Home::Head, extra, inner);
            // Word хранит и колонтитулы, в которых ничего нет.
            if !self.build.drop_blank(home) {
                self.build.doc.heads.homes[at] = home;
            }
        }
    }
    /// Ссылка на сноску: её текст читается тут же.
    pub(super) fn note(&mut self, attrs: Attrs, end: bool, style: CharStyle) {
        let file = if end { "endnotes" } else { "footnotes" };
        let extras = self.extra;
        let id = attrs.number("id");
        let found = extras.iter().find(|extra| extra.kind == file).and_then(|extra| Some((extra, self.notes[usize::from(end)].iter().find(|(one, _)| Some(*one) == id)?.1)));
        let Some((extra, inner)) = found.filter(|_| self.note_home == 0) else {
            return self.lost.add(Lost::NOTES);
        };
        // Номер в самой сноске ссылается на её место, а оно станет известно только сейчас — на единицу больше последнего.
        self.note_home = self.build.doc.homes.len() as u32 + 1;
        let home = self.apart(Home::Note, extra, inner);
        self.note_home = 0;
        let mute = attrs.raw("customMarkFollows").is_some_and(|value| value != "0" && value != "false");
        self.put(Object::Note { home, end, mute }, style);
    }
    /// Тексты сносок по номерам: чтобы не искать каждую заново через весь файл.
    pub(super) fn gather_notes(&mut self) {
        let extras = self.extra;
        for extra in extras {
            let (at, outer, name) = match extra.kind {
                "footnotes" => (0, "footnotes", "footnote"),
                "endnotes" => (1, "endnotes", "endnote"),
                "comments" => (2, "comments", "comment"),
                _ => continue,
            };
            let mut reader = Reader::new(part(&extra.text, outer));
            while let Some(token) = reader.next() {
                let Token::Open { name: one, attrs, alone: false } = token else { continue };
                let inner = reader.inner();
                if local(one) != name {
                    continue;
                }
                let id = attrs.number("id").unwrap_or(-1);
                if at < 2 {
                    // Черта над сносками записана тут же, особой «сноской».
                    if !matches!(attrs.raw("type"), Some("separator" | "continuationSeparator" | "continuationNotice")) {
                        self.notes[at].push((id, inner));
                    }
                    continue;
                }
                let text = |name: &str| attrs.get(name).unwrap_or_default().into();
                if self.build.doc.remarks.len() < 60_000 {
                    self.remarks.push(id);
                    self.build.doc.remarks.push(Remark { author: text("author"), date: text("date"), text: words(inner) });
                }
            }
        }
    }
    /// Начались или кончились слова, к которым написано примечание.
    pub(super) fn remark(&mut self, attrs: Attrs, starts: bool) {
        let Some(at) = attrs.number("id").and_then(|id| self.remarks.iter().position(|one| *one == id)) else { return };
        let at = at as u16;
        self.talks.retain(|one| *one != at);
        if starts {
            self.talks.push(at);
        }
    }
    /// Знак примечания. Обычно слова к этому времени уже помечены; а если примечание стоит само по себе, помечаем слово перед ним.
    pub(super) fn remark_sign(&mut self, attrs: Attrs) {
        let Some(at) = attrs.number("id").and_then(|id| self.remarks.iter().position(|one| *one == id)) else {
            return self.lost.add(Lost::COMMENTS);
        };
        let at = at as u16;
        if !self.said.contains(&at) {
            if self.build.mark_last(at) {
                self.said.push(at);
            } else {
                self.lone = Some(at);
            }
        }
    }
    /// Набор примечаний, которые сейчас открыты.
    pub(super) fn talk(&mut self) -> u16 {
        if self.talks.is_empty() {
            return 0;
        }
        for at in &self.talks {
            if !self.said.contains(at) {
                self.said.push(*at);
            }
        }
        self.build.doc.talks_id(self.talks.clone())
    }
}
