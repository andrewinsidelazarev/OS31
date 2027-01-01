//! RTF: запись.
//!
//! Всё пишется одним проходом: сноска, примечание, надпись — группой прямо там, где на них ссылаются. Таблица — ряд за рядом: описание
//! ряда, абзацы его ячеек, `\row`.
use super::*;
use crate::doc::{Base, Float, Hold, Wrap};
use crate::table::{BOTTOM, LEFT, Line, RIGHT, Stand, TOP};
use alloc::collections::BTreeMap;

type Out<'a> = &'a mut Vec<u8>;
fn put(out: Out, text: &str) {
    out.extend_from_slice(text.as_bytes());
}
/// Всё, что нужно знать, пока пишется текст.
struct Pen<'a> {
    doc: &'a Doc,
    /// Таблица цветов: номер — место в ней плюс один, потому что нулевой — «цвет сам».
    colors: Vec<u32>,
    /// Где начинается и где кончается каждое примечание: абзац и кусок в нём.
    talks: BTreeMap<u16, [(usize, usize); 2]>,
}
/// Чем кончается последний абзац текста: в ячейке — концом ячейки, в сноске — ничем.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Last {
    Par,
    Cell,
    Nothing,
}

/// Записать документ в RTF.
///
/// Буквы русской Windows (CP1251) пишем байтами `\'hh`, как делает Word: так файл короче и понятен самым старым программам.
/// Всё остальное — `\u` с вопросительным знаком про запас.
pub fn write(doc: &Doc) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::with_capacity(4096 + doc.paras.len() * 64);
    let mut pen = Pen { doc, colors: Vec::new(), talks: BTreeMap::new() };
    for id in 0..doc.chars.len() {
        let look = doc.chars.get(id as u16);
        [look.color, look.back].into_iter().for_each(|color| pen.know(color));
    }
    for cell in doc.grids.iter().flat_map(|grid| &grid.rows).flat_map(|row| &row.cells) {
        cell.edges.iter().map(|edge| edge.color).chain([cell.fill]).for_each(|color| pen.know(color));
    }
    for para in 0..doc.paras.len() {
        for (at, run) in doc.runs(para).iter().enumerate() {
            for remark in doc.talk(doc.chars.get(run.style).talk) {
                pen.talks.entry(*remark).or_insert([(para, at); 2])[1] = (para, at);
            }
        }
    }

    put(&mut out, "{\\rtf1\\ansi\\ansicpg1251\\uc1\\deff0\r\n{\\fonttbl");
    for (number, name) in doc.fonts.iter().enumerate() {
        put(&mut out, &format!("{{\\f{number}\\fnil\\fcharset204 "));
        letters(&mut out, name);
        put(&mut out, ";}");
    }
    put(&mut out, "}\r\n{\\colortbl;");
    for color in &pen.colors {
        put(&mut out, &format!("\\red{}\\green{}\\blue{};", color >> 16 & 255, color >> 8 & 255, color & 255));
    }
    put(&mut out, "}\r\n{\\stylesheet{\\s0 Normal;}");
    for named in 1..=doc::CODE {
        put(&mut out, &format!("{{\\s{named}\\sbasedon0\\snext0 {};}}", rich::style_name(named)));
    }
    put(&mut out, "}\r\n");
    if !doc.lists.is_empty() {
        lists(&mut out, doc);
    }
    pen.sheet(&mut out);
    pen.blocks(&mut out, 0, 0, doc.body() - 1, 0, Last::Par);
    put(&mut out, "}\r\n");
    out
}

impl Pen<'_> {
    fn know(&mut self, color: u32) {
        if color != AUTO && !self.colors.contains(&color) {
            self.colors.push(color);
        }
    }
    fn ink(&self, color: u32) -> usize {
        self.colors.iter().position(|one| *one == color).map_or(0, |at| at + 1)
    }
    /// Лист, раздел и колонтитулы.
    fn sheet(&self, out: Out) {
        let (doc, page) = (self.doc, self.doc.page);
        put(out, "{\\*\\generator OS31-Office;}\r\n");
        put(out, &format!("\\paperw{}\\paperh{}\\margl{}\\margr{}\\margt{}\\margb{}", page.width, page.height, page.left, page.right, page.top, page.bottom));
        if page.width > page.height {
            put(out, "\\landscape");
        }
        if doc.heads.even {
            put(out, "\\facingp");
        }
        // Без первого слова Word делает пробел возле знака сноски вдвое шире: подгоняет его под иероглифы.
        // Без остальных меняет сноски местами: считает, что внизу страницы стоят концевые.
        put(out, "\\dntblnsbdb\\fet2\\ftnbj\\aenddoc");
        for (count, name) in doc.note_counts.iter().zip(["ftnn", "aftnn"]) {
            let kind = match count {
                Count::Letter => "alc",
                Count::Capital => "auc",
                Count::Roman => "rlc",
                Count::RomanCapital => "ruc",
                _ => "ar",
            };
            put(out, &format!("\\{name}{kind}"));
        }
        put(out, &format!("\r\n\\sectd\\headery{}\\footery{}", page.head, page.foot));
        if doc.first_page != 1 {
            put(out, &format!("\\pgnstarts{}\\pgnrestart", doc.first_page));
        }
        if doc.heads.first {
            put(out, "\\titlepg");
        }
        put(out, "\r\n");
        for (at, home) in doc.heads.homes.iter().enumerate().filter(|(_, home)| **home != 0) {
            // Когда у чётных страниц свой колонтитул, обычный называется «правым».
            let kind = [if doc.heads.even { "r" } else { "" }, "f", "l"][at % 3];
            put(out, &format!("{{\\{}{kind} ", if at < 3 { "header" } else { "footer" }));
            self.story(out, *home, Last::Par);
            put(out, "}\r\n");
        }
    }
    /// Весь текст отдельного места.
    fn story(&self, out: Out, home: u32, last: Last) {
        if let Some((first, end)) = self.doc.paras_of(home) {
            self.blocks(out, home, first, end, 0, last);
        }
    }
    /// Абзацы и таблицы места, с `first` по `last`. `nest` — на какой глубине таблиц стоит само место.
    fn blocks(&self, out: Out, home: u32, first: usize, last: usize, nest: usize, tail: Last) {
        let doc = self.doc;
        let mut para = first;
        while para <= last {
            let own = doc.paras[para].home;
            if own == home {
                self.para(out, para, nest, if para == last { tail } else { Last::Par });
                para += 1;
                continue;
            }
            // Чужой абзац — первый в таблице: таблицу пишем целиком и идём дальше с абзаца за ней.
            let cell = doc.chain(own).find(|one| doc.above(*one) == Some(home));
            let Some((number, ..)) = cell.and_then(|cell| doc.seat(cell)) else {
                para += 1;
                continue;
            };
            self.table(out, number, nest + 1);
            para = doc.grids[number].homes().filter_map(|home| doc.paras_of(home)).map(|(_, last)| last + 1).max().unwrap_or(para + 1).max(para + 1);
        }
    }
    fn table(&self, out: Out, number: usize, nest: usize) {
        let grid = &self.doc.grids[number];
        for row in 0..grid.rows.len() {
            if nest == 1 {
                self.plan(out, number, row);
            }
            let mut inside = false;
            for cell in &grid.rows[row].cells {
                match self.doc.paras_of(cell.home).filter(|_| cell.home > 0) {
                    Some((first, last)) => {
                        inside |= (first..=last).any(|para| self.doc.paras[para].home != cell.home);
                        self.blocks(out, cell.home, first, last, nest, Last::Cell);
                    }
                    None => put(out, &format!("\\pard\\plain{}{}\r\n", depth(nest), end_of_cell(nest))),
                }
            }
            // У вложенной таблицы описание ряда стоит за ним; у внешней его повторяем, если внутри было чужое.
            if nest > 1 {
                put(out, "{\\*\\nesttableprops");
                self.plan(out, number, row);
                put(out, "\\nestrow}{\\nonesttables\\par}\r\n");
            } else {
                if inside {
                    self.plan(out, number, row);
                }
                put(out, "\\pard\\plain\\intbl\\row\r\n");
            }
        }
        put(out, "\\pard\\plain");
    }
    /// Описание ряда.
    fn plan(&self, out: Out, number: usize, row: usize) {
        let grid = &self.doc.grids[number];
        let it = &grid.rows[row];
        let usual = it.cells.first().map_or([0; 4], |cell| cell.pad);
        let left = grid.left + grid.span(0, usize::from(it.skip)) as i32;
        put(out, &format!("\\trowd\\trgaph{}\\trleft{left}", usual[LEFT]));
        put(out, match grid.align {
            Some(Align::Center) => "\\trqc",
            Some(Align::Right) => "\\trqr",
            _ => "",
        });
        for (on, name) in [(it.head, "\\trhdr"), (it.whole, "\\trkeep")] {
            if on {
                put(out, name);
            }
        }
        if it.high != 0 {
            put(out, &format!("\\trrh{}", it.high));
        }
        for (side, name) in SIDES.iter().enumerate() {
            put(out, &format!("\\trpadd{name}{}\\trpaddf{name}3", usual[side]));
        }
        put(out, "\\trautofit0\r\n");
        for (at, cell) in it.cells.iter().enumerate() {
            if cell.home == 0 && !grid.orphan(row, at) {
                put(out, "\\clvmrg");
            } else if grid.tall(row, at) > 1 {
                put(out, "\\clvmgf");
            }
            put(out, match cell.stand {
                Stand::Top => "\\clvertalt",
                Stand::Middle => "\\clvertalc",
                Stand::Bottom => "\\clvertalb",
            });
            for (name, edge) in SIDES.iter().zip(&cell.edges) {
                let kind = match edge.line {
                    Line::None => "\\brdrnone",
                    Line::Single => "\\brdrs",
                    Line::Double => "\\brdrdb",
                    Line::Dotted => "\\brdrdot",
                    Line::Dashed => "\\brdrdash",
                };
                put(out, &format!("\\clbrdr{name}{kind}"));
                if edge.seen() {
                    put(out, &format!("\\brdrw{}", (u32::from(edge.wide) * 5).div_ceil(2)));
                    if edge.color != AUTO {
                        put(out, &format!("\\brdrcf{}", self.ink(edge.color)));
                    }
                }
            }
            if cell.fill != AUTO {
                put(out, &format!("\\clcbpat{}", self.ink(cell.fill)));
            }
            if cell.pad != usual {
                // Верх и лево Word здесь путает местами, и все пишут так, как он читает.
                for (name, side) in [("l", TOP), ("t", LEFT), ("b", BOTTOM), ("r", RIGHT)] {
                    put(out, &format!("\\clpad{name}{0}\\clpadf{name}3", cell.pad[side]));
                }
            }
            let end = grid.column(row, at) + usize::from(cell.wide);
            put(out, &format!("\\cltxlrtb\\cellx{}\r\n", grid.left + grid.span(0, end) as i32));
        }
    }
    fn para(&self, out: Out, para: usize, nest: usize, last: Last) {
        let doc = self.doc;
        shape_out(out, &doc.shapes.get(doc.paras[para].shape), nest);
        let text = doc.text(para);
        let (mut from, mut link) = (0usize, 0u16);
        for (at, run) in doc.runs(para).iter().enumerate() {
            let look = doc.chars.get(run.style);
            if look.link != link {
                if link != 0 {
                    put(out, "}}");
                }
                link = look.link;
                if let Some(address) = usize::from(link).checked_sub(1).and_then(|at| doc.links.get(at)) {
                    put(out, "{\\field{\\*\\fldinst HYPERLINK ");
                    match address.split_once('#') {
                        Some(("", place)) => quoted(out, "\\\\l ", place),
                        _ => quoted(out, "", address),
                    }
                    put(out, "}{\\fldrslt ");
                } else {
                    link = 0;
                }
            }
            for remark in doc.talk(look.talk).iter().filter(|remark| self.talks[remark][0] == (para, at)) {
                put(out, &format!("{{\\*\\atrfstart {remark}}}"));
            }
            put(out, "{");
            self.look(out, &look);
            let end = from + run.len as usize;
            match usize::from(run.object).checked_sub(1).and_then(|at| doc.objects.get(at)) {
                Some(object) => self.object(out, object),
                None => letters(out, &text[from..end]),
            }
            put(out, "}");
            for remark in doc.talk(look.talk).iter().filter(|remark| self.talks[remark][1] == (para, at)) {
                self.remark(out, *remark);
            }
            from = end;
        }
        if link != 0 {
            put(out, "}}");
        }
        // Вид знака абзаца. У последнего абзаца сноски знака нет, поэтому вид остаётся самой группе сноски.
        put(out, if last == Last::Nothing { "" } else { "{" });
        self.look(out, &doc.chars.get(doc.paras[para].mark));
        put(out, match last {
            Last::Par => "\\par}\r\n",
            Last::Cell if nest > 1 => "\\nestcell{\\nonesttables\\par}}\r\n",
            Last::Cell => "\\cell}\r\n",
            Last::Nothing => "",
        });
    }
    fn object(&self, out: Out, object: &Object) {
        match object {
            Object::Picture { data, width, height, float: None } => picture(out, data, *width, *height, false),
            Object::Picture { data, width, height, float: Some(float) } => {
                self.shape_starts(out, 75, (*width, *height), Some(float));
                put(out, "{\\sp{\\sn pib}{\\sv ");
                picture(out, data, *width, *height, true);
                put(out, "}}}}");
            }
            Object::Frame(frame) => {
                self.shape_starts(out, 202, (frame.width, if frame.grows { frame.high() } else { frame.height }), frame.float.as_ref());
                let mut sp = |name: &str, value: i64| put(out, &format!("{{\\sp{{\\sn {name}}}{{\\sv {value}}}}}"));
                let back = |color: u32| i64::from((color & 255) << 16 | color & 0xFF00 | color >> 16 & 255); // байты цвета — в обратном порядке
                sp("fFilled", i64::from(frame.fill != AUTO));
                if frame.fill != AUTO {
                    sp("fillColor", back(frame.fill));
                }
                sp("fLine", i64::from(frame.edge.seen()));
                if frame.edge.seen() {
                    if frame.edge.color != AUTO {
                        sp("lineColor", back(frame.edge.color));
                    }
                    sp("lineWidth", i64::from(frame.edge.wide) * 12_700 / 8);
                    match frame.edge.line {
                        Line::Double => sp("lineStyle", 1),
                        Line::Dotted => sp("lineDashing", 2),
                        Line::Dashed => sp("lineDashing", 1),
                        _ => {}
                    }
                }
                for (name, pad) in ["dyTextTop", "dxTextLeft", "dyTextBottom", "dxTextRight"].iter().zip(frame.pad) {
                    sp(name, i64::from(pad) * 635);
                }
                sp("fFitShapeToText", i64::from(frame.grows));
                put(out, "{\\shptxt ");
                self.story(out, frame.home, Last::Par);
                put(out, "}}}");
            }
            Object::Note { home, end, mute } => {
                put(out, if *mute { "{\\footnote" } else { "\\chftn{\\footnote" });
                put(out, if *end { "\\ftnalt " } else { " " });
                self.story(out, *home, Last::Nothing);
                put(out, "}");
            }
            Object::Number { .. } => put(out, "\\chftn "),
            // Поле: программа, которая откроет файл, посчитает номер сама; единица — на случай, если она не умеет.
            Object::Page => put(out, "{\\field{\\*\\fldinst PAGE}{\\fldrslt 1}}"),
            Object::Pages => put(out, "{\\field{\\*\\fldinst NUMPAGES}{\\fldrslt 1}}"),
        }
    }
    /// Начало фигуры: какая она, где стоит и как её обходит текст.
    fn shape_starts(&self, out: Out, kind: u32, (wide, high): (u32, u32), float: Option<&Float>) {
        let zero = Hold { base: Base::Text, shift: 0, side: None };
        let float = float.copied();
        let (across, down) = float.map_or((zero, zero), |float| (float.across, float.down));
        let wrap = match float.map(|float| float.wrap) {
            Some(Wrap::Between) => 1,
            Some(Wrap::Around) => 2,
            _ => 3,
        };
        let word = |base: Base, own: &'static str| match base {
            Base::Text => own,
            Base::Margin => "margin",
            Base::Page => "page",
        };
        put(out, &format!(
            "{{\\shp{{\\*\\shpinst\\shpleft{}\\shptop{}\\shpright{}\\shpbottom{}\\shpfhdr0\\shpbx{}\\shpbxignore\\shpby{}\\shpbyignore\\shpwr{wrap}\\shpwrk0\\shpfblwtxt{}\\shpz0",
            across.shift, down.shift, across.shift + wide as i32, down.shift + high as i32, word(across.base, "column"), word(down.base, "para"), u8::from(float.is_some_and(|float| float.wrap == Wrap::Under))
        ));
        let mut sp = |name: &str, value: i64| put(out, &format!("{{\\sp{{\\sn {name}}}{{\\sv {value}}}}}"));
        sp("shapeType", i64::from(kind));
        for (name, hold) in [("h", across), ("v", down)] {
            if let Some(side) = hold.side {
                sp(&format!("pos{name}"), i64::from(side) + 2);
            }
            sp(&format!("posrel{name}"), match hold.base {
                Base::Margin => 0,
                Base::Page => 1,
                Base::Text => 2,
            });
        }
        match float {
            None => sp("fPseudoInline", 1),
            Some(float) => {
                for (name, gap) in ["dyWrapDistTop", "dxWrapDistLeft", "dyWrapDistBottom", "dxWrapDistRight"].iter().zip(float.gaps) {
                    sp(name, i64::from(gap) * 635);
                }
                if float.wrap == Wrap::Under {
                    sp("fBehindDocument", 1);
                }
            }
        }
    }
    /// Слова под примечанием кончились — здесь же и оно само.
    fn remark(&self, out: Out, number: u16) {
        put(out, &format!("{{\\*\\atrfend {number}}}"));
        let Some(remark) = self.doc.remarks.get(usize::from(number)) else { return };
        put(out, "{\\*\\atnid ");
        letters(out, &remark.author.chars().take(1).collect::<String>());
        put(out, "}{\\*\\atnauthor ");
        letters(out, &remark.author);
        put(out, &format!("}}\\chatn{{\\*\\annotation{{\\*\\atnref {number}}}{{\\*\\atndate {}}}\\pard\\plain ", super::aside::date_to(&remark.date) as i32));
        for (at, line) in remark.text.split('\n').enumerate() {
            if at > 0 {
                put(out, "\\par ");
            }
            letters(out, line);
        }
        put(out, "}");
    }
    fn look(&self, out: Out, look: &CharStyle) {
        let mut text = format!("\\f{}\\fs{}", look.font, look.size);
        for (bit, name) in [(doc::BOLD, "\\b"), (doc::ITALIC, "\\i"), (doc::UNDERLINE, "\\ul"), (doc::STRIKE, "\\strike"), (doc::SUPER, "\\super"), (doc::SUB, "\\sub")] {
            if look.marks & bit != 0 {
                text.push_str(name);
            }
        }
        if look.color != AUTO {
            text.push_str(&format!("\\cf{}", self.ink(look.color)));
        }
        if look.back != AUTO {
            // Word понимает `\highlight` только из шестнадцати цветов, зато `\chcbpat` — любой; старые программы — `\cb`.
            let back = self.ink(look.back);
            text.push_str(&format!("\\chcbpat{back}\\cb{back}"));
        }
        text.push(' ');
        out.extend_from_slice(text.as_bytes());
    }
}
/// Стороны ячейки в том порядке, в каком они лежат у нас.
const SIDES: [&str; 4] = ["t", "l", "b", "r"];
fn depth(nest: usize) -> String {
    match nest {
        0 => String::new(),
        1 => "\\intbl".into(),
        deep => format!("\\intbl\\itap{deep}"),
    }
}
fn end_of_cell(nest: usize) -> &'static str {
    if nest > 1 { "\\nestcell{\\nonesttables\\par}" } else { "\\cell" }
}
fn quoted(out: &mut Vec<u8>, key: &str, address: &str) {
    out.extend_from_slice(key.as_bytes());
    out.push(b'"');
    letters(out, &address.replace('"', "%22"));
    out.push(b'"');
}
/// Свойства абзаца. Каждый абзац начинается с чистого листа (`\pard\plain`), поэтому пишем только то, что не как обычно.
fn shape_out(out: Out, shape: &ParaStyle, nest: usize) {
    let mut text = String::from("\\pard\\plain");
    text.push_str(&depth(nest));
    let mut put = |name: &str, value: i32| {
        if value != 0 {
            text.push_str(&format!("\\{name}{value}"));
        }
    };
    put("s", i32::from(shape.named));
    put("li", shape.left);
    put("ri", shape.right);
    put("fi", shape.first);
    put("sb", shape.before);
    put("sa", shape.after);
    match shape.line {
        100 | 0 => {}
        line @ 1.. => text.push_str(&format!("\\sl{}\\slmult1", (line * 240 + 50) / 100)),
        line => text.push_str(&format!("\\sl{line}\\slmult0")),
    }
    if shape.list > 0 {
        text.push_str(&format!("\\ls{}\\ilvl{}", shape.list, shape.level));
    }
    if (doc::HEADING1..=doc::HEADING3).contains(&shape.named) {
        text.push_str(&format!("\\outlinelevel{}", shape.named - doc::HEADING1));
    }
    for (on, name) in [(shape.keep_next, "\\keepn"), (shape.page_before, "\\pagebb")] {
        if on {
            text.push_str(name);
        }
    }
    text.push_str(match shape.align {
        Align::Left => "\\ql",
        Align::Center => "\\qc",
        Align::Right => "\\qr",
        Align::Justify => "\\qj",
    });
    text.push(' ');
    out.extend_from_slice(text.as_bytes());
}
fn letters(out: &mut Vec<u8>, text: &str) {
    for sign in text.chars() {
        match sign {
            '\\' | '{' | '}' => out.extend_from_slice(&[b'\\', sign as u8]),
            '\t' => out.extend_from_slice(b"\\tab "),
            '\u{2028}' | '\u{B}' => out.extend_from_slice(b"\\line "),
            '\u{A0}' => out.extend_from_slice(b"\\~"),
            '\u{AD}' => out.extend_from_slice(b"\\-"),
            '\u{2011}' => out.extend_from_slice(b"\\_"),
            ' '..='~' => out.push(sign as u8),
            '\0'..='\u{1F}' | '\u{7F}' => {}
            _ => match codepages::CP1251.iter().position(|code| u32::from(*code) == u32::from(sign) && *code != 0xFFFD) {
                Some(at) => out.extend_from_slice(format!("\\'{:02x}", at + 128).as_bytes()),
                None => {
                    let mut halves = [0u16; 2];
                    for half in sign.encode_utf16(&mut halves) {
                        out.extend_from_slice(format!("\\u{}?", *half as i16).as_bytes());
                    }
                }
            },
        }
    }
}
/// Картинка. `bare` — она значение свойства фигуры: там Word ждёт её саму, без обёртки «для новых программ».
fn picture(out: &mut Vec<u8>, data: &[u8], width: u32, height: u32, bare: bool) {
    let file = Kind::of(data);
    let kind = match file {
        Kind::Jpeg => "\\jpegblip",
        Kind::Emf => "\\emfblip",
        Kind::Wmf => "\\wmetafile8",
        _ => "\\pngblip",
    };
    // Размер чертежа считают в сотых долях миллиметра, размер остальных картинок — в точках.
    let (wide, high) = match file {
        Kind::Wmf | Kind::Emf => (width * 127 / 72, height * 127 / 72),
        _ => rich::dots(data).unwrap_or((width / 15, height / 15)),
    };
    let data = if file == Kind::Wmf && data[0] == 0xD7 { data.get(rich::WMF_HEAD..).unwrap_or(&[]) } else { data };
    out.extend_from_slice(if bare { b"{" } else { b"{\\*\\shppict{" });
    out.extend_from_slice(format!("\\pict{kind}\\picw{wide}\\pich{high}\\picwgoal{width}\\pichgoal{height}\r\n").as_bytes());
    out.reserve(data.len() * 2 + data.len() / 32);
    for row in data.chunks(64) {
        for byte in row {
            out.push(b"0123456789abcdef"[usize::from(byte >> 4)]);
            out.push(b"0123456789abcdef"[usize::from(byte & 15)]);
        }
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(if bare { b"}" } else { b"}}" });
}
/// Две таблицы: сами списки и номера, под которыми их зовут абзацы. Номера у нас по порядку.
fn lists(out: &mut Vec<u8>, doc: &Doc) {
    out.extend_from_slice(b"{\\*\\listtable");
    for (number, list) in doc.lists.iter().enumerate() {
        out.extend_from_slice(format!("{{\\list\\listtemplateid{}\\listhybrid", number + 1).as_bytes());
        for (at, level) in list.levels.iter().enumerate() {
            let count = number_of(level.count);
            out.extend_from_slice(format!("{{\\listlevel\\levelnfc{count}\\levelnfcn{count}\\leveljc0\\leveljcn0\\levelfollow0\\levelstartat{}\\levelspace0\\levelindent0{{\\leveltext", level.start).as_bytes());
            // Образец: длина, знаки, места номеров; рядом — на каких местах номера стоят.
            let (mut body, mut places, mut long) = (Vec::new(), String::new(), 0u32);
            let mut signs = level.text.chars().peekable();
            while let Some(sign) = signs.next() {
                long += 1;
                match signs.peek().and_then(|next| next.to_digit(10)).filter(|digit| sign == '%' && (1..=9).contains(digit)) {
                    Some(digit) => {
                        signs.next();
                        body.extend_from_slice(format!("\\'{:02x}", digit - 1).as_bytes());
                        places.push_str(&format!("\\'{long:02x}"));
                    }
                    None => letters(&mut body, sign.encode_utf8(&mut [0; 4])),
                }
            }
            out.extend_from_slice(format!("\\'{:02x}", long.min(255)).as_bytes());
            out.extend_from_slice(&body);
            let left = 720 * (at as i32 + 1);
            out.extend_from_slice(format!(";}}{{\\levelnumbers{places};}}\\fi-360\\li{left}}}").as_bytes());
        }
        out.extend_from_slice(format!("{{\\listname ;}}\\listid{}}}", number + 1).as_bytes());
    }
    out.extend_from_slice(b"}\r\n{\\*\\listoverridetable");
    for number in 1..=doc.lists.len() {
        out.extend_from_slice(format!("{{\\listoverride\\listid{number}\\listoverridecount0\\ls{number}}}").as_bytes());
    }
    out.extend_from_slice(b"}\r\n");
}
