//! Поиск по регулярному выражению.
//!
//! Выражение разбирается в дерево, дерево переводится в короткие команды. Исполнитель идёт по ним и по строке; там, где можно было
//! пойти иначе (`a|b`, `x*`), он запоминает развилку. Не подошло — возвращается к последней развилке и пробует другой путь.
use crate::{Res, STOP, Vm, letters::*, strings::Chars};
use alloc::{boxed::Box, string::String, vec, vec::Vec};

/// Группа ничего не нашла.
pub const NONE: u32 = u32::MAX;
const FOREVER: u32 = u32::MAX;

#[derive(Clone, Copy, Default)]
pub struct Flags {
    pub indices: bool,
    pub global: bool,
    pub ignore_case: bool,
    pub multiline: bool,
    pub dot_all: bool,
    pub unicode: bool,
    pub sticky: bool,
}

/// Набор знаков: `[a-z]`, `\d`.
struct Set {
    /// Коды до 255 — по биту.
    low: [u32; 8],
    /// Остальные — отрезками, по возрастанию.
    ranges: Vec<(u32, u32)>,
    /// `\p{…}`: свойство и «всё, кроме».
    kinds: Vec<(Kind, bool)>,
    not: bool,
}
/// Свойство знака из `\p{…}`.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Any,
    /// Разряды: у каждого свой бит, номера — в `KINDS`.
    Group(u32),
    /// Письменность, номер в `SCRIPTS`.
    Writing(u8),
    Ascii,
    Hex,
    Letter,
    Upper,
    Lower,
    Space,
    /// Начало имени и продолжение имени.
    First,
    Next,
    Emoji,
    EmojiShown,
    Picture,
    Joiner,
}
/// Разряды, у которых есть и полное имя. Одна буква — сразу все разряды на эту букву.
const GROUPS: &[(&str, &str)] = &[
    ("L", "Letter"), ("LC", "Cased_Letter"), ("Lu", "Uppercase_Letter"), ("Ll", "Lowercase_Letter"), ("Lt", "Titlecase_Letter"), ("Lm", "Modifier_Letter"), ("Lo", "Other_Letter"),
    ("M", "Mark"), ("M", "Combining_Mark"), ("Mn", "Nonspacing_Mark"), ("Mc", "Spacing_Mark"), ("Me", "Enclosing_Mark"),
    ("N", "Number"), ("Nd", "Decimal_Number"), ("Nd", "digit"), ("Nl", "Letter_Number"), ("No", "Other_Number"),
    ("P", "Punctuation"), ("P", "punct"), ("Pc", "Connector_Punctuation"), ("Pd", "Dash_Punctuation"), ("Ps", "Open_Punctuation"), ("Pe", "Close_Punctuation"),
    ("Pi", "Initial_Punctuation"), ("Pf", "Final_Punctuation"), ("Po", "Other_Punctuation"),
    ("S", "Symbol"), ("Sm", "Math_Symbol"), ("Sc", "Currency_Symbol"), ("Sk", "Modifier_Symbol"), ("So", "Other_Symbol"),
    ("Z", "Separator"), ("Zs", "Space_Separator"), ("Zl", "Line_Separator"), ("Zp", "Paragraph_Separator"),
    ("C", "Other"), ("Cc", "Control"), ("Cc", "cntrl"), ("Cf", "Format"), ("Cs", "Surrogate"), ("Co", "Private_Use"), ("Cn", "Unassigned"),
];
/// Короткие имена письменностей, в том же порядке, что `SCRIPTS`.
const SHORT: [&str; SCRIPTS.len()] = ["Latn", "Grek", "Cyrl", "Armn", "Hebr", "Arab", "Deva", "Beng", "Taml", "Thai", "Geor", "Ethi", "Hira", "Kana", "Hani", "Hang"];
/// Знаки, которые рисуют цветной картинкой сами по себе, без просьбы.
const SHOWN: &[(u32, u32)] = &[
    (0x231A, 0x231B), (0x23E9, 0x23EC), (0x23F0, 0x23F0), (0x23F3, 0x23F3), (0x25FD, 0x25FE), (0x2614, 0x2615), (0x2648, 0x2653), (0x267F, 0x267F), (0x2693, 0x2693), (0x26A1, 0x26A1),
    (0x26AA, 0x26AB), (0x26BD, 0x26BE), (0x26C4, 0x26C5), (0x26CE, 0x26CE), (0x26D4, 0x26D4), (0x26EA, 0x26EA), (0x26F2, 0x26F3), (0x26F5, 0x26F5), (0x26FA, 0x26FA), (0x26FD, 0x26FD),
    (0x2705, 0x2705), (0x270A, 0x270B), (0x2728, 0x2728), (0x274C, 0x274C), (0x274E, 0x274E), (0x2753, 0x2755), (0x2757, 0x2757), (0x2795, 0x2797), (0x27B0, 0x27B0), (0x27BF, 0x27BF),
    (0x2B1B, 0x2B1C), (0x2B50, 0x2B50), (0x2B55, 0x2B55), (0x1F004, 0x1F004), (0x1F0CF, 0x1F0CF), (0x1F18E, 0x1F18E), (0x1F191, 0x1F19A), (0x1F1E6, 0x1F1FF), (0x1F201, 0x1F201),
    (0x1F21A, 0x1F21A), (0x1F22F, 0x1F22F), (0x1F232, 0x1F236), (0x1F238, 0x1F23A), (0x1F250, 0x1F251), (0x1F300, 0x1F320), (0x1F32D, 0x1F335), (0x1F337, 0x1F37C), (0x1F37E, 0x1F393),
    (0x1F3A0, 0x1F3CA), (0x1F3CF, 0x1F3D3), (0x1F3E0, 0x1F3F0), (0x1F3F4, 0x1F3F4), (0x1F3F8, 0x1F43E), (0x1F440, 0x1F440), (0x1F442, 0x1F4FC), (0x1F4FF, 0x1F53D), (0x1F54B, 0x1F54E),
    (0x1F550, 0x1F567), (0x1F57A, 0x1F57A), (0x1F595, 0x1F596), (0x1F5A4, 0x1F5A4), (0x1F5FB, 0x1F64F), (0x1F680, 0x1F6C5), (0x1F6CC, 0x1F6CC), (0x1F6D0, 0x1F6D2), (0x1F6D5, 0x1F6D7),
    (0x1F6DC, 0x1F6DF), (0x1F6EB, 0x1F6EC), (0x1F6F4, 0x1F6FC), (0x1F7E0, 0x1F7EB), (0x1F7F0, 0x1F7F0), (0x1F90C, 0x1F93A), (0x1F93C, 0x1F945), (0x1F947, 0x1F9FF), (0x1FA70, 0x1FAFF),
];
/// Знаки, у которых цветная картинка есть, но сами по себе они обычные: `☀`, `©`.
const PLAIN: &[(u32, u32)] = &[
    (0xA9, 0xA9), (0xAE, 0xAE), (0x203C, 0x203C), (0x2049, 0x2049), (0x2122, 0x2122), (0x2139, 0x2139), (0x2194, 0x2199), (0x21A9, 0x21AA), (0x2328, 0x2328), (0x23CF, 0x23CF), (0x23ED, 0x23EF),
    (0x23F1, 0x23F2), (0x23F8, 0x23FA), (0x24C2, 0x24C2), (0x25AA, 0x25AB), (0x25B6, 0x25B6), (0x25C0, 0x25C0), (0x25FB, 0x25FC), (0x2600, 0x2604), (0x260E, 0x260E), (0x2611, 0x2611),
    (0x2618, 0x2618), (0x261D, 0x261D), (0x2620, 0x2620), (0x2622, 0x2623), (0x2626, 0x2626), (0x262A, 0x262A), (0x262E, 0x262F), (0x2638, 0x263A), (0x2640, 0x2640), (0x2642, 0x2642),
    (0x265F, 0x2660), (0x2663, 0x2663), (0x2665, 0x2666), (0x2668, 0x2668), (0x267B, 0x267B), (0x267E, 0x267E), (0x2692, 0x2692), (0x2694, 0x2697), (0x2699, 0x2699), (0x269B, 0x269C),
    (0x26A0, 0x26A0), (0x26A7, 0x26A7), (0x26B0, 0x26B1), (0x26C8, 0x26C8), (0x26CF, 0x26CF), (0x26D1, 0x26D1), (0x26D3, 0x26D3), (0x26E9, 0x26E9), (0x26F0, 0x26F1), (0x26F4, 0x26F4),
    (0x26F7, 0x26F9), (0x2702, 0x2702), (0x2708, 0x2709), (0x270C, 0x270D), (0x270F, 0x270F), (0x2712, 0x2712), (0x2714, 0x2714), (0x2716, 0x2716), (0x271D, 0x271D), (0x2721, 0x2721),
    (0x2733, 0x2734), (0x2744, 0x2744), (0x2747, 0x2747), (0x2763, 0x2764), (0x27A1, 0x27A1), (0x2934, 0x2935), (0x2B05, 0x2B07), (0x3030, 0x3030), (0x303D, 0x303D), (0x3297, 0x3297),
    (0x3299, 0x3299), (0x1F170, 0x1F171), (0x1F17E, 0x1F17F), (0x1F202, 0x1F202), (0x1F237, 0x1F237), (0x1F321, 0x1F321), (0x1F324, 0x1F32C), (0x1F336, 0x1F336), (0x1F37D, 0x1F37D),
    (0x1F396, 0x1F397), (0x1F399, 0x1F39B), (0x1F39E, 0x1F39F), (0x1F3CB, 0x1F3CE), (0x1F3D4, 0x1F3DF), (0x1F3F3, 0x1F3F3), (0x1F3F5, 0x1F3F5), (0x1F3F7, 0x1F3F7), (0x1F43F, 0x1F43F),
    (0x1F441, 0x1F441), (0x1F4FD, 0x1F4FD), (0x1F549, 0x1F54A), (0x1F56F, 0x1F570), (0x1F573, 0x1F579), (0x1F587, 0x1F587), (0x1F58A, 0x1F58D), (0x1F590, 0x1F590), (0x1F5A5, 0x1F5A5),
    (0x1F5A8, 0x1F5A8), (0x1F5B1, 0x1F5B2), (0x1F5BC, 0x1F5BC), (0x1F5C2, 0x1F5C4), (0x1F5D1, 0x1F5D3), (0x1F5DC, 0x1F5DE), (0x1F5E1, 0x1F5E1), (0x1F5E3, 0x1F5E3), (0x1F5E8, 0x1F5E8),
    (0x1F5EF, 0x1F5EF), (0x1F5F3, 0x1F5F3), (0x1F5FA, 0x1F5FA), (0x1F6CB, 0x1F6CB), (0x1F6CD, 0x1F6CF), (0x1F6E0, 0x1F6E5), (0x1F6E9, 0x1F6E9), (0x1F6F0, 0x1F6F0), (0x1F6F3, 0x1F6F3),
];
fn within(ranges: &[(u32, u32)], point: u32) -> bool {
    ranges.get(ranges.partition_point(|(_, to)| *to < point)).is_some_and(|(from, _)| *from <= point)
}
/// Все разряды с таким коротким именем: `L` — это `Lu`, `Ll` и прочие, `LC` — буквы, у которых бывает большая и маленькая.
fn groups(short: &str) -> u32 {
    let fits = |kind: &str| if short == "LC" { matches!(kind, "Lu" | "Ll" | "Lt") } else { kind.starts_with(short) };
    KINDS.iter().enumerate().filter(|(_, kind)| fits(kind)).fold(0, |mask, (at, _)| mask | 1 << at)
}
/// Может ли знак стоять в имени переменной: первым (`first`) или дальше. Знаки над и под буквами, без которых не напишешь слова на хинди или
/// тайском, стоять первыми не могут.
pub fn in_name(point: u32, first: bool) -> bool {
    if first { Kind::First } else { Kind::Next }.holds(point)
}
impl Kind {
    fn holds(self, point: u32) -> bool {
        let group = |mask: u32| mask >> (LETTERS[LETTERS.partition_point(|one| one >> 5 <= point) - 1] & 31) & 1 != 0;
        let letter = char::from_u32(point).unwrap_or('\u{FFFF}');
        // Имя переменной: буквы и числа-буквы; дальше ещё цифры, значки над буквами и подчёркивания.
        let first = |mask: u32| group(mask) && !matches!(point, 0x2E2F | 0x2E80..=0x2E99) || matches!(point, 0x1885 | 0x1886 | 0x2118 | 0x212E | 0x309B | 0x309C);
        match self {
            Kind::Any => true,
            Kind::Group(mask) => group(mask),
            Kind::Writing(number) => WRITINGS.get(WRITINGS.partition_point(|one| one.1 < point)).is_some_and(|one| one.0 <= point && one.2 == number),
            Kind::Ascii => point < 128,
            Kind::Hex => letter.is_ascii_hexdigit(),
            Kind::Letter => letter.is_alphabetic(),
            Kind::Upper => letter.is_uppercase(),
            Kind::Lower => letter.is_lowercase(),
            Kind::Space => letter.is_whitespace(),
            Kind::First => first(groups("L") | groups("Nl")),
            Kind::Next => first(groups("L") | groups("Nl") | groups("Mn") | groups("Mc") | groups("Nd") | groups("Pc")) || matches!(point, 0xB7 | 0x387 | 0x1369..=0x1371 | 0x19DA | 0x200C | 0x200D | 0x30FB | 0xFF65),
            Kind::Emoji => matches!(letter, '#' | '*' | '0'..='9') || within(SHOWN, point) || within(PLAIN, point),
            Kind::EmojiShown => within(SHOWN, point),
            Kind::Picture => within(SHOWN, point) && !(0x1F1E6..=0x1F1FF).contains(&point) && !(0x1F3FB..=0x1F3FF).contains(&point) || within(PLAIN, point),
            Kind::Joiner => matches!(point, 0x200C | 0x200D),
        }
    }
    fn named(name: &str) -> Option<Kind> {
        let group = |name: &str| GROUPS.iter().find(|one| one.0 == name || one.1 == name).map(|one| Kind::Group(groups(one.0)));
        if let Some((what, name)) = name.split_once('=') {
            return match what {
                "gc" | "General_Category" => group(name),
                // Письменности, которой нет в таблице, не подойдёт ни один знак: это лучше, чем отказ от всего выражения.
                "sc" | "Script" | "scx" | "Script_Extensions" => Some(Kind::Writing(SCRIPTS.iter().position(|one| *one == name).or(SHORT.iter().position(|one| *one == name)).unwrap_or(255) as u8)),
                _ => None,
            };
        }
        Some(match name {
            "Any" => Kind::Any,
            "Assigned" => Kind::Group(!groups("Cn")),
            "ASCII" => Kind::Ascii,
            "ASCII_Hex_Digit" | "AHex" | "Hex_Digit" | "Hex" => Kind::Hex,
            "Alphabetic" | "Alpha" => Kind::Letter,
            "Uppercase" | "Upper" => Kind::Upper,
            "Lowercase" | "Lower" => Kind::Lower,
            "Cased" => Kind::Group(groups("LC")),
            "White_Space" | "space" => Kind::Space,
            "ID_Start" | "IDS" | "XID_Start" | "XIDS" => Kind::First,
            "ID_Continue" | "IDC" | "XID_Continue" | "XIDC" => Kind::Next,
            "Diacritic" | "Dia" => Kind::Group(groups("Mn") | groups("Lm") | groups("Sk")),
            "Dash" => Kind::Group(groups("Pd")),
            "Math" => Kind::Group(groups("Sm")),
            "Ideographic" | "Ideo" | "Unified_Ideograph" | "UIdeo" => Kind::Writing(14),
            "Join_Control" | "Join_C" => Kind::Joiner,
            "Emoji" => Kind::Emoji,
            "Emoji_Presentation" | "EPres" => Kind::EmojiShown,
            "Extended_Pictographic" | "ExtPict" => Kind::Picture,
            _ => return group(name),
        })
    }
}
const DIGITS: &[(u32, u32)] = &[(48, 57)];
const WORDS: &[(u32, u32)] = &[(48, 57), (65, 90), (95, 95), (97, 122)];
const SPACES: &[(u32, u32)] =
    &[(9, 13), (32, 32), (160, 160), (0x1680, 0x1680), (0x2000, 0x200A), (0x2028, 0x2029), (0x202F, 0x202F), (0x205F, 0x205F), (0x3000, 0x3000), (0xFEFF, 0xFEFF)];

/// Буква без разницы между большой и маленькой. Без признака `u` не-латинская буква латинской не становится.
fn fold(point: u32, unicode: bool) -> u32 {
    if point < 128 {
        return (point as u8).to_ascii_uppercase() as u32;
    }
    let Some(letter) = char::from_u32(point) else { return point };
    let mut upper = letter.to_uppercase();
    match (upper.next(), upper.next()) {
        (Some(one), None) if unicode || one as u32 > 127 => one as u32,
        _ => point,
    }
}
fn lower(point: u32) -> u32 {
    let Some(letter) = char::from_u32(point) else { return point };
    let mut lower = letter.to_lowercase();
    match (lower.next(), lower.next()) {
        (Some(one), None) => one as u32,
        _ => point,
    }
}
impl Set {
    fn new(mut ranges: Vec<(u32, u32)>, kinds: Vec<(Kind, bool)>, not: bool) -> Set {
        crate::order::sort_by(&mut ranges, |one, other| one < other);
        let mut joined: Vec<(u32, u32)> = Vec::new();
        for (from, to) in ranges {
            match joined.last_mut() {
                Some(last) if from <= last.1.saturating_add(1) => last.1 = last.1.max(to),
                _ => joined.push((from, to)),
            }
        }
        let mut set = Set { low: [0; 8], ranges: joined, kinds, not };
        for code in 0..256u32 {
            if set.slow(code) {
                set.low[code as usize / 32] |= 1 << (code % 32);
            }
        }
        set.ranges.retain(|(_, to)| *to > 255);
        set.ranges.shrink_to_fit();
        set
    }
    fn slow(&self, point: u32) -> bool {
        let at = self.ranges.partition_point(|(_, to)| *to < point);
        self.ranges.get(at).is_some_and(|(from, _)| *from <= point) || self.kinds.iter().any(|(kind, not)| kind.holds(point) != *not)
    }
    fn plain(&self, point: u32) -> bool {
        if point < 256 { self.low[point as usize / 32] >> (point % 32) & 1 != 0 } else { self.slow(point) }
    }
    fn holds(&self, point: u32, ignore_case: bool, unicode: bool) -> bool {
        let yes = self.plain(point)
            || ignore_case && {
                let up = fold(point, unicode);
                self.plain(up) || self.plain(lower(up)) || self.plain(lower(point))
            };
        yes != self.not
    }
}

// ───────── Разбор ─────────

enum Re {
    Empty,
    Char(u32),
    Any,
    Set(u32),
    Seq(Vec<Re>),
    Alt(Vec<Re>),
    Group(Box<Re>, u32),
    /// Что, от, до, жадно ли, номера групп внутри.
    Repeat(Box<Re>, u32, u32, bool, (u32, u32)),
    /// Что, назад ли смотрим, «не должно быть».
    Look(Box<Re>, bool, bool),
    Ref(u32),
    RefName(String),
    Start,
    End,
    Bound(bool),
}
type Parsed<T> = Result<T, String>;
struct Reader<'a> {
    codes: Vec<u32>,
    at: usize,
    flags: Flags,
    groups: u32,
    total: u32,
    names: Vec<(String, u32)>,
    has_names: bool,
    sets: &'a mut Vec<Set>,
    depth: u32,
}
fn fail<T>(why: &str) -> Parsed<T> {
    Err(why.into())
}
impl Reader<'_> {
    fn peek(&self) -> Option<char> {
        self.codes.get(self.at).and_then(|code| char::from_u32(*code))
    }
    fn eat(&mut self, sign: char) -> bool {
        let yes = self.codes.get(self.at) == Some(&(sign as u32));
        self.at += yes as usize;
        yes
    }
    fn eat_all(&mut self, text: &str) -> bool {
        let yes = text.chars().enumerate().all(|(step, sign)| self.codes.get(self.at + step) == Some(&(sign as u32)));
        if yes {
            self.at += text.len();
        }
        yes
    }
    /// Сколько всего групп: `\5` — это ссылка, если пятая группа есть, хотя бы дальше по тексту.
    fn count(&mut self) {
        let (mut class, mut at) = (false, 0);
        while at < self.codes.len() {
            match char::from_u32(self.codes[at]) {
                Some('\\') => at += 1,
                Some('[') => class = true,
                Some(']') => class = false,
                Some('(') if !class => {
                    let next = |step: usize| self.codes.get(at + step).and_then(|code| char::from_u32(*code));
                    let named = next(1) == Some('?') && next(2) == Some('<') && !matches!(next(3), Some('=' | '!'));
                    self.has_names |= named;
                    self.total += (next(1) != Some('?') || named) as u32;
                }
                _ => {}
            }
            at += 1;
        }
    }
    fn choice(&mut self) -> Parsed<Re> {
        self.depth += 1;
        if self.depth > 200 {
            return fail("Regular expression too large");
        }
        let mut variants = vec![self.sequence()?];
        while self.eat('|') {
            variants.push(self.sequence()?);
        }
        self.depth -= 1;
        Ok(if variants.len() == 1 { variants.pop().unwrap_or(Re::Empty) } else { Re::Alt(variants) })
    }
    fn sequence(&mut self) -> Parsed<Re> {
        let mut terms = Vec::new();
        while let Some(code) = self.codes.get(self.at) {
            if *code == '|' as u32 || *code == ')' as u32 {
                break;
            }
            let term = self.term()?;
            terms.push(term);
        }
        Ok(match terms.len() {
            0 => Re::Empty,
            1 => terms.pop().unwrap_or(Re::Empty),
            _ => Re::Seq(terms),
        })
    }
    fn term(&mut self) -> Parsed<Re> {
        let before = self.groups;
        let (atom, repeats) = self.atom()?;
        let Some((min, max)) = self.quantifier()? else { return Ok(atom) };
        if !repeats {
            return fail("Nothing to repeat");
        }
        if min > max {
            return fail("numbers out of order in {} quantifier");
        }
        let greedy = !self.eat('?');
        Ok(Re::Repeat(Box::new(atom), min, max, greedy, (before + 1, self.groups)))
    }
    fn quantifier(&mut self) -> Parsed<Option<(u32, u32)>> {
        let start = self.at;
        let bounds = match self.peek() {
            Some('*') => (0, FOREVER),
            Some('+') => (1, FOREVER),
            Some('?') => (0, 1),
            Some('{') => {
                self.at += 1;
                let min = self.number();
                let max = if self.eat(',') { if self.peek() == Some('}') { Some(FOREVER) } else { self.number() } } else { min };
                if let (Some(min), Some(max), true) = (min, max, self.eat('}')) {
                    return Ok(Some((min, max)));
                }
                self.at = start;
                return if self.flags.unicode { fail("Incomplete quantifier") } else { Ok(None) };
            }
            _ => return Ok(None),
        };
        self.at += 1;
        Ok(Some(bounds))
    }
    fn number(&mut self) -> Option<u32> {
        let mut number = None;
        while let Some(digit) = self.peek().and_then(|sign| sign.to_digit(10)) {
            number = Some(number.unwrap_or(0u32).saturating_mul(10).saturating_add(digit).min(FOREVER - 1));
            self.at += 1;
        }
        number
    }
    fn set(&mut self, set: Set) -> Re {
        self.sets.push(set);
        Re::Set(self.sets.len() as u32 - 1)
    }
    /// Одна частица и можно ли её повторять.
    fn atom(&mut self) -> Parsed<(Re, bool)> {
        let code = self.codes[self.at];
        self.at += 1;
        Ok(match char::from_u32(code) {
            Some('^') => (Re::Start, false),
            Some('$') => (Re::End, false),
            Some('.') => (Re::Any, true),
            Some('[') => (self.class()?, true),
            Some('(') => return self.group(),
            Some('\\') => return self.escape(),
            Some('*' | '+' | '?') => return fail("Nothing to repeat"),
            Some('{') if self.flags.unicode => return fail("Nothing to repeat"),
            Some('{') => {
                self.at -= 1;
                if self.quantifier()?.is_some() {
                    return fail("Nothing to repeat");
                }
                self.at += 1;
                (Re::Char(code), true)
            }
            Some(']' | '}') if self.flags.unicode => return fail("Lone quantifier brackets"),
            _ => (Re::Char(code), true),
        })
    }
    fn group(&mut self) -> Parsed<(Re, bool)> {
        let mut number = 0;
        let mut look = None;
        if self.eat('?') {
            if self.eat(':') {
            } else if self.eat('=') {
                look = Some((false, false));
            } else if self.eat('!') {
                look = Some((false, true));
            } else if self.eat_all("<=") {
                look = Some((true, false));
            } else if self.eat_all("<!") {
                look = Some((true, true));
            } else if self.eat('<') {
                let name = self.group_name()?;
                self.groups += 1;
                number = self.groups;
                self.names.push((name, number));
            } else {
                return fail("Invalid group");
            }
        } else {
            self.groups += 1;
            number = self.groups;
        }
        let inside = self.choice()?;
        if !self.eat(')') {
            return fail("Unterminated group");
        }
        Ok(match look {
            Some((back, not)) => (Re::Look(Box::new(inside), back, not), !back && !self.flags.unicode),
            None if number > 0 => (Re::Group(Box::new(inside), number), true),
            None => (inside, true),
        })
    }
    fn group_name(&mut self) -> Parsed<String> {
        let mut name = String::new();
        while let Some(sign) = self.peek() {
            self.at += 1;
            if sign == '>' && !name.is_empty() {
                return Ok(name);
            }
            if sign != '$' && sign != '_' && !in_name(sign as u32, name.is_empty()) {
                break;
            }
            name.push(sign);
        }
        fail("Invalid capture group name")
    }
    fn escape(&mut self) -> Parsed<(Re, bool)> {
        let Some(code) = self.codes.get(self.at).copied() else { return fail("\\ at end of pattern") };
        match char::from_u32(code) {
            Some('b') => {
                self.at += 1;
                return Ok((Re::Bound(true), false));
            }
            Some('B') => {
                self.at += 1;
                return Ok((Re::Bound(false), false));
            }
            Some('1'..='9') => {
                let start = self.at;
                let number = self.number().unwrap_or(0);
                if number <= self.total {
                    return Ok((Re::Ref(number), true));
                }
                if self.flags.unicode {
                    return fail("Invalid escape");
                }
                self.at = start;
            }
            Some('k') if self.flags.unicode || self.has_names => {
                self.at += 1;
                if !self.eat('<') {
                    return fail("Invalid named reference");
                }
                let name = self.group_name()?;
                return Ok((Re::RefName(name), true));
            }
            _ => {}
        }
        let (mut ranges, mut kinds) = (Vec::new(), Vec::new());
        if self.class_escape(&mut ranges, &mut kinds)? {
            return Ok((self.set(Set::new(ranges, kinds, false)), true));
        }
        Ok((Re::Char(self.char_escape(false)?), true))
    }
    /// `\d`, `\w`, `\s`, `\p{…}` и их противоположности.
    fn class_escape(&mut self, ranges: &mut Vec<(u32, u32)>, kinds: &mut Vec<(Kind, bool)>) -> Parsed<bool> {
        let Some(sign) = self.peek() else { return Ok(false) };
        let from = match sign {
            'd' | 'D' => DIGITS,
            'w' | 'W' => WORDS,
            's' | 'S' => SPACES,
            'p' | 'P' if self.flags.unicode => {
                self.at += 1;
                if !self.eat('{') {
                    return fail("Invalid property name");
                }
                let mut name = String::new();
                while let Some(sign) = self.peek().filter(|sign| *sign != '}') {
                    name.push(sign);
                    self.at += 1;
                }
                let kind = if self.eat('}') { Kind::named(&name) } else { None };
                let Some(kind) = kind else { return fail("Invalid property name") };
                kinds.push((kind, sign == 'P'));
                return Ok(true);
            }
            _ => return Ok(false),
        };
        self.at += 1;
        if sign.is_ascii_lowercase() {
            ranges.extend_from_slice(from);
        } else {
            let mut start = 0;
            for (first, last) in from {
                ranges.push((start, first - 1));
                start = last + 1;
            }
            ranges.push((start, 0x10FFFF));
        }
        Ok(true)
    }
    fn hex(&mut self, count: usize) -> Option<u32> {
        let mut number = 0;
        for step in 0..count {
            number = number * 16 + self.codes.get(self.at + step).and_then(|code| char::from_u32(*code)).and_then(|sign| sign.to_digit(16))?;
        }
        self.at += count;
        Some(number)
    }
    fn char_escape(&mut self, in_class: bool) -> Parsed<u32> {
        let Some(code) = self.codes.get(self.at).copied() else { return fail("\\ at end of pattern") };
        self.at += 1;
        let unicode = self.flags.unicode;
        Ok(match char::from_u32(code) {
            Some('n') => 10,
            Some('r') => 13,
            Some('t') => 9,
            Some('v') => 11,
            Some('f') => 12,
            Some('b') if in_class => 8,
            Some('-') if in_class => code,
            Some('c') => match self.peek() {
                Some(letter) if letter.is_ascii_alphabetic() || in_class && !unicode && (letter.is_ascii_digit() || letter == '_') => {
                    self.at += 1;
                    letter as u32 & 31
                }
                _ if unicode => return fail("Invalid unicode escape"),
                _ => {
                    self.at -= 1;
                    '\\' as u32
                }
            },
            Some('x') => match self.hex(2) {
                Some(code) => code,
                None if unicode => return fail("Invalid escape"),
                None => code,
            },
            Some('u') => {
                if unicode && self.eat('{') {
                    let mut number = 0u32;
                    while let Some(digit) = self.peek().and_then(|sign| sign.to_digit(16)) {
                        number = number.saturating_mul(16).saturating_add(digit);
                        self.at += 1;
                    }
                    if !self.eat('}') || number > 0x10FFFF {
                        return fail("Invalid Unicode escape");
                    }
                    return Ok(number);
                }
                match self.hex(4) {
                    Some(first) if unicode && first & 0xFC00 == 0xD800 => {
                        let start = self.at;
                        if self.eat_all("\\u")
                            && let Some(second) = self.hex(4)
                            && second & 0xFC00 == 0xDC00
                        {
                            return Ok(0x10000 + ((first & 0x3FF) << 10) + (second & 0x3FF));
                        }
                        self.at = start;
                        first
                    }
                    Some(code) => code,
                    None if unicode => return fail("Invalid Unicode escape"),
                    None => code,
                }
            }
            Some('0'..='7') if !unicode => {
                let mut number = code - 48;
                while let Some(digit) = self.peek().and_then(|sign| sign.to_digit(8)).filter(|digit| number * 8 + digit < 256) {
                    number = number * 8 + digit;
                    self.at += 1;
                }
                number
            }
            Some('0') if !self.peek().is_some_and(|sign| sign.is_ascii_digit()) => 0,
            Some(sign) if unicode && !"^$\\.*+?()[]{}|/".contains(sign) => return fail("Invalid escape"),
            _ => code,
        })
    }
    fn class(&mut self) -> Parsed<Re> {
        let not = self.eat('^');
        let (mut ranges, mut kinds) = (Vec::new(), Vec::new());
        loop {
            let Some(code) = self.codes.get(self.at).copied() else { return fail("Unterminated character class") };
            if code == ']' as u32 {
                self.at += 1;
                break;
            }
            let Some(first) = self.class_atom(&mut ranges, &mut kinds)? else {
                continue;
            };
            let dash = self.peek() == Some('-') && self.codes.get(self.at + 1).is_some_and(|code| *code != ']' as u32);
            if !dash {
                ranges.push((first, first));
                continue;
            }
            self.at += 1;
            match self.class_atom(&mut ranges, &mut kinds)? {
                Some(last) if first > last => return fail("Range out of order in character class"),
                Some(last) => ranges.push((first, last)),
                None if self.flags.unicode => return fail("Invalid character class"),
                None => ranges.extend([(first, first), ('-' as u32, '-' as u32)]),
            }
        }
        Ok(self.set(Set::new(ranges, kinds, not)))
    }
    fn class_atom(&mut self, ranges: &mut Vec<(u32, u32)>, kinds: &mut Vec<(Kind, bool)>) -> Parsed<Option<u32>> {
        let code = self.codes[self.at];
        self.at += 1;
        if code != '\\' as u32 {
            return Ok(Some(code));
        }
        if self.class_escape(ranges, kinds)? { Ok(None) } else { self.char_escape(true).map(Some) }
    }
}

// ───────── Команды ─────────

#[derive(Clone, Copy)]
enum Op {
    Char(u32),
    CharFold(u32),
    Any,
    All,
    Set(u32),
    /// Повторить следующую команду столько раз, сколько сказано в `loops`.
    Many(u32),
    /// Идти дальше, но помнить про это место.
    Fork(u32),
    /// Идти туда, но помнить про следующую команду.
    ForkFar(u32),
    Jump(u32),
    Save(u32),
    Start,
    StartLine,
    End,
    EndLine,
    Bound(bool),
    Ref(u32),
    RefBack(u32),
    /// Шаг назад: им начинается и кончается каждый знак в `(?<=…)`.
    Retreat,
    /// Проверить, что впереди (или позади); за проверкой — это место.
    Look(u32),
    LookNot(u32),
    Accept,
    Zero(u32),
    Count(u32),
    CountUp(u32),
    /// Забыть группы: каждый новый повтор начинает с чистого листа.
    Clear(u32, u32),
    Mark(u32),
    /// Повтор ничего не съел — так можно ходить по кругу вечно.
    Moved(u32),
}
struct Loop {
    min: u32,
    max: u32,
    greedy: bool,
    slot: u32,
    exit: u32,
}
pub struct Program {
    ops: Vec<Op>,
    sets: Vec<Set>,
    loops: Vec<Loop>,
    pub groups: usize,
    pub names: Vec<(String, u32)>,
    pub flags: Flags,
    slots: usize,
    /// С каких знаков может начинаться совпадение.
    first: Option<Box<First>>,
    /// Выражение начинается с `^`: искать дальше начала незачем.
    anchored: bool,
}
#[derive(Default)]
struct First {
    low: [u32; 8],
    wide: bool,
}
struct Compiler<'a> {
    program: &'a mut Program,
}
impl Compiler<'_> {
    fn emit(&mut self, op: Op) -> usize {
        self.program.ops.push(op);
        self.program.ops.len() - 1
    }
    fn here(&self) -> u32 {
        self.program.ops.len() as u32
    }
    fn slot(&mut self) -> u32 {
        self.program.slots += 1;
        self.program.slots as u32 - 1
    }
    fn single(&self, re: &Re) -> Option<Op> {
        let flags = self.program.flags;
        Some(match re {
            Re::Char(code) if flags.ignore_case && (fold(*code, flags.unicode) != *code || lower(*code) != *code) => Op::CharFold(fold(*code, flags.unicode)),
            Re::Char(code) => Op::Char(*code),
            Re::Any if flags.dot_all => Op::All,
            Re::Any => Op::Any,
            Re::Set(set) => Op::Set(*set),
            _ => return None,
        })
    }
    fn re(&mut self, re: &Re, back: bool) -> Parsed<()> {
        if self.program.ops.len() > 60000 {
            return fail("Regular expression too large");
        }
        if let Some(op) = self.single(re) {
            if back {
                self.emit(Op::Retreat);
            }
            self.emit(op);
            if back {
                self.emit(Op::Retreat);
            }
            return Ok(());
        }
        let flags = self.program.flags;
        match re {
            Re::Seq(terms) => {
                for index in 0..terms.len() {
                    self.re(&terms[if back { terms.len() - 1 - index } else { index }], back)?;
                }
            }
            Re::Alt(variants) => {
                let mut ends = Vec::new();
                for (index, variant) in variants.iter().enumerate() {
                    let fork = (index + 1 < variants.len()).then(|| self.emit(Op::Fork(0)));
                    self.re(variant, back)?;
                    if let Some(fork) = fork {
                        ends.push(self.emit(Op::Jump(0)));
                        self.program.ops[fork] = Op::Fork(self.here());
                    }
                }
                let here = self.here();
                ends.into_iter().for_each(|end| self.program.ops[end] = Op::Jump(here));
            }
            Re::Group(inside, number) => {
                self.emit(Op::Save(number * 2 + back as u32));
                self.re(inside, back)?;
                self.emit(Op::Save(number * 2 + !back as u32));
            }
            Re::Repeat(inside, min, max, greedy, groups) => self.repeat(inside, *min, *max, *greedy, *groups, back)?,
            Re::Look(inside, behind, not) => {
                let look = self.emit(Op::Look(0));
                self.re(inside, *behind)?;
                self.emit(Op::Accept);
                self.program.ops[look] = if *not { Op::LookNot(self.here()) } else { Op::Look(self.here()) };
            }
            Re::Ref(number) => {
                self.emit(if back { Op::RefBack(*number) } else { Op::Ref(*number) });
            }
            Re::RefName(name) => {
                let Some((_, number)) = self.program.names.iter().find(|(known, _)| known == name) else { return fail("Invalid named capture referenced") };
                let number = *number;
                self.emit(if back { Op::RefBack(number) } else { Op::Ref(number) });
            }
            Re::Start => {
                self.emit(if flags.multiline { Op::StartLine } else { Op::Start });
            }
            Re::End => {
                self.emit(if flags.multiline { Op::EndLine } else { Op::End });
            }
            Re::Bound(yes) => {
                self.emit(Op::Bound(*yes));
            }
            _ => {}
        }
        Ok(())
    }
    /// Одно прохождение тела цикла.
    fn body(&mut self, inside: &Re, groups: (u32, u32), back: bool, guard: Option<u32>) -> Parsed<()> {
        if groups.0 <= groups.1 {
            self.emit(Op::Clear(groups.0 * 2, groups.1 * 2 + 2));
        }
        if let Some(slot) = guard {
            self.emit(Op::Mark(slot));
        }
        self.re(inside, back)?;
        if let Some(slot) = guard {
            self.emit(Op::Moved(slot));
        }
        Ok(())
    }
    fn repeat(&mut self, inside: &Re, min: u32, max: u32, greedy: bool, groups: (u32, u32), back: bool) -> Parsed<()> {
        if max == 0 {
            return Ok(());
        }
        if let (Some(op), false) = (self.single(inside), back) {
            self.program.loops.push(Loop { min, max, greedy, slot: 0, exit: 0 });
            self.emit(Op::Many(self.program.loops.len() as u32 - 1));
            self.emit(op);
            return Ok(());
        }
        let guard = can_be_empty(inside).then(|| self.slot());
        let start = self.program.ops.len();
        if min > 1 || max != FOREVER && max > 1 {
            // Повторы по счёту.
            let slot = self.slot();
            self.emit(Op::Zero(slot));
            self.program.loops.push(Loop { min, max, greedy, slot, exit: 0 });
            let one = self.program.loops.len() - 1;
            let count = self.emit(Op::Count(one as u32));
            self.emit(Op::CountUp(slot));
            // Обязательные повторы вправе быть пустыми; лишний пустой повтор после них проверяет Moved.
            self.body(inside, groups, back, guard.filter(|_| min == 0))?;
            self.emit(Op::Jump(count as u32));
            self.program.loops[one].exit = self.here();
            return Ok(());
        }
        if min == 1 && max == 1 {
            return self.body(inside, groups, back, None);
        }
        if min == 1 {
            self.body(inside, groups, back, None)?;
            // Группы внутри тела одни и те же, поэтому тело можно записать ещё раз.
            if self.program.ops.len() - start > 2000 {
                return fail("Regular expression too large");
            }
        }
        let fork = self.emit(Op::Fork(0));
        self.body(inside, groups, back, guard)?;
        if max == FOREVER {
            self.emit(Op::Jump(fork as u32));
        }
        self.program.ops[fork] = if greedy { Op::Fork(self.here()) } else { Op::ForkFar(self.here()) };
        Ok(())
    }
}
fn can_be_empty(re: &Re) -> bool {
    match re {
        Re::Char(_) | Re::Any | Re::Set(_) => false,
        Re::Seq(terms) => terms.iter().all(can_be_empty),
        Re::Alt(variants) => variants.iter().any(can_be_empty),
        Re::Group(inside, _) => can_be_empty(inside),
        Re::Repeat(inside, min, ..) => *min == 0 || can_be_empty(inside),
        _ => true,
    }
}
impl First {
    fn add(&mut self, code: u32) {
        if code < 256 { self.low[code as usize / 32] |= 1 << (code % 32) } else { self.wide = true }
    }
    /// Собрать первые знаки. `Some(true)` — выражение может обойтись и без них; `None` — начинаться может с чего угодно.
    fn read(&mut self, re: &Re, program: &Program) -> Option<bool> {
        match re {
            Re::Char(code) => {
                self.add(*code);
                if program.flags.ignore_case {
                    let up = fold(*code, program.flags.unicode);
                    [up, lower(up), lower(*code)].into_iter().for_each(|code| self.add(code));
                    self.wide = true;
                }
                Some(false)
            }
            Re::Set(set) => {
                let set = &program.sets[*set as usize];
                (0..256).filter(|code| set.holds(*code, program.flags.ignore_case, program.flags.unicode)).for_each(|code| self.add(code));
                self.wide = true;
                Some(false)
            }
            Re::Seq(terms) => {
                for term in terms {
                    if !self.read(term, program)? {
                        return Some(false);
                    }
                }
                Some(true)
            }
            Re::Alt(variants) => {
                let mut empty = false;
                for variant in variants {
                    empty |= self.read(variant, program)?;
                }
                Some(empty)
            }
            Re::Group(inside, _) => self.read(inside, program),
            Re::Repeat(inside, min, ..) => Some(self.read(inside, program)? || *min == 0),
            Re::Empty | Re::Look(..) | Re::Start | Re::End | Re::Bound(_) => Some(true),
            Re::Any | Re::Ref(_) | Re::RefName(_) => None,
        }
    }
}
impl Program {
    pub fn new(source: Chars, marks: Chars) -> Parsed<Program> {
        let mut flags = Flags::default();
        for code in marks.iter() {
            let flag = match code as u8 {
                _ if code > 127 => return fail("Invalid flags"),
                b'd' => &mut flags.indices,
                b'g' => &mut flags.global,
                b'i' => &mut flags.ignore_case,
                b'm' => &mut flags.multiline,
                b's' => &mut flags.dot_all,
                b'u' | b'v' => &mut flags.unicode,
                b'y' => &mut flags.sticky,
                _ => return fail("Invalid flags"),
            };
            if core::mem::replace(flag, true) {
                return fail("Invalid flags");
            }
        }
        let mut codes = Vec::with_capacity(source.len());
        let mut at = 0;
        while at < source.len() {
            let (code, step) = if flags.unicode { source.point(at) } else { (source.at(at) as u32, 1) };
            codes.push(code);
            at += step;
        }
        let mut sets = Vec::new();
        let mut reader = Reader { codes, at: 0, flags, groups: 0, total: 0, names: Vec::new(), has_names: false, sets: &mut sets, depth: 0 };
        reader.count();
        let tree = reader.choice()?;
        if reader.at < reader.codes.len() {
            return fail("Unmatched ')'");
        }
        let (groups, names) = (reader.groups as usize, core::mem::take(&mut reader.names));
        let mut program =
            Program { ops: Vec::new(), sets, loops: Vec::new(), groups, names, flags, slots: groups * 2 + 2, first: None, anchored: false };
        Compiler { program: &mut program }.re(&tree, false)?;
        program.ops.push(Op::Accept);
        program.ops.shrink_to_fit();
        let mut first = First::default();
        if first.read(&tree, &program) == Some(false) {
            program.first = Some(Box::new(first));
        }
        let start = if let Re::Seq(terms) = &tree { &terms[0] } else { &tree };
        program.anchored = matches!(start, Re::Start) && !flags.multiline;
        Ok(program)
    }
    /// Искать с места `from`. Ответ — начала и концы всех групп; нулевая — всё совпадение.
    pub fn find(&self, vm: &mut Vm, codes: Chars, from: usize) -> Res<Option<Vec<u32>>> {
        self.search(vm, codes, from, self.flags.sticky)
    }
    /// То же без оглядки на признак `y`.
    pub fn find_loose(&self, vm: &mut Vm, codes: Chars, from: usize) -> Res<Option<Vec<u32>>> {
        self.search(vm, codes, from, false)
    }
    fn search(&self, vm: &mut Vm, codes: Chars, from: usize, only_here: bool) -> Res<Option<Vec<u32>>> {
        let mut stack = core::mem::take(&mut vm.regex_stack);
        stack.clear();
        let slots = vec![NONE; self.slots];
        let result = match codes {
            Chars::Narrow(codes) => Matcher { program: self, codes, slots, stack, ticks: 0, vm }.search(from, only_here),
            Chars::Wide(codes) => Matcher { program: self, codes, slots, stack, ticks: 0, vm }.search(from, only_here),
        };
        let (found, mut slots, stack) = result?;
        if stack.capacity() < 4096 {
            vm.regex_stack = stack;
        }
        slots.truncate(self.groups * 2 + 2);
        Ok(found.then_some(slots))
    }
}

// ───────── Исполнение ─────────

/// Развилка или запись «как было»: возвращаясь назад, исполнитель всё восстанавливает.
#[derive(Clone, Copy)]
pub enum Entry {
    Branch(u32, u32),
    Slot(u32, u32),
    /// Жадный повтор съел знаки до `high`; можно отдать назад, но не дальше `low`.
    Range(u32, u32, u32),
    /// Скромный повтор: можно съесть ещё один знак. Команда, место, сколько ещё можно.
    Lazy(u32, u32, u32),
}
const DEEPEST: usize = 200_000;

trait Codes: Copy {
    fn size(&self) -> usize;
    fn code(&self, at: usize) -> u32;
}
impl Codes for &[u8] {
    #[inline(always)]
    fn size(&self) -> usize {
        self.len()
    }
    #[inline(always)]
    fn code(&self, at: usize) -> u32 {
        self[at] as u32
    }
}
impl Codes for &[u16] {
    #[inline(always)]
    fn size(&self) -> usize {
        self.len()
    }
    #[inline(always)]
    fn code(&self, at: usize) -> u32 {
        self[at] as u32
    }
}
struct Matcher<'a, C: Codes> {
    program: &'a Program,
    codes: C,
    slots: Vec<u32>,
    stack: Vec<Entry>,
    ticks: u32,
    vm: &'a mut Vm,
}
fn is_word(code: u32) -> bool {
    matches!(code, 48..=57 | 65..=90 | 95 | 97..=122)
}
fn is_line_end(code: u32) -> bool {
    matches!(code, 10 | 13 | 0x2028 | 0x2029)
}
impl<C: Codes> Matcher<'_, C> {
    fn search(mut self, from: usize, only_here: bool) -> Res<(bool, Vec<u32>, Vec<Entry>)> {
        let size = self.codes.size();
        let mut start = from;
        let mut found = false;
        while start <= size {
            if let (Some(first), false) = (&self.program.first, only_here) {
                while start < size {
                    let code = self.codes.code(start);
                    if if code < 256 { first.low[code as usize / 32] >> (code % 32) & 1 != 0 } else { first.wide } {
                        break;
                    }
                    start += 1;
                }
                if start == size {
                    break;
                }
            }
            self.slots.fill(NONE);
            if let Some(end) = self.run(0, start)? {
                self.slots[0] = start as u32;
                self.slots[1] = end as u32;
                found = true;
                break;
            }
            if only_here || self.program.anchored {
                break;
            }
            start += if start < size { self.point(start).1 } else { 1 };
        }
        Ok((found, self.slots, self.stack))
    }
    /// Знак и его длина. С признаком `u` пара кодов — один знак.
    #[inline(always)]
    fn point(&self, at: usize) -> (u32, usize) {
        let code = self.codes.code(at);
        if self.program.flags.unicode && code & 0xFC00 == 0xD800 && at + 1 < self.codes.size() {
            let next = self.codes.code(at + 1);
            if next & 0xFC00 == 0xDC00 {
                return (0x10000 + ((code & 0x3FF) << 10) + (next & 0x3FF), 2);
            }
        }
        (code, 1)
    }
    #[inline(always)]
    fn before(&self, at: usize) -> usize {
        let pair = self.program.flags.unicode && at > 1 && self.codes.code(at - 1) & 0xFC00 == 0xDC00 && self.codes.code(at - 2) & 0xFC00 == 0xD800;
        at - 1 - pair as usize
    }
    /// Подходит ли знак. Ответ — место за ним.
    #[inline(always)]
    fn one(&self, op: Op, at: usize) -> Option<usize> {
        if at >= self.codes.size() {
            return None;
        }
        let flags = &self.program.flags;
        let (point, step) = self.point(at);
        let yes = match op {
            Op::Char(want) => point == want,
            Op::CharFold(want) => fold(point, flags.unicode) == want,
            Op::Any => !is_line_end(point),
            Op::All => true,
            Op::Set(set) => {
                let set = &self.program.sets[set as usize];
                if flags.ignore_case { set.holds(point, true, flags.unicode) } else { set.plain(point) != set.not }
            }
            _ => false,
        };
        yes.then_some(at + step)
    }
    #[inline(always)]
    fn put(&mut self, slot: u32, value: u32) {
        let old = core::mem::replace(&mut self.slots[slot as usize], value);
        if old != value {
            self.stack.push(Entry::Slot(slot, old));
        }
    }
    fn word_at(&self, at: usize) -> bool {
        at < self.codes.size() && is_word(self.codes.code(at))
    }
    fn same_as_group(&self, number: u32, at: usize, back: bool) -> Option<usize> {
        let (from, to) = (self.slots[number as usize * 2], self.slots[number as usize * 2 + 1]);
        if from == NONE || to == NONE {
            return Some(at);
        }
        let (from, size) = (from as usize, (to - from) as usize);
        let start = if back { at.checked_sub(size)? } else { at };
        if start + size > self.codes.size() {
            return None;
        }
        let flags = &self.program.flags;
        let same = (0..size).all(|step| {
            let (a, b) = (self.codes.code(from + step), self.codes.code(start + step));
            a == b || flags.ignore_case && fold(a, flags.unicode) == fold(b, flags.unicode)
        });
        same.then_some(if back { start } else { start + size })
    }
    fn undo(&mut self, base: usize) {
        while self.stack.len() > base {
            if let Some(Entry::Slot(slot, value)) = self.stack.pop() {
                self.slots[slot as usize] = value;
            }
        }
    }
    fn run(&mut self, start: usize, from: usize) -> Res<Option<usize>> {
        let program = self.program;
        let base = self.stack.len();
        let (mut pc, mut at) = (start, from);
        loop {
            let op = program.ops[pc];
            let good = match op {
                Op::Char(_) | Op::CharFold(_) | Op::Any | Op::All | Op::Set(_) => match self.one(op, at) {
                    Some(next) => {
                        at = next;
                        pc += 1;
                        true
                    }
                    None => false,
                },
                Op::Many(number) => {
                    let many = &program.loops[number as usize];
                    let one = program.ops[pc + 1];
                    let mut count = 0;
                    let must = if many.greedy { many.max } else { many.min };
                    let mut low = at;
                    while count < must {
                        let Some(next) = self.one(one, at) else { break };
                        at = next;
                        count += 1;
                        if count == many.min {
                            low = at;
                        }
                    }
                    if count < many.min {
                        false
                    } else {
                        if !many.greedy {
                            if count < many.max {
                                self.stack.push(Entry::Lazy(pc as u32, at as u32, many.max - count));
                            }
                        } else if at > low {
                            self.stack.push(Entry::Range(pc as u32 + 2, low as u32, at as u32));
                        }
                        pc += 2;
                        true
                    }
                }
                Op::Fork(to) => {
                    self.stack.push(Entry::Branch(to, at as u32));
                    pc += 1;
                    true
                }
                Op::ForkFar(to) => {
                    self.stack.push(Entry::Branch(pc as u32 + 1, at as u32));
                    pc = to as usize;
                    true
                }
                Op::Jump(to) => {
                    pc = to as usize;
                    true
                }
                Op::Save(slot) | Op::Mark(slot) => {
                    self.put(slot, at as u32);
                    pc += 1;
                    true
                }
                Op::Zero(slot) => {
                    self.put(slot, 0);
                    pc += 1;
                    true
                }
                Op::CountUp(slot) => {
                    self.put(slot, self.slots[slot as usize] + 1);
                    pc += 1;
                    true
                }
                Op::Count(number) => {
                    let many = &program.loops[number as usize];
                    let count = self.slots[many.slot as usize];
                    if count >= many.max {
                        pc = many.exit as usize;
                    } else if count < many.min {
                        pc += 1;
                    } else if many.greedy {
                        self.stack.push(Entry::Branch(many.exit, at as u32));
                        pc += 1;
                    } else {
                        self.stack.push(Entry::Branch(pc as u32 + 1, at as u32));
                        pc = many.exit as usize;
                    }
                    true
                }
                Op::Clear(from, to) => {
                    (from..to).for_each(|slot| self.put(slot, NONE));
                    pc += 1;
                    true
                }
                Op::Moved(slot) => {
                    pc += 1;
                    self.slots[slot as usize] != at as u32
                }
                Op::Start => {
                    pc += 1;
                    at == 0
                }
                Op::StartLine => {
                    pc += 1;
                    at == 0 || is_line_end(self.codes.code(at - 1))
                }
                Op::End => {
                    pc += 1;
                    at == self.codes.size()
                }
                Op::EndLine => {
                    pc += 1;
                    at == self.codes.size() || is_line_end(self.codes.code(at))
                }
                Op::Bound(yes) => {
                    pc += 1;
                    ((at > 0 && self.word_at(at - 1)) != self.word_at(at)) == yes
                }
                Op::Ref(number) | Op::RefBack(number) => match self.same_as_group(number, at, matches!(op, Op::RefBack(_))) {
                    Some(next) => {
                        at = next;
                        pc += 1;
                        true
                    }
                    None => false,
                },
                Op::Retreat => {
                    pc += 1;
                    if at > 0 {
                        at = self.before(at);
                        true
                    } else {
                        false
                    }
                }
                Op::Look(end) | Op::LookNot(end) => {
                    let inner = self.stack.len();
                    let found = self.run(pc + 1, at)?.is_some();
                    let want = matches!(op, Op::Look(_));
                    if want && found {
                        // Найденные группы остаются, развилки внутри проверки забываются.
                        let mut keep = inner;
                        for index in inner..self.stack.len() {
                            if let Entry::Slot(..) = self.stack[index] {
                                self.stack[keep] = self.stack[index];
                                keep += 1;
                            }
                        }
                        self.stack.truncate(keep);
                    } else {
                        self.undo(inner);
                    }
                    pc = end as usize;
                    want == found
                }
                Op::Accept => return Ok(Some(at)),
            };
            if good {
                continue;
            }
            // Назад, к последней развилке.
            self.ticks += 1;
            if self.ticks & 0xFFFF == 0 && !(self.vm.hooks.poll)(self.vm) {
                return Err(STOP);
            }
            if self.stack.len() > DEEPEST {
                return Err(self.vm.range_error("The regular expression is too complex"));
            }
            loop {
                if self.stack.len() == base {
                    return Ok(None);
                }
                match self.stack.pop() {
                    Some(Entry::Branch(to, place)) => {
                        pc = to as usize;
                        at = place as usize;
                        break;
                    }
                    Some(Entry::Slot(slot, value)) => self.slots[slot as usize] = value,
                    Some(Entry::Range(to, low, high)) => {
                        let mut high = self.before(high as usize);
                        // Дальше нужен определённый знак — места, где его нет, можно не пробовать.
                        if let Op::Char(want) = program.ops[to as usize]
                            && want < 0x10000
                        {
                            while high > low as usize && self.codes.code(high) != want {
                                high = self.before(high);
                            }
                        }
                        if high > low as usize {
                            self.stack.push(Entry::Range(to, low, high as u32));
                        }
                        pc = to as usize;
                        at = high;
                        break;
                    }
                    Some(Entry::Lazy(place, from, left)) => {
                        if let Some(next) = self.one(program.ops[place as usize + 1], from as usize) {
                            if left > 1 {
                                self.stack.push(Entry::Lazy(place, next as u32, left - 1));
                            }
                            pc = place as usize + 2;
                            at = next;
                            break;
                        }
                    }
                    None => return Ok(None),
                }
            }
        }
    }
}
