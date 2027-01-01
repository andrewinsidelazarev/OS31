//! Date. Время — миллисекунды с начала 1970 года по Гринвичу; NaN — «не дата».
use super::*;
use crate::float::{floor, modulo, trunc};
use alloc::{format, string::String, vec::Vec};

const DAY: f64 = 86_400_000.0;
pub const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
pub const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

/// Дата по частям. Месяц — от нуля, день недели — от воскресенья.
#[derive(Clone, Copy, Default, Debug)]
pub struct Parts {
    pub year: f64,
    pub month: f64,
    pub day: f64,
    pub hour: f64,
    pub minute: f64,
    pub second: f64,
    pub ms: f64,
    pub weekday: usize,
}
/// Номер дня от 1 января 1970 года. Год здесь начинают с марта: тогда лишний день високосного года — последний.
fn day_number(year: f64, month: f64, day: f64) -> f64 {
    let year = year + floor(month / 12.0);
    let month = modulo(modulo(month, 12.0) + 12.0, 12.0);
    let shifted = if month < 2.0 { year - 1.0 } else { year };
    let era = floor(shifted / 400.0);
    let of_era = shifted - era * 400.0;
    let of_year = floor((153.0 * modulo(month + 10.0, 12.0) + 2.0) / 5.0);
    era * 146_097.0 + of_era * 365.0 + floor(of_era / 4.0) - floor(of_era / 100.0) + of_year - 719_468.0 + day - 1.0
}
pub fn split(time: f64) -> Parts {
    let days = floor(time / DAY);
    let rest = time - days * DAY;
    let shifted = days + 719_468.0;
    let era = floor(shifted / 146_097.0);
    let of_era = shifted - era * 146_097.0;
    let year = floor((of_era - floor(of_era / 1460.0) + floor(of_era / 36524.0) - floor(of_era / 146_096.0)) / 365.0);
    let of_year = of_era - (365.0 * year + floor(year / 4.0) - floor(year / 100.0));
    let month = floor((5.0 * of_year + 2.0) / 153.0);
    let day = of_year - floor((153.0 * month + 2.0) / 5.0) + 1.0;
    let month = if month < 10.0 { month + 2.0 } else { month - 10.0 };
    Parts {
        year: year + era * 400.0 + (month < 2.0) as u32 as f64,
        month,
        day,
        hour: floor(rest / 3_600_000.0),
        minute: modulo(floor(rest / 60000.0), 60.0),
        second: modulo(floor(rest / 1000.0), 60.0),
        ms: modulo(rest, 1000.0),
        weekday: modulo(modulo(days + 4.0, 7.0) + 7.0, 7.0) as usize,
    }
}
fn join(parts: &Parts) -> f64 {
    let whole = [parts.year, parts.month, parts.day, parts.hour, parts.minute, parts.second, parts.ms];
    if whole.iter().any(|part| !part.is_finite()) {
        return f64::NAN;
    }
    day_number(trunc(parts.year), trunc(parts.month), 1.0) * DAY
        + (trunc(parts.day) - 1.0) * DAY
        + trunc(parts.hour) * 3_600_000.0
        + trunc(parts.minute) * 60000.0
        + trunc(parts.second) * 1000.0
        + trunc(parts.ms)
}
fn clip(time: f64) -> f64 {
    if time.is_finite() && crate::float::abs(time) <= 8.64e15 { trunc(time) + 0.0 } else { f64::NAN }
}
impl Vm {
    /// Время по Гринвичу → местное.
    pub fn local(&self, time: f64) -> f64 {
        time + (self.hooks.zone)(time) as f64 * 60000.0
    }
    fn utc(&self, time: f64) -> f64 {
        let guess = time - (self.hooks.zone)(time) as f64 * 60000.0;
        time - (self.hooks.zone)(guess) as f64 * 60000.0
    }
}
pub fn time_of(vm: &mut Vm, value: Value) -> Res<f64> {
    vm.need(value, class::DATE, "Date method")?;
    Ok(f64::from_bits(data(value.0, 0) as u64 | (data(value.0, 1) as u64) << 32))
}
fn put_time(date: u32, time: f64) {
    set_data(date, 0, time.to_bits() as u32);
    set_data(date, 1, (time.to_bits() >> 32) as u32);
}
pub fn make(vm: &mut Vm, time: f64) -> Value {
    let date = vm.new_class(class::DATE, vm.p.date);
    put_time(date, clip(time));
    Value(date)
}

// ───────── Чтение текста ─────────

/// `2024-05-06T07:08:09.123Z` и более короткие записи. `None` — это не она.
fn parse_iso(text: &str) -> Option<(Parts, Option<f64>)> {
    let bytes = text.as_bytes();
    let mut at = 0;
    let number = |at: &mut usize, count: usize| -> Option<f64> {
        let part = bytes.get(*at..*at + count)?;
        if !part.iter().all(u8::is_ascii_digit) {
            return None;
        }
        *at += count;
        Some(part.iter().fold(0.0, |number, digit| number * 10.0 + (digit - 48) as f64))
    };
    let mut parts = Parts { day: 1.0, ..Parts::default() };
    if let Some(sign @ (b'+' | b'-')) = bytes.first() {
        at = 1;
        parts.year = number(&mut at, 6)? * if *sign == b'-' { -1.0 } else { 1.0 };
    } else {
        parts.year = number(&mut at, 4)?;
    }
    let (mut date_only, mut zone) = (true, None);
    if bytes.get(at) == Some(&b'-') {
        at += 1;
        parts.month = number(&mut at, 2)? - 1.0;
        if bytes.get(at) == Some(&b'-') {
            at += 1;
            parts.day = number(&mut at, 2)?;
        }
    }
    if matches!(bytes.get(at), Some(b'T' | b't' | b' ')) {
        date_only = false;
        at += 1;
        parts.hour = number(&mut at, 2)?;
        if bytes.get(at) != Some(&b':') {
            return None;
        }
        at += 1;
        parts.minute = number(&mut at, 2)?;
        if bytes.get(at) == Some(&b':') {
            at += 1;
            parts.second = number(&mut at, 2)?;
            if matches!(bytes.get(at), Some(b'.' | b',')) {
                at += 1;
                let mut unit = 100.0;
                while let Some(digit) = bytes.get(at).filter(|byte| byte.is_ascii_digit()) {
                    parts.ms += (digit - 48) as f64 * unit;
                    unit /= 10.0;
                    at += 1;
                }
                parts.ms = floor(parts.ms + 1e-6);
            }
        }
        match bytes.get(at) {
            Some(b'Z' | b'z') => {
                at += 1;
                zone = Some(0.0);
            }
            Some(sign @ (b'+' | b'-')) => {
                at += 1;
                let hours = number(&mut at, 2)?;
                at += (bytes.get(at) == Some(&b':')) as usize;
                let minutes = number(&mut at, 2)?;
                zone = Some((hours * 60.0 + minutes) * if *sign == b'-' { -1.0 } else { 1.0 });
            }
            _ => {}
        }
    }
    let good = at == bytes.len() && parts.month < 12.0 && parts.month >= 0.0 && (1.0..=31.0).contains(&parts.day) && parts.hour <= 24.0 && parts.minute < 60.0 && parts.second < 60.0;
    // Одна дата без времени — это полночь по Гринвичу, а с временем — местное время.
    good.then_some((parts, if date_only { Some(0.0) } else { zone }))
}
/// Всё остальное: `Mon, 06 May 2024 07:08:09 GMT`, `May 6, 2024`, `5/6/2024 7:08 PM`.
fn parse_free(text: &str) -> Option<(Parts, Option<f64>)> {
    let mut parts = Parts { month: -1.0, ..Parts::default() };
    let (mut numbers, mut zone, mut has_time): (Vec<(f64, usize)>, Option<f64>, bool) = (Vec::new(), None, false);
    let signs: Vec<char> = text.chars().collect();
    let mut at = 0;
    let mut deep = 0;
    while at < signs.len() {
        let sign = signs[at];
        let start = at;
        match sign {
            '(' => deep += 1,
            ')' => deep -= 1,
            _ if deep > 0 => {}
            '0'..='9' => {
                while at < signs.len() && signs[at].is_ascii_digit() {
                    at += 1;
                }
                let value = signs[start..at].iter().fold(0.0, |number, digit| number * 10.0 + digit.to_digit(10).unwrap_or(0) as f64);
                if signs.get(at) == Some(&':') && !has_time {
                    has_time = true;
                    parts.hour = value;
                    let mut fields = [0.0; 2];
                    for field in &mut fields {
                        if signs.get(at) != Some(&':') {
                            break;
                        }
                        at += 1;
                        while let Some(digit) = signs.get(at).and_then(|sign| sign.to_digit(10)) {
                            *field = *field * 10.0 + digit as f64;
                            at += 1;
                        }
                    }
                    [parts.minute, parts.second] = fields;
                    if signs.get(at) == Some(&'.') {
                        at += 1;
                        while signs.get(at).is_some_and(char::is_ascii_digit) {
                            at += 1;
                        }
                    }
                } else {
                    numbers.push((value, at - start));
                }
                continue;
            }
            '+' | '-' if has_time && signs.get(at + 1).is_some_and(char::is_ascii_digit) => {
                at += 1;
                let mut value = 0.0;
                let mut count = 0;
                while at < signs.len() && (signs[at].is_ascii_digit() || signs[at] == ':') {
                    if let Some(digit) = signs[at].to_digit(10) {
                        value = value * 10.0 + digit as f64;
                        count += 1;
                    }
                    at += 1;
                }
                let minutes = if count <= 2 { value * 60.0 } else { floor(value / 100.0) * 60.0 + modulo(value, 100.0) };
                zone = Some(if sign == '-' { -minutes } else { minutes });
                continue;
            }
            _ if sign.is_alphabetic() => {
                while at < signs.len() && signs[at].is_alphabetic() {
                    at += 1;
                }
                let word: String = signs[start..at].iter().collect::<String>().to_ascii_lowercase();
                let same = |name: &&str| word.len() >= 3 && word.is_ascii() && name.to_ascii_lowercase() == word[..3];
                if let Some(month) = MONTHS.iter().position(|name| same(&name)) {
                    parts.month = month as f64;
                } else if matches!(word.as_str(), "gmt" | "utc" | "ut" | "z") {
                    zone = Some(0.0);
                } else if word == "pm" && parts.hour < 12.0 {
                    parts.hour += 12.0;
                } else if word == "am" && parts.hour == 12.0 {
                    parts.hour = 0.0;
                } else if !DAYS.iter().any(|name| same(&name)) && !matches!(word.as_str(), "am" | "pm" | "t") {
                    return None;
                }
                continue;
            }
            _ if sign.is_whitespace() && !matches!(sign, '\u{85}' | '\u{2028}' | '\u{2029}') || sign.is_ascii_punctuation() => {}
            _ => return None,
        }
        at += 1;
    }
    let named = parts.month >= 0.0;
    match (named, numbers.as_slice()) {
        (true, [(year, size), (day, _)]) if *size > 2 => (parts.year, parts.day) = (*year, *day),
        (true, [(day, _), (year, size)]) => (parts.year, parts.day) = (if *size <= 2 { year + if *year < 50.0 { 2000.0 } else { 1900.0 } } else { *year }, *day),
        (true, [(year, size)]) if *size > 2 => (parts.year, parts.day) = (*year, 1.0),
        (false, [(year, size), (month, _), (day, _)]) if *size > 2 => (parts.year, parts.month, parts.day) = (*year, month - 1.0, *day),
        (false, [(month, _), (day, _), (year, _)]) => (parts.year, parts.month, parts.day) = (if *year < 50.0 { year + 2000.0 } else if *year < 100.0 { year + 1900.0 } else { *year }, month - 1.0, *day),
        _ => return None,
    }
    let good = (0.0..12.0).contains(&parts.month) && (1.0..=31.0).contains(&parts.day) && parts.hour <= 24.0 && parts.minute < 60.0;
    good.then_some((parts, zone))
}
/// Дата из заголовка HTTP: `Wed, 21 Oct 2026 07:28:00 GMT`.
pub fn parse_http(text: &str) -> Option<f64> {
    let (parts, zone) = parse_free(text)?;
    Some(join(&parts) - zone.unwrap_or(0.0) * 60000.0)
}
fn parse_text(vm: &mut Vm, text: &str) -> f64 {
    let text = text.trim();
    // Начинается как запись по стандарту — ею и должна быть до конца.
    let standard = text.len() > 7 && text.as_bytes()[4] == b'-' && text.as_bytes()[..4].iter().all(u8::is_ascii_digit) && text.contains(['T', 't']);
    let Some((parts, zone)) = parse_iso(text).or_else(|| if standard { None } else { parse_free(text) }) else { return f64::NAN };
    let time = join(&parts);
    clip(match zone {
        Some(minutes) => time - minutes * 60000.0,
        None => vm.utc(time),
    })
}

// ───────── Создание ─────────

/// Части даты из параметров: год, месяц и так далее. Год 0–99 — это 1900–1999.
fn from_args(vm: &mut Vm, call: &Call) -> Res<f64> {
    let mut fields = [f64::NAN, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0];
    for (index, field) in fields.iter_mut().enumerate().take(call.argc as usize) {
        *field = vm.to_number(call.at(index))?;
    }
    let [mut year, month, day, hour, minute, second, ms] = fields;
    if (0.0..=99.0).contains(&trunc(year)) {
        year = trunc(year) + 1900.0;
    }
    Ok(join(&Parts { year, month, day, hour, minute, second, ms, weekday: 0 }))
}
fn new(vm: &mut Vm, call: &Call) -> Res<Value> {
    let now = floor((vm.hooks.now)());
    if !call.is_new() {
        let text = text_of(vm, now, true, true);
        return Ok(vm.text(&text));
    }
    let time = match call.argc {
        0 => now,
        1 if call.at(0).is_class(class::DATE) => time_of(vm, call.at(0))?,
        1 => {
            let value = vm.to_primitive(call.at(0), crate::convert::Hint::Any)?;
            if value.is_string() {
                let text = vm.string_of(value)?;
                parse_text(vm, &text)
            } else {
                vm.to_number(value)?
            }
        }
        _ => {
            let time = from_args(vm, call)?;
            vm.utc(time)
        }
    };
    let proto = vm.proto_for(call, vm.p.date)?;
    let date = vm.new_class(class::DATE, proto);
    put_time(date, clip(time));
    Ok(Value(date))
}
fn now(vm: &mut Vm, _: &Call) -> Res<Value> {
    Ok(vm.number(floor((vm.hooks.now)())))
}
fn parse(vm: &mut Vm, call: &Call) -> Res<Value> {
    let text = vm.string_of(call.at(0))?;
    let time = parse_text(vm, &text);
    Ok(vm.number(time))
}
fn utc(vm: &mut Vm, call: &Call) -> Res<Value> {
    let time = from_args(vm, call)?;
    Ok(vm.number(clip(time)))
}

// ───────── Части ─────────

fn field(vm: &mut Vm, call: &Call, local: bool, which: usize) -> Res<Value> {
    let time = time_of(vm, call.this)?;
    if time.is_nan() {
        return Ok(vm.number(time));
    }
    let parts = split(if local { vm.local(time) } else { time });
    let fields = [parts.year, parts.month, parts.day, parts.hour, parts.minute, parts.second, parts.ms, parts.weekday as f64];
    Ok(vm.number(fields[which]))
}
/// Поменять часть `first` и, если дали ещё параметры, следующие за ней.
fn change(vm: &mut Vm, call: &Call, local: bool, first: usize, most: usize) -> Res<Value> {
    let mut time = time_of(vm, call.this)?;
    if time.is_nan() && first > 0 {
        return Ok(vm.number(time));
    }
    if time.is_nan() {
        time = 0.0;
    } else if local {
        time = vm.local(time);
    }
    let parts = split(time);
    let mut fields = [parts.year, parts.month, parts.day, parts.hour, parts.minute, parts.second, parts.ms];
    fields[first] = vm.to_number(call.at(0))?;
    for index in 1..most.min(call.argc as usize) {
        fields[first + index] = vm.to_number(call.at(index))?;
    }
    let [year, month, day, hour, minute, second, ms] = fields;
    let time = join(&Parts { year, month, day, hour, minute, second, ms, weekday: 0 });
    let time = clip(if local { vm.utc(time) } else { time });
    put_time(call.this.0, time);
    Ok(vm.number(time))
}
macro_rules! fields {
    ($($get:ident $get_utc:ident $which:literal)*; $($set:ident $set_utc:ident $first:literal $most:literal)*) => {
        $(fn $get(vm: &mut Vm, call: &Call) -> Res<Value> { field(vm, call, true, $which) }
        fn $get_utc(vm: &mut Vm, call: &Call) -> Res<Value> { field(vm, call, false, $which) })*
        $(fn $set(vm: &mut Vm, call: &Call) -> Res<Value> { change(vm, call, true, $first, $most) }
        fn $set_utc(vm: &mut Vm, call: &Call) -> Res<Value> { change(vm, call, false, $first, $most) })*
    };
}
fields! {
    get_year utc_year 0 get_month utc_month 1 get_day utc_day 2 get_hour utc_hour 3 get_minute utc_minute 4 get_second utc_second 5 get_ms utc_ms 6
    get_weekday utc_weekday 7;
    set_year set_utc_year 0 3 set_month set_utc_month 1 2 set_day set_utc_day 2 1 set_hour set_utc_hour 3 4 set_minute set_utc_minute 4 3
    set_second set_utc_second 5 2 set_ms set_utc_ms 6 1
}
fn get_time(vm: &mut Vm, call: &Call) -> Res<Value> {
    let time = time_of(vm, call.this)?;
    Ok(vm.number(time))
}
fn set_time(vm: &mut Vm, call: &Call) -> Res<Value> {
    time_of(vm, call.this)?;
    let time = clip(vm.to_number(call.at(0))?);
    put_time(call.this.0, time);
    Ok(vm.number(time))
}
fn get_zone(vm: &mut Vm, call: &Call) -> Res<Value> {
    let time = time_of(vm, call.this)?;
    let minutes = if time.is_nan() { time } else { -((vm.hooks.zone)(time) as f64) + 0.0 };
    Ok(vm.number(minutes))
}
fn old_year(vm: &mut Vm, call: &Call) -> Res<Value> {
    let year = get_year(vm, call)?;
    let year = Vm::double(year) - 1900.0;
    Ok(vm.number(year))
}

// ───────── Текст ─────────

fn year_text(year: f64) -> String {
    if (0.0..10000.0).contains(&year) { format!("{:04}", year as i32) } else { format!("{}{:06}", if year < 0.0 { '-' } else { '+' }, crate::float::abs(year) as i32) }
}
fn iso(time: f64) -> String {
    let p = split(time);
    format!("{}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z", year_text(p.year), p.month as u8 + 1, p.day as u8, p.hour as u8, p.minute as u8, p.second as u8, p.ms as u16)
}
fn text_of(vm: &mut Vm, time: f64, date: bool, clock: bool) -> String {
    if time.is_nan() {
        return "Invalid Date".into();
    }
    let p = split(vm.local(time));
    let zone = (vm.hooks.zone)(time);
    let mut text = String::new();
    if date {
        text = format!("{} {} {:02} {}", DAYS[p.weekday], MONTHS[p.month as usize], p.day as u8, format!("{:04}", p.year as i32));
    }
    if clock {
        let space = if date { " " } else { "" };
        let (sign, zone) = (if zone < 0 { '-' } else { '+' }, zone.unsigned_abs());
        text += &format!("{space}{:02}:{:02}:{:02} GMT{sign}{:02}{:02}", p.hour as u8, p.minute as u8, p.second as u8, zone / 60, zone % 60);
    }
    text
}
fn to_string(vm: &mut Vm, call: &Call) -> Res<Value> {
    let time = time_of(vm, call.this)?;
    let text = text_of(vm, time, true, true);
    Ok(vm.text(&text))
}
fn to_date_string(vm: &mut Vm, call: &Call) -> Res<Value> {
    let time = time_of(vm, call.this)?;
    let text = text_of(vm, time, true, false);
    Ok(vm.text(&text))
}
fn to_time_string(vm: &mut Vm, call: &Call) -> Res<Value> {
    let time = time_of(vm, call.this)?;
    let text = text_of(vm, time, false, true);
    Ok(vm.text(&text))
}
fn to_iso(vm: &mut Vm, call: &Call) -> Res<Value> {
    let time = time_of(vm, call.this)?;
    if time.is_nan() {
        return Err(vm.range_error("Invalid time value"));
    }
    Ok(vm.text(&iso(time)))
}
fn to_utc_string(vm: &mut Vm, call: &Call) -> Res<Value> {
    let time = time_of(vm, call.this)?;
    if time.is_nan() {
        return Ok(vm.text("Invalid Date"));
    }
    let p = split(time);
    let text = format!(
        "{}, {:02} {} {:04} {:02}:{:02}:{:02} GMT",
        DAYS[p.weekday], p.day as u8, MONTHS[p.month as usize], p.year as i32, p.hour as u8, p.minute as u8, p.second as u8
    );
    Ok(vm.text(&text))
}
fn to_json(vm: &mut Vm, call: &Call) -> Res<Value> {
    let object = vm.to_object(call.this)?;
    let value = vm.to_primitive(object, crate::convert::Hint::Number)?;
    if value.is_double() && !Vm::double(value).is_finite() {
        return Ok(Value::NULL);
    }
    let method = vm.get_text(object, "toISOString")?;
    vm.call(method, object, &[])
}
fn to_primitive(vm: &mut Vm, call: &Call) -> Res<Value> {
    if !call.this.is_object() {
        return Err(vm.type_error("Date.prototype[Symbol.toPrimitive] called on non-object"));
    }
    let hint = vm.string_of(call.at(0))?;
    let order = if hint == "number" { [N::value_of, N::to_string] } else { [N::to_string, N::value_of] };
    for name in order {
        let method = vm.get_n(call.this, name)?;
        if vm.is_callable(method) {
            let value = vm.call(method, call.this, &[])?;
            if !value.is_object() {
                return Ok(value);
            }
        }
    }
    Err(vm.type_error("Cannot convert object to primitive value"))
}
#[rustfmt::skip]
pub fn setup(vm: &mut Vm) {
    let proto = vm.new_proto(vm.p.object);
    vm.p.date = proto;
    vm.class("Date", 7, new, proto, &[
        ("getTime", 0, get_time), ("valueOf", 0, get_time), ("setTime", 1, set_time), ("getTimezoneOffset", 0, get_zone), ("getYear", 0, old_year),
        ("getFullYear", 0, get_year), ("getMonth", 0, get_month), ("getDate", 0, get_day), ("getDay", 0, get_weekday), ("getHours", 0, get_hour),
        ("getMinutes", 0, get_minute), ("getSeconds", 0, get_second), ("getMilliseconds", 0, get_ms), ("getUTCFullYear", 0, utc_year),
        ("getUTCMonth", 0, utc_month), ("getUTCDate", 0, utc_day), ("getUTCDay", 0, utc_weekday), ("getUTCHours", 0, utc_hour),
        ("getUTCMinutes", 0, utc_minute), ("getUTCSeconds", 0, utc_second), ("getUTCMilliseconds", 0, utc_ms),
        ("setFullYear", 3, set_year), ("setMonth", 2, set_month), ("setDate", 1, set_day), ("setHours", 4, set_hour), ("setMinutes", 3, set_minute),
        ("setSeconds", 2, set_second), ("setMilliseconds", 1, set_ms), ("setUTCFullYear", 3, set_utc_year), ("setUTCMonth", 2, set_utc_month),
        ("setUTCDate", 1, set_utc_day), ("setUTCHours", 4, set_utc_hour), ("setUTCMinutes", 3, set_utc_minute), ("setUTCSeconds", 2, set_utc_second),
        ("setUTCMilliseconds", 1, set_utc_ms), ("toString", 0, to_string), ("toDateString", 0, to_date_string), ("toTimeString", 0, to_time_string),
        ("toISOString", 0, to_iso), ("toUTCString", 0, to_utc_string), ("toGMTString", 0, to_utc_string), ("toJSON", 1, to_json),
        ("toLocaleString", 0, intl::date_to_locale), ("toLocaleDateString", 0, intl::day_to_locale), ("toLocaleTimeString", 0, intl::clock_to_locale),
        ("@@toPrimitive", 1, to_primitive),
    ], &[("now", 0, now), ("parse", 1, parse), ("UTC", 7, utc)]);
}
