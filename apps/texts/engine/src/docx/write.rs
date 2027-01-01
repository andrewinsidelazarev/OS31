//! DOCX: запись.
//!
//! Каждый отдельный текст — свой файл: `document.xml`, `header1.xml`, `footnotes.xml`, `comments.xml`. Рядом с каждым, если в нём
//! есть ссылки или картинки, — файл связей. Надпись отдельного файла не получает: её текст лежит внутри рисунка, на том месте, к
//! которому она привязана.
use super::*;
use crate::doc::{Base, Float, Frame, Wrap};
use crate::table::{Line, Stand};
use crate::zip::Writer;
use alloc::collections::{BTreeMap, BTreeSet};
use core::cell::Cell;

const HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n";
const WORD: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const RELS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const SHAPE: &str = "http://schemas.microsoft.com/office/word/2010/wordprocessingShape";
/// Стороны ячейки в том порядке, в каком лежат у нас и какого требует схема.
const SIDES: [&str; 4] = ["top", "left", "bottom", "right"];

/// Что из документа нужно одному файлу: номера его ссылок и картинок. Картинка, которую стёрли, лежит в документе ради отмены, но
/// в файл не попадает.
#[derive(Default)]
struct Needs {
    links: BTreeSet<u16>,
    pictures: BTreeSet<u16>,
}
/// Всё, что нужно знать, пока пишется текст.
struct Pen<'a> {
    doc: &'a Doc,
    /// Номера сносок в файле: вложение → номер. Сначала те, что внизу страницы, потом те, что в конце.
    notes: [BTreeMap<u16, u32>; 2],
    /// Где начинается и где кончается каждое примечание: абзац и кусок в нём.
    talks: BTreeMap<u16, [(usize, usize); 2]>,
    /// Сколько рисунков уже записано: у каждого свой номер.
    drawn: Cell<u32>,
}
type Out<'a> = &'a mut dyn FnMut(&str);

/// Абзацы места: номера первого и последнего.
fn range(doc: &Doc, home: u32) -> Option<(usize, usize)> {
    if home == 0 { Some((0, doc.body() - 1)) } else { doc.paras_of(home) }
}
fn needs(doc: &Doc, home: u32, out: &mut Needs, deep: u32) {
    let Some((first, last)) = range(doc, home) else { return };
    for para in first..=last {
        for run in doc.runs(para).iter() {
            let link = doc.chars.get(run.style).link;
            if link > 0 && doc.links.get(usize::from(link) - 1).is_some_and(|address| !address.starts_with('#')) {
                out.links.insert(link);
            }
            match usize::from(run.object).checked_sub(1).and_then(|at| doc.objects.get(at)) {
                Some(Object::Picture { .. }) => {
                    out.pictures.insert(run.object);
                }
                Some(Object::Frame(frame)) if deep < 20 => needs(doc, frame.home, out, deep + 1),
                _ => {}
            }
        }
    }
}

/// Записать документ в DOCX.
///
/// Всё оформление пишем прямо у текста, а стили только называем: «заголовок 1», «цитата». Тогда документ выглядит
/// одинаково в любой программе, что бы она ни думала о виде заголовков. С таблицами так же: рамки и заливка записаны у ячеек.
pub fn write(doc: &Doc) -> Vec<u8> {
    let mut zip = Writer::default();
    let mut pen = Pen { doc, notes: Default::default(), talks: BTreeMap::new(), drawn: Cell::new(0) };
    for para in 0..doc.body() {
        for run in doc.runs(para).iter() {
            if let Some(Object::Note { end, .. }) = usize::from(run.object).checked_sub(1).and_then(|at| doc.objects.get(at)) {
                let to = &mut pen.notes[usize::from(*end)];
                let number = to.len() as u32 + 1;
                to.insert(run.object, number);
            }
        }
    }
    for para in 0..doc.paras.len() {
        for (at, run) in doc.runs(para).iter().enumerate() {
            for remark in doc.talk(doc.chars.get(run.style).talk) {
                pen.talks.entry(*remark).or_insert([(para, at); 2])[1] = (para, at);
            }
        }
    }
    // Каждый отдельный текст — свой файл со своими связями.
    let heads: Vec<(usize, u32, String)> = doc.heads.homes.iter().enumerate().filter(|(_, home)| **home != 0).map(|(at, home)| (at, *home, format!("{}{}", if at < 3 { "header" } else { "footer" }, at % 3 + 1))).collect();
    let mut files: Vec<(&str, Needs)> = Vec::new();
    let of = |homes: &[u32]| {
        let mut out = Needs::default();
        homes.iter().for_each(|home| needs(doc, *home, &mut out, 0));
        out
    };
    files.push(("document", of(&[0])));
    for (_, home, name) in &heads {
        files.push((name, of(&[*home])));
    }
    for (end, name) in ["footnotes", "endnotes"].into_iter().enumerate().filter(|(end, _)| !pen.notes[*end].is_empty()) {
        let homes: Vec<u32> = pen.notes[end].keys().map(|object| pen.note(*object)).collect();
        files.push((name, of(&homes)));
    }
    if !pen.talks.is_empty() {
        files.push(("comments", Needs::default()));
    }
    let pictures: BTreeSet<u16> = files.iter().flat_map(|(_, needs)| &needs.pictures).copied().collect();
    let tail = |number: u16| if let Object::Picture { data, .. } = &doc.objects[usize::from(number) - 1] { Kind::of(data).tail() } else { "bin" };

    zip.press_by("[Content_Types].xml", |out| {
        out(HEAD);
        out("<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/>");
        for (end, kind) in [("png", "image/png"), ("jpeg", "image/jpeg"), ("gif", "image/gif"), ("bmp", "image/bmp"), ("wmf", "image/x-wmf"), ("emf", "image/x-emf"), ("bin", "application/octet-stream")] {
            if pictures.iter().any(|number| tail(*number) == end) {
                out(&format!("<Default Extension=\"{end}\" ContentType=\"{kind}\"/>"));
            }
        }
        for name in ["styles", "settings", "numbering"].into_iter().chain(files.iter().map(|(name, _)| *name)) {
            if name != "numbering" || !doc.lists.is_empty() {
                let kind = if name == "document" { "document.main" } else { name.trim_end_matches(|sign: char| sign.is_ascii_digit()) };
                out(&format!("<Override PartName=\"/word/{name}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.{kind}+xml\"/>"));
            }
        }
        out("</Types>");
    });
    let relation = |out: &mut dyn FnMut(&str), id: &str, kind: &str, target: &str, outside: bool| {
        out(&format!("<Relationship Id=\"{id}\" Type=\"{RELS}/{kind}\" Target=\""));
        escape(out, target);
        out(if outside { "\" TargetMode=\"External\"/>" } else { "\"/>" });
    };
    const LIST: &str = "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">";
    zip.press_by("_rels/.rels", |out| {
        out(HEAD);
        out(LIST);
        relation(out, "rId1", "officeDocument", "word/document.xml", false);
        out("</Relationships>");
    });
    for (name, needs) in &files {
        let main = *name == "document";
        if !main && needs.links.is_empty() && needs.pictures.is_empty() {
            continue;
        }
        zip.press_by(&format!("word/_rels/{name}.xml.rels"), |out| {
            out(HEAD);
            out(LIST);
            if main {
                relation(out, "rId1", "styles", "styles.xml", false);
                relation(out, "rId2", "settings", "settings.xml", false);
                if !doc.lists.is_empty() {
                    relation(out, "rId3", "numbering", "numbering.xml", false);
                }
                for (name, _) in &files[1..] {
                    relation(out, name, name.trim_end_matches(|sign: char| sign.is_ascii_digit()), &format!("{name}.xml"), false);
                }
            }
            for number in &needs.links {
                relation(out, &format!("link{number}"), "hyperlink", &doc.links[usize::from(*number) - 1], true);
            }
            for number in &needs.pictures {
                relation(out, &format!("picture{number}"), "image", &format!("media/image{number}.{}", tail(*number)), false);
            }
            out("</Relationships>");
        });
    }
    zip.press_by("word/settings.xml", |out| {
        out(HEAD);
        out(&format!("<w:settings xmlns:w=\"{WORD}\"><w:defaultTabStop w:val=\"720\"/>"));
        if doc.heads.even {
            out("<w:evenAndOddHeaders/>");
        }
        for (end, name) in ["footnote", "endnote"].into_iter().enumerate() {
            if !pen.notes[end].is_empty() {
                let count = COUNTS.iter().find(|(_, count)| *count == doc.note_counts[end]).map_or("decimal", |(name, _)| name);
                out(&format!("<w:{name}Pr><w:numFmt w:val=\"{count}\"/><w:{name} w:id=\"-1\"/><w:{name} w:id=\"0\"/></w:{name}Pr>"));
            }
        }
        // Без этой строки Word считает файл старым и открывает его «в режиме ограниченной функциональности».
        out("<w:compat><w:compatSetting w:name=\"compatibilityMode\" w:uri=\"http://schemas.microsoft.com/office/word\" w:val=\"15\"/></w:compat></w:settings>");
    });
    zip.press_by("word/styles.xml", |out| {
        out(HEAD);
        out(&format!("<w:styles xmlns:w=\"{WORD}\"><w:docDefaults><w:rPrDefault><w:rPr>"));
        font(out, doc.fonts.first().map_or("Times New Roman", |name| name));
        out("<w:sz w:val=\"24\"/><w:szCs w:val=\"24\"/></w:rPr></w:rPrDefault><w:pPrDefault/></w:docDefaults>");
        for named in doc::NORMAL..=doc::CODE {
            let (id, name) = (STYLES[usize::from(named)], rich::style_name(named));
            out(&if named == doc::NORMAL {
                format!("<w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"{id}\"><w:name w:val=\"{name}\"/><w:qFormat/></w:style>")
            } else {
                let deep = if named <= doc::HEADING3 { format!("<w:pPr><w:outlineLvl w:val=\"{}\"/></w:pPr>", named - doc::HEADING1) } else { String::new() };
                format!("<w:style w:type=\"paragraph\" w:styleId=\"{id}\"><w:name w:val=\"{name}\"/><w:basedOn w:val=\"Normal\"/><w:next w:val=\"Normal\"/><w:qFormat/>{deep}</w:style>")
            });
        }
        out("</w:styles>");
    });
    if !doc.lists.is_empty() {
        zip.press_by("word/numbering.xml", |out| numbering_out(out, doc));
    }
    zip.press_by("word/document.xml", |out| pen.body(out, &heads));
    for (_, home, name) in &heads {
        zip.press_by(&format!("word/{name}.xml"), |out| {
            let mark = if name.starts_with('h') { "hdr" } else { "ftr" };
            pen.root(out, mark);
            pen.story(out, *home);
            out(&format!("</w:{mark}>"));
        });
    }
    for (end, name) in ["footnote", "endnote"].into_iter().enumerate().filter(|(end, _)| !pen.notes[*end].is_empty()) {
        zip.press_by(&format!("word/{name}s.xml"), |out| {
            pen.root(out, &format!("{name}s"));
            // Черта над сносками: Word ждёт её здесь, под особыми номерами.
            for (id, kind) in [(-1, "separator"), (0, "continuationSeparator")] {
                out(&format!("<w:{name} w:type=\"{kind}\" w:id=\"{id}\"><w:p><w:r><w:{kind}/></w:r></w:p></w:{name}>"));
            }
            let mut all: Vec<(u32, u16)> = pen.notes[end].iter().map(|(object, id)| (*id, *object)).collect();
            all.sort_unstable();
            for (id, object) in all {
                out(&format!("<w:{name} w:id=\"{id}\">"));
                pen.story(out, pen.note(object));
                out(&format!("</w:{name}>"));
            }
            out(&format!("</w:{name}s>"));
        });
    }
    if !pen.talks.is_empty() {
        zip.press_by("word/comments.xml", |out| pen.remarks(out));
    }
    for number in &pictures {
        if let Object::Picture { data, .. } = &doc.objects[usize::from(*number) - 1] {
            zip.store(&format!("word/media/image{number}.{}", tail(*number)), data);
        }
    }
    zip.finish()
}
const STYLES: [&str; 7] = ["Normal", "Heading1", "Heading2", "Heading3", "Title", "Quote", "HTMLPreformatted"];

fn font(out: &mut dyn FnMut(&str), name: &str) {
    out("<w:rFonts");
    for kind in ["ascii", "hAnsi", "eastAsia", "cs"] {
        out(&format!(" w:{kind}=\""));
        escape(out, name);
        out("\"");
    }
    out("/>");
}
fn numbering_out(out: &mut dyn FnMut(&str), doc: &Doc) {
    out(HEAD);
    out(&format!("<w:numbering xmlns:w=\"{WORD}\">"));
    for (number, list) in doc.lists.iter().enumerate() {
        out(&format!("<w:abstractNum w:abstractNumId=\"{number}\"><w:multiLevelType w:val=\"multilevel\"/>"));
        for (at, level) in list.levels.iter().enumerate() {
            let count = COUNTS.iter().find(|(_, count)| *count == level.count).map_or("decimal", |(name, _)| name);
            out(&format!("<w:lvl w:ilvl=\"{at}\"><w:start w:val=\"{}\"/><w:numFmt w:val=\"{count}\"/><w:lvlText w:val=\"", level.start));
            escape(out, &level.text);
            out(&format!("\"/><w:lvlJc w:val=\"left\"/><w:pPr><w:ind w:left=\"{}\" w:hanging=\"360\"/></w:pPr></w:lvl>", 720 * (at + 1)));
        }
        out("</w:abstractNum>");
    }
    for number in 0..doc.lists.len() {
        out(&format!("<w:num w:numId=\"{}\"><w:abstractNumId w:val=\"{number}\"/></w:num>", number + 1));
    }
    out("</w:numbering>");
}
/// Свойства букв. Порядок строк — тот, которого требует схема: Word проверяет его.
fn look_out(out: &mut dyn FnMut(&str), doc: &Doc, look: &CharStyle) {
    if (CharStyle { link: 0, talk: 0, ..*look }) == CharStyle::PLAIN {
        return;
    }
    let mark = |bit: u8| look.marks & bit != 0;
    out("<w:rPr>");
    if look.font != 0 {
        font(out, doc.fonts.get(usize::from(look.font)).map_or("", |name| name));
    }
    for (bit, name) in [(doc::BOLD, "<w:b/>"), (doc::ITALIC, "<w:i/>"), (doc::STRIKE, "<w:strike/>")] {
        if mark(bit) {
            out(name);
        }
    }
    if look.color != AUTO {
        out(&format!("<w:color w:val=\"{:06X}\"/>", look.color));
    }
    if look.size != CharStyle::PLAIN.size {
        out(&format!("<w:sz w:val=\"{0}\"/><w:szCs w:val=\"{0}\"/>", look.size));
    }
    if mark(doc::UNDERLINE) {
        out("<w:u w:val=\"single\"/>");
    }
    if look.back != AUTO {
        out(&format!("<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"{:06X}\"/>", look.back));
    }
    if mark(doc::SUPER | doc::SUB) {
        out(if mark(doc::SUPER) { "<w:vertAlign w:val=\"superscript\"/>" } else { "<w:vertAlign w:val=\"subscript\"/>" });
    }
    out("</w:rPr>");
}
fn shape_out(out: &mut dyn FnMut(&str), doc: &Doc, shape: &ParaStyle, mark: &CharStyle) {
    out("<w:pPr>");
    if shape.named != doc::NORMAL {
        out(&format!("<w:pStyle w:val=\"{}\"/>", STYLES.get(usize::from(shape.named)).unwrap_or(&STYLES[0])));
    }
    if shape.keep_next {
        out("<w:keepNext/>");
    }
    if shape.page_before {
        out("<w:pageBreakBefore/>");
    }
    if shape.list > 0 {
        out(&format!("<w:numPr><w:ilvl w:val=\"{}\"/><w:numId w:val=\"{}\"/></w:numPr>", shape.level, shape.list));
    }
    if (shape.before, shape.after, shape.line) != (0, 0, 100) {
        let (line, rule) = if shape.line > 0 { ((shape.line * 240 + 50) / 100, "auto") } else { (-shape.line, "exact") };
        out(&format!("<w:spacing w:before=\"{}\" w:after=\"{}\" w:line=\"{line}\" w:lineRule=\"{rule}\"/>", shape.before, shape.after));
    }
    // У абзаца списка отступы пишем всегда: иначе Word возьмёт их у ступени списка.
    if shape.list > 0 || (shape.left, shape.right, shape.first) != (0, 0, 0) {
        let (name, first) = if shape.first < 0 { ("hanging", -shape.first) } else { ("firstLine", shape.first) };
        out(&format!("<w:ind w:left=\"{}\" w:right=\"{}\" w:{name}=\"{first}\"/>", shape.left, shape.right));
    }
    match shape.align {
        Align::Left => {}
        Align::Center => out("<w:jc w:val=\"center\"/>"),
        Align::Right => out("<w:jc w:val=\"right\"/>"),
        Align::Justify => out("<w:jc w:val=\"both\"/>"),
    }
    look_out(out, doc, mark);
    out("</w:pPr>");
}
fn text_out(out: &mut dyn FnMut(&str), text: &str) {
    let special = |sign: char| matches!(sign, '\t' | '\u{2028}' | '\u{B}' | '\u{AD}' | '\u{2011}');
    let mut rest = text;
    while !rest.is_empty() {
        let end = rest.find(special).unwrap_or(rest.len());
        if end > 0 {
            out("<w:t xml:space=\"preserve\">");
            escape(out, &rest[..end]);
            out("</w:t>");
        }
        let Some(sign) = rest[end..].chars().next() else { return };
        out(match sign {
            '\t' => "<w:tab/>",
            '\u{AD}' => "<w:softHyphen/>",
            '\u{2011}' => "<w:noBreakHyphen/>",
            _ => "<w:br/>",
        });
        rest = &rest[end + sign.len_utf8()..];
    }
}
impl Pen<'_> {
    fn object(&self, number: u16) -> Option<&Object> {
        usize::from(number).checked_sub(1).and_then(|at| self.doc.objects.get(at))
    }
    /// Место текста сноски.
    fn note(&self, object: u16) -> u32 {
        if let Some(Object::Note { home, .. }) = self.object(object) { *home } else { 0 }
    }
    /// Начало любого файла с текстом: в нём названы все языки разметки, какие там встретятся.
    fn root(&self, out: Out, mark: &str) {
        out(HEAD);
        out(&format!("<w:{mark} xmlns:w=\"{WORD}\" xmlns:r=\"{RELS}\" xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\" xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" xmlns:pic=\"http://schemas.openxmlformats.org/drawingml/2006/picture\" xmlns:wps=\"{SHAPE}\" xmlns:mc=\"http://schemas.openxmlformats.org/markup-compatibility/2006\">"));
    }
    fn body(&self, out: Out, heads: &[(usize, u32, String)]) {
        let doc = self.doc;
        self.root(out, "document");
        out("<w:body>");
        self.story(out, 0);
        out("<w:sectPr>");
        for (at, _, name) in heads {
            out(&format!("<w:{}Reference w:type=\"{}\" r:id=\"{name}\"/>", if *at < 3 { "header" } else { "footer" }, ["default", "first", "even"][at % 3]));
        }
        let page = doc.page;
        let turn = if page.width > page.height { " w:orient=\"landscape\"" } else { "" };
        out(&format!("<w:pgSz w:w=\"{}\" w:h=\"{}\"{turn}/><w:pgMar w:top=\"{}\" w:right=\"{}\" w:bottom=\"{}\" w:left=\"{}\" w:header=\"{}\" w:footer=\"{}\" w:gutter=\"0\"/>", page.width, page.height, page.top, page.right, page.bottom, page.left, page.head, page.foot));
        if doc.first_page != 1 {
            out(&format!("<w:pgNumType w:start=\"{}\"/>", doc.first_page));
        }
        if doc.heads.first {
            out("<w:titlePg/>");
        }
        out("</w:sectPr></w:body></w:document>");
    }
    /// Весь текст места.
    fn story(&self, out: Out, home: u32) {
        match range(self.doc, home) {
            Some((first, last)) => self.blocks(out, home, first, last),
            None => out("<w:p/>"),
        }
    }
    /// Абзацы и таблицы места, с `first` по `last`.
    fn blocks(&self, out: Out, home: u32, first: usize, last: usize) {
        let doc = self.doc;
        let mut para = first;
        while para <= last {
            let own = doc.paras[para].home;
            if own == home {
                self.para(out, para);
                para += 1;
                continue;
            }
            // Чужой абзац — первый в таблице: таблицу пишем целиком и идём дальше с абзаца за ней.
            let cell = doc.chain(own).find(|one| doc.above(*one) == Some(home));
            let Some((number, ..)) = cell.and_then(|cell| doc.seat(cell)) else {
                para += 1;
                continue;
            };
            self.table(out, number);
            para = doc.grids[number].homes().filter_map(|home| doc.paras_of(home)).map(|(_, last)| last + 1).max().unwrap_or(para + 1).max(para + 1);
        }
    }
    fn table(&self, out: Out, number: usize) {
        let grid = &self.doc.grids[number];
        out(&format!("<w:tbl><w:tblPr><w:tblW w:w=\"{}\" w:type=\"dxa\"/>", grid.width()));
        match grid.align {
            Some(Align::Center) => out("<w:jc w:val=\"center\"/>"),
            Some(Align::Right) => out("<w:jc w:val=\"right\"/>"),
            _ => {}
        }
        let pads = |out: Out, mark: &str, pad: &[i32; 4]| {
            out(&format!("<w:{mark}>"));
            for (name, wide) in SIDES.iter().zip(pad) {
                out(&format!("<w:{name} w:w=\"{wide}\" w:type=\"dxa\"/>"));
            }
            out(&format!("</w:{mark}>"));
        };
        // Поля первой ячейки — общие для таблицы; у остальных пишем только те, что отличаются.
        let usual = grid.rows.first().and_then(|row| row.cells.first()).map_or([0; 4], |cell| cell.pad);
        out(&format!("<w:tblInd w:w=\"{}\" w:type=\"dxa\"/><w:tblLayout w:type=\"fixed\"/>", grid.left));
        pads(out, "tblCellMar", &usual);
        out("</w:tblPr><w:tblGrid>");
        for wide in &grid.columns {
            out(&format!("<w:gridCol w:w=\"{wide}\"/>"));
        }
        out("</w:tblGrid>");
        for (row, it) in grid.rows.iter().enumerate() {
            let used = usize::from(it.skip) + it.cells.iter().map(|cell| usize::from(cell.wide)).sum::<usize>();
            let after = grid.columns.len().saturating_sub(used);
            out("<w:tr>");
            let mut own = String::new();
            for (name, count, wide) in [("Before", usize::from(it.skip), grid.span(0, usize::from(it.skip))), ("After", after, grid.span(used, after))] {
                if count > 0 {
                    own += &format!("<w:grid{name} w:val=\"{count}\"/><w:w{name} w:w=\"{wide}\" w:type=\"dxa\"/>");
                }
            }
            if it.whole {
                own += "<w:cantSplit/>";
            }
            if it.high != 0 {
                own += &format!("<w:trHeight w:val=\"{}\" w:hRule=\"{}\"/>", it.high.abs(), if it.high < 0 { "exact" } else { "atLeast" });
            }
            if it.head {
                own += "<w:tblHeader/>";
            }
            if !own.is_empty() {
                out(&format!("<w:trPr>{own}</w:trPr>"));
            }
            for (at, cell) in it.cells.iter().enumerate() {
                let column = grid.column(row, at);
                out(&format!("<w:tc><w:tcPr><w:tcW w:w=\"{}\" w:type=\"dxa\"/>", grid.span(column, usize::from(cell.wide))));
                if cell.wide > 1 {
                    out(&format!("<w:gridSpan w:val=\"{}\"/>", cell.wide));
                }
                if cell.home == 0 && !grid.orphan(row, at) {
                    out("<w:vMerge/>");
                } else if grid.tall(row, at) > 1 {
                    out("<w:vMerge w:val=\"restart\"/>");
                }
                out("<w:tcBorders>");
                for (name, edge) in SIDES.iter().zip(&cell.edges) {
                    let kind = match edge.line {
                        Line::None => "nil",
                        Line::Single => "single",
                        Line::Double => "double",
                        Line::Dotted => "dotted",
                        Line::Dashed => "dashed",
                    };
                    out(&if edge.seen() { format!("<w:{name} w:val=\"{kind}\" w:sz=\"{}\" w:space=\"0\" w:color=\"{}\"/>", edge.wide, paint(edge.color)) } else { format!("<w:{name} w:val=\"nil\"/>") });
                }
                out("</w:tcBorders>");
                if cell.fill != AUTO {
                    out(&format!("<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"{}\"/>", paint(cell.fill)));
                }
                if cell.pad != usual {
                    pads(out, "tcMar", &cell.pad);
                }
                match cell.stand {
                    Stand::Top => {}
                    Stand::Middle => out("<w:vAlign w:val=\"center\"/>"),
                    Stand::Bottom => out("<w:vAlign w:val=\"bottom\"/>"),
                }
                out("</w:tcPr>");
                if cell.home == 0 { out("<w:p/>") } else { self.story(out, cell.home) }
                out("</w:tc>");
            }
            out("</w:tr>");
        }
        out("</w:tbl>");
    }
    fn para(&self, out: Out, para: usize) {
        let doc = self.doc;
        out("<w:p>");
        shape_out(out, doc, &doc.shapes.get(doc.paras[para].shape), &doc.chars.get(doc.paras[para].mark));
        let text = doc.text(para);
        let (mut from, mut link) = (0usize, 0u16);
        for (at, run) in doc.runs(para).iter().enumerate() {
            let look = doc.chars.get(run.style);
            if look.link != link {
                if link != 0 {
                    out("</w:hyperlink>");
                }
                link = look.link;
                match usize::from(link).checked_sub(1).and_then(|at| doc.links.get(at)) {
                    Some(address) => match address.strip_prefix('#') {
                        Some(place) => {
                            out("<w:hyperlink w:anchor=\"");
                            escape(out, place);
                            out("\">");
                        }
                        None => out(&format!("<w:hyperlink r:id=\"link{link}\">")),
                    },
                    None => link = 0,
                }
            }
            for remark in doc.talk(look.talk).iter().filter(|remark| self.talks[remark][0] == (para, at)) {
                out(&format!("<w:commentRangeStart w:id=\"{remark}\"/>"));
            }
            let end = from + run.len as usize;
            self.run(out, &look, run.object, &text[from..end]);
            for remark in doc.talk(look.talk).iter().filter(|remark| self.talks[remark][1] == (para, at)) {
                out(&format!("<w:commentRangeEnd w:id=\"{remark}\"/><w:r><w:commentReference w:id=\"{remark}\"/></w:r>"));
            }
            from = end;
        }
        if link != 0 {
            out("</w:hyperlink>");
        }
        out("</w:p>");
    }
    fn run(&self, out: Out, look: &CharStyle, number: u16, text: &str) {
        let simple = |out: Out, look: &CharStyle, inner: &str| {
            out("<w:r>");
            look_out(out, self.doc, look);
            out(inner);
            out("</w:r>");
        };
        match self.object(number) {
            None => {
                out("<w:r>");
                look_out(out, self.doc, look);
                text_out(out, text);
                out("</w:r>");
            }
            // Поле: программа, которая откроет файл, посчитает номер сама; единица — на случай, если она не умеет.
            Some(field @ (Object::Page | Object::Pages)) => {
                out(&format!("<w:fldSimple w:instr=\" {} \">", if *field == Object::Page { "PAGE" } else { "NUMPAGES" }));
                simple(out, look, "<w:t>1</w:t>");
                out("</w:fldSimple>");
            }
            Some(Object::Note { end, mute, .. }) => {
                if let Some(id) = self.notes[usize::from(*end)].get(&number) {
                    let own = if *mute { " w:customMarkFollows=\"1\"" } else { "" };
                    simple(out, look, &format!("<w:{}Reference{own} w:id=\"{id}\"/>", if *end { "endnote" } else { "footnote" }));
                }
            }
            Some(Object::Number { home }) => {
                let end = self.doc.objects.iter().any(|one| matches!(one, Object::Note { home: own, end: true, .. } if own == home));
                simple(out, look, if end { "<w:endnoteRef/>" } else { "<w:footnoteRef/>" });
            }
            Some(Object::Picture { width, height, float, .. }) => {
                out("<w:r>");
                look_out(out, self.doc, look);
                let (wide, high) = (i64::from(*width) * EMU, i64::from(*height) * EMU);
                self.drawing(out, "Picture", (wide, high), float.as_deref(), "http://schemas.openxmlformats.org/drawingml/2006/picture", |out, drawn| {
                    out(&format!("<pic:pic><pic:nvPicPr><pic:cNvPr id=\"{drawn}\" name=\"Picture {drawn}\"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed=\"picture{number}\"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"{wide}\" cy=\"{high}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></pic:spPr></pic:pic>"));
                });
                out("</w:r>");
            }
            Some(Object::Frame(frame)) => {
                out("<w:r>");
                look_out(out, self.doc, look);
                // Надписи появились в Word 2010; «Choice» — обещание, что остальным программам этого можно не понимать.
                out("<mc:AlternateContent><mc:Choice Requires=\"wps\">");
                let size = (i64::from(frame.width) * EMU, i64::from(if frame.grows { frame.high() } else { frame.height }) * EMU);
                self.drawing(out, "Text Box", size, frame.float.as_ref(), SHAPE, |out, _| self.frame(out, frame, size));
                out("</mc:Choice></mc:AlternateContent></w:r>");
            }
        }
    }
    /// Рисунок в строке или поверх листа; содержимое пишет `inner`, ему нужен номер рисунка.
    fn drawing(&self, out: Out, name: &str, (wide, high): (i64, i64), float: Option<&Float>, uri: &str, inner: impl FnOnce(Out, u32)) {
        let drawn = self.drawn.get() + 1;
        self.drawn.set(drawn);
        let gaps = float.map_or([0; 4], |float| float.gaps).map(|gap| i64::from(gap) * EMU);
        let gaps = format!("distT=\"{}\" distB=\"{}\" distL=\"{}\" distR=\"{}\"", gaps[0], gaps[2], gaps[1], gaps[3]);
        out("<w:drawing>");
        match float {
            None => out(&format!("<wp:inline {gaps}><wp:extent cx=\"{wide}\" cy=\"{high}\"/>")),
            Some(float) => {
                out(&format!("<wp:anchor {gaps} simplePos=\"0\" relativeHeight=\"{}\" behindDoc=\"{}\" locked=\"0\" layoutInCell=\"1\" allowOverlap=\"1\"><wp:simplePos x=\"0\" y=\"0\"/>", 251_658_240 + drawn, u8::from(float.wrap == Wrap::Under)));
                for (name, hold, own, sides) in [("H", float.across, "column", ["left", "center", "right"]), ("V", float.down, "paragraph", ["top", "center", "bottom"])] {
                    let base = match hold.base {
                        Base::Text => own,
                        Base::Margin => "margin",
                        Base::Page => "page",
                    };
                    out(&format!("<wp:position{name} relativeFrom=\"{base}\">"));
                    match hold.side {
                        Some(side) => out(&format!("<wp:align>{}</wp:align>", sides[(side.clamp(-1, 1) + 1) as usize])),
                        None => out(&format!("<wp:posOffset>{}</wp:posOffset>", i64::from(hold.shift) * EMU)),
                    }
                    out(&format!("</wp:position{name}>"));
                }
                out(&format!("<wp:extent cx=\"{wide}\" cy=\"{high}\"/>"));
                out(match float.wrap {
                    Wrap::Over | Wrap::Under => "<wp:wrapNone/>",
                    Wrap::Around => "<wp:wrapSquare wrapText=\"bothSides\"/>",
                    Wrap::Between => "<wp:wrapTopAndBottom/>",
                });
            }
        }
        out(&format!("<wp:docPr id=\"{drawn}\" name=\"{name} {drawn}\"/><a:graphic><a:graphicData uri=\"{uri}\">"));
        inner(out, drawn);
        out(if float.is_some() { "</a:graphicData></a:graphic></wp:anchor></w:drawing>" } else { "</a:graphicData></a:graphic></wp:inline></w:drawing>" });
    }
    fn frame(&self, out: Out, frame: &Frame, (wide, high): (i64, i64)) {
        // Цвет «как у текста» в этом языке называется цветом системы.
        let tint = |color: u32| if color == AUTO { "<a:solidFill><a:sysClr val=\"windowText\" lastClr=\"000000\"/></a:solidFill>".into() } else { format!("<a:solidFill><a:srgbClr val=\"{}\"/></a:solidFill>", paint(color)) };
        out(&format!("<wps:wsp><wps:cNvSpPr txBox=\"1\"/><wps:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"{wide}\" cy=\"{high}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom>"));
        out(&if frame.fill == AUTO { "<a:noFill/>".into() } else { tint(frame.fill) });
        if frame.edge.seen() {
            let double = if frame.edge.line == Line::Double { " cmpd=\"dbl\"" } else { "" };
            out(&format!("<a:ln w=\"{}\"{double}>{}", u32::from(frame.edge.wide) * 12_700 / 8, tint(frame.edge.color)));
            out(match frame.edge.line {
                Line::Dotted => "<a:prstDash val=\"sysDot\"/></a:ln>",
                Line::Dashed => "<a:prstDash val=\"dash\"/></a:ln>",
                _ => "</a:ln>",
            });
        } else {
            out("<a:ln><a:noFill/></a:ln>");
        }
        out("</wps:spPr><wps:txbx><w:txbxContent>");
        self.story(out, frame.home);
        let pad = frame.pad.map(|pad| i64::from(pad) * EMU);
        let grows = if frame.grows { "<a:spAutoFit/>" } else { "<a:noAutofit/>" };
        out(&format!("</w:txbxContent></wps:txbx><wps:bodyPr rot=\"0\" vert=\"horz\" wrap=\"square\" lIns=\"{}\" tIns=\"{}\" rIns=\"{}\" bIns=\"{}\" anchor=\"t\" anchorCtr=\"0\">{grows}</wps:bodyPr></wps:wsp>", pad[1], pad[0], pad[3], pad[2]));
    }
    fn remarks(&self, out: Out) {
        self.root(out, "comments");
        for number in self.talks.keys() {
            let Some(remark) = self.doc.remarks.get(usize::from(*number)) else { continue };
            out(&format!("<w:comment w:id=\"{number}\" w:author=\""));
            escape(out, &remark.author);
            if !remark.date.is_empty() {
                out("\" w:date=\"");
                escape(out, &remark.date);
            }
            out("\" w:initials=\"\">");
            for (at, line) in remark.text.split('\n').enumerate() {
                out(if at == 0 { "<w:p><w:r><w:annotationRef/></w:r><w:r>" } else { "<w:p><w:r>" });
                text_out(out, line);
                out("</w:r></w:p>");
            }
            out("</w:comment>");
        }
        out("</w:comments>");
    }
}
/// Цвет для файла: «как у листа» там называется `auto`.
fn paint(color: u32) -> String {
    if color == AUTO { "auto".into() } else { format!("{color:06X}") }
}
