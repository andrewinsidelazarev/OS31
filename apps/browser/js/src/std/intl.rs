//! Числа, даты и порядок букв по правилам языка. Подробно — английский, русский, испанский и итальянский; остальным достаётся английский.
use super::*;
use crate::{
    float,
    strings::{Chars, Text},
};
use alloc::{format, string::String, vec::Vec};

use super::compose::PAIRS;

/// Разобрать составную букву: «é» → «e» и знак ударения. Составная может состоять из составной.
pub fn decompose(point: u32, to: &mut Vec<u32>) {
    if (0xAC00..0xD7A4).contains(&point) {
        // Слог хангыля складывается по формуле.
        let index = point - 0xAC00;
        to.extend([0x1100 + index / 588, 0x1161 + index % 588 / 28]);
        if index % 28 > 0 {
            to.push(0x11A7 + index % 28);
        }
        return;
    }
    match PAIRS.binary_search_by_key(&point, |pair| pair.0 as u32) {
        Ok(at) if point < 0x10000 => {
            decompose(PAIRS[at].1 as u32, to);
            to.push(PAIRS[at].2 as u32);
        }
        _ => to.push(point),
    }
}
pub fn compose(first: u32, second: u32) -> Option<u32> {
    if (0x1100..0x1113).contains(&first) && (0x1161..0x1176).contains(&second) {
        return Some(0xAC00 + (first - 0x1100) * 588 + (second - 0x1161) * 28);
    }
    if (0xAC00..0xD7A4).contains(&first) && (first - 0xAC00) % 28 == 0 && (0x11A8..0x11C3).contains(&second) {
        return Some(first + second - 0x11A7);
    }
    if !(0x300..0x370).contains(&second) {
        return None;
    }
    PAIRS.iter().find(|pair| pair.1 as u32 == first && pair.2 as u32 == second).map(|pair| pair.0 as u32)
}

// ───────── Порядок букв ─────────

pub struct Compare {
    numeric: bool,
    accents: bool,
    case: bool,
}
impl Compare {
    pub fn read(vm: &mut Vm, options: Value) -> Res<Compare> {
        let mut rules = Compare { numeric: false, accents: true, case: true };
        if options.is_object() {
            let numeric = vm.get_text(options, "numeric")?;
            rules.numeric = vm.truth(numeric);
            let how = vm.get_text(options, "sensitivity")?;
            if how.is_string() {
                let how = vm.string_of(how)?;
                rules.accents = matches!(how.as_str(), "accent" | "variant");
                rules.case = matches!(how.as_str(), "case" | "variant");
            }
        }
        Ok(rules)
    }
    /// Сначала сравниваются сами буквы, при равенстве — знаки над ними, потом величина: маленькая раньше большой.
    pub fn compare(&self, a: Chars, b: Chars) -> i32 {
        let (left, right) = (weigh(a), weigh(b));
        let (mut i, mut j) = (0, 0);
        while i < left.len() && j < right.len() {
            let digit = |list: &[Weight], at: usize| list.get(at).filter(|one| (48..58).contains(&one.letter)).map(|one| one.letter - 48);
            if self.numeric && digit(&left, i).is_some() && digit(&right, j).is_some() {
                let read = |list: &[Weight], at: &mut usize| {
                    let mut number = 0.0;
                    while let Some(value) = digit(list, *at) {
                        number = number * 10.0 + value as f64;
                        *at += 1;
                    }
                    number
                };
                let (x, y) = (read(&left, &mut i), read(&right, &mut j));
                if x != y {
                    return if x < y { -1 } else { 1 };
                }
                continue;
            }
            let (x, y) = ((left[i].class(), left[i].letter), (right[j].class(), right[j].letter));
            if x != y {
                return if x < y { -1 } else { 1 };
            }
            i += 1;
            j += 1;
        }
        if left.len() - i != right.len() - j {
            return if left.len() - i < right.len() - j { -1 } else { 1 };
        }
        let differ = |pick: fn(&Weight) -> u32| left.iter().zip(&right).map(|(a, b)| pick(a).cmp(&pick(b)) as i32).find(|order| *order != 0);
        let mut order = None;
        if self.accents {
            order = differ(|one| one.mark);
        }
        if self.case && order.is_none() {
            order = differ(|one| one.upper as u32);
        }
        order.unwrap_or(0)
    }
}
struct Weight {
    letter: u32,
    mark: u32,
    upper: bool,
}
impl Weight {
    /// Пробелы и знаки — раньше цифр, цифры — раньше букв.
    fn class(&self) -> u8 {
        match char::from_u32(self.letter) {
            Some(letter) if letter.is_whitespace() => 0,
            Some(letter) if letter.is_alphabetic() => 3,
            Some(letter) if letter.is_numeric() => 2,
            _ => 1,
        }
    }
}
fn weigh(codes: Chars) -> Vec<Weight> {
    let mut list: Vec<Weight> = Vec::with_capacity(codes.len());
    let mut points = Vec::new();
    let mut at = 0;
    while at < codes.len() {
        let (point, step) = codes.point(at);
        at += step;
        points.clear();
        // «Й» и «Ё» — отдельные буквы алфавита… но Ё стоит рядом с Е, а Й — рядом с И, поэтому разбор им не вредит.
        decompose(point, &mut points);
        for point in &points {
            if (0x300..0x370).contains(point) {
                if let Some(last) = list.last_mut() {
                    last.mark = last.mark * 128 + point - 0x2FF;
                }
                continue;
            }
            let letter = char::from_u32(*point).unwrap_or('\u{FFFD}');
            let mut lower = letter.to_lowercase();
            let low = lower.next().unwrap_or(letter) as u32;
            list.push(Weight { letter: low, mark: 0, upper: low != *point });
        }
    }
    list
}

// ───────── Языки ─────────

#[derive(Clone, Copy, PartialEq)]
enum Language {
    American,
    British,
    Russian,
    Spanish,
    Italian,
}
/// Язык из параметра `locales`: строка или список строк.
fn tag_of(vm: &mut Vm, value: Value) -> Res<String> {
    let value = if array::is_array(value) { array::item(vm, value, 0)? } else { value };
    if value == Value::UNDEF {
        return Ok(vm.language.clone());
    }
    if !value.is_string() && !value.is_object() {
        return Err(vm.type_error("Incorrect locale information provided"));
    }
    let text = vm.string_of(value)?;
    let good = !text.is_empty() && text.split('-').enumerate().all(|(index, part)| (index > 0 || part.len() >= 2) && (1..=8).contains(&part.len()) && part.bytes().all(|byte| byte.is_ascii_alphanumeric()));
    if good { Ok(text) } else { Err(vm.range_error(&format!("Incorrect locale information provided: {text}"))) }
}
fn language(tag: &str) -> Language {
    let low = tag.to_ascii_lowercase();
    match low.get(..2).unwrap_or("en") {
        "ru" | "be" | "uk" => Language::Russian,
        "es" => Language::Spanish,
        "it" => Language::Italian,
        "en" if low != "en" && low != "en-us" && low != "en-ca" => Language::British,
        _ => Language::American,
    }
}
fn option(vm: &mut Vm, options: Value, name: &str) -> Res<Option<String>> {
    if !options.is_object() {
        return Ok(None);
    }
    let value = vm.get_text(options, name)?;
    if value == Value::UNDEF { Ok(None) } else { vm.string_of(value).map(Some) }
}

// ───────── Числа ─────────

fn count_option(vm: &mut Vm, options: Value, name: &str) -> Res<Option<usize>> {
    let Some(text) = option(vm, options, name)? else { return Ok(None) };
    match text.parse::<f64>() {
        Ok(number) if (0.0..=100.0).contains(&number) => Ok(Some(number as usize)),
        _ => Err(vm.range_error(&format!("{name} value is out of range"))),
    }
}
fn format_number(vm: &mut Vm, number: f64, tag: &str, options: Value) -> Res<String> {
    let language = language(tag);
    let style = option(vm, options, "style")?.unwrap_or_default();
    let compact = option(vm, options, "notation")?.is_some_and(|notation| notation == "compact");
    let (min, max) = (count_option(vm, options, "minimumFractionDigits")?, count_option(vm, options, "maximumFractionDigits")?);
    let usual = match style.as_str() {
        "currency" => (2, 2),
        "percent" => (0, 0),
        _ => (0, 3),
    };
    let min_digits = min.unwrap_or(usual.0.min(max.unwrap_or(usual.0)));
    let mut max_digits = max.unwrap_or(usual.1.max(min_digits));
    if min_digits > max_digits {
        return Err(vm.range_error("maximumFractionDigits value is out of range"));
    }
    if number.is_nan() {
        return Ok(if language == Language::Russian { "не число".into() } else { "NaN".into() });
    }
    let mut size = float::abs(number) * if style == "percent" { 100.0 } else { 1.0 };
    let mut suffix = "";
    if compact {
        let words = match language {
            Language::Russian => ["\u{A0}тыс.", "\u{A0}млн", "\u{A0}млрд"],
            Language::Spanish => ["\u{A0}mil", "\u{A0}M", "\u{A0}mil\u{A0}M"],
            Language::Italian => ["", "\u{A0}Mln", "\u{A0}Mrd"],
            _ => ["K", "M", "B"],
        };
        for (index, limit) in [1e9, 1e6, 1e3].into_iter().enumerate() {
            if size >= limit && !words[2 - index].is_empty() {
                size /= limit;
                suffix = words[2 - index];
                break;
            }
        }
        max_digits = max.unwrap_or(if size < 10.0 { 1 } else { 0 });
    }
    let (thousand, point) = match language {
        Language::Russian => ("\u{A0}", ","),
        Language::Spanish | Language::Italian => (".", ","),
        _ => (",", "."),
    };
    let text = if size.is_infinite() {
        "∞".into()
    } else {
        let text = match count_option(vm, options, "maximumSignificantDigits")? {
            Some(count) if size > 0.0 && count > 0 => {
                // Лишние знаки округляются в нули.
                let power = float::floor(float::log10(size)) as i32 + 1 - count as i32;
                if power > 0 {
                    let unit = float::pow(10.0, power as f64);
                    number::fixed(float::round(size / unit) * unit, 0)
                } else {
                    number::fixed(size, (-power) as usize)
                }
            }
            _ => number::fixed(size, max_digits),
        };
        let (whole, part) = text.split_once('.').unwrap_or((&text, ""));
        let mut part = String::from(part);
        while part.len() > min_digits && part.ends_with('0') {
            part.pop();
        }
        let grouping = option(vm, options, "useGrouping")?.is_none_or(|how| how != "false");
        // В испанском и итальянском четыре цифры не делят.
        let from = if matches!(language, Language::Spanish) { 5 } else { 4 };
        let mut result = String::new();
        for (index, digit) in whole.chars().enumerate() {
            if index > 0 && (whole.len() - index) % 3 == 0 && grouping && whole.len() >= from {
                result.push_str(thousand);
            }
            result.push(digit);
        }
        if let Some(count) = count_option(vm, options, "minimumIntegerDigits")? {
            while result.chars().filter(char::is_ascii_digit).count() < count {
                result.insert(0, '0');
            }
        }
        if !part.is_empty() {
            result.push_str(point);
            result.push_str(&part);
        }
        result
    };
    let minus = if number < 0.0 && text.bytes().any(|byte| (b'1'..=b'9').contains(&byte)) || number == f64::NEG_INFINITY { "-" } else { "" };
    let text = format!("{text}{suffix}");
    Ok(match style.as_str() {
        "percent" if matches!(language, Language::Russian | Language::Spanish) => format!("{minus}{text}\u{A0}%"),
        "percent" => format!("{minus}{text}%"),
        "currency" => {
            let code = option(vm, options, "currency")?.unwrap_or_default();
            let sign = match code.to_ascii_uppercase().as_str() {
                "USD" => "$",
                "EUR" => "€",
                "GBP" => "£",
                "RUB" => "₽",
                "JPY" => "¥",
                _ => &code,
            };
            if matches!(language, Language::American | Language::British) { format!("{minus}{sign}{text}") } else { format!("{minus}{text}\u{A0}{sign}") }
        }
        _ => format!("{minus}{text}"),
    })
}
pub fn number_to_locale(vm: &mut Vm, call: &Call) -> Res<Value> {
    let number = vm.to_number(call.this)?;
    let tag = tag_of(vm, call.at(0))?;
    let text = format_number(vm, number, &tag, call.at(1))?;
    Ok(vm.text(&text))
}

// ───────── Даты ─────────

const LONG_MONTHS: [[&str; 12]; 4] = [
    ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"],
    ["января", "февраля", "марта", "апреля", "мая", "июня", "июля", "августа", "сентября", "октября", "ноября", "декабря"],
    ["enero", "febrero", "marzo", "abril", "mayo", "junio", "julio", "agosto", "septiembre", "octubre", "noviembre", "diciembre"],
    ["gennaio", "febbraio", "marzo", "aprile", "maggio", "giugno", "luglio", "agosto", "settembre", "ottobre", "novembre", "dicembre"],
];
const SHORT_MONTHS: [[&str; 12]; 4] = [
    ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"],
    ["янв.", "февр.", "мар.", "апр.", "мая", "июн.", "июл.", "авг.", "сент.", "окт.", "нояб.", "дек."],
    ["ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sept", "oct", "nov", "dic"],
    ["gen", "feb", "mar", "apr", "mag", "giu", "lug", "ago", "set", "ott", "nov", "dic"],
];
/// Месяц сам по себе: «май 2024 г.», а не «мая».
const ALONE: [&str; 12] = ["январь", "февраль", "март", "апрель", "май", "июнь", "июль", "август", "сентябрь", "октябрь", "ноябрь", "декабрь"];
const LONG_DAYS: [[&str; 7]; 4] = [
    ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"],
    ["воскресенье", "понедельник", "вторник", "среда", "четверг", "пятница", "суббота"],
    ["domingo", "lunes", "martes", "miércoles", "jueves", "viernes", "sábado"],
    ["domenica", "lunedì", "martedì", "mercoledì", "giovedì", "venerdì", "sabato"],
];
const SHORT_DAYS: [[&str; 7]; 4] = [
    ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"],
    ["вс", "пн", "вт", "ср", "чт", "пт", "сб"],
    ["dom", "lun", "mar", "mié", "jue", "vie", "sáb"],
    ["dom", "lun", "mar", "mer", "gio", "ven", "sab"],
];
fn format_date(vm: &mut Vm, time: f64, tag: &str, options: Value, date: bool, clock: bool) -> Res<String> {
    if time.is_nan() {
        return Ok("Invalid Date".into());
    }
    let language = language(tag);
    let words = match language {
        Language::American | Language::British => 0,
        Language::Russian => 1,
        Language::Spanish => 2,
        Language::Italian => 3,
    };
    let mut fields: [Option<String>; 7] = Default::default();
    for (index, name) in ["weekday", "year", "month", "day", "hour", "minute", "second"].into_iter().enumerate() {
        fields[index] = option(vm, options, name)?;
    }
    let (date_style, time_style) = (option(vm, options, "dateStyle")?, option(vm, options, "timeStyle")?);
    if let Some(style) = &date_style {
        let month = match style.as_str() {
            "full" | "long" => "long",
            "medium" => "short",
            _ => "numeric",
        };
        fields[..4].clone_from_slice(&[(style == "full").then(|| "long".into()), Some("numeric".into()), Some(month.into()), Some("numeric".into())]);
    }
    if let Some(style) = &time_style {
        fields[4..].clone_from_slice(&[Some("numeric".into()), Some("2-digit".into()), (style != "short").then(|| "2-digit".into())]);
    }
    if date_style.is_none() && time_style.is_none() {
        // Ничего не выбрали — берём обычный набор.
        let (some_date, some_clock) = (fields[..4].iter().any(Option::is_some), fields[4..].iter().any(Option::is_some));
        if date && !some_date && !(clock && some_clock) {
            fields[1..4].fill(Some("numeric".into()));
        }
        if clock && !some_clock && !(date && some_date) {
            fields[4..].fill(Some("numeric".into()));
        }
    }
    let zone = option(vm, options, "timeZone")?;
    let greenwich = zone.as_ref().is_some_and(|zone| matches!(zone.to_ascii_uppercase().as_str(), "UTC" | "GMT" | "ETC/UTC" | "ETC/GMT"));
    let p = date::split(if greenwich { time } else { vm.local(time) });
    let [weekday, year, month, day, hour, minute, second] = fields;
    let two = |field: &Option<String>| field.as_ref().is_some_and(|how| how == "2-digit");
    let year_text = year.as_ref().map(|_| if two(&year) { format!("{:02}", float::modulo(p.year, 100.0) as u32) } else { format!("{}", p.year as i32) });
    let named = month.as_ref().filter(|how| matches!(how.as_str(), "long" | "short" | "narrow"));
    let mut text = String::new();
    if let Some(how) = named {
        let number = p.month as usize;
        let name = match how.as_str() {
            "long" if words == 1 && day.is_none() => ALONE[number],
            "long" => LONG_MONTHS[words][number],
            _ => SHORT_MONTHS[words][number],
        };
        let name: String = if how == "narrow" { name.chars().take(1).flat_map(char::to_uppercase).collect() } else { name.into() };
        let long = how == "long";
        let day_text = day.as_ref().map(|_| if two(&day) { format!("{:02}", p.day as u8) } else { format!("{}", p.day as u8) });
        text = match (language, day_text) {
            (Language::American, Some(day)) => year_text.map_or(format!("{name} {day}"), |year| format!("{name} {day}, {year}")),
            (Language::Spanish, Some(day)) if long => year_text.map_or(format!("{day} de {name}"), |year| format!("{day} de {name} de {year}")),
            (Language::Russian, day) => {
                let start = day.map_or(name.clone(), |day| format!("{day} {name}"));
                year_text.map_or(start.clone(), |year| format!("{start} {year} г."))
            }
            (_, Some(day)) => year_text.map_or(format!("{day} {name}"), |year| format!("{day} {name} {year}")),
            (Language::Spanish, None) if long => year_text.map_or(name.clone(), |year| format!("{name} de {year}")),
            (_, None) => year_text.map_or(name.clone(), |year| format!("{name} {year}")),
        };
    } else {
        let wide = !matches!(language, Language::American | Language::Spanish);
        let number = |field: &Option<String>, value: f64| field.as_ref().map(|_| if two(field) || wide { format!("{:02}", value as u8) } else { format!("{}", value as u8) });
        let (day, month) = (number(&day, p.day), number(&month, p.month + 1.0));
        let parts = if language == Language::American { [month, day, year_text] } else { [day, month, year_text] };
        let parts: Vec<String> = parts.into_iter().flatten().collect();
        text += &parts.join(if language == Language::Russian { "." } else { "/" });
    }
    if let Some(how) = weekday {
        let name = if how == "long" { LONG_DAYS[words][p.weekday] } else { SHORT_DAYS[words][p.weekday] };
        text = if text.is_empty() {
            name.into()
        } else if language == Language::Italian {
            format!("{name} {text}")
        } else {
            format!("{name}, {text}")
        };
    }
    if hour.is_none() && minute.is_none() && second.is_none() {
        return Ok(text);
    }
    let cycle = option(vm, options, "hourCycle")?;
    let half = match option(vm, options, "hour12")? {
        Some(how) => how == "true",
        None => cycle.map_or(language == Language::American, |cycle| cycle == "h12" || cycle == "h11"),
    };
    let mut parts = Vec::new();
    if hour.is_some() {
        let value = if half { (p.hour as u8 + 11) % 12 + 1 } else { p.hour as u8 };
        parts.push(if two(&hour) || !half && minute.is_some() && language != Language::Spanish || !half && language != Language::Spanish { format!("{value:02}") } else { format!("{value}") });
    }
    if minute.is_some() {
        parts.push(if hour.is_some() || second.is_some() { format!("{:02}", p.minute as u8) } else { format!("{}", p.minute as u8) });
    }
    if second.is_some() {
        parts.push(if parts.is_empty() { format!("{}", p.second as u8) } else { format!("{:02}", p.second as u8) });
    }
    let mut clock = parts.join(":");
    if half && hour.is_some() {
        clock += if p.hour < 12.0 { " AM" } else { " PM" };
    }
    if option(vm, options, "timeZoneName")?.is_some() {
        let minutes = if greenwich { 0 } else { (vm.hooks.zone)(time) };
        clock += &if minutes == 0 { " UTC".into() } else { format!(" GMT{}{}", if minutes < 0 { '-' } else { '+' }, minutes.abs() / 60) };
    }
    Ok(if text.is_empty() { clock } else { format!("{text}, {clock}") })
}
fn to_locale(vm: &mut Vm, call: &Call, date: bool, clock: bool) -> Res<Value> {
    let time = date::time_of(vm, call.this)?;
    let tag = tag_of(vm, call.at(0))?;
    let text = format_date(vm, time, &tag, call.at(1), date, clock)?;
    Ok(vm.text(&text))
}
pub fn date_to_locale(vm: &mut Vm, call: &Call) -> Res<Value> {
    to_locale(vm, call, true, true)
}
pub fn day_to_locale(vm: &mut Vm, call: &Call) -> Res<Value> {
    to_locale(vm, call, true, false)
}
pub fn clock_to_locale(vm: &mut Vm, call: &Call) -> Res<Value> {
    to_locale(vm, call, false, true)
}

// ───────── Объекты Intl ─────────

/// Объект помнит язык и настройки: `[язык, настройки]`.
fn new_format(vm: &mut Vm, call: &Call) -> Res<Value> {
    let tag = tag_of(vm, call.at(0))?;
    let tag = vm.text(&tag);
    let options = if call.at(1) == Value::UNDEF { vm.new_object() } else { vm.to_object(call.at(1))? };
    let class = if call.is_new() { call.new_target } else { call.callee };
    let proto = vm.get_n(class, N::prototype)?;
    let about = vm.array_of(&[tag, options]);
    let format = vm.new_class(class::WRAPPER, proto);
    set_data(format, 0, about.0);
    Ok(Value(format))
}
fn about(vm: &mut Vm, value: Value) -> Res<(String, Value)> {
    let about = if value.is_class(class::WRAPPER) { Value(data(value.0, 0)) } else { value };
    if !about.is_class(class::ARRAY) {
        return Err(vm.type_error("Intl method called on incompatible receiver"));
    }
    let tag = Vm::element(about.0, 0).unwrap_or(Value::UNDEF);
    Ok((vm.string_of(tag)?, Vm::element(about.0, 1).unwrap_or(Value::UNDEF)))
}
fn bound(vm: &mut Vm, call: &Call, length: u8, run: crate::Native) -> Res<Value> {
    about(vm, call.this)?;
    Ok(vm.with_data("", length, run, Value(data(call.this.0, 0))))
}
fn number_run(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (tag, options) = about(vm, call.data())?;
    let value = vm.to_numeric(call.at(0))?;
    let number = if value.is_bigint() { bigint::get(value) as f64 } else { Vm::double(value) };
    let text = format_number(vm, number, &tag, options)?;
    Ok(vm.text(&text))
}
fn date_text(vm: &mut Vm, of: Value, value: Value) -> Res<Value> {
    let (tag, options) = about(vm, of)?;
    let time = if value == Value::UNDEF {
        (vm.hooks.now)()
    } else if value.is_class(class::DATE) {
        date::time_of(vm, value)?
    } else {
        vm.to_number(value)?
    };
    if time.is_nan() {
        return Err(vm.range_error("Invalid time value"));
    }
    let text = format_date(vm, time, &tag, options, true, false)?;
    Ok(vm.text(&text))
}
fn date_run(vm: &mut Vm, call: &Call) -> Res<Value> {
    date_text(vm, call.data(), call.at(0))
}
fn compare_run(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (_, options) = about(vm, call.data())?;
    let rules = Compare::read(vm, options)?;
    let (a, b) = (vm.to_string(call.at(0))?, vm.to_string(call.at(1))?);
    let (a, b) = (vm.chars(a), vm.chars(b));
    Ok(Value::int(rules.compare(a, b)))
}
fn number_format(vm: &mut Vm, call: &Call) -> Res<Value> {
    bound(vm, call, 1, number_run)
}
fn date_format(vm: &mut Vm, call: &Call) -> Res<Value> {
    bound(vm, call, 1, date_run)
}
fn compare(vm: &mut Vm, call: &Call) -> Res<Value> {
    bound(vm, call, 2, compare_run)
}
/// `formatToParts` отдаёт всё одной частью: места вроде «год», «месяц» отдельно не размечаются.
fn one_part(vm: &mut Vm, text: Value) -> Value {
    let part = vm.new_object();
    let kind = vm.text("literal");
    vm.put_text(part, "type", kind);
    vm.put(part, vm.n(N::value), text, ALL);
    vm.array_of(&[part])
}
fn date_parts(vm: &mut Vm, call: &Call) -> Res<Value> {
    let text = date_text(vm, call.this, call.at(0))?;
    Ok(one_part(vm, text))
}
fn number_parts(vm: &mut Vm, call: &Call) -> Res<Value> {
    let format = number_format(vm, call)?;
    let text = vm.call(format, Value::UNDEF, &[call.at(0)])?;
    Ok(one_part(vm, text))
}
fn plural(tag: &str, number: f64) -> &'static str {
    let whole = float::trunc(number) == number;
    if language(tag) == Language::Russian {
        let (ten, hundred) = (float::modulo(float::abs(number), 10.0), float::modulo(float::abs(number), 100.0));
        return match () {
            _ if !whole => "other",
            _ if ten == 1.0 && hundred != 11.0 => "one",
            _ if (2.0..=4.0).contains(&ten) && !(12.0..=14.0).contains(&hundred) => "few",
            _ => "many",
        };
    }
    if number == 1.0 { "one" } else { "other" }
}
fn select(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (tag, options) = about(vm, call.this)?;
    let number = vm.to_number(call.at(0))?;
    let mut form = plural(&tag, number);
    if option(vm, options, "type")?.is_some_and(|kind| kind == "ordinal") {
        let (ten, hundred) = (float::modulo(number, 10.0), float::modulo(number, 100.0));
        form = match ten as u8 {
            _ if !matches!(language(&tag), Language::American | Language::British) || (11.0..=13.0).contains(&hundred) => "other",
            1 => "one",
            2 => "two",
            3 => "few",
            _ => "other",
        };
    }
    Ok(vm.text(form))
}
fn relative(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (tag, _) = about(vm, call.this)?;
    let (number, unit) = (vm.to_number(call.at(0))?, vm.string_of(call.at(1))?);
    let unit = unit.trim_end_matches('s');
    let Some(at) = ["second", "minute", "hour", "day", "week", "month", "quarter", "year"].iter().position(|name| *name == unit) else {
        return Err(vm.range_error(&format!("Invalid unit argument for format() '{unit}'")));
    };
    let size = float::abs(number);
    let count = format_number(vm, size, &tag, Value::UNDEF)?;
    let past = number < 0.0 || number == 0.0 && number.is_sign_negative();
    let one = plural(&tag, size) == "one";
    let text = match language(&tag) {
        Language::Russian => {
            let forms = [
                ["секунду", "секунды", "секунд"],
                ["минуту", "минуты", "минут"],
                ["час", "часа", "часов"],
                ["день", "дня", "дней"],
                ["неделю", "недели", "недель"],
                ["месяц", "месяца", "месяцев"],
                ["квартал", "квартала", "кварталов"],
                ["год", "года", "лет"],
            ][at];
            let word = match plural(&tag, size) {
                "one" => forms[0],
                "few" | "other" => forms[1],
                _ => forms[2],
            };
            if past { format!("{count} {word} назад") } else { format!("через {count} {word}") }
        }
        Language::Spanish => {
            let word = ["segundo", "minuto", "hora", "día", "semana", "mes", "trimestre", "año"][at];
            let end = if one { "" } else if word == "mes" { "es" } else { "s" };
            if past { format!("hace {count} {word}{end}") } else { format!("dentro de {count} {word}{end}") }
        }
        Language::Italian => {
            let word = [["secondo", "secondi"], ["minuto", "minuti"], ["ora", "ore"], ["giorno", "giorni"], ["settimana", "settimane"], ["mese", "mesi"], ["trimestre", "trimestri"], ["anno", "anni"]][at][!one as usize];
            if past { format!("{count} {word} fa") } else { format!("tra {count} {word}") }
        }
        _ => {
            let end = if one { "" } else { "s" };
            if past { format!("{count} {unit}{end} ago") } else { format!("in {count} {unit}{end}") }
        }
    };
    Ok(vm.text(&text))
}
fn list(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (tag, options) = about(vm, call.this)?;
    let or = option(vm, options, "type")?.is_some_and(|kind| kind == "disjunction");
    let items = vm.new_array();
    vm.spread(items, call.at(0))?;
    let size = data(items.0, 0);
    let language = language(&tag);
    let word = match language {
        Language::Russian => [" и ", " или "],
        Language::Spanish => [" y ", " o "],
        Language::Italian => [" e ", " o "],
        _ => [" and ", " or "],
    }[or as usize];
    let mut text = Text::new();
    for index in 0..size {
        if index > 0 {
            if index + 1 == size {
                text.push_str(if language == Language::American && size > 2 { "," } else { "" });
                text.push_str(word);
            } else {
                text.push_str(", ");
            }
        }
        let item = array::item(vm, items, index as usize)?;
        let item = vm.to_string(item)?;
        let codes = vm.chars(item);
        text.push_chars(codes);
    }
    vm.built(text)
}
fn resolved(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (tag, options) = about(vm, call.this)?;
    let result = vm.new_object();
    let tag = vm.text(&tag);
    vm.put_text(result, "locale", tag);
    if options.is_object() {
        vm.copy_from(result, options, &[])?;
    }
    let zone = vm.name("timeZone");
    if vm.own(result.0, zone).is_none() {
        let minutes = (vm.hooks.zone)((vm.hooks.now)());
        let name = if minutes == 0 { "UTC".into() } else { format!("Etc/GMT{}{}", if minutes > 0 { '-' } else { '+' }, minutes.abs() / 60) };
        let name = vm.text(&name);
        vm.put(result, zone, name, ALL);
    }
    let latin = vm.text("latn");
    vm.put_text(result, "numberingSystem", latin);
    Ok(result)
}
fn supported(vm: &mut Vm, call: &Call) -> Res<Value> {
    let result = vm.new_array();
    if call.at(0).is_string() {
        vm.push(result, call.at(0));
    } else if call.at(0) != Value::UNDEF {
        vm.spread(result, call.at(0))?;
    }
    Ok(result)
}
#[rustfmt::skip]
pub fn setup(vm: &mut Vm) {
    let intl = vm.new_object();
    vm.make_unique(intl.0);
    let lists: [(&'static str, &Table); 6] = [
        ("NumberFormat", &[("get format", 0, number_format), ("formatToParts", 1, number_parts)]),
        ("DateTimeFormat", &[("get format", 0, date_format), ("formatToParts", 1, date_parts)]),
        ("Collator", &[("get compare", 0, compare)]),
        ("PluralRules", &[("select", 1, select)]),
        ("RelativeTimeFormat", &[("format", 2, relative)]),
        ("ListFormat", &[("format", 1, list)]),
    ];
    for (name, table) in lists {
        let proto = vm.new_proto(vm.p.object);
        let class = vm.class(name, 0, new_format, proto, table, &[("supportedLocalesOf", 1, supported)]);
        vm.table(proto, &[("resolvedOptions", 0, resolved)]);
        vm.tag(proto, &format!("Intl.{name}"));
        let key = vm.name(name);
        let _ = vm.delete(vm.global, key);
        vm.hidden(intl, name, class);
    }
    vm.table(intl, &[("getCanonicalLocales", 1, supported)]);
    vm.tag(intl, "Intl");
    vm.hidden(vm.global, "Intl", intl);
}
