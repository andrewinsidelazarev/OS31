//! DOCX: чтение и запись.
//!
//! КАК УСТРОЕН DOCX. Это архив ZIP. Текст лежит в `word/document.xml`: абзац `w:p`, в нём куски `w:r`, в куске буквы
//! `w:t`. Перед содержимым — свойства: у абзаца `w:pPr`, у куска `w:rPr`. Картинки лежат отдельными файлами, а в тексте
//! стоит номер связи; что за ним, сказано в `word/_rels/document.xml.rels`. Стили — в `styles.xml`, списки — в
//! `numbering.xml`, шрифты «по умолчанию для темы» — в `theme1.xml`.
//!
//! ОТКУДА БЕРЁТСЯ ВИД БУКВЫ. Слоями: сперва общие умолчания файла, поверх — стиль абзаца (а под ним стиль, на котором он
//! основан), поверх — стиль букв, и последним то, что сказано прямо у куска. Слой меняет только то, что в нём названо.
//! Поэтому стиль мы не «вычисляем», а храним его свойства текстом и накладываем слои по порядку одним и тем же кодом.
//!
//! ГДЕ ЧТО ЛЕЖИТ. Здесь — абзацы и буквы, в `docx/table.rs` — таблицы, в `docx/aside.rs` — колонтитулы, сноски и примечания, в
//! `docx/frame.rs` — рисунки и надписи, в `docx/write.rs` — запись.
use crate::doc::{self, AUTO, Align, Builder, CharStyle, Count, Doc, Level, List, Object, ParaStyle};
use crate::rich::{self, Kind, Lost, Opened, Signs, Trouble};
use crate::xml::{self, Attrs, Reader, Token, escape, local, plain};
use crate::zip::Zip;
use alloc::{borrow::Cow, format, string::String, vec::Vec};

mod aside;
mod frame;
mod table;
mod write;
pub use write::write;

/// Больше этого ни один файл внутри документа не распаковываем: 24 МБ текста — это «Война и мир» шесть раз.
const BIG: usize = 24 << 20;
/// Единиц EMU в твипе: в них DOCX меряет картинки.
const EMU: i64 = 635;
const FAR: i64 = 31_680;

/// Похоже ли это на DOCX: архив ZIP. Есть ли внутри документ, скажет `read`.
pub fn is(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PK\x03\x04")
}
/// Старый «составной файл» Microsoft: в нём лежат и DOC, и DOCX, закрытый паролем.
pub fn is_compound(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1])
}

/// Старый ли это документ Word, до 2007 года: имя «WordDocument» записано в его оглавлении двухбайтными буквами.
pub fn is_old(bytes: &[u8]) -> bool {
    const NAME: &[u8] = b"W\0o\0r\0d\0D\0o\0c\0u\0m\0e\0n\0t\0";
    is_compound(bytes) && bytes.windows(NAME.len()).any(|part| part == NAME)
}
/// Сколько памяти займёт документ, пока его читают: всё, что лежит в архиве, в распакованном виде, и собранный из этого текст.
pub fn room(bytes: &[u8]) -> usize {
    Zip::open(bytes).map_or(0, |zip| zip.whole().saturating_mul(2))
}

struct Link {
    id: String,
    target: String,
    outside: bool,
}
/// Стиль: его свойства текстом и на каком стиле он основан.
struct Style<'a> {
    id: &'a str,
    base: &'a str,
    named: u8,
    shape: &'a str,
    look: &'a str,
    /// Стиль целиком: у таблиц в нём ещё рамки, поля и виды строк.
    inner: &'a str,
}
/// Ступень списка: сама ступень, её отступы текстом и стиль абзаца, к которому она привязана.
struct Step<'a> {
    level: Level,
    shape: &'a str,
    style: &'a str,
}
struct Known<'a> {
    id: i64,
    steps: Vec<Step<'a>>,
}
/// Строка `w:num`: номер, который стоит у абзаца → список. `starts` — свои начала счёта.
struct Number {
    id: i64,
    list: i64,
    starts: Vec<(usize, u32)>,
}
/// Поле: `begin` — идёт команда, `separate` — идёт то, что видно, `end` — кончилось.
struct Field {
    command: String,
    seen: bool,
    link: u16,
    /// Номер страницы: его программа ставит сама, а то, что записано в файле, пропускает.
    counted: bool,
}
/// Вид того, что сейчас читается: оформление буквы и то, чего в `CharStyle` нет.
#[derive(Clone, Copy)]
struct Look {
    style: CharStyle,
    hidden: bool,
    signs: Option<Signs>,
}
#[derive(Clone, Copy)]
struct Shape<'a> {
    style: ParaStyle,
    /// Номер списка из файла; 0 — без списка.
    number: i64,
    /// Имя стиля и «без просвета между соседями того же стиля».
    name: &'a str,
    close: bool,
}

struct Book<'a> {
    zip: &'a Zip<'a>,
    build: Builder,
    links: Vec<Link>,
    folder: String,
    major: String,
    minor: String,
    styles: Vec<Style<'a>>,
    /// Стиль абзаца, у которого стиль не назван; и такой же у таблиц.
    usual: &'a str,
    usual_table: &'a str,
    all_shape: &'a str,
    all_look: &'a str,
    known: Vec<Known<'a>>,
    numbers: Vec<Number>,
    used: Vec<(i64, u16)>,
    /// Прочитанные картинки: файл — содержимое. Одна и та же картинка в тексте встречается часто.
    fields: Vec<Field>,
    break_page: bool,
    /// В этом абзаце был разрыв страницы, и после него ничего ещё не встретилось.
    torn: bool,
    /// Сколько отдельных текстов — сносок, надписей — открыто друг в друге.
    deep: u32,
    /// Прошлый абзац: стиль и «без просвета».
    before: (String, bool),
    page_known: bool,
    /// Для каждого раздела, который ещё впереди: начинается ли он с нового листа.
    sections: Vec<bool>,
    /// Лист первого раздела: от его краёв отсчитано всё, что лежит поверх текста.
    page: doc::Page,
    /// Ширина колонки, в которую сейчас идёт текст, твипы: от неё считаются ширины «в процентах».
    room: u32,
    /// Что даёт абзацам стиль таблицы, в ячейке которой мы стоим.
    under: table::Under<'a>,
    /// Цвета темы: «основной 1» и другие.
    colors: Vec<(String, u32)>,
    /// Документ нового Word, с 2013 года: он иначе ставит таблицы.
    modern: bool,
    /// Файлы, которые лежат рядом с главным: колонтитулы, сноски, примечания.
    extra: &'a [aside::Extra],
    /// Тексты сносок по номерам: сначала те, что внизу страницы, потом те, что в конце документа.
    notes: [Vec<(i64, &'a str)>; 2],
    /// Место сноски, которая сейчас читается; 0 — читается не сноска.
    note_home: u32,
    heads_known: bool,
    heads_text: [String; 6],
    /// Номера примечаний в файле — по порядку `Doc::remarks`. Какие сейчас открыты и какие уже достались каким-то словам.
    remarks: Vec<i64>,
    talks: Vec<u16>,
    said: Vec<u16>,
    /// Примечание, которое ждёт первых слов.
    lone: Option<u16>,
    lost: Lost,
}

pub fn read(bytes: &[u8]) -> Result<Opened, Trouble> {
    if is_compound(bytes) {
        // Имя «EncryptedPackage» записано в оглавлении такого файла двухбайтными буквами.
        const NAME: &[u8] = b"E\0n\0c\0r\0y\0p\0t\0e\0d\0P\0a\0c\0k\0a\0g\0e\0";
        return Err(if bytes.windows(NAME.len()).any(|part| part == NAME) { Trouble::Locked } else { Trouble::Alien });
    }
    if !is(bytes) {
        return Err(Trouble::Alien);
    }
    let zip = Zip::open(bytes).ok_or(Trouble::Broken)?;
    let text = |name: &str| zip.file(name, BIG).map(xml::decode);
    // Где в архиве главный файл, сказано в связях самого архива.
    let main: String = text("_rels/.rels")
        .and_then(|rels| links(&rels, "officeDocument").into_iter().next())
        .map_or("word/document.xml".into(), |link| link.target.trim_start_matches('/').into());
    if !zip.names().any(|name| name.eq_ignore_ascii_case(&main)) {
        return Err(Trouble::Alien); // архив, но не документ: электронная таблица или просто ZIP
    }
    let body = text(&main).ok_or(Trouble::Broken)?;
    let (folder, file) = main.rsplit_once('/').unwrap_or(("", &main));
    let folder = if folder.is_empty() { String::new() } else { format!("{folder}/") };
    let rels = text(&format!("{folder}_rels/{file}.rels")).unwrap_or_default();
    let other = |kind: &str| links(&rels, kind).into_iter().next().and_then(|link| text(&place(&folder, &link.target))).unwrap_or_default();
    let (theme, styles, numbering, settings) = (other("theme"), other("styles"), other("numbering"), other("settings"));
    let extra: Vec<aside::Extra> = aside::KINDS
        .into_iter()
        .flat_map(|kind| links(&rels, kind).into_iter().map(move |link| (kind, link)))
        .filter_map(|(kind, link)| {
            let name = place(&folder, &link.target);
            let (folder, file) = name.rsplit_once('/').unwrap_or(("", &name));
            Some(aside::Extra { id: link.id, kind, text: text(&name)?, rels: text(&format!("{folder}/_rels/{file}.rels")).unwrap_or_default() })
        })
        .collect();
    let ahead = sections(&body);
    let page = ahead.first().map_or(doc::Page::A4, |(_, inner)| sheet(inner));
    let mut it = Book {
        zip: &zip,
        build: Builder::new(),
        links: links(&rels, ""),
        folder,
        major: String::new(),
        minor: String::new(),
        styles: Vec::new(),
        usual: "",
        usual_table: "",
        all_shape: "",
        all_look: "",
        known: Vec::new(),
        numbers: Vec::new(),
        used: Vec::new(),
        fields: Vec::new(),
        break_page: false,
        torn: false,
        deep: 0,
        before: (String::new(), false),
        page_known: false,
        sections: ahead.iter().map(|(fresh, _)| *fresh).collect(),
        page,
        room: page.width.saturating_sub(page.left + page.right).max(300),
        under: table::Under::default(),
        colors: Vec::new(),
        modern: false,
        extra: &extra,
        notes: [Vec::new(), Vec::new()],
        note_home: 0,
        heads_known: false,
        heads_text: Default::default(),
        remarks: Vec::new(),
        talks: Vec::new(),
        said: Vec::new(),
        lone: None,
        lost: Lost::default(),
    };
    it.settings(&settings);
    it.gather_notes();
    it.theme(&theme);
    it.styles(&styles);
    it.numbering(&numbering);
    let mut reader = Reader::new(&body);
    let mut found = false;
    while let Some(token) = reader.next() {
        if matches!(token, Token::Open { name, alone: false, .. } if local(name) == "body") {
            found = true;
            it.blocks(&mut reader, 0);
        }
    }
    if !found {
        return Err(Trouble::Broken);
    }
    if !reader.done() {
        it.lost.add(Lost::TAIL);
    }
    if !it.build.is_empty() {
        let (look, shape) = (it.plain_look(), it.plain_shape());
        it.end_para(look, shape);
    }
    // Примечание, которому не досталось ни слова, показать негде.
    if it.said.len() < it.remarks.len() {
        it.lost.add(Lost::COMMENTS);
    }
    Ok(Opened { doc: it.build.finish("Times New Roman"), lost: it.lost })
}

/// Связи вида `kind` (пусто — все).
fn links(rels: &str, kind: &str) -> Vec<Link> {
    Reader::new(rels)
        .filter_map(|token| match token {
            Token::Open { name, attrs, .. } if local(name) == "Relationship" => {
                let end = attrs.raw("Type")?.rsplit('/').next()?;
                (kind.is_empty() || end == kind)
                    .then(|| Some(Link { id: attrs.get("Id")?.into(), target: attrs.get("Target")?.into(), outside: attrs.raw("TargetMode") == Some("External") }))?
            }
            _ => None,
        })
        .collect()
}
/// Имя файла в архиве по связи: `media/image1.png` лежит рядом с документом, `/word/…` — от корня архива.
fn place(folder: &str, target: &str) -> String {
    if let Some(whole) = target.strip_prefix('/') {
        return whole.into();
    }
    let (mut folder, mut target) = (folder.trim_end_matches('/'), target);
    while let Some(up) = target.strip_prefix("../") {
        (folder, target) = (folder.rsplit_once('/').map_or("", |(above, _)| above), up);
    }
    if folder.is_empty() { target.into() } else { format!("{folder}/{target}") }
}
/// Включено ли свойство: `<w:b/>` — да, `<w:b w:val="0"/>` — нет.
fn on(attrs: Attrs) -> bool {
    !matches!(attrs.raw("val"), Some("0" | "false" | "off" | "none"))
}
fn color(text: Option<&str>) -> u32 {
    text.filter(|text| text.len() == 6).and_then(|text| u32::from_str_radix(text, 16).ok()).unwrap_or(AUTO)
}
/// Шестнадцать цветов маркера Word.
const MARKERS: [(&str, u32); 16] = [
    ("yellow", 0xFF_FF00), ("green", 0x00_FF00), ("cyan", 0x00_FFFF), ("magenta", 0xFF_00FF), ("blue", 0x00_00FF), ("red", 0xFF_0000), ("darkBlue", 0x00_0080), ("darkCyan", 0x00_8080),
    ("darkGreen", 0x00_8000), ("darkMagenta", 0x80_0080), ("darkRed", 0x80_0000), ("darkYellow", 0x80_8000), ("darkGray", 0x80_8080), ("lightGray", 0xC0_C0C0), ("black", 0), ("white", 0xFF_FFFF),
];
const COUNTS: [(&str, Count); 9] = [
    ("decimal", Count::Decimal), ("bullet", Count::Bullet), ("lowerLetter", Count::Letter), ("upperLetter", Count::Capital), ("lowerRoman", Count::Roman), ("upperRoman", Count::RomanCapital),
    ("russianLower", Count::Russian), ("russianUpper", Count::RussianCapital), ("none", Count::Nothing),
];

impl<'a> Book<'a> {
    // ---- Стили, списки, тема ----

    fn theme(&mut self, theme: &str) {
        let mut major = false;
        const COLORS: [&str; 12] = ["dk1", "lt1", "dk2", "lt2", "accent1", "accent2", "accent3", "accent4", "accent5", "accent6", "hlink", "folHlink"];
        let mut current = "";
        for token in Reader::new(theme) {
            if let Token::Open { name, attrs, .. } = token {
                match local(name) {
                    name if COLORS.contains(&name) => current = name,
                    kind @ ("srgbClr" | "sysClr") if !current.is_empty() => {
                        let value = color(attrs.raw(if kind == "sysClr" { "lastClr" } else { "val" }));
                        self.colors.push((core::mem::take(&mut current).into(), value));
                    }
                    "majorFont" => major = true,
                    "minorFont" => major = false,
                    "latin" => {
                        let name = attrs.get("typeface").unwrap_or_default();
                        let to = if major { &mut self.major } else { &mut self.minor };
                        if to.is_empty() {
                            to.push_str(&name);
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    fn settings(&mut self, settings: &str) {
        let mut reader = Reader::new(settings);
        while let Some(token) = reader.next() {
            let Token::Open { name, attrs, alone } = token else { continue };
            match local(name) {
                "evenAndOddHeaders" => self.build.doc.heads.even = on(attrs),
                "compatSetting" if attrs.raw("name") == Some("compatibilityMode") => self.modern = attrs.number("val").unwrap_or(0) >= 15,
                kind @ ("footnotePr" | "endnotePr") if !alone => {
                    let inner = reader.inner();
                    if let Some(count) = find_count(inner) {
                        self.build.doc.note_counts[usize::from(kind == "endnotePr")] = count;
                    }
                }
                _ => {}
            }
        }
    }
    fn styles(&mut self, styles: &'a str) {
        let mut reader = Reader::new(styles);
        while let Some(token) = reader.next() {
            let Token::Open { name, attrs, alone: false } = token else { continue };
            match local(name) {
                "rPrDefault" => self.all_look = part(reader.inner(), "rPr"),
                "pPrDefault" => self.all_shape = part(reader.inner(), "pPr"),
                "style" => {
                    let inner = reader.inner();
                    let id = attrs.raw("styleId").unwrap_or("");
                    let mut style = Style { id, base: "", named: doc::NORMAL, shape: part(inner, "pPr"), look: part(inner, "rPr"), inner: "" };
                    for token in Reader::new(inner) {
                        match token {
                            Token::Open { name, attrs, .. } if local(name) == "basedOn" => style.base = attrs.raw("val").unwrap_or(""),
                            Token::Open { name, attrs, .. } if local(name) == "name" => style.named = rich::style(&attrs.get("val").unwrap_or_default()),
                            _ => {}
                        }
                    }
                    if attrs.raw("default").is_some_and(|value| value != "0" && value != "false") {
                        match attrs.raw("type") {
                            Some("paragraph") => self.usual = id,
                            Some("table") => self.usual_table = id,
                            _ => {}
                        }
                    }
                    style.inner = inner;
                    self.styles.push(style);
                }
                _ => {}
            }
        }
    }
    /// Стиль и все, на которых он основан, от самого нижнего. Круг из стилей («А на Б, Б на А») обрываем.
    fn chain(&self, id: &str) -> Vec<usize> {
        let mut out = Vec::new();
        let mut id = id;
        while let Some(at) = self.styles.iter().position(|style| style.id == id && !id.is_empty()).filter(|at| !out.contains(at)) {
            out.push(at);
            id = self.styles[at].base;
        }
        out.reverse();
        out
    }
    fn numbering(&mut self, numbering: &'a str) {
        let mut reader = Reader::new(numbering);
        while let Some(token) = reader.next() {
            let Token::Open { name, attrs, alone: false } = token else { continue };
            match local(name) {
                "abstractNum" => {
                    let mut known = Known { id: attrs.number("abstractNumId").unwrap_or(-1), steps: Vec::new() };
                    let mut inner = Reader::new(reader.inner());
                    while let Some(token) = inner.next() {
                        if matches!(token, Token::Open { name, alone: false, .. } if local(name) == "lvl") {
                            known.steps.push(step(inner.inner()));
                        }
                    }
                    known.steps.truncate(List::LEVELS);
                    self.known.push(known);
                }
                "num" => {
                    let mut number = Number { id: attrs.number("numId").unwrap_or(0), list: -1, starts: Vec::new() };
                    let mut level = 0;
                    for token in Reader::new(reader.inner()) {
                        let Token::Open { name, attrs, .. } = token else { continue };
                        match local(name) {
                            "abstractNumId" => number.list = attrs.number("val").unwrap_or(-1),
                            "lvlOverride" => level = attrs.number("ilvl").unwrap_or(0).clamp(0, 8) as usize,
                            "startOverride" => number.starts.push((level, attrs.number("val").unwrap_or(1).clamp(0, 1_000_000) as u32)),
                            _ => {}
                        }
                    }
                    self.numbers.push(number);
                }
                _ => {}
            }
        }
    }
    fn steps(&self, number: i64) -> &[Step<'a>] {
        let list = self.numbers.iter().find(|one| one.id == number).map_or(-1, |one| one.list);
        self.known.iter().find(|known| known.id == list).map_or(&[], |known| &known.steps)
    }
    /// Список с этим номером в документе; попадает туда, когда встретился в тексте.
    fn list(&mut self, number: i64) -> u16 {
        if let Some((_, list)) = self.used.iter().find(|(one, _)| *one == number) {
            return *list;
        }
        let Some(row) = self.numbers.iter().find(|one| one.id == number) else { return 0 };
        // Номера без своих начал счёта, ведущие к одному списку, считают вместе.
        let twin = row.starts.is_empty().then(|| {
            self.used.iter().find(|(one, _)| self.numbers.iter().any(|other| other.id == *one && other.list == row.list && other.starts.is_empty())).map(|(_, list)| *list)
        });
        let list = match twin.flatten() {
            Some(list) => list,
            None => {
                let mut levels: Vec<Level> = self.steps(number).iter().map(|step| step.level.clone()).collect();
                for (level, start) in &row.starts {
                    if let Some(level) = levels.get_mut(*level) {
                        level.start = *start;
                    }
                }
                let list = if levels.is_empty() { List::bullets() } else { List { levels } };
                self.build.doc.lists.push(list);
                self.build.doc.lists.len().min(65_000) as u16
            }
        };
        self.used.push((number, list));
        list
    }

    // ---- Слои оформления ----

    fn look(&mut self, look: &mut Look, layer: &str, deep: u32) {
        let (size, mut lift) = (look.style.size, 0);
        let mut reader = Reader::new(layer);
        while let Some(token) = reader.next() {
            let Token::Open { name, attrs, alone } = token else { continue };
            let mark = |look: &mut Look, bit: u8, on: bool| look.style.marks = if on { look.style.marks | bit } else { look.style.marks & !bit };
            match local(name) {
                "rStyle" if deep == 0 => {
                    for at in self.chain(attrs.raw("val").unwrap_or("")) {
                        self.look(look, self.styles[at].look, 1);
                    }
                }
                "rFonts" => {
                    // Кириллица и латиница записаны раздельно, но на деле всегда одним шрифтом.
                    let theme = attrs.raw("hAnsiTheme").or(attrs.raw("asciiTheme"));
                    let font: Option<Cow<str>> = match theme {
                        Some(theme) if theme.starts_with("major") => Some(Cow::Owned(self.major.clone())),
                        Some(_) => Some(Cow::Owned(self.minor.clone())),
                        None => attrs.get("hAnsi").or(attrs.get("ascii")),
                    };
                    if let Some(font) = font.filter(|font| !font.is_empty()) {
                        let font = rich::family(&font);
                        look.signs = rich::signs(font);
                        if look.signs.is_none() {
                            look.style.font = self.build.doc.font(font);
                        }
                    }
                }
                "b" => mark(look, doc::BOLD, on(attrs)),
                "i" => mark(look, doc::ITALIC, on(attrs)),
                "u" => mark(look, doc::UNDERLINE, on(attrs)),
                "strike" | "dstrike" => mark(look, doc::STRIKE, on(attrs)),
                "vertAlign" => {
                    mark(look, doc::SUPER | doc::SUB, false);
                    match attrs.raw("val") {
                        Some("superscript") => mark(look, doc::SUPER, true),
                        Some("subscript") => mark(look, doc::SUB, true),
                        _ => {}
                    }
                }
                "sz" => look.style.size = attrs.number("val").unwrap_or(24).clamp(2, 3276) as u16,
                "color" => look.style.color = color(attrs.raw("val")),
                "highlight" => look.style.back = MARKERS.iter().find(|(name, _)| Some(*name) == attrs.raw("val")).map_or(AUTO, |(_, color)| *color),
                "shd" => look.style.back = table::shade(attrs),
                "vanish" => look.hidden = on(attrs),
                "caps" | "smallCaps" | "outline" | "shadow" | "emboss" | "imprint" if on(attrs) => self.lost.add(Lost::TRIFLES),
                // Буква поднята или опущена на столько-то полупунктов: у нас это верхний или нижний знак.
                "position" => lift = attrs.number("val").unwrap_or(0),
                "spacing" | "w" if attrs.raw("val").is_some_and(|value| !matches!(value, "0" | "100")) => self.lost.add(Lost::TRIFLES),
                "ins" | "del" | "moveFrom" | "moveTo" => self.lost.add(Lost::CHANGES),
                // Здесь записано, как было до исправления: это не нынешний вид.
                "rPrChange" => {
                    self.lost.add(Lost::CHANGES);
                    if !alone {
                        reader.inner();
                    }
                }
                _ => {}
            }
        }
        if lift != 0 {
            look.style.marks = look.style.marks & !(doc::SUPER | doc::SUB) | if lift > 0 { doc::SUPER } else { doc::SUB };
            look.style.size = look.style.size.max(size); // мельче такой знак станет и сам
        }
    }
    fn shape(&mut self, shape: &mut Shape<'a>, layer: &'a str) {
        let mut reader = Reader::new(layer);
        while let Some(token) = reader.next() {
            let Token::Open { name, attrs, alone } = token else { continue };
            let far = |name: &str| attrs.number(name).map(|value| value.clamp(-FAR, FAR) as i32);
            match local(name) {
                "keepNext" => shape.style.keep_next = on(attrs),
                "pageBreakBefore" => shape.style.page_before = on(attrs),
                "contextualSpacing" => shape.close = on(attrs),
                "jc" => {
                    shape.style.align = match attrs.raw("val") {
                        Some("center") => Align::Center,
                        Some("right" | "end") => Align::Right,
                        Some("both" | "distribute" | "lowKashida" | "mediumKashida" | "highKashida" | "thaiDistribute") => Align::Justify,
                        _ => Align::Left,
                    }
                }
                "ind" => {
                    let it = &mut shape.style;
                    it.left = far("left").or(far("start")).unwrap_or(it.left);
                    it.right = far("right").or(far("end")).unwrap_or(it.right);
                    it.first = far("hanging").map(|value| -value).or(far("firstLine")).unwrap_or(it.first);
                }
                "spacing" => {
                    let it = &mut shape.style;
                    let auto = |name: &str| attrs.raw(name).is_some_and(|value| value != "0" && value != "false").then_some(280);
                    it.before = auto("beforeAutospacing").or(far("before")).unwrap_or(it.before).max(0);
                    it.after = auto("afterAutospacing").or(far("after")).unwrap_or(it.after).max(0);
                    if let Some(line) = far("line").filter(|line| *line != 0) {
                        it.line = match attrs.raw("lineRule") {
                            Some("exact") => -line.abs(),
                            // «Не меньше»: строка обычной высоты, пока буквы в неё помещаются.
                            Some("atLeast") if line <= 240 => 100,
                            _ => ((line.abs() * 100 + 120) / 240).max(1),
                        };
                    }
                }
                "numPr" if !alone => {
                    let (mut level, mut number) = (None, None);
                    for token in Reader::new(reader.inner()) {
                        match token {
                            Token::Open { name, attrs, .. } if local(name) == "ilvl" => level = attrs.number("val"),
                            Token::Open { name, attrs, .. } if local(name) == "numId" => number = attrs.number("val"),
                            _ => {}
                        }
                    }
                    shape.number = number.unwrap_or(shape.number);
                    // Ступень не названа — это та, что привязана к стилю абзаца.
                    let tied = self.steps(shape.number).iter().position(|step| !step.style.is_empty() && step.style == shape.name);
                    shape.style.level = level.map(|level| level.clamp(0, 8) as u8).or(tied.map(|at| at as u8)).unwrap_or(shape.style.level);
                    // Отступы ступени ложатся под то, что сказано дальше у самого абзаца.
                    let indents = self.steps(shape.number).get(usize::from(shape.style.level)).map_or("", |step| step.shape);
                    if shape.number > 0 {
                        self.shape(shape, part(indents, "pPr"));
                    } else {
                        (shape.style.left, shape.style.first) = (0, 0); // список снят, а с ним и его отступы
                    }
                }
                "pBdr" | "shd" | "framePr" => {
                    self.lost.add(Lost::TRIFLES);
                    if !alone {
                        reader.inner();
                    }
                }
                // «Позиция номера» (`num`) — не настоящая табуляция, а отступ списка; `clear` её снимает.
                "tabs" if !alone => {
                    let own = Reader::new(reader.inner()).any(|token| matches!(token, Token::Open { name, attrs, .. } if local(name) == "tab" && !matches!(attrs.raw("val"), Some("num" | "clear"))));
                    if own {
                        self.lost.add(Lost::TRIFLES);
                    }
                }
                "sectPr" | "pPrChange" | "rPr" if !alone => {
                    reader.inner();
                }
                _ => {}
            }
        }
    }
    fn plain_look(&mut self) -> Look {
        let mut look = Look { style: CharStyle { size: 20, ..CharStyle::PLAIN }, hidden: false, signs: None };
        self.look(&mut look, self.all_look, 0);
        look
    }
    fn plain_shape(&mut self) -> Shape<'a> {
        let mut shape = Shape { style: ParaStyle::PLAIN, number: 0, name: "", close: false };
        self.shape(&mut shape, self.all_shape);
        shape
    }

    // ---- Текст ----

    /// Абзацы, таблицы и обёртки вокруг них — до закрытия того, внутри чего мы стоим.
    fn blocks(&mut self, reader: &mut Reader<'a>, deep: u32) {
        while let Some(token) = reader.next() {
            match token {
                Token::Close(_) => return,
                Token::Open { name, alone, attrs } => match local(name) {
                    "p" if alone => {
                        let (look, shape) = self.para_look("");
                        self.end_para(look, shape);
                    }
                    "p" => self.para(reader),
                    "sectPr" if !alone => {
                        self.section(reader.inner());
                    }
                    // Таблица в таблице в таблице… Word держит до одиннадцати, и глубже текст читаем подряд.
                    "tbl" if !alone && deep < 20 => {
                        let inner = reader.inner();
                        self.table(inner, deep);
                    }
                    "tbl" | "tr" | "tc" if !alone && deep < 200 => {
                        self.lost.add(Lost::TABLES);
                        self.blocks(reader, deep + 1);
                    }
                    "commentRangeStart" | "commentRangeEnd" => {
                        self.remark(attrs, local(name) == "commentRangeStart");
                        if !alone {
                            reader.inner();
                        }
                    }
                    "sdt" | "sdtContent" | "customXml" | "ins" | "moveTo" if !alone && deep < 200 => {
                        if matches!(local(name), "ins" | "moveTo") {
                            self.lost.add(Lost::CHANGES);
                        }
                        self.blocks(reader, deep + 1);
                    }
                    "del" | "moveFrom" if !alone => {
                        self.lost.add(Lost::CHANGES);
                        reader.inner();
                    }
                    other => {
                        if other == "altChunk" {
                            self.lost.add(Lost::OBJECTS);
                        }
                        if !alone {
                            reader.inner();
                        }
                    }
                },
                Token::Text(_) => {}
            }
        }
    }
    /// Вид абзаца и букв в нём: умолчания, стиль, свои свойства.
    fn para_look(&mut self, own: &'a str) -> (Look, Shape<'a>) {
        let (mut look, mut shape) = (self.plain_look(), self.plain_shape());
        let id = Reader::new(own).find_map(|token| match token {
            Token::Open { name, attrs, .. } if local(name) == "pStyle" => attrs.raw("val"),
            _ => None,
        });
        // Стиля с таким именем нет — абзац обычный.
        shape.name = id.filter(|id| self.styles.iter().any(|style| style.id == *id)).unwrap_or(self.usual);
        // Стиль таблицы ложится под стиль абзаца.
        for at in 0..self.under.shape.len() {
            self.shape(&mut shape, self.under.shape[at]);
        }
        for at in 0..self.under.look.len() {
            self.look(&mut look, self.under.look[at], 0);
        }
        for at in self.chain(shape.name) {
            let Style { named, shape: own_shape, look: own_look, .. } = self.styles[at];
            if named != doc::NORMAL {
                shape.style.named = named;
            }
            self.shape(&mut shape, own_shape);
            self.look(&mut look, own_look, 0);
        }
        self.shape(&mut shape, own);
        (look, shape)
    }
    fn para(&mut self, reader: &mut Reader<'a>) {
        let (look, mut shape) = self.para_look("");
        let (mut base, mut mark, mut section) = (look, look, "");
        // Свойства, если они есть, стоят первыми; дальше — куски текста.
        while let Some(token) = reader.next() {
            match token {
                Token::Close(_) => break,
                Token::Open { name, alone: false, .. } if local(name) == "pPr" => {
                    let own = reader.inner();
                    (base, shape) = self.para_look(own);
                    mark = base;
                    self.look(&mut mark, part(own, "rPr"), 0);
                    section = part(own, "sectPr");
                }
                Token::Open { name, attrs, alone } => self.inline(reader, name, attrs, alone, base, 0, 0, &shape),
                Token::Text(_) => {}
            }
        }
        // Разрыв страницы стоял в конце абзаца. Знак абзаца остаётся на прежней странице, и пустой строки за ним нет.
        // Пустой абзац, который нужен файлу только для конца раздела, тоже не показываем: разделов у нас нет.
        let bare = core::mem::take(&mut self.torn) || !section.is_empty();
        if !bare || !self.build.is_empty() {
            self.end_para(mark, shape);
        }
        if !section.is_empty() {
            self.section(section);
        }
    }
    fn end_para(&mut self, mark: Look, shape: Shape<'a>) {
        let mut style = shape.style;
        if shape.number > 0 {
            style.list = self.list(shape.number);
        }
        style.page_before |= core::mem::take(&mut self.break_page);
        // «Без просвета между соседями того же стиля»: так Word ставит вплотную пункты списка.
        if shape.close && self.before.1 && self.before.0 == shape.name && self.build.ready() > 0 {
            style.before = 0;
            self.build.last_shape(|shape| ParaStyle { after: 0, ..shape });
        }
        self.before = (shape.name.into(), shape.close);
        self.build.end(CharStyle { link: 0, ..mark.style }, style);
    }
    /// Раздел: размер листа, поля, колонтитулы. Новый раздел начинается с нового листа, если не сказано иначе.
    fn section(&mut self, section: &str) {
        let page = sheet(section);
        self.heads(section);
        for token in Reader::new(section) {
            let Token::Open { name, attrs, .. } = token else { continue };
            match local(name) {
                "pgNumType" => {
                    if attrs.raw("fmt").is_some_and(|kind| !matches!(kind, "decimal" | "numberInDash")) {
                        self.lost.add(Lost::FIELDS); // номера страниц римскими цифрами
                    }
                    if let Some(first) = attrs.number("start").map(|first| first.clamp(0, 1_000_000) as u32) {
                        if !self.page_known {
                            self.build.doc.first_page = first;
                        } else {
                            self.lost.add(Lost::FIELDS); // счёт страниц начинался заново
                        }
                    }
                }
                "footnotePr" => self.lost.add(Lost::TRIFLES),
                "cols" if attrs.number("num").unwrap_or(1) > 1 => self.lost.add(Lost::COLUMNS),
                "pgBorders" => self.lost.add(Lost::TRIFLES),
                _ => {}
            }
        }
        // Лист в документе один: берём первый, а о других говорим.
        if !self.page_known {
            self.build.doc.page = page;
        } else if self.build.doc.page != page {
            self.lost.add(Lost::TRIFLES);
        }
        // Как начинается раздел, записано у него самого, а стоит эта запись в его конце: заглядываем вперёд.
        if !self.sections.is_empty() {
            self.sections.remove(0);
        }
        (self.page_known, self.break_page) = (true, self.sections.first().copied().unwrap_or(false));
    }
    fn number_link(&mut self, attrs: Attrs) -> u16 {
        let outside = attrs.raw("id").and_then(|id| self.links.iter().find(|link| link.id == id)).map(|link| link.target.clone());
        let place = attrs.get("anchor");
        if outside.is_none() && place.is_some() {
            self.lost.add(Lost::FIELDS); // ссылка внутрь документа: место, куда она вела, не хранится
        }
        match (outside, place) {
            (None, None) => 0,
            (address, place) => {
                let mut address = address.unwrap_or_default();
                if let Some(place) = place {
                    address.push('#');
                    address.push_str(&place);
                }
                self.build.doc.link(&address)
            }
        }
    }
    /// То, что стоит внутри абзаца: кусок текста, ссылка или обёртка.
    #[allow(clippy::too_many_arguments)]
    fn inline(&mut self, reader: &mut Reader<'a>, name: &str, attrs: Attrs<'a>, alone: bool, base: Look, link: u16, deep: u32, shape: &Shape<'a>) {
        let mut inside = link;
        match local(name) {
            "r" if !alone => return self.run(reader, base, link, shape),
            "hyperlink" => inside = self.number_link(attrs),
            "commentRangeStart" | "commentRangeEnd" => {
                self.remark(attrs, local(name) == "commentRangeStart");
                if !alone {
                    reader.inner();
                }
                return;
            }
            "fldSimple" => {
                let command = attrs.get("instr").unwrap_or_default();
                if let Some(field) = rich::count(&command) {
                    let mut look = base;
                    let first = part(if alone { "" } else { reader.inner() }, "r");
                    self.look(&mut look, part(first, "rPr"), 0);
                    look.style.link = link;
                    return self.page_field(field, &command, look.style);
                }
                match rich::address(&command) {
                    Some(address) => inside = self.build.doc.link(&address),
                    None => self.lost.add(Lost::FIELDS),
                }
            }
            "ins" | "moveTo" => self.lost.add(Lost::CHANGES),
            "smartTag" | "sdt" | "sdtContent" | "customXml" | "bdo" | "dir" => {}
            "del" | "moveFrom" => {
                self.lost.add(Lost::CHANGES);
                if !alone {
                    reader.inner();
                }
                return;
            }
            "oMath" | "oMathPara" if !alone => {
                // Формула: от неё остаются буквы и цифры в строку.
                self.lost.add(Lost::OBJECTS);
                let mut math = Reader::new(reader.inner());
                while let Some(token) = math.next() {
                    if matches!(token, Token::Open { name, alone: false, .. } if local(name) == "t") {
                        self.say(&plain(math.inner()), CharStyle { link, ..base.style });
                    }
                }
                return;
            }
            _ => {
                if !alone {
                    reader.inner();
                }
                return;
            }
        }
        if alone {
            return;
        }
        if deep > 100 {
            reader.inner();
            return;
        }
        while let Some(token) = reader.next() {
            match token {
                Token::Close(_) => return,
                Token::Open { name, attrs, alone } => self.inline(reader, name, attrs, alone, base, inside, deep + 1, shape),
                Token::Text(_) => {}
            }
        }
    }
    fn run(&mut self, reader: &mut Reader<'a>, base: Look, link: u16, shape: &Shape<'a>) {
        let mut look = base;
        look.style.link = if link > 0 { link } else { self.fields.last().map_or(0, |field| field.link) };
        while let Some(token) = reader.next() {
            // Содержимое забираем сразу: пустая пометка бывает записана и как `<w:tab/>`, и как `<w:tab></w:tab>`.
            let (name, attrs, inner) = match token {
                Token::Close(_) => return,
                Token::Open { name, attrs, alone } => (local(name), attrs, if alone { "" } else { reader.inner() }),
                Token::Text(_) => continue,
            };
            // Внутри команды поля букв документа нет.
            let command = self.fields.iter().any(|field| !field.seen || field.counted);
            let quiet = look.hidden || command;
            match name {
                "rPr" => {
                    let link = look.style.link;
                    self.look(&mut look, inner, 0);
                    look.style.link = link;
                    if look.hidden {
                        self.lost.add(Lost::HIDDEN);
                    }
                }
                "t" => {
                    let text = plain(inner);
                    if quiet {
                    } else if let Some(kind) = look.signs {
                        let text: String = text.chars().map(|sign| rich::sign(kind, sign)).collect();
                        self.say(&text, look.style);
                    } else {
                        self.say(&text, look.style);
                    }
                }
                "sym" if !quiet => {
                    let code = attrs.raw("char").and_then(|code| u32::from_str_radix(code, 16).ok()).and_then(char::from_u32);
                    let kind = attrs.raw("font").and_then(rich::signs);
                    if let Some(sign) = code {
                        let sign = kind.map_or_else(|| rich::bullet(sign), |kind| rich::sign(kind, sign));
                        self.say(sign.encode_utf8(&mut [0; 4]), look.style);
                    }
                }
                "tab" | "ptab" if !quiet => self.say("\t", look.style),
                "br" | "cr" if !quiet => match attrs.raw("type") {
                    Some("page") => {
                        if !self.build.is_empty() {
                            self.end_para(look, *shape);
                        }
                        (self.break_page, self.torn) = (true, true);
                    }
                    Some("column") => self.lost.add(Lost::COLUMNS),
                    _ => self.say("\u{2028}", look.style),
                },
                "noBreakHyphen" if !quiet => self.say("\u{2011}", look.style),
                "softHyphen" if !quiet => self.say("\u{AD}", look.style),
                "fldChar" => self.field(attrs, look.style),
                "instrText" => {
                    let text = plain(inner);
                    if let Some(field) = self.fields.last_mut().filter(|field| !field.seen && field.command.len() < 8192) {
                        field.command.push_str(&text);
                    }
                }
                "drawing" | "pict" | "object" => {
                    if name == "object" {
                        self.lost.add(Lost::OBJECTS);
                    }
                    if !quiet {
                        self.picture(inner, look.style);
                    }
                }
                // Одно и то же двумя способами, новым и старым: берём новый.
                "AlternateContent" => {
                    let choice = part(inner, "Choice");
                    if !quiet {
                        self.picture(if choice.is_empty() { part(inner, "Fallback") } else { choice }, look.style);
                    }
                }
                "footnoteReference" | "endnoteReference" if !quiet => self.note(attrs, name == "endnoteReference", look.style),
                "footnoteRef" | "endnoteRef" if self.note_home > 0 => self.put(Object::Number { home: self.note_home }, look.style),
                "commentReference" => self.remark_sign(attrs),
                "pgNum" if !quiet => self.put(Object::Page, look.style),
                "delText" | "delInstrText" => self.lost.add(Lost::CHANGES),
                _ => {}
            }
        }
    }
    /// Дописать к абзацу текст; слова под примечанием запоминают, под каким.
    fn say(&mut self, text: &str, style: CharStyle) {
        if text.is_empty() {
            return;
        }
        let lone = self.lone.take();
        if let Some(lone) = lone {
            self.talks.push(lone);
        }
        let talk = self.talk();
        self.build.text(text, CharStyle { talk, ..style });
        if lone.is_some() {
            self.talks.pop();
        }
    }
    /// Поставить в абзац то, что не буква.
    fn put(&mut self, object: Object, style: CharStyle) {
        let talk = self.talk();
        self.build.object(object, CharStyle { talk, ..style });
    }
    fn page_field(&mut self, field: Object, command: &str, style: CharStyle) {
        if rich::odd_count(command) {
            self.lost.add(Lost::FIELDS);
        }
        self.put(field, style);
    }
    fn field(&mut self, attrs: Attrs, style: CharStyle) {
        match attrs.raw("fldCharType") {
            Some("begin") => {
                if self.fields.len() < 100 {
                    // Поле внутри видимой части ссылки — тоже ссылка.
                    let link = self.fields.last().map_or(0, |field| field.link);
                    self.fields.push(Field { command: String::new(), seen: false, link, counted: false });
                }
            }
            Some("separate") => {
                let quiet = self.fields.iter().rev().skip(1).any(|field| !field.seen || field.counted);
                let Some(field) = self.fields.last_mut() else { return };
                field.seen = true;
                if let Some(count) = rich::count(&field.command) {
                    field.counted = true;
                    let command = core::mem::take(&mut field.command);
                    if !quiet {
                        self.page_field(count, &command, style);
                    }
                    return;
                }
                match rich::address(&field.command) {
                    Some(address) => {
                        if address.starts_with('#') {
                            self.lost.add(Lost::FIELDS);
                        }
                        field.link = self.build.doc.link(&address);
                    }
                    None => self.lost.add(Lost::FIELDS),
                }
            }
            Some("end") => {
                if let Some(field) = self.fields.pop().filter(|field| !field.seen) {
                    if let Some(count) = rich::count(&field.command) {
                        return self.page_field(count, &field.command, style);
                    }
                    self.lost.add(Lost::FIELDS);
                    self.say(rich::button(&field.command).unwrap_or(""), style);
                }
            }
            _ => {}
        }
    }
}
/// Какие разделы начинаются с нового листа — по порядку.
fn sections(body: &str) -> Vec<(bool, &str)> {
    let (mut out, mut at) = (Vec::new(), 0);
    while let Some(found) = body[at..].find("sectPr") {
        let Some(from) = body[..at + found].rfind('<').filter(|from| *from >= at) else {
            at += found + 6;
            continue;
        };
        let mut reader = Reader::new(&body[from..]);
        if let Some(Token::Open { name, alone, .. }) = reader.next().filter(|token| matches!(token, Token::Open { name, .. } if local(name) == "sectPr")) {
            let _ = name;
            let inner = if alone { "" } else { reader.inner() };
            let fresh = !Reader::new(inner).any(|token| matches!(token, Token::Open { name, attrs, .. } if local(name) == "type" && matches!(attrs.raw("val"), Some("continuous" | "nextColumn"))));
            out.push((fresh, inner));
        }
        at = from + reader.at().max(1);
    }
    out
}
/// Размер листа и поля раздела.
fn sheet(section: &str) -> doc::Page {
    let mut page = doc::Page::A4;
    for token in Reader::new(section) {
        let Token::Open { name, attrs, .. } = token else { continue };
        let twips = |name: &str, low: i64| attrs.number(name).map(|value| value.abs().clamp(low, FAR) as u32);
        match local(name) {
            "pgSz" => (page.width, page.height) = (twips("w", 1440).unwrap_or(page.width), twips("h", 1440).unwrap_or(page.height)),
            "pgMar" => {
                for (name, to) in [("left", &mut page.left), ("right", &mut page.right), ("top", &mut page.top), ("bottom", &mut page.bottom), ("header", &mut page.head), ("footer", &mut page.foot)] {
                    *to = twips(name, 0).unwrap_or(*to);
                }
            }
            _ => {}
        }
    }
    page
}
/// Чем считать сноски: `w:numFmt`.
fn find_count(inner: &str) -> Option<Count> {
    let kind = table::find(inner, "numFmt").and_then(|attrs| attrs.raw("val"))?;
    COUNTS.iter().find(|(name, _)| *name == kind).map(|(_, count)| *count)
}
/// Содержимое первой пометки с этим именем на верхнем уровне куска.
fn part<'a>(text: &'a str, wanted: &str) -> &'a str {
    let mut reader = Reader::new(text);
    while let Some(token) = reader.next() {
        if let Token::Open { name, alone: false, .. } = token {
            let inner = reader.inner();
            if local(name) == wanted {
                return inner;
            }
        }
    }
    ""
}
fn step(inner: &str) -> Step<'_> {
    let mut level = Level { count: Count::Decimal, text: String::new(), start: 1 };
    let (mut style, mut signs) = ("", None);
    for token in Reader::new(inner) {
        let Token::Open { name, attrs, .. } = token else { continue };
        match local(name) {
            "start" => level.start = attrs.number("val").unwrap_or(1).clamp(0, 1_000_000) as u32,
            "numFmt" => level.count = COUNTS.iter().find(|(name, _)| Some(*name) == attrs.raw("val")).map_or(Count::Decimal, |(_, count)| *count),
            "lvlText" => level.text = attrs.get("val").unwrap_or_default().into(),
            "pStyle" => style = attrs.raw("val").unwrap_or(""),
            "rFonts" => signs = attrs.raw("hAnsi").or(attrs.raw("ascii")).and_then(rich::signs),
            _ => {}
        }
    }
    if level.count == Count::Bullet {
        level.text = level.text.chars().map(|sign| rich::bullet(signs.map_or(sign, |kind| rich::sign(kind, sign)))).collect();
        if level.text.is_empty() {
            level.text.push('•'); // маркер был картинкой
        }
    }
    Step { level, shape: inner, style }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::{BOLD, ITALIC, Pos, SUPER};
    use crate::zip::Writer;

    /// Собрать DOCX из кусков, как это сделал бы Word.
    fn pack(files: &[(&str, &str)]) -> Vec<u8> {
        let mut zip = Writer::default();
        for (name, text) in files {
            zip.press_by(name, |out| out(text));
        }
        zip.finish()
    }
    fn open(body: &str, rels: &str, styles: &str, numbering: &str) -> Opened {
        const TYPE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
        let rels = format!("<Relationships><Relationship Id=\"s\" Type=\"{TYPE}/styles\" Target=\"styles.xml\"/><Relationship Id=\"n\" Type=\"{TYPE}/numbering\" Target=\"/word/numbering.xml\"/><Relationship Id=\"t\" Type=\"{TYPE}/theme\" Target=\"theme/theme1.xml\"/>{rels}</Relationships>").replace("TYPE", TYPE);
        let theme = "<a:theme><a:fontScheme><a:majorFont><a:latin typeface=\"Cambria\"/></a:majorFont><a:minorFont><a:latin typeface=\"Calibri\"/></a:minorFont></a:fontScheme></a:theme>";
        let bytes = pack(&[
            ("word/document.xml", &format!("<?xml version=\"1.0\"?><w:document><w:body>{body}</w:body></w:document>")),
            ("word/_rels/document.xml.rels", &rels),
            ("word/styles.xml", &format!("<w:styles>{styles}</w:styles>")),
            ("word/numbering.xml", &format!("<w:numbering>{numbering}</w:numbering>")),
            ("word/theme/theme1.xml", theme),
            ("word/media/a.png", "\u{89}PNGx"),
        ]);
        read(&bytes).expect("DOCX")
    }
    fn look(doc: &Doc, para: usize, word: &str) -> CharStyle {
        let at = doc.text(para).find(word).expect(word) + word.chars().next().unwrap().len_utf8();
        doc.chars.get(doc.style_at(Pos { para, at }))
    }
    fn shape(doc: &Doc, para: usize) -> ParaStyle {
        doc.shapes.get(doc.paras[para].shape)
    }

    #[test]
    fn layers_of_looks() {
        let styles = concat!(
            "<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:asciiTheme=\"minorHAnsi\" w:hAnsiTheme=\"minorHAnsi\"/><w:sz w:val=\"22\"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after=\"160\" w:line=\"259\" w:lineRule=\"auto\"/></w:pPr></w:pPrDefault></w:docDefaults>",
            "<w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"a\"><w:name w:val=\"Normal\"/></w:style>",
            "<w:style w:type=\"paragraph\" w:styleId=\"1\"><w:name w:val=\"heading 1\"/><w:basedOn w:val=\"a\"/><w:pPr><w:keepNext/><w:spacing w:before=\"240\" w:after=\"0\"/></w:pPr><w:rPr><w:rFonts w:asciiTheme=\"majorHAnsi\" w:hAnsiTheme=\"majorHAnsi\"/><w:b/><w:color w:val=\"2F5496\"/><w:sz w:val=\"32\"/></w:rPr></w:style>",
            "<w:style w:type=\"paragraph\" w:styleId=\"x\"><w:name w:val=\"mine\"/><w:basedOn w:val=\"1\"/><w:rPr><w:b w:val=\"0\"/></w:rPr></w:style>",
            "<w:style w:type=\"character\" w:styleId=\"c\"><w:name w:val=\"Strong\"/><w:rPr><w:i/></w:rPr></w:style>",
        );
        let it = open(
            concat!(
                "<w:p><w:pPr><w:pStyle w:val=\"1\"/><w:jc w:val=\"center\"/><w:rPr><w:i/></w:rPr></w:pPr><w:r><w:t>Глава</w:t></w:r></w:p>",
                "<w:p><w:r><w:t xml:space=\"preserve\">a &amp; b </w:t><w:tab/><w:t>c</w:t><w:br/><w:noBreakHyphen/></w:r><w:r><w:rPr><w:rStyle w:val=\"c\"/><w:rFonts w:ascii=\"Arial\" w:hAnsi=\"Arial\"/><w:vertAlign w:val=\"superscript\"/><w:rPrChange><w:rPr><w:b/></w:rPr></w:rPrChange></w:rPr><w:t>D</w:t></w:r><w:r><w:rPr><w:highlight w:val=\"yellow\"/></w:rPr><w:sym w:font=\"Symbol\" w:char=\"F061\"/></w:r></w:p>",
                "<w:p><w:pPr><w:pStyle w:val=\"x\"/></w:pPr><w:r><w:t>X</w:t></w:r></w:p><w:p/>",
                "<w:sectPr><w:pgSz w:w=\"12240\" w:h=\"15840\"/><w:pgMar w:top=\"1000\" w:right=\"900\" w:bottom=\"800\" w:left=\"700\"/></w:sectPr>",
            ),
            "",
            styles,
            "",
        );
        let doc = &it.doc;
        assert_eq!((doc.text(0), doc.text(1), doc.paras.len()), ("Глава", "a & b \tc\u{2028}\u{2011}Dα", 4));
        let head = look(doc, 0, "Глава");
        assert_eq!((doc.fonts[usize::from(head.font)].as_str(), head.size, head.marks, head.color), ("Cambria", 32, BOLD, 0x2F5496));
        assert_eq!(shape(doc, 0), ParaStyle { align: Align::Center, named: doc::HEADING1, keep_next: true, before: 240, after: 0, line: 108, ..ParaStyle::PLAIN });
        assert_eq!((look(doc, 1, "a").size, look(doc, 1, "D").marks, look(doc, 1, "α").back), (22, ITALIC | SUPER, 0xFFFF00));
        assert_eq!((look(doc, 2, "X").marks, shape(doc, 2).named), (0, doc::HEADING1));
        assert_eq!((doc.page.width, doc.page.left, doc.page.right, doc.page.top, doc.page.bottom), (12240, 700, 900, 1000, 800));
        assert_eq!(it.lost, Lost::CHANGES);
    }
    #[test]
    fn lists_links_pictures() {
        let numbering = concat!(
            "<w:abstractNum w:abstractNumId=\"5\"><w:lvl w:ilvl=\"0\"><w:start w:val=\"3\"/><w:numFmt w:val=\"decimal\"/><w:lvlText w:val=\"%1)\"/><w:pPr><w:ind w:left=\"720\" w:hanging=\"360\"/></w:pPr></w:lvl>",
            "<w:lvl w:ilvl=\"1\"><w:numFmt w:val=\"bullet\"/><w:lvlText w:val=\"\u{F0B7}\"/><w:pPr><w:ind w:left=\"1440\" w:hanging=\"360\"/></w:pPr><w:rPr><w:rFonts w:ascii=\"Symbol\" w:hAnsi=\"Symbol\"/></w:rPr></w:lvl></w:abstractNum>",
            "<w:num w:numId=\"1\"><w:abstractNumId w:val=\"5\"/></w:num><w:num w:numId=\"2\"><w:abstractNumId w:val=\"5\"/><w:lvlOverride w:ilvl=\"0\"><w:startOverride w:val=\"1\"/></w:lvlOverride></w:num>",
        );
        let item = |number: u32, level: u32, more: &str, text: &str| format!("<w:p><w:pPr><w:numPr><w:ilvl w:val=\"{level}\"/><w:numId w:val=\"{number}\"/></w:numPr>{more}</w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>");
        let body = [
            item(1, 0, "", "три"),
            item(1, 1, "", "точка"),
            item(1, 0, "<w:ind w:left=\"100\" w:firstLine=\"0\"/>", "четыре"),
            item(2, 0, "", "сначала"),
            "<w:p><w:r><w:t>x</w:t></w:r><w:hyperlink r:id=\"h\" w:anchor=\"b\"><w:r><w:t>here</w:t></w:r></w:hyperlink><w:r><w:fldChar w:fldCharType=\"begin\"></w:fldChar></w:r><w:r><w:instrText> HYPERLINK \"http://q\" </w:instrText></w:r><w:r><w:fldChar w:fldCharType=\"separate\"/></w:r><w:r><w:t>two</w:t></w:r><w:r><w:fldChar w:fldCharType=\"end\"/></w:r><w:r><w:t>y</w:t></w:r></w:p>".into(),
            "<w:p><w:r><w:drawing><wp:inline><wp:extent cx=\"635000\" cy=\"127000\"/><a:graphic><a:graphicData><pic:pic><pic:blipFill><a:blip r:embed=\"p\"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing><w:br w:type=\"page\"/><w:t>next</w:t></w:r></w:p>".into(),
        ]
        .concat();
        let it = open(&body, "<Relationship Id=\"h\" Type=\"x/hyperlink\" Target=\"http://a?x=1&amp;y=2\" TargetMode=\"External\"/><Relationship Id=\"p\" Type=\"x/image\" Target=\"media/a.png\"/>", "", numbering);
        let doc = &it.doc;
        assert_eq!(doc.labels(), [(0, "3)".into()), (1, "•".into()), (2, "4)".into()), (3, "1)".into())]);
        assert_eq!((shape(doc, 1).left, shape(doc, 1).first, shape(doc, 2).left, shape(doc, 2).first), (1440, -360, 100, 0));
        assert_eq!((look(doc, 4, "here").link, look(doc, 4, "two").link, look(doc, 4, "y").link), (1, 2, 0));
        assert_eq!(doc.links, ["http://a?x=1&y=2#b", "http://q"]);
        assert_eq!(doc.objects, [Object::Picture { data: Vec::from("\u{89}PNGx").into(), width: 1000, height: 200, float: None }]);
        assert_eq!((doc.text(5), doc.text(6), shape(doc, 6).page_before, it.lost), ("\u{FFFC}", "next", true, Lost::default()));
    }
    #[test]
    fn says_what_is_lost() {
        let it = open(
            concat!(
                "<w:tbl><w:tr><w:tc><w:p><w:r><w:t>a</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>b</w:t></w:r></w:p></w:tc></w:tr></w:tbl>",
                "<w:sdt><w:sdtPr><w:x/></w:sdtPr><w:sdtContent><w:p><w:ins><w:r><w:t>new</w:t></w:r></w:ins><w:del><w:r><w:delText>old</w:delText></w:r></w:del><w:r><w:rPr><w:vanish/></w:rPr><w:t>secret</w:t></w:r><w:r><w:footnoteReference w:id=\"1\"/></w:r><w:fldSimple w:instr=\" PAGE \"><w:r><w:t>7</w:t></w:r></w:fldSimple></w:p></w:sdtContent></w:sdt>",
                "<w:p><w:r><mc:AlternateContent><mc:Choice><w:drawing><wp:anchor><wps:txbx><w:txbxContent><w:p><w:r><w:t>box</w:t></w:r></w:p></w:txbxContent></wps:txbx></wp:anchor></w:drawing></mc:Choice><mc:Fallback><w:pict/></mc:Fallback></mc:AlternateContent><w:pict><v:oval/></w:pict></w:r><w:fldSimple w:instr=\" DATE \"><w:r><w:t>7</w:t></w:r></w:fldSimple><m:oMath><m:r><m:t>x=1</m:t></m:r></m:oMath><w:r><w:commentReference w:id=\"0\"/></w:r></w:p>",
                "<w:sectPr><w:headerReference r:id=\"q\"/><w:cols w:num=\"2\"/></w:sectPr>",
            ),
            "",
            "",
            "",
        );
        assert_eq!((0..it.doc.paras.len()).map(|para| it.doc.text(para)).collect::<Vec<_>>(), ["a", "b", "new\u{FFFC}", "7x=1"]);
        let wanted = [Lost::CHANGES, Lost::HIDDEN, Lost::NOTES, Lost::FIELDS, Lost::SHAPES, Lost::OBJECTS, Lost::COMMENTS, Lost::HEADERS, Lost::COLUMNS];
        assert_eq!(it.lost.0, wanted.iter().map(|one| one.0).sum::<u32>());
    }
    /// Файл с соседями: колонтитулами, сносками, примечаниями.
    fn open_all(body: &str, more: &[(&str, &str)]) -> Opened {
        const TYPE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
        let kind = |name: &str| name.trim_end_matches(|sign: char| sign.is_ascii_digit()).to_string();
        let rels: String = more.iter().filter(|(name, _)| !name.contains('/')).map(|(name, _)| format!("<Relationship Id=\"{name}\" Type=\"{TYPE}/{}\" Target=\"{name}.xml\"/>", kind(name))).collect();
        let (main, rels) = (format!("<w:document><w:body>{body}</w:body></w:document>"), format!("<Relationships>{rels}</Relationships>"));
        let names: Vec<(String, &str)> = more.iter().map(|(name, text)| (if name.contains('/') { (*name).into() } else { format!("word/{name}.xml") }, *text)).collect();
        let mut files = vec![("word/document.xml", main.as_str()), ("word/_rels/document.xml.rels", rels.as_str())];
        files.extend(names.iter().map(|(name, text)| (name.as_str(), *text)));
        let it = read(&pack(&files)).expect("DOCX");
        crate::table::tests::sound(&it.doc);
        it
    }
    /// Таблица, как её пишет Word: вид — в стиле, ширина — в процентах, объединения вниз и вширь.
    #[test]
    fn word_tables() {
        let styles = concat!(
            "<w:styles><w:style w:type=\"table\" w:default=\"1\" w:styleId=\"n\"><w:name w:val=\"Normal Table\"/><w:tblPr><w:tblCellMar><w:top w:w=\"0\" w:type=\"dxa\"/><w:left w:w=\"108\" w:type=\"dxa\"/><w:bottom w:w=\"0\" w:type=\"dxa\"/><w:right w:w=\"108\" w:type=\"dxa\"/></w:tblCellMar></w:tblPr></w:style>",
            "<w:style w:type=\"table\" w:styleId=\"g\"><w:name w:val=\"Grid\"/><w:basedOn w:val=\"n\"/><w:pPr><w:jc w:val=\"right\"/></w:pPr><w:tblPr><w:tblStyleRowBandSize w:val=\"1\"/><w:tblBorders><w:top w:val=\"single\" w:sz=\"4\"/><w:left w:val=\"single\" w:sz=\"4\"/><w:bottom w:val=\"single\" w:sz=\"4\"/><w:right w:val=\"single\" w:sz=\"4\"/><w:insideH w:val=\"dotted\" w:sz=\"8\" w:color=\"FF0000\"/></w:tblBorders></w:tblPr>",
            "<w:tblStylePr w:type=\"firstRow\"><w:rPr><w:b/></w:rPr><w:tblPr/><w:tcPr><w:tcBorders><w:bottom w:val=\"double\" w:sz=\"12\"/></w:tcBorders><w:shd w:val=\"clear\" w:fill=\"00FF00\"/></w:tcPr></w:tblStylePr><w:tblStylePr w:type=\"band1Horz\"><w:tcPr><w:shd w:val=\"pct50\" w:color=\"000000\" w:fill=\"FFFFFF\"/></w:tcPr></w:tblStylePr></w:style></w:styles>",
        );
        let cell = |own: &str, text: &str| format!("<w:tc><w:tcPr>{own}</w:tcPr><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:tc>");
        let body = [
            "<w:tbl><w:tblPr><w:tblStyle w:val=\"g\"/><w:tblW w:w=\"2500\" w:type=\"pct\"/><w:tblInd w:w=\"200\" w:type=\"dxa\"/><w:tblLook w:val=\"0420\"/></w:tblPr><w:tblGrid><w:gridCol w:w=\"1000\"/><w:gridCol w:w=\"1000\"/><w:gridCol w:w=\"2000\"/></w:tblGrid>".into(),
            format!("<w:tr><w:trPr><w:tblHeader/><w:cantSplit/><w:trHeight w:val=\"500\" w:hRule=\"exact\"/></w:trPr>{}{}</w:tr>", cell("<w:gridSpan w:val=\"2\"/>", "a"), cell("<w:vAlign w:val=\"center\"/>", "b")),
            format!("<w:tr>{}{}{}</w:tr>", cell("<w:vMerge w:val=\"restart\"/>", "c"), cell("", "d"), cell("<w:tcBorders><w:left w:val=\"nil\"/></w:tcBorders><w:shd w:fill=\"auto\"/>", "e")),
            format!("<w:tr><w:trPr><w:gridAfter w:val=\"1\"/></w:trPr>{}{}</w:tr></w:tbl>", cell("<w:vMerge/>", ""), cell("<w:vMerge/>", "чужое")),
            "<w:p><w:r><w:t>end</w:t></w:r></w:p><w:sectPr><w:pgSz w:w=\"10000\" w:h=\"16838\"/><w:pgMar w:left=\"1000\" w:right=\"1000\"/></w:sectPr>".into(),
        ]
        .concat();
        let it = open_all(&body, &[("styles", styles)]);
        let (doc, grid) = (&it.doc, &it.doc.grids[0]);
        assert_eq!((0..doc.paras.len()).map(|para| doc.text(para)).collect::<Vec<_>>(), ["a", "b", "c", "d", "e", "чужое", "end"]);
        // Половина от 8000, а левый край старый Word сдвигает на поле ячейки.
        assert_eq!((grid.columns.as_slice(), grid.left, it.lost), (&[1000, 1000, 2000][..], 200 - 108, Lost::default()));
        let top = &grid.rows[0];
        assert_eq!((top.head, top.whole, top.high, top.cells[0].wide, top.cells[0].pad, top.cells[1].stand), (true, true, -500, 2, [0, 108, 0, 108], crate::table::Stand::Middle));
        let edge = |row: usize, cell: usize, side: usize| (grid.rows[row].cells[cell].edges[side].line, grid.rows[row].cells[cell].edges[side].wide);
        use crate::table::Line;
        assert_eq!((edge(0, 0, 0), edge(0, 0, 2), edge(1, 1, 2), edge(1, 1, 1), edge(2, 1, 2)), ((Line::Single, 4), (Line::Double, 12), (Line::Dotted, 8), (Line::None, 0), (Line::Single, 4)));
        assert_eq!((top.cells[0].fill, grid.rows[1].cells[1].fill, grid.rows[1].cells[2].fill, grid.rows[2].cells[1].fill), (0x00FF00, 0x7F7F7F, AUTO, AUTO));
        assert_eq!((grid.rows[2].cells[0].home, grid.rows[2].cells[1].home > 0), (0, true));
        assert_eq!((look(doc, 0, "a").marks, look(doc, 3, "d").marks, shape(doc, 0).align, shape(doc, 6).align), (BOLD, 0, Align::Right, Align::Left));
    }
    /// Колонтитулы, сноски, примечания, номера страниц — из соседних файлов.
    #[test]
    fn asides() {
        let body = concat!(
            "<w:p><w:r><w:t>one</w:t></w:r><w:r><w:rPr><w:vertAlign w:val=\"superscript\"/></w:rPr><w:footnoteReference w:id=\"2\"/></w:r><w:commentRangeStart w:id=\"7\"/><w:r><w:t> two</w:t></w:r></w:p>",
            "<w:p><w:r><w:t>three</w:t></w:r><w:commentRangeEnd w:id=\"7\"/><w:r><w:commentReference w:id=\"7\"/></w:r><w:r><w:t xml:space=\"preserve\"> last word</w:t></w:r><w:r><w:commentReference w:id=\"8\"/></w:r>",
            "<w:r><w:fldChar w:fldCharType=\"begin\"/></w:r><w:r><w:instrText> PAGE \\* MERGEFORMAT </w:instrText></w:r><w:r><w:fldChar w:fldCharType=\"separate\"/></w:r><w:r><w:t>12</w:t></w:r><w:r><w:fldChar w:fldCharType=\"end\"/></w:r><w:r><w:t>.</w:t></w:r></w:p>",
            "<w:sectPr><w:headerReference w:type=\"default\" r:id=\"header1\"/><w:footerReference w:type=\"first\" r:id=\"footer1\"/><w:pgNumType w:start=\"3\"/><w:titlePg/></w:sectPr>",
        );
        let it = open_all(body, &[
            ("header1", "<w:hdr><w:p><w:hyperlink r:id=\"q\"><w:r><w:t>top</w:t></w:r></w:hyperlink></w:p></w:hdr>"),
            ("word/_rels/header1.xml.rels", "<Relationships><Relationship Id=\"q\" Type=\"x/hyperlink\" Target=\"http://h\" TargetMode=\"External\"/></Relationships>"),
            ("footer1", "<w:ftr><w:tbl><w:tr><w:tc><w:p><w:fldSimple w:instr=\"NUMPAGES\"><w:r><w:rPr><w:b/></w:rPr><w:t>9</w:t></w:r></w:fldSimple></w:p></w:tc></w:tr></w:tbl></w:ftr>"),
            ("footnotes", "<w:footnotes><w:footnote w:type=\"separator\" w:id=\"0\"><w:p/></w:footnote><w:footnote w:id=\"2\"><w:p><w:r><w:footnoteRef/></w:r><w:r><w:t> note</w:t></w:r></w:p></w:footnote></w:footnotes>"),
            ("comments", "<w:comments><w:comment w:id=\"7\" w:author=\"A&amp;B\" w:date=\"2020-01-02T03:04:05Z\"><w:p><w:pPr><w:x/></w:pPr><w:r><w:annotationRef/></w:r><w:r><w:t>x</w:t></w:r></w:p><w:p><w:r><w:t>y</w:t></w:r></w:p></w:comment><w:comment w:id=\"8\"><w:p><w:r><w:t>z</w:t></w:r></w:p></w:comment></w:comments>"),
            ("settings", "<w:settings><w:evenAndOddHeaders/><w:endnotePr><w:numFmt w:val=\"decimal\"/></w:endnotePr></w:settings>"),
        ]);
        let doc = &it.doc;
        assert_eq!((doc.text(0), doc.text(1), doc.body(), it.lost), ("one\u{FFFC} two", "three last word\u{FFFC}.", 2, Lost::default()));
        let story = |home: u32| doc.paras_of(home).map(|(first, last)| (first..=last).map(|para| doc.text(para)).collect::<Vec<_>>().join("|"));
        let Object::Note { home, end: false, mute: false } = doc.objects[1] else { panic!("{:?}", doc.objects) };
        assert_eq!(story(home).as_deref(), Some("\u{FFFC} note"));
        assert!(doc.objects.contains(&Object::Number { home }));
        assert_eq!((doc.heads.first, doc.heads.even, doc.first_page, doc.note_counts), (true, true, 3, [Count::Decimal; 2]));
        assert_eq!((story(doc.heads.homes[0]).as_deref(), doc.heads.homes.iter().filter(|home| **home > 0).count()), (Some("top"), 2));
        assert_eq!((doc.links.as_slice(), doc.grids.len(), doc.grids[0].home), (&["http://h".to_string()][..], 1, doc.heads.homes[4]));
        let talk = |para: usize, word: &str| doc.talk(look(doc, para, word).talk).to_vec();
        assert_eq!((talk(0, "one"), talk(0, "two"), talk(1, "three"), talk(1, "last"), talk(1, "word")), (vec![], vec![0], vec![0], vec![], vec![1]));
        assert_eq!((doc.remarks[0].author.as_str(), doc.remarks[0].text.as_str(), doc.remarks[1].text.as_str()), ("A&B", "x\ny", "z"));
    }
    /// Надписи: новая запись, старая и группа.
    #[test]
    fn boxes() {
        use crate::doc::{Base, Wrap};
        let inside = |text: &str| format!("<w:txbxContent><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:txbxContent>");
        let shape = |place: &str, text: &str| format!("<wps:wsp><wps:spPr><a:xfrm>{place}</a:xfrm><a:prstGeom prst=\"rect\"/><a:solidFill><a:schemeClr val=\"accent1\"><a:lumMod val=\"50000\"/></a:schemeClr></a:solidFill><a:ln w=\"12700\"><a:solidFill><a:srgbClr val=\"FF0000\"/></a:solidFill></a:ln></wps:spPr><wps:txbx>{}</wps:txbx><wps:bodyPr lIns=\"0\"><a:spAutoFit/></wps:bodyPr></wps:wsp>", inside(text));
        let anchor = |more: &str, data: &str| format!("<w:drawing><wp:anchor distL=\"114300\" behindDoc=\"1\"><wp:positionH relativeFrom=\"margin\"><wp:align>right</wp:align></wp:positionH><wp:positionV relativeFrom=\"paragraph\"><wp:posOffset>127000</wp:posOffset></wp:positionV><wp:extent cx=\"1270000\" cy=\"635000\"/>{more}<a:graphic><a:graphicData>{data}</a:graphicData></a:graphic></wp:anchor></w:drawing>");
        let group = format!("<wpg:wgp><wpg:grpSpPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"9\" cy=\"9\"/><a:chOff x=\"100\" y=\"0\"/><a:chExt cx=\"200\" cy=\"100\"/></a:xfrm></wpg:grpSpPr>{}{}</wpg:wgp>", shape("<a:off x=\"100\" y=\"0\"/><a:ext cx=\"100\" cy=\"100\"/>", "left"), shape("<a:off x=\"200\" y=\"50\"/><a:ext cx=\"100\" cy=\"50\"/>", "right"));
        let vml = format!("<w:pict><v:shapetype id=\"_x0000_t202\"/><v:shape type=\"#_x0000_t202\" style=\"position:absolute;margin-left:10pt;margin-top:1in;width:100pt;height:50pt;z-index:1;mso-position-horizontal-relative:page\" fillcolor=\"#f00\" strokeweight=\"2pt\"><v:textbox inset=\",0,,0\">{}</v:textbox><w10:wrap type=\"square\"/></v:shape></w:pict>", inside("old"));
        let body = format!(
            "<w:p><w:r><w:t>a</w:t><mc:AlternateContent><mc:Choice>{}</mc:Choice><mc:Fallback><w:pict/></mc:Fallback></mc:AlternateContent></w:r></w:p><w:p><w:r>{}</w:r></w:p><w:p><w:r>{vml}</w:r></w:p>",
            anchor("<wp:wrapNone/>", &shape("", "new")),
            anchor("<wp:wrapSquare/>", &group)
        );
        let theme = "<a:theme><a:clrScheme><a:accent1><a:srgbClr val=\"4080C0\"/></a:accent1></a:clrScheme></a:theme>";
        let it = open_all(&body, &[("theme", theme)]);
        let doc = &it.doc;
        assert_eq!((doc.body(), doc.text(0), it.lost), (3, "a\u{FFFB}", Lost::default()));
        let frames: Vec<&crate::doc::Frame> = doc.objects.iter().map(|object| if let Object::Frame(frame) = object { &**frame } else { panic!() }).collect();
        let text = |at: usize| doc.text(doc.paras_of(frames[at].home).unwrap().0);
        assert_eq!((0..4).map(text).collect::<Vec<_>>(), ["new", "left", "right", "old"]);
        let first = frames[0];
        assert_eq!((first.width, first.height, first.grows, first.pad, first.fill, first.edge.color, first.edge.wide), (2000, 1000, true, [72, 0, 72, 144], 0x204060, 0xFF0000, 8));
        let float = first.float.unwrap();
        assert_eq!((float.across.base, float.across.side, float.down.base, float.down.shift, float.wrap, float.gaps), (Base::Margin, Some(1), Base::Text, 200, Wrap::Under, [0, 180, 0, 0]));
        // Группа прижата к правому полю: её половины становятся сами по себе, но на тех же местах.
        let (left, right, room) = (frames[1].float.unwrap(), frames[2].float.unwrap(), (doc.page.width - doc.page.left - doc.page.right) as i32);
        assert_eq!((left.across.shift, right.across.shift, right.down.shift, frames[2].height, left.wrap), (room - 2000, room - 1000, 200 + 500, 500, Wrap::Around));
        let (old, float) = (frames[3], frames[3].float.unwrap());
        assert_eq!((old.width, old.height, old.fill, old.edge.wide, old.pad), (2000, 1000, 0xFF0000, 16, [0, 144, 0, 144]));
        assert_eq!((float.across.base, float.across.shift, float.down.shift, float.wrap), (Base::Page, 200, 1440, Wrap::Around));
    }
    /// Как начинается раздел, сказано в его же конце; абзац, нужный только для конца раздела, не показываем.
    #[test]
    fn sections_and_breaks() {
        let para = |text: &str, more: &str| format!("<w:p><w:pPr>{more}</w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>");
        let section = |kind: &str| format!("<w:sectPr><w:type w:val=\"{kind}\"/><w:pgSz w:w=\"11906\" w:h=\"16838\"/></w:sectPr>");
        let body = [
            para("a", &section("nextPage")),
            para("b", ""),
            format!("<w:p><w:pPr>{}</w:pPr></w:p>", section("continuous")),
            para("c", ""),
            "<w:p><w:r><w:t>d</w:t><w:br w:type=\"page\"/></w:r></w:p>".into(),
            para("e", ""),
            section("nextPage"),
        ];
        let it = open(&body.concat(), "", "", "");
        let told: Vec<_> = (0..it.doc.paras.len()).map(|at| (it.doc.text(at), shape(&it.doc, at).page_before)).collect();
        assert_eq!(told, [("a", false), ("b", false), ("c", true), ("d", false), ("e", true)]);
    }
    /// Записали, прочитали — тот же документ.
    #[test]
    fn there_and_back() {
        let doc = crate::rich::tests::sample();
        let bytes = write(&doc);
        let it = read(&bytes).expect("DOCX");
        crate::rich::tests::same(&it, &doc);
    }
    /// То же с таблицами, сносками, колонтитулами и надписями.
    #[test]
    fn everything_there_and_back() {
        use crate::rich::{tests::{alike, rich_sample}, told};
        let doc = rich_sample();
        crate::table::tests::sound(&doc);
        let it = read(&write(&doc)).expect("DOCX");
        crate::table::tests::sound(&it.doc);
        assert_eq!(it.lost, Lost::default());
        alike(&told(&it.doc), &told(&doc));
        assert!(told(&doc).contains("внутри"));
    }
    #[test]
    fn broken_files() {
        let whole = write(&crate::rich::tests::sample());
        for cut in (0..whole.len()).step_by(7) {
            assert!(read(&whole[..cut]).is_err());
        }
        assert_eq!(read(b"PK\x03\x04").err(), Some(Trouble::Broken));
        assert_eq!(read(&pack(&[("a.txt", "x")])).err(), Some(Trouble::Alien));
        assert_eq!(read(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1, 0]).err(), Some(Trouble::Alien));
        // Оборванный и испорченный XML внутри целого архива.
        let body = "<w:document><w:body><w:p><w:pPr><w:pStyle w:val=\"a\"/><w:numPr><w:numId w:val=\"1\"/></w:numPr></w:pPr><w:r><w:rPr><w:rStyle w:val=\"a\"/><w:sz w:val=\"99999999999\"/></w:rPr><w:t>текст</w:t></w:r></w:p></w:body></w:document>";
        let styles = "<w:styles><w:style w:styleId=\"a\"><w:basedOn w:val=\"b\"/></w:style><w:style w:styleId=\"b\"><w:basedOn w:val=\"a\"/></w:style></w:styles>";
        for cut in (0..body.len()).filter(|cut| body.is_char_boundary(*cut)) {
            let _ = read(&pack(&[("word/document.xml", &body[..cut]), ("word/styles.xml", styles)]));
        }
        let deep = format!("<w:document><w:body>{}", "<w:tbl><w:tr><w:tc>".repeat(20_000));
        let _ = read(&pack(&[("word/document.xml", &deep)]));
        let deep = format!("<w:document><w:body><w:p>{}", "<w:hyperlink>".repeat(20_000));
        let _ = read(&pack(&[("word/document.xml", &deep)]));
    }
}
