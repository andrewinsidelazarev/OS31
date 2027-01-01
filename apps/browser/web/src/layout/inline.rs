//! Строки: буквы, слова и всё, что стоит между ними.
//!
//! Абзац приходит сюда лентой событий: «текст», «начался `<b>`», «кончился `<b>`», «картинка», «конец строки». Лента читается слева
//! направо, ширины букв складываются. Когда очередная буква не помещается, лента отматывается к последнему месту, где строку можно
//! было закончить (обычно к пробелу), строка готова — и всё повторяется со следующей.
//!
//! Высоту строки решает самое высокое, что в ней стоит. Все буквы строки стоят на одной общей линии — БАЗОВОЙ; хвосты «р» и «у»
//! свисают под неё. `vertical-align` сдвигает кусок строки относительно этой линии.
use super::{block::Flow, *};
use crate::{css::value::Unit, float::floor};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Do {
    /// Буквы с `from` до `to` из общего текста абзаца.
    Text,
    /// Начался и кончился элемент строки (`<b>`, `<a>`): номер — в `span`.
    Open,
    Close,
    /// Коробка (её номер — в `from`), стоящая в строке, плавающая рядом или вынутая совсем.
    Atom,
    Float,
    Away,
    /// Конец строки, который попросил автор.
    Break,
}
#[derive(Clone, Copy, Debug)]
pub struct Item {
    pub what: Do,
    pub span: u16,
    pub from: u32,
    pub to: u32,
}
/// Элемент строки.
#[derive(Clone)]
pub struct Span {
    pub node: Id,
    pub part: Part,
    pub style: Rc<Style>,
    /// Внутри какого элемента строки он стоит.
    pub up: u16,
    /// Есть ли у куска левый и правый край: у продолжения на следующей строке левого края нет.
    pub left: bool,
    pub right: bool,
    /// `false` — обёртка без своего вида: сам абзац или `display: contents`.
    pub real: bool,
}
#[derive(Clone, Copy, Debug)]
pub struct Line {
    pub y: f32,
    pub h: f32,
    pub base: f32,
    /// Куски этой строки: с которого по который.
    pub from: u32,
    pub to: u32,
}
/// Чем закончить кусок текста, если его обрезали.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Tail {
    #[default]
    None,
    Dots,
    Hyphen,
}
/// Готовый кусок строки. Место — от угла рамки коробки, в которой стоят строки.
#[derive(Clone, Copy, Debug)]
pub struct Frag {
    pub what: Do,
    pub span: u16,
    pub from: u32,
    pub to: u32,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// Сколько добавить к каждому пробелу, чтобы строка заняла всю ширину.
    pub extra: f32,
    pub tail: Tail,
}
#[derive(Default)]
pub struct Inline {
    pub text: String,
    pub items: Vec<Item>,
    pub spans: Vec<Span>,
    pub lines: Vec<Line>,
    pub frags: Vec<Frag>,
}
/// Кусок строки, которая ещё собирается.
#[derive(Clone, Copy)]
pub struct Run {
    what: Do,
    span: u16,
    from: u32,
    to: u32,
    w: f32,
    tail: Tail,
}
/// Всё, что нужно знать об элементе строки при сложении ширин и высот.
struct Mark {
    font: u16,
    /// Сколько места выше и ниже базовой линии он требует.
    up: f32,
    down: f32,
    ascent: f32,
    descent: f32,
    line: f32,
    x_height: f32,
    size: f32,
    /// Насколько его линия ниже общей.
    shift: f32,
    edge: Edge,
    letter: f32,
    space: f32,
    /// Можно ли переносить; беречь ли пробелы; рвать ли слова где угодно всегда или только от безысходности.
    wrap: bool,
    keep: bool,
    all: bool,
    any: bool,
    margin: (f32, f32),
    pad: (f32, f32),
}
/// К чему прижат кусок: к базовой линии, к верху или к низу строки.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Edge {
    Base,
    Top,
    Bottom,
}
/// Место, где строку можно закончить: до чего дочитана лента и что к тому времени уже стоит в строке.
#[derive(Clone, Copy)]
struct Spot {
    item: usize,
    pos: u32,
    runs: usize,
    part: Option<Run>,
}
/// Место строки.
struct Slot {
    x: f32,
    y: f32,
    width: f32,
    /// Последняя в абзаце или перед `<br>`: по ширине её не растягивают.
    last: bool,
    dots: bool,
    cut: bool,
    /// Кончилась на `<br>`.
    broken: bool,
}
const ATOM: char = '\u{FFFC}';
fn is_wide(letter: char) -> bool {
    matches!(letter as u32, 0x2E80..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF | 0xFF01..=0xFF60 | 0x1F300..=0x1FAFF | 0x20000..=0x3FFFF)
}
/// Можно ли перейти на новую строку между этими двумя знаками. Пробелы сюда не доходят: после пробела можно всегда.
fn may_break(before: char, after: char, all: bool) -> bool {
    if matches!(after, '\u{A0}' | '\u{2060}' | '\u{AD}' | '\u{200B}') || matches!(before, '\u{A0}' | '\u{2060}') {
        return false;
    }
    if matches!(before, '\u{200B}' | '\u{AD}') {
        return true;
    }
    let closing = matches!(after, ',' | '.' | '!' | '?' | ':' | ';' | ')' | ']' | '}' | '»' | '”' | '’' | '…' | '、' | '。' | '」' | '』' | '）' | '，' | '！' | '？' | '：' | '；');
    if closing {
        return false;
    }
    let opening = matches!(before, '(' | '[' | '{' | '«' | '“' | '„' | '「' | '『' | '（');
    if opening {
        return false;
    }
    before == ATOM || after == ATOM || all || is_wide(before) || is_wide(after) || matches!(before, '-' | '–' | '—' | '?') && after.is_alphabetic() || before != '—' && after == '—' && before.is_alphanumeric()
}

impl Layout {
    fn marks(&mut self, spans: &[Span], width: f32) -> Vec<Mark> {
        let mut marks: Vec<Mark> = Vec::with_capacity(spans.len());
        for (at, span) in spans.iter().enumerate() {
            let style = &*span.style;
            let number = self.fonts.of(style);
            let space_width = self.fonts.letter(number, ' ');
            let font = &self.fonts.list[number as usize];
            let line = style.line_height().unwrap_or(font.line);
            // Свободное место строки делится поровну над буквами и под ними.
            let above = floor((line - font.ascent - font.descent) / 2.0);
            let (up, down) = (font.ascent + above, line - font.ascent - above);
            let mode = style.word(p::white_space);
            let (letter, word) = (style.length(p::letter_spacing, 0.0).unwrap_or(0.0), style.length(p::word_spacing, 0.0).unwrap_or(0.0));
            let side = |list: &[Prop; 4], side: usize| style.length(list[side], width).unwrap_or(0.0);
            let real = span.real && at > 0;
            let mut mark = Mark {
                font: number,
                up,
                down,
                ascent: font.ascent,
                descent: font.descent,
                line,
                x_height: font.x_height,
                size: font.size,
                shift: 0.0,
                edge: Edge::Base,
                letter,
                space: space_width + letter + word,
                wrap: !matches!(mode, w::nowrap | w::pre),
                keep: matches!(mode, w::pre | w::pre_wrap | w::break_spaces),
                all: style.is(p::word_break, w::break_all),
                any: matches!(style.word(p::overflow_wrap), w::break_word | w::anywhere) || style.is(p::word_break, w::break_word),
                margin: if real { (side(&props::MARGIN, LEFT), side(&props::MARGIN, RIGHT)) } else { (0.0, 0.0) },
                pad: if real { (side(&props::PADDING, LEFT) + style.border(LEFT), side(&props::PADDING, RIGHT) + style.border(RIGHT)) } else { (0.0, 0.0) },
            };
            if at > 0 {
                let up = &marks[span.up as usize];
                if real {
                    (mark.shift, mark.edge) = level(style, mark.up, mark.down, up, mark.line);
                } else {
                    (mark.shift, mark.edge) = (up.shift, up.edge);
                }
            }
            marks.push(mark);
        }
        marks
    }
    /// Сколько коробка, стоящая в строке, занимает выше и ниже общей базовой линии.
    fn atom_level(&self, at: At, up: &Mark) -> (f32, f32, Edge) {
        let bx = &self[at];
        let base = match bx.sort {
            Sort::Block if bx.clips() => None,
            Sort::Block | Sort::Image => bx.last_base.get(),
            _ => bx.first_base.get(),
        };
        let above = bx.margin[TOP] + base.unwrap_or(bx.h + bx.margin[BOTTOM]);
        let below = bx.outer_h() - above;
        let (shift, edge) = level(&bx.style, above, below, up, bx.style.line_height().unwrap_or(bx.style.font_size() * 1.15));
        (above - shift, below + shift, edge)
    }
    /// Разложить абзац по строкам. Ответ — высота всех строк.
    pub(super) fn lines(&mut self, at: At, width: f32, height: Option<f32>, flow: &mut Flow) -> f32 {
        let Some(mut inline) = self[at].inline.take() else { return 0.0 };
        let mut runs = core::mem::take(&mut self.runs);
        inline.lines.clear();
        inline.frags.clear();
        let marks = self.marks(&inline.spans, width);
        let style = self[at].style.clone();
        let (left, top) = (self[at].inner_x(), self[at].inner_y());
        let space = Space { width, height, shrink: true, ..Space::default() };
        let clamp = style.get(p::line_clamp).number().map_or(usize::MAX, |count| (count as usize).max(1));
        let clamp = if style.is(p::overflow_y, w::visible) { usize::MAX } else { clamp };
        let mut indent = style.length(p::text_indent, width).unwrap_or(0.0);
        let mut open: Vec<u16> = alloc::vec![0];
        let mut later: Vec<At> = Vec::new();
        let (mut item, mut pos, mut y, mut floats_done) = (0usize, 0u32, 0.0f32, 0usize);
        let mut done = false;
        while !done {
            for float in later.drain(..) {
                self.put_float(at, float, y, width, flow);
            }
            let start = (item, pos);
            runs.clear();
            let (mut from, mut to) = flow.room(y, marks[0].line, width);
            let (mut x, mut solid, mut prev) = (indent, false, '\0');
            // Ширина пробела, которым строка сейчас кончается: стоять рядом с плавающей коробкой он не мешает.
            let mut gap = 0.0f32;
            let mut spot: Option<Spot> = None;
            // Сразу после пробела стоят закрывающие метки: они остаются на старой строке.
            let mut fresh_spot = false;
            let mut cut: Option<Spot> = None;
            let mut lower = false;
            let mut forced = false;
            let mut under = 0;
            'line: while item < inline.items.len() {
                let now = inline.items[item];
                let mark = &marks[now.span as usize];
                match now.what {
                    Do::Text => {
                        let begin = now.from.max(pos);
                        let mut run = Run { what: Do::Text, span: now.span, from: begin, to: begin, w: 0.0, tail: Tail::None };
                        let mut before = '\0';
                        for (offset, letter) in inline.text[begin as usize..now.to as usize].char_indices() {
                            let here = begin + offset as u32;
                            let next = here + letter.len_utf8() as u32;
                            if letter == ' ' {
                                if !solid && !mark.keep {
                                    (run.from, run.to) = (next, next);
                                    continue;
                                }
                                let wide = mark.space + self.fonts.pair(mark.font, before, ' ');
                                run.w += wide;
                                run.to = next;
                                x += wide;
                                gap = if mark.keep { 0.0 } else { wide };
                                (prev, before) = (' ', ' ');
                                if mark.wrap {
                                    spot = Some(Spot { item, pos: next, runs: runs.len(), part: Some(run) });
                                    fresh_spot = true;
                                }
                                continue;
                            }
                            fresh_spot = false;
                            if mark.wrap && prev != ' ' && prev != '\0' && may_break(prev, letter, mark.all) {
                                let mut part = run;
                                if prev == '\u{AD}' {
                                    // Слово рвётся с чёрточкой, и ей тоже нужно место.
                                    part.tail = Tail::Hyphen;
                                    part.w += self.fonts.letter(mark.font, '-');
                                }
                                if x + part.w - run.w <= to - from + 0.02 || spot.is_none() {
                                    spot = Some(Spot { item, pos: here, runs: runs.len(), part: Some(part) });
                                }
                            }
                            let wide = self.fonts.letter(mark.font, letter) + self.fonts.pair(mark.font, before, letter) + mark.letter;
                            before = letter;
                            if x + wide > to - from + 0.02 && (mark.wrap || spot.is_some()) {
                                if spot.is_some() {
                                    cut = spot;
                                    break 'line;
                                }
                                if to - from < width - 0.02 && flow.next(y).is_some() {
                                    lower = true;
                                    break 'line;
                                }
                                if mark.any && solid && mark.wrap {
                                    cut = Some(Spot { item, pos: here, runs: runs.len(), part: Some(run) });
                                    break 'line;
                                }
                            }
                            x += wide;
                            run.w += wide;
                            run.to = next;
                            (solid, prev, gap) = (true, letter, 0.0);
                        }
                        if run.to > run.from {
                            runs.push(run);
                        }
                    }
                    Do::Open => {
                        let edge = if inline.spans[now.span as usize].left { mark.margin.0 + mark.pad.0 } else { 0.0 };
                        x += edge;
                        fresh_spot = false;
                        solid |= edge > 0.0;
                        runs.push(Run { what: Do::Open, span: now.span, from: 0, to: 0, w: edge, tail: Tail::None });
                    }
                    Do::Close => {
                        let edge = if inline.spans[now.span as usize].right { mark.margin.1 + mark.pad.1 } else { 0.0 };
                        x += edge;
                        if edge > 0.0 && x > to - from + 0.02 && !fresh_spot && spot.is_some() {
                            cut = spot;
                            break 'line;
                        }
                        runs.push(Run { what: Do::Close, span: now.span, from: 0, to: 0, w: edge, tail: Tail::None });
                        if fresh_spot {
                            spot = Some(Spot { item: item + 1, pos: 0, runs: runs.len(), part: None });
                        }
                    }
                    Do::Atom => {
                        self.layout(now.from, space);
                        let wide = self[now.from].outer_w();
                        if mark.wrap && prev != ' ' && prev != '\0' && may_break(prev, ATOM, false) {
                            spot = Some(Spot { item, pos: 0, runs: runs.len(), part: None });
                        }
                        fresh_spot = false;
                        if x + wide > to - from + 0.02 {
                            if spot.is_some() {
                                cut = spot;
                                break 'line;
                            }
                            if !solid && to - from < width - 0.02 && flow.next(y).is_some() {
                                lower = true;
                                break 'line;
                            }
                        }
                        x += wide;
                        runs.push(Run { what: Do::Atom, span: now.span, from: now.from, to: 0, w: wide, tail: Tail::None });
                        (solid, prev, gap) = (true, ATOM, 0.0);
                    }
                    Do::Float => {
                        if item >= floats_done {
                            floats_done = item + 1;
                            self.edges(now.from, width);
                            self.layout(now.from, space);
                            if solid && x - gap + self[now.from].outer_w() > to - from + 0.02 {
                                later.push(now.from);
                            } else {
                                self.put_float(at, now.from, y, width, flow);
                                (from, to) = flow.room(y, marks[0].line, width);
                            }
                        }
                    }
                    Do::Away => runs.push(Run { what: Do::Away, span: now.span, from: now.from, to: now.to, w: 0.0, tail: Tail::None }),
                    Do::Break => {
                        under = now.from;
                        item += 1;
                        pos = 0;
                        forced = true;
                        break 'line;
                    }
                }
                item += 1;
                pos = 0;
            }
            if lower {
                // Рядом с плавающей коробкой слишком тесно: строка опускается под неё.
                (item, pos) = start;
                y = flow.next(y).unwrap_or(y + 1.0);
                continue;
            }
            if let Some(cut) = cut {
                runs.truncate(cut.runs);
                runs.extend(cut.part.filter(|part| part.to > part.from));
                (item, pos) = (cut.item, cut.pos);
            }
            done = item >= inline.items.len();
            if done && !solid && !forced && cut.is_none() {
                // После последней строки остались одни метки: строки из них не выйдет.
                for run in &runs {
                    if run.what == Do::Away {
                        self[run.from].still = (left + from + indent, top + y);
                    }
                }
                break;
            }
            let full = inline.lines.len() + 1 >= clamp && !done;
            let slot = Slot { x: left + from + indent, y: top + y, width: to - from - indent, last: done || forced, dots: style.is(p::text_overflow, w::ellipsis) && !style.is(p::overflow_x, w::visible), cut: full, broken: forced };
            y += self.end_line(&mut inline, &marks, &mut runs, &mut open, slot, &style);
            if let Some(side) = [w::left, w::right, w::both].into_iter().find(|side| side.0 as u32 == under) {
                y = y.max(flow.clear(side));
            }
            indent = 0.0;
            if full {
                break;
            }
        }
        for float in later {
            self.put_float(at, float, y, width, flow);
        }
        self[at].first_base = inline.lines.first().map(|line| line.base).into();
        self[at].last_base = inline.lines.last().map(|line| line.base).into();
        self[at].inline = Some(inline);
        self.runs = runs;
        y
    }
    /// Строка собрана: посчитать её высоту и расставить куски. Ответ — высота.
    fn end_line(&mut self, inline: &mut Inline, marks: &[Mark], runs: &mut Vec<Run>, open: &mut Vec<u16>, slot: Slot, style: &Style) -> f32 {
        // Пробелы в конце строки места не занимают.
        let mut hang = 0.0;
        for run in runs.iter_mut().rev() {
            match run.what {
                Do::Text => {
                    let mark = &marks[run.span as usize];
                    let text = &inline.text[run.from as usize..run.to as usize];
                    let bare = text.trim_end_matches(' ');
                    let mut gone = (text.len() - bare.len()) as f32 * mark.space;
                    if gone > 0.0 {
                        gone += self.fonts.pair(mark.font, bare.chars().next_back().unwrap_or('\0'), ' ');
                    }
                    let empty = bare.is_empty();
                    if mark.keep {
                        if mark.wrap {
                            hang += gone;
                        }
                    } else {
                        run.to = run.from + bare.len() as u32;
                        run.w -= gone;
                    }
                    if !empty {
                        break;
                    }
                }
                Do::Atom => break,
                Do::Open if run.w != 0.0 => break,
                _ => {}
            }
        }
        let mut total: f32 = runs.iter().map(|run| run.w).sum::<f32>() - hang;
        if slot.cut || slot.dots && total > slot.width + 0.02 {
            total = self.cut_line(inline, marks, runs, slot.width);
        }
        // Высота: сначала всё, что стоит на базовой линии, потом прижатое к верху и к низу.
        // На старых и переходных страницах элемент без своих букв высоты строке не добавляет: картинка в ячейке стоит без щели под ней.
        let has_text = |span: u16| runs.iter().any(|run| run.what == Do::Text && run.span == span && run.to > run.from);
        let counts = |span: u16| !self.loose || slot.broken || has_text(span) || runs.iter().any(|run| run.what == Do::Open && run.span == span && run.w != 0.0);
        let first = inline.lines.is_empty() && style.is(p::display, w::list_item);
        let (mut up, mut down, mut high, mut from_bottom) = if counts(0) || first { (marks[0].up, marks[0].down, 0.0f32, false) } else { (0.0, 0.0, 0.0, false) };
        let mut add = |above: f32, below: f32, edge: Edge| {
            if edge == Edge::Base {
                (up, down) = (up.max(above), down.max(below));
            } else if above + below > high {
                (high, from_bottom) = (above + below, edge == Edge::Bottom);
            }
        };
        for span in open.iter().copied().chain(runs.iter().filter(|run| run.what == Do::Open).map(|run| run.span)) {
            let mark = &marks[span as usize];
            if counts(span) {
                add(mark.up - mark.shift, mark.down + mark.shift, mark.edge);
            }
        }
        for run in runs.iter().filter(|run| run.what == Do::Atom) {
            let (above, below, edge) = self.atom_level(run.from, &marks[run.span as usize]);
            add(above, below, edge);
        }
        if high > up + down {
            if from_bottom {
                up = high - down;
            } else {
                down = high - up;
            }
        }
        let (tall, base) = (up + down, slot.y + up);
        // Выравнивание по ширине.
        let rest = slot.width - total;
        let back = style.is(p::direction, w::rtl);
        let mut extra = 0.0;
        let shift = match style.word(p::text_align) {
            w::right | w::webkit_right => rest,
            w::end if !back => rest,
            w::start if back => rest,
            w::center | w::webkit_center => (rest / 2.0).max(0.0),
            w::justify if !slot.last && rest > 0.0 => {
                let spaces: usize = runs.iter().filter(|run| run.what == Do::Text).map(|run| inline.text[run.from as usize..run.to as usize].bytes().filter(|byte| *byte == b' ').count()).sum();
                if spaces > 0 {
                    extra = rest / spaces as f32;
                }
                0.0
            }
            _ => 0.0,
        };
        let mut x = slot.x + if back { shift } else { shift.max(0.0) };
        let first = inline.frags.len() as u32;
        let mut ends: Vec<(u16, usize)> = Vec::new();
        let begin = |span: u16, x: f32, frags: &mut Vec<Frag>, spans: &[Span]| {
            let (mark, style) = (&marks[span as usize], &spans[span as usize].style);
            let edge = |side: usize| style.length(props::PADDING[side], slot.width).unwrap_or(0.0) + style.border(side);
            let (above, below) = if spans[span as usize].real { (edge(TOP), edge(BOTTOM)) } else { (0.0, 0.0) };
            let line = match mark.edge {
                Edge::Base => base + mark.shift,
                Edge::Top => slot.y + mark.up,
                Edge::Bottom => slot.y + tall - mark.down,
            };
            frags.push(Frag { what: Do::Open, span, from: 0, to: 0, x, y: line - mark.ascent - above, w: 0.0, h: mark.ascent + mark.descent + above + below, extra: 0.0, tail: Tail::None });
            frags.len() - 1
        };
        for span in open.iter().skip(1) {
            let index = begin(*span, x, &mut inline.frags, &inline.spans);
            ends.push((*span, index));
        }
        for (index, run) in runs.iter().enumerate() {
            let mark = &marks[run.span as usize];
            match run.what {
                Do::Open => {
                    let margin = if run.w != 0.0 { mark.margin.0 } else { 0.0 };
                    let index = begin(run.span, x + margin, &mut inline.frags, &inline.spans);
                    ends.push((run.span, index));
                    open.push(run.span);
                    x += run.w;
                }
                Do::Close => {
                    let margin = if run.w != 0.0 { mark.margin.1 } else { 0.0 };
                    x += run.w;
                    if let Some(at) = ends.iter().rposition(|end| end.0 == run.span) {
                        let (_, index) = ends.remove(at);
                        inline.frags[index].w = x - margin - inline.frags[index].x;
                    }
                    if let Some(at) = open.iter().rposition(|span| *span == run.span) {
                        open.remove(at);
                    }
                }
                Do::Text => {
                    let mut wide = run.w;
                    if extra > 0.0 {
                        wide += extra * inline.text[run.from as usize..run.to as usize].bytes().filter(|byte| *byte == b' ').count() as f32;
                    }
                    let line = match mark.edge {
                        Edge::Base => base + mark.shift,
                        Edge::Top => slot.y + mark.up,
                        Edge::Bottom => slot.y + tall - mark.down,
                    };
                    if run.to > run.from || run.tail != Tail::None {
                        inline.frags.push(Frag { what: Do::Text, span: run.span, from: run.from, to: run.to, x, y: line - mark.ascent, w: wide, h: mark.ascent + mark.descent, extra, tail: run.tail });
                    }
                    x += wide;
                }
                Do::Atom => {
                    let (above, _, edge) = self.atom_level(run.from, mark);
                    let bx = &mut self[run.from];
                    let highest = match edge {
                        Edge::Base => base - above,
                        Edge::Top => slot.y,
                        Edge::Bottom => slot.y + tall - bx.outer_h(),
                    };
                    (bx.x, bx.y) = (x + bx.margin[LEFT], highest + bx.margin[TOP]);
                    x += run.w;
                }
                Do::Away if run.to > 0 => {
                    // Блок посреди строки стоял бы на следующей.
                    let empty = !runs[..index].iter().any(|run| run.what == Do::Atom || run.what == Do::Text && run.to > run.from);
                    self[run.from].still = (slot.x, if empty { slot.y } else { slot.y + tall });
                }
                Do::Away => self[run.from].still = (x, slot.y),
                Do::Float | Do::Break => {}
            }
        }
        for (_, index) in ends {
            inline.frags[index].w = x - inline.frags[index].x;
        }
        inline.lines.push(Line { y: slot.y, h: tall, base, from: first, to: inline.frags.len() as u32 });
        tall
    }
    /// Обрезать строку и поставить в конце многоточие. Ответ — новая ширина.
    fn cut_line(&mut self, inline: &Inline, marks: &[Mark], runs: &mut Vec<Run>, width: f32) -> f32 {
        let mut x = 0.0;
        // Куда многоточие ещё помещается: номер куска, буква, ширина до неё.
        let mut best: Option<(usize, u32, f32)> = None;
        let mut whole = true;
        'all: for (index, run) in runs.iter().enumerate() {
            if run.what != Do::Text {
                x += run.w;
                if x > width {
                    whole = false;
                    break;
                }
                continue;
            }
            let mark = &marks[run.span as usize];
            let dots = self.fonts.letter(mark.font, '…');
            let mut before = '\0';
            for (offset, letter) in inline.text[run.from as usize..run.to as usize].char_indices() {
                if x + dots <= width || best.is_none() {
                    best = Some((index, run.from + offset as u32, x));
                }
                x += self.fonts.pair(mark.font, before, letter) + if letter == ' ' { mark.space } else { self.fonts.letter(mark.font, letter) + mark.letter };
                before = letter;
                if x > width {
                    whole = false;
                    break 'all;
                }
            }
            if x + dots <= width {
                best = Some((index, run.to, x));
            }
        }
        let Some((index, end, wide)) = best else { return x.min(width) };
        if !whole {
            runs.retain({
                let mut at = 0;
                move |run| {
                    at += 1;
                    at - 1 <= index || run.what == Do::Away
                }
            });
        }
        let before: f32 = runs[..index].iter().map(|run| run.w).sum();
        let mark = &marks[runs[index].span as usize];
        let dots = self.fonts.letter(mark.font, '…');
        let run = &mut runs[index];
        let end = run.from + inline.text[run.from as usize..end as usize].trim_end_matches(' ').len() as u32;
        (run.to, run.w, run.tail) = (end, wide - before + dots, Tail::Dots);
        runs.iter().map(|run| run.w).sum()
    }
    /// Самая узкая ширина, при которой ни одно слово не рвётся, и ширина, при которой строк столько, сколько попросил автор.
    pub(super) fn lines_range(&mut self, at: At) -> (f32, f32) {
        let Some(inline) = self[at].inline.take() else { return (0.0, 0.0) };
        let marks = self.marks(&inline.spans, 0.0);
        let (mut least, mut most, mut word, mut line, mut hang, mut floats) = (0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32);
        let (mut prev, mut gap) = ('\0', 0.0f32);
        for item in &inline.items {
            let mark = &marks[item.span as usize];
            match item.what {
                Do::Text => {
                    let mut before = '\0';
                    for letter in inline.text[item.from as usize..item.to as usize].chars() {
                        if letter == ' ' {
                            if prev == '\0' && !mark.keep {
                                before = ' ';
                                continue;
                            }
                            let wide = mark.space + self.fonts.pair(mark.font, before, ' ');
                            before = ' ';
                            // Пробел в конце строки места не занимает, а в её середине займёт: выяснится на следующей букве.
                            hang += wide;
                            if mark.wrap {
                                least = least.max(word);
                                (word, gap) = (0.0, 0.0);
                            } else if mark.keep {
                                (word, line, hang) = (word + wide, line + hang, 0.0);
                            } else {
                                gap += wide;
                            }
                            prev = ' ';
                            continue;
                        }
                        let wide = self.fonts.letter(mark.font, letter) + self.fonts.pair(mark.font, before, letter) + mark.letter;
                        before = letter;
                        if mark.wrap && prev != '\0' && prev != ' ' && may_break(prev, letter, mark.all) || inline.spans[item.span as usize].style.is(p::overflow_wrap, w::anywhere) {
                            least = least.max(word);
                            word = 0.0;
                        }
                        word += gap + wide;
                        gap = 0.0;
                        line += hang + wide;
                        (hang, prev) = (0.0, letter);
                    }
                }
                Do::Open | Do::Close => {
                    let span = &inline.spans[item.span as usize];
                    let edge = if item.what == Do::Open { if span.left { mark.margin.0 + mark.pad.0 } else { 0.0 } } else if span.right { mark.margin.1 + mark.pad.1 } else { 0.0 };
                    word += edge;
                    line += edge;
                }
                Do::Atom => {
                    let (low, high) = self.measure_outer(item.from);
                    if mark.wrap && prev != '\0' && prev != ' ' && may_break(prev, ATOM, false) {
                        least = least.max(word);
                        word = 0.0;
                    }
                    word += gap + low;
                    line += hang + high;
                    gap = 0.0;
                    (hang, prev) = (0.0, ATOM);
                }
                Do::Float => {
                    let (low, high) = self.measure_outer(item.from);
                    least = least.max(low);
                    floats += high;
                }
                Do::Away => {}
                Do::Break => {
                    most = most.max(line);
                    least = least.max(word);
                    (line, word, hang, gap, prev) = (0.0, 0.0, 0.0, 0.0, '\0');
                }
            }
        }
        let indent = self[at].style.length(p::text_indent, 0.0).unwrap_or(0.0).max(0.0);
        self[at].inline = Some(inline);
        // Крошечный запас: сумма тех же ширин в другом порядке может отличиться в последнем знаке.
        (least.max(word) + 0.01, most.max(line) + floats + indent + 0.01)
    }
}
/// Сдвиг куска строки по `vertical-align`.
fn level(style: &Style, above: f32, below: f32, up: &Mark, line: f32) -> (f32, Edge) {
    let shift = match style.get(p::vertical_align) {
        Val::Word(w::sub) => up.size / 5.0 + 1.0,
        Val::Word(w::super_) => -(up.size / 3.0 + 1.0),
        Val::Word(w::middle) => -up.x_height / 2.0 - (below - above) / 2.0,
        Val::Word(w::text_top) => above - up.ascent,
        Val::Word(w::text_bottom) => up.descent - below,
        Val::Word(w::top) => return (0.0, Edge::Top),
        Val::Word(w::bottom) => return (0.0, Edge::Bottom),
        Val::Word(_) => 0.0,
        Val::Dim(number, Unit::Percent) => -line * number / 100.0,
        val => -val.length(line).unwrap_or(0.0),
    };
    (up.shift + shift, up.edge)
}
/// Разделить текст поля ввода на строки: по переводам строк и по ширине. Ответ — с какой буквы по какую.
pub fn field_lines(fonts: &mut Fonts, font: u16, text: &str, width: f32, secret: bool) -> Vec<(usize, usize)> {
    let mut lines = Vec::new();
    let (mut from, mut x, mut spot) = (0, 0.0, None);
    for (at, letter) in text.char_indices() {
        if letter == '\n' {
            lines.push((from, at));
            (from, x, spot) = (at + 1, 0.0, None);
            continue;
        }
        let step = fonts.letter(font, if secret { '•' } else { letter });
        if x + step > width && at > from && letter != ' ' {
            let end = spot.unwrap_or(at);
            lines.push((from, end));
            x = fonts.width(font, &text[end..at]);
            (from, spot) = (end, None);
        }
        x += step;
        if letter == ' ' {
            spot = Some(at + 1);
        }
    }
    lines.push((from, text.len()));
    lines
}
