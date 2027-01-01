//! Строки.
use super::*;
use crate::{
    convert::trim,
    strings::{Chars, Text},
};
use alloc::vec::Vec;

fn new(vm: &mut Vm, call: &Call) -> Res<Value> {
    let text = if call.argc == 0 {
        vm.empty
    } else if call.at(0).is_symbol() && !call.is_new() {
        let text = vm.key_text(call.at(0));
        vm.text(&text)
    } else {
        vm.to_string(call.at(0))?
    };
    if !call.is_new() {
        return Ok(text);
    }
    let proto = vm.proto_for(call, vm.p.string)?;
    let object = Value(vm.new_class(class::WRAPPER, proto));
    let text = Value(vm.flat(text));
    set_data(object.0, 0, text.0);
    Ok(object)
}
/// `this` строковых методов — строкой, лежащей целиком.
fn this(vm: &mut Vm, call: &Call) -> Res<Value> {
    if call.this.is_nullish() {
        let name = vm.natives[data(call.callee.0, 0) as usize].name;
        return Err(vm.type_error(&alloc::format!("String.prototype.{name} called on null or undefined")));
    }
    let text = vm.to_string(call.this)?;
    Ok(Value(vm.flat(text)))
}
fn flat_string(vm: &mut Vm, value: Value) -> Res<Value> {
    let text = vm.to_string(value)?;
    Ok(Value(vm.flat(text)))
}
fn value_of(vm: &mut Vm, call: &Call) -> Res<Value> {
    if call.this.is_string() {
        return Ok(call.this);
    }
    if call.this.is_class(class::WRAPPER) && Value(data(call.this.0, 0)).is_string() {
        return Ok(Value(data(call.this.0, 0)));
    }
    Err(vm.type_error("String.prototype.valueOf requires that 'this' be a String"))
}
fn from_codes(vm: &mut Vm, call: &Call) -> Res<Value> {
    let mut text = Text::new();
    for value in call.args() {
        text.push(vm.to_i32(*value)? as u16);
    }
    vm.built(text)
}
fn from_points(vm: &mut Vm, call: &Call) -> Res<Value> {
    let mut text = Text::new();
    for value in call.args() {
        let point = vm.to_number(*value)?;
        if !(0.0..=0x10FFFF as f64).contains(&point) || crate::float::trunc(point) != point {
            let what = vm.about(*value);
            return Err(vm.range_error(&alloc::format!("Invalid code point {what}")));
        }
        text.push_point(point as u32);
    }
    vm.built(text)
}
fn raw(vm: &mut Vm, call: &Call) -> Res<Value> {
    let raw = vm.get_n(call.at(0), N::raw)?;
    let size = array::size_of_list(vm, raw)?;
    let mut text = Text::new();
    for index in 0..size {
        let piece = array::item(vm, raw, index)?;
        let piece = vm.to_string(piece)?;
        let codes = vm.chars(piece);
        text.push_chars(codes);
        if index + 1 < size && index + 1 < call.argc as usize {
            let value = vm.to_string(call.at(index + 1))?;
            let codes = vm.chars(value);
            text.push_chars(codes);
        }
    }
    vm.built(text)
}
/// Место в строке; за её пределами — `None`.
fn place(vm: &mut Vm, value: Value, size: usize) -> Res<Option<usize>> {
    let place = vm.to_integer(value)?;
    Ok((place >= 0.0 && place < size as f64).then_some(place as usize))
}
fn char_at(vm: &mut Vm, call: &Call) -> Res<Value> {
    let text = this(vm, call)?;
    let size = vm.chars(text).len();
    Ok(match place(vm, call.at(0), size)? {
        Some(at) => vm.part(text, at, at + 1),
        None => vm.empty,
    })
}
fn char_code_at(vm: &mut Vm, call: &Call) -> Res<Value> {
    let text = this(vm, call)?;
    let codes = vm.chars(text);
    Ok(match place(vm, call.at(0), codes.len())? {
        Some(at) => Value::int(codes.at(at) as i32),
        None => vm.number(f64::NAN),
    })
}
fn code_point_at(vm: &mut Vm, call: &Call) -> Res<Value> {
    let text = this(vm, call)?;
    let codes = vm.chars(text);
    Ok(match place(vm, call.at(0), codes.len())? {
        Some(at) => Value::int(codes.point(at).0 as i32),
        None => Value::UNDEF,
    })
}
fn at(vm: &mut Vm, call: &Call) -> Res<Value> {
    let text = this(vm, call)?;
    let size = vm.chars(text).len();
    let at = vm.to_integer(call.at(0))?;
    let at = if at < 0.0 { size as f64 + at } else { at };
    Ok(if at < 0.0 || at >= size as f64 { Value::UNDEF } else { vm.part(text, at as usize, at as usize + 1) })
}
fn index_of(vm: &mut Vm, call: &Call) -> Res<Value> {
    let text = this(vm, call)?;
    let what = flat_string(vm, call.at(0))?;
    let codes = vm.chars(text);
    let from = (vm.to_integer(call.at(1))?.max(0.0) as usize).min(codes.len());
    let what = vm.chars(what);
    Ok(Value::int(codes.find(&what, from).map_or(-1, |at| at as i32)))
}
fn last_index_of(vm: &mut Vm, call: &Call) -> Res<Value> {
    let text = this(vm, call)?;
    let what = flat_string(vm, call.at(0))?;
    let from = vm.to_number(call.at(1))?;
    let from = if from.is_nan() { usize::MAX } else { from.max(0.0) as usize };
    let (codes, what) = (vm.chars(text), vm.chars(what));
    Ok(Value::int(codes.find_last(&what, from).map_or(-1, |at| at as i32)))
}
/// Подстрока для includes, startsWith, endsWith: регулярное выражение здесь — ошибка программиста.
fn not_pattern(vm: &mut Vm, value: Value) -> Res<Value> {
    if regexp::is_regexp(vm, value)? {
        return Err(vm.type_error("First argument must not be a regular expression"));
    }
    flat_string(vm, value)
}
fn includes(vm: &mut Vm, call: &Call) -> Res<Value> {
    let text = this(vm, call)?;
    let what = not_pattern(vm, call.at(0))?;
    let codes = vm.chars(text);
    let from = (vm.to_integer(call.at(1))?.max(0.0) as usize).min(codes.len());
    let what = vm.chars(what);
    Ok(Value::bool(codes.find(&what, from).is_some()))
}
fn starts_with(vm: &mut Vm, call: &Call) -> Res<Value> {
    let text = this(vm, call)?;
    let what = not_pattern(vm, call.at(0))?;
    let codes = vm.chars(text);
    let from = (vm.to_integer(call.at(1))?.max(0.0) as usize).min(codes.len());
    let what = vm.chars(what);
    Ok(Value::bool(from + what.len() <= codes.len() && codes.part(from, from + what.len()).same(&what)))
}
fn ends_with(vm: &mut Vm, call: &Call) -> Res<Value> {
    let text = this(vm, call)?;
    let what = not_pattern(vm, call.at(0))?;
    let codes = vm.chars(text);
    let end = if call.at(1) == Value::UNDEF { codes.len() } else { (vm.to_integer(call.at(1))?.max(0.0) as usize).min(codes.len()) };
    let what = vm.chars(what);
    Ok(Value::bool(what.len() <= end && codes.part(end - what.len(), end).same(&what)))
}
fn slice(vm: &mut Vm, call: &Call) -> Res<Value> {
    let text = this(vm, call)?;
    let size = vm.chars(text).len();
    let from = vm.to_place(call.at(0), size, 0)?;
    let to = vm.to_place(call.at(1), size, size)?;
    Ok(if from < to { vm.part(text, from, to) } else { vm.empty })
}
fn substring(vm: &mut Vm, call: &Call) -> Res<Value> {
    let text = this(vm, call)?;
    let size = vm.chars(text).len();
    let from = (vm.to_integer(call.at(0))?.max(0.0) as usize).min(size);
    let to = if call.at(1) == Value::UNDEF { size } else { (vm.to_integer(call.at(1))?.max(0.0) as usize).min(size) };
    Ok(vm.part(text, from.min(to), from.max(to)))
}
fn substr(vm: &mut Vm, call: &Call) -> Res<Value> {
    let text = this(vm, call)?;
    let size = vm.chars(text).len();
    let from = vm.to_place(call.at(0), size, 0)?;
    let count = if call.at(1) == Value::UNDEF { size } else { vm.to_integer(call.at(1))?.max(0.0) as usize };
    let to = from.saturating_add(count).min(size);
    Ok(vm.part(text, from, to))
}
/// Сменить величину букв. Одна буква может стать двумя: «ß» → «SS».
pub fn change_case(vm: &mut Vm, text: Value, up: bool) -> Value {
    let codes = vm.chars(text);
    if let Chars::Narrow(bytes) = codes
        && bytes.is_ascii()
    {
        let same = |byte: &u8| if up { !byte.is_ascii_lowercase() } else { !byte.is_ascii_uppercase() };
        if bytes.iter().all(same) {
            return text;
        }
        let bytes = if up { bytes.to_ascii_uppercase() } else { bytes.to_ascii_lowercase() };
        return vm.chars_value(Chars::Narrow(&bytes));
    }
    let mut result = Text::new();
    let mut index = 0;
    while index < codes.len() {
        let (point, step) = codes.point(index);
        match char::from_u32(point) {
            // Сигма в конце слова пишется иначе.
            Some('Σ') if !up => {
                let letter = |at: Option<usize>| at.filter(|at| *at < codes.len()).and_then(|at| char::from_u32(codes.at(at) as u32)).is_some_and(char::is_alphabetic);
                result.push(if letter(index.checked_sub(1)) && !letter(Some(index + 1)) { 0x3C2 } else { 0x3C3 });
            }
            Some(letter) if up => letter.to_uppercase().for_each(|letter| result.push_point(letter as u32)),
            Some(letter) => letter.to_lowercase().for_each(|letter| result.push_point(letter as u32)),
            None => result.push(point as u16),
        }
        index += step;
    }
    vm.chars_value(result.chars())
}
fn to_upper(vm: &mut Vm, call: &Call) -> Res<Value> {
    let text = this(vm, call)?;
    Ok(change_case(vm, text, true))
}
fn to_lower(vm: &mut Vm, call: &Call) -> Res<Value> {
    let text = this(vm, call)?;
    Ok(change_case(vm, text, false))
}
fn trimmed(vm: &mut Vm, call: &Call, start: bool, end: bool) -> Res<Value> {
    let text = this(vm, call)?;
    let (from, to) = trim(vm.chars(text), start, end);
    Ok(vm.part(text, from, to))
}
fn trim_both(vm: &mut Vm, call: &Call) -> Res<Value> {
    trimmed(vm, call, true, true)
}
fn trim_start(vm: &mut Vm, call: &Call) -> Res<Value> {
    trimmed(vm, call, true, false)
}
fn trim_end(vm: &mut Vm, call: &Call) -> Res<Value> {
    trimmed(vm, call, false, true)
}
fn pad(vm: &mut Vm, call: &Call, start: bool) -> Res<Value> {
    let text = this(vm, call)?;
    let want = vm.to_length(call.at(0))?;
    let filler = if call.at(1) == Value::UNDEF { vm.name(" ") } else { flat_string(vm, call.at(1))? };
    let (codes, filler) = (vm.chars(text), vm.chars(filler));
    if want <= codes.len() as f64 || filler.is_empty() {
        return Ok(text);
    }
    if want > crate::strings::LONGEST as f64 {
        return Err(vm.range_error("Invalid string length"));
    }
    let mut result = Text::new();
    if !start {
        result.push_chars(codes);
    }
    (0..want as usize - codes.len()).for_each(|index| result.push(filler.at(index % filler.len())));
    if start {
        result.push_chars(codes);
    }
    vm.built(result)
}
fn pad_start(vm: &mut Vm, call: &Call) -> Res<Value> {
    pad(vm, call, true)
}
fn pad_end(vm: &mut Vm, call: &Call) -> Res<Value> {
    pad(vm, call, false)
}
fn repeat(vm: &mut Vm, call: &Call) -> Res<Value> {
    let text = this(vm, call)?;
    let count = vm.to_integer(call.at(0))?;
    let codes = vm.chars(text);
    if count < 0.0 || count.is_infinite() {
        let what = vm.about(call.at(0));
        return Err(vm.range_error(&alloc::format!("Invalid count value: {what}")));
    }
    if count * codes.len() as f64 > crate::strings::LONGEST as f64 {
        return Err(vm.range_error("Invalid string length"));
    }
    let mut result = Text::new();
    if !codes.is_empty() {
        (0..count as usize).for_each(|_| result.push_chars(codes));
    }
    vm.built(result)
}
fn concat(vm: &mut Vm, call: &Call) -> Res<Value> {
    let mut text = this(vm, call)?;
    for value in call.args() {
        let more = vm.to_string(*value)?;
        text = vm.join(text, more)?;
    }
    Ok(text)
}
/// Если у образца есть нужный метод (он есть у регулярного выражения) — работу делает образец.
fn by_pattern(vm: &mut Vm, call: &Call, symbol: Value, args: &[Value]) -> Res<Option<Value>> {
    let pattern = call.at(0);
    if !pattern.is_object() {
        return Ok(None);
    }
    if call.this.is_nullish() {
        return Err(vm.type_error("String method called on null or undefined"));
    }
    let method = vm.get(pattern, symbol)?;
    if method.is_nullish() { Ok(None) } else { vm.call(method, pattern, args).map(Some) }
}
fn split(vm: &mut Vm, call: &Call) -> Res<Value> {
    if let Some(result) = by_pattern(vm, call, vm.sym.split, &[call.this, call.at(1)])? {
        return Ok(result);
    }
    let text = this(vm, call)?;
    let limit = if call.at(1) == Value::UNDEF { u32::MAX } else { crate::convert::to_int32(vm.to_number(call.at(1))?) as u32 };
    let comma = if call.at(0) == Value::UNDEF { Value::UNDEF } else { flat_string(vm, call.at(0))? };
    let result = vm.new_array();
    if limit == 0 {
        return Ok(result);
    }
    if comma == Value::UNDEF {
        vm.push(result, text);
        return Ok(result);
    }
    let (codes, comma) = (vm.chars(text), vm.chars(comma));
    if comma.is_empty() {
        let size = codes.len().min(limit as usize);
        vm.reserve(result.0, size as u32)?;
        for index in 0..size {
            let letter = vm.part(text, index, index + 1);
            vm.push(result, letter);
        }
        return Ok(result);
    }
    let mut from = 0;
    while let Some(at) = codes.find(&comma, from) {
        let part = vm.part(text, from, at);
        vm.push(result, part);
        if data(result.0, 0) >= limit {
            return Ok(result);
        }
        from = at + comma.len();
    }
    let part = vm.part(text, from, codes.len());
    vm.push(result, part);
    Ok(result)
}
/// Подставить в образец замены найденное: `$1`, `$&`, `$<имя>`.
pub fn expand(vm: &mut Vm, to: &mut Text, template: Chars, subject: Chars, from: usize, size: usize, captures: &[Value], groups: Value) -> Res<()> {
    let mut at = 0;
    while at < template.len() {
        let code = template.at(at);
        if code != b'$' as u16 || at + 1 >= template.len() {
            to.push(code);
            at += 1;
            continue;
        }
        let next = template.at(at + 1);
        at += 2;
        match next as u8 as char {
            _ if next > 127 => {
                to.push(code);
                to.push(next);
            }
            '$' => to.push(code),
            '&' => to.push_chars(subject.part(from, from + size)),
            '`' => to.push_chars(subject.part(0, from)),
            '\'' => to.push_chars(subject.part((from + size).min(subject.len()), subject.len())),
            '0'..='9' => {
                let mut number = next as usize - 48;
                if at < template.len() && (48..58).contains(&template.at(at)) {
                    let long = number * 10 + template.at(at) as usize - 48;
                    if long > 0 && long <= captures.len() {
                        number = long;
                        at += 1;
                    }
                }
                if number == 0 || number > captures.len() {
                    to.push(code);
                    to.push(next);
                    if number > 9 {
                        to.push(template.at(at - 1));
                    }
                } else if captures[number - 1] != Value::UNDEF {
                    let text = vm.to_string(captures[number - 1])?;
                    let codes = vm.chars(text);
                    to.push_chars(codes);
                }
            }
            '<' if groups != Value::UNDEF && template.find(&Chars::Narrow(b">"), at).is_some() => {
                let end = template.find(&Chars::Narrow(b">"), at).unwrap_or(at);
                let name = vm.atom_of(template.part(at, end));
                let value = vm.get(groups, name)?;
                if value != Value::UNDEF {
                    let text = vm.to_string(value)?;
                    let codes = vm.chars(text);
                    to.push_chars(codes);
                }
                at = end + 1;
            }
            _ => {
                to.push(code);
                to.push(next);
            }
        }
    }
    Ok(())
}
fn replace_text(vm: &mut Vm, call: &Call, all: bool) -> Res<Value> {
    let text = this(vm, call)?;
    let what = flat_string(vm, call.at(0))?;
    let by = call.at(1);
    let function = vm.is_callable(by);
    let by = if function { by } else { flat_string(vm, by)? };
    let (codes, want) = (vm.chars(text), vm.chars(what));
    let mut result = Text::new();
    let (mut done, mut from) = (0, 0);
    while let Some(at) = codes.find(&want, from) {
        result.push_chars(codes.part(done, at));
        if function {
            let answer = vm.call(by, Value::UNDEF, &[what, Value::int(at as i32), text])?;
            let answer = vm.to_string(answer)?;
            let answer = vm.chars(answer);
            result.push_chars(answer);
        } else {
            let template = vm.chars(by);
            expand(vm, &mut result, template, codes, at, want.len(), &[], Value::UNDEF)?;
        }
        done = at + want.len();
        from = done.max(at + 1);
        if !all {
            break;
        }
    }
    if done == 0 && result.is_empty() && from == 0 {
        return Ok(text);
    }
    result.push_chars(codes.part(done, codes.len()));
    vm.built(result)
}
fn replace(vm: &mut Vm, call: &Call) -> Res<Value> {
    match by_pattern(vm, call, vm.sym.replace, &[call.this, call.at(1)])? {
        Some(result) => Ok(result),
        None => replace_text(vm, call, false),
    }
}
/// `replaceAll` и `matchAll` требуют у регулярного выражения признака `g`.
fn need_global(vm: &mut Vm, pattern: Value, name: &str) -> Res<()> {
    if regexp::is_regexp(vm, pattern)? {
        let flags = vm.get_n(pattern, N::flags)?;
        if !vm.string_of(flags)?.contains('g') {
            return Err(vm.type_error(&alloc::format!("{name} must be called with a global RegExp")));
        }
    }
    Ok(())
}
fn replace_all(vm: &mut Vm, call: &Call) -> Res<Value> {
    need_global(vm, call.at(0), "replaceAll")?;
    match by_pattern(vm, call, vm.sym.replace, &[call.this, call.at(1)])? {
        Some(result) => Ok(result),
        None => replace_text(vm, call, true),
    }
}
fn with_regexp(vm: &mut Vm, call: &Call, flags: &str, symbol: Value) -> Res<Value> {
    let text = this(vm, call)?;
    let source = if call.at(0) == Value::UNDEF { vm.empty } else { flat_string(vm, call.at(0))? };
    let flags = vm.name(flags);
    let pattern = vm.new_regexp(source, flags)?;
    let method = vm.get(pattern, symbol)?;
    vm.call(method, pattern, &[text])
}
fn match_it(vm: &mut Vm, call: &Call) -> Res<Value> {
    match by_pattern(vm, call, vm.sym.match_, &[call.this])? {
        Some(result) => Ok(result),
        None => with_regexp(vm, call, "", vm.sym.match_),
    }
}
fn match_all(vm: &mut Vm, call: &Call) -> Res<Value> {
    need_global(vm, call.at(0), "matchAll")?;
    match by_pattern(vm, call, vm.sym.match_all, &[call.this])? {
        Some(result) => Ok(result),
        None => with_regexp(vm, call, "g", vm.sym.match_all),
    }
}
fn search(vm: &mut Vm, call: &Call) -> Res<Value> {
    match by_pattern(vm, call, vm.sym.search, &[call.this])? {
        Some(result) => Ok(result),
        None => with_regexp(vm, call, "", vm.sym.search),
    }
}
fn locale_compare(vm: &mut Vm, call: &Call) -> Res<Value> {
    let a = this(vm, call)?;
    let b = flat_string(vm, call.at(0))?;
    let rules = intl::Compare::read(vm, call.at(2))?;
    let (a, b) = (vm.chars(a), vm.chars(b));
    Ok(Value::int(rules.compare(a, b)))
}
/// Привести составные буквы к одному виду: «й» — это либо один знак, либо «и» и значок над ней.
fn normalize(vm: &mut Vm, call: &Call) -> Res<Value> {
    let text = this(vm, call)?;
    let form = if call.at(0) == Value::UNDEF { "NFC".into() } else { vm.string_of(call.at(0))? };
    if !matches!(form.as_str(), "NFC" | "NFD" | "NFKC" | "NFKD") {
        return Err(vm.range_error("The normalization form should be one of NFC, NFD, NFKC, NFKD"));
    }
    let codes = vm.chars(text);
    if matches!(codes, Chars::Narrow(bytes) if bytes.is_ascii()) {
        return Ok(text);
    }
    let mut points: Vec<u32> = Vec::with_capacity(codes.len() + 8);
    let mut index = 0;
    while index < codes.len() {
        let (point, step) = codes.point(index);
        intl::decompose(point, &mut points);
        index += step;
    }
    let mut result = Text::new();
    if form.ends_with('D') {
        points.iter().for_each(|point| result.push_point(*point));
        return vm.built(result);
    }
    let mut whole: Vec<u32> = Vec::with_capacity(points.len());
    for point in points {
        match whole.last().and_then(|last| intl::compose(*last, point)) {
            Some(both) => {
                whole.pop();
                whole.push(both);
            }
            None => whole.push(point),
        }
    }
    whole.iter().for_each(|point| result.push_point(*point));
    vm.built(result)
}
fn iterate(vm: &mut Vm, call: &Call) -> Res<Value> {
    let text = this(vm, call)?;
    Ok(iter::over_string(vm, text))
}
fn is_well_formed(vm: &mut Vm, call: &Call) -> Res<Value> {
    let text = this(vm, call)?;
    let codes = vm.chars(text);
    Ok(Value::bool(whole_pairs(codes, |_| {})))
}
fn to_well_formed(vm: &mut Vm, call: &Call) -> Res<Value> {
    let text = this(vm, call)?;
    let mut result = Text::new();
    let codes = vm.chars(text);
    whole_pairs(codes, |point| result.push_point(point));
    vm.built(result)
}
fn whole_pairs(codes: Chars, mut each: impl FnMut(u32)) -> bool {
    let (mut index, mut good) = (0, true);
    while index < codes.len() {
        let (point, step) = codes.point(index);
        let lone = (0xD800..0xE000).contains(&point);
        good &= !lone;
        each(if lone { 0xFFFD } else { point });
        index += step;
    }
    good
}
#[rustfmt::skip]
pub fn setup(vm: &mut Vm) {
    let proto = Value(vm.new_class(class::WRAPPER, vm.p.object));
    set_data(proto.0, 0, vm.empty.0);
    vm.make_unique(proto.0);
    vm.p.string = proto;
    vm.class("String", 1, new, proto, &[
        ("toString", 0, value_of), ("valueOf", 0, value_of), ("charAt", 1, char_at), ("charCodeAt", 1, char_code_at),
        ("codePointAt", 1, code_point_at), ("at", 1, at), ("indexOf", 1, index_of), ("lastIndexOf", 1, last_index_of), ("includes", 1, includes),
        ("startsWith", 1, starts_with), ("endsWith", 1, ends_with), ("slice", 2, slice), ("substring", 2, substring), ("substr", 2, substr),
        ("toUpperCase", 0, to_upper), ("toLowerCase", 0, to_lower), ("toLocaleUpperCase", 0, to_upper), ("toLocaleLowerCase", 0, to_lower),
        ("trim", 0, trim_both), ("trimStart", 0, trim_start), ("trimEnd", 0, trim_end), ("trimLeft", 0, trim_start), ("trimRight", 0, trim_end),
        ("padStart", 1, pad_start), ("padEnd", 1, pad_end), ("repeat", 1, repeat), ("concat", 1, concat), ("split", 2, split),
        ("replace", 2, replace), ("replaceAll", 2, replace_all), ("match", 1, match_it), ("matchAll", 1, match_all), ("search", 1, search),
        ("localeCompare", 1, locale_compare), ("normalize", 0, normalize), ("isWellFormed", 0, is_well_formed), ("toWellFormed", 0, to_well_formed),
        ("@@iterator", 0, iterate),
    ], &[("fromCharCode", 1, from_codes), ("fromCodePoint", 1, from_points), ("raw", 1, raw)]);
}
