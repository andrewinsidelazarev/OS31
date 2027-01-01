//! Разбор HTML: текст → узлы дерева.
//!
//! HTML читают, даже если он написан с ошибками: недостающие теги браузер добавляет сам, лишние пропускает. Как именно —
//! расписано в стандарте, и здесь сделано так же, чтобы дерево совпадало с деревом других браузеров.
use crate::{
    dom::{DOCUMENT, Dom, Id, Kind, Space, is_void},
    names::{Name, n},
};
use alloc::{collections::VecDeque, string::String, vec::Vec};
use js::packed::Packed;

static ENTITIES: &str = include_str!("entities.txt");
/// По каким правилам раскладывать страницу. Первые страницы писали до того, как о правилах договорились, и узнают их по объявлению типа:
/// нет его или оно из девяностых — правила старые (2); переходное — почти нынешние (1); `<!DOCTYPE html>` — нынешние (0).
fn rules_of(about: &str) -> u8 {
    let mut quoted = about.split(['"', '\'']).skip(1).step_by(2);
    let first = quoted.next().unwrap_or("");
    let (public, system) = if about.contains("public") { (first, quoted.next()) } else { ("", Some(first)) };
    const OLD: &[&str] = &[
        "-//ietf//", "-//w3c//dtd html 3", "-//w3c//dtd html 4.0 ", "-//w3c//dtd w3 html", "-//w3c//dtd html experimental", "-//w3o//", "-//microsoft//", "-//netscape", "-//webtechs//", "-//softquad//",
        "-//sun microsystems", "-//as//", "-//o'reilly", "-//advasoft", "-//metrius//", "-//spyglass//", "-//sq//", "-/w3c/dtd html 4.0", "html",
    ];
    let half = public.starts_with("-//w3c//dtd html 4.01 transitional//") || public.starts_with("-//w3c//dtd html 4.01 frameset//");
    // `html 4.0` без уточнения — строгая страница, старые — только переходные и с рамками.
    let old = OLD.iter().any(|one| public.starts_with(one)) && public != "-//w3c//dtd html 4.0//en";
    if !about.starts_with("html") || old || half && system.is_none() || system.is_some_and(|one| one.contains("ibmxhtml1-transitional")) {
        2
    } else if half || public.starts_with("-//w3c//dtd xhtml 1.0 transitional//") || public.starts_with("-//w3c//dtd xhtml 1.0 frameset//") {
        1
    } else {
        0
    }
}


/// Чем кончился очередной заход разбора.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Stop {
    /// Текст кончился на полуслове: нужен следующий кусок.
    More,
    /// Прочитан скрипт: его надо исполнить, прежде чем читать дальше.
    Script(Id),
    /// Прочитано уже много: пора заняться и другими делами.
    Rest,
    End,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    Start,
    BeforeHead,
    Head,
    AfterHead,
    Body,
    Table,
    TableBody,
    Row,
    Cell,
    Caption,
    Columns,
    Template,
    AfterBody,
}
#[derive(Default, Debug)]
struct Tag {
    name: Name,
    /// Имя, как его написали: в SVG большие буквы важны.
    exact: String,
    attrs: Vec<(String, String)>,
    empty: bool,
}
enum Token {
    Open(Tag),
    Close(Name, String),
    Text(String),
    Comment(String),
    /// Имя и по каким правилам жить: 0 — нынешним, 1 — переходным, 2 — старым.
    Doctype(String, u8),
}
pub struct Parser {
    input: String,
    at: usize,
    /// Продолжение текста, пока до него не дошли: сжатое, частями. Появляется, когда памяти мало.
    later: VecDeque<Packed>,
    /// Больше текста не пришлют.
    ended: bool,
    /// Весь текст уже здесь, в `input`.
    closed: bool,
    mode: Mode,
    /// Открытые элементы: последний — тот, внутри которого мы сейчас.
    open: Vec<Id>,
    /// Открытые `<b>`, `<a>`, `<font>`…: они продолжаются и после чужого закрывающего тега. 0 — граница ячейки таблицы.
    styles: Vec<Id>,
    templates: Vec<Mode>,
    head: Id,
    form: Id,
    /// Внутри `<script>`, `<style>`, `<textarea>`, `<title>` теги не читаются, пока не закроется сам этот тег.
    raw: Name,
    /// Разбирается `innerHTML`: элемент, внутрь которого пойдёт содержимое.
    context: Id,
    /// Первый перевод строки после `<pre>` и `<textarea>` пропускают.
    skip_line: bool,
    /// Страницу читают без скриптов: тогда виден `<noscript>`.
    pub scripts: bool,
    /// Разбираем собственную сериализацию готового дерева, включая узлы, добавленные через DOM.
    pub(crate) from_dom: bool,
    /// Останавливаться иногда на отдых (`Stop::Rest`): страница большая, а отвечать человеку надо всё время.
    pub rests: bool,
    /// Документ, который строится: главный или отдельный, заведённый программой.
    pub document: Id,
}
fn is_space(letter: char) -> bool {
    matches!(letter, ' ' | '\t' | '\n' | '\r' | '\x0C')
}
fn is_heading(tag: Name) -> bool {
    matches!(tag, n::h1 | n::h2 | n::h3 | n::h4 | n::h5 | n::h6)
}
fn is_style(tag: Name) -> bool {
    matches!(tag, n::a | n::b | n::big | n::code | n::em | n::font | n::i | n::nobr | n::s | n::small | n::strike | n::strong | n::tt | n::u)
}
/// Элементы с особыми правилами закрытия.
fn is_special(tag: Name) -> bool {
    is_heading(tag)
        || is_void(tag)
        || matches!(
            tag,
            n::address | n::applet | n::article | n::aside | n::blockquote | n::body | n::button | n::caption | n::center | n::colgroup | n::dd | n::details | n::dir | n::div
                | n::dl | n::dt | n::fieldset | n::figcaption | n::figure | n::footer | n::form | n::frameset | n::head | n::header | n::hgroup | n::html | n::iframe | n::li
                | n::listing | n::main | n::marquee | n::menu | n::nav | n::noembed | n::noframes | n::noscript | n::object | n::ol | n::p | n::plaintext | n::pre | n::script
                | n::search | n::section | n::select | n::style | n::summary | n::table | n::tbody | n::td | n::template | n::textarea | n::tfoot | n::th | n::thead | n::title
                | n::tr | n::ul | n::xmp
        )
}
/// Блоки, которые сами закрывают открытый абзац.
fn closes_p(tag: Name) -> bool {
    matches!(
        tag,
        n::address | n::article | n::aside | n::blockquote | n::center | n::details | n::dialog | n::dir | n::div | n::dl | n::fieldset | n::figcaption | n::figure | n::footer
            | n::header | n::hgroup | n::main | n::menu | n::nav | n::ol | n::p | n::search | n::section | n::summary | n::ul | n::pre | n::listing | n::form | n::table
            | n::hr | n::plaintext | n::xmp
    )
}
/// Заменить мнемоники знаками. В атрибутах `&copy=` остаётся как есть: это, скорее всего, часть адреса.
pub fn unescape(text: &str, attribute: bool) -> String {
    let mut result = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        result.push_str(&rest[..at]);
        rest = &rest[at..];
        match entity(rest, attribute) {
            Some((letters, size)) => {
                result.push_str(&letters);
                rest = &rest[size..];
            }
            None => {
                result.push('&');
                rest = &rest[1..];
            }
        }
    }
    result.push_str(rest);
    result
}
fn entity(text: &str, attribute: bool) -> Option<(String, usize)> {
    let bytes = text.as_bytes();
    if bytes.get(1) == Some(&b'#') {
        let hex = matches!(bytes.get(2), Some(b'x' | b'X'));
        let from = if hex { 3 } else { 2 };
        let mut end = from;
        let mut code = 0u32;
        while let Some(digit) = bytes.get(end).and_then(|byte| (*byte as char).to_digit(if hex { 16 } else { 10 })) {
            code = code.saturating_mul(if hex { 16 } else { 10 }).saturating_add(digit);
            end += 1;
        }
        if end == from {
            return None;
        }
        // Коды 0x80–0x9F пишут по ошибке, имея в виду знаки Windows-1252.
        const WINDOWS: &str = "€\u{81}‚ƒ„…†‡ˆ‰Š‹Œ\u{8D}Ž\u{8F}\u{90}‘’“”•–—˜™š›œ\u{9D}žŸ";
        let letter = match code {
            0x80..=0x9F => WINDOWS.chars().nth(code as usize - 0x80),
            0 => None,
            _ => char::from_u32(code),
        };
        return Some((String::from(letter.unwrap_or('\u{FFFD}')), end + (bytes.get(end) == Some(&b';')) as usize));
    }
    let end = 1 + bytes[1..].iter().take(32).take_while(|byte| byte.is_ascii_alphanumeric()).count();
    let whole = bytes.get(end) == Some(&b';');
    if whole && let Some((letters, _)) = lookup(&text[1..end]) {
        return Some((letters.into(), end + 1));
    }
    // Старые мнемоники узнаются и без точки с запятой, даже если за ними сразу идёт слово: `&copyright` — это «©right».
    if attribute && matches!(bytes.get(end), Some(b'=')) {
        return None;
    }
    for size in (3..=end).rev() {
        if attribute && size != end {
            return None;
        }
        if let Some((letters, true)) = lookup(&text[1..size]) {
            return Some((letters.into(), size));
        }
    }
    None
}
fn lookup(name: &str) -> Option<(&'static str, bool)> {
    let bytes = ENTITIES.as_bytes();
    let (mut from, mut to) = (0, bytes.len());
    while from < to {
        let middle = (from + to) / 2;
        let start = bytes[..middle].iter().rposition(|byte| *byte == b'\n').map_or(0, |at| at + 1);
        let end = start + bytes[start..].iter().position(|byte| *byte == b'\n')?;
        let line = &ENTITIES[start..end];
        let size = line.find([' ', '!'])?;
        match line.as_bytes()[..size].cmp(name.as_bytes()) {
            core::cmp::Ordering::Equal => return Some((&line[size + 1..], line.as_bytes()[size] == b'!')),
            core::cmp::Ordering::Less => from = end + 1,
            core::cmp::Ordering::Greater => to = start,
        }
    }
    None
}
/// Имена, у которых в SVG есть большие буквы; HTML присылает их маленькими.
const SVG_NAMES: &str = " altGlyph animateMotion animateTransform clipPath feBlend feColorMatrix feComponentTransfer feComposite feDropShadow feFlood feFuncA \
    feFuncB feFuncG feFuncR feGaussianBlur feImage feMerge feMergeNode feMorphology feOffset feTurbulence foreignObject linearGradient radialGradient textPath \
    attributeName attributeType baseFrequency calcMode clipPathUnits edgeMode filterUnits glyphRef gradientTransform gradientUnits keyPoints keySplines keyTimes \
    lengthAdjust markerHeight markerUnits markerWidth maskContentUnits maskUnits numOctaves pathLength patternContentUnits patternTransform patternUnits \
    preserveAspectRatio primitiveUnits refX refY repeatCount repeatDur spreadMethod startOffset stdDeviation stitchTiles tableValues targetX targetY textLength \
    viewBox viewTarget xChannelSelector yChannelSelector zoomAndPan ";
fn svg_name(text: &str) -> &str {
    SVG_NAMES.split(' ').find(|name| name.eq_ignore_ascii_case(text)).filter(|name| !name.is_empty()).unwrap_or(text)
}

impl Parser {
    pub fn new(scripts: bool) -> Parser {
        Parser {
            input: String::new(),
            at: 0,
            later: VecDeque::new(),
            ended: false,
            closed: false,
            rests: false,
            mode: Mode::Start,
            open: Vec::new(),
            styles: Vec::new(),
            templates: Vec::new(),
            head: 0,
            form: 0,
            raw: n::empty,
            context: 0,
            skip_line: false,
            scripts,
            from_dom: false,
            document: DOCUMENT,
        }
    }
    /// Разобрать кусок HTML, который вставят внутрь `context`: получится фрагмент.
    pub fn fragment(dom: &mut Dom, text: &str, context: Id) -> Id {
        // Наблюдателям (`MutationObserver`) сборка куска не видна: они узнают о нём, когда он встанет в страницу целиком.
        let watched = core::mem::take(&mut dom.watched);
        let root = dom.fragment();
        let mut parser = Parser::new(true);
        parser.context = context;
        parser.open.push(root);
        let (tag, space) = (dom[context].tag, dom[context].space);
        if space == Space::Html {
            parser.raw = match tag {
                n::script | n::style | n::textarea | n::title | n::xmp | n::iframe | n::noembed | n::noframes => tag,
                _ => n::empty,
            };
        }
        if tag == n::template {
            parser.templates.push(Mode::Template);
        }
        parser.mode = parser.mode_for(dom);
        let mut up = context;
        while up != 0 {
            if dom[up].is(n::form) {
                parser.form = up;
                break;
            }
            up = dom[up].parent;
        }
        parser.feed(text);
        parser.close();
        // Скрипты из innerHTML не исполняются: так велит стандарт.
        while let Stop::Script(script) = parser.run(dom) {
            dom[script].flags |= crate::dom::flag::STARTED;
        }
        dom.watched = watched;
        root
    }
    pub fn feed(&mut self, text: &str) {
        if self.at > 0 {
            self.input.drain(..self.at);
            self.at = 0;
        }
        if self.later.is_empty() {
            self.input.push_str(text);
        } else {
            self.later.push_back(Packed::new(text.as_bytes()));
        }
    }
    /// Памяти мало: текст, до которого читать ещё далеко, сжать. Он занимает впятеро меньше.
    pub fn save_memory(&mut self) {
        const PART: usize = 32 << 10;
        let mut from = self.input.floor_char_boundary(self.at + PART);
        let mut parts = VecDeque::new();
        while from < self.input.len() {
            let to = self.input.floor_char_boundary(from + PART);
            parts.push_back(Packed::new(&self.input.as_bytes()[from..to]));
            from = to;
        }
        if !parts.is_empty() {
            self.input = self.input[self.at..self.input.floor_char_boundary(self.at + PART)].into();
            self.at = 0;
            self.closed = false;
            parts.append(&mut self.later);
            self.later = parts;
        }
    }
    /// `document.write`: текст встаёт туда, где сейчас читают.
    pub fn write(&mut self, text: &str) {
        self.input.insert_str(self.at, text);
    }
    pub fn close(&mut self) {
        self.ended = true;
        self.closed = self.later.is_empty();
    }
    /// Узлы, внутрь которых ещё будут что-то ставить.
    pub fn each_root(&self, run: &mut dyn FnMut(Id)) {
        self.open.iter().chain([&self.head, &self.form]).for_each(|id| run(*id));
        self.styles.iter().for_each(|id| run(*id));
    }
    fn html(&self, dom: &Dom) -> Id {
        dom.elements(self.document).next().unwrap_or(0)
    }
    pub fn run(&mut self, dom: &mut Dom) -> Stop {
        let start = dom.nodes.len();
        loop {
            if self.rests && dom.nodes.len() > start + 500 {
                return Stop::Rest;
            }
            let Some(token) = self.token(dom) else {
                if let Some(part) = self.later.pop_front() {
                    self.input.drain(..self.at);
                    self.at = 0;
                    self.input.push_str(&String::from_utf8_lossy(&part.whole()));
                    self.closed = self.ended && self.later.is_empty();
                    continue;
                }
                if self.closed {
                    self.finish(dom);
                    return Stop::End;
                }
                return Stop::More;
            };
            let script = self.take(dom, token);
            if script != 0 {
                return Stop::Script(script);
            }
        }
    }
    fn finish(&mut self, dom: &mut Dom) {
        if self.context == 0 && matches!(self.mode, Mode::Start | Mode::BeforeHead | Mode::Head | Mode::AfterHead) {
            self.ensure_body(dom);
        }
        self.open.clear();
        self.styles.clear();
    }

    // ───────── Слова HTML ─────────

    /// Следующий тег, текст или примечание. `None` — до конца куска он не поместился.
    fn token(&mut self, dom: &mut Dom) -> Option<Token> {
        if self.at >= self.input.len() {
            return None;
        }
        if self.raw != n::empty {
            return self.raw_token(dom);
        }
        let rest = &self.input[self.at..];
        if !rest.starts_with('<') {
            return self.text(rest.find('<').unwrap_or(rest.len()));
        }
        let bytes = rest.as_bytes();
        match bytes.get(1) {
            None if !self.closed => None,
            Some(b'!') => self.declaration(),
            Some(b'?') => {
                let end = rest.find('>');
                let (end, text) = (end.map_or(rest.len(), |end| end + 1), rest[1..end.unwrap_or(rest.len())].into());
                self.at += end;
                Some(Token::Comment(text))
            }
            Some(b'/') if bytes.get(2).is_some_and(u8::is_ascii_alphabetic) => {
                let end = self.tag_end(2)?;
                let rest = &self.input[self.at..];
                let size = 2 + rest[2..end].find(|letter: char| is_space(letter) || letter == '/' || letter == '>').unwrap_or(end - 2);
                let exact: String = rest[2..size].into();
                self.at += end;
                Some(Token::Close(dom.names.lower(&exact), exact))
            }
            Some(b'/') if bytes.len() > 2 => {
                // `</>` и `</5>` — мусор.
                let end = rest.find('>').map_or(rest.len(), |end| end + 1);
                self.at += end;
                Some(Token::Text(String::new()))
            }
            Some(b'/') if !self.closed => None,
            Some(byte) if byte.is_ascii_alphabetic() => {
                let end = self.tag_end(1)?;
                let tag = read_tag(&self.input[self.at + 1..self.at + end], dom);
                self.at += end;
                Some(Token::Open(tag))
            }
            _ => self.text(1 + rest[1..].find('<').unwrap_or(rest.len() - 1)),
        }
    }
    fn text(&mut self, size: usize) -> Option<Token> {
        let rest = &self.input[self.at..];
        let mut size = size;
        if size == rest.len() && !self.closed {
            // Конец куска мог разрезать мнемонику: её хвост придёт потом.
            if let Some(at) = rest.rfind('&')
                && size - at < 34
                && !rest[at..].contains(|letter: char| letter == ';' || is_space(letter))
            {
                size = at;
            }
            if size == 0 {
                return None;
            }
        }
        let text = unescape(&rest[..size], false);
        self.at += size;
        Some(Token::Text(text))
    }
    /// Где кончается тег: знак `>` внутри кавычек не считается.
    fn tag_end(&mut self, from: usize) -> Option<usize> {
        let rest = &self.input.as_bytes()[self.at..];
        let (mut quote, mut after_equals) = (0u8, false);
        for (at, byte) in rest.iter().enumerate().skip(from) {
            if quote != 0 {
                if *byte == quote {
                    quote = 0;
                }
                continue;
            }
            match byte {
                b'>' => return Some(at + 1),
                b'"' | b'\'' if after_equals => quote = *byte,
                b'=' => {
                    after_equals = true;
                    continue;
                }
                b' ' | b'\t' | b'\n' | b'\r' => continue,
                _ => {}
            }
            after_equals = false;
        }
        if self.closed {
            // Тег не закрыт до самого конца страницы: его бросают.
            self.at = self.input.len();
        }
        None
    }
    fn declaration(&mut self) -> Option<Token> {
        let rest = &self.input[self.at..];
        if let Some(text) = rest.strip_prefix("<!--") {
            if text.starts_with('>') || text.starts_with("->") {
                self.at += rest.find('>').unwrap_or(0) + 1;
                return Some(Token::Comment(String::new()));
            }
            let found = [text.find("-->").map(|at| (at, 3)), text.find("--!>").map(|at| (at, 4))].into_iter().flatten().min();
            let (size, skip) = match found {
                Some(found) => found,
                None if self.closed => (text.len(), 0),
                None => return None,
            };
            let comment = text[..size].into();
            self.at += 4 + size + skip;
            return Some(Token::Comment(comment));
        }
        if rest.len() < 9 && !self.closed {
            return None;
        }
        if let Some(text) = rest.strip_prefix("<![CDATA[") {
            let size = text.find("]]>");
            if size.is_none() && !self.closed {
                return None;
            }
            let data = text[..size.unwrap_or(text.len())].into();
            self.at += 9 + size.map_or(text.len(), |size| size + 3);
            return Some(Token::Text(data));
        }
        let end = match rest.find('>') {
            Some(end) => end,
            None if self.closed => rest.len(),
            None => return None,
        };
        let text: String = rest[2..end].into();
        self.at += (end + 1).min(rest.len());
        if text.len() >= 7 && text.is_char_boundary(7) && text[..7].eq_ignore_ascii_case("doctype") {
            let about = text[7..].trim().to_ascii_lowercase();
            let name = about.split(is_space).next().unwrap_or("").into();
            return Some(Token::Doctype(name, rules_of(&about)));
        }
        Some(Token::Comment(text))
    }
    /// Внутри `<script>` и ему подобных: всё до закрывающего тега — просто текст.
    fn raw_token(&mut self, dom: &mut Dom) -> Option<Token> {
        let name = dom.names.text(self.raw);
        let rest = &self.input[self.at..];
        let mut from = 0;
        let found = loop {
            let Some(at) = rest[from..].find("</").map(|at| at + from) else { break None };
            let after = at + 2 + name.len();
            if rest.len() >= after && rest.is_char_boundary(after) && rest[at + 2..after].eq_ignore_ascii_case(name) {
                match rest[after..].chars().next() {
                    Some('>' | '/') => break Some(at),
                    Some(letter) if is_space(letter) => break Some(at),
                    None if !self.closed => return None,
                    _ => {}
                }
            }
            from = at + 2;
        };
        match found {
            Some(0) => {
                let end = rest.find('>').map(|end| end + 1);
                if end.is_none() && !self.closed {
                    return None;
                }
                let tag = self.raw;
                self.at += end.unwrap_or(rest.len());
                if self.context == 0 || self.open.len() > 1 {
                    self.raw = n::empty;
                }
                Some(Token::Close(tag, String::new()))
            }
            None if !self.closed => None,
            _ => {
                let size = found.unwrap_or(rest.len());
                let decoded = matches!(self.raw, n::textarea | n::title);
                let text = if decoded { unescape(&rest[..size], false) } else { rest[..size].into() };
                self.at += size;
                Some(Token::Text(text))
            }
        }
    }

    // ───────── Дерево ─────────

    fn now(&self) -> Id {
        self.open.last().copied().unwrap_or(self.document)
    }
    fn now_is(&self, dom: &Dom, tag: Name) -> bool {
        dom[self.now()].is(tag)
    }
    /// Куда ставить новый узел. Всё, что попало в таблицу мимо ячеек, выносится перед ней.
    fn place(&self, dom: &Dom, outside: bool) -> (Id, Id) {
        let now = self.now();
        if outside && matches!(dom[now].tag, n::table | n::tbody | n::thead | n::tfoot | n::tr) && dom[now].space == Space::Html {
            let table = self.open.iter().rposition(|id| dom[*id].is(n::table));
            let template = self.open.iter().rposition(|id| dom[*id].is(n::template));
            if let Some(at) = template
                && table.is_none_or(|table| table < at)
            {
                return (dom.content(self.open[at]), 0);
            }
            if let Some(at) = table {
                let table = self.open[at];
                return if dom[table].parent != 0 { (dom[table].parent, table) } else { (self.open[at.saturating_sub(1)], 0) };
            }
        }
        let content = if dom[now].is(n::template) { dom.content(now) } else { 0 };
        (if content != 0 { content } else { now }, 0)
    }
    fn put(&self, dom: &mut Dom, node: Id, outside: bool) {
        let (parent, before) = self.place(dom, outside);
        dom.insert(parent, node, before);
    }
    fn add_text(&mut self, dom: &mut Dom, text: &str, outside: bool) {
        if text.is_empty() {
            return;
        }
        let (parent, before) = self.place(dom, outside);
        if parent == self.document {
            return;
        }
        let near = if before != 0 { dom[before].prev } else { dom[parent].last };
        if near != 0 && dom[near].is_text() {
            dom[near].text.push_str(text);
            dom.changes += 1;
            dom.reshape(parent);
            return;
        }
        let node = dom.text_node(text.into());
        dom.insert(parent, node, before);
    }
    fn new_element(&self, dom: &mut Dom, tag: &Tag, space: Space) -> Id {
        let name = if space == Space::Svg { dom.names.add(svg_name(&tag.exact.to_ascii_lowercase())) } else { tag.name };
        let id = dom.element(name, space);
        if name == n::script && self.context == 0 && self.document == DOCUMENT {
            dom[id].flags |= crate::dom::flag::PARSED;
        }
        for (name, value) in &tag.attrs {
            let name = if space == Space::Svg { dom.names.add(svg_name(name)) } else { dom.names.add(name) };
            if !dom[id].has_attr(name) {
                dom.set_attr(id, name, Some(value));
            }
        }
        id
    }
    fn push(&mut self, dom: &mut Dom, tag: &Tag) -> Id {
        let outside = matches!(self.mode, Mode::Table | Mode::TableBody | Mode::Row) && !matches!(tag.name, n::tbody | n::thead | n::tfoot | n::tr | n::td | n::th | n::caption | n::colgroup | n::col);
        let id = self.new_element(dom, tag, Space::Html);
        self.put(dom, id, outside);
        if !is_void(tag.name) {
            self.open.push(id);
        }
        id
    }
    /// Открыть элемент, которого в тексте нет, но который обязан быть.
    fn imply(&mut self, dom: &mut Dom, tag: Name) -> Id {
        self.push(dom, &Tag { name: tag, ..Tag::default() })
    }
    fn pop_to(&mut self, dom: &Dom, tag: Name) {
        while let Some(id) = self.open.pop() {
            if dom[id].is(tag) {
                break;
            }
        }
    }
    /// Открыт ли элемент — если смотреть изнутри и не заходить за границы: ячейку, кнопку, список.
    fn in_scope(&self, dom: &Dom, tag: Name, extra: &[Name]) -> bool {
        for id in self.open.iter().rev() {
            let node = &dom[*id];
            if node.is(tag) {
                return true;
            }
            let edge = matches!(node.tag, n::applet | n::caption | n::html | n::table | n::td | n::th | n::marquee | n::object | n::template | n::foreign_object | n::select);
            if node.kind != Kind::Element || edge || extra.contains(&node.tag) {
                return false;
            }
        }
        false
    }
    fn in_table(&self, dom: &Dom, tag: Name) -> bool {
        self.open.iter().rev().take_while(|id| !matches!(dom[**id].tag, n::html | n::table | n::template) || dom[**id].is(tag)).any(|id| dom[*id].is(tag))
    }
    /// Закрыть то, что закрывается само: `<li>`, `<p>`, `<option>`…
    fn close_implied(&mut self, dom: &Dom, except: Name) {
        while matches!(dom[self.now()].tag, n::dd | n::dt | n::li | n::optgroup | n::option | n::p | n::rb | n::rp | n::rt | n::rtc)
            && !self.now_is(dom, except)
            && dom[self.now()].kind == Kind::Element
        {
            self.open.pop();
        }
    }
    fn close_p(&mut self, dom: &Dom) {
        if self.in_scope(dom, n::p, &[n::button]) {
            self.close_implied(dom, n::p);
            self.pop_to(dom, n::p);
        }
    }
    /// Снова открыть `<b>`, `<a>` и прочее, что закрылось вместе с чужим блоком.
    fn reopen_styles(&mut self, dom: &mut Dom) {
        let mut from = self.styles.len();
        while from > 0 && self.styles[from - 1] != 0 && !self.open.contains(&self.styles[from - 1]) {
            from -= 1;
        }
        for at in from..self.styles.len() {
            let copy = dom.clone_node(self.styles[at], false);
            self.put(dom, copy, true);
            self.open.push(copy);
            self.styles[at] = copy;
        }
    }
    fn add_style(&mut self, dom: &Dom, id: Id) {
        // Больше трёх одинаковых подряд не хранят: иначе ошибка на странице растёт как снежный ком.
        let same = |other: Id| {
            let (a, b) = (&dom[id], &dom[other]);
            a.tag == b.tag && a.attrs.len() == b.attrs.len() && a.attrs.iter().all(|attr| b.attr(attr.name) == Some(&*attr.value))
        };
        let list: Vec<usize> = (0..self.styles.len()).rev().take_while(|at| self.styles[*at] != 0).filter(|at| same(self.styles[*at])).collect();
        if list.len() >= 3 {
            self.styles.remove(list[list.len() - 1]);
        }
        self.styles.push(id);
    }
    fn clear_styles(&mut self) {
        while let Some(id) = self.styles.pop() {
            if id == 0 {
                break;
            }
        }
    }
    /// Закрыть `</b>`, даже если внутри открылись блоки: их содержимое остаётся жирным там, где было, и перестаёт дальше.
    fn close_style(&mut self, dom: &mut Dom, tag: Name) {
        if self.now_is(dom, tag) && !self.styles.contains(&self.now()) {
            self.open.pop();
            return;
        }
        for _ in 0..8 {
            let Some(place) = self.styles.iter().rposition(|id| *id == 0 || dom[*id].tag == tag).filter(|at| self.styles[*at] != 0) else {
                return self.close_other(dom, tag);
            };
            let style = self.styles[place];
            let Some(at) = self.open.iter().position(|id| *id == style) else {
                self.styles.remove(place);
                return;
            };
            if !self.in_scope(dom, tag, &[]) {
                return;
            }
            let Some(block) = self.open[at + 1..].iter().position(|id| is_special(dom[*id].tag)).map(|index| at + 1 + index) else {
                self.open.truncate(at);
                self.styles.remove(place);
                return;
            };
            let (furthest, common) = (self.open[block], self.open[at - 1]);
            let (mut bookmark, mut last, mut index, mut inner) = (place, furthest, block, 0);
            loop {
                inner += 1;
                index -= 1;
                let node = self.open[index];
                if node == style {
                    break;
                }
                let listed = self.styles.iter().position(|id| *id == node);
                let Some(listed) = listed.filter(|_| inner <= 3) else {
                    if let Some(listed) = listed {
                        self.styles.remove(listed);
                        bookmark -= (listed < bookmark) as usize;
                    }
                    self.open.remove(index);
                    continue;
                };
                let copy = dom.clone_node(node, false);
                self.styles[listed] = copy;
                self.open[index] = copy;
                if last == furthest {
                    bookmark = listed + 1;
                }
                dom.append(copy, last);
                last = copy;
            }
            let held = core::mem::replace(&mut self.open, alloc::vec![common]);
            self.put(dom, last, true);
            self.open = held;
            let copy = dom.clone_node(style, false);
            while dom[furthest].first != 0 {
                let child = dom[furthest].first;
                dom.append(copy, child);
            }
            dom.append(furthest, copy);
            if let Some(at) = self.styles.iter().position(|id| *id == style) {
                self.styles.remove(at);
                bookmark -= (at < bookmark) as usize;
            }
            self.styles.insert(bookmark.min(self.styles.len()), copy);
            self.open.retain(|id| *id != style);
            let at = self.open.iter().position(|id| *id == furthest).unwrap_or(self.open.len() - 1);
            self.open.insert(at + 1, copy);
        }
    }
    fn close_other(&mut self, dom: &Dom, tag: Name) {
        for at in (1..self.open.len()).rev() {
            let node = &dom[self.open[at]];
            if node.is(tag) {
                self.close_implied(dom, tag);
                self.open.truncate(at.min(self.open.len()));
                return;
            }
            if is_special(node.tag) && node.space == Space::Html {
                return;
            }
        }
    }
    /// В каком месте мы оказались — по списку открытых элементов.
    fn mode_for(&self, dom: &Dom) -> Mode {
        for (index, id) in self.open.iter().enumerate().rev() {
            let id = if index == 0 && self.context != 0 { self.context } else { *id };
            if dom[id].space != Space::Html {
                continue;
            }
            match dom[id].tag {
                n::td | n::th if index > 0 => return Mode::Cell,
                n::tr => return Mode::Row,
                n::tbody | n::thead | n::tfoot => return Mode::TableBody,
                n::caption => return Mode::Caption,
                n::colgroup => return Mode::Columns,
                n::table => return Mode::Table,
                n::template => return self.templates.last().copied().unwrap_or(Mode::Body),
                n::head if index > 0 => return Mode::Head,
                n::body => return Mode::Body,
                n::html => return if self.head == 0 { Mode::BeforeHead } else { Mode::AfterHead },
                _ => {}
            }
        }
        Mode::Body
    }
    fn ensure_html(&mut self, dom: &mut Dom) {
        if self.mode == Mode::Start {
            self.imply(dom, n::html);
            self.mode = Mode::BeforeHead;
        }
    }
    fn ensure_head(&mut self, dom: &mut Dom) {
        self.ensure_html(dom);
        if self.mode == Mode::BeforeHead {
            self.head = self.imply(dom, n::head);
            self.mode = Mode::Head;
        }
    }
    fn leave_head(&mut self, dom: &mut Dom) {
        self.ensure_head(dom);
        if self.mode == Mode::Head {
            self.pop_to(dom, n::head);
            self.mode = Mode::AfterHead;
        }
    }
    fn ensure_body(&mut self, dom: &mut Dom) {
        self.leave_head(dom);
        if self.mode == Mode::AfterHead {
            self.imply(dom, n::body);
            self.mode = Mode::Body;
        }
    }
    /// Мы внутри SVG или MathML?
    fn foreign(&self, dom: &Dom) -> Space {
        let now = if self.open.len() == 1 && self.context != 0 { self.context } else { self.now() };
        let node = &dom[now];
        // Внутри foreignObject и подписей снова действует обычный HTML.
        if node.kind != Kind::Element || node.space == Space::Svg && matches!(node.tag, n::foreign_object | n::desc | n::title) || node.space == Space::Math && matches!(node.tag, n::mi | n::mo | n::mn | n::ms | n::mtext) {
            return Space::Html;
        }
        node.space
    }

    /// Принять очередное слово. Ответ — скрипт, который пора исполнить, или 0.
    fn take(&mut self, dom: &mut Dom, token: Token) -> Id {
        match token {
            Token::Text(text) => self.take_text(dom, text),
            Token::Comment(text) => {
                let node = dom.comment(text);
                match self.mode {
                    Mode::Start => dom.append(self.document, node),
                    Mode::AfterBody if self.context == 0 => {
                        let html = self.html(dom);
                        dom.append(html, node);
                    }
                    _ => self.put(dom, node, false),
                }
            }
            Token::Doctype(name, rules) => {
                if self.mode == Mode::Start && dom[self.document].first == 0 {
                    if self.document == DOCUMENT {
                        dom.set_rules(rules);
                    }
                    let node = dom.doctype(name);
                    dom.append(self.document, node);
                }
            }
            Token::Open(tag) => {
                self.skip_line = false;
                if self.mode == Mode::Start && dom[self.document].first == 0 && self.context == 0 && self.document == DOCUMENT {
                    dom.set_rules(2);
                }
                self.open_tag(dom, tag);
            }
            Token::Close(tag, exact) => return self.close_tag(dom, tag, &exact),
        }
        0
    }
    fn take_text(&mut self, dom: &mut Dom, text: String) {
        let mut text = text.as_str();
        if core::mem::take(&mut self.skip_line) {
            text = text.strip_prefix("\r\n").or_else(|| text.strip_prefix('\n')).unwrap_or(text);
        }
        let clean;
        if text.contains(['\r', '\0']) {
            clean = text.replace("\r\n", "\n").replace('\r', "\n").replace('\0', if self.foreign(dom) == Space::Html { "" } else { "\u{FFFD}" });
            text = &clean;
        }
        if text.is_empty() {
            return;
        }
        let blank = text.chars().all(is_space);
        if self.foreign(dom) != Space::Html || matches!(dom[self.now()].tag, n::script | n::style | n::textarea | n::title | n::xmp | n::iframe | n::noembed | n::noframes) {
            return self.add_text(dom, text, false);
        }
        match self.mode {
            Mode::Start | Mode::BeforeHead if blank => return,
            Mode::Head | Mode::AfterHead if blank => return self.add_text(dom, text, false),
            Mode::Start | Mode::BeforeHead | Mode::Head | Mode::AfterHead => {
                let from = text.find(|letter| !is_space(letter)).unwrap_or(0);
                text = &text[from..];
                self.ensure_body(dom);
            }
            Mode::Table | Mode::TableBody | Mode::Row if blank => return self.add_text(dom, text, false),
            Mode::Columns if blank => return self.add_text(dom, text, false),
            Mode::Columns => {
                self.pop_to(dom, n::colgroup);
                self.mode = Mode::Table;
            }
            Mode::AfterBody if !blank => self.mode = Mode::Body,
            _ => {}
        }
        self.reopen_styles(dom);
        self.add_text(dom, text, true);
    }
    fn open_foreign(&mut self, dom: &mut Dom, tag: &Tag, space: Space) {
        let id = self.new_element(dom, tag, space);
        self.put(dom, id, true);
        if !tag.empty {
            self.open.push(id);
        }
    }
    fn open_tag(&mut self, dom: &mut Dom, tag: Tag) {
        let space = self.foreign(dom);
        if space != Space::Html {
            let breaks = matches!(
                tag.name,
                n::b | n::big | n::blockquote | n::body | n::br | n::center | n::code | n::dd | n::div | n::dl | n::dt | n::em | n::embed | n::h1 | n::h2 | n::h3 | n::h4 | n::h5
                    | n::h6 | n::head | n::hr | n::i | n::img | n::li | n::listing | n::menu | n::meta | n::nobr | n::ol | n::p | n::pre | n::ruby | n::s | n::small | n::span
                    | n::strong | n::strike | n::sub | n::sup | n::table | n::tt | n::u | n::ul | n::var
            );
            if !breaks {
                return self.open_foreign(dom, &tag, space);
            }
            while self.open.len() > 1 && self.foreign(dom) != Space::Html {
                self.open.pop();
            }
        }
        match self.mode {
            Mode::Start | Mode::BeforeHead | Mode::Head | Mode::AfterHead => self.open_early(dom, tag),
            Mode::Table | Mode::TableBody | Mode::Row | Mode::Cell | Mode::Caption | Mode::Columns => self.open_in_table(dom, tag),
            Mode::Template => {
                let mode = match tag.name {
                    n::caption | n::colgroup | n::tbody | n::tfoot | n::thead => Mode::Table,
                    n::col => Mode::Columns,
                    n::tr => Mode::TableBody,
                    n::td | n::th => Mode::Row,
                    _ => Mode::Body,
                };
                self.mode = mode;
                if let Some(last) = self.templates.last_mut() {
                    *last = mode;
                }
                self.open_tag(dom, tag);
            }
            Mode::AfterBody => {
                self.mode = Mode::Body;
                self.open_body(dom, tag);
            }
            Mode::Body => self.open_body(dom, tag),
        }
    }
    fn merge_attrs(&self, dom: &mut Dom, id: Id, tag: &Tag) {
        for (name, value) in &tag.attrs {
            let name = dom.names.add(name);
            if id != 0 && !dom[id].has_attr(name) {
                dom.set_attr(id, name, Some(value));
            }
        }
    }
    fn open_early(&mut self, dom: &mut Dom, tag: Tag) {
        match tag.name {
            n::html => {
                if self.mode == Mode::Start {
                    self.push(dom, &tag);
                    self.mode = Mode::BeforeHead;
                } else {
                    self.merge_attrs(dom, self.html(dom), &tag);
                }
            }
            n::head => {
                self.ensure_html(dom);
                if self.mode == Mode::BeforeHead {
                    self.head = self.push(dom, &tag);
                    self.mode = Mode::Head;
                }
            }
            n::base | n::link | n::meta | n::script | n::style | n::title | n::noscript | n::noframes | n::template | n::bgsound | n::basefont => {
                if self.mode == Mode::AfterHead {
                    // Опоздавшие `<style>` и `<script>` всё равно относятся к голове страницы.
                    self.open.push(self.head);
                    self.open_head(dom, tag);
                    let head = self.head;
                    self.open.retain(|id| *id != head);
                } else {
                    self.ensure_head(dom);
                    self.open_head(dom, tag);
                }
            }
            n::body => {
                self.leave_head(dom);
                self.push(dom, &tag);
                self.mode = Mode::Body;
            }
            n::frameset => {
                self.leave_head(dom);
                self.push(dom, &tag);
                self.mode = Mode::Body;
            }
            _ => {
                self.ensure_body(dom);
                self.open_tag(dom, tag);
            }
        }
    }
    fn open_head(&mut self, dom: &mut Dom, tag: Tag) {
        let id = self.push(dom, &tag);
        match tag.name {
            n::script | n::style | n::title | n::noframes => self.raw = tag.name,
            n::template => {
                self.styles.push(0);
                self.templates.push(Mode::Template);
                self.mode = Mode::Template;
            }
            // Со скриптами содержимое `<noscript>` — просто текст, которого не видно.
            n::noscript if self.scripts => self.raw = n::noscript,
            _ => {}
        }
        let _ = id;
    }
    fn open_body(&mut self, dom: &mut Dom, tag: Tag) {
        let name = tag.name;
        if closes_p(name) && !(name == n::table && dom.quirks) {
            self.close_p(dom);
        }
        match name {
            n::html => return self.merge_attrs(dom, self.html(dom), &tag),
            n::body => return self.merge_attrs(dom, dom.part_of(self.document, n::body), &tag),
            n::head | n::frameset | n::caption | n::col | n::colgroup | n::tbody | n::td | n::tfoot | n::th | n::thead | n::tr => return,
            n::frame => {}
            n::base | n::link | n::meta | n::script | n::style | n::title | n::template | n::noframes => return self.open_head(dom, tag),
            _ if is_heading(name) => {
                self.close_p(dom);
                if is_heading(dom[self.now()].tag) {
                    self.open.pop();
                }
            }
            n::pre | n::listing => self.skip_line = !self.from_dom,
            n::form => {
                if self.form != 0 && !self.open.iter().any(|id| dom[*id].is(n::template)) {
                    return;
                }
                self.form = self.push(dom, &tag);
                return;
            }
            n::li => {
                self.close_item(dom, &[n::li]);
                self.close_p(dom);
            }
            n::dd | n::dt => {
                self.close_item(dom, &[n::dd, n::dt]);
                self.close_p(dom);
            }
            n::plaintext => {
                self.push(dom, &tag);
                self.raw = n::plaintext;
                return;
            }
            n::button => {
                if self.in_scope(dom, n::button, &[]) {
                    self.close_implied(dom, n::empty);
                    self.pop_to(dom, n::button);
                }
                self.reopen_styles(dom);
            }
            // В исходном HTML новая ссылка завершает предыдущую. В DOM скрипт может
            // вставить ссылку прямо в другую. В копии закрывающие теги уже расставлены.
            n::a if !self.from_dom => {
                let open = self.styles.iter().rev().take_while(|id| **id != 0).copied().find(|id| dom[*id].tag == n::a);
                if let Some(old) = open {
                    self.close_style(dom, n::a);
                    self.styles.retain(|id| *id != old);
                    self.open.retain(|id| *id != old);
                }
                self.reopen_styles(dom);
                let id = self.push(dom, &tag);
                return self.add_style(dom, id);
            }
            _ if is_style(name) => {
                self.reopen_styles(dom);
                if name == n::nobr && self.in_scope(dom, n::nobr, &[]) {
                    self.close_style(dom, n::nobr);
                    self.reopen_styles(dom);
                }
                let id = self.push(dom, &tag);
                return self.add_style(dom, id);
            }
            n::applet | n::marquee | n::object => {
                self.reopen_styles(dom);
                self.push(dom, &tag);
                return self.styles.push(0);
            }
            n::table => {
                self.push(dom, &tag);
                self.mode = Mode::Table;
                return;
            }
            n::image => {
                let tag = Tag { name: n::img, exact: "img".into(), ..tag };
                self.reopen_styles(dom);
                self.push(dom, &tag);
                return;
            }
            n::textarea => {
                self.push(dom, &tag);
                self.skip_line = true;
                self.raw = n::textarea;
                return;
            }
            n::xmp | n::iframe | n::noembed => {
                self.push(dom, &tag);
                self.raw = name;
                return;
            }
            n::noscript if self.scripts => {
                self.push(dom, &tag);
                self.raw = n::noscript;
                return;
            }
            n::select => {
                if self.open.iter().any(|id| dom[*id].is(n::select)) {
                    return self.pop_to(dom, n::select);
                }
                self.reopen_styles(dom);
            }
            n::option | n::optgroup => {
                if self.now_is(dom, n::option) {
                    self.open.pop();
                }
                if name == n::optgroup && self.now_is(dom, n::optgroup) {
                    self.open.pop();
                }
                self.reopen_styles(dom);
            }
            n::rb | n::rtc | n::rp | n::rt => {
                if self.in_scope(dom, n::ruby, &[]) {
                    self.close_implied(dom, if matches!(name, n::rp | n::rt) { n::rtc } else { n::empty });
                }
            }
            n::svg | n::math => {
                self.reopen_styles(dom);
                return self.open_foreign(dom, &tag, if name == n::svg { Space::Svg } else { Space::Math });
            }
            _ if closes_p(name) => {}
            _ => self.reopen_styles(dom),
        }
        self.push(dom, &tag);
    }
    /// `<li>` закрывает прошлый `<li>`, если тот в этом же списке.
    fn close_item(&mut self, dom: &Dom, tags: &[Name]) {
        for at in (1..self.open.len()).rev() {
            let tag = dom[self.open[at]].tag;
            if tags.contains(&tag) {
                self.close_implied(dom, tag);
                self.open.truncate(at);
                return;
            }
            if is_special(tag) && !matches!(tag, n::address | n::div | n::p) {
                return;
            }
        }
    }
    fn open_in_table(&mut self, dom: &mut Dom, tag: Tag) {
        let name = tag.name;
        // Новая строка, ячейка или таблица закрывает всё, что было открыто глубже.
        let level = match name {
            n::caption | n::colgroup | n::tbody | n::tfoot | n::thead => 1,
            n::col => 1,
            n::tr => 2,
            n::td | n::th => 3,
            _ => 0,
        };
        if level == 0 {
            return match self.mode {
                Mode::Cell | Mode::Caption => self.open_body(dom, tag),
                Mode::Columns => {
                    if name == n::template {
                        return self.open_head(dom, tag);
                    }
                    self.pop_to(dom, n::colgroup);
                    self.mode = Mode::Table;
                    self.open_in_table(dom, tag);
                }
                _ => match name {
                    n::table => {
                        self.close_tag(dom, n::table, "table");
                        self.open_tag(dom, tag);
                    }
                    n::style | n::script | n::template => self.open_head(dom, tag),
                    n::input if tag.attrs.iter().any(|(name, value)| name == "type" && value.eq_ignore_ascii_case("hidden")) => {
                        let id = self.new_element(dom, &tag, Space::Html);
                        self.put(dom, id, false);
                    }
                    n::form => {
                        if self.form == 0 {
                            let id = self.new_element(dom, &tag, Space::Html);
                            self.put(dom, id, false);
                            self.form = id;
                        }
                    }
                    _ => self.open_body(dom, tag),
                },
            };
        }
        if matches!(self.mode, Mode::Cell | Mode::Caption | Mode::Columns) && !(self.mode == Mode::Columns && name == n::col) {
            let inside = match self.mode {
                Mode::Cell => [n::td, n::th].into_iter().find(|tag| self.in_table(dom, *tag)),
                Mode::Caption => Some(n::caption),
                _ => Some(n::colgroup),
            };
            let Some(inside) = inside else { return };
            self.close_implied(dom, n::empty);
            if !self.in_table(dom, inside) {
                return;
            }
            self.pop_to(dom, inside);
            if self.mode != Mode::Columns {
                self.clear_styles();
            }
            self.mode = if self.mode == Mode::Cell { Mode::Row } else { Mode::Table };
        }
        if self.mode == Mode::Row && level < 3 {
            if !self.in_table(dom, n::tr) {
                return;
            }
            self.pop_to(dom, n::tr);
            self.mode = Mode::TableBody;
        }
        if self.mode == Mode::TableBody && level < 2 {
            while self.open.len() > 1 && !matches!(dom[self.now()].tag, n::tbody | n::thead | n::tfoot | n::template | n::html | n::table) {
                self.open.pop();
            }
            if matches!(dom[self.now()].tag, n::tbody | n::thead | n::tfoot) {
                self.open.pop();
            }
            self.mode = Mode::Table;
        }
        while self.open.len() > 1 && self.mode == Mode::Table && !matches!(dom[self.now()].tag, n::table | n::template | n::html) {
            self.open.pop();
        }
        if self.mode == Mode::Table && level >= 2 {
            self.imply(dom, n::tbody);
            self.mode = Mode::TableBody;
        }
        if self.mode == Mode::TableBody && level == 3 {
            self.imply(dom, n::tr);
            self.mode = Mode::Row;
        }
        if name == n::col && self.mode == Mode::Table {
            self.imply(dom, n::colgroup);
            self.mode = Mode::Columns;
        }
        self.push(dom, &tag);
        self.mode = match name {
            n::caption => Mode::Caption,
            n::colgroup | n::col => Mode::Columns,
            n::tbody | n::tfoot | n::thead => Mode::TableBody,
            n::tr => Mode::Row,
            _ => Mode::Cell,
        };
        if matches!(name, n::caption | n::td | n::th) {
            self.styles.push(0);
        }
    }
    fn close_tag(&mut self, dom: &mut Dom, tag: Name, exact: &str) -> Id {
        let now = self.now();
        if self.foreign(dom) != Space::Html || dom[now].space != Space::Html {
            for at in (1..self.open.len()).rev() {
                let node = &dom[self.open[at]];
                if node.space == Space::Html {
                    break;
                }
                if dom.names.text(node.tag).eq_ignore_ascii_case(exact) {
                    self.open.truncate(at);
                    return 0;
                }
            }
            if dom[now].space != Space::Html && !matches!(tag, n::br | n::p) {
                return 0;
            }
        }
        match tag {
            n::script | n::style | n::title | n::textarea | n::xmp | n::iframe | n::noembed | n::noframes | n::noscript if dom[now].is(tag) => {
                if self.open.len() > 1 || self.context == 0 {
                    self.open.pop();
                }
                return if tag == n::script { now } else { 0 };
            }
            n::template => {
                if self.open.iter().any(|id| dom[*id].is(n::template)) {
                    self.close_implied(dom, n::empty);
                    self.pop_to(dom, n::template);
                    self.clear_styles();
                    self.templates.pop();
                    self.mode = self.mode_for(dom);
                }
                return 0;
            }
            _ => {}
        }
        match { self.mode } {
            Mode::Start | Mode::BeforeHead | Mode::Head | Mode::AfterHead => {
                match tag {
                    n::head => self.leave_head(dom),
                    n::body | n::html | n::br => {
                        self.ensure_body(dom);
                        return self.close_tag(dom, tag, exact);
                    }
                    _ => {}
                }
                return 0;
            }
            Mode::Table | Mode::TableBody | Mode::Row | Mode::Cell | Mode::Caption | Mode::Columns if self.close_in_table(dom, tag) => return 0,
            _ => {}
        }
        match tag {
            n::body | n::html => {
                if self.in_scope(dom, n::body, &[]) {
                    self.mode = Mode::AfterBody;
                }
            }
            n::p => {
                if !self.in_scope(dom, n::p, &[n::button]) {
                    self.imply(dom, n::p);
                }
                self.close_p(dom);
            }
            n::br => {
                self.reopen_styles(dom);
                self.imply(dom, n::br);
            }
            n::form => {
                let form = core::mem::take(&mut self.form);
                if self.open.contains(&form) {
                    self.close_implied(dom, n::empty);
                    self.open.retain(|id| *id != form);
                }
            }
            n::li | n::dd | n::dt => {
                if self.in_scope(dom, tag, if tag == n::li { &[n::ol, n::ul] } else { &[] }) {
                    self.close_implied(dom, tag);
                    self.pop_to(dom, tag);
                }
            }
            _ if is_heading(tag) => {
                if [n::h1, n::h2, n::h3, n::h4, n::h5, n::h6].iter().any(|tag| self.in_scope(dom, *tag, &[])) {
                    self.close_implied(dom, n::empty);
                    while let Some(id) = self.open.pop() {
                        if is_heading(dom[id].tag) {
                            break;
                        }
                    }
                }
            }
            _ if is_style(tag) => self.close_style(dom, tag),
            n::applet | n::marquee | n::object => {
                if self.in_scope(dom, tag, &[]) {
                    self.close_implied(dom, n::empty);
                    self.pop_to(dom, tag);
                    self.clear_styles();
                }
            }
            n::select => {
                if self.open.iter().any(|id| dom[*id].is(n::select)) {
                    self.pop_to(dom, n::select);
                }
            }
            _ if closes_p(tag) || matches!(tag, n::button) => {
                if self.in_scope(dom, tag, &[]) {
                    self.close_implied(dom, n::empty);
                    self.pop_to(dom, tag);
                }
            }
            _ => self.close_other(dom, tag),
        }
        0
    }
    /// Закрывающие теги таблицы. `false` — тег не табличный.
    fn close_in_table(&mut self, dom: &mut Dom, tag: Name) -> bool {
        let level = match tag {
            n::table => 0,
            n::tbody | n::thead | n::tfoot | n::caption | n::colgroup => 1,
            n::tr => 2,
            n::td | n::th => 3,
            n::body | n::html | n::col => return true,
            _ => return false,
        };
        if !self.in_table(dom, tag) {
            return true;
        }
        if matches!(self.mode, Mode::Cell | Mode::Caption) {
            self.close_implied(dom, n::empty);
            self.clear_styles();
        }
        self.pop_to(dom, tag);
        self.mode = match level {
            0 => self.mode_for(dom),
            1 => Mode::Table,
            2 => Mode::TableBody,
            _ => Mode::Row,
        };
        true
    }
}
/// Имя и атрибуты: всё между `<` и `>`.
fn read_tag(text: &str, dom: &mut Dom) -> Tag {
    let text = text.strip_suffix('>').unwrap_or(text);
    let size = text.find(|letter: char| is_space(letter) || letter == '/').unwrap_or(text.len());
    let mut tag = Tag { name: dom.names.lower(&text[..size]), exact: text[..size].into(), attrs: Vec::new(), empty: false };
    let mut rest = &text[size..];
    loop {
        rest = rest.trim_start_matches(is_space);
        if let Some(after) = rest.strip_prefix('/') {
            tag.empty = after.trim_start_matches(is_space).is_empty();
            rest = after;
            continue;
        }
        if rest.is_empty() {
            return tag;
        }
        // Имя может начинаться и со знака `=`: это ошибка, но такой атрибут есть.
        let size = rest[1..].find(|letter: char| is_space(letter) || letter == '=' || letter == '/').map_or(rest.len(), |at| at + 1);
        let size = if rest.is_char_boundary(size) { size } else { rest.len() };
        let name = rest[..size].to_ascii_lowercase();
        rest = rest[size..].trim_start_matches(is_space);
        let mut value = "";
        if let Some(after) = rest.strip_prefix('=') {
            rest = after.trim_start_matches(is_space);
            let quote = rest.chars().next().filter(|letter| matches!(letter, '"' | '\''));
            let (part, tail) = match quote {
                Some(quote) => {
                    let end = rest[1..].find(quote).map_or(rest.len(), |at| at + 1);
                    (&rest[1..end], &rest[(end + 1).min(rest.len())..])
                }
                None => rest.split_at(rest.find(is_space).unwrap_or(rest.len())),
            };
            (value, rest) = (part, tail);
        }
        if !tag.attrs.iter().any(|(old, _)| *old == name) {
            tag.attrs.push((name, unescape(value, true)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(text: &str) -> String {
        let mut dom = Dom::default();
        let mut parser = Parser::new(true);
        // По одной букве: так проверяется, что разрезать страницу можно где угодно.
        for letter in text.chars() {
            parser.feed(letter.encode_utf8(&mut [0; 4]));
            while let Stop::Script(_) = parser.run(&mut dom) {}
        }
        parser.close();
        while parser.run(&mut dom) != Stop::End {}
        dom.inner_html(DOCUMENT)
    }
    fn body(text: &str) -> String {
        let page = page(&alloc::format!("<!DOCTYPE html>{text}"));
        page.strip_prefix("<!DOCTYPE html><html><head></head><body>").and_then(|text| text.strip_suffix("</body></html>")).map(String::from).unwrap_or(page)
    }
    #[test]
    fn builds_the_same_tree_as_other_browsers() {
        for (text, want) in [
            ("<p>one<p>two", "<p>one</p><p>two</p>"),
            ("<ul><li>a<li>b<ul><li>c</ul><li>d</ul>", "<ul><li>a</li><li>b<ul><li>c</li></ul></li><li>d</li></ul>"),
            ("<b>1<p>2</b>3</p>", "<b>1</b><p><b>2</b>3</p>"),
            ("<p>1<b>2<i>3</b>4</i>5</p>", "<p>1<b>2<i>3</i></b><i>4</i>5</p>"),
            ("<a href=1>x<a href=2>y", "<a href=\"1\">x</a><a href=\"2\">y</a>"),
            ("<table><tr><td>1<td>2<tr><td>3</table>", "<table><tbody><tr><td>1</td><td>2</td></tr><tr><td>3</td></tr></tbody></table>"),
            ("<table>text<tr><td>1</table>", "text<table><tbody><tr><td>1</td></tr></tbody></table>"),
            ("a &amp; b &lt;c&gt; &copy &nbsp;&#1071;&#x44F;&notin;&unknown;", "a &amp; b &lt;c&gt; © &nbsp;Яя∉&amp;unknown;"),
            ("<img src=a.png alt='x > y'>z", "<img src=\"a.png\" alt=\"x &gt; y\">z"),
            ("<div title=\"a&copy=1&amp;b\">", "<div title=\"a&amp;copy=1&amp;b\"></div>"),
            ("<svg viewbox='0 0 1 1'><lineargradient/><path d=m0/></svg>q", "<svg viewBox=\"0 0 1 1\"><linearGradient></linearGradient><path d=\"m0/\"></path></svg>q"),
            ("<select><option>1<option selected>2</select>", "<select><option>1</option><option selected=\"\">2</option></select>"),
            ("<textarea>\n<b>&lt;</textarea>", "<textarea>&lt;b&gt;&lt;</textarea>"),
            ("<script>if (a<b) '</div>'</script>x", "<html><head><script>if (a<b) '</div>'</script></head><body>x</body></html>"),
            ("<!-- a -- b --><p>", "<!-- a -- b --><html><head></head><body><p></p></body></html>"),
            ("<h1>a<h2>b</h2>", "<h1>a</h1><h2>b</h2>"),
            ("<button>a<button>b", "<button>a</button><button>b</button>"),
            ("<dl><dt>a<dd>b<dt>c</dl>", "<dl><dt>a</dt><dd>b</dd><dt>c</dt></dl>"),
            ("<div></p>x</br>", "<div><p></p>x<br></div>"),
            ("<template><tr><td>1</template>", "<html><head><template><tr><td>1</td></tr></template></head><body></body></html>"),
        ] {
            let got = body(text);
            assert_eq!(got.strip_prefix("<!DOCTYPE html>").unwrap_or(&got), want, "{text}");
        }
        assert_eq!(page("x"), "<html><head></head><body>x</body></html>");
    }
}
