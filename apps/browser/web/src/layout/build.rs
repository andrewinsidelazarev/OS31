//! Коробки по дереву страницы.
//!
//! Обычно элемент — одна коробка, но не всегда: `<b>` внутри строки коробки не имеет, он — кусок строки; а строкам между двумя
//! `<div>` нужна обёртка, которой в HTML нет, — безымянная коробка. При переменах заново собираются только те коробки, чей состав
//! изменился: остальные остаются вместе со своей готовой раскладкой.
use super::{inline::*, *};
use crate::{
    bind::element,
    css::select,
    dom::{DOCUMENT, Kind, Space as Kin, flag},
    names::{Name, n},
};
use alloc::format;

/// Что раскладка спрашивает у страницы.
pub trait Facts {
    /// Собственный размер картинки, видео, холста.
    fn natural(&self, dom: &Dom, id: Id) -> Natural;
}
struct Work<'a> {
    dom: &'a mut Dom,
    facts: &'a dyn Facts,
}
/// Коробка, которая сейчас наполняется.
struct Maker {
    at: At,
    /// Готовые дети-коробки.
    blocks: Vec<At>,
    run: Inline,
    /// Коробки внутри строк: плавающие, вынутые, стоящие в строке.
    inner: Vec<At>,
    open: Vec<u16>,
    /// Последним был пробел, который сольётся со следующим.
    space: bool,
    /// В строках есть что показать.
    solid: bool,
    /// Обёртка для того, что в таблице стоит не на своём месте.
    sub: Option<Box<Maker>>,
}
/// Какая часть таблицы.
fn table_part(word: Word) -> Option<Sort> {
    Some(match word {
        w::table_cell => Sort::Cell,
        w::table_row => Sort::Row,
        w::table_row_group | w::table_header_group | w::table_footer_group => Sort::Group,
        w::table_caption => Sort::Caption,
        w::table_column | w::table_column_group => Sort::Column,
        _ => return None,
    })
}
/// Содержимое рисует не раскладка.
pub fn is_image(dom: &Dom, id: Id) -> bool {
    let node = &dom[id];
    match node.space {
        Kin::Svg => node.tag == n::svg,
        Kin::Html => matches!(node.tag, n::img | n::canvas | n::video | n::iframe | n::embed | n::input | n::textarea | n::select | n::progress | n::meter | n::audio),
        Kin::Math | Kin::Other => false,
    }
}
fn is_inline(word: Word) -> bool {
    matches!(word, w::inline | w::ruby | w::ruby_text)
}
fn is_atom(word: Word) -> bool {
    matches!(word, w::inline_block | w::inline_flex | w::inline_grid | w::inline_table | w::webkit_inline_box)
}
/// Дети в том порядке, в каком их видно: внутреннее дерево вместо обычных детей, а в его `<slot>` — дети хозяина.
pub fn flat_children(dom: &Dom, id: Id) -> Vec<Id> {
    let shadow = dom.shadow(id);
    if shadow != 0 {
        return dom.children(shadow).collect();
    }
    if dom[id].is(n::slot) {
        let host = dom.host(dom.root_of(id));
        if host != 0 {
            let name = dom[id].attr(n::name).unwrap_or("");
            let given: Vec<Id> = dom.children(host).filter(|child| matches!(dom[*child].kind, Kind::Element | Kind::Text) && dom[*child].attr(n::slot).unwrap_or("") == name).collect();
            if !given.is_empty() {
                return given;
            }
        }
    }
    dom.children(id).collect()
}

impl Layout {
    fn grab(&mut self, node: Id, part: Part, sort: Sort, style: Rc<Style>) -> At {
        let bx = self.blank(node, part, sort, style);
        match self.free.pop() {
            Some(at) => {
                self[at] = bx;
                at
            }
            None => {
                self.boxes.push(bx);
                self.boxes.len() as At - 1
            }
        }
    }
    fn drop_box(&mut self, dom: &mut Dom, at: At) {
        let kids = core::mem::take(&mut self[at].kids);
        for kid in kids {
            if self[kid].up == at {
                self.drop_box(dom, kid);
            }
        }
        let node = self[at].node;
        if dom.nodes.get(node as usize).is_some_and(|node| node.layout == at) {
            dom[node].layout = 0;
        }
        let (part, sort, style) = (Part::Nameless, Sort::Block, self.first.clone());
        self[at] = self.blank(0, part, sort, style);
        self.free.push(at);
    }
    /// Собрать заново то, что поменялось. Ответ — было ли что.
    pub(super) fn rebuild(&mut self, dom: &mut Dom, facts: &dyn Facts) -> bool {
        let html = dom.html();
        let shown = html != 0 && dom[html].style.as_ref().is_some_and(|style| !style.is(p::display, w::none));
        if !shown || self.root != 0 && dom[html].layout != self.root {
            let had = self.root;
            if had != 0 {
                self.drop_box(dom, had);
                self.root = 0;
            }
            if !shown {
                return had != 0;
            }
        }
        let mut work = Work { dom, facts };
        if self.root == 0 {
            self.root = self.make(&mut work, html, Role::Flow);
            let root = self.root;
            self[root].up = 0;
            work.dom[DOCUMENT].flags &= !(flag::RESHAPE | flag::RESHAPE_BELOW);
            return true;
        }
        if work.dom[DOCUMENT].flags & (flag::RESHAPE | flag::RESHAPE_BELOW) == 0 {
            return false;
        }
        work.dom[DOCUMENT].flags &= !(flag::RESHAPE | flag::RESHAPE_BELOW);
        self.visit(&mut work, html);
        true
    }
    /// Обновить то, что внутри узла. Ответ `true` — у узла нет своей коробки, собирать надо ту, в которой он стоит.
    fn visit(&mut self, work: &mut Work, id: Id) -> bool {
        let flags = work.dom[id].flags;
        if flags & (flag::RESHAPE | flag::RESHAPE_BELOW) == 0 {
            return false;
        }
        if work.dom[id].kind != Kind::Element || work.dom[id].style.as_ref().is_none_or(|style| style.is(p::display, w::none)) {
            return false;
        }
        let at = work.dom[id].layout;
        if at == 0 {
            return true;
        }
        let mut need = flags & flag::RESHAPE != 0;
        if !need {
            for child in flat_children(work.dom, id) {
                need |= self.visit(work, child);
            }
            work.dom[id].flags &= !(flag::RESHAPE | flag::RESHAPE_BELOW);
        }
        if need {
            self.fill(work, at);
            self.soil(at);
        }
        false
    }
    fn sort_of(dom: &Dom, id: Id, style: &Style) -> Sort {
        if is_image(dom, id) {
            return Sort::Image;
        }
        match style.word(p::display) {
            w::flex | w::inline_flex => Sort::Flex,
            w::grid | w::inline_grid => Sort::Grid,
            w::table | w::inline_table => Sort::Table,
            word => table_part(word).unwrap_or(Sort::Block),
        }
    }
    /// Коробка элемента: прежняя, если годится, или новая.
    fn make(&mut self, work: &mut Work, id: Id, role: Role) -> At {
        let style = work.dom[id].style.clone().unwrap_or_else(|| self.first.clone());
        let sort = Layout::sort_of(work.dom, id, &style);
        let old = work.dom[id].layout;
        if old != 0 && self[old].node == id && self[old].sort == sort && self[old].part == Part::Own {
            self.visit(work, id);
            (self[old].style, self[old].role) = (style, role);
            return old;
        }
        let at = self.grab(id, Part::Own, sort, style);
        self[at].role = role;
        work.dom[id].layout = at;
        self.fill(work, at);
        at
    }
    fn nameless(&mut self, node: Id, sort: Sort, like: &Rc<Style>) -> At {
        let mut style = like.nameless(&self.first);
        let shown = match sort {
            Sort::Table => w::table,
            Sort::Row => w::table_row,
            Sort::Cell => w::table_cell,
            _ => w::block,
        };
        style.set(p::display, Val::Word(shown));
        self.grab(node, Part::Nameless, sort, Rc::new(style))
    }
    fn maker(&self, at: At) -> Maker {
        let bx = &self[at];
        let mut run = Inline::default();
        run.spans.push(Span { node: bx.node, part: bx.part, style: bx.style.clone(), up: 0, left: false, right: false, real: false });
        Maker { at, blocks: Vec::new(), run, inner: Vec::new(), open: alloc::vec![0], space: true, solid: false, sub: None }
    }
    /// Собрать содержимое коробки элемента.
    fn fill(&mut self, work: &mut Work, at: At) {
        let id = self[at].node;
        let old = core::mem::take(&mut self[at].kids);
        self[at].inline = None;
        self[at].rare = None;
        if self[at].part == Part::Own {
            work.dom[id].flags &= !(flag::RESHAPE | flag::RESHAPE_BELOW);
            if let Some(style) = &work.dom[id].style {
                self[at].style = style.clone();
            }
            self[at].middle = work.dom[id].is(n::button);
            let count = |name: Name| work.dom[id].attr(name).and_then(crate::bind::leading_int).map(|count| count.clamp(0, 1000) as u16);
            match self[at].sort {
                Sort::Cell => (self[at].wide, self[at].tall) = (count(n::colspan).unwrap_or(1).max(1), count(n::rowspan).unwrap_or(1)),
                Sort::Column => self[at].wide = count(n::span).unwrap_or(1).max(1),
                _ => {}
            }
        }
        if self[at].sort == Sort::Image {
            let natural = self.natural(work, id);
            if natural != Natural::default() {
                self[at].rare.get_or_insert_default().natural = natural;
            }
        } else if self[at].sort != Sort::Column {
            let mut maker = self.maker(at);
            let style = self[at].style.clone();
            if style.is(p::display, w::list_item) {
                self.mark_item(work, &mut maker, id, &style);
            }
            self.inside(work, &mut maker, id);
            self.finish(maker);
        }
        self.stamp += 1;
        let stamp = self.stamp;
        for index in 0..self[at].kids.len() {
            let kid = self[at].kids[index];
            self[kid].stamp = stamp;
            self[kid].up = at;
        }
        for kid in old {
            if self[kid].up == at && self[kid].stamp != stamp {
                self.drop_box(work.dom, kid);
            }
        }
        self[at].dirty = true;
        self[at].range.0 = Maybe::NONE;
    }
    /// Приписанное стилем до содержимого, само содержимое, приписанное после.
    fn inside(&mut self, work: &mut Work, maker: &mut Maker, id: Id) {
        let style = work.dom[id].style.clone();
        let (before, after) = style.as_ref().map_or((None, None), |style| (style.before.clone(), style.after.clone()));
        if let Some(style) = before {
            self.pseudo(work, maker, id, Part::Before, style);
        }
        for child in flat_children(work.dom, id) {
            match work.dom[child].kind {
                Kind::Text => {
                    let text = core::mem::take(&mut work.dom[child].text);
                    self.add_text(maker, &text);
                    work.dom[child].text = text;
                }
                Kind::Element => self.add(work, maker, child),
                _ => {}
            }
        }
        if let Some(style) = after {
            self.pseudo(work, maker, id, Part::After, style);
        }
    }
    fn add(&mut self, work: &mut Work, maker: &mut Maker, id: Id) {
        let Some(style) = work.dom[id].style.clone() else { return };
        let shown = style.word(p::display);
        if shown == w::none {
            return;
        }
        let part = table_part(shown);
        if self.wrapped(work, maker, part, &mut |this, work, maker| this.add(work, maker, id)) {
            return;
        }
        let image = is_image(work.dom, id);
        let away = matches!(style.word(p::position), w::absolute | w::fixed);
        let floats = !style.is(p::float, w::none) && !matches!(self[maker.at].sort, Sort::Flex | Sort::Grid);
        if away || floats {
            let at = self.make(work, id, if away { Role::Away } else { Role::Float });
            self.put_aside(maker, at, if away { Do::Away } else { Do::Float });
            return;
        }
        if work.dom[id].is(n::br) {
            // `<br clear=all>`: следующая строка начнётся под плавающими коробками.
            let side = work.dom[id].style.as_ref().map_or(w::none, |style| style.word(p::clear));
            self.put(maker, Do::Break, side.0 as u32, 0);
            maker.space = true;
            maker.solid = true;
            return;
        }
        if work.dom[id].is(n::wbr) {
            self.add_text(maker, "\u{200B}");
            return;
        }
        if shown == w::contents || is_inline(shown) && !image {
            let real = shown != w::contents;
            if work.dom[id].layout != 0 {
                let old = work.dom[id].layout;
                if self[old].node == id && self[old].part == Part::Own {
                    // Раньше у элемента была коробка: её уберёт прежний хозяин.
                    work.dom[id].layout = 0;
                }
            }
            work.dom[id].flags &= !(flag::RESHAPE | flag::RESHAPE_BELOW);
            let style = if real { style } else { Rc::new(style.nameless(&self.first)) };
            // Контейнеру без строк обёртка для `contents` не нужна: его дети становятся детьми контейнера.
            self.open(maker, id, Part::Own, style, real);
            self.inside(work, maker, id);
            self.close(maker);
            return;
        }
        let items = matches!(self[maker.at].sort, Sort::Flex | Sort::Grid);
        if !items && (is_atom(shown) || image && is_inline(shown)) {
            let at = self.make(work, id, Role::Atom);
            self.put(maker, Do::Atom, at, 0);
            maker.inner.push(at);
            self[at].span = *maker.open.last().unwrap_or(&0);
            (maker.space, maker.solid) = (false, true);
            return;
        }
        let at = self.make(work, id, Role::Flow);
        self.put_block(maker, at);
    }
    /// Части таблицы вне таблицы и посторонние внутри неё получают недостающую обёртку. Ответ — забрала ли их обёртка.
    fn wrapped(&mut self, work: &mut Work, maker: &mut Maker, part: Option<Sort>, run: &mut dyn FnMut(&mut Layout, &mut Work, &mut Maker)) -> bool {
        let want = match (self[maker.at].sort, part) {
            (Sort::Row, Some(Sort::Cell)) | (Sort::Group, Some(Sort::Row)) | (Sort::Table, Some(Sort::Group | Sort::Row | Sort::Caption | Sort::Column)) => None,
            (Sort::Row, _) => Some(Sort::Cell),
            (Sort::Group | Sort::Table, _) => Some(Sort::Row),
            (_, Some(Sort::Column)) => None,
            (_, Some(_)) => Some(Sort::Table),
            _ => None,
        };
        let Some(want) = want else {
            self.end_sub(maker);
            return false;
        };
        if maker.sub.is_none() {
            if want == Sort::Table {
                self.end_run(maker);
            }
            let (node, style) = (self[maker.at].node, maker.run.spans[*maker.open.last().unwrap_or(&0) as usize].style.clone());
            let at = self.nameless(node, want, &style);
            maker.sub = Some(Box::new(self.maker(at)));
        }
        if let Some(mut sub) = maker.sub.take() {
            run(self, work, &mut sub);
            maker.sub = Some(sub);
        }
        true
    }
    fn end_sub(&mut self, maker: &mut Maker) {
        if let Some(sub) = maker.sub.take() {
            let at = sub.at;
            self.finish(*sub);
            maker.blocks.push(at);
        }
    }
    /// Коробка, которая занимает всю ширину: строки до неё и после неё — разные.
    fn put_block(&mut self, maker: &mut Maker, at: At) {
        self.end_run(maker);
        maker.blocks.push(at);
    }
    /// Плавающая или вынутая коробка: в строке запоминается место, где она записана.
    fn put_aside(&mut self, maker: &mut Maker, at: At, what: Do) {
        self.end_sub(maker);
        if maker.open.len() > 1 || maker.solid {
            self[at].span = *maker.open.last().unwrap_or(&0);
            let below = self[at].style.is(p::was_inline, w::none);
            self.put(maker, what, at, below as u32);
            maker.inner.push(at);
        } else {
            maker.blocks.push(at);
        }
    }
    fn put(&mut self, maker: &mut Maker, what: Do, from: u32, to: u32) {
        let span = *maker.open.last().unwrap_or(&0);
        maker.run.items.push(Item { what, span, from, to });
    }
    fn open(&mut self, maker: &mut Maker, node: Id, part: Part, style: Rc<Style>, real: bool) {
        let up = *maker.open.last().unwrap_or(&0);
        if real && (0..4).any(|side| style.border(side) > 0.0 || side % 2 == 1 && (style.length(props::PADDING[side], 0.0) != Some(0.0) || !matches!(style.length(props::MARGIN[side], 0.0), Some(0.0) | None))) {
            maker.solid = true;
        }
        maker.run.spans.push(Span { node, part, style, up, left: real, right: real, real });
        maker.open.push(maker.run.spans.len() as u16 - 1);
        self.put(maker, Do::Open, 0, 0);
    }
    fn close(&mut self, maker: &mut Maker) {
        self.end_sub(maker);
        self.put(maker, Do::Close, 0, 0);
        maker.open.pop();
    }
    /// Строки закончились: завернуть их в безымянную коробку. Открытые элементы продолжатся в следующих строках.
    fn end_run(&mut self, maker: &mut Maker) {
        let open = maker.open.clone();
        for index in (1..open.len()).rev() {
            maker.run.spans[open[index] as usize].right = false;
            maker.run.items.push(Item { what: Do::Close, span: open[index], from: 0, to: 0 });
        }
        let mut fresh = Inline::default();
        fresh.spans.push(maker.run.spans[0].clone());
        maker.open.truncate(1);
        for (index, old) in open.iter().enumerate().skip(1) {
            let mut span = maker.run.spans[*old as usize].clone();
            (span.left, span.right) = (false, span.real);
            span.up = index as u16 - 1;
            fresh.spans.push(span);
            fresh.items.push(Item { what: Do::Open, span: index as u16, from: 0, to: 0 });
            maker.open.push(index as u16);
        }
        let run = core::mem::replace(&mut maker.run, fresh);
        let inner = core::mem::take(&mut maker.inner);
        if maker.solid {
            let style = run.spans[0].style.clone();
            let at = self.nameless(self[maker.at].node, Sort::Block, &style);
            for kid in &inner {
                self[*kid].up = at;
            }
            self[at].kids = inner;
            self.keep_lines(at, run);
            maker.blocks.push(at);
        } else {
            // Одни пробелы: строк не будет, но вынутые из потока коробки остаются.
            maker.blocks.extend(inner);
        }
        (maker.space, maker.solid) = (true, false);
    }
    fn keep_lines(&mut self, at: At, mut run: Inline) {
        run.text.shrink_to_fit();
        run.items.shrink_to_fit();
        run.spans.shrink_to_fit();
        self[at].inline = Some(Box::new(run));
    }
    fn finish(&mut self, mut maker: Maker) {
        self.end_sub(&mut maker);
        let at = maker.at;
        let items = matches!(self[at].sort, Sort::Flex | Sort::Grid | Sort::Table | Sort::Group | Sort::Row);
        if maker.blocks.is_empty() && !items && maker.solid {
            for kid in &maker.inner {
                self[*kid].up = at;
            }
            self[at].kids = maker.inner;
            self.keep_lines(at, maker.run);
        } else {
            self.end_run(&mut maker);
            for kid in &maker.blocks {
                self[*kid].up = at;
            }
            self[at].kids = maker.blocks;
        }
    }

    // ───────── Текст ─────────

    fn add_text(&mut self, maker: &mut Maker, text: &str) {
        let span = *maker.open.last().unwrap_or(&0);
        let style = maker.run.spans[span as usize].style.clone();
        let space = style.word(p::white_space);
        let (keep_spaces, keep_lines) = (matches!(space, w::pre | w::pre_wrap | w::break_spaces), matches!(space, w::pre | w::pre_wrap | w::break_spaces | w::pre_line));
        let blank = !keep_spaces && text.bytes().all(|byte| byte.is_ascii_whitespace());
        if blank && (matches!(self[maker.at].sort, Sort::Table | Sort::Group | Sort::Row) || maker.sub.is_some() || !maker.solid && !keep_lines && maker.space) {
            return;
        }
        if let Some(mut sub) = maker.sub.take() {
            // Текст прямо в таблице идёт в ту же обёртку, что и соседи.
            if matches!(self[maker.at].sort, Sort::Table | Sort::Group | Sort::Row) {
                self.add_text(&mut sub, text);
                maker.sub = Some(sub);
                return;
            }
            maker.sub = Some(sub);
            self.end_sub(maker);
        } else if matches!(self[maker.at].sort, Sort::Table | Sort::Group | Sort::Row) {
            let want = if self[maker.at].sort == Sort::Row { Sort::Cell } else { Sort::Row };
            let node = self[maker.at].node;
            let at = self.nameless(node, want, &style);
            let mut sub = self.maker(at);
            self.add_text(&mut sub, text);
            maker.sub = Some(Box::new(sub));
            return;
        }
        let change = style.word(p::text_transform);
        let from = maker.run.text.len();
        let mut start = from;
        let mut word_begins = maker.space || from == 0 || maker.run.text.ends_with(|letter: char| !letter.is_alphanumeric());
        let mut column = 0;
        for letter in text.chars() {
            if letter == '\n' && keep_lines || letter == '\r' {
                if letter == '\r' {
                    continue;
                }
                // Пробелы перед концом строки пропадают.
                if !keep_spaces {
                    while maker.run.text.len() > start && maker.run.text.ends_with(' ') {
                        maker.run.text.pop();
                    }
                }
                let end = maker.run.text.len();
                if end > start {
                    self.put(maker, Do::Text, start as u32, end as u32);
                }
                self.put(maker, Do::Break, 0, 0);
                (start, maker.space, maker.solid, column, word_begins) = (end, true, true, 0, true);
                continue;
            }
            if matches!(letter, ' ' | '\n' | '\t' | '\x0C') {
                word_begins = true;
                if keep_spaces {
                    let count = if letter == '\t' { let size = style.number(p::tab_size).max(1.0) as usize; size - column % size } else { 1 };
                    for _ in 0..count {
                        maker.run.text.push(' ');
                    }
                    column += count;
                    maker.solid = true;
                } else if !maker.space {
                    maker.run.text.push(' ');
                    maker.space = true;
                }
                continue;
            }
            (maker.space, maker.solid) = (false, true);
            column += 1;
            match change {
                w::uppercase => maker.run.text.extend(letter.to_uppercase()),
                w::lowercase => maker.run.text.extend(letter.to_lowercase()),
                w::capitalize if word_begins => maker.run.text.extend(letter.to_uppercase()),
                _ => maker.run.text.push(letter),
            }
            word_begins = !letter.is_alphanumeric() && letter != '\'' && letter != '’';
        }
        let end = maker.run.text.len();
        if end > start {
            self.put(maker, Do::Text, start as u32, end as u32);
        }
    }
    /// То, что стиль приписал до или после содержимого: `content: "→"`.
    fn pseudo(&mut self, work: &mut Work, maker: &mut Maker, id: Id, part: Part, style: Rc<Style>) {
        let text = content(work.dom, id, part, &style);
        let shown = style.word(p::display);
        let away = matches!(style.word(p::position), w::absolute | w::fixed);
        let floats = !style.is(p::float, w::none);
        let items = matches!(self[maker.at].sort, Sort::Flex | Sort::Grid);
        if is_inline(shown) && !away && !floats && !items {
            self.open(maker, id, part, style, true);
            self.add_text(maker, &text);
            self.close(maker);
            return;
        }
        let sort = match shown {
            w::flex | w::inline_flex => Sort::Flex,
            w::grid | w::inline_grid => Sort::Grid,
            w::table | w::inline_table => Sort::Table,
            _ => Sort::Block,
        };
        let at = self.grab(id, part, sort, style);
        let mut inner = self.maker(at);
        self.add_text(&mut inner, &text);
        self.finish(inner);
        if away || floats && !items {
            self[at].role = if away { Role::Away } else { Role::Float };
            self.put_aside(maker, at, if away { Do::Away } else { Do::Float });
        } else if is_atom(shown) && !items {
            self[at].role = Role::Atom;
            self.end_sub(maker);
            self.put(maker, Do::Atom, at, 0);
            maker.inner.push(at);
            (maker.space, maker.solid) = (false, true);
        } else {
            self.end_sub(maker);
            self.put_block(maker, at);
        }
    }

    // ───────── Списки ─────────

    fn mark_item(&mut self, work: &mut Work, maker: &mut Maker, id: Id, style: &Rc<Style>) {
        let text = match style.get(p::list_style_type) {
            Val::Word(w::none) => return,
            Val::Text(text) => String::from(&**text),
            Val::Word(word) => marker_text(*word, item_number(work.dom, id)),
            _ => "•".into(),
        };
        if style.is(p::list_style_position, w::inside) {
            self.add_text(maker, &text);
            // За кружком и квадратиком — место в одну букву «M», за номером — обычный пробел.
            self.add_text(maker, if matches!(&*text, "•" | "◦" | "▪") { "\u{2003}" } else { " " });
        } else {
            self[maker.at].rare.get_or_insert_default().marker = Some(text.into());
        }
    }

    // ───────── Собственные размеры ─────────

    fn natural(&mut self, work: &mut Work, id: Id) -> Natural {
        let tag = work.dom[id].tag;
        if !matches!(tag, n::input | n::textarea | n::select | n::progress | n::meter | n::audio) || work.dom[id].space != Kin::Html {
            return work.facts.natural(work.dom, id);
        }
        let style = work.dom[id].style.clone().unwrap_or_else(|| self.first.clone());
        let font = self.fonts.of(&style);
        let size = style.font_size();
        let own = self.fonts.list[font as usize].line;
        // У поля со списком высота строки всегда своя.
        let line = if tag == n::select && !style.is(p::appearance, w::none) { own } else { style.line_height().unwrap_or(own) };
        let number = |name: Name, usual: f32| work.dom[id].attr(name).and_then(|text| text.trim().parse::<f32>().ok()).filter(|number| *number > 0.0).unwrap_or(usual);
        let (width, height) = match tag {
            n::textarea => (number(n::cols, 20.0) * self.fonts.width(font, "0") + 15.0, number(n::rows, 2.0) * line),
            n::select => {
                let options = element::options(work.dom, id);
                let widest = options.iter().map(|option| self.fonts.width(font, option_text(work.dom, *option).trim())).fold(0.0, f32::max);
                let rows = if work.dom[id].has_attr(n::multiple) { number(n::size, 4.0) } else { number(n::size, 1.0) };
                // Вокруг текста поле оставляет место себе: слева — отступ, справа — стрелку. Отступы страницы прибавляются к нему.
                let (side, lid) = if style.is(p::appearance, w::none) { (0.0, 0.0) } else { (CHOICE_LEFT + CHOICE_RIGHT, 2.0) };
                if rows > 1.0 { (widest + 4.0, rows * (line + 2.0)) } else { (widest + side, line + lid) }
            }
            n::audio => (300.0, 40.0),
            n::input => match &*work.dom[id].attr(n::r#type).unwrap_or("text").to_ascii_lowercase() {
                kind @ ("submit" | "reset" | "button") => {
                    let text = select::field_value(work.dom, id);
                    let text = if text.is_empty() && !work.dom[id].has_attr(n::value) { button_text(kind).into() } else { text };
                    (self.fonts.width(font, &text), line)
                }
                "image" => return work.facts.natural(work.dom, id),
                "file" => (size * 17.0, line),
                "checkbox" | "radio" => return Natural { width: Some(13.0), height: Some(13.0), ratio: None, base: Some(6.5) },
                _ => (number(n::size, 20.0) * size * 0.4414 + size * 3.85, line),
            },
            _ => (0.0, line),
        };
        let font = &self.fonts.list[font as usize];
        // Поле с одной строкой стоит в тексте так, чтобы его буквы были на одной линии с соседними.
        let one = !matches!(tag, n::textarea | n::progress | n::meter | n::audio);
        let base = one.then_some((font.ascent - font.descent) / 2.0);
        Natural { width: Some(width), height: Some(height), ratio: None, base }
    }
}
/// Сколько места в поле со списком слева и справа от текста.
pub const CHOICE_LEFT: f32 = 4.0;
const CHOICE_RIGHT: f32 = 16.0;
pub fn button_text(kind: &str) -> &'static str {
    match kind {
        "submit" => "Submit",
        "reset" => "Reset",
        _ => "",
    }
}
pub fn option_text(dom: &Dom, option: Id) -> String {
    dom[option].attr(n::label).filter(|text| !text.is_empty()).map_or_else(|| dom.text_of(option), String::from)
}
/// Который по счёту пункт списка.
fn item_number(dom: &Dom, id: Id) -> i32 {
    let list = dom[id].parent;
    let whole = |id: Id, name: Name| dom[id].attr(name).and_then(crate::bind::leading_int);
    let is_item = |id: &Id| dom[*id].is_element() && dom[*id].style.as_ref().is_some_and(|style| style.is(p::display, w::list_item));
    let back = dom[list].has_attr(n::reversed);
    let first = whole(list, n::start).unwrap_or_else(|| if back { dom.children(list).filter(is_item).count() as i32 } else { 1 });
    let step = if back { -1 } else { 1 };
    let mut number = first - step;
    for item in dom.children(list).filter(is_item) {
        number = whole(item, n::value).unwrap_or(number + step);
        if item == id {
            break;
        }
    }
    number
}
fn marker_text(kind: Word, number: i32) -> String {
    match kind {
        w::disc => "•".into(),
        w::circle => "◦".into(),
        w::square => "▪".into(),
        w::disclosure_closed => "▸".into(),
        w::disclosure_open => "▾".into(),
        _ => format!("{}.", counter_text(kind, number)),
    }
}
/// Число словами списка: 4 → `4`, `d`, `iv`.
fn counter_text(kind: Word, number: i32) -> String {
    let letters = |first: u8| {
        let (mut left, mut text) = (number, Vec::new());
        while left > 0 {
            left -= 1;
            text.insert(0, first + (left % 26) as u8);
            left /= 26;
        }
        String::from_utf8(text).unwrap_or_default()
    };
    let roman = || {
        const SIGNS: [(i32, &str); 13] = [(1000, "m"), (900, "cm"), (500, "d"), (400, "cd"), (100, "c"), (90, "xc"), (50, "l"), (40, "xl"), (10, "x"), (9, "ix"), (5, "v"), (4, "iv"), (1, "i")];
        let (mut left, mut text) = (number, String::new());
        for (value, sign) in SIGNS {
            while left >= value && number < 4000 {
                text.push_str(sign);
                left -= value;
            }
        }
        text
    };
    match kind {
        w::none => String::new(),
        w::disc => "•".into(),
        w::circle => "◦".into(),
        w::square => "▪".into(),
        w::lower_alpha | w::lower_latin if number > 0 => letters(b'a'),
        w::upper_alpha | w::upper_latin if number > 0 => letters(b'A'),
        w::lower_roman if number > 0 => roman(),
        w::upper_roman if number > 0 => roman().to_ascii_uppercase(),
        w::decimal_leading_zero => format!("{number:02}"),
        _ => format!("{number}"),
    }
}
/// Текст из свойства `content`.
pub fn content(dom: &Dom, id: Id, part: Part, style: &Style) -> String {
    let mut text = String::new();
    for item in style.get(p::content).parts() {
        match item {
            Val::Text(part) => text.push_str(part),
            Val::Word(w::open_quote) => text.push('“'),
            Val::Word(w::close_quote) => text.push('”'),
            Val::Func(func) => {
                let name = match func.args.first() {
                    Some(Val::Name(name)) => String::from(&**name),
                    Some(Val::Word(word)) => word.text().into(),
                    _ => continue,
                };
                let kind = func.args.iter().skip(1).rev().find_map(Val::word).unwrap_or(w::decimal);
                match func.name {
                    w::attr => text.push_str(dom.names.find(&name).and_then(|name| dom[id].attr(name)).unwrap_or("")),
                    w::counter => text.push_str(&counter_text(kind, counters(dom, id, part, &name).last().copied().unwrap_or(0))),
                    w::counters => {
                        let by = func.args.iter().find_map(|arg| if let Val::Text(by) = arg { Some(&**by) } else { None }).unwrap_or(".");
                        let list: Vec<String> = counters(dom, id, part, &name).into_iter().map(|number| counter_text(kind, number)).collect();
                        text.push_str(&list.join(by));
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    text
}
/// Счётчики стилей (`counter-increment`): пройти страницу до этого места и посчитать.
fn counters(dom: &Dom, id: Id, part: Part, name: &str) -> Vec<i32> {
    // Каждый счётчик живёт, пока не кончится родитель того, кто его завёл.
    let mut stack: Vec<(Id, i32)> = Vec::new();
    let change = |style: &Style, prop: Prop, usual: i32| {
        let mut parts = style.get(prop).parts().iter().peekable();
        let mut found = None;
        while let Some(part) = parts.next() {
            let own = match part {
                Val::Name(one) => **one == *name,
                Val::Word(word) => word.text() == name,
                _ => false,
            };
            let number = parts.next_if(|next| next.number().is_some()).and_then(Val::number);
            if own {
                found = Some(number.map_or(usual, |number| number as i32));
            }
        }
        found
    };
    let apply = |style: &Style, parent: Id, stack: &mut Vec<(Id, i32)>| {
        if let Some(value) = change(style, p::counter_reset, 0) {
            if stack.last().is_some_and(|top| top.0 == parent) {
                stack.pop();
            }
            stack.push((parent, value));
        }
        if let Some(step) = change(style, p::counter_increment, 1) {
            match stack.last_mut() {
                Some(top) => top.1 += step,
                None => stack.push((parent, step)),
            }
        }
    };
    let mut at = dom.html();
    while at != 0 {
        let style = dom[at].style.as_ref().filter(|style| !style.is(p::display, w::none));
        if let Some(style) = style {
            while stack.last().is_some_and(|top| top.0 != DOCUMENT && !dom.contains(top.0, at)) {
                stack.pop();
            }
            apply(style, dom[at].parent, &mut stack);
            if let Some(before) = &style.before {
                apply(before, at, &mut stack);
            }
            if at == id && part != Part::After {
                break;
            }
            if at == id && let Some(after) = &style.after {
                apply(after, at, &mut stack);
                break;
            }
        }
        at = dom.follow(at, DOCUMENT, style.is_some());
    }
    stack.into_iter().map(|one| one.1).collect()
}
