//! Готовый стиль элемента и как он получается: какие правила подошли, какое главнее и что в итоге.
use super::{
    color,
    props::{self, OWN_START, PACK, PACKS, Prop, p},
    select::{State, Live, Part, Test},
    sheet::{Block, CUSTOM, Decl, Sheet, View, has_var, media, with_address},
    token::{Token, Tokens},
    value::{self, Unit, Val, fold},
    word::{Word, w},
};
use crate::{
    dom::{DOCUMENT, Dom, Id, Kind, Space, flag},
    names::{Name, Names, n},
};
use alloc::{collections::BTreeMap, rc::Rc, string::String, vec::Vec};

pub type Pack = [Val; PACK];
/// Свои свойства страницы: `--accent`. Чего нет у элемента, ищут у родителя.
#[derive(Default, Debug)]
pub struct Vars {
    up: Option<Rc<Vars>>,
    own: Vec<(Name, Rc<str>)>,
}
impl Vars {
    pub fn get(&self, name: Name) -> Option<&Rc<str>> {
        let mut at = self;
        loop {
            if let Ok(index) = at.own.binary_search_by_key(&name, |one| one.0) {
                return Some(&at.own[index].1);
            }
            at = at.up.as_deref()?;
        }
    }
    pub fn names(&self) -> Vec<Name> {
        let mut names = self.up.as_ref().map_or(Vec::new(), |up| up.names());
        names.extend(self.own.iter().map(|one| one.0));
        js::order::sort_by(&mut names, |one, other| one < other);
        names.dedup();
        names
    }
}
/// Стиль: значения всех свойств пачками по шестнадцать. Одинаковые пачки у разных элементов общие.
#[derive(Clone)]
pub struct Style {
    packs: [Rc<Pack>; PACKS],
    pub vars: Rc<Vars>,
    pub before: Option<Rc<Style>>,
    pub after: Option<Rc<Style>>,
}
impl Style {
    pub fn get(&self, prop: Prop) -> &Val {
        &self.packs[prop.0 as usize / PACK][prop.0 as usize % PACK]
    }
    pub fn set(&mut self, prop: Prop, val: Val) {
        let pack = &mut self.packs[prop.0 as usize / PACK];
        if pack[prop.0 as usize % PACK] != val {
            Rc::make_mut(pack)[prop.0 as usize % PACK] = val;
        }
    }
    pub fn word(&self, prop: Prop) -> Word {
        self.get(prop).word().unwrap_or(w::none)
    }
    /// Первая пачка: в ней всё, от чего зависит вид букв.
    pub fn text_pack(&self) -> &Rc<Pack> {
        &self.packs[0]
    }
    /// Стиль безымянной коробки внутри элемента: унаследованное — от него, остальное — как у никем не описанного.
    pub fn nameless(&self, first: &Style) -> Style {
        let own = OWN_START / PACK;
        Style { packs: core::array::from_fn(|at| if at < own { self.packs[at].clone() } else { first.packs[at].clone() }), vars: self.vars.clone(), before: None, after: None }
    }
    pub fn is(&self, prop: Prop, word: Word) -> bool {
        self.get(prop).is(word)
    }
    pub fn number(&self, prop: Prop) -> f32 {
        self.get(prop).number().unwrap_or(0.0)
    }
    /// Длина в пикселях; `auto` и другие слова — `None`.
    pub fn length(&self, prop: Prop, base: f32) -> Option<f32> {
        self.get(prop).length(base)
    }
    pub fn font_size(&self) -> f32 {
        self.get(p::font_size).length(0.0).unwrap_or(16.0)
    }
    /// Цвет свойства; `currentcolor` — цвет текста.
    pub fn color(&self, prop: Prop) -> u32 {
        match self.get(prop) {
            Val::Color(color) => *color,
            Val::Word(w::current) if prop != p::color => self.color(p::color),
            _ => color::BLACK,
        }
    }
    pub fn tint(&self, val: &Val) -> u32 {
        match val {
            Val::Color(color) => *color,
            Val::Word(w::transparent) => crate::css::color::CLEAR,
            _ => self.color(p::color),
        }
    }
    pub fn border(&self, side: usize) -> f32 {
        if matches!(self.word(props::BORDER_STYLE[side]), w::none | w::hidden) { 0.0 } else { self.length(props::BORDER_WIDTH[side], 0.0).unwrap_or(0.0) }
    }
    pub fn line_height(&self) -> Option<f32> {
        match self.get(p::line_height) {
            Val::Num(number) => Some(number * self.font_size()),
            val => val.length(0.0),
        }
    }
    /// Отличия, от которых меняется раскладка, а не только вид.
    pub fn same_shape(&self, other: &Style) -> bool {
        self.packs.iter().zip(&other.packs).enumerate().all(|(at, (a, b))| {
            Rc::ptr_eq(a, b)
                || a.iter().zip(b.iter()).enumerate().all(|(index, (x, y))| {
                    x == y || matches!(
                        Prop((at * PACK + index) as u16),
                        p::color | p::cursor | p::pointer_events | p::user_select | p::text_shadow | p::fill | p::stroke | p::visibility | p::opacity | p::z_index | p::background_color
                            | p::background_image | p::background_position | p::background_size | p::background_repeat | p::box_shadow | p::outline_width | p::outline_style | p::outline_color
                            | p::border_top_color | p::border_right_color | p::border_bottom_color | p::border_left_color | p::border_top_left_radius | p::border_top_right_radius
                            | p::border_bottom_left_radius | p::border_bottom_right_radius | p::text_decoration_line | p::text_decoration_color | p::text_decoration_style | p::transform
                            | p::transform_origin | p::filter | p::mask_image | p::mask_position | p::mask_size | p::mask_repeat | p::mask_composite | p::mask_mode | p::transition_duration | p::transition_property | p::transition_delay | p::transition_timing | p::text_fill
                    )
                })
        })
    }
}
/// От чего считаются относительные единицы.
#[derive(Clone, Copy)]
struct Scale {
    em: f32,
    rem: f32,
    line: f32,
    view: View,
    dark: bool,
    current: u32,
}
fn compute(val: &Val, scale: &Scale) -> Val {
    match val {
        Val::Dim(number, unit) => {
            let factor = match unit {
                Unit::Em => scale.em,
                Unit::Rem | Unit::Rlh => scale.rem,
                Unit::Ex | Unit::Ch => scale.em * 0.5,
                Unit::Lh => scale.line,
                Unit::Vw => scale.view.width / 100.0,
                Unit::Vh => scale.view.height / 100.0,
                Unit::Vmin => scale.view.width.min(scale.view.height) / 100.0,
                Unit::Vmax => scale.view.width.max(scale.view.height) / 100.0,
                _ => return val.clone(),
            };
            value::px(number * factor)
        }
        Val::Func(func) => {
            let args: Vec<Val> = func.args.iter().map(|arg| compute(arg, scale)).collect();
            match func.name {
                w::plus | w::minus | w::times | w::divide | w::min | w::max | w::clamp | w::abs | w::round | w::r#mod | w::rem | w::sign | w::sqrt | w::pow | w::hypot => fold(func.name, args),
                w::color_mix => {
                    let args: Vec<Val> = args.into_iter().map(|arg| if arg.is(w::current) { Val::Color(scale.current) } else { arg }).collect();
                    color::mix(&args).map_or(Val::Color(color::CLEAR), Val::Color)
                }
                w::light_dark => args.into_iter().filter(|arg| *arg != value::COMMA).nth(scale.dark as usize).unwrap_or(Val::Color(color::BLACK)),
                name => value::func(name, args),
            }
        }
        Val::List(items) => value::list(items.iter().map(|item| compute(item, scale)).collect()),
        Val::Commas(items) => Val::Commas(items.iter().map(|item| compute(item, scale)).collect()),
        val => val.clone(),
    }
}
/// Подставить значения вместо `var(--имя, запасное)`. `None` — подставить нечего.
fn substitute(text: &str, vars: &Vars, names: &Names, deep: u32) -> Option<String> {
    let mut result = String::new();
    let mut tokens = Tokens::new(text);
    loop {
        let before = tokens.at;
        match tokens.next() {
            Token::End => return Some(result),
            Token::Call(name) if name.eq_ignore_ascii_case("var") => {
                let inside = tokens.inside();
                let (name, spare) = match inside.split_once(',') {
                    Some((name, spare)) => (name.trim(), Some(spare)),
                    None => (inside.trim(), None),
                };
                let found = names.find(name).and_then(|name| vars.get(name));
                let part = match (found, spare) {
                    // Пробел с обеих сторон: соседние слова не должны слипнуться.
                    (Some(value), _) => String::from(&**value),
                    (None, Some(spare)) if deep < 16 => substitute(spare, vars, names, deep + 1)?,
                    _ => return None,
                };
                result.push(' ');
                result.push_str(part.trim());
                result.push(' ');
            }
            _ => result.push_str(&text[before..tokens.at]),
        }
    }
}
#[derive(Clone, Copy)]
struct Entry {
    rule: u32,
    sheet: u16,
    part: Part,
}
/// По какому признаку элемента искать правило: ящик указателя.
const BY_ID: u32 = 0;
const BY_CLASS: u32 = 1 << 30;
const BY_TAG: u32 = 2 << 30;
const BY_ATTR: u32 = 3 << 30;
/// Все правила страницы, разложенные так, чтобы для элемента не перебирать лишние.
#[derive(Default)]
struct Index {
    /// Ящик вместе с именем и правило. Стоит по порядку, поэтому нужное находится делением пополам, а отдельных списков на каждое имя не нужно.
    named: Vec<(u32, Entry)>,
    /// Правила для корня страницы: современные сайты держат там сотни своих переменных.
    root: Vec<Entry>,
    /// Подойти может любому: `*`, `:hover`, `:not(…)`.
    rest: Vec<Entry>,
    /// Правила внутреннего дерева о тех, кто снаружи: о хозяине (`:host`) и о показанных в `<slot>` (`::slotted`).
    host: Vec<Entry>,
    slotted: Vec<Entry>,
}
impl Index {
    /// Положить правило туда, где его найдёт любой подходящий элемент. Достаточно одного условия — самого редкого.
    fn put(&mut self, tests: &[Test], entry: Entry) {
        let own = || tests.iter().take_while(|test| !matches!(test, Test::Link(_)));
        let (mut id, mut class, mut attr, mut root) = (None, None, None, false);
        for test in own() {
            match test {
                Test::Id(name) => id = Some(*name),
                Test::Class(name) => class = Some(*name),
                Test::Attr(test) => attr = Some(test.name),
                Test::State(State::Root) => root = true,
                Test::Host(_) => return self.host.push(entry),
                Test::Slotted(_) => return self.slotted.push(entry),
                _ => {}
            }
        }
        let key = match (id, class, attr) {
            _ if root => return self.root.push(entry),
            (Some(id), _, _) => BY_ID | id.0,
            (_, Some(class), _) => BY_CLASS | class.0,
            _ => {
                if let Some(tags) = own().find_map(tags_of) {
                    self.named.extend(tags.into_iter().map(|tag| (BY_TAG | tag.0, entry)));
                    return;
                }
                let Some(attr) = attr else { return self.rest.push(entry) };
                BY_ATTR | attr.0
            }
        };
        self.named.push((key, entry));
    }
    /// Правила из ящика для этого имени.
    fn find(&self, kind: u32, name: Name) -> impl Iterator<Item = &Entry> {
        let key = kind | name.0;
        let from = self.named.partition_point(|one| one.0 < key);
        self.named[from..].iter().take_while(move |one| one.0 == key).map(|one| &one.1)
    }
}
/// Каким элементам годится это условие, если оно называет их прямо: `a`, `:is(h1, h2, h3)`.
fn tags_of(test: &Test) -> Option<Vec<Name>> {
    let mut tags = match test {
        Test::Tag(name) => alloc::vec![*name],
        Test::CaseTag(names) => alloc::vec![names.0, names.1],
        Test::Is(list) => {
            let mut tags = Vec::new();
            for selector in list.iter() {
                tags.extend(selector.tests.iter().take_while(|test| !matches!(test, Test::Link(_))).find_map(tags_of)?);
            }
            tags
        }
        _ => return None,
    };
    js::order::sort_by(&mut tags, |one, other| one < other);
    tags.dedup();
    Some(tags)
}
type Parsed = Rc<[(Prop, Val)]>;
/// Одинаковые соседи получают один стиль: ключ — чьи объявления подошли и чей стиль унаследован.
type Key = (usize, Vec<(u16, u32)>, String);
pub struct Styles {
    pub sheets: Vec<Rc<Sheet>>,
    /// Какие таблицы действуют в каком дереве: в самом документе и во внутренних деревьях элементов. Номера стоят по порядку.
    /// Пусто — внутренних деревьев нет, и все таблицы общие.
    pub trees: BTreeMap<Id, Vec<u16>>,
    pub layers: Vec<String>,
    /// Имена своих свойств страницы: `--accent`.
    pub names: Names,
    /// Недавно развёрнутые куски таблиц.
    pub shelf: js::packed::Shelf,
    pub view: View,
    pub live: Live,
    /// Правила для самих элементов и отдельно — для `::before` и прочих приписанных частей.
    index: [Index; 2],
    moods: Vec<super::select::Mood>,
    pub first: Style,
    root_em: f32,
    parsed: BTreeMap<(u16, Rc<str>), Parsed>,
    shared: BTreeMap<Key, Rc<Style>>,
    /// Все разные пачки значений. У стилей, которые отличаются одним свойством, остальные пачки одинаковы: хранится одна.
    pool: BTreeMap<u32, Vec<Rc<Pack>>>,
    pool_size: usize,
    pool_kept: usize,
    pub computed: u32,
    /// Сколько памяти ещё можно взять, и не кончилась ли она посреди пересчёта.
    pub room: fn() -> usize,
    pub short: bool,
    /// Элементы, у которых стиль сменился: их готовым коробкам пора отдать новый (`Layout::wear`).
    pub worn: Vec<Id>,
}
/// Число, одинаковое у равных пачек; у разных оно почти всегда разное.
fn mark_of(pack: &Pack) -> u32 {
    let mut mark = 0u32;
    for val in pack {
        let word = match val {
            Val::Word(word) => word.0 as u32,
            Val::Num(number) => number.to_bits() ^ 1,
            Val::Dim(number, unit) => number.to_bits() ^ (*unit as u32) << 1,
            Val::Color(color) => *color ^ 3,
            Val::List(list) | Val::Commas(list) => list.len() as u32 | 0x4000_0000,
            Val::Name(text) | Val::Text(text) | Val::Url(text) | Val::Raw(text) => text.bytes().fold(5, |mark, byte| mark * 31 ^ byte as u32),
            Val::Func(_) => 7,
            Val::Sign(sign) => *sign as u32,
        };
        mark = (mark ^ word).wrapping_mul(0x9E37_79B1).rotate_left(15);
    }
    mark
}
/// Подошедшее объявление и его место в споре.
struct Found {
    /// Важность, слой, вес селектора, порядок.
    rank: (u8, u16, u32, u32),
    /// Таблица и номер объявлений в ней.
    sheet: u16,
    block: u32,
}

impl Styles {
    pub fn new(view: View) -> Styles {
        let packs: Vec<Rc<Pack>> = (0..PACKS).map(|pack| Rc::new(core::array::from_fn(|at| props::initial(Prop((pack * PACK + at) as u16))))).collect();
        let packs: [Rc<Pack>; PACKS] = packs.try_into().unwrap_or_else(|_| panic!());
        Styles {
            sheets: Vec::new(),
            trees: BTreeMap::new(),
            layers: Vec::new(),
            names: Names::empty(),
            view,
            live: Live::default(),
            index: Default::default(),
            moods: Vec::new(),
            first: Style { packs, vars: Rc::default(), before: None, after: None },
            root_em: 16.0,
            parsed: BTreeMap::new(),
            shared: BTreeMap::new(),
            pool: BTreeMap::new(),
            pool_size: 0,
            pool_kept: 0,
            computed: 0,
            shelf: Default::default(),
            room: || usize::MAX,
            short: false,
            worn: Vec::new(),
        }
    }
    /// Таблицы или размер окна поменялись: собрать указатель заново.
    pub fn rebuild(&mut self) {
        self.index = Default::default();
        self.moods.clear();
        // Место под указатель берём сразу: расти вдвое каждый раз, когда не хватило, ему дорого.
        self.index[0].named.reserve_exact(self.sheets.iter().map(|sheet| sheet.rules.len()).sum());
        for (number, sheet) in self.sheets.iter().enumerate() {
            let mut good = alloc::vec![true];
            for cond in &sheet.conds {
                good.push(good[cond.up as usize] && media(&cond.text, &self.view));
            }
            for (at, rule) in sheet.rules.iter().enumerate() {
                if !good[rule.cond as usize] || rule.part == Part::Other {
                    continue;
                }
                let entry = Entry { rule: at as u32, sheet: number as u16, part: rule.part };
                super::select::moods(sheet.tests(rule), &mut self.moods);
                self.index[(entry.part != Part::Whole) as usize].put(sheet.tests(rule), entry);
            }
        }
        for index in &mut self.index {
            js::order::sort_by_key(&mut index.named, |one| one.0);
            index.named.shrink_to_fit();
        }
        self.shared.clear();
    }
    /// Зависит ли от мыши или фокуса на этом элементе хоть чей-нибудь стиль. `true` внутри ответа — и стиль его соседей тоже.
    pub fn moody(&self, dom: &Dom, id: Id) -> Option<bool> {
        let mut found = None;
        for mood in self.moods.iter().filter(|mood| mood.fits(&self.live, dom, id)) {
            if mood.beside {
                return Some(true);
            }
            found = Some(false);
        }
        found
    }
    fn gather(&self, dom: &Dom, id: Id, part: Part, to: &mut Vec<Found>) {
        let node = &dom[id];
        let mut put = |entry: &Entry, sheet: &Sheet, inner: bool| {
            let rule = &sheet.rules[entry.rule as usize];
            // Нулевая таблица — правила самого браузера: их перебьёт любая другая. Стили внутреннего дерева о хозяине слабее его собственных.
            let origin = if entry.sheet == 0 { 0 } else { 2 - inner as u8 };
            let order = (entry.sheet as u32) << 20 | entry.rule;
            to.push(Found { rank: (origin, rule.layer, rule.weight, order), sheet: entry.sheet, block: rule.block });
        };
        let index = &self.index[(part != Part::Whole) as usize];
        let mut own = None;
        if !self.trees.is_empty() {
            // Своё дерево: чужие стили сюда не заходят.
            own = Some(self.trees.get(&dom.root_of(id)).map_or(&[][..], |list| list));
            for (list, tree) in [(&index.host, dom.shadow(id)), (&index.slotted, dom.shadow(node.parent))] {
                let Some(sheets) = self.trees.get(&tree).filter(|_| tree != 0 && !list.is_empty()) else { continue };
                let slot = if tree == dom.shadow(id) { 0 } else { dom.slot_of(id) };
                for entry in list.iter().filter(|entry| entry.part == part && sheets.binary_search(&entry.sheet).is_ok()) {
                    let sheet = &self.sheets[entry.sheet as usize];
                    let tests = sheet.tests(&sheet.rules[entry.rule as usize]);
                    let given = tests.iter().find_map(|test| if let Test::Slotted(list) = test { Some(list) } else { None });
                    let fits = match given {
                        Some(list) => slot != 0 && self.live.matches_any(dom, id, list) && self.live.check(dom, slot, tests),
                        None => self.live.check(dom, id, tests),
                    };
                    if fits {
                        put(entry, sheet, true);
                    }
                }
            }
        }
        let mut look = |list: &mut dyn Iterator<Item = &Entry>| {
            for entry in list.filter(|entry| entry.part == part) {
                if own.is_some_and(|own| entry.sheet != 0 && own.binary_search(&entry.sheet).is_err()) {
                    continue;
                }
                let sheet = &self.sheets[entry.sheet as usize];
                if self.live.check(dom, id, sheet.tests(&sheet.rules[entry.rule as usize])) {
                    put(entry, sheet, false);
                }
            }
        };
        if let Some(name) = node.attr(n::id).and_then(|name| dom.names.find(name)) {
            look(&mut index.find(BY_ID, name));
        }
        for class in &node.classes {
            look(&mut index.find(BY_CLASS, *class));
        }
        look(&mut index.find(BY_TAG, node.tag));
        for attr in &node.attrs {
            look(&mut index.find(BY_ATTR, attr.name));
        }
        if node.parent == crate::dom::DOCUMENT {
            look(&mut index.root.iter());
        }
        look(&mut index.rest.iter());
        js::order::sort_by_key(to, |found| found.rank);
    }
    /// Значения объявления после подстановки `var()`. Разобранное запоминается: одни и те же строки идут сотнями.
    fn parse(&mut self, prop: Prop, text: &str) -> Parsed {
        let key = (prop.0, Rc::from(text));
        if let Some(found) = self.parsed.get(&key) {
            return found.clone();
        }
        let mut list = Vec::new();
        let done = value::parse(text).and_then(|items| props::expand(prop, &items, &mut |prop, val| list.push((prop, val))));
        if done.is_none() {
            // Что получилось, свойству не подошло: оно ведёт себя так, будто его не писали.
            list.clear();
            let longs = props::parts_of(prop);
            list.extend(if longs.is_empty() { core::slice::from_ref(&prop) } else { longs }.iter().map(|long| (*long, Val::Word(w::unset))));
        }
        if self.parsed.len() > 800 {
            self.parsed.clear();
        }
        let list: Parsed = list.into();
        self.parsed.insert(key, list.clone());
        list
    }
    fn child_of(&self, parent: &Style) -> Style {
        let mut style = self.first.clone();
        for pack in 0..OWN_START / PACK {
            style.packs[pack] = parent.packs[pack].clone();
        }
        style.vars = parent.vars.clone();
        style
    }
    fn build(&mut self, dom: &Dom, id: Id, parent: &Style, found: &[Found], inline: &[Decl], hints: &[(Prop, Val)]) -> Style {
        self.computed += 1;
        // Готовый стиль — самое дорогое, что есть у элемента. Памяти на донышке — бросаем пересчёт: страницу закроют, зато программа цела.
        if self.computed % 32 == 0 && (self.room)() < js::LAST {
            self.save_memory();
            self.short = (self.room)() < js::LAST;
        }
        let mut style = self.child_of(parent);
        // Порядок силы: браузер, страница, атрибут style, `!important` страницы, `!important` в style, `!important` браузера.
        // Среди важных слои идут в обратном порядке, и внутреннее дерево тоже сильнее внешнего.
        let found: Vec<(_, Block)> = found.iter().map(|one| (one.rank, self.sheets[one.sheet as usize].block(one.block, &mut self.names, &mut self.shelf))).collect();
        let mut order: Vec<&Decl> = Vec::new();
        order.extend(found.iter().filter(|one| one.0.0 == 0).flat_map(|one| one.1.iter()).filter(|decl| !decl.important));
        let page = order.len();
        order.extend(found.iter().filter(|one| one.0.0 > 0).flat_map(|one| one.1.iter()).filter(|decl| !decl.important));
        order.extend(inline.iter().filter(|decl| !decl.important));
        let mut strong: Vec<_> = found.iter().filter(|one| one.0.0 > 0 && one.1.iter().any(|decl| decl.important)).collect();
        js::order::sort_by_key(&mut strong, |one| (2 - one.0.0, u16::MAX - one.0.1, one.0.2, one.0.3));
        order.extend(strong.iter().flat_map(|one| one.1.iter()).filter(|decl| decl.important));
        order.extend(inline.iter().filter(|decl| decl.important));
        order.extend(found.iter().filter(|one| one.0.0 == 0).flat_map(|one| one.1.iter()).filter(|decl| decl.important));

        self.own_vars(&mut style, &order);
        // Сначала — последнее слово за каждым свойством, потом расчёт: от размера шрифта зависят остальные длины.
        let mut last: BTreeMap<Prop, (Val, usize)> = BTreeMap::new();
        // Атрибут рисунка тоже может ссылаться на переменную: `fill="var(--main)"`.
        let mut ready: Vec<(Prop, Val)> = Vec::with_capacity(hints.len());
        for (prop, val) in hints {
            match val {
                Val::Raw(text) => {
                    if let Some(text) = substitute(text, &style.vars, &self.names, 0) {
                        ready.extend(self.parse(*prop, text.trim()).iter().cloned());
                    }
                }
                val => ready.push((*prop, val.clone())),
            }
        }
        let hints = ready;
        let mut put = |prop: Prop, val: Val, at: usize| {
            last.insert(prop, (val, at));
        };
        for (at, decl) in order.iter().enumerate() {
            if at == page {
                hints.iter().for_each(|(prop, val)| put(*prop, val.clone(), at));
            }
            if decl.prop == CUSTOM {
                continue;
            }
            match &decl.val {
                Val::Raw(text) => match substitute(text, &style.vars, &self.names, 0) {
                    Some(text) => {
                        for (prop, val) in self.parse(decl.prop, text.trim()).iter() {
                            put(*prop, val.clone(), at);
                        }
                    }
                    None => {
                        let longs = props::parts_of(decl.prop);
                        let longs = if longs.is_empty() { core::slice::from_ref(&decl.prop) } else { longs };
                        longs.iter().for_each(|long| put(*long, Val::Word(w::unset), at));
                    }
                },
                val => put(decl.prop, val.clone(), at),
            }
        }
        if page == order.len() {
            hints.iter().for_each(|(prop, val)| put(*prop, val.clone(), page));
        }
        for block in self.last_frames(dom, &last) {
            for decl in block.iter() {
                match &decl.val {
                    _ if decl.prop == CUSTOM => {}
                    Val::Raw(text) => {
                        if let Some(text) = substitute(text, &style.vars, &self.names, 0) {
                            self.parse(decl.prop, text.trim()).iter().for_each(|(prop, val)| {
                                last.insert(*prop, (val.clone(), order.len()));
                            });
                        }
                    }
                    val => {
                        last.insert(decl.prop, (val.clone(), order.len()));
                    }
                }
            }
        }
        let above = parent.font_size();
        let mut scale = Scale { em: above, rem: self.root_em, line: parent.line_height().unwrap_or(above * 1.2), view: self.view, dark: self.view.dark, current: parent.color(p::color) };
        let take = |prop: Prop, val: &Val, scale: &Scale| -> Val {
            match val {
                Val::Word(w::inherit) => parent.get(prop).clone(),
                Val::Word(w::unset | w::revert | w::revert_layer) if prop.is_inherited() => parent.get(prop).clone(),
                Val::Word(w::initial | w::unset | w::revert | w::revert_layer) => self.first.get(prop).clone(),
                val => compute(val, scale),
            }
        };
        if let Some((val, _)) = last.get(&p::font_size) {
            let size = match take(p::font_size, val, &scale) {
                Val::Word(word) => match word {
                    w::xx_small => 9.0,
                    w::x_small => 10.0,
                    w::small => 13.0,
                    w::large => 18.0,
                    w::x_large => 24.0,
                    w::xx_large => 32.0,
                    w::xxx_large => 48.0,
                    w::smaller => above / 1.2,
                    w::larger => above * 1.2,
                    _ => 16.0,
                },
                val => val.length(above).unwrap_or(above),
            };
            scale.em = size;
            style.set(p::font_size, value::px(size));
            // Размер назван точно (`14px`) или по отношению к обычному (`1.2em`, `large`)?
            let firm = match val {
                Val::Word(w::inherit | w::unset | w::smaller | w::larger) | Val::Dim(_, Unit::Em | Unit::Percent | Unit::Ex) => style.get(p::firm_size).clone(),
                Val::Word(_) => Val::Num(0.0),
                _ => Val::Num(1.0),
            };
            style.set(p::firm_size, firm);
        }
        if let Some((val, _)) = last.get(&p::font_family) {
            // Обычный размер шрифта с буквами одной ширины — 13 точек, а не 16: так заведено у всех браузеров.
            let mono = |val: &Val| val.is(w::monospace);
            let (now, before) = (mono(&take(p::font_family, val, &scale)), mono(parent.get(p::font_family)));
            if now != before && style.number(p::firm_size) == 0.0 {
                scale.em *= if now { 13.0 / 16.0 } else { 16.0 / 13.0 };
                style.set(p::font_size, value::px(scale.em));
            }
        }
        if let Some((val, _)) = last.get(&p::color) {
            let val = take(p::color, val, &scale);
            // Свой цвет через `currentcolor` — это цвет родителя.
            style.set(p::color, if val.is(w::current) { parent.get(p::color).clone() } else { val });
        }
        scale.current = style.color(p::color);
        if let Some((val, _)) = last.get(&p::line_height) {
            let val = take(p::line_height, val, &scale);
            style.set(p::line_height, if val.has_percent() { value::px(val.length(scale.em).unwrap_or(scale.em)) } else { val });
        }
        scale.line = style.line_height().unwrap_or(scale.em * 1.2);
        for (prop, (val, _)) in &last {
            let val = take(*prop, val, &scale);
            style.set(*prop, match *prop {
                p::font_size | p::color | p::line_height => continue,
                p::font_weight => match val {
                    Val::Word(w::bolder) => Val::Num(if parent.number(p::font_weight) < 350.0 { 400.0 } else if parent.number(p::font_weight) < 550.0 { 700.0 } else { 900.0 }),
                    Val::Word(w::lighter) => Val::Num(if parent.number(p::font_weight) < 550.0 { 100.0 } else if parent.number(p::font_weight) < 750.0 { 400.0 } else { 700.0 }),
                    val => val,
                },
                p::border_top_width | p::border_right_width | p::border_bottom_width | p::border_left_width | p::outline_width => match val {
                    Val::Word(w::thin) => value::px(1.0),
                    Val::Word(w::medium) => value::px(3.0),
                    Val::Word(w::thick) => value::px(5.0),
                    // Толщина линии — целое число точек, но не меньше одной.
                    val => {
                        let size = val.length(0.0).unwrap_or(0.0);
                        value::px(if size > 0.0 && size < 1.0 { 1.0 } else { crate::float::floor(size) })
                    }
                },
                p::letter_spacing | p::word_spacing if val.is(w::normal) => value::ZERO,
                p::text_align if val.is(w::inherit) => parent.get(p::text_align).clone(),
                _ => val,
            });
        }
        self.finish(dom, id, parent, &mut style);
        self.pool_packs(parent, &mut style);
        style
    }
    /// Заменить пачки стиля такими же из уже имеющихся.
    fn pool_packs(&mut self, parent: &Style, style: &mut Style) {
        for (at, pack) in style.packs.iter_mut().enumerate() {
            if Rc::ptr_eq(pack, &parent.packs[at]) || Rc::ptr_eq(pack, &self.first.packs[at]) {
                continue;
            }
            let like = self.pool.entry(mark_of(pack)).or_default();
            match like.iter().find(|one| ***one == **pack) {
                Some(one) => *pack = one.clone(),
                None => {
                    like.push(pack.clone());
                    self.pool_size += 1;
                }
            }
        }
    }
    /// Выбросить пачки, которыми больше никто не пользуется.
    pub fn sweep(&mut self) {
        let mut left = 0;
        self.pool.retain(|_, list| {
            list.retain(|pack| Rc::strong_count(pack) > 1);
            left += list.len();
            !list.is_empty()
        });
        self.pool_size = left;
        self.pool_kept = left;
    }
    /// Правки, которые следуют из сочетания свойств.
    fn finish(&self, dom: &Dom, id: Id, parent: &Style, style: &mut Style) {
        let shown = style.word(p::display);
        let position = style.word(p::position);
        if position == w::webkit_sticky {
            style.set(p::position, Val::Word(w::sticky));
        }
        let floats = !style.is(p::float, w::none);
        let away = matches!(position, w::absolute | w::fixed);
        if away && floats {
            style.set(p::float, Val::Word(w::none));
        }
        let root = dom[id].parent == DOCUMENT;
        let item = matches!(parent.word(p::display), w::flex | w::inline_flex | w::grid | w::inline_grid);
        if away || floats || root || item {
            let block = blockified(shown);
            if away && matches!(shown, w::inline | w::inline_block | w::inline_flex | w::inline_grid | w::inline_table) {
                // Вынутая из потока коробка: где бы она стояла — в строке или на новой.
                style.set(p::was_inline, Val::Word(w::inline));
            }
            if block != shown {
                style.set(p::display, Val::Word(block));
            }
        }
        let (across, down) = (style.word(p::overflow_x), style.word(p::overflow_y));
        let shows = |word: Word| matches!(word, w::visible | w::clip);
        if shows(across) != shows(down) {
            if shows(across) {
                style.set(p::overflow_x, Val::Word(if across == w::clip { w::hidden } else { w::auto }));
            } else {
                style.set(p::overflow_y, Val::Word(if down == w::clip { w::hidden } else { w::auto }));
            }
        }
    }
    /// Кадры, на которых анимации элемента остановятся.
    ///
    /// Движение не показывается: анимация, у которой есть конец, стоит сразу на нём. Бесконечная не идёт вовсе, и элемент выглядит так, как описан без неё.
    fn last_frames(&mut self, dom: &Dom, last: &BTreeMap<Prop, (Val, usize)>) -> Vec<Block> {
        let mut blocks = Vec::new();
        let Some((names, _)) = last.get(&p::animation_name) else { return blocks };
        // Свойства анимаций — списки через запятую; короткий список повторяется по кругу.
        let nth = |prop: Prop, index: usize| -> Option<Val> {
            match &last.get(&prop)?.0 {
                Val::Commas(items) if !items.is_empty() => Some(items[index % items.len()].clone()),
                val => Some(val.clone()),
            }
        };
        let count = if let Val::Commas(items) = names { items.len() } else { 1 };
        for index in 0..count {
            let name = match nth(p::animation_name, index) {
                Some(Val::Name(name) | Val::Text(name)) => dom.names.find(&name),
                Some(Val::Word(word)) if word != w::none => dom.names.find(word.text()),
                _ => None,
            };
            let Some(name) = name else { continue };
            let stays = matches!(nth(p::animation_fill, index), Some(Val::Word(w::forwards | w::both)));
            let times = match nth(p::animation_iteration, index) {
                None => 1.0,
                Some(val) => val.number().unwrap_or(f32::MAX),
            };
            if !stays || times == f32::MAX {
                continue;
            }
            let Some((sheet, frames)) = self.sheets.iter().rev().find_map(|sheet| Some((sheet, sheet.frames.iter().rev().find(|one| one.0 == name)?))) else { continue };
            let odd = times as u32 % 2 == 1;
            let from_start = match nth(p::animation_direction, index) {
                Some(Val::Word(w::reverse)) => true,
                Some(Val::Word(w::alternate)) => !odd,
                Some(Val::Word(w::alternate_reverse)) => odd,
                _ => false,
            };
            let end = if from_start { 0.0 } else { 1.0 };
            blocks.extend(frames.1.iter().filter(|frame| frame.0 == end).map(|frame| sheet.block(frame.1, &mut self.names, &mut self.shelf)));
        }
        blocks
    }
    fn own_vars(&self, style: &mut Style, order: &[&Decl]) {
        let mut own: Vec<(Name, Rc<str>)> = Vec::new();
        for decl in order.iter().rev() {
            if let (CUSTOM, Val::Raw(text)) = (decl.prop, &decl.val)
                && !own.iter().any(|one| one.0 == decl.name)
            {
                own.push((decl.name, text.clone()));
            }
        }
        if own.is_empty() {
            return;
        }
        js::order::sort_by_key(&mut own, |one| one.0);
        let up = style.vars.clone();
        own.retain(|one| !matches!(&*one.1, "inherit" | "unset" | "revert"));
        // Значения ссылаются друг на друга: подставляем, пока есть что подставлять. Кольцо из ссылок оборвётся само.
        let mut vars = Vars { up: Some(up), own };
        for _ in 0..12 {
            let mut changed = false;
            let mut lost = Vec::new();
            for index in 0..vars.own.len() {
                if has_var(&vars.own[index].1) {
                    match substitute(&vars.own[index].1, &vars, &self.names, 0) {
                        Some(text) => vars.own[index].1 = Rc::from(text.trim()),
                        None => lost.push(vars.own[index].0),
                    }
                    changed = true;
                }
            }
            vars.own.retain(|one| !lost.contains(&one.0));
            if !changed {
                break;
            }
        }
        style.vars = Rc::new(vars);
    }
    fn style_for(&mut self, dom: &Dom, id: Id, parent: &Rc<Style>, full: &dyn Fn(&str) -> String) -> Rc<Style> {
        let node = &dom[id];
        let mut found = Vec::new();
        self.gather(dom, id, Part::Whole, &mut found);
        let (mut before, mut after) = (Vec::new(), Vec::new());
        self.gather(dom, id, Part::Before, &mut before);
        self.gather(dom, id, Part::After, &mut after);
        let hints: Vec<_> = hints(dom, id).into_iter().map(|(prop, val)| (prop, with_address(val, full))).collect();
        let inline = node.attr(n::style).unwrap_or("");
        let mut mark = String::from(inline);
        for (prop, val) in &hints {
            mark.push('\u{1}');
            mark.push_str(prop.name());
            val.write(&mut mark);
        }
        let moving = node.extra.as_ref().map_or("", |extra| &extra.moving);
        if !moving.is_empty() {
            mark.push('\u{3}');
            mark.push_str(moving);
        }
        // Корень и дети сеток отличаются от других тем же набором правил не всегда: место в дереве тоже часть ключа.
        if node.parent == DOCUMENT {
            mark.push('\u{2}');
        }
        let address = |list: &[Found]| list.iter().map(|one| (one.sheet, one.block)).collect::<Vec<_>>();
        let mut blocks = address(&found);
        blocks.push((u16::MAX, 0));
        blocks.extend(address(&before));
        blocks.push((u16::MAX, 1));
        blocks.extend(address(&after));
        let key = (Rc::as_ptr(parent) as usize, blocks, mark);
        if let Some(style) = self.shared.get(&key) {
            return style.clone();
        }
        let mut own = if inline.is_empty() { Vec::new() } else { inline_decls(inline, dom.quirks, Some(&mut self.names), full) };
        if !moving.is_empty() {
            own.extend(inline_decls(moving, dom.quirks, Some(&mut self.names), full));
        }
        let mut style = self.build(dom, id, parent, &found, &own, &hints);
        // Поле ввода и кнопка не рвутся на строки, даже если страница назвала их `inline`.
        if matches!(node.tag, n::button | n::input | n::select | n::textarea | n::progress | n::meter) && style.is(p::display, w::inline) {
            style.set(p::display, Val::Word(w::inline_block));
        }
        if node.parent == DOCUMENT {
            self.root_em = style.font_size();
        }
        for (list, place) in [(before, 0), (after, 1)] {
            if list.is_empty() {
                continue;
            }
            let part = self.build(dom, id, &style, &list, &[], &[]);
            if !matches!(part.get(p::content), Val::Word(w::none | w::normal)) && !part.is(p::display, w::none) {
                let part = Some(Rc::new(part));
                if place == 0 { style.before = part } else { style.after = part }
            }
        }
        let style = Rc::new(style);
        if self.shared.len() > 3000 {
            self.shared.clear();
        }
        self.shared.insert(key, style.clone());
        style
    }
    /// Стиль `::before` или `::after` для программ страницы. Им он нужен и у той части, которой на экране нет: размер окна страницы нередко узнают
    /// по строке, спрятанной в `content` у невидимого `body::after`.
    pub fn part(&mut self, dom: &Dom, id: Id, style: &Rc<Style>, before: bool) -> Rc<Style> {
        if let Some(ready) = if before { &style.before } else { &style.after } {
            return ready.clone();
        }
        let mut list = Vec::new();
        self.gather(dom, id, if before { Part::Before } else { Part::After }, &mut list);
        Rc::new(self.build(dom, id, style, &list, &[], &[]))
    }
    /// Пересчитать стили там, где они устарели. Ответ: что-то поменялось в раскладке, что-то поменялось в виде.
    pub fn refresh(&mut self, dom: &mut Dom, full: &dyn Fn(&str) -> String) -> (bool, bool) {
        let first = Rc::new(self.first.clone());
        let mut changed = (false, false);
        let top = dom.html();
        if top != 0 {
            self.walk(dom, top, &first, false, full, &mut changed);
        }
        dom[DOCUMENT].flags &= !(flag::RESTYLE | flag::RESTYLE_BELOW);
        // Адреса старых стилей в ключах могли освободиться и достаться новым: держим ключи не дольше одного прохода.
        self.shared.clear();
        if self.pool_size > self.pool_kept * 2 + 200 {
            self.sweep();
        }
        changed
    }
    /// Зависит ли от этих перемен родитель: появилась ли коробка, того же ли она рода.
    fn moves_parent(old: &Style, fresh: &Style) -> bool {
        [p::display, p::position, p::float, p::order].iter().any(|prop| old.get(*prop) != fresh.get(*prop))
    }
    fn walk(&mut self, dom: &mut Dom, id: Id, parent: &Rc<Style>, force: bool, full: &dyn Fn(&str) -> String, changed: &mut (bool, bool)) {
        let flags = dom[id].flags;
        dom[id].flags &= !(flag::RESTYLE | flag::RESTYLE_BELOW);
        let force = force || flags & flag::RESTYLE != 0 || dom[id].style.is_none();
        if !force && flags & flag::RESTYLE_BELOW == 0 {
            return;
        }
        if force {
            let fresh = self.style_for(dom, id, parent, full);
            match &dom[id].style {
                Some(old) if Rc::ptr_eq(old, &fresh) => {}
                Some(old) => {
                    let part = |a: &Option<Rc<Style>>, b: &Option<Rc<Style>>| match (a, b) {
                        (None, None) => true,
                        (Some(a), Some(b)) => a.same_shape(b),
                        _ => false,
                    };
                    let above = Styles::moves_parent(old, &fresh);
                    // Сдвинутый элемент — начало отсчёта для всего, что внутри него вынуто из потока: появился сдвиг или пропал — раскладка другая.
                    if above || crate::layout::place::is_turned(old) != crate::layout::place::is_turned(&fresh) || !old.same_shape(&fresh) || !part(&old.before, &fresh.before) || !part(&old.after, &fresh.after) {
                        changed.0 = true;
                        dom.reshape(id);
                        if above {
                            let up = dom.parent_or_host(id);
                            dom.reshape(up);
                        }
                    }
                    changed.1 = true;
                    self.worn.push(id);
                }
                None => {
                    *changed = (true, true);
                    let up = dom.parent_or_host(id);
                    dom.reshape(up);
                }
            }
            dom[id].style = Some(fresh);
        }
        let Some(style) = dom[id].style.clone() else { return };
        if style.is(p::display, w::none) {
            // Внутри невидимого стили не нужны, пока их не спросят.
            self.forget(dom, id);
            return;
        }
        let shadow = dom.shadow(id);
        if shadow != 0 {
            // Дети хозяина стоят в `<slot>` и наследуют от него: переменился он — переменятся и они.
            let slots: Vec<(Id, Option<Rc<Style>>)> = dom.below(shadow).filter(|one| dom[*one].is(n::slot)).map(|one| (one, dom[one].style.clone())).collect();
            dom[shadow].flags &= !(flag::RESTYLE | flag::RESTYLE_BELOW);
            self.children(dom, shadow, &style, force, full, changed);
            let mut child = dom[id].first;
            while child != 0 && !self.short {
                if dom[child].kind == Kind::Element {
                    let slot = dom.slot_of(child);
                    let (now, old) = (dom[slot].style.clone(), slots.iter().find(|one| one.0 == slot).and_then(|one| one.1.clone()));
                    let same = match (&now, &old) {
                        (Some(now), Some(old)) => Rc::ptr_eq(now, old),
                        (now, old) => now.is_none() && old.is_none(),
                    };
                    self.walk(dom, child, now.as_ref().unwrap_or(&style), force || !same, full, changed);
                }
                child = dom[child].next;
            }
            return;
        }
        self.children(dom, id, &style, force, full, changed);
    }
    fn children(&mut self, dom: &mut Dom, id: Id, style: &Rc<Style>, force: bool, full: &dyn Fn(&str) -> String, changed: &mut (bool, bool)) {
        let mut child = dom[id].first;
        while child != 0 && !self.short {
            if dom[child].kind == Kind::Element {
                self.walk(dom, child, style, force, full, changed);
            }
            child = dom[child].next;
        }
    }
    fn forget(&self, dom: &mut Dom, top: Id) {
        let mut at = dom.follow(top, top, true);
        while at != 0 {
            dom[at].style = None;
            dom[at].flags &= !(flag::RESTYLE | flag::RESTYLE_BELOW);
            at = dom.follow(at, top, true);
        }
    }
    /// Стиль элемента, как если бы его родителем был `parent`: так `<use>` в рисунках SVG ставит копию в новое место.
    pub fn under(&mut self, dom: &Dom, id: Id, parent: &Rc<Style>) -> Rc<Style> {
        self.style_for(dom, id, parent, &|url| url.into())
    }
    pub fn save_memory(&mut self) {
        self.shared.clear();
        self.parsed.clear();
        self.shelf.clear();
        self.sheets.iter().for_each(|sheet| sheet.save_memory());
    }
    pub(crate) fn discard(&mut self) {
        self.pool.clear();
        self.pool_size = 0;
        self.pool_kept = 0;
        self.worn = Vec::new();
    }
    pub fn forget_shared(&mut self) {
        self.shared.clear();
    }
    /// Цвет подложки под окном верхнего слоя (`::backdrop`).
    pub fn backdrop(&mut self, dom: &Dom, id: Id, style: &Rc<Style>) -> u32 {
        let mut found = Vec::new();
        self.gather(dom, id, Part::Backdrop, &mut found);
        let part = self.build(dom, id, style, &found, &[], &[]);
        if part.is(p::display, w::none) { 0 } else { crate::paint::ink::faded(part.color(p::background_color), part.number(p::opacity)) }
    }
    /// Цвет подсказки в пустом поле.
    pub fn placeholder(&mut self, dom: &Dom, id: Id, style: &Rc<Style>) -> u32 {
        let mut found = Vec::new();
        self.gather(dom, id, Part::Placeholder, &mut found);
        let part = self.build(dom, id, style, &found, &[], &[]);
        crate::paint::ink::faded(part.color(p::color), part.number(p::opacity))
    }
    /// Стиль элемента, которого на экране нет: `getComputedStyle` спрашивает и о таких.
    pub fn of(&mut self, dom: &Dom, id: Id, full: &dyn Fn(&str) -> String) -> Rc<Style> {
        if let Some(style) = &dom[id].style {
            return style.clone();
        }
        let up = dom.parent_or_host(id);
        let parent = if up != 0 && dom[up].is_element() { self.of(dom, up, full) } else { Rc::new(self.first.clone()) };
        let style = self.style_for(dom, id, &parent, full);
        self.shared.clear();
        style
    }
}
/// Элемент в строке, ставший коробкой: у плавающих, абсолютных и детей гибких контейнеров строчного вида не бывает.
pub fn blockified(word: Word) -> Word {
    match word {
        w::inline | w::inline_block | w::table_row | w::table_cell | w::table_row_group | w::table_header_group | w::table_footer_group | w::table_column | w::table_column_group | w::table_caption | w::ruby
        | w::ruby_text => w::block,
        w::inline_flex => w::flex,
        w::inline_grid => w::grid,
        w::inline_table => w::table,
        word => word,
    }
}
/// Объявления из атрибута `style`.
pub fn inline_decls(text: &str, old: bool, mut names: Option<&mut Names>, full: &dyn Fn(&str) -> String) -> Vec<Decl> {
    let mut decls = Vec::new();
    for (name, text, important) in split_inline(text) {
        if name.starts_with("--") {
            // Своё свойство страницы.
            if let Some(name) = names.as_mut().map(|names| names.add(name)) {
                decls.push(Decl { prop: CUSTOM, name, important, val: Val::Raw(text.into()) });
            }
            continue;
        }
        let Some(prop) = Prop::find(&name.to_ascii_lowercase()) else { continue };
        if has_var(text) {
            decls.push(Decl { prop, name: n::empty, important, val: Val::Raw(text.into()) });
        } else if let Some(items) = props::read(prop, text, old) {
            let items: Vec<Val> = items.into_iter().map(|item| with_address(item, full)).collect();
            let before = decls.len();
            if props::expand(prop, &items, &mut |prop, val| decls.push(Decl { prop, name: n::empty, important, val })).is_none() {
                decls.truncate(before);
            }
        }
    }
    decls
}
/// Разделить атрибут `style` на имена и значения.
pub fn split_inline(text: &str) -> Vec<(&str, &str, bool)> {
    let mut list = Vec::new();
    let mut tokens = Tokens::new(text);
    loop {
        let part = tokens.until(";");
        list.extend(super::sheet::halves(part));
        if !tokens.eat(';') {
            if tokens.at_end() {
                return list;
            }
            tokens.next();
        }
    }
}
/// Старые атрибуты вида: `width="100"`, `bgcolor`, `align`. Они слабее любого правила страницы.
fn hints(dom: &Dom, id: Id) -> Vec<(Prop, Val)> {
    let node = &dom[id];
    let mut list = Vec::new();
    if node.attrs.is_empty() && !matches!(node.tag, n::td | n::th) || node.space == Space::Math {
        return list;
    }
    if node.space == Space::Svg {
        svg_hints(dom, id, &mut list);
        return list;
    }
    let size = |text: &str| -> Option<Val> {
        let text = text.trim();
        let digits = text.find(|letter: char| !letter.is_ascii_digit() && letter != '.').unwrap_or(text.len());
        let number: f32 = text[..digits].parse().ok()?;
        Some(if text[digits..].starts_with('%') { Val::Dim(number, Unit::Percent) } else { value::px(number) })
    };
    let tint = |text: &str| color::named(text.trim()).or_else(|| color::hex(text.trim().trim_start_matches('#'))).map(Val::Color);
    for attr in &node.attrs {
        let text = &*attr.value;
        let mut put = |prop: Prop, val: Option<Val>| {
            if let Some(val) = val {
                list.push((prop, val));
            }
        };
        match (attr.name, node.tag) {
            (n::width, n::img | n::table | n::td | n::th | n::col | n::iframe | n::video | n::canvas | n::embed | n::object | n::hr | n::input) => {
                put(p::width, size(text));
            }
            (n::height, n::img | n::table | n::td | n::th | n::tr | n::iframe | n::video | n::canvas | n::embed | n::object | n::input) => put(p::height, size(text)),
            (n::bgcolor, _) => put(p::background_color, tint(text)),
            (n::background, n::body | n::table | n::td | n::th | n::tr) => put(p::background_image, Some(Val::Url(text.into()))),
            (n::text, n::body) => put(p::color, tint(text)),
            (n::href, n::a | n::area) => put(p::color, dom[dom.body()].attr(n::link).and_then(tint)),
            (n::marginwidth, n::body) => {
                put(p::margin_left, size(text));
                put(p::margin_right, size(text));
            }
            (n::marginheight, n::body) => {
                put(p::margin_top, size(text));
                put(p::margin_bottom, size(text));
            }
            (n::leftmargin, n::body) => put(p::margin_left, size(text)),
            (n::rightmargin, n::body) => put(p::margin_right, size(text)),
            (n::topmargin, n::body) => put(p::margin_top, size(text)),
            (n::bottommargin, n::body) => put(p::margin_bottom, size(text)),
            (n::clear, n::br) => put(p::clear, match &*text.to_ascii_lowercase() {
                "left" => Some(Val::Word(w::left)),
                "right" => Some(Val::Word(w::right)),
                "all" | "both" => Some(Val::Word(w::both)),
                _ => None,
            }),
            (n::color, n::hr) => {
                put(p::color, tint(text));
                props::BORDER_STYLE.iter().for_each(|side| put(*side, Some(Val::Word(w::solid))));
            }
            (n::noshade, n::hr) => props::BORDER_STYLE.iter().for_each(|side| put(*side, Some(Val::Word(w::solid)))),
            (n::size, n::hr) => {
                let high = size(text).and_then(|val| val.length(0.0)).unwrap_or(2.0);
                if node.has_attr(n::noshade) || node.has_attr(n::color) {
                    props::BORDER_WIDTH.iter().for_each(|side| put(*side, Some(value::px(high / 2.0))));
                } else if high <= 1.0 {
                    put(props::BORDER_WIDTH[2], Some(value::px(0.0)));
                } else {
                    put(p::height, Some(value::px(high - 2.0)));
                }
            }
            (n::bordercolor, n::table) => props::BORDER_COLOR.iter().for_each(|side| put(*side, tint(text))),
            (n::color, n::font | n::basefont) => put(p::color, tint(text)),
            (n::face, n::font) => {
                let items = value::parse(text).unwrap_or_default();
                put(p::font_family, props::check(p::font_family, &items));
            }
            (n::size, n::font) => {
                let number = match text.trim().as_bytes() {
                    [b'+', digit @ b'0'..=b'9'] => 3 + (digit - 48) as i32,
                    [b'-', digit @ b'0'..=b'9'] => 3 - (digit - 48) as i32,
                    [digit @ b'0'..=b'9', ..] => (digit - 48) as i32,
                    _ => 3,
                };
                let word = [w::x_small, w::small, w::medium, w::large, w::x_large, w::xx_large, w::xxx_large][(number.clamp(1, 7) - 1) as usize];
                put(p::font_size, Some(Val::Word(word)));
            }
            (n::align, n::img | n::table | n::iframe | n::object) => match &*text.to_ascii_lowercase() {
                "left" => put(p::float, Some(Val::Word(w::left))),
                "right" => put(p::float, Some(Val::Word(w::right))),
                "center" if node.tag == n::table => {
                    put(p::margin_left, Some(Val::Word(w::auto)));
                    put(p::margin_right, Some(Val::Word(w::auto)));
                }
                "middle" | "absmiddle" => put(p::vertical_align, Some(Val::Word(w::middle))),
                "top" => put(p::vertical_align, Some(Val::Word(w::top))),
                _ => {}
            },
            (n::align, n::hr) => match &*text.trim().to_ascii_lowercase() {
                "left" => put(p::margin_left, Some(value::px(0.0))),
                "right" => put(p::margin_right, Some(value::px(0.0))),
                _ => {}
            },
            (n::align, _) => {
                // Старый атрибут ставит посередине не только строки, но и коробки внутри.
                let word = match &*text.trim().to_ascii_lowercase() {
                    "center" | "middle" => Some(w::webkit_center),
                    "right" => Some(w::webkit_right),
                    "left" => Some(w::webkit_left),
                    "justify" => Some(w::justify),
                    _ => None,
                };
                put(p::text_align, word.map(Val::Word));
            }
            (n::valign, _) => put(p::vertical_align, Word::find(text).filter(|word| matches!(*word, w::top | w::middle | w::bottom | w::baseline)).map(Val::Word)),
            (n::nowrap, n::td | n::th) => put(p::white_space, Some(Val::Word(w::nowrap))),
            (n::cellspacing, n::table) => put(p::border_spacing, size(text)),
            (n::border, n::img | n::table) => {
                let width = size(text).or(Some(value::px(1.0)));
                let line = if text.trim() == "0" { w::none } else if node.tag == n::img || node.has_attr(n::bordercolor) { w::solid } else { w::outset };
                for side in 0..4 {
                    put(props::BORDER_WIDTH[side], width.clone());
                    put(props::BORDER_STYLE[side], Some(Val::Word(line)));
                    if node.tag == n::table && !node.has_attr(n::bordercolor) {
                        put(props::BORDER_COLOR[side], Some(Val::Color(color::GRAY)));
                    }
                }
            }
            (n::hspace, n::img | n::table) => {
                put(p::margin_left, size(text));
                put(p::margin_right, size(text));
            }
            (n::vspace, n::img | n::table) => {
                put(p::margin_top, size(text));
                put(p::margin_bottom, size(text));
            }
            (n::dir, _) => put(p::direction, Word::find(text).filter(|word| matches!(*word, w::ltr | w::rtl)).map(Val::Word)),
            (n::r#type, n::ol | n::ul | n::li) => put(p::list_style_type, Some(Val::Word(match text {
                "1" => w::decimal,
                "a" => w::lower_alpha,
                "A" => w::upper_alpha,
                "i" => w::lower_roman,
                "I" => w::upper_roman,
                text => Word::find(text).unwrap_or(w::disc),
            }))),
            (n::hidden, _) if text != "until-found" => put(p::display, Some(Val::Word(w::none))),
            _ => {}
        }
    }
    // Поля и рамки ячеек задаёт сама таблица: `<table cellpadding=4 border=1>`.
    if matches!(node.tag, n::td | n::th)
        && let Some(table) = dom.ancestors(id).find(|up| dom[*up].is(n::table))
    {
        if let Some(padding) = dom[table].attr(n::cellpadding).and_then(size) {
            for prop in [p::padding_top, p::padding_right, p::padding_bottom, p::padding_left] {
                list.push((prop, padding.clone()));
            }
        }
        if dom[table].attr(n::border).is_some_and(|text| text.trim() != "0") {
            for side in 0..4 {
                list.push((props::BORDER_WIDTH[side], value::px(1.0)));
                let own = dom[table].attr(n::bordercolor).and_then(tint);
                list.push((props::BORDER_STYLE[side], Val::Word(if own.is_some() { w::solid } else { w::inset })));
                list.push((props::BORDER_COLOR[side], own.unwrap_or(Val::Color(color::GRAY))));
            }
        }
    }
    list
}
/// В SVG вид задают прямо атрибутами: `fill="red"`.
fn svg_hints(dom: &Dom, id: Id, to: &mut Vec<(Prop, Val)>) {
    let node = &dom[id];
    for attr in &node.attrs {
        let prop = match attr.name {
            // Размер картинки `<svg>` — это размер коробки; у фигур внутри это координаты.
            n::width if node.tag == n::svg => p::width,
            n::height if node.tag == n::svg => p::height,
            n::fill => p::fill,
            n::stroke => p::stroke,
            n::opacity => p::opacity,
            n::fill_opacity => p::fill_opacity,
            n::stroke_opacity => p::stroke_opacity,
            n::stroke_width => p::stroke_width,
            n::stop_color => p::stop_color,
            n::stop_opacity => p::stop_opacity,
            n::color => p::color,
            n::width | n::height | n::style | n::class | n::id | n::d | n::x | n::y | n::cx | n::cy | n::r | n::rx | n::ry | n::transform | n::filter | n::offset => continue,
            n::mask => p::mask_image,
            name => match Prop::find(dom.names.text(name)) {
                Some(prop) if !prop.is_short() || prop == p::font => prop,
                _ => continue,
            },
        };
        if attr.value.contains("var(") {
            to.push((prop, Val::Raw((&*attr.value).into())));
            continue;
        }
        let Some(items) = value::parse(&attr.value) else { continue };
        // Число без единицы в SVG — это пиксели.
        let items: Vec<Val> = items.into_iter().map(|item| if let (Val::Num(number), false) = (&item, matches!(prop, p::opacity | p::fill_opacity | p::stroke_opacity | p::stop_opacity | p::stroke_miterlimit | p::font_weight)) { value::px(*number) } else { item }).collect();
        if let Some(val) = props::check(prop, &items) {
            to.push((prop, val));
        }
    }
}
