//! Значения CSS: длины, цвета, слова, функции.
//!
//! Любое значение сначала читается одинаково — в `Val`, — а подходит ли оно свойству, решает таблица свойств.
use super::{
    color,
    token::{Token, Tokens},
    word::{Word, w},
};
use alloc::{boxed::Box, rc::Rc, string::String, vec::Vec};
use core::fmt::Write;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Unit {
    Px,
    Percent,
    Em,
    Rem,
    Ex,
    Ch,
    Lh,
    Rlh,
    Vw,
    Vh,
    Vmin,
    Vmax,
    /// Доля свободного места в сетке.
    Fr,
    /// Углы хранятся в градусах, время — в секундах, плотность точек — во сколько раз.
    Deg,
    Second,
    Dppx,
}
/// Функция и то, что у неё в скобках. Действия `calc` — тоже функции: `+`, `*`.
#[derive(PartialEq, Debug)]
pub struct Func {
    pub name: Word,
    pub args: Box<[Val]>,
}
#[derive(Clone, PartialEq, Debug)]
pub enum Val {
    Word(Word),
    Num(f32),
    Dim(f32, Unit),
    /// Красный, зелёный, синий и непрозрачность — по байту.
    Color(u32),
    Func(Rc<Func>),
    /// Несколько значений подряд через пробел.
    List(Rc<[Val]>),
    /// Через запятую.
    Commas(Rc<[Val]>),
    /// Имя, которого нет среди слов CSS: семейство шрифта, анимация, область сетки.
    Name(Rc<str>),
    Text(Rc<str>),
    Url(Rc<str>),
    /// Есть `var()`: что получится, станет ясно только у самого элемента.
    Raw(Rc<str>),
    /// Разделитель, пока значение читается: `,` или `/`.
    Sign(u8),
}
pub const COMMA: Val = Val::Sign(b',');
pub const SLASH: Val = Val::Sign(b'/');
pub const ZERO: Val = Val::Dim(0.0, Unit::Px);

pub fn px(number: f32) -> Val {
    Val::Dim(number, Unit::Px)
}
pub fn list(items: Vec<Val>) -> Val {
    Val::List(items.into())
}
pub fn func(name: Word, args: Vec<Val>) -> Val {
    Val::Func(Rc::new(Func { name, args: args.into() }))
}
/// Число с единицей. Единицы, которые переводятся в пиксели сразу, сразу и переводятся.
fn dimension(number: f32, unit: &str) -> Option<Val> {
    let mut lower = [0u8; 8];
    let unit = lower.get_mut(..unit.len()).map(|to| {
        to.copy_from_slice(unit.as_bytes());
        to.make_ascii_lowercase();
        &*to
    })?;
    let (factor, unit) = match unit {
        b"px" => (1.0, Unit::Px),
        b"em" => (1.0, Unit::Em),
        b"rem" => (1.0, Unit::Rem),
        b"ex" | b"cap" => (1.0, Unit::Ex),
        b"ch" | b"ic" => (1.0, Unit::Ch),
        b"lh" => (1.0, Unit::Lh),
        b"rlh" => (1.0, Unit::Rlh),
        b"vw" | b"dvw" | b"svw" | b"lvw" | b"cqw" | b"cqi" | b"vi" => (1.0, Unit::Vw),
        b"vh" | b"dvh" | b"svh" | b"lvh" | b"cqh" | b"cqb" | b"vb" => (1.0, Unit::Vh),
        b"vmin" | b"dvmin" | b"svmin" | b"lvmin" | b"cqmin" => (1.0, Unit::Vmin),
        b"vmax" | b"dvmax" | b"svmax" | b"lvmax" | b"cqmax" => (1.0, Unit::Vmax),
        b"cm" => (96.0 / 2.54, Unit::Px),
        b"mm" => (96.0 / 25.4, Unit::Px),
        b"q" => (96.0 / 101.6, Unit::Px),
        b"in" => (96.0, Unit::Px),
        b"pt" => (96.0 / 72.0, Unit::Px),
        b"pc" => (16.0, Unit::Px),
        b"fr" => (1.0, Unit::Fr),
        b"deg" => (1.0, Unit::Deg),
        b"rad" => (180.0 / core::f32::consts::PI, Unit::Deg),
        b"grad" => (0.9, Unit::Deg),
        b"turn" => (360.0, Unit::Deg),
        b"s" => (1.0, Unit::Second),
        b"ms" => (0.001, Unit::Second),
        b"dppx" | b"x" => (1.0, Unit::Dppx),
        b"dpi" => (1.0 / 96.0, Unit::Dppx),
        b"dpcm" => (2.54 / 96.0, Unit::Dppx),
        _ => return None,
    };
    Some(Val::Dim(number * factor, unit))
}
/// Прочитать всё до конца или до закрывающей скобки. `None` — это не значение CSS.
pub fn read(tokens: &mut Tokens) -> Option<Vec<Val>> {
    let mut items = Vec::new();
    loop {
        let before = tokens.at;
        items.push(match tokens.word() {
            Token::End => return Some(items),
            Token::Sign(')') => {
                tokens.at = before;
                tokens.space();
                return Some(items);
            }
            Token::Name(name) => match Word::find(&name) {
                Some(word) => Val::Word(word),
                None => match color::named(&name) {
                    Some(color) => Val::Color(color),
                    None => Val::Name((*name).into()),
                },
            },
            Token::Number(number, _) => Val::Num(number),
            Token::Percent(number) => Val::Dim(number, Unit::Percent),
            Token::Size(number, unit) => dimension(number, &unit)?,
            Token::Hash(text) => Val::Color(color::hex(&text)?),
            Token::Text(text) => Val::Text((*text).into()),
            Token::Url(text) => Val::Url((*text).into()),
            Token::Sign(sign @ (',' | '/')) => Val::Sign(sign as u8),
            // Имена линий сетки: `[main-start]`.
            Token::Sign('[') => {
                let mut names = Vec::new();
                loop {
                    match tokens.word() {
                        Token::Name(name) => names.push(Val::Name((*name).into())),
                        Token::Sign(']') => break,
                        _ => return None,
                    }
                }
                func(w::line_names, names)
            }
            Token::Call(name) => {
                let value = call(&name, tokens)?;
                if tokens.word() != Token::Sign(')') && !tokens.at_end() {
                    return None;
                }
                value
            }
            _ => return None,
        });
    }
}
fn call(name: &str, tokens: &mut Tokens) -> Option<Val> {
    let Some(name) = Word::find(name) else {
        // Чужая функция: её содержимое не нужно, но свойству она не подойдёт.
        return None;
    };
    match name {
        w::calc | w::webkit_calc => return sum(tokens),
        w::min | w::max | w::clamp | w::abs | w::sign | w::r#mod | w::rem | w::pow | w::sqrt | w::hypot | w::sin | w::cos | w::tan | w::exp | w::log | w::round | w::atan2 => {
            let mut args = Vec::new();
            loop {
                match tokens.peek() {
                    Token::Name(word) if matches!(Word::find(&word), Some(w::none | w::nearest | w::round_up | w::round_down | w::to_zero)) => {
                        tokens.word();
                        args.push(Val::Word(Word::find(&word)?));
                    }
                    _ => args.push(sum(tokens)?),
                }
                if !tokens.eat(',') {
                    return Some(fold(name, args));
                }
            }
        }
        _ => {}
    }
    let args = read(tokens)?;
    if let Some(color) = color::function(name, &args) {
        return Some(color);
    }
    Some(match name {
        w::env => args.into_iter().skip_while(|item| *item != COMMA).nth(1).unwrap_or(ZERO),
        w::url => match args.first()? {
            Val::Text(text) => Val::Url(text.clone()),
            _ => return None,
        },
        // Из набора картинок для разных экранов берётся первая.
        w::image_set | w::webkit_image_set => match args.first()? {
            Val::Text(text) => Val::Url(text.clone()),
            other => other.clone(),
        },
        _ => func(name, args),
    })
}
fn sum(tokens: &mut Tokens) -> Option<Val> {
    let mut total = product(tokens)?;
    loop {
        let name = match tokens.peek() {
            Token::Sign('+') => w::plus,
            Token::Sign('-') => w::minus,
            _ => return Some(total),
        };
        tokens.word();
        total = fold(name, alloc::vec![total, product(tokens)?]);
    }
}
fn product(tokens: &mut Tokens) -> Option<Val> {
    let mut total = operand(tokens)?;
    loop {
        let name = match tokens.peek() {
            Token::Sign('*') => w::times,
            Token::Sign('/') => w::divide,
            _ => return Some(total),
        };
        tokens.word();
        total = fold(name, alloc::vec![total, operand(tokens)?]);
    }
}
fn operand(tokens: &mut Tokens) -> Option<Val> {
    Some(match tokens.word() {
        Token::Number(number, _) => Val::Num(number),
        Token::Percent(number) => Val::Dim(number, Unit::Percent),
        Token::Size(number, unit) => dimension(number, &unit)?,
        Token::Sign('(') => {
            let value = sum(tokens)?;
            tokens.eat(')');
            value
        }
        Token::Sign('-') => fold(w::times, alloc::vec![operand(tokens)?, Val::Num(-1.0)]),
        Token::Call(name) => {
            let value = call(&name, tokens)?;
            tokens.eat(')');
            value
        }
        Token::Name(name) => Val::Num(match &*name.to_ascii_lowercase() {
            "pi" => core::f32::consts::PI,
            "e" => core::f32::consts::E,
            "infinity" => f32::MAX,
            _ => return None,
        }),
        _ => return None,
    })
}
/// Действие над двумя числами одного рода выполняется сразу; `100% - 20px` ждёт, пока станет известна ширина.
pub fn fold(name: Word, args: Vec<Val>) -> Val {
    let number = |val: &Val| match val {
        Val::Num(number) => Some((*number, None)),
        Val::Dim(number, unit) => Some((*number, Some(*unit))),
        _ => None,
    };
    let make = |number: f32, unit: Option<Unit>| unit.map_or(Val::Num(number), |unit| Val::Dim(number, unit));
    let numbers: Option<Vec<(f32, Option<Unit>)>> = args.iter().map(number).collect();
    let Some(numbers) = numbers else {
        // `(100% - 20px) / 2`: множитель можно внести внутрь скобок потом, при подсчёте.
        return func(name, args);
    };
    let (first, unit) = numbers[0];
    let same = numbers.iter().all(|one| one.1 == unit);
    match (name, numbers.get(1)) {
        (w::times, Some((second, None))) => return make(first * second, unit),
        (w::times, Some((second, other))) if unit.is_none() => return make(first * second, *other),
        (w::divide, Some((second, None))) => return make(first / second, unit),
        (w::divide, Some((second, other))) if *other == unit => return Val::Num(first / second),
        _ => {}
    }
    if !same {
        return func(name, args);
    }
    let values: Vec<f32> = numbers.iter().map(|one| one.0).collect();
    match apply(name, &values) {
        Some(number) => make(number, if matches!(name, w::sin | w::cos | w::tan | w::sign) { None } else { unit }),
        None => func(name, args),
    }
}
fn apply(name: Word, v: &[f32]) -> Option<f32> {
    use crate::float::*;
    let second = v.get(1).copied();
    Some(match name {
        w::plus => v[0] + second?,
        w::minus => v[0] - second?,
        w::times => v[0] * second?,
        w::divide => v[0] / second?,
        w::min => v.iter().copied().fold(f32::MAX, f32::min),
        w::max => v.iter().copied().fold(f32::MIN, f32::max),
        w::clamp => v[1].min(*v.get(2)?).max(v[0]),
        w::abs => v[0].abs(),
        w::sign => if v[0] == 0.0 { 0.0 } else { v[0].signum() },
        w::r#mod => v[0] - second? * floor(v[0] / second?),
        w::rem => v[0] - second? * (v[0] / second?) as i32 as f32,
        w::round => floor(v[0] / second.unwrap_or(1.0) + 0.5) * second.unwrap_or(1.0),
        w::sqrt => sqrt(v[0]),
        w::hypot => sqrt(v.iter().map(|one| one * one).sum()),
        w::sin => sin(v[0].to_radians()),
        w::cos => cos(v[0].to_radians()),
        w::tan => sin(v[0].to_radians()) / cos(v[0].to_radians()),
        w::pow if second? == second? as i32 as f32 => {
            let mut result = 1.0;
            for _ in 0..(second?.abs() as i32).min(64) {
                result *= v[0];
            }
            if second? < 0.0 { 1.0 / result } else { result }
        }
        _ => return None,
    })
}
impl Val {
    pub fn is(&self, word: Word) -> bool {
        *self == Val::Word(word)
    }
    pub fn word(&self) -> Option<Word> {
        if let Val::Word(word) = self { Some(*word) } else { None }
    }
    pub fn number(&self) -> Option<f32> {
        if let Val::Num(number) = self { Some(*number) } else { None }
    }
    /// Части значения: у одиночного — оно само.
    pub fn parts(&self) -> &[Val] {
        match self {
            Val::List(items) => items,
            one => core::slice::from_ref(one),
        }
    }
    pub fn layers(&self) -> &[Val] {
        match self {
            Val::Commas(items) => items,
            one => core::slice::from_ref(one),
        }
    }
    /// Длина в пикселях; проценты считаются от `base`.
    pub fn length(&self, base: f32) -> Option<f32> {
        match self {
            Val::Dim(number, Unit::Px) => Some(*number),
            Val::Dim(number, Unit::Percent) => Some(number * base / 100.0),
            Val::Num(number) => Some(*number),
            Val::Func(func) => {
                let mut values = [0.0f32; 8];
                let mut count = 0;
                for (arg, to) in func.args.iter().zip(&mut values) {
                    *to = match arg {
                        Val::Word(w::none) => if count == 0 { f32::MIN } else { f32::MAX },
                        arg => arg.length(base)?,
                    };
                    count += 1;
                }
                apply(func.name, &values[..count])
            }
            _ => None,
        }
    }
    /// Зависит ли длина от размера родителя.
    pub fn has_percent(&self) -> bool {
        match self {
            Val::Dim(_, Unit::Percent) => true,
            Val::Func(func) => func.args.iter().any(Val::has_percent),
            _ => false,
        }
    }
    pub fn write(&self, to: &mut String) {
        let join = |items: &[Val], by: &str, to: &mut String| {
            for (index, item) in items.iter().enumerate() {
                if index > 0 && !matches!(item, Val::Sign(b',')) {
                    to.push_str(if matches!(items[index - 1], Val::Sign(b',')) { " " } else { by });
                }
                item.write(to);
            }
        };
        let _ = match self {
            Val::Word(word) => write!(to, "{}", word.text()),
            Val::Num(number) => write!(to, "{}", Short(*number)),
            Val::Dim(number, unit) => {
                let unit = match unit {
                    Unit::Px => "px",
                    Unit::Percent => "%",
                    Unit::Em => "em",
                    Unit::Rem => "rem",
                    Unit::Ex => "ex",
                    Unit::Ch => "ch",
                    Unit::Lh => "lh",
                    Unit::Rlh => "rlh",
                    Unit::Vw => "vw",
                    Unit::Vh => "vh",
                    Unit::Vmin => "vmin",
                    Unit::Vmax => "vmax",
                    Unit::Fr => "fr",
                    Unit::Deg => "deg",
                    Unit::Second => "s",
                    Unit::Dppx => "dppx",
                };
                write!(to, "{}{unit}", Short(*number))
            }
            Val::Color(color) => {
                color::write(*color, to);
                Ok(())
            }
            Val::Func(func) => {
                match func.name {
                    w::plus | w::minus | w::times | w::divide => {
                        to.push_str("calc(");
                        func.args[0].write(to);
                        let _ = write!(to, " {} ", func.name.text());
                        func.args[1].write(to);
                    }
                    name => {
                        let _ = write!(to, "{}(", name.text());
                        let commas = matches!(name, w::min | w::max | w::clamp);
                        for (index, item) in func.args.iter().enumerate() {
                            if index > 0 && !matches!(item, Val::Sign(b',')) {
                                to.push_str(if commas { ", " } else { " " });
                            }
                            item.write(to);
                        }
                    }
                }
                to.push(')');
                Ok(())
            }
            Val::List(items) => {
                join(items, " ", to);
                Ok(())
            }
            Val::Commas(items) => {
                join(items, ", ", to);
                Ok(())
            }
            Val::Name(name) => write!(to, "{name}"),
            Val::Text(text) => write!(to, "\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\"")),
            Val::Url(url) => write!(to, "url(\"{url}\")"),
            Val::Raw(text) => write!(to, "{text}"),
            Val::Sign(sign) => write!(to, "{}", *sign as char),
        };
    }
    pub fn text(&self) -> String {
        let mut text = String::new();
        self.write(&mut text);
        text
    }
}
/// Число так, как его пишет CSS: без лишних нулей и не больше шести знаков.
pub struct Short(pub f32);
impl core::fmt::Display for Short {
    fn fmt(&self, to: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let number = self.0;
        if number == number as i32 as f32 {
            return write!(to, "{}", number as i32);
        }
        let size = number.abs();
        let digits = if size >= 100000.0 { 0 } else if size >= 10000.0 { 1 } else if size >= 1000.0 { 2 } else if size >= 100.0 { 3 } else if size >= 10.0 { 4 } else if size >= 1.0 { 5 } else { 6 };
        let text = alloc::format!("{number:.digits$}");
        to.write_str(if text.contains('.') { text.trim_end_matches('0').trim_end_matches('.') } else { &text })
    }
}
/// Значение целиком из текста. Пустое — не значение.
pub fn parse(text: &str) -> Option<Vec<Val>> {
    let mut tokens = Tokens::new(text);
    let items = read(&mut tokens)?;
    if items.is_empty() || !tokens.at_end() { None } else { Some(items) }
}
/// Собрать прочитанное: запятые делят на слои, пробелы — на части.
pub fn whole(items: &[Val]) -> Option<Val> {
    let part = |items: &[Val]| match items {
        [] => None,
        [one] => Some(one.clone()),
        many => Some(list(many.to_vec())),
    };
    if !items.contains(&COMMA) {
        return part(items);
    }
    let layers: Option<Vec<Val>> = items.split(|item| *item == COMMA).map(part).collect();
    Some(Val::Commas(layers?.into()))
}
