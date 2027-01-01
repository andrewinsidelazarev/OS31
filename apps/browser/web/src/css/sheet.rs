//! Таблица стилей: текст CSS → правила.
use super::{
    props::{self, Prop},
    select::{self, Part, Selector, Test},
    token::{Token, Tokens},
    value::{self, Unit, Val},
};
use js::packed::{BLOCK, Packed, Shelf, Store};

use crate::{
    names::{Name, Names, n},
    url::Url,
};
use alloc::{collections::BTreeMap, format, rc::Rc, string::String, vec::Vec};
use core::cell::RefCell;

/// Свойство с именем на `--`: его придумала сама страница.
pub const CUSTOM: Prop = Prop(u16::MAX);
#[derive(Clone, Debug)]
pub struct Decl {
    pub prop: Prop,
    /// Имя своего свойства страницы.
    pub name: Name,
    pub important: bool,
    pub val: Val,
}
pub type Block = Rc<[Decl]>;
/// Правило: какие элементы и какие им объявления. Больших частей здесь нет, одни номера: на иных сайтах правил пятнадцать тысяч.
pub struct Rule {
    /// Где в общем списке таблицы начинаются условия и сколько их.
    tests: u32,
    count: u16,
    pub part: Part,
    /// Вес: что важнее при споре правил.
    pub weight: u32,
    /// Номер объявлений в `Sheet::blocks`.
    pub block: u32,
    /// Слой (`@layer`): чем больше, тем важнее; правила вне слоёв важнее всех.
    pub layer: u16,
    /// Номер условия (`@media`); 0 — действует всегда.
    pub cond: u16,
}
pub struct Cond {
    /// Условие, внутри которого стоит это.
    pub up: u16,
    pub text: String,
}
pub struct Face {
    pub family: String,
    pub sources: Vec<String>,
    pub weight: (f32, f32),
    pub italic: bool,
    /// Какие знаки есть в файле: пары «от — до»; пусто — любые.
    pub range: Vec<(u32, u32)>,
}
/// Кадры анимации: место от 0 до 1 и номер объявлений.
pub type Frames = Vec<(f32, u32)>;
/// Объявления всех правил таблицы.
///
/// Страница пользуется хорошо если десятой частью своей таблицы: остальное написано для других страниц того же сайта. Поэтому до поры объявления
/// лежат так, как пришли, — текстом, а разбираются, когда правило впервые кому-нибудь подойдёт. Экономятся и память, и время.
#[derive(Default)]
pub struct Blocks {
    /// Текст всей таблицы. Когда памяти мало, он уходит: если такой же лежит на диске — целиком, если нет — сжимается.
    text: RefCell<Store>,
    kept: u64,
    /// Объявления, которых одним куском в тексте нет: между ними стояли вложенные правила.
    own: String,
    /// Где начинаются и сколько занимают каждые объявления; `OWN` у начала — искать в `own`.
    spans: Vec<(u32, u32)>,
    /// Уже разобранные.
    ready: RefCell<BTreeMap<u32, Block>>,
}
const OWN: u32 = 1 << 31;
#[derive(Default)]
pub struct Sheet {
    pub rules: Vec<Rule>,
    tests: Vec<Test>,
    blocks: Blocks,
    pub conds: Vec<Cond>,
    pub faces: Vec<Face>,
    pub frames: Vec<(Name, Frames)>,
    pub imports: Vec<(String, String)>,
    /// Адрес самой таблицы: от него считаются адреса картинок.
    pub base: Option<Url>,
}
impl Sheet {
    /// Пустая таблица с этого адреса.
    pub fn at(base: Url) -> Sheet {
        Sheet { base: Some(base), ..Sheet::default() }
    }
    /// Условия правила.
    pub fn tests(&self, rule: &Rule) -> &[Test] {
        &self.tests[rule.tests as usize..][..rule.count as usize]
    }
    /// Объявления по номеру. `names` — имена своих свойств страницы.
    pub fn block(&self, number: u32, names: &mut Names, shelf: &mut Shelf) -> Block {
        if let Some(block) = self.blocks.ready.borrow().get(&number) {
            return block.clone();
        }
        let mut decls = Vec::new();
        let (from, size) = self.blocks.spans[number as usize];
        let text = self.blocks.text.borrow();
        let bytes = if from & OWN != 0 {
            let from = (from & !OWN) as usize;
            self.blocks.own.as_bytes()[from..from + size as usize].into()
        } else {
            text.part(shelf, from as usize, (from + size) as usize)
        };
        let mut tokens = Tokens::new(core::str::from_utf8(&bytes).unwrap_or(""));
        while !tokens.at_end() {
            declaration(tokens.until(";"), names, &|url| self.full(url), &mut decls);
            tokens.next();
        }
        let block: Block = decls.into();
        self.blocks.ready.borrow_mut().insert(number, block.clone());
        block
    }
    /// Весь текст таблицы.
    pub fn text(&self, shelf: &mut Shelf) -> String {
        let text = self.blocks.text.borrow();
        String::from_utf8_lossy(&text.part(shelf, 0, text.len())).into_owned()
    }
    /// Памяти мало: разобранное можно разобрать ещё раз, а текст — прочитать с диска.
    pub fn save_memory(&self) {
        self.blocks.ready.borrow_mut().clear();
        let mut text = self.blocks.text.borrow_mut();
        if let Store::Whole(whole) = &*text && whole.len() >= BLOCK {
            *text = if self.blocks.kept != 0 { Store::Away(self.blocks.kept, whole.len()) } else { Store::Packed(Packed::new(whole)) };
        }
    }
    fn full(&self, url: &str) -> String {
        Url::parse(url, self.base.as_ref()).map_or_else(|| url.into(), |url| url.text())
    }
}
pub struct Reader<'a> {
    pub names: &'a mut Names,
    pub sheet: Sheet,
    /// Имена слоёв в порядке появления — общие для всех таблиц страницы.
    pub layers: &'a mut Vec<String>,
    /// Где в памяти лежит текст таблицы, пока его читают: по адресу куска видно его место в тексте.
    pub start: usize,
    pub size: usize,
}
pub const NO_LAYER: u16 = u16::MAX;

impl Reader<'_> {
    /// `kept` — номер, под которым такой же текст лежит на диске; 0 — его там нет.
    pub fn read(mut self, text: String, kept: u64) -> Sheet {
        (self.start, self.size) = (text.as_ptr() as usize, text.len());
        self.rules(text.trim_start_matches('\u{FEFF}'), 0, NO_LAYER, None);
        let sheet = &mut self.sheet;
        (sheet.blocks.text, sheet.blocks.kept) = (RefCell::new(Store::Whole(text.into_bytes())), kept);
        sheet.rules.shrink_to_fit();
        sheet.tests.shrink_to_fit();
        sheet.blocks.own.shrink_to_fit();
        sheet.blocks.spans.shrink_to_fit();
        self.sheet
    }
    /// Запомнить объявления; ответ — их номер.
    fn add(&mut self, text: &str) -> u32 {
        let blocks = &mut self.sheet.blocks;
        let place = (text.as_ptr() as usize).wrapping_sub(self.start);
        let from = if place < self.size {
            place as u32
        } else {
            blocks.own.push_str(text);
            (blocks.own.len() - text.len()) as u32 | OWN
        };
        blocks.spans.push((from, text.len() as u32));
        blocks.spans.len() as u32 - 1
    }
    /// Записать правило для каждого селектора из списка; объявления у них общие.
    fn put(&mut self, list: Vec<Selector>, body: &str, cond: u16, layer: u16) {
        // Часть элемента, которой здесь нет, никто не нарисует.
        let list = list.into_iter().filter(|selector| selector.part != Part::Other && selector.tests.len() < 1 << 16);
        let mut block = None;
        for selector in list {
            let block = *block.get_or_insert_with(|| self.add(body));
            let (tests, count) = (self.sheet.tests.len() as u32, selector.tests.len() as u16);
            self.sheet.tests.extend(selector.tests);
            self.sheet.rules.push(Rule { tests, count, part: selector.part, weight: selector.weight, block, layer, cond });
        }
    }
    fn rules(&mut self, text: &str, cond: u16, layer: u16, up: Option<&str>) {
        let mut tokens = Tokens::new(text);
        loop {
            tokens.space();
            let before = tokens.at;
            match tokens.next() {
                Token::End => return,
                Token::At(name) => {
                    let name = name.to_ascii_lowercase();
                    self.at_rule(&name, &mut tokens, cond, layer, up);
                }
                // Старые знаки `<!--` и `-->` в CSS ничего не значат.
                Token::Sign('<') if tokens.rest().starts_with("!--") => tokens.at += 3,
                Token::Sign(';') => {}
                _ => {
                    tokens.at = before;
                    if tokens.rest().starts_with("-->") {
                        tokens.at += 3;
                        continue;
                    }
                    let head = tokens.until("{").trim();
                    if !tokens.eat('{') {
                        // Лишняя закрывающая скобка: пропускаем её.
                        if tokens.next() == Token::End {
                            return;
                        }
                        continue;
                    }
                    let body = tokens.inside();
                    self.rule(head, body, cond, layer, up);
                }
            }
        }
    }
    fn rule(&mut self, head: &str, body: &str, cond: u16, layer: u16, up: Option<&str>) {
        // Правило внутри правила: `&` — это внешний селектор.
        let nested;
        let head = match up {
            Some(up) => {
                let mut tokens = Tokens::new(head);
                let mut parts = Vec::new();
                loop {
                    let one = tokens.until(",").trim();
                    parts.push(if one.contains('&') { one.replace('&', &format!(":is({up})")) } else { format!(":is({up}) {one}") });
                    if !tokens.eat(',') {
                        break;
                    }
                }
                nested = parts.join(",");
                nested.as_str()
            }
            None => head,
        };
        let Some(list) = select::parse_list(head, self.names) else { return };
        if !body.contains('{') {
            // Обычное правило, без вложенных.
            if !body.trim().is_empty() {
                self.put(list, body.trim(), cond, layer);
            }
            return;
        }
        let (decls, inner) = split(body);
        if !decls.is_empty() {
            self.put(list, &decls, cond, layer);
        }
        for (inner_head, inner_body) in inner {
            if let Some(name) = inner_head.strip_prefix('@') {
                let (name, about) = name.split_at(name.find(|letter: char| !letter.is_ascii_alphanumeric() && letter != '-').unwrap_or(name.len()));
                let name = name.to_ascii_lowercase();
                self.group(&name, about.trim(), inner_body, cond, layer, Some(head));
            } else {
                self.rule(inner_head, inner_body, cond, layer, Some(head));
            }
        }
    }
    fn at_rule(&mut self, name: &str, tokens: &mut Tokens, cond: u16, layer: u16, up: Option<&str>) {
        let head = tokens.until(";{").trim();
        if !tokens.eat('{') {
            tokens.eat(';');
            match name {
                "import" => {
                    let mut words = Tokens::new(head);
                    if let Token::Url(url) | Token::Text(url) = words.word() {
                        self.sheet.imports.push((self.sheet.full(&url), words.rest().trim().into()));
                    }
                }
                "layer" => head.split(',').for_each(|one| {
                    self.layer(one.trim(), layer);
                }),
                _ => {}
            }
            return;
        }
        let body = tokens.inside();
        self.group(name, head, body, cond, layer, up);
    }
    /// Номер слоя по имени; вложенный слой — часть внешнего.
    fn layer(&mut self, name: &str, up: u16) -> u16 {
        let mut full = if up == NO_LAYER { String::new() } else { format!("{}.", self.layers[up as usize]) };
        if name.is_empty() { full.push_str(&format!("#{}", self.layers.len())) } else { full.push_str(name) }
        match self.layers.iter().position(|one| *one == full) {
            Some(at) => at as u16,
            None => {
                self.layers.push(full);
                self.layers.len() as u16 - 1
            }
        }
    }
    fn group(&mut self, name: &str, head: &str, body: &str, cond: u16, layer: u16, up: Option<&str>) {
        // Внутри правила `@media { color: red }` — это объявления внешнего селектора.
        let inside = |me: &mut Self, cond: u16, layer: u16| match up {
            Some(_) => me.rule_body(body, cond, layer, up),
            None => me.rules(body, cond, layer, None),
        };
        match name {
            "media" => {
                self.sheet.conds.push(Cond { up: cond, text: head.into() });
                let cond = self.sheet.conds.len() as u16;
                inside(self, cond, layer);
            }
            "supports" if supports(head, self.names) => inside(self, cond, layer),
            "layer" => {
                let layer = self.layer(head, layer);
                inside(self, cond, layer);
            }
            "scope" | "starting-style" | "document" | "-moz-document" => {}
            "font-face" => self.face(body),
            "keyframes" | "-webkit-keyframes" | "-moz-keyframes" => self.keyframes(head, body),
            _ => {}
        }
    }
    fn rule_body(&mut self, body: &str, cond: u16, layer: u16, up: Option<&str>) {
        let Some(up) = up else { return };
        let (decls, inner) = split(body);
        if !decls.is_empty()
            && let Some(list) = select::parse_list(up, self.names)
        {
            self.put(list, &decls, cond, layer);
        }
        for (head, body) in inner {
            self.rule(head, body, cond, layer, Some(up));
        }
    }
    fn keyframes(&mut self, name: &str, body: &str) {
        let mut frames: Frames = Vec::new();
        let mut tokens = Tokens::new(body);
        while !tokens.at_end() {
            let head = tokens.until("{");
            if !tokens.eat('{') {
                break;
            }
            let block = self.add(&split(tokens.inside()).0);
            for place in head.split(',') {
                let place = match place.trim() {
                    "from" => 0.0,
                    "to" => 1.0,
                    text => text.trim_end_matches('%').parse::<f32>().unwrap_or(0.0) / 100.0,
                };
                frames.push((place, block));
            }
        }
        js::order::sort_by_key(&mut frames, |one| one.0);
        let name = self.names.add(name.trim_matches(['"', '\'']));
        self.sheet.frames.push((name, frames));
    }
    fn face(&mut self, body: &str) {
        let mut face = Face { family: String::new(), sources: Vec::new(), weight: (400.0, 400.0), italic: false, range: Vec::new() };
        let mut tokens = Tokens::new(body);
        while !tokens.at_end() {
            let part = tokens.until(";");
            tokens.eat(';');
            let Some((name, text)) = part.split_once(':') else { continue };
            let text = text.trim();
            match name.trim().to_ascii_lowercase().as_str() {
                "font-family" => face.family = text.trim_matches(['"', '\'']).into(),
                "font-style" => face.italic = text.starts_with("italic") || text.starts_with("oblique"),
                "font-weight" => {
                    let mut numbers = text.split_ascii_whitespace().map(|word| match word {
                        "normal" => 400.0,
                        "bold" => 700.0,
                        word => word.parse().unwrap_or(400.0),
                    });
                    let first = numbers.next().unwrap_or(400.0);
                    face.weight = (first, numbers.next().unwrap_or(first));
                }
                "src" => {
                    let mut words = Tokens::new(text);
                    loop {
                        match words.word() {
                            Token::End => break,
                            Token::Url(url) => face.sources.push(self.sheet.full(&url)),
                            _ => {}
                        }
                    }
                }
                "unicode-range" => {
                    for one in text.split(',') {
                        let Some(codes) = one.trim().get(2..) else { continue };
                        let hex = |text: &str| u32::from_str_radix(text, 16).ok();
                        let range = match codes.split_once('-') {
                            Some((from, to)) => hex(from).zip(hex(to)),
                            None => hex(&codes.replace('?', "0")).zip(hex(&codes.replace('?', "F"))),
                        };
                        face.range.extend(range);
                    }
                }
                _ => {}
            }
        }
        if !face.family.is_empty() && !face.sources.is_empty() {
            self.sheet.faces.push(face);
        }
    }
}
/// Разделить внутренность фигурных скобок на объявления и вложенные правила.
fn split(body: &str) -> (String, Vec<(&str, &str)>) {
    let (mut decls, mut inner) = (String::new(), Vec::new());
    let mut tokens = Tokens::new(body);
    loop {
        tokens.space();
        if tokens.at_end() {
            return (decls, inner);
        }
        let before = tokens.at;
        let part = tokens.until(";{");
        // `a:hover { … }` и `color: red` начинаются одинаково: различает их скобка. У своих свойств скобка бывает и в значении.
        if tokens.eat('{') {
            let content = tokens.inside();
            if !part.trim_start().starts_with("--") {
                inner.push((part.trim(), content));
                continue;
            }
            tokens.until(";");
        }
        decls.push_str(&body[before..tokens.at]);
        decls.push(';');
        if !tokens.eat(';') && !tokens.at_end() {
            tokens.next();
        }
    }
}
/// Одно объявление: `margin: 0 auto !important`. Непонятное пропускается: так страницы для новых браузеров работают и в старых.
pub fn declaration(text: &str, names: &mut Names, full: &dyn Fn(&str) -> String, to: &mut Vec<Decl>) {
    if let Some((name, text, important)) = halves(text) {
        declare(name, text, important, names, full, to);
    }
}
/// Имя, значение и важность объявления. Примечания (`/* … */`) бывают перед именем, вокруг двоеточия и после значения.
pub fn halves(text: &str) -> Option<(&str, &str, bool)> {
    let mut tokens = Tokens::new(text);
    tokens.lead();
    let name = tokens.until(":");
    let name = name.split_once("/*").map_or(name, |halves| halves.0).trim_end();
    if !tokens.eat(':') {
        return None;
    }
    let bare = |mut text: &'_ str| {
        text = text.trim();
        while let Some(at) = text.strip_suffix("*/").and_then(|text| text.rfind("/*")) {
            text = text[..at].trim_end();
        }
        text.len()
    };
    let text = tokens.rest().trim();
    let text = &text[..bare(text)];
    Some(match text.rfind('!') {
        Some(at) if text[at + 1..].trim().eq_ignore_ascii_case("important") => (name, &text[..bare(&text[..at])], true),
        _ => (name, text, false),
    })
}
/// То же, когда имя, значение и важность уже разделены. `false` — такого свойства или значения нет.
pub fn declare(name: &str, text: &str, important: bool, names: &mut Names, full: &dyn Fn(&str) -> String, to: &mut Vec<Decl>) -> bool {
    if let Some(custom) = name.strip_prefix("--") {
        let name = names.add(&format!("--{}", unescaped(custom)));
        to.push(Decl { prop: CUSTOM, name, important, val: Val::Raw(text.into()) });
        return true;
    }
    let mut lower = [0u8; 40];
    let Some(slot) = lower.get_mut(..name.len()) else { return false };
    slot.copy_from_slice(name.as_bytes());
    slot.make_ascii_lowercase();
    let Some(prop) = core::str::from_utf8(slot).ok().and_then(Prop::find) else { return props::is_harmless(name) };
    if has_var(text) {
        to.push(Decl { prop, name: n::empty, important, val: Val::Raw(text.into()) });
        return true;
    }
    let before = to.len();
    let done = props::read(prop, text, names.old).and_then(|items| {
        let items: Vec<Val> = items.into_iter().map(|item| with_address(item, full)).collect();
        props::expand(prop, &items, &mut |prop, val| to.push(Decl { prop, name: n::empty, important, val }))
    });
    if done.is_none() {
        to.truncate(before);
    }
    done.is_some()
}
fn unescaped(name: &str) -> String {
    if name.contains('\\') { Tokens::new(name).name().into_owned() } else { name.into() }
}
/// Адреса картинок в таблице считаются от неё самой, а не от страницы.
pub fn with_address(val: Val, full: &dyn Fn(&str) -> String) -> Val {
    match val {
        Val::Url(url) if !url.starts_with("data:") && !url.starts_with('#') => Val::Url(full(&url).into()),
        val => val,
    }
}
pub fn has_var(text: &str) -> bool {
    let mut rest = text;
    while let Some(at) = rest.find('(') {
        if rest[..at].to_ascii_lowercase().ends_with("var") {
            return true;
        }
        rest = &rest[at + 1..];
    }
    false
}

// ───────── Условия ─────────

/// Каким видит страница своё окно.
#[derive(Clone, Copy, PartialEq)]
pub struct View {
    pub width: f32,
    pub height: f32,
    /// Пользователь предпочитает тёмное.
    pub dark: bool,
    pub bar: Bar,
}
/// Цвета полосы прокрутки страницы: дорожка, ползунок и он же, когда за него держатся.
#[derive(Clone, Copy, PartialEq)]
pub struct Bar {
    pub track: u32,
    pub thumb: u32,
    pub drag: u32,
}
impl Default for Bar {
    fn default() -> Bar {
        let grey = |part| crate::css::color::rgba(128, 128, 128, part);
        Bar { track: grey(40), thumb: grey(170), drag: grey(230) }
    }
}
/// Верно ли условие `@media`.
pub fn media(text: &str, view: &View) -> bool {
    let mut tokens = Tokens::new(text);
    loop {
        let one = tokens.until(",");
        if one.trim().is_empty() || query(one, view) {
            return true;
        }
        if !tokens.eat(',') {
            return false;
        }
    }
}
fn query(text: &str, view: &View) -> bool {
    let mut tokens = Tokens::new(text);
    let mut not = false;
    if let Token::Name(name) = tokens.peek() {
        match &*name.to_ascii_lowercase() {
            "not" => {
                tokens.word();
                not = true;
            }
            "only" => {
                tokens.word();
            }
            _ => {}
        }
    }
    let mut result = match tokens.peek() {
        Token::Name(name) => {
            tokens.word();
            matches!(&*name.to_ascii_lowercase(), "all" | "screen")
        }
        _ => feature(&mut tokens, view),
    };
    loop {
        match tokens.word() {
            Token::Name(name) if name.eq_ignore_ascii_case("and") => {
                let next = feature(&mut tokens, view);
                result &= next;
            }
            Token::Name(name) if name.eq_ignore_ascii_case("or") => {
                let next = feature(&mut tokens, view);
                result |= next;
            }
            _ => return result != not,
        }
    }
}
fn feature(tokens: &mut Tokens, view: &View) -> bool {
    let not = matches!(tokens.peek(), Token::Name(name) if name.eq_ignore_ascii_case("not"));
    if not {
        tokens.word();
    }
    let result = match tokens.word() {
        Token::Sign('(') => {
            let inside = tokens.inside().trim();
            if inside.starts_with('(') || inside.starts_with("not") { query(inside, view) } else { compare(inside, view) }
        }
        _ => {
            tokens.until(",");
            false
        }
    };
    result != not
}
fn number(text: &str) -> Option<f32> {
    let items = value::parse(text)?;
    Some(match &items[..] {
        [Val::Num(number)] | [Val::Dim(number, Unit::Px | Unit::Dppx)] => *number,
        [Val::Dim(number, Unit::Em | Unit::Rem)] => number * 16.0,
        [Val::Num(wide), Val::Sign(b'/'), Val::Num(high)] => wide / high,
        _ => return None,
    })
}
fn compare(text: &str, view: &View) -> bool {
    let measure = |name: &str| {
        Some(match name {
            "width" | "device-width" => view.width,
            "height" | "device-height" => view.height,
            "aspect-ratio" | "device-aspect-ratio" => view.width / view.height,
            "resolution" | "device-pixel-ratio" => 1.0,
            "color" => 8.0,
            _ => return None,
        })
    };
    if text.contains(['<', '>']) {
        // `400px <= width < 900px`.
        let mut parts: Vec<&str> = Vec::new();
        let mut signs = Vec::new();
        let mut rest = text;
        while let Some(at) = rest.find(['<', '>', '=']) {
            let size = if rest[at + 1..].starts_with('=') { 2 } else { 1 };
            parts.push(rest[..at].trim());
            signs.push(&rest[at..at + size]);
            rest = &rest[at + size..];
        }
        parts.push(rest.trim());
        let numbers: Option<Vec<f32>> = parts.iter().map(|part| measure(&part.to_ascii_lowercase()).or_else(|| number(part))).collect();
        let Some(numbers) = numbers else { return false };
        return signs.iter().enumerate().all(|(index, sign)| {
            let (a, b) = (numbers[index], numbers[index + 1]);
            match *sign {
                "<" => a < b,
                "<=" => a <= b,
                ">" => a > b,
                ">=" => a >= b,
                _ => a == b,
            }
        });
    }
    let (name, want) = text.split_once(':').map_or((text, ""), |(name, want)| (name.trim(), want.trim()));
    let name = name.trim().to_ascii_lowercase();
    let name = name.strip_prefix("-webkit-").unwrap_or(&name);
    let (bound, plain) = if let Some(plain) = name.strip_prefix("min-") { (1, plain) } else if let Some(plain) = name.strip_prefix("max-") { (-1, plain) } else { (0, name) };
    if let Some(have) = measure(plain) {
        return match number(want) {
            Some(want) if bound > 0 => have >= want,
            Some(want) if bound < 0 => have <= want,
            Some(want) => have == want,
            None => want.is_empty(),
        };
    }
    match plain {
        "orientation" => (want == "landscape") == (view.width >= view.height),
        "prefers-color-scheme" => (want == "dark") == view.dark,
        // Плата не для мультиков: плавные движения просим не показывать.
        "prefers-reduced-motion" => want != "no-preference",
        "prefers-contrast" | "forced-colors" | "prefers-reduced-transparency" | "prefers-reduced-data" | "inverted-colors" => matches!(want, "none" | "no-preference"),
        "hover" | "any-hover" => want != "none",
        "pointer" | "any-pointer" => matches!(want, "fine" | ""),
        "display-mode" => want == "browser",
        "scripting" => want == "enabled",
        "update" => want == "fast",
        "color-gamut" => want == "srgb",
        "monochrome" | "grid" => want == "0",
        "transform-3d" => false,
        _ => false,
    }
}
/// Верно ли условие `@supports` и `CSS.supports()`.
pub fn supports(text: &str, names: &mut Names) -> bool {
    let mut tokens = Tokens::new(text);
    let mut result = true;
    let mut all = true;
    loop {
        let not = matches!(tokens.peek(), Token::Name(name) if name.eq_ignore_ascii_case("not"));
        if not {
            tokens.word();
        }
        let one = match tokens.word() {
            Token::Sign('(') => {
                let inside = tokens.inside().trim();
                if inside.starts_with('(') || inside.starts_with("not") || inside.starts_with("selector") || !inside.contains(':') {
                    supports(inside, names)
                } else {
                    let (name, text) = inside.split_once(':').unwrap_or((inside, ""));
                    supports_value(name.trim(), text.trim(), names)
                }
            }
            Token::Call(name) if name.eq_ignore_ascii_case("selector") => select::parse_list(tokens.inside(), names).is_some(),
            Token::Call(_) => {
                tokens.inside();
                false
            }
            _ => return false,
        };
        let one = one != not;
        result = if all { result && one } else { result || one };
        match tokens.word() {
            Token::Name(name) if name.eq_ignore_ascii_case("and") => all = true,
            Token::Name(name) if name.eq_ignore_ascii_case("or") => all = false,
            _ => return result,
        }
    }
}
pub fn supports_value(name: &str, text: &str, names: &mut Names) -> bool {
    declare(name, text, false, names, &|url| url.into(), &mut Vec::new())
}
