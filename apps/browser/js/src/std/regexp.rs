//! Объект RegExp: то, чем регулярные выражения видны программе. Сам поиск — в `regex.rs`.
use super::*;
pub use crate::regex::Program;
use crate::{
    regex::NONE,
    strings::{Chars, Text, chars},
};
use alloc::{format, rc::Rc, string::String, vec::Vec};

impl Vm {
    /// Новый объект RegExp. Одинаковые выражения делят одну программу поиска.
    pub fn new_regexp(&mut self, source: Value, flags: Value) -> Res<Value> {
        let proto = self.p.regexp;
        self.regexp_with(source, flags, proto)
    }
    fn regexp_with(&mut self, source: Value, flags: Value, proto: Value) -> Res<Value> {
        let (codes, marks) = (self.chars(source), self.chars(flags));
        let (source, flags) = (self.atom_of(codes), self.atom_of(marks));
        let id = match self.regex_ids.get(&(source.0, flags.0)) {
            Some(id) => *id,
            None => {
                let program = match Program::new(chars(source.0), chars(flags.0)) {
                    Ok(program) => program,
                    Err(why) => {
                        let text = format!("Invalid regular expression: /{}/{}: {why}", chars(source.0).text(), chars(flags.0).text());
                        return Err(self.syntax_error(&text));
                    }
                };
                self.regexes.push(Rc::new(program));
                let id = self.regexes.len() as u32 - 1;
                self.regex_ids.insert((source.0, flags.0), id);
                id
            }
        };
        let object = self.new_class(class::REGEXP, proto);
        set_data(object, 0, id);
        set_data(object, 1, source.0);
        set_data(object, 2, flags.0);
        self.put_named(object, self.n(N::last_index), Value::int(0), W);
        Ok(Value(object))
    }
}
fn program(vm: &Vm, regexp: Value) -> Rc<Program> {
    vm.regexes[data(regexp.0, 0) as usize].clone()
}
pub fn is_regexp(vm: &mut Vm, value: Value) -> Res<bool> {
    if !value.is_object() {
        return Ok(false);
    }
    let own = vm.get(value, vm.sym.match_)?;
    Ok(if own == Value::UNDEF { value.is_class(class::REGEXP) } else { vm.truth(own) })
}
fn new(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (pattern, flags) = (call.at(0), call.at(1));
    let like = is_regexp(vm, pattern)?;
    if !call.is_new() && like && flags == Value::UNDEF && vm.get_n(pattern, N::constructor)? == call.callee {
        return Ok(pattern);
    }
    let (source, own) = if pattern.is_class(class::REGEXP) {
        (Value(data(pattern.0, 1)), Value(data(pattern.0, 2)))
    } else if like {
        (vm.get_n(pattern, N::source)?, vm.get_n(pattern, N::flags)?)
    } else {
        (pattern, Value::UNDEF)
    };
    let source = if source == Value::UNDEF { vm.empty } else { vm.to_string(source)? };
    let flags = if flags == Value::UNDEF { own } else { flags };
    let flags = if flags == Value::UNDEF { vm.empty } else { vm.to_string(flags)? };
    let proto = vm.proto_for(call, vm.p.regexp)?;
    vm.regexp_with(source, flags, proto)
}
fn last_index(vm: &mut Vm, regexp: Value) -> Res<usize> {
    let at = vm.get_n(regexp, N::last_index)?;
    Ok(if at.is_int() { at.as_int().max(0) as usize } else { vm.to_length(at)? as usize })
}
fn put_last_index(vm: &mut Vm, regexp: Value, at: usize) -> Res<()> {
    let (key, at) = (vm.n(N::last_index), Value::int(at as i32));
    if vm.set(regexp, key, at)? { Ok(()) } else { vm.refuse(regexp, key, true) }
}
/// Поиск по правилам `exec`: откуда начать, говорит `lastIndex`, и туда же записывается конец найденного.
fn raw(vm: &mut Vm, regexp: Value, text: Value) -> Res<Option<Vec<u32>>> {
    let program = program(vm, regexp);
    let codes = vm.chars(text);
    let keeps = program.flags.global || program.flags.sticky;
    let from = if keeps { last_index(vm, regexp)? } else { 0 };
    let found = if from > codes.len() { None } else { program.find(vm, codes, from)? };
    if keeps {
        let end = found.as_ref().map_or(0, |slots| slots[1] as usize);
        put_last_index(vm, regexp, end)?;
    }
    Ok(found)
}
fn piece(vm: &mut Vm, text: Value, slots: &[u32], group: usize) -> Value {
    let (from, to) = (slots[group * 2], slots[group * 2 + 1]);
    if from == NONE || to == NONE { Value::UNDEF } else { vm.part(text, from as usize, to as usize) }
}
/// Ответ `exec`: массив найденного со свойствами index, input и groups.
fn found_array(vm: &mut Vm, regexp: Value, text: Value, slots: &[u32]) -> Value {
    let program = program(vm, regexp);
    let result = vm.new_array();
    let _ = vm.reserve(result.0, program.groups as u32 + 1);
    for group in 0..=program.groups {
        let part = piece(vm, text, slots, group);
        vm.push(result, part);
    }
    vm.put(result, vm.n(N::index), Value::int(slots[0] as i32), ALL);
    vm.put(result, vm.n(N::input), text, ALL);
    let groups = named(vm, &program, |vm, group| Vm::element(result.0, group as u32).unwrap_or_else(|| vm.empty));
    vm.put(result, vm.n(N::groups), groups, ALL);
    if program.flags.indices {
        let pair = |vm: &mut Vm, group: usize| {
            if slots[group * 2] == NONE {
                return Value::UNDEF;
            }
            vm.array_of(&[Value::int(slots[group * 2] as i32), Value::int(slots[group * 2 + 1] as i32)])
        };
        let indices = vm.new_array();
        for group in 0..=program.groups {
            let one = pair(vm, group);
            vm.push(indices, one);
        }
        let groups = named(vm, &program, pair);
        vm.put(indices, vm.n(N::groups), groups, ALL);
        vm.put(result, vm.n(N::indices), indices, ALL);
    }
    result
}
/// Объект «имя группы → что она нашла».
fn named(vm: &mut Vm, program: &Program, value: impl Fn(&mut Vm, usize) -> Value) -> Value {
    if program.names.is_empty() {
        return Value::UNDEF;
    }
    let groups = vm.new_object_with(Value::NULL);
    for (name, group) in &program.names {
        let key = vm.name(name);
        let value = value(vm, *group as usize);
        // Одно имя может стоять в разных вариантах; важен тот, что сработал.
        if value != Value::UNDEF || vm.own(groups.0, key).is_none() {
            vm.put(groups, key, value, ALL);
        }
    }
    groups
}
/// `exec` не подменяли — можно обойтись без лишних объектов.
fn pristine(vm: &mut Vm, regexp: Value) -> Res<bool> {
    Ok(regexp.is_class(class::REGEXP) && vm.get_n(regexp, N::exec)? == vm.p.regexp_exec)
}
fn exec_any(vm: &mut Vm, regexp: Value, text: Value) -> Res<Value> {
    if pristine(vm, regexp)? {
        let found = raw(vm, regexp, text)?;
        return Ok(found.map_or(Value::NULL, |slots| found_array(vm, regexp, text, &slots)));
    }
    let result = vm.call_n(regexp, N::exec, &[text])?;
    if result.is_object() || result == Value::NULL { Ok(result) } else { Err(vm.type_error("object null is not a function")) }
}
fn text_of(vm: &mut Vm, value: Value) -> Res<Value> {
    let text = vm.to_string(value)?;
    Ok(Value(vm.flat(text)))
}
fn exec(vm: &mut Vm, call: &Call) -> Res<Value> {
    vm.need(call.this, class::REGEXP, "RegExp.prototype.exec")?;
    let text = text_of(vm, call.at(0))?;
    let found = raw(vm, call.this, text)?;
    Ok(found.map_or(Value::NULL, |slots| found_array(vm, call.this, text, &slots)))
}
fn test(vm: &mut Vm, call: &Call) -> Res<Value> {
    let text = text_of(vm, call.at(0))?;
    if pristine(vm, call.this)? {
        return Ok(Value::bool(raw(vm, call.this, text)?.is_some()));
    }
    Ok(Value::bool(exec_any(vm, call.this, text)? != Value::NULL))
}
/// Пустое совпадение: сдвинуться самим, иначе поиск встанет на месте.
fn skip_empty(vm: &mut Vm, regexp: Value, text: Value, unicode: bool) -> Res<()> {
    let at = last_index(vm, regexp)?;
    let codes = vm.chars(text);
    let step = if unicode && at < codes.len() { codes.point(at).1 } else { 1 };
    put_last_index(vm, regexp, at + step)
}
pub fn next_match(vm: &mut Vm, regexp: Value, text: Value) -> Res<Value> {
    let found = exec_any(vm, regexp, text)?;
    if found != Value::NULL {
        let whole = vm.get(found, Value::int(0))?;
        if vm.to_string(whole)? == vm.empty {
            let flags = vm.get_n(regexp, N::flags)?;
            let flags = vm.string_of(flags)?;
            skip_empty(vm, regexp, text, flags.contains(['u', 'v']))?;
        }
    }
    Ok(found)
}
fn flags_of(vm: &mut Vm, regexp: Value) -> Res<String> {
    if pristine(vm, regexp)? {
        return Ok(chars(data(regexp.0, 2)).text());
    }
    let flags = vm.get_n(regexp, N::flags)?;
    vm.string_of(flags)
}
fn match_it(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (regexp, text) = (call.this, text_of(vm, call.at(0))?);
    let flags = flags_of(vm, regexp)?;
    if !flags.contains('g') {
        return exec_any(vm, regexp, text);
    }
    put_last_index(vm, regexp, 0)?;
    let result = vm.new_array();
    let unicode = flags.contains(['u', 'v']);
    let quick = pristine(vm, regexp)?;
    loop {
        let part = if quick {
            let Some(slots) = raw(vm, regexp, text)? else { break };
            piece(vm, text, &slots, 0)
        } else {
            let found = exec_any(vm, regexp, text)?;
            if found == Value::NULL {
                break;
            }
            let part = vm.get(found, Value::int(0))?;
            vm.to_string(part)?
        };
        vm.push(result, part);
        if part == vm.empty {
            skip_empty(vm, regexp, text, unicode)?;
        }
    }
    Ok(if data(result.0, 0) == 0 { Value::NULL } else { result })
}
fn match_all(vm: &mut Vm, call: &Call) -> Res<Value> {
    vm.need(call.this, class::REGEXP, "RegExp.prototype[Symbol.matchAll]")?;
    let text = text_of(vm, call.at(0))?;
    let copy = vm.new_regexp(Value(data(call.this.0, 1)), Value(data(call.this.0, 2)))?;
    let at = last_index(vm, call.this)?;
    put_last_index(vm, copy, at)?;
    Ok(iter::make(vm, vm.p.regexp_iterator, copy, iter::MATCHES, text))
}
fn search(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (regexp, text) = (call.this, text_of(vm, call.at(0))?);
    if pristine(vm, regexp)? {
        let (program, codes) = (program(vm, regexp), vm.chars(text));
        let found = program.find(vm, codes, 0)?;
        return Ok(Value::int(found.map_or(-1, |slots| slots[0] as i32)));
    }
    let before = vm.get_n(regexp, N::last_index)?;
    put_last_index(vm, regexp, 0)?;
    let found = exec_any(vm, regexp, text)?;
    vm.set_n(regexp, N::last_index, before)?;
    if found == Value::NULL { Ok(Value::int(-1)) } else { vm.get_n(found, N::index) }
}
fn replace(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (regexp, text, by) = (call.this, text_of(vm, call.at(0))?, call.at(1));
    let function = vm.is_callable(by);
    let by = if function { by } else { text_of(vm, by)? };
    let flags = flags_of(vm, regexp)?;
    let (all, unicode) = (flags.contains('g'), flags.contains(['u', 'v']));
    if all {
        put_last_index(vm, regexp, 0)?;
    }
    let quick = pristine(vm, regexp)?;
    let codes = vm.chars(text);
    let mut result = Text::new();
    let mut done = 0;
    let mut any = false;
    let mark = vm.temps.len();
    // Чужой `exec` вправе менять что угодно, поэтому сначала собирают все совпадения, а заменяют потом. Со своим можно сразу.
    let mut waiting: Vec<Value> = Vec::new();
    loop {
        vm.temps.truncate(mark + waiting.len());
        let (from, captures, groups, whole) = if quick {
            let Some(slots) = raw(vm, regexp, text)? else { break };
            let program = program(vm, regexp);
            let whole = piece(vm, text, &slots, 0);
            if whole == vm.empty && all {
                skip_empty(vm, regexp, text, unicode)?;
            }
            // Заменять на простой текст можно, не вырезая найденного.
            let captures: Vec<Value> = (1..=program.groups).map(|group| piece(vm, text, &slots, group)).collect();
            vm.temps.extend_from_slice(&captures);
            let groups = named(vm, &program, |_, group| captures[group - 1]);
            (slots[0] as usize, captures, groups, whole)
        } else {
            let found = exec_any(vm, regexp, text)?;
            if found == Value::NULL {
                break;
            }
            waiting.push(found);
            vm.temps.push(found);
            let whole = vm.get(found, Value::int(0))?;
            if all && vm.to_string(whole)? == vm.empty {
                skip_empty(vm, regexp, text, unicode)?;
            }
            if all {
                continue;
            }
            break;
        };
        any = true;
        put_replaced(vm, &mut result, &mut done, codes, text, by, function, from, &captures, groups, whole)?;
        if !all {
            break;
        }
    }
    for found in waiting {
        any = true;
        let whole = vm.get(found, Value::int(0))?;
        let whole = text_of(vm, whole)?;
        let from = vm.get_n(found, N::index)?;
        let from = (vm.to_integer(from)?.max(0.0) as usize).min(codes.len());
        let mut captures = Vec::new();
        for group in 1..array::size_of_list(vm, found)? {
            let value = array::item(vm, found, group)?;
            let value = if value == Value::UNDEF { value } else { vm.to_string(value)? };
            vm.temps.push(value);
            captures.push(value);
        }
        let groups = vm.get_n(found, N::groups)?;
        put_replaced(vm, &mut result, &mut done, codes, text, by, function, from, &captures, groups, whole)?;
    }
    if !any {
        return Ok(text);
    }
    result.push_chars(codes.part(done, codes.len()));
    vm.built(result)
}
#[allow(clippy::too_many_arguments)]
fn put_replaced(
    vm: &mut Vm, result: &mut Text, done: &mut usize, codes: Chars, text: Value, by: Value, function: bool, from: usize, captures: &[Value], groups: Value,
    whole: Value,
) -> Res<()> {
    if from < *done {
        return Ok(());
    }
    result.push_chars(codes.part(*done, from));
    let size = vm.chars(whole).len();
    if function {
        let mut args = Vec::with_capacity(captures.len() + 4);
        args.push(whole);
        args.extend_from_slice(captures);
        args.push(Value::int(from as i32));
        args.push(text);
        if groups != Value::UNDEF {
            args.push(groups);
        }
        let answer = vm.call(by, Value::UNDEF, &args)?;
        let answer = vm.to_string(answer)?;
        let answer = vm.chars(answer);
        result.push_chars(answer);
    } else {
        let template = vm.chars(by);
        string::expand(vm, result, template, codes, from, size, captures, groups)?;
    }
    *done = from + size;
    Ok(())
}
fn split(vm: &mut Vm, call: &Call) -> Res<Value> {
    vm.need(call.this, class::REGEXP, "RegExp.prototype[Symbol.split]")?;
    let (program, text) = (program(vm, call.this), text_of(vm, call.at(0))?);
    let limit = if call.at(1) == Value::UNDEF { u32::MAX } else { crate::convert::to_int32(vm.to_number(call.at(1))?) as u32 };
    let result = vm.new_array();
    let codes = vm.chars(text);
    if limit == 0 {
        return Ok(result);
    }
    if codes.is_empty() {
        if program.find(vm, codes, 0)?.is_none() {
            vm.push(result, text);
        }
        return Ok(result);
    }
    let (mut done, mut from) = (0, 0);
    while from < codes.len() {
        let Some(slots) = program.find_loose(vm, codes, from)? else { break };
        let (start, end) = (slots[0] as usize, slots[1] as usize);
        if start >= codes.len() {
            break;
        }
        if end == done {
            // Пустое совпадение в начале куска ничего не делит.
            from = from.max(start) + 1;
            continue;
        }
        let part = vm.part(text, done, start);
        vm.push(result, part);
        if data(result.0, 0) >= limit {
            return Ok(result);
        }
        for group in 1..=program.groups {
            let part = piece(vm, text, &slots, group);
            vm.push(result, part);
            if data(result.0, 0) >= limit {
                return Ok(result);
            }
        }
        done = end;
        from = end;
    }
    let part = vm.part(text, done, codes.len());
    vm.push(result, part);
    Ok(result)
}
/// Исходный текст так, как его можно вставить между косыми чертами.
fn source(vm: &mut Vm, call: &Call) -> Res<Value> {
    if !call.this.is_class(class::REGEXP) {
        return if call.this == vm.p.regexp { Ok(vm.text("(?:)")) } else { Err(vm.type_error("RegExp.prototype.source getter called on non-RegExp object")) };
    }
    let codes = chars(data(call.this.0, 1));
    if codes.is_empty() {
        return Ok(vm.text("(?:)"));
    }
    let mut text = Text::new();
    let (mut class, mut escaped) = (false, false);
    for code in codes.iter() {
        match code {
            10 => text.push_str(if escaped { "n" } else { "\\n" }),
            13 => text.push_str(if escaped { "r" } else { "\\r" }),
            0x2F if !class && !escaped => text.push_str("\\/"),
            _ => text.push(code),
        }
        if !escaped {
            class = code == b'[' as u16 || class && code != b']' as u16;
        }
        escaped = !escaped && code == b'\\' as u16;
    }
    vm.built(text)
}
fn flags(vm: &mut Vm, call: &Call) -> Res<Value> {
    if !call.this.is_object() {
        return Err(vm.type_error("RegExp.prototype.flags getter called on non-object"));
    }
    let mut text = String::new();
    for (name, letter) in
        [("hasIndices", 'd'), ("global", 'g'), ("ignoreCase", 'i'), ("multiline", 'm'), ("dotAll", 's'), ("unicode", 'u'), ("unicodeSets", 'v'), ("sticky", 'y')]
    {
        let value = vm.get_text(call.this, name)?;
        if vm.truth(value) {
            text.push(letter);
        }
    }
    Ok(vm.text(&text))
}
fn flag(vm: &mut Vm, call: &Call, letter: u8) -> Res<Value> {
    if call.this.is_class(class::REGEXP) {
        return Ok(Value::bool(chars(data(call.this.0, 2)).iter().any(|code| code == letter as u16)));
    }
    if call.this == vm.p.regexp { Ok(Value::UNDEF) } else { Err(vm.type_error("RegExp flag getter called on non-RegExp object")) }
}
macro_rules! flag_getters {
    ($($name:ident $letter:literal)*) => { $(fn $name(vm: &mut Vm, call: &Call) -> Res<Value> { flag(vm, call, $letter) })* };
}
flag_getters! { get_d b'd' get_g b'g' get_i b'i' get_m b'm' get_s b's' get_u b'u' get_v b'v' get_y b'y' }
fn to_string(vm: &mut Vm, call: &Call) -> Res<Value> {
    let source = vm.get_n(call.this, N::source)?;
    let flags = vm.get_n(call.this, N::flags)?;
    let (source, flags) = (vm.string_of(source)?, vm.string_of(flags)?);
    Ok(vm.text(&format!("/{source}/{flags}")))
}
/// Старый способ поменять выражение на месте.
fn recompile(vm: &mut Vm, call: &Call) -> Res<Value> {
    vm.need(call.this, class::REGEXP, "RegExp.prototype.compile")?;
    let class = vm.global_class("RegExp");
    let fresh = vm.construct(class, &[call.at(0), call.at(1)], class)?;
    (0..3).for_each(|word| set_data(call.this.0, word, data(fresh.0, word)));
    put_last_index(vm, call.this, 0)?;
    Ok(call.this)
}
impl Vm {
    fn global_class(&mut self, name: &str) -> Value {
        let key = self.name(name);
        self.plain(self.global, key)
    }
}
#[rustfmt::skip]
pub fn setup(vm: &mut Vm) {
    let proto = vm.new_proto(vm.p.object);
    vm.p.regexp = proto;
    vm.class("RegExp", 2, new, proto, &[
        ("exec", 1, exec), ("test", 1, test), ("toString", 0, to_string), ("compile", 2, recompile), ("@@match", 1, match_it),
        ("@@matchAll", 1, match_all), ("@@replace", 2, replace), ("@@search", 1, search), ("@@split", 2, split), ("get source", 0, source),
        ("get flags", 0, flags), ("get hasIndices", 0, get_d), ("get global", 0, get_g), ("get ignoreCase", 0, get_i), ("get multiline", 0, get_m),
        ("get dotAll", 0, get_s), ("get unicode", 0, get_u), ("get unicodeSets", 0, get_v), ("get sticky", 0, get_y),
    ], &[("get @@species", 0, returns_this)]);
    vm.p.regexp_exec = vm.plain(proto, vm.n(N::exec));
}
