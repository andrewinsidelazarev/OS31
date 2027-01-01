//! Общее у двух форматов с оформлением — RTF и DOCX.
//!
//! НИЧЕГО НЕ ТЕРЯЕТСЯ МОЛЧА. Документы Word умеют больше, чем эта программа: колонтитулы, сноски, рамки, рисунки поверх
//! текста. Читая файл, мы записываем, чего из него не взяли (`Lost`), и программа сразу говорит об этом человеку: он знает,
//! что пропадёт, если сохранить документ на прежнее место.
use crate::doc::{self, Doc, Object};
use alloc::string::String;

/// Чего из файла не взяли. Каждый вид — один бит.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct Lost(pub u32);
impl Lost {
    /// Таблицы, которых не бывает и у самого Word: больше 63 столбцов или слишком глубоко одна в другой. Текст ячеек остался абзацами.
    pub const TABLES: Lost = Lost(1);
    /// Колонтитулы, которые у разделов разные: раздел в документе один.
    pub const HEADERS: Lost = Lost(2);
    /// Сноски там, где их не бывает: в других сносках и в колонтитулах.
    pub const NOTES: Lost = Lost(4);
    /// Фигуры, которых мы не рисуем: линии, стрелки, овалы. Текст внутри них остался.
    pub const SHAPES: Lost = Lost(8);
    /// Примечания, которые не относятся ни к одному слову.
    pub const COMMENTS: Lost = Lost(16);
    /// Записанные исправления: текст взят таким, каким он стал бы, если их принять.
    pub const CHANGES: Lost = Lost(32);
    /// Колонки.
    pub const COLUMNS: Lost = Lost(64);
    /// Оглавление, номера и даты, которые Word пересчитывает сам: остался их нынешний текст.
    pub const FIELDS: Lost = Lost(128);
    /// Скрытый текст.
    pub const HIDDEN: Lost = Lost(256);
    /// Вложенные объекты: формулы, листы Excel.
    pub const OBJECTS: Lost = Lost(512);
    /// Мелочи вида: рамки и заливка абзацев, позиции табуляции, разрядка, капитель.
    pub const TRIFLES: Lost = Lost(1024);
    /// То, о чём при открытии говорить не нужно: весь текст на месте, а такое есть почти в каждом документе Word.
    pub const QUIET: Lost = Lost(1024 | 128);
    /// Буквы в кодировке, которой программа не знает.
    pub const LETTERS: Lost = Lost(2048);
    /// Конца у файла нет: он обрывается посередине.
    pub const TAIL: Lost = Lost(4096);
    /// Все виды по порядку важности и ключ слов, которыми программа о них скажет.
    pub const ALL: [(Lost, &'static str); 13] = [
        (Lost::TAIL, "lost.tail"),
        (Lost::LETTERS, "lost.letters"),
        (Lost::TABLES, "lost.tables"),
        (Lost::HEADERS, "lost.headers"),
        (Lost::NOTES, "lost.notes"),
        (Lost::SHAPES, "lost.shapes"),
        (Lost::OBJECTS, "lost.objects"),
        (Lost::HIDDEN, "lost.hidden"),
        (Lost::COMMENTS, "lost.comments"),
        (Lost::CHANGES, "lost.changes"),
        (Lost::COLUMNS, "lost.columns"),
        (Lost::FIELDS, "lost.fields"),
        (Lost::TRIFLES, "lost.trifles"),
    ];
    pub fn add(&mut self, other: Lost) {
        self.0 |= other.0;
    }
    pub fn has(self, other: Lost) -> bool {
        self.0 & other.0 != 0
    }
    /// То же, но без этих видов.
    pub fn without(self, other: Lost) -> Lost {
        Lost(self.0 & !other.0)
    }
    pub fn any(self) -> bool {
        self.0 != 0
    }
}

/// Прочитанный файл: документ и то, чего из файла в нём нет.
pub struct Opened {
    pub doc: Doc,
    pub lost: Lost,
}
/// Почему файл не прочитался вовсе.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Trouble {
    /// Это не тот формат.
    Alien,
    /// Формат тот, но файл испорчен.
    Broken,
    /// Закрыт паролем.
    Locked,
}

/// Узор заливки — ровным цветом той же яркости: под ним `under`, поверх — `part` процентов цвета `over`.
pub fn blend(under: u32, over: u32, part: u32) -> u32 {
    if part == 0 {
        return under;
    }
    let (under, over) = (if under == doc::AUTO { 0xFF_FFFF } else { under }, if over == doc::AUTO { 0 } else { over });
    let one = |shift: u32| ((under >> shift & 255) * (100 - part.min(100)) + (over >> shift & 255) * part.min(100)) / 100 << shift;
    one(16) | one(8) | one(0)
}
/// Имя шрифта без хвостов старых Windows: «Times New Roman CYR» — тот же Times New Roman, только с русскими буквами.
pub fn family(name: &str) -> &str {
    let name = name.trim().trim_end_matches(';').trim();
    [" CYR", " Cyr", " CE", " Greek", " Tur", " TUR", " Baltic"].iter().find_map(|tail| name.strip_suffix(tail)).unwrap_or(name)
}
/// Шрифты-значки: вместо букв в них картинки.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Signs {
    Symbol,
    Wingdings,
}
pub fn signs(name: &str) -> Option<Signs> {
    match name {
        "Symbol" => Some(Signs::Symbol),
        "Wingdings" => Some(Signs::Wingdings),
        _ => None,
    }
}
/// Знак шрифта-значка → такой же знак Unicode: его нарисует любой шрифт. Чего в таблице нет, остаётся как было.
///
/// Word записывает такие знаки двумя способами: байтом 0x20–0xFF или тем же байтом в «частной» области Unicode, U+F020–U+F0FF.
pub fn sign(kind: Signs, sign: char) -> char {
    const CAPITAL: [char; 26] = ['Α', 'Β', 'Χ', 'Δ', 'Ε', 'Φ', 'Γ', 'Η', 'Ι', 'ϑ', 'Κ', 'Λ', 'Μ', 'Ν', 'Ο', 'Π', 'Θ', 'Ρ', 'Σ', 'Τ', 'Υ', 'ς', 'Ω', 'Ξ', 'Ψ', 'Ζ'];
    const SMALL: [char; 26] = ['α', 'β', 'χ', 'δ', 'ε', 'φ', 'γ', 'η', 'ι', 'ϕ', 'κ', 'λ', 'μ', 'ν', 'ο', 'π', 'θ', 'ρ', 'σ', 'τ', 'υ', 'ϖ', 'ω', 'ξ', 'ψ', 'ζ'];
    let code = match u32::from(sign) {
        code @ 0x20..=0xFF => code,
        code @ 0xF020..=0xF0FF => code - 0xF000,
        _ => return sign,
    };
    match (kind, code) {
        (Signs::Symbol, 0x41..=0x5A) => CAPITAL[code as usize - 0x41],
        (Signs::Symbol, 0x61..=0x7A) => SMALL[code as usize - 0x61],
        (Signs::Symbol, 0x20..=0x3F | 0x5B | 0x5D | 0x7B..=0x7D) => code as u8 as char,
        (Signs::Symbol, _) => match code {
            0xA3 => '≤',
            0xA5 => '∞',
            0xAB => '↔',
            0xAC => '←',
            0xAD => '↑',
            0xAE => '→',
            0xAF => '↓',
            0xB0 => '°',
            0xB1 => '±',
            0xB3 => '≥',
            0xB4 => '×',
            0xB6 => '∂',
            0xB7 => '•',
            0xB8 => '÷',
            0xB9 => '≠',
            0xBB => '≈',
            0xC6 => '∅',
            0xCE => '∈',
            0xD0 => '∠',
            0xD5 => '∏',
            0xD6 => '√',
            0xD7 => '⋅',
            0xE5 => '∑',
            0xF2 => '∫',
            _ => sign,
        },
        (Signs::Wingdings, _) => match code {
            0x20 => ' ',
            0x6C => '●',
            0x6E => '■',
            0x6F | 0xA8 => '□',
            0x71 | 0x72 => '❑',
            0x75 | 0x76 => '◆',
            0x77 => '◆',
            0x9F => '•',
            0xA7 => '▪',
            0xD8 => '➢',
            0xE0 => '→',
            0xFB => '✗',
            0xFC => '✓',
            _ => sign,
        },
    }
}
/// Знак из «частной» области, про шрифт которого ничего не известно: у маркеров списков так бывает часто.
pub fn bullet(one: char) -> char {
    match one {
        '\u{F0B7}' | '\u{B7}' => '•',
        '\u{F0A7}' => '▪',
        '\u{F0D8}' => '➢',
        '\u{F0FC}' => '✓',
        '\u{F06F}' | 'o' => '◦',
        '\u{F076}' => '◆',
        '\u{F020}'..='\u{F0FF}' => '•',
        _ => one,
    }
}

/// Стиль абзаца по его имени в файле. Word пишет встроенные имена по-английски на любом языке, LibreOffice — почти так же.
pub fn style(name: &str) -> u8 {
    let name = name.trim().trim_end_matches(';').to_lowercase();
    match name.as_str() {
        "heading 1" | "heading1" | "заголовок 1" => doc::HEADING1,
        "heading 2" | "heading2" | "заголовок 2" => doc::HEADING2,
        "heading 3" | "heading3" | "заголовок 3" => doc::HEADING3,
        "title" | "название" => doc::TITLE,
        "quote" | "quotations" | "block text" | "цитата 2" => doc::QUOTE,
        "html preformatted" | "preformatted text" | "plain text" => doc::CODE,
        _ => doc::NORMAL,
    }
}
/// Имя стиля для файла: то, которое Word считает своим.
pub fn style_name(named: u8) -> &'static str {
    match named {
        doc::HEADING1 => "heading 1",
        doc::HEADING2 => "heading 2",
        doc::HEADING3 => "heading 3",
        doc::TITLE => "Title",
        doc::QUOTE => "Quote",
        doc::CODE => "HTML Preformatted",
        _ => "Normal",
    }
}

/// Чем записана картинка.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Png,
    Jpeg,
    Gif,
    Bmp,
    /// Рисунки-чертежи старой Windows: на экран программа их не выводит, но в файле сохраняет.
    Wmf,
    Emf,
    Other,
}
impl Kind {
    pub fn of(data: &[u8]) -> Kind {
        match data {
            [0x89, b'P', b'N', b'G', ..] => Kind::Png,
            [0xFF, 0xD8, 0xFF, ..] => Kind::Jpeg,
            [b'G', b'I', b'F', b'8', ..] => Kind::Gif,
            [b'B', b'M', ..] => Kind::Bmp,
            [0xD7, 0xCD, 0xC6, 0x9A, ..] | [1 | 2, 0, 9, 0, ..] => Kind::Wmf,
            [1, 0, 0, 0, ..] if data.get(40..44) == Some(b" EMF") => Kind::Emf,
            _ => Kind::Other,
        }
    }
    /// Расширение файла.
    pub fn tail(self) -> &'static str {
        match self {
            Kind::Png => "png",
            Kind::Jpeg => "jpeg",
            Kind::Gif => "gif",
            Kind::Bmp => "bmp",
            Kind::Wmf => "wmf",
            Kind::Emf => "emf",
            Kind::Other => "bin",
        }
    }
}
/// Ширина и высота картинки в точках — из начала её файла.
pub fn dots(data: &[u8]) -> Option<(u32, u32)> {
    let big = |at: usize| Some(u32::from(u16::from_be_bytes([*data.get(at)?, *data.get(at + 1)?])));
    let little = |at: usize| Some(u32::from(u16::from_le_bytes([*data.get(at)?, *data.get(at + 1)?])));
    let size = match Kind::of(data) {
        Kind::Png => (big(16)? << 16 | big(18)?, big(20)? << 16 | big(22)?),
        Kind::Gif => (little(6)?, little(8)?),
        Kind::Bmp => (little(18)? | little(20)? << 16, (little(22)? | little(24)? << 16).cast_signed().unsigned_abs()),
        Kind::Jpeg => {
            // Файл — цепочка отрезков: знак FF, вид отрезка, его длина. Размеры лежат в отрезке SOF.
            let mut at = 2;
            loop {
                let (mark, kind) = (*data.get(at)?, *data.get(at + 1)?);
                if mark != 0xFF {
                    return None;
                }
                if matches!(kind, 0xC0..=0xCF) && !matches!(kind, 0xC4 | 0xC8 | 0xCC) {
                    break (big(at + 7)?, big(at + 5)?);
                }
                at += if matches!(kind, 0xFF) { 1 } else { 2 + (big(at + 2)?.max(2) as usize) };
            }
        }
        _ => return None,
    };
    (size.0 > 0 && size.1 > 0 && size.0 < 65_536 && size.1 < 65_536).then_some(size)
}
/// Заголовок, с которым чертёж WMF живёт в отдельном файле и в DOCX: знак, размер листа и сумма. В RTF его не пишут — размер там
/// назван словами `\\picwgoal` и `\\pichgoal`, и чертёж с заголовком Word молча пропускает.
pub const WMF_HEAD: usize = 22;
pub fn wmf_head(width: u32, height: u32) -> [u8; WMF_HEAD] {
    let mut words = [0xCDD7, 0x9AC6, 0, 0, 0, width.min(32_767) as u16, height.min(32_767) as u16, 1440, 0, 0, 0];
    words[10] = words[..10].iter().fold(0, |sum, word| sum ^ word);
    let mut out = [0; WMF_HEAD];
    out.chunks_exact_mut(2).zip(words).for_each(|(to, word)| to.copy_from_slice(&word.to_le_bytes()));
    out
}
/// Размер картинки на листе не бывает нулевым и больше 22 дюймов: столько разрешает Word.
pub fn side(twips: i64) -> u32 {
    twips.clamp(15, 31_680) as u32
}

/// Видимые слова поля `MACROBUTTON Имя слова`: так в шаблонах писем записано «впишите имя». Отдельного результата у него нет.
pub fn button(field: &str) -> Option<&str> {
    let rest = field.trim_start();
    let rest = rest.get(..11).filter(|head| head.eq_ignore_ascii_case("MACROBUTTON")).map(|_| rest[11..].trim_start())?;
    rest.split_once(' ').map(|(_, words)| words.trim()).filter(|words| !words.is_empty())
}
/// Поле, которое программа считает сама.
pub fn count(command: &str) -> Option<Object> {
    let mut words = command.split_whitespace();
    let field = match words.next()?.to_ascii_uppercase().as_str() {
        "PAGE" => Object::Page,
        "NUMPAGES" | "SECTIONPAGES" => Object::Pages,
        _ => return None,
    };
    Some(field)
}
/// Номер страницы записан не простыми цифрами: римскими, буквами.
pub fn odd_count(command: &str) -> bool {
    let command = command.to_ascii_lowercase();
    ["roman", "alphabetic", "cardtext", "ordinal"].iter().any(|kind| command.contains(kind))
}
/// Адрес из поля Word: `HYPERLINK "https://…" \l "место"`. `None` — поле не ссылка.
pub fn address(field: &str) -> Option<String> {
    let rest = field.trim_start();
    let rest = rest.get(..9).filter(|head| head.eq_ignore_ascii_case("HYPERLINK")).map(|_| &rest[9..])?;
    let (mut out, mut place, mut next, mut rest) = (String::new(), String::new(), 'a', rest.trim_start());
    while !rest.is_empty() {
        if let Some(tail) = rest.strip_prefix('\\') {
            // Ключ: \l — дальше место внутри документа, \o — подсказка, \t — окно; остальные без слов.
            next = tail.chars().next().unwrap_or(' ');
            rest = tail.get(next.len_utf8()..).unwrap_or("").trim_start();
            continue;
        }
        let (word, tail) = match rest.strip_prefix('"') {
            Some(open) => open.split_once('"').unwrap_or((open, "")),
            None => rest.split_once(' ').unwrap_or((rest, "")),
        };
        match next {
            'a' => out.push_str(word),
            'l' => place.push_str(word),
            _ => {}
        }
        next = ' ';
        rest = tail.trim_start();
    }
    if !place.is_empty() {
        out.push('#');
        out.push_str(&place);
    }
    Some(out)
}

#[cfg(any(test, feature = "told"))]
pub use retell::told;
/// Пересказ документа: нужен проверкам и щупу, в программу не входит.
#[cfg(any(test, feature = "told"))]
mod retell {
    use crate::doc::{Doc, Object};
    use alloc::{format, string::String, vec, vec::Vec};

    /// Документ словами, без номеров: номера мест и вложений у двух одинаковых документов бывают разные, а смысл один.
    pub fn told(doc: &Doc) -> String {
        fn look(doc: &Doc, style: u16) -> String {
            let look = doc.chars.get(style);
            let link = usize::from(look.link).checked_sub(1).map_or("", |at| &doc.links[at]);
            let talks: Vec<&str> = doc.talk(look.talk).iter().map(|at| doc.remarks[usize::from(*at)].text.as_str()).collect();
            format!("{}/{}/{}/{:X}/{:X}/{link}/{talks:?}", doc.fonts[usize::from(look.font)], look.size, look.marks, look.color, look.back)
        }
        fn story(doc: &Doc, first: usize, last: usize, home: u32, out: &mut Vec<String>, deep: usize) {
            let pad = "  ".repeat(deep);
            let mut para = first;
            while para <= last {
                let it = &doc.paras[para];
                if it.home != home {
                    let cell = doc.chain(it.home).find(|one| doc.above(*one) == Some(home)).expect("чужой абзац");
                    let (number, ..) = doc.seat(cell).expect("ячейка без таблицы");
                    let grid = &doc.grids[number];
                    out.push(format!("{pad}таблица {:?} {} {:?}", grid.columns, grid.left, grid.align));
                    for row in &grid.rows {
                        out.push(format!("{pad}ряд {} {} {} {}", row.high, row.head, row.whole, row.skip));
                        for cell in &row.cells {
                            out.push(format!("{pad}ячейка {} {} {:X} {:?} {:?} {:?}", cell.home > 0, cell.wide, cell.fill, cell.edges, cell.pad, cell.stand));
                            if let Some((first, last)) = doc.paras_of(cell.home).filter(|_| cell.home > 0) {
                                story(doc, first, last, cell.home, out, deep + 1);
                                para = last + 1;
                            }
                        }
                    }
                    continue;
                }
                let (mut line, mut from) = (format!("{pad}{:?} [{}]", doc.shapes.get(it.shape), look(doc, it.mark).rsplit_once('/').unwrap().0), 0);
                let mut inner = Vec::new();
                for run in doc.runs(para).iter() {
                    let end = from + run.len as usize;
                    line += &format!(" «{}»{}", &doc.text(para)[from..end], look(doc, run.style));
                    from = end;
                    let Some(object) = usize::from(run.object).checked_sub(1).map(|at| &doc.objects[at]) else { continue };
                    let home = match object {
                        Object::Note { home, end, mute } => {
                            inner.push(format!("{pad}сноска {end} {mute}"));
                            *home
                        }
                        Object::Frame(frame) => {
                            inner.push(format!("{pad}{:?}", crate::doc::Frame { home: 0, tall: 0, ..(**frame).clone() }));
                            frame.home
                        }
                        Object::Number { .. } => {
                            inner.push(format!("{pad}номер"));
                            continue;
                        }
                        other => {
                            inner.push(format!("{pad}{other:?}"));
                            continue;
                        }
                    };
                    let (first, last) = doc.paras_of(home).expect("место пустое");
                    story(doc, first, last, home, &mut inner, deep + 1);
                }
                out.push(line);
                out.append(&mut inner);
                para += 1;
            }
        }
        let mut out = vec![format!("{:?} {} {} {} {:?}", doc.page, doc.first_page, doc.heads.first, doc.heads.even, doc.note_counts)];
        story(doc, 0, doc.body() - 1, 0, &mut out, 0);
        for (at, home) in doc.heads.homes.iter().enumerate().filter(|(_, home)| **home != 0) {
            out.push(format!("колонтитул {at}"));
            let (first, last) = doc.paras_of(*home).expect("колонтитул пустой");
            story(doc, first, last, *home, &mut out, 1);
        }
        let used: Vec<&crate::doc::Remark> = (0..doc.remarks.len()).filter(|at| (0..doc.paras.len()).any(|para| doc.runs(para).iter().any(|run| doc.talk(doc.chars.get(run.style).talk).contains(&(*at as u16))))).map(|at| &doc.remarks[at]).collect();
        out.push(format!("{used:?}"));
        out.join("\n")
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::doc::{Align, BOLD, CharStyle, HEADING1, ITALIC, List, ParaStyle, Pos, STRIKE, SUB};

    /// Документ, в котором есть всё, что умеет программа: им проверяются оба формата.
    pub fn sample() -> Doc {
        let mut doc = Doc::from_plain("Заголовок: «Ладога» {№ 1}\nПривет, <мир> & \"все\"! çа 中 😀\tхвост\u{2028}строка\n\nпункт\nвложенный\nконец\u{2011}так\u{AD}то  \n".into());
        let georgia = doc.font("Georgia");
        let all = |para: usize, at: usize| (Pos { para, at: 0 }, Pos { para, at });
        let (from, to) = all(0, 18);
        doc.restyle(from, to, |look| CharStyle { font: georgia, size: 37, marks: BOLD | ITALIC, color: 0x123456, back: 0xFFE33D, ..look });
        let link = doc.link("https://zx-evolution.com/ru?a=1&b={2}");
        let (from, to) = all(1, 12);
        doc.restyle(from, to, |look| CharStyle { link, ..look });
        let (from, to) = all(4, 6);
        doc.restyle(from, to, |look| CharStyle { marks: STRIKE | SUB, ..look });
        doc.reshape(0, 0, |shape| ParaStyle { align: Align::Center, named: HEADING1, keep_next: true, before: 240, after: 120, line: 115, ..shape });
        doc.reshape(5, 5, |shape| ParaStyle { align: Align::Justify, page_before: true, line: -360, right: 300, ..shape });
        doc.lists.push(List::numbers());
        doc.reshape(3, 4, |shape| ParaStyle { list: 1, left: 720, first: -360, ..shape });
        doc.reshape(4, 4, |shape| ParaStyle { level: 1, left: 1440, ..shape });
        doc.page.left = 1000;
        // Картинка — отдельным абзацем в конце: собираем её строителем и вставляем как кусок.
        let mut build = crate::doc::Builder::new();
        build.object(Object::Picture { data: vec![0x89, b'P', b'N', b'G', 13, 10, 26, 10, 1, 2, 3].into(), width: 1500, height: 750, float: None }, CharStyle::PLAIN);
        build.end(CharStyle::PLAIN, ParaStyle::PLAIN);
        let one = build.finish("Liberation Serif");
        let end = doc.end();
        doc.paste(end, one.copy(Pos::default(), one.end()));
        doc.objects = one.objects; // номера вложений и оформлений у двух документов совпали: и там и тут они первые
        doc
    }
    pub fn same(it: &Opened, doc: &Doc) {
        assert_eq!((it.lost, it.doc.to_plain(), it.doc.page), (Lost::default(), doc.to_plain(), doc.page));
        assert_eq!((&it.doc.fonts, &it.doc.links, &it.doc.lists, &it.doc.objects), (&doc.fonts, &doc.links, &doc.lists, &doc.objects));
        for para in 0..doc.paras.len() {
            assert_eq!(it.doc.shapes.get(it.doc.paras[para].shape), doc.shapes.get(doc.paras[para].shape), "абзац {para}");
            let looks = |doc: &Doc| doc.runs(para).iter().map(|run| (run.len, run.object, doc.chars.get(run.style))).collect::<Vec<_>>();
            assert_eq!(looks(&it.doc), looks(doc), "абзац {para}");
        }
    }

    pub fn alike(one: &str, two: &str) {
        for (at, (one, two)) in one.lines().zip(two.lines()).enumerate() {
            assert_eq!(one, two, "строка {at}");
        }
        assert_eq!(one.lines().count(), two.lines().count());
    }
    /// Документ с таблицами, колонтитулами, сносками, примечаниями и надписями.
    pub fn rich_sample() -> Doc {
        use crate::doc::{Base, Float, Frame, Hold, Remark, Wrap};
        use crate::table::{Edge, Line, Stand};
        let mut doc = Doc::from_plain("Договор о поставке чая\nпосле таблицы".into());
        doc.fonts = vec!["Liberation Serif".into()];
        let at = |para: usize, at: usize| Pos { para, at };
        doc.add_table(at(1, 0), 4, 3, 9000);
        for (cell, text) in ["Чай", "Вес", "Цена", "Чёрный", "100", "200", "Зелёный", "50", "150", "Итого", "", "350"].into_iter().enumerate() {
            doc.insert(at(1 + cell, 0), text, 0, false);
        }
        doc.merge_cells(at(10, 0), at(11, 0)).expect("объединить вширь");
        doc.merge_cells(at(6, 0), at(9, 0)).expect("объединить вниз");
        doc.regrid(0, at(1, 0), |grid| {
            (grid.rows[0].head, grid.rows[1].whole, grid.rows[2].high) = (true, true, 600);
            (grid.left, grid.columns[1]) = (120, 2000);
            for cell in &mut grid.rows[0].cells {
                cell.fill = crate::table::HEAD_FILL;
                cell.edges[2] = Edge { line: Line::Double, wide: 12, color: 0x5544C5 };
            }
            for cell in &mut grid.rows[1].cells {
                cell.edges[0] = Edge { line: Line::Double, wide: 12, color: 0x5544C5 };
            }
            (grid.rows[1].cells[0].stand, grid.rows[1].cells[1].stand) = (Stand::Middle, Stand::Bottom);
            grid.rows[1].cells[1].pad = [20, 40, 60, 80];
        });
        // Таблица в ячейке: стоит в «Зелёном», второй ряд.
        let green = (0..doc.paras.len()).find(|para| doc.text(*para) == "Зелёный").unwrap();
        doc.add_table(at(green, 0), 1, 2, 2000);
        doc.insert(at(green, 0), "внутри", 0, false);
        let last = doc.body() - 1;
        let style = doc.style_at(at(0, 0));
        let note = doc.add_note(at(0, 14), false, style);
        doc.insert(note, "Чай китайский.", 0, false);
        let note = doc.add_note(at(last, "после".len()), true, style);
        doc.insert(note, "В конце.", 0, false);
        doc.add_remark(at(0, 0), at(0, 14), Remark { author: "Проверка & <co>".into(), date: "2026-12-30T10:00:00Z".into(), text: "Какой договор?\nУточнить".into() });
        let end = Pos { para: last, at: doc.text(last).len() };
        doc.add_remark(at(last, 0), end, Remark { author: "Второй".into(), date: "2026-12-30T11:00:00Z".into(), text: "Хорошо".into() });
        let hold = |base, shift, side| Hold { base, shift, side };
        let float = Float { across: hold(Base::Margin, 0, Some(1)), down: hold(Base::Text, 300, None), wrap: Wrap::Around, gaps: [20, 180, 40, 180] };
        let frame = Frame { home: 0, width: 3000, height: 1200, grows: true, pad: [72, 144, 72, 144], fill: 0xFFF1D9, edge: Edge { line: Line::Dashed, wide: 8, color: 0x3B3129 }, float: Some(float), tall: 0 };
        let inside = doc.add_frame(at(last, 0), frame, style);
        doc.insert(inside, "Надпись\nв две строки", 0, false);
        // Первая страница особая: на ней свои верх и низ, на остальных — общие.
        (doc.heads.first, doc.first_page) = (true, 5);
        for (page, foot, text) in [(1, false, "Верх"), (0, false, "Первая"), (1, true, "Лист "), (0, true, "Страница ")] {
            let inside = doc.add_head(page, foot, at(0, 0));
            let inside = doc.insert(inside, text, 0, false);
            if foot {
                let next = doc.add_field(inside, Object::Page, style);
                let next = doc.insert(next, " из ", 0, false);
                doc.add_field(next, Object::Pages, style);
            }
        }
        (doc.page.head, doc.page.foot) = (500, 600);
        doc
    }

    #[test]
    fn addresses() {
        assert_eq!(address(r#" HYPERLINK "https://zx-evolution.com/a b" "#).as_deref(), Some("https://zx-evolution.com/a b"));
        assert_eq!(address(r#"hyperlink "file.txt" \l "место" \o "подсказка""#).as_deref(), Some("file.txt#место"));
        assert_eq!(address(r#"HYPERLINK \l "глава""#).as_deref(), Some("#глава"));
        assert_eq!(address("HYPERLINK http://a.b").as_deref(), Some("http://a.b"));
        assert_eq!((button(" MACROBUTTON  None Впишите имя "), button("MACROBUTTON None"), button("PAGE")), (Some("Впишите имя"), None, None));
        assert_eq!(address("PAGE"), None);
        assert_eq!(address("Привет, это поле"), None);
        assert_eq!(address("HYPERLINK \"не закрыто").as_deref(), Some("не закрыто"));
    }
    #[test]
    fn names_and_pictures() {
        assert_eq!((family("Times New Roman CYR;"), family(" Arial "), family("Cyr")), ("Times New Roman", "Arial", "Cyr"));
        assert_eq!((sign(Signs::Symbol, 'a'), sign(Signs::Symbol, '\u{F0B7}'), sign(Signs::Wingdings, '\u{A7}'), sign(Signs::Symbol, 'Ж')), ('α', '•', '▪', 'Ж'));
        let png = [0x89, b'P', b'N', b'G', 13, 10, 26, 10, 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 1, 2, 0, 0, 0, 5];
        assert_eq!((Kind::of(&png), dots(&png)), (Kind::Png, Some((258, 5))));
        let jpeg = [0xFF, 0xD8, 0xFF, 0xE0, 0, 4, 1, 2, 0xFF, 0xC0, 0, 17, 8, 0, 100, 0, 200, 3];
        assert_eq!((Kind::of(&jpeg), dots(&jpeg)), (Kind::Jpeg, Some((200, 100))));
        for cut in 0..jpeg.len() - 1 {
            let _ = dots(&jpeg[..cut]); // обрезанный файл не роняет программу
        }
    }
    /// Не проверка, а помощник: пишет образец в папку `SAMPLE_OUT`, чтобы открыть его настоящим Word.
    #[test]
    #[ignore]
    fn sample_files() {
        let Ok(to) = std::env::var("SAMPLE_OUT") else { return };
        let doc = rich_sample();
        std::fs::write(std::format!("{to}/our_sample.docx"), crate::docx::write(&doc)).unwrap();
        std::fs::write(std::format!("{to}/our_sample.rtf"), crate::rtf::write(&doc)).unwrap();
    }
}
