//! Раскладка: абзац → строки.
//!
//! ЕДИНИЦЫ. Всё считается в ТВИПАХ (1/1440 дюйма), дробными числами, и от масштаба экрана не зависит: при 100 % и при
//! 150 % абзац разбивается на строки одинаково, как на бумаге. В точки экрана твипы переводятся только при рисовании.
//!
//! КАК РАЗБИВАЕМ. Идём по знакам и складываем их ширины. Когда очередной знак не помещается, строка кончается в
//! последнем месте, где её можно порвать: после пробела, после дефиса внутри слова, между иероглифами. Таких мест на
//! строке нет (слово длиннее строки) — рвём прямо перед знаком, который не поместился. Пробелы в конце строки
//! «свисают»: в ширину строки не входят и при выравнивании не видны. Неразрывный пробел строку не рвёт.
//!
//! ОБХОДИМ ТО, ЧТО СТОИТ ПОВЕРХ ЛИСТА. Надпись или картинка занимает на листе прямоугольник (`Block`). Строке, которая встретилась с
//! ним по высоте, остаётся место слева или справа — берём то, что шире. Места меньше дюйма — строка уходит под него.
//!
//! ЧИСЛА, КОТОРЫХ НЕТ В ТЕКСТЕ. Номер сноски и номер страницы — вложения: в тексте на их месте один знак-заглушка, а на листе —
//! столько цифр, сколько нужно. Все эти цифры показывают на один и тот же байт текста, поэтому курсор обходит число целиком.
//!
//! Один и тот же обход знаков (`signs`) служит и раскладке, и рисованию: поэтому буква всегда стоит там, где её
//! посчитали.

use crate::doc::{ANCHOR, Align, BOLD, CharStyle, Doc, ITALIC, OBJECT, Object, Run, SUB, SUPER};
use crate::fonts::{Book, Pick};
use crate::mesh::DOT;
use alloc::{format, string::String, vec::Vec};

/// Твипов в полупункте: размер букв хранится в полупунктах.
const HALF_POINT: f32 = 10.0;
/// Шаг табуляции, когда своих позиций у абзаца нет: полдюйма, как в Word.
const TAB: f32 = 720.0;
/// Индексы пишутся буквами в 58 % размера, как в Word.
const SMALL: f32 = 0.58;

/// Один знак строки со всем, что нужно, чтобы его нарисовать.
#[derive(Clone, Copy, Debug)]
pub struct Sign {
    /// С какого байта абзаца знак начинается.
    pub at: u32,
    pub sign: char,
    /// Оформление: номер в `Doc::chars`.
    pub style: u16,
    /// Вложение: номер в `Doc::objects` плюс один; 0 — буква.
    pub object: u16,
    /// Это знак сноски: он другого цвета, на него можно нажать.
    pub note: bool,
    /// В каком шрифте набора нашёлся знак, какой в нём глиф и что делать при рисовании.
    pub pick: Pick,
    pub glyph: u16,
    /// Размер букв, твипы (у индексов — уже уменьшенный).
    pub size: f32,
    /// На сколько поднять над базовой линией, твипы (у нижнего индекса — меньше нуля).
    pub rise: f32,
    /// Ширина шага, твипы. У табуляции — расстояние между её позициями: шаг зависит от того, где стоит перо.
    pub advance: f32,
    /// Высота над базовой линией и под ней, твипы: из шрифта, а у картинки — её высота.
    pub ascent: f32,
    pub descent: f32,
}

/// Готовая строка.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Line {
    /// Байты абзаца, которые в неё вошли.
    pub from: u32,
    pub to: u32,
    /// Где начинается текст: от левого поля листа, твипы (отступы и выравнивание учтены).
    pub x: f32,
    /// Ширина текста без пробелов в конце.
    pub width: f32,
    /// От верха строки до базовой линии и вся высота строки.
    pub ascent: f32,
    pub height: f32,
    /// На сколько шире обычного каждый пробел: выравнивание «по ширине».
    pub stretch: f32,
    /// Верх строки: от верха абзаца вместе с интервалом «до», твипы.
    pub top: f32,
}
/// Прямоугольник, который текст обходит. Отсчёт — от левого края колонки и верха абзаца, твипы.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Block {
    pub left: f32,
    pub right: f32,
    pub top: f32,
    pub bottom: f32,
    /// Рядом с ним текста не бывает — только выше и ниже.
    pub whole: bool,
}
/// Какая это страница и сколько их всего: для номеров страниц в тексте.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Pages {
    pub now: u32,
    pub all: u32,
}
/// Разложенный абзац.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Laid {
    pub lines: Vec<Line>,
    /// Номер или маркер списка — он стоит перед первой строкой — и где он начинается, твипы от левого поля листа.
    pub label: String,
    pub label_x: f32,
    /// Сколько места над первой строкой (интервал «до») и вся высота вместе с интервалами.
    pub before: f32,
    pub height: f32,
    /// Ширина колонки и то, что пришлось обходить: сменилось — абзац раскладывается заново.
    pub room: f32,
    pub around: Vec<Block>,
    /// С какими свойствами абзаца разложено.
    pub shape: u16,
    /// В каких строках стоят знаки сносок: на какой странице строка, на той и сноска.
    pub notes: Vec<u16>,
    /// Сколько в абзаце слов: считать их по всему документу на каждую букву было бы долго.
    pub words: u32,
    /// В тексте есть номер страницы: на каждой он свой.
    pub paged: bool,
    /// Разрывы страниц внутри абзаца: с какой строки и на сколько она уходит вниз. Их ставит поток.
    pub gaps: Vec<(usize, f32)>,
}
impl Laid {
    /// Верх строки от верха абзаца — с учётом разрывов страниц.
    pub fn line_top(&self, line: usize) -> f32 {
        self.lines[line].top + self.gaps.iter().take_while(|(at, _)| *at <= line).map(|(_, gap)| gap).sum::<f32>()
    }
    /// Высота абзаца — тоже с ними.
    pub fn tall(&self) -> f32 {
        self.height + self.gaps.iter().map(|(_, gap)| gap).sum::<f32>()
    }
}

/// Где строку можно порвать.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Space,
    Tab,
    /// Знак, после которого строка кончается обязательно: «разрыв строки» внутри абзаца.
    Break,
    Hyphen,
    /// Иероглиф, слог каны: рвать можно до и после.
    Wide,
    /// Знак, который не может начинать строку: 。、」
    Closing,
    Other,
}
fn class(sign: char) -> Class {
    match sign {
        ' ' | '\u{2002}'..='\u{2006}' | '\u{2008}'..='\u{200A}' | '\u{3000}' => Class::Space,
        '\t' => Class::Tab,
        '\u{000B}' | '\u{2028}' => Class::Break,
        '-' | '\u{2010}' | '\u{2012}' | '\u{2013}' => Class::Hyphen,
        '、' | '。' | '，' | '．' | '：' | '；' | '！' | '？' | '）' | '］' | '｝' | '」' | '』' | '】' | '〕' | '〉' | '》' => Class::Closing,
        '\u{2E80}'..='\u{A4CF}' | '\u{AC00}'..='\u{D7A3}' | '\u{F900}'..='\u{FAFF}' | '\u{FF00}'..='\u{FFEF}' | '\u{20000}'..='\u{3FFFF}' => Class::Wide,
        _ => Class::Other,
    }
}

/// Обойти знаки куска абзаца: каждому — шрифт, глиф, ширину и высоты.
pub fn signs(doc: &Doc, para: usize, book: &Book, pages: Pages, from: usize, to: usize, each: &mut dyn FnMut(Sign)) {
    if let Some(mesh) = &doc.mesh {
        return mesh.signs(doc, para, book, from, to, each);
    }
    let text = doc.text(para);
    let mut start = 0usize;
    for Run { len, style, object } in doc.runs(para) {
        let end = start + len as usize;
        if end > from && start < to {
            let look: CharStyle = doc.chars.get(style);
            let family = doc.fonts.get(usize::from(look.font)).map_or("", |name| name.as_str());
            let pick = book.pick(family, look.marks & BOLD != 0, look.marks & ITALIC != 0);
            let index = look.marks & (SUPER | SUB) != 0;
            let full = f32::from(look.size) * HALF_POINT;
            let size = if index { full * SMALL } else { full };
            let rise = if look.marks & SUPER != 0 { full * 0.33 } else if look.marks & SUB != 0 { -full * 0.14 } else { 0.0 };
            let piece = &text[start.max(from)..end.min(to)];
            let noted = matches!(doc.objects.get(usize::from(object).wrapping_sub(1)), Some(Object::Note { .. } | Object::Number { .. }));
            let letter = |each: &mut dyn FnMut(Sign), at: u32, sign: char| {
                let (found, glyph) = book.glyph(pick, sign);
                let face = book.face(found);
                let scale = size / f32::from(face.units);
                // Утолщённые буквы шире обычных на свою добавку — как у настоящего жирного начертания.
                let thick = if pick.thick && found == pick.face { size / 24.0 } else { 0.0 };
                each(Sign {
                    at,
                    sign,
                    style,
                    object: 0,
                    note: noted,
                    pick: Pick { face: found, ..pick },
                    glyph,
                    size,
                    rise,
                    advance: if sign == '\t' { TAB } else { f32::from(face.advance(glyph)) * scale + thick },
                    ascent: f32::from(face.ascent) * scale + rise.max(0.0),
                    descent: f32::from(face.descent + face.gap) * scale + (-rise).max(0.0),
                });
            };
            for (offset, sign) in piece.char_indices() {
                let at = (start.max(from) + offset) as u32;
                let it = if object != 0 && matches!(sign, OBJECT | ANCHOR) { doc.objects.get(usize::from(object) - 1) } else { None };
                let (wide, high) = match it {
                    None => {
                        letter(each, at, sign);
                        continue;
                    }
                    Some(Object::Page) => {
                        format!("{}", pages.now).chars().for_each(|sign| letter(each, at, sign));
                        continue;
                    }
                    Some(Object::Pages) => {
                        format!("{}", pages.all).chars().for_each(|sign| letter(each, at, sign));
                        continue;
                    }
                    Some(Object::Note { .. } | Object::Number { .. }) => {
                        doc.note_sign(usize::from(object) - 1, &doc.counts).chars().for_each(|sign| letter(each, at, sign));
                        continue;
                    }
                    Some(one) if one.float().is_some() => (0.0, 0.0),
                    Some(Object::Picture { width, height, .. }) => (*width as f32, *height as f32),
                    Some(Object::Frame(frame)) => (frame.width as f32, frame.high() as f32),
                };
                each(Sign { at, sign, style, object, note: false, pick, glyph: 0, size, rise: 0.0, advance: wide, ascent: high, descent: 0.0 });
            }
        }
        start = end;
    }
}

/// На сколько перо уходит вправо после знака. `pen` — где оно стоит, твипы от левого поля; `stretch` — добавка к
/// каждому пробелу при выравнивании по ширине.
pub fn step(sign: &Sign, pen: f32, stretch: f32) -> f32 {
    match sign.sign {
        '\t' => sign.advance - pen % sign.advance,
        ' ' => sign.advance + stretch,
        _ => sign.advance,
    }
}

/// Ширина номера или маркера: он пишется тем же, чем знак абзаца.
fn label_width(doc: &Doc, para: usize, book: &Book, label: &str) -> f32 {
    let look = doc.chars.get(doc.paras[para].mark);
    let pick = mark_pick(doc, para, book);
    label.chars().map(|sign| { let (face, glyph) = book.glyph(pick, sign); let face = book.face(face); f32::from(face.advance(glyph)) * f32::from(look.size) * HALF_POINT / f32::from(face.units) }).sum()
}
/// Каким шрифтом написан знак абзаца — а значит, и номер списка перед ним.
pub fn mark_pick(doc: &Doc, para: usize, book: &Book) -> Pick {
    let look = doc.chars.get(doc.paras[para].mark);
    let family = doc.fonts.get(usize::from(look.font)).map_or("", |name| name.as_str());
    book.pick(family, look.marks & BOLD != 0, look.marks & ITALIC != 0)
}
/// Высоты пустой строки: по шрифту знака абзаца.
fn empty_line(doc: &Doc, para: usize, book: &Book) -> (f32, f32) {
    if let Some(mesh) = &doc.mesh {
        return (mesh.ascent(), (mesh.line() * DOT) as f32 - mesh.ascent());
    }
    let look = doc.chars.get(doc.paras[para].mark);
    let family = doc.fonts.get(usize::from(look.font)).map_or("", |name| name.as_str());
    let face = book.face(book.pick(family, look.marks & BOLD != 0, look.marks & ITALIC != 0).face);
    let scale = f32::from(look.size) * HALF_POINT / f32::from(face.units);
    (f32::from(face.ascent) * scale, f32::from(face.descent + face.gap) * scale)
}

/// Место под строку: где она начинается от левого края колонки и сколько в ней помещается. `left`, `right` — отступы абзаца, `top` и
/// `high` — на какой высоте строка. Мешает то, что стоит поверх листа, — берём более широкую сторону от него; места нет ни
/// там, ни там — ответ говорит, на какую высоту спуститься.
fn space(around: &[Block], left: f32, right: f32, top: f32, high: f32) -> Result<(f32, f32), f32> {
    /// Строка уже дюйма текста не несёт.
    const LEAST: f32 = 1440.0;
    let (mut from, mut to) = (left, right);
    for block in around.iter().filter(|block| block.top < top + high && block.bottom > top + 0.5) {
        if block.whole {
            return Err(block.bottom);
        }
        if block.right <= from || block.left >= to {
            continue;
        }
        if block.left - from >= to - block.right { to = block.left } else { from = block.right }
    }
    let least = LEAST.min(right - left);
    if to - from < least - 0.5 {
        let below = around.iter().filter(|block| block.top < top + high && block.bottom > top + 0.5).map(|block| block.bottom).fold(f32::MAX, f32::min);
        return Err(below);
    }
    Ok((from, to - from))
}

/// Разложить абзац в колонку шириной `width` твипов. `label` — номер или маркер списка перед ним, пусто — его нет. `around` — что
/// обходить.
pub fn lay(doc: &Doc, para: usize, book: &Book, width: f32, label: &str, pages: Pages, around: &[Block]) -> Laid {
    let shape = doc.shapes.get(doc.paras[para].shape);
    let (left, right, first) = (shape.left as f32, shape.right as f32, shape.first as f32);
    let text = doc.text(para);
    let mut all: Vec<Sign> = Vec::with_capacity(text.len());
    signs(doc, para, book, pages, 0, text.len(), &mut |sign| all.push(sign));

    // Номер стоит там, где началась бы первая строка, а текст — после него. Обычно у списка «выступ»: номер висит слева от
    // текста, и все строки начинаются ровно. Не хватило места или выступа нет — текст отходит до следующей позиции табуляции.
    let label_x = left + first;
    let head = if label.is_empty() {
        left + first
    } else {
        let after = label_x + label_width(doc, para, book, label);
        if first < 0.0 && after <= left { left } else { after + TAB - after.max(0.0) % TAB }
    };
    let mut lines: Vec<Line> = Vec::new();
    let (spare_up, spare_down) = empty_line(doc, para, book);
    let mut start = 0usize; // с какого знака начинается строка
    let mut top = shape.before as f32;
    let mut guess = spare_up + spare_down; // высота строки, пока не знаем, что в ней: по ней ищем место рядом с надписью
    loop {
        let indent = if lines.is_empty() { head } else { left };
        let (indent, room) = if around.is_empty() { (indent, width - indent - right) } else {
            loop {
                match space(around, indent, width - right, top, guess) {
                    Ok(found) => break found,
                    Err(below) => top = below,
                }
            }
        };
        let room = room.max(HALF_POINT * 8.0); // даже на узком листе в строке должно быть место под букву
        // Идём по знакам, пока помещаются. `cut` — последнее место, где строку можно порвать.
        let (mut x, mut end, mut cut, mut forced) = (0.0f32, start, None::<usize>, false);
        while end < all.len() {
            let sign = &all[end];
            let kind = class(sign.sign);
            let step = step(sign, indent + x, 0.0);
            if kind == Class::Break {
                (end, forced) = (end + 1, true);
                break;
            }
            if x + step > room && kind != Class::Space && end > start {
                break;
            }
            x += step;
            end += 1;
            // Можно ли порвать строку после этого знака.
            let next = all.get(end).map(|next| class(next.sign));
            let before = end.checked_sub(2).filter(|i| *i >= start).map(|i| class(all[i].sign));
            let breakable = match kind {
                Class::Space | Class::Tab => true,
                // Дефис рвёт строку только внутри слова: «по-русски», но не «−5» и не « - ».
                Class::Hyphen => before == Some(Class::Other) && next == Some(Class::Other),
                Class::Wide | Class::Closing => next != Some(Class::Closing),
                _ => next == Some(Class::Wide),
            };
            if breakable {
                cut = Some(end);
            }
        }
        if end < all.len() && !forced {
            end = cut.unwrap_or(end);
            // Посреди числа строку не рвём: все его цифры — один знак текста.
            let whole = (start + 1..=end).rev().find(|end| all[*end].at != all[*end - 1].at);
            end = whole.unwrap_or_else(|| (end..all.len()).find(|end| all[*end].at != all[*end - 1].at).unwrap_or(all.len()));
        }
        // Высоты строки — по самому высокому знаку; у пустой — по шрифту знака абзаца.
        let line = &all[start..end];
        let visible = line.iter().rposition(|sign| !matches!(class(sign.sign), Class::Space | Class::Break)).map_or(0, |last| last + 1);
        let (mut up, mut down, mut wide, mut gaps) = (0.0f32, 0.0f32, 0.0f32, 0usize);
        for (i, sign) in line.iter().enumerate() {
            (up, down) = (up.max(sign.ascent), down.max(sign.descent));
            if i < visible {
                wide += step(sign, indent + wide, 0.0);
                gaps += usize::from(sign.sign == ' ');
            }
        }
        if up + down == 0.0 {
            (up, down) = (spare_up, spare_down); // строка пустая, или в ней одни якоря
        }
        // Межстрочный интервал: множитель к высоте шрифта или точное число.
        let natural = up + down;
        let height = if shape.line < 0 { -shape.line as f32 } else { natural * shape.line as f32 / 100.0 };
        // Строка вышла выше, чем думали, и теперь задевает надпись: ищем ей место ещё раз.
        if height > guess + 0.5 && !around.is_empty() {
            guess = height;
            continue;
        }
        let last = end >= all.len();
        let free = (room - wide).max(0.0);
        let (shift, stretch) = match shape.align {
            Align::Left => (0.0, 0.0),
            Align::Center => (free / 2.0, 0.0),
            Align::Right => (free, 0.0),
            // Последняя строка абзаца и строка, оборванная «разрывом строки», по ширине не растягиваются.
            Align::Justify if !last && !forced && gaps > 0 => (0.0, free / gaps as f32),
            Align::Justify => (0.0, 0.0),
        };
        let byte = |i: usize| all.get(i).map_or(text.len() as u32, |sign| sign.at);
        lines.push(Line { from: byte(start), to: byte(end), x: indent + shift, width: wide, ascent: up, height, stretch, top });
        top += height;
        guess = spare_up + spare_down;
        if last {
            break;
        }
        start = end;
    }
    let before = shape.before as f32;
    let height = top + shape.after as f32;
    let paged = doc.runs(para).iter().any(|run| matches!(usize::from(run.object).checked_sub(1).and_then(|at| doc.objects.get(at)), Some(Object::Page | Object::Pages)));
    // По центру и справа номер едет вместе со своей строкой.
    let label_x = label_x + if label.is_empty() { 0.0 } else { lines[0].x - head };
    let (mut notes, mut at) = (Vec::new(), 0);
    for run in &doc.paras[para].runs {
        if matches!(usize::from(run.object).checked_sub(1).and_then(|object| doc.objects.get(object)), Some(Object::Note { .. })) {
            notes.push(lines.iter().rposition(|line| line.from as usize <= at).unwrap_or(0) as u16);
        }
        at += run.len as usize;
    }
    Laid { lines, label: label.into(), label_x, before, height, room: width, around: around.into(), shape: doc.paras[para].shape, notes, words: crate::walk::words(doc.text(para)) as u32, paged, gaps: Vec::new() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::{ParaStyle, Pos};
    use crate::ttf::Face;

    fn book() -> Book {
        let mut book = Book::new();
        for file in ["LiberationSerif-Regular.ttf", "LiberationSerif-Bold.ttf", "LiberationSans-Regular.ttf", "LiberationMono-Regular.ttf"] {
            let bytes = std::fs::read(format!(r"C:\Windows\Fonts\{file}")).expect("шрифты Liberation ставит LibreOffice");
            book.add(Face::open(Box::new(bytes), 0).expect("шрифт"));
        }
        book
    }
    fn texts(doc: &Doc, laid: &Laid) -> Vec<String> {
        laid.lines.iter().map(|line| doc.text(0)[line.from as usize..line.to as usize].to_string()).collect()
    }

    #[test]
    fn breaks_at_spaces() {
        let book = book();
        let doc = Doc::from_plain("Съешь же ещё этих мягких французских булок, да выпей чаю.".into());
        // Слово «французских» при 12 пунктах — около 1100 твипов: в колонку 2000 помещается два-три слова.
        let laid = lay(&doc, 0, &book, 2000.0, "", Pages::default(), &[]);
        let lines = texts(&doc, &laid);
        assert_eq!(lines.concat(), doc.text(0)); // ничего не потеряно и не повторено
        assert!(lines.len() >= 4, "{lines:?}");
        for (line, text) in laid.lines.iter().zip(&lines) {
            assert!(line.width <= 2000.0, "{text}: {}", line.width);
            assert!(text.ends_with(' ') || std::ptr::eq(text, lines.last().unwrap()), "строка рвётся по пробелу: {lines:?}");
        }
        // Высота строки 12 пунктов у Liberation Serif — 1,15 кегля: 276 твипов.
        assert!((laid.lines[0].height - 276.0).abs() < 3.0, "{}", laid.lines[0].height);
        assert!((laid.height - 276.0 * lines.len() as f32).abs() < 3.0 * lines.len() as f32);
    }
    #[test]
    fn long_word_and_hard_cases() {
        let book = book();
        let doc = Doc::from_plain("Превысокомногорассмотрительствующий по-русски −5 и\u{A0}всё".into());
        let laid = lay(&doc, 0, &book, 1500.0, "", Pages::default(), &[]);
        let lines = texts(&doc, &laid);
        assert_eq!(lines.concat(), doc.text(0));
        assert!(lines[0].chars().count() > 5 && !lines[0].contains(' '), "длинное слово режется по буквам: {lines:?}");
        // Дефис внутри слова — место для переноса: «тёмно-» остаётся, «синий» уходит на следующую строку.
        let dark = Doc::from_plain("тёмно-синий".into());
        assert_eq!(texts(&dark, &lay(&dark, 0, &book, 700.0, "", Pages::default(), &[])), ["тёмно-", "синий"]);
        assert!(!lines.iter().any(|line| line.ends_with('−') || line.ends_with("и\u{A0}")), "{lines:?}");
    }
    #[test]
    fn alignment_and_indents() {
        let book = book();
        let mut doc = Doc::from_plain("Раз два три четыре пять шесть семь восемь девять десять".into());
        let left = lay(&doc, 0, &book, 4000.0, "", Pages::default(), &[]);
        doc.reshape(0, 0, |shape| ParaStyle { align: Align::Right, ..shape });
        let right = lay(&doc, 0, &book, 4000.0, "", Pages::default(), &[]);
        doc.reshape(0, 0, |shape| ParaStyle { align: Align::Center, ..shape });
        let center = lay(&doc, 0, &book, 4000.0, "", Pages::default(), &[]);
        doc.reshape(0, 0, |shape| ParaStyle { align: Align::Justify, left: 400, first: 300, before: 120, after: 60, line: 150, ..shape });
        let justify = lay(&doc, 0, &book, 4000.0, "", Pages::default(), &[]);
        for (i, line) in left.lines.iter().enumerate() {
            assert_eq!(line.x, 0.0);
            assert!((right.lines[i].x + line.width - 4000.0).abs() < 0.5);
            assert!((center.lines[i].x * 2.0 + line.width - 4000.0).abs() < 0.5);
        }
        // По ширине: каждая строка, кроме последней, растянута ровно до правого края; первая сдвинута красной строкой.
        assert_eq!((justify.lines[0].x, justify.lines[1].x), (700.0, 400.0));
        for line in &justify.lines[..justify.lines.len() - 1] {
            let gaps = doc.text(0)[line.from as usize..line.to as usize].trim_end().matches(' ').count() as f32;
            assert!((line.x + line.width + line.stretch * gaps - 4000.0).abs() < 0.5);
        }
        assert_eq!(justify.lines.last().unwrap().stretch, 0.0);
        assert!((justify.lines[0].height - 276.0 * 1.5).abs() < 4.0);
        assert!((justify.height - (180.0 + justify.lines.iter().map(|line| line.height).sum::<f32>())).abs() < 0.5);
    }
    /// Номер висит слева, а все строки пункта начинаются ровно; длинный номер отодвигает первую строку.
    #[test]
    fn list_label() {
        let book = book();
        let mut doc = Doc::from_plain("Раз два три четыре пять шесть семь восемь девять десять".into());
        doc.reshape(0, 0, |shape| ParaStyle { left: 720, first: -360, ..shape });
        let laid = lay(&doc, 0, &book, 3000.0, "1.", Pages::default(), &[]);
        assert_eq!((laid.label.as_str(), laid.label_x, laid.lines[0].x, laid.lines[1].x), ("1.", 360.0, 720.0, 720.0));
        let laid = lay(&doc, 0, &book, 3000.0, "12.12.12.", Pages::default(), &[]);
        assert_eq!((laid.label_x, laid.lines[0].x, laid.lines[1].x), (360.0, 1440.0, 720.0));
        doc.reshape(0, 0, |shape| ParaStyle { align: Align::Center, ..shape });
        let laid = lay(&doc, 0, &book, 3000.0, "1.", Pages::default(), &[]);
        assert!((laid.lines[0].x - laid.label_x - 360.0).abs() < 0.01 && laid.label_x > 360.0);
    }
    #[test]
    fn mixed_sizes_and_empty() {
        let book = book();
        let mut doc = Doc::from_plain("мелко КРУПНО мелко\n".into());
        doc.restyle(Pos { para: 0, at: 11 }, Pos { para: 0, at: 23 }, |look| CharStyle { size: 48, marks: BOLD, ..look });
        let laid = lay(&doc, 0, &book, 9000.0, "", Pages::default(), &[]);
        assert_eq!(laid.lines.len(), 1);
        assert!((laid.lines[0].height - 552.0).abs() < 6.0, "строка — по самым крупным буквам: {}", laid.lines[0].height);
        let empty = lay(&Doc::new(), 0, &book, 9000.0, "", Pages::default(), &[]);
        assert_eq!(empty.lines.len(), 1);
        assert!((empty.height - 276.0).abs() < 3.0);
    }
}
