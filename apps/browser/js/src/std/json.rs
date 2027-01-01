//! JSON.
use super::*;
use crate::strings::{Chars, Text};
use alloc::{format, vec::Vec};

struct Reader<'a> {
    codes: Chars<'a>,
    at: usize,
}
impl Reader<'_> {
    fn peek(&self) -> u16 {
        if self.at < self.codes.len() { self.codes.at(self.at) } else { 0 }
    }
    fn space(&mut self) {
        while matches!(self.peek(), 9 | 10 | 13 | 32) {
            self.at += 1;
        }
    }
    #[cold]
    fn fail<T>(&self, vm: &mut Vm) -> Res<T> {
        let text = if self.at >= self.codes.len() {
            "Unexpected end of JSON input".into()
        } else {
            format!("Unexpected token '{}' at position {} of JSON", self.codes.part(self.at, self.at + 1).text(), self.at)
        };
        Err(vm.syntax_error(&text))
    }
    fn value(&mut self, vm: &mut Vm) -> Res<Value> {
        self.space();
        let code = self.peek();
        match code as u8 {
            _ if code > 127 => self.fail(vm),
            b'"' => {
                let (from, to, text) = self.string(vm)?;
                Ok(match text {
                    Some(text) => vm.built(text)?,
                    None => vm.chars_value(self.codes.part(from, to)),
                })
            }
            b'{' => {
                self.at += 1;
                vm.deep()?;
                let object = vm.new_object();
                if self.close(b'}') {
                    return Ok(object);
                }
                loop {
                    self.space();
                    if self.peek() != b'"' as u16 {
                        return self.fail(vm);
                    }
                    let (from, to, text) = self.string(vm)?;
                    let codes = text.as_ref().map_or(self.codes.part(from, to), |text| text.chars());
                    let key = match codes.index() {
                        Some(index) if index <= INT_MAX as u32 => Value::int(index as i32),
                        _ => vm.atom_of(codes),
                    };
                    self.space();
                    if self.peek() != b':' as u16 {
                        return self.fail(vm);
                    }
                    self.at += 1;
                    let value = self.value(vm)?;
                    vm.put(object, key, value, ALL);
                    if !self.more(vm, b'}')? {
                        return Ok(object);
                    }
                }
            }
            b'[' => {
                self.at += 1;
                vm.deep()?;
                let array = vm.new_array();
                if self.close(b']') {
                    return Ok(array);
                }
                loop {
                    let value = self.value(vm)?;
                    vm.push(array, value);
                    if !self.more(vm, b']')? {
                        return Ok(array);
                    }
                }
            }
            b't' => self.word(vm, b"true", Value::TRUE),
            b'f' => self.word(vm, b"false", Value::FALSE),
            b'n' => self.word(vm, b"null", Value::NULL),
            _ => self.number(vm),
        }
    }
    fn close(&mut self, with: u8) -> bool {
        self.space();
        let yes = self.peek() == with as u16;
        self.at += yes as usize;
        yes
    }
    /// После элемента: запятая — будет ещё, скобка — конец.
    fn more(&mut self, vm: &mut Vm, end: u8) -> Res<bool> {
        if self.close(end) {
            return Ok(false);
        }
        if self.peek() != b',' as u16 {
            return self.fail(vm);
        }
        self.at += 1;
        Ok(true)
    }
    fn word(&mut self, vm: &mut Vm, word: &[u8], value: Value) -> Res<Value> {
        for letter in word {
            if self.peek() != *letter as u16 {
                return self.fail(vm);
            }
            self.at += 1;
        }
        Ok(value)
    }
    fn digits(&mut self) -> usize {
        let from = self.at;
        while (48..58).contains(&self.peek()) {
            self.at += 1;
        }
        self.at - from
    }
    fn number(&mut self, vm: &mut Vm) -> Res<Value> {
        let start = self.at;
        self.at += (self.peek() == b'-' as u16) as usize;
        let first = self.peek();
        let count = self.digits();
        if count == 0 || count > 1 && first == 48 {
            self.at -= count.saturating_sub(1);
            return self.fail(vm);
        }
        if self.peek() != b'.' as u16 && self.peek() | 32 != b'e' as u16 && count < 9 && start + count == self.at {
            return Ok(Value::int(self.codes.part(start, self.at).iter().fold(0, |number, code| number * 10 + code as i32 - 48)));
        }
        if self.peek() == b'.' as u16 {
            self.at += 1;
            if self.digits() == 0 {
                return self.fail(vm);
            }
        }
        if self.peek() | 32 == b'e' as u16 {
            self.at += 1;
            self.at += matches!(self.peek(), 43 | 45) as usize;
            if self.digits() == 0 {
                return self.fail(vm);
            }
        }
        Ok(vm.number(crate::convert::parse_number(self.codes.part(start, self.at))))
    }
    /// Строка: место между кавычками или, если внутри были `\n` и подобные, готовый текст.
    fn string(&mut self, vm: &mut Vm) -> Res<(usize, usize, Option<Text>)> {
        self.at += 1;
        let start = self.at;
        let mut text: Option<Text> = None;
        loop {
            if self.at >= self.codes.len() {
                return self.fail(vm);
            }
            let code = self.codes.at(self.at);
            if code == b'"' as u16 {
                self.at += 1;
                return Ok((start, self.at - 1, text));
            }
            if code < 32 {
                return self.fail(vm);
            }
            if code != b'\\' as u16 {
                if let Some(text) = &mut text {
                    text.push(code);
                }
                self.at += 1;
                continue;
            }
            if text.is_none() {
                let mut before = Text::new();
                before.push_chars(self.codes.part(start, self.at));
                text = Some(before);
            }
            self.at += 1;
            let sign = self.peek();
            let code = match sign as u8 {
                _ if sign > 127 => return self.fail(vm),
                b'n' => 10,
                b't' => 9,
                b'r' => 13,
                b'b' => 8,
                b'f' => 12,
                b'"' | b'\\' | b'/' => sign,
                b'u' => {
                    let mut code = 0;
                    for _ in 0..4 {
                        self.at += 1;
                        let Some(digit) = char::from_u32(self.peek() as u32).and_then(|sign| sign.to_digit(16)) else { return self.fail(vm) };
                        code = code * 16 + digit as u16;
                    }
                    code
                }
                _ => return self.fail(vm),
            };
            if let Some(text) = &mut text {
                text.push(code);
            }
            self.at += 1;
        }
    }
}
pub fn parse_text(vm: &mut Vm, text: Value) -> Res<Value> {
    let mut reader = Reader { codes: vm.chars(text), at: 0 };
    let value = reader.value(vm)?;
    reader.space();
    if reader.at < reader.codes.len() { reader.fail(vm) } else { Ok(value) }
}
fn parse(vm: &mut Vm, call: &Call) -> Res<Value> {
    let text = vm.to_string(call.at(0))?;
    let value = parse_text(vm, text)?;
    if !vm.is_callable(call.at(1)) {
        return Ok(value);
    }
    let holder = vm.new_object();
    let empty = vm.empty;
    vm.put(holder, empty, value, ALL);
    revive(vm, holder, empty, call.at(1))
}
fn revive(vm: &mut Vm, holder: Value, key: Value, function: Value) -> Res<Value> {
    vm.deep()?;
    let value = vm.get(holder, key)?;
    if value.is_object() {
        for inner in vm.own_keys(value)? {
            if inner.is_symbol() || vm.get_own(value, inner)?.is_none_or(|own| own.flags & E == 0) {
                continue;
            }
            let fresh = revive(vm, value, inner, function)?;
            if fresh == Value::UNDEF { vm.delete(value, inner)? } else { vm.define(value, inner, crate::Desc::data(fresh, ALL))? };
        }
    }
    let name = vm.key_string(key);
    vm.call(function, holder, &[name, value])
}

struct Writer {
    text: Text,
    /// Функция, которая меняет значения.
    change: Value,
    /// Только эти свойства.
    only: Option<Vec<Value>>,
    indent: Text,
    step: Text,
    open: Vec<Value>,
}
pub fn quote(text: &mut Text, codes: Chars) {
    text.push(b'"' as u16);
    let size = codes.len();
    let mut from = 0;
    for at in 0..size {
        let code = codes.at(at);
        // Половина пары без второй половины.
        let lone = code & 0xF800 == 0xD800 && {
            let next = if at + 1 < size { codes.at(at + 1) } else { 0 };
            let before = if at > 0 { codes.at(at - 1) } else { 0 };
            if code & 0x400 == 0 { next & 0xFC00 != 0xDC00 } else { before & 0xFC00 != 0xD800 }
        };
        if code >= 32 && code != b'"' as u16 && code != b'\\' as u16 && !lone {
            continue;
        }
        text.push_chars(codes.part(from, at));
        from = at + 1;
        match code {
            8 => text.push_str("\\b"),
            9 => text.push_str("\\t"),
            10 => text.push_str("\\n"),
            12 => text.push_str("\\f"),
            13 => text.push_str("\\r"),
            34 => text.push_str("\\\""),
            92 => text.push_str("\\\\"),
            _ => text.push_str(&format!("\\u{code:04x}")),
        }
    }
    text.push_chars(codes.part(from, size));
    text.push(b'"' as u16);
}
impl Writer {
    /// Дописать значение. `false` — такого в JSON нет: функция, undefined.
    fn value(&mut self, vm: &mut Vm, holder: Value, key: Value, value: Value) -> Res<bool> {
        let mut value = value;
        if value.is_object() || value.is_bigint() {
            let method = vm.get_n(value, N::to_json)?;
            if vm.is_callable(method) {
                let name = vm.key_string(key);
                value = vm.call(method, value, &[name])?;
            }
        }
        if self.change != Value::UNDEF {
            let mut holder = holder;
            if holder == Value::UNDEF {
                holder = vm.new_object();
                vm.put(holder, key, value, ALL);
            }
            let name = vm.key_string(key);
            value = vm.call(self.change, holder, &[name, value])?;
        }
        if value.is_class(class::WRAPPER) {
            let inner = Value(data(value.0, 0));
            value = if inner.is_string() {
                vm.to_string(value)?
            } else if inner.is_number() {
                let number = vm.to_number(value)?;
                vm.number(number)
            } else {
                inner
            };
        }
        if value.is_int() {
            let text = vm.number_string(value);
            let codes = vm.chars(text);
            self.text.push_chars(codes);
            return Ok(true);
        }
        match value.kind() {
            kind::STRING | kind::ROPE => {
                let codes = vm.chars(value);
                quote(&mut self.text, codes);
            }
            kind::DOUBLE => {
                let number = Vm::double(value);
                self.text.push_str(&if number.is_finite() { crate::convert::number_text(number) } else { "null".into() });
            }
            kind::BIGINT => return Err(vm.type_error("Do not know how to serialize a BigInt")),
            kind::OBJECT if !vm.is_callable(value) => self.object(vm, value)?,
            _ => match value {
                Value::NULL => self.text.push_str("null"),
                Value::TRUE => self.text.push_str("true"),
                Value::FALSE => self.text.push_str("false"),
                _ => return Ok(false),
            },
        }
        Ok(true)
    }
    fn line(&mut self) {
        if !self.step.is_empty() {
            self.text.push(10);
            self.text.push_chars(self.indent.chars());
        }
    }
    fn object(&mut self, vm: &mut Vm, object: Value) -> Res<()> {
        vm.deep()?;
        if self.open.contains(&object) {
            return Err(vm.type_error("Converting circular structure to JSON"));
        }
        self.open.push(object);
        let before = self.indent.len();
        self.indent.push_chars(self.step.chars());
        let array = array::is_array(object);
        self.text.push(if array { b'[' } else { b'{' } as u16);
        let mut any = false;
        if array {
            for index in 0..array::size_of_list(vm, object)? {
                if any {
                    self.text.push(b',' as u16);
                }
                any = true;
                self.line();
                let value = array::item(vm, object, index)?;
                let key = array::index_key(vm, index);
                if !self.value(vm, object, key, value)? {
                    self.text.push_str("null");
                }
            }
        } else {
            let keys = match &self.only {
                Some(keys) => keys.clone(),
                None => vm.own_keys(object)?,
            };
            for key in keys {
                if key.is_symbol() || self.only.is_none() && vm.get_own(object, key)?.is_none_or(|own| own.flags & E == 0) {
                    continue;
                }
                let value = vm.get(object, key)?;
                // Подойдёт ли значение, станет известно позже: если нет, написанное убираем.
                let mark = self.text.len();
                if any {
                    self.text.push(b',' as u16);
                }
                self.line();
                let name = vm.key_string(key);
                let codes = vm.chars(name);
                quote(&mut self.text, codes);
                self.text.push(b':' as u16);
                if !self.step.is_empty() {
                    self.text.push(32);
                }
                if self.value(vm, object, key, value)? { any = true } else { self.text.cut(mark) }
            }
        }
        self.indent.cut(before);
        if any {
            self.line();
        }
        self.text.push(if array { b']' } else { b'}' } as u16);
        self.open.pop();
        Ok(())
    }
}
pub fn write(vm: &mut Vm, value: Value) -> Res<Value> {
    write_with(vm, value, Value::UNDEF, Value::UNDEF)
}
fn write_with(vm: &mut Vm, value: Value, change: Value, space: Value) -> Res<Value> {
    let mut writer = Writer { text: Text::new(), change: Value::UNDEF, only: None, indent: Text::new(), step: Text::new(), open: Vec::new() };
    if vm.is_callable(change) {
        writer.change = change;
    } else if array::is_array(change) {
        let mut keys = Vec::new();
        for index in 0..array::size_of_list(vm, change)? {
            let item = array::item(vm, change, index)?;
            if item.is_string() || item.is_number() || item.is_class(class::WRAPPER) {
                let key = vm.to_key(item)?;
                if !keys.contains(&key) {
                    vm.temps.push(key);
                    keys.push(key);
                }
            }
        }
        writer.only = Some(keys);
    }
    let space = if space.is_class(class::WRAPPER) { Value(data(space.0, 0)) } else { space };
    if space.is_number() {
        let count = vm.to_integer(space)?.clamp(0.0, 10.0) as usize;
        writer.step.push_str(&"          "[..count]);
    } else if space.is_string() {
        let codes = vm.chars(space);
        writer.step.push_chars(codes.part(0, codes.len().min(10)));
    }
    let empty = vm.empty;
    let some = writer.value(vm, Value::UNDEF, empty, value)?;
    Ok(if some { vm.built(writer.text)? } else { Value::UNDEF })
}
fn stringify(vm: &mut Vm, call: &Call) -> Res<Value> {
    write_with(vm, call.at(0), call.at(1), call.at(2))
}
pub fn setup(vm: &mut Vm) {
    let json = vm.new_object();
    vm.make_unique(json.0);
    vm.table(json, &[("parse", 2, parse), ("stringify", 3, stringify)]);
    vm.tag(json, "JSON");
    vm.hidden(vm.global, "JSON", json);
}
