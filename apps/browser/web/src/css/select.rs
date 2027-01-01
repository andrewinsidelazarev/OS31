//! Селекторы: `.card > a:hover`. Одни и те же правила служат и стилям, и `querySelector`.
use super::token::{Token, Tokens};
use crate::{
    dom::{Dom, Id, Kind, Space},
    names::{Name, Names, n},
};
use alloc::{boxed::Box, string::String, vec::Vec};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Link {
    /// `a b`: внутри.
    Inside,
    /// `a > b`: прямо внутри.
    Child,
    /// `a + b`: сразу после.
    Next,
    /// `a ~ b`: где-то после.
    Later,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum How {
    Exists,
    Same,
    /// `[class~=a]`: одно из слов.
    Word,
    /// `[lang|=en]`: само слово или слово с чёрточкой.
    Dash,
    Start,
    End,
    Has,
}
#[derive(Clone, Debug)]
pub struct AttrTest {
    pub name: Name,
    how: How,
    value: Box<str>,
    any_case: bool,
}
/// Состояния и места элемента.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    Root,
    Empty,
    Only,
    OnlyType,
    Link,
    Visited,
    Hover,
    Active,
    Focus,
    FocusVisible,
    FocusWithin,
    Target,
    Checked,
    Indeterminate,
    Disabled,
    Enabled,
    Required,
    Optional,
    ReadOnly,
    ReadWrite,
    PlaceholderShown,
    Default,
    Valid,
    Invalid,
    Defined,
    Lead,
    Trail,
    Scope,
    Open,
    Top,
    AnyHost,
    Never,
}
/// `:nth-child(2n+1 of .a)`.
#[derive(Clone, Debug)]
pub struct Nth {
    step: i32,
    first: i32,
    from_end: bool,
    same_tag: bool,
    of: Vec<Selector>,
}
#[derive(Clone, Debug)]
pub enum Test {
    Link(Link),
    Any,
    Tag(Name),
    /// Имя с большими буквами: в HTML они не важны, в SVG важны.
    CaseTag(Box<(Name, Name)>),
    Id(Name),
    Class(Name),
    Attr(Box<AttrTest>),
    State(State),
    Nth(Box<Nth>),
    Not(Box<[Selector]>),
    Is(Box<[Selector]>),
    Has(Box<[(Link, Selector)]>),
    /// `:host(.a)` — хозяин внутреннего дерева.
    Host(Box<[Selector]>),
    Slotted(Box<[Selector]>),
    Lang(Box<str>),
}
/// Часть элемента, которую рисует браузер: `::before`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Part {
    #[default]
    Whole,
    Before,
    After,
    Placeholder,
    Marker,
    Selection,
    FirstLetter,
    FirstLine,
    Backdrop,
    /// Есть в CSS, но здесь ничего такого не рисуется.
    Other,
}
/// Условия записаны справа налево: проверка начинается с самого элемента.
#[derive(Clone, Debug)]
pub struct Selector {
    pub tests: Box<[Test]>,
    /// Вес: что важнее при споре правил. Имена — по 65536, классы — по 256, теги — по 1.
    pub weight: u32,
    pub part: Part,
}
/// Что происходит на странице прямо сейчас.
#[derive(Clone, Copy, Default)]
pub struct Live {
    pub hover: Id,
    pub active: Id,
    pub focus: Id,
    /// Фокус пришёл с клавиатуры: его положено показать.
    pub focus_visible: bool,
    pub target: Id,
    /// Относительно чего ищет `querySelector`.
    pub scope: Id,
}

/// Условие на один элемент, рядом с которым написано `:hover`, `:active` или `:focus`: от мыши и фокуса зависят только такие.
pub struct Mood {
    tests: Vec<Test>,
    /// От него зависят соседи: `a:hover + b`.
    pub beside: bool,
}
fn is_mood(test: &Test) -> bool {
    matches!(test, Test::State(State::Hover | State::Active | State::Focus | State::FocusVisible | State::FocusWithin))
}
/// Собрать такие условия из селектора.
pub fn moods(tests: &[Test], out: &mut Vec<Mood>) {
    let mut beside = false;
    for part in tests.split_inclusive(|test| matches!(test, Test::Link(_))) {
        let link = if let Some(Test::Link(link)) = part.last() { Some(*link) } else { None };
        let part = if link.is_some() { &part[..part.len() - 1] } else { part };
        let mut own = false;
        for test in part {
            match test {
                Test::Not(list) | Test::Is(list) | Test::Host(list) | Test::Slotted(list) => {
                    for selector in list {
                        own |= selector.tests.iter().take_while(|test| !matches!(test, Test::Link(_))).any(is_mood);
                        moods(&selector.tests, out);
                    }
                }
                Test::Has(list) => list.iter().for_each(|(_, selector)| {
                    own |= selector.tests.iter().any(is_mood);
                }),
                test => own |= is_mood(test),
            }
        }
        if own {
            // Сами состояния и то, что их прячет, не проверяем: они-то и меняются.
            let tests = part.iter().filter(|test| !is_mood(test) && !matches!(test, Test::Not(_) | Test::Is(_) | Test::Has(_) | Test::Host(_) | Test::Slotted(_))).cloned().collect();
            out.push(Mood { tests, beside });
        }
        beside = matches!(link, Some(Link::Next | Link::Later));
    }
}
impl Mood {
    pub fn fits(&self, live: &Live, dom: &Dom, id: Id) -> bool {
        self.tests.iter().all(|test| live.test(dom, id, test))
    }
}
pub fn parse_list(text: &str, names: &mut Names) -> Option<Vec<Selector>> {
    let mut tokens = Tokens::new(text);
    let mut list = Vec::new();
    loop {
        list.push(parse(tokens.until(","), names)?);
        if !tokens.eat(',') {
            return Some(list);
        }
    }
}
/// В `:is()` и `:where()` непонятные селекторы пропускаются, а не портят всё правило.
fn parse_forgiving(text: &str, names: &mut Names) -> Vec<Selector> {
    let mut tokens = Tokens::new(text);
    let mut list = Vec::new();
    loop {
        list.extend(parse(tokens.until(","), names));
        if !tokens.eat(',') {
            return list;
        }
    }
}
fn heaviest(list: &[Selector]) -> u32 {
    list.iter().map(|selector| selector.weight).max().unwrap_or(0)
}
const CLASS: u32 = 256;
const ID: u32 = 65536;

pub fn parse(text: &str, names: &mut Names) -> Option<Selector> {
    let mut tokens = Tokens::new(text.trim());
    let (mut groups, mut weight, mut part): (Vec<Vec<Test>>, u32, Part) = (Vec::new(), 0, Part::Whole);
    let mut links = Vec::new();
    let mut now = Vec::new();
    loop {
        let before = tokens.at;
        match tokens.next() {
            Token::End => break,
            Token::Space | Token::Sign('>' | '+' | '~') => {
                tokens.at = before;
                tokens.space();
                let link = match tokens.peek_raw() {
                    Token::Sign('>') => Link::Child,
                    Token::Sign('+') => Link::Next,
                    Token::Sign('~') => Link::Later,
                    _ => Link::Inside,
                };
                if link != Link::Inside {
                    tokens.next();
                    tokens.space();
                }
                if now.is_empty() || part != Part::Whole || tokens.at_end() {
                    return None;
                }
                groups.push(core::mem::take(&mut now));
                links.push(link);
            }
            Token::Name(name) if now.is_empty() => {
                weight += 1;
                now.push(tag_test(&name, names));
            }
            Token::Sign('*') if now.is_empty() => now.push(Test::Any),
            Token::Sign('|') => {}
            Token::Hash(name) => {
                weight += ID;
                now.push(Test::Id(names.add(&name)));
            }
            Token::Sign('.') => {
                let Token::Name(name) = tokens.next() else { return None };
                weight += CLASS;
                now.push(Test::Class(names.class(&name)));
            }
            Token::Sign('[') => {
                weight += CLASS;
                now.push(Test::Attr(Box::new(attr_test(tokens.inside(), names)?)));
            }
            Token::Sign(':') => {
                let double = tokens.peek_raw() == Token::Sign(':');
                if double {
                    tokens.next();
                }
                match tokens.next() {
                    Token::Name(name) => {
                        let name = name.to_ascii_lowercase();
                        if double || matches!(name.as_str(), "before" | "after" | "first-letter" | "first-line") {
                            part = match name.as_str() {
                                "before" => Part::Before,
                                "after" => Part::After,
                                "placeholder" => Part::Placeholder,
                                "marker" => Part::Marker,
                                "selection" => Part::Selection,
                                "first-letter" => Part::FirstLetter,
                                "first-line" => Part::FirstLine,
                                "backdrop" => Part::Backdrop,
                                // Неизвестная часть с приставкой чужого браузера не портит список, но и не рисуется.
                                name if name.starts_with("-webkit-") || is_other_part(name) => Part::Other,
                                _ => return None,
                            };
                            weight += 1;
                        } else {
                            weight += CLASS;
                            now.push(state_test(&name)?);
                        }
                    }
                    Token::Call(name) => {
                        let (name, inside) = (name.to_ascii_lowercase(), tokens.inside());
                        if double && name != "slotted" {
                            part = Part::Other;
                            continue;
                        }
                        let (test, more) = call_test(&name, inside, names)?;
                        weight += more;
                        now.push(test);
                    }
                    _ => return None,
                }
            }
            _ => return None,
        }
    }
    if now.is_empty() && (part == Part::Whole || groups.is_empty() && !text.trim().starts_with(':')) {
        return None;
    }
    groups.push(now);
    let mut tests = Vec::new();
    while let Some(group) = groups.pop() {
        // Проверки, которые чаще всего не проходят, — вперёд.
        let mut group = group;
        js::order::sort_by_key(&mut group, |test| match test {
            Test::Id(_) | Test::Class(_) => 0,
            Test::Tag(_) | Test::CaseTag(_) | Test::Any => 1,
            Test::Attr(_) | Test::State(_) => 2,
            _ => 3,
        });
        tests.extend(group);
        if let Some(link) = links.pop() {
            tests.push(Test::Link(link));
        }
    }
    Some(Selector { tests: tests.into(), weight, part })
}
fn is_other_part(name: &str) -> bool {
    matches!(name, "file-selector-button" | "cue" | "grammar-error" | "spelling-error" | "target-text" | "details-content" | "-moz-focus-inner" | "-moz-placeholder" | "-ms-expand" | "scroll-marker" | "view-transition" | "checkmark" | "picker-icon")
        || name.starts_with("-moz-")
        || name.starts_with("-ms-")
}
fn tag_test(name: &str, names: &mut Names) -> Test {
    let (lower, exact) = (names.lower(name), names.add(name));
    if lower == exact { Test::Tag(lower) } else { Test::CaseTag(Box::new((lower, exact))) }
}
fn attr_test(text: &str, names: &mut Names) -> Option<AttrTest> {
    let mut tokens = Tokens::new(text);
    let mut name = match tokens.word() {
        Token::Name(name) => name,
        Token::Sign('*') => {
            tokens.next();
            let Token::Name(name) = tokens.next() else { return None };
            name
        }
        _ => return None,
    };
    if tokens.rest().starts_with('|') && !tokens.rest().starts_with("|=") {
        tokens.next();
        let Token::Name(local) = tokens.next() else { return None };
        name = alloc::format!("{name}:{local}").into();
    }
    let name = names.lower(&name);
    let how = match tokens.word() {
        Token::End => return Some(AttrTest { name, how: How::Exists, value: "".into(), any_case: false }),
        Token::Sign('=') => How::Same,
        Token::Sign(sign) if tokens.next() == Token::Sign('=') => match sign {
            '~' => How::Word,
            '|' => How::Dash,
            '^' => How::Start,
            '$' => How::End,
            '*' => How::Has,
            _ => return None,
        },
        _ => return None,
    };
    let value: Box<str> = match tokens.word() {
        Token::Name(value) | Token::Text(value) => (*value).into(),
        _ => return None,
    };
    let any_case = matches!(tokens.word(), Token::Name(flag) if flag.eq_ignore_ascii_case("i")) || name == n::r#type;
    Some(AttrTest { name, how, value, any_case })
}
fn state_test(name: &str) -> Option<Test> {
    let nth = |from_end, same_tag| Test::Nth(Box::new(Nth { step: 0, first: 1, from_end, same_tag, of: Vec::new() }));
    Some(Test::State(match name {
        "first-child" => return Some(nth(false, false)),
        "last-child" => return Some(nth(true, false)),
        "first-of-type" => return Some(nth(false, true)),
        "last-of-type" => return Some(nth(true, true)),
        "host" => return Some(Test::Host(Box::new([]))),
        "only-child" => State::Only,
        "only-of-type" => State::OnlyType,
        "root" => State::Root,
        "empty" => State::Empty,
        "link" | "any-link" | "-webkit-any-link" => State::Link,
        "visited" => State::Visited,
        "hover" => State::Hover,
        "active" => State::Active,
        "focus" => State::Focus,
        "focus-visible" => State::FocusVisible,
        "focus-within" => State::FocusWithin,
        "target" => State::Target,
        "checked" => State::Checked,
        "indeterminate" => State::Indeterminate,
        "disabled" => State::Disabled,
        "enabled" => State::Enabled,
        "required" => State::Required,
        "optional" => State::Optional,
        "read-only" => State::ReadOnly,
        "read-write" => State::ReadWrite,
        "placeholder-shown" | "-ms-input-placeholder" | "-moz-placeholder" => State::PlaceholderShown,
        "default" => State::Default,
        "valid" | "in-range" => State::Valid,
        "invalid" | "out-of-range" | "user-invalid" => State::Invalid,
        // Свои, для старых страниц: перед элементом (после него) у родителя ничего нет, даже текста.
        "-own-lead" => State::Lead,
        "-own-trail" => State::Trail,
        "defined" => State::Defined,
        "scope" => State::Scope,
        "open" => State::Open,
        "popover-open" | "modal" => State::Top,
        "fullscreen" | "-webkit-full-screen" | "-webkit-autofill" | "autofill" | "picture-in-picture" | "playing" | "paused" | "user-valid" | "-moz-focusring" | "-moz-ui-invalid" => State::Never,
        _ => return None,
    }))
}
fn call_test(name: &str, inside: &str, names: &mut Names) -> Option<(Test, u32)> {
    Some(match name {
        "not" => {
            let list = parse_list(inside, names)?;
            let weight = heaviest(&list);
            (Test::Not(list.into()), weight)
        }
        "is" | "matches" | "-webkit-any" | "-moz-any" => {
            let list = parse_forgiving(inside, names);
            let weight = heaviest(&list);
            (Test::Is(list.into()), weight)
        }
        "where" => (Test::Is(parse_forgiving(inside, names).into()), 0),
        "has" => {
            let mut list = Vec::new();
            let mut tokens = Tokens::new(inside);
            loop {
                let mut one = Tokens::new(tokens.until(",").trim());
                let link = if one.eat('>') {
                    Link::Child
                } else if one.eat('+') {
                    Link::Next
                } else if one.eat('~') {
                    Link::Later
                } else {
                    Link::Inside
                };
                list.push((link, parse(one.rest(), names)?));
                if !tokens.eat(',') {
                    break;
                }
            }
            let weight = list.iter().map(|one| one.1.weight).max().unwrap_or(0);
            (Test::Has(list.into()), weight)
        }
        "host" => {
            let list = parse_list(inside, names)?;
            let weight = heaviest(&list) + CLASS;
            (Test::Host(list.into()), weight)
        }
        // `:host-context(.dark)` — хозяин или кто-то над ним.
        "host-context" => {
            let list = parse_list(inside, names)?;
            let weight = heaviest(&list) + CLASS;
            let above: Vec<Selector> = list
                .iter()
                .flat_map(|one| {
                    let mut tests: Vec<Test> = alloc::vec![Test::Any, Test::Link(Link::Inside)];
                    tests.extend(one.tests.iter().cloned());
                    [one.clone(), Selector { tests: tests.into(), ..one.clone() }]
                })
                .collect();
            (Test::Host(above.into()), weight)
        }
        "slotted" => {
            let list = parse_list(inside, names)?;
            let weight = heaviest(&list) + 1;
            (Test::Slotted(list.into()), weight)
        }
        "lang" => (Test::Lang(inside.trim().trim_matches(['"', '\'']).to_ascii_lowercase().into()), CLASS),
        "nth-child" | "nth-last-child" | "nth-of-type" | "nth-last-of-type" => {
            let (formula, of) = match inside.split_once(" of ") {
                Some((formula, of)) => (formula, parse_list(of, names)?),
                None => (inside, Vec::new()),
            };
            let (step, first) = parse_formula(formula)?;
            let weight = CLASS + heaviest(&of);
            (Test::Nth(Box::new(Nth { step, first, from_end: name.contains("last"), same_tag: name.ends_with("type"), of })), weight)
        }
        "dir" => (Test::State(if inside.trim().eq_ignore_ascii_case("ltr") { State::Defined } else { State::Never }), CLASS),
        "state" => (Test::State(State::Never), CLASS),
        _ => return None,
    })
}
/// `2n+1`, `odd`, `-n + 3`, `5`.
fn parse_formula(text: &str) -> Option<(i32, i32)> {
    let text: String = text.chars().filter(|letter| !letter.is_whitespace()).collect::<String>().to_ascii_lowercase();
    match text.as_str() {
        "odd" => return Some((2, 1)),
        "even" => return Some((2, 0)),
        _ => {}
    }
    let number = |text: &str| text.strip_prefix('+').unwrap_or(text).parse::<i32>().ok();
    let Some((step, first)) = text.split_once('n') else { return Some((0, number(&text)?)) };
    let step = match step {
        "" | "+" => 1,
        "-" => -1,
        _ => number(step)?,
    };
    Some((step, if first.is_empty() { 0 } else { number(first)? }))
}

impl Live {
    pub fn matches_any(&self, dom: &Dom, id: Id, list: &[Selector]) -> bool {
        list.iter().any(|selector| self.matches(dom, id, selector))
    }
    pub fn matches(&self, dom: &Dom, id: Id, selector: &Selector) -> bool {
        self.check(dom, id, &selector.tests)
    }
    /// То же по одному списку условий: у правил таблицы они лежат все вместе.
    pub fn check(&self, dom: &Dom, id: Id, tests: &[Test]) -> bool {
        for (at, test) in tests.iter().enumerate() {
            let Test::Link(link) = test else {
                if !self.test(dom, id, test) {
                    return false;
                }
                continue;
            };
            let rest = &tests[at + 1..];
            return match link {
                Link::Child => {
                    let up = dom[id].parent;
                    up != 0 && self.fits(dom, up, rest)
                }
                Link::Inside => {
                    let mut up = dom[id].parent;
                    while up != 0 {
                        if self.fits(dom, up, rest) {
                            return true;
                        }
                        up = dom[up].parent;
                    }
                    false
                }
                Link::Next => {
                    let prev = before(dom, id);
                    prev != 0 && self.check(dom, prev, rest)
                }
                Link::Later => {
                    let mut prev = before(dom, id);
                    while prev != 0 {
                        if self.check(dom, prev, rest) {
                            return true;
                        }
                        prev = before(dom, prev);
                    }
                    false
                }
            };
        }
        true
    }
    /// Родитель-элемент проверяется целиком; у внутреннего дерева место родителя занимает `:host`.
    fn fits(&self, dom: &Dom, up: Id, rest: &[Test]) -> bool {
        match dom[up].kind {
            Kind::Element => self.check(dom, up, rest),
            Kind::Shadow => matches!(rest.first(), Some(Test::Host(_))) && self.check(dom, dom.host(up), rest),
            _ => false,
        }
    }
    fn test(&self, dom: &Dom, id: Id, test: &Test) -> bool {
        let node = &dom[id];
        match test {
            Test::Link(_) | Test::Any => true,
            Test::Tag(name) => node.tag == *name,
            Test::CaseTag(names) => node.tag == if node.space == Space::Html { names.0 } else { names.1 },
            Test::Id(name) => node.attr(n::id) == Some(dom.names.text(*name)),
            Test::Class(name) => node.classes.contains(name),
            Test::Attr(test) => node.attr(test.name).is_some_and(|value| test.fits(value)),
            Test::State(state) => self.state(dom, id, *state),
            Test::Nth(nth) => self.nth(dom, id, nth),
            Test::Not(list) => !self.matches_any(dom, id, list),
            Test::Is(list) => self.matches_any(dom, id, list),
            Test::Has(list) => list.iter().any(|(link, selector)| self.has(dom, id, *link, selector)),
            Test::Host(list) => dom.shadow(id) != 0 && (list.is_empty() || self.matches_any(dom, id, list)),
            // Самого показанного в `<slot>` проверяет `Styles::gather`, а дальше речь уже о слоте.
            Test::Slotted(_) => true,
            Test::Lang(want) => {
                let lang = core::iter::once(id).chain(dom.ancestors(id)).find_map(|up| dom[up].attr(n::lang)).unwrap_or("").to_ascii_lowercase();
                lang == **want || lang.starts_with(&**want) && lang.as_bytes().get(want.len()) == Some(&b'-')
            }
        }
    }
    fn has(&self, dom: &Dom, id: Id, link: Link, selector: &Selector) -> bool {
        match link {
            Link::Inside => dom.below(id).any(|inner| dom[inner].is_element() && self.matches(dom, inner, selector)),
            // Внутри `:has(> a b)` последнее слово может стоять глубже: проверяем, что цепочка начинается с ребёнка.
            Link::Child => dom.elements(id).any(|child| self.matches(dom, child, selector)),
            Link::Next => {
                let next = after(dom, id);
                next != 0 && self.matches(dom, next, selector)
            }
            Link::Later => {
                let mut next = after(dom, id);
                while next != 0 {
                    if self.matches(dom, next, selector) {
                        return true;
                    }
                    next = after(dom, next);
                }
                false
            }
        }
    }
    fn nth(&self, dom: &Dom, id: Id, nth: &Nth) -> bool {
        if !nth.of.is_empty() && !self.matches_any(dom, id, &nth.of) {
            return false;
        }
        let step = if nth.from_end { after } else { before };
        let (mut place, mut at) = (1, step(dom, id));
        // Для `:first-child` хватит одного соседа.
        let enough = if nth.step == 0 { nth.first } else { i32::MAX };
        while at != 0 && place <= enough {
            let counts = (!nth.same_tag || dom[at].tag == dom[id].tag) && (nth.of.is_empty() || self.matches_any(dom, at, &nth.of));
            place += counts as i32;
            at = step(dom, at);
        }
        if nth.step == 0 { place == nth.first } else { (place - nth.first) % nth.step == 0 && (place - nth.first) / nth.step >= 0 }
    }
    fn state(&self, dom: &Dom, id: Id, state: State) -> bool {
        let node = &dom[id];
        let field = matches!(node.tag, n::input | n::textarea | n::select | n::button | n::fieldset | n::optgroup | n::option);
        let over = |inner: Id| {
            let mut at = inner;
            while at != 0 && at != id {
                at = dom.parent_or_host(at);
            }
            at != 0
        };
        match state {
            State::Root => node.parent == crate::dom::DOCUMENT,
            State::Empty => dom.children(id).all(|child| dom[child].kind == Kind::Comment || dom[child].is_text() && dom[child].text.is_empty()),
            State::Only => before(dom, id) == 0 && after(dom, id) == 0,
            State::OnlyType => dom.elements(node.parent).filter(|other| dom[*other].tag == node.tag).count() == 1,
            State::Link => matches!(node.tag, n::a | n::area) && (node.has_attr(n::href) || node.has_attr(n::xlink_href)),
            State::Hover => over(self.hover),
            State::Active => over(self.active),
            State::Focus => self.focus == id,
            State::FocusVisible => self.focus == id && (self.focus_visible || matches!(node.tag, n::input | n::textarea)),
            State::FocusWithin => over(self.focus),
            State::Target => self.target == id,
            State::Checked => is_checked(dom, id),
            State::Indeterminate => node.extra.as_ref().is_some_and(|extra| extra.indeterminate),
            State::Disabled => field && is_disabled(dom, id),
            State::Enabled => field && !is_disabled(dom, id),
            State::Required => node.has_attr(n::required),
            State::Optional => field && !node.has_attr(n::required),
            State::ReadWrite | State::ReadOnly => {
                let writes = matches!(node.tag, n::input | n::textarea) && !node.has_attr(n::readonly) && !is_disabled(dom, id) || node.has_attr(n::contenteditable);
                writes == (state == State::ReadWrite)
            }
            State::PlaceholderShown => node.has_attr(n::placeholder) && field_value(dom, id).is_empty(),
            State::Default => node.has_attr(n::checked) || node.has_attr(n::selected) || node.attr(n::r#type) == Some("submit"),
            State::Valid => field && (!node.has_attr(n::required) || !field_value(dom, id).is_empty()),
            State::Invalid => field && node.has_attr(n::required) && field_value(dom, id).is_empty(),
            State::Defined => node.flags & crate::dom::flag::DEFINED != 0 || !dom.names.text(node.tag).contains('-'),
            State::Scope => if self.scope == 0 { node.parent == crate::dom::DOCUMENT } else { self.scope == id },
            State::Open => node.has_attr(n::open),
            State::Top => node.flags & crate::dom::flag::TOP != 0,
            State::AnyHost => dom.shadow(id) != 0,
            State::Lead | State::Trail => {
                let next = |at: Id| if state == State::Lead { dom[at].prev } else { dom[at].next };
                let mut at = next(id);
                while at != 0 && (dom[at].kind == Kind::Comment || dom[at].is_text() && dom[at].text.trim_ascii().is_empty()) {
                    at = next(at);
                }
                at == 0
            }
            State::Visited | State::Never => false,
        }
    }
    /// Первый подходящий элемент внутри `top`, в порядке текста.
    pub fn find(&self, dom: &Dom, top: Id, list: &[Selector]) -> Id {
        dom.below(top).find(|id| dom[*id].is_element() && self.matches_any(dom, *id, list)).unwrap_or(0)
    }
    pub fn find_all(&self, dom: &Dom, top: Id, list: &[Selector]) -> Vec<Id> {
        dom.below(top).filter(|id| dom[*id].is_element() && self.matches_any(dom, *id, list)).collect()
    }
}
impl AttrTest {
    fn fits(&self, value: &str) -> bool {
        let (lower, want_lower);
        let (value, want) = if self.any_case {
            (lower, want_lower) = (value.to_ascii_lowercase(), self.value.to_ascii_lowercase());
            (lower.as_str(), want_lower.as_str())
        } else {
            (value, &*self.value)
        };
        match self.how {
            How::Exists => true,
            How::Same => value == want,
            How::Word => !want.is_empty() && value.split_ascii_whitespace().any(|word| word == want),
            How::Dash => value == want || value.starts_with(want) && value.as_bytes().get(want.len()) == Some(&b'-'),
            How::Start => !want.is_empty() && value.starts_with(want),
            How::End => !want.is_empty() && value.ends_with(want),
            How::Has => !want.is_empty() && value.contains(want),
        }
    }
}
/// Соседний элемент; текст и примечания не считаются.
pub fn before(dom: &Dom, id: Id) -> Id {
    let mut at = dom[id].prev;
    while at != 0 && !dom[at].is_element() {
        at = dom[at].prev;
    }
    at
}
pub fn after(dom: &Dom, id: Id) -> Id {
    let mut at = dom[id].next;
    while at != 0 && !dom[at].is_element() {
        at = dom[at].next;
    }
    at
}
/// Галочка или кружок: у них есть состояние «выбрано». Вид поля пишут любыми буквами.
pub fn is_box(dom: &Dom, id: Id) -> bool {
    dom[id].is(n::input) && dom[id].attr(n::r#type).is_some_and(|kind| kind.eq_ignore_ascii_case("checkbox") || kind.eq_ignore_ascii_case("radio"))
}
pub fn is_checked(dom: &Dom, id: Id) -> bool {
    let node = &dom[id];
    let extra = node.extra.as_ref();
    match node.tag {
        n::input => is_box(dom, id) && extra.and_then(|extra| extra.checked).unwrap_or(node.has_attr(n::checked)),
        n::option => extra.and_then(|extra| extra.selected).unwrap_or(node.has_attr(n::selected)),
        _ => false,
    }
}
pub fn is_disabled(dom: &Dom, id: Id) -> bool {
    dom[id].has_attr(n::disabled) || dom.ancestors(id).any(|up| (dom[up].is(n::fieldset) || dom[up].is(n::optgroup)) && dom[up].has_attr(n::disabled))
}
/// Что сейчас набрано в поле.
pub fn field_value(dom: &Dom, id: Id) -> String {
    let node = &dom[id];
    if let Some(value) = node.extra.as_ref().and_then(|extra| extra.value.clone()) {
        return value;
    }
    match node.tag {
        n::textarea => dom.text_of(id),
        n::select => {
            let options: Vec<Id> = dom.below(id).filter(|option| dom[*option].is(n::option)).collect();
            let chosen = options.iter().rev().find(|option| is_checked(dom, **option)).or(options.first());
            chosen.map_or(String::new(), |option| option_value(dom, *option))
        }
        n::option => option_value(dom, id),
        n::input if is_box(dom, id) => node.attr(n::value).unwrap_or("on").into(),
        _ => node.attr(n::value).unwrap_or("").into(),
    }
}
fn option_value(dom: &Dom, id: Id) -> String {
    match dom[id].attr(n::value) {
        Some(value) => value.into(),
        None => dom.text_of(id).split_ascii_whitespace().collect::<Vec<_>>().join(" "),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::html::Parser;

    #[test]
    fn finds_what_other_browsers_find() {
        let mut dom = Dom::default();
        let mut parser = Parser::new(true);
        parser.feed("<!DOCTYPE html><div id=a class='x y'><p lang=en-US>1<p class=z>2<span data-k='one two'></span><p></p></div><svg><linearGradient id=g></svg><input type=CHECKBOX checked>");
        parser.close();
        while parser.run(&mut dom) != crate::html::Stop::End {}
        for (text, count) in [
            ("p", 3), ("div p", 3), ("div > p:first-child", 1), ("p + p", 2), ("p ~ p", 2), (".x.y", 1), (".x .z", 1), ("#a > .z", 1), ("p:nth-child(odd)", 2),
            ("p:nth-child(2n)", 1), ("p:nth-last-child(-n+2)", 2), ("[data-k~=two]", 1), ("[data-k^='one ']", 1), ("[data-k$=ONE]", 0), ("[data-k*='NE' i]", 1),
            (":not(p):not(html):not(head):not(body)", 5), ("p:empty", 1), ("p:is(.z, .q)", 1), ("div:has(> .z)", 1), ("div:has(b)", 0), ("lineargradient", 0),
            ("linearGradient", 1), (":root", 1), ("input[type=checkbox]:checked", 1), ("p:lang(en)", 1), ("*", 11), ("html body div p.z span", 1), ("p, span", 4),
            ("p:last-of-type", 1), ("p:not(.z, :empty)", 1), ("body > :nth-child(2)", 1), ("#\\61", 1),
        ] {
            let list = parse_list(text, &mut dom.names).unwrap_or_else(|| panic!("{text}"));
            assert_eq!(Live::default().find_all(&dom, crate::dom::DOCUMENT, &list).len(), count, "{text}");
        }
        for text in ["", "p >", "> p", "p..a", ":unknown", "p:nth-child(x)", "a,,b", "[=x]"] {
            assert!(parse_list(text, &mut dom.names).is_none(), "{text}");
        }
        let weight = |text: &str, dom: &mut Dom| parse(text, &mut dom.names).unwrap().weight;
        assert_eq!(weight("#a .b:not(.c, #d) p::before", &mut dom), 2 * ID + CLASS + 2);
    }
}
