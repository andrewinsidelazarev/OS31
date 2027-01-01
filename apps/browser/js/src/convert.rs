//! Превращения значений: в число, в строку, в имя свойства — и сравнения.
use crate::{Res, Thrown, Vm, objects::*, strings::*, value::*};
use alloc::{format, string::String};

/// Запись числа, как её требует язык: самая короткая, из которой получится то же число.
pub fn number_text(number: f64) -> String {
    if number.is_nan() {
        return "NaN".into();
    }
    if number == 0.0 {
        return "0".into();
    }
    if number.is_infinite() {
        return if number > 0.0 { "Infinity".into() } else { "-Infinity".into() };
    }
    let sign = if number < 0.0 { "-" } else { "" };
    let text = format!("{:e}", if number < 0.0 { -number } else { number });
    let (digits, power) = text.split_once('e').unwrap_or((&text, "0"));
    let digits: String = digits.chars().filter(|digit| *digit != '.').collect();
    let point = power.parse::<i32>().unwrap_or(0) + 1;
    let size = digits.len() as i32;
    let zeros = |count: i32| "0".repeat(count.max(0) as usize);
    match point {
        _ if size <= point && point <= 21 => format!("{sign}{digits}{}", zeros(point - size)),
        1..=21 => format!("{sign}{}.{}", &digits[..point as usize], &digits[point as usize..]),
        -5..=0 => format!("{sign}0.{}{digits}", zeros(-point)),
        _ => {
            let rest = if size > 1 { format!(".{}", &digits[1..]) } else { String::new() };
            format!("{sign}{}{rest}e{}{}", &digits[..1], if point > 0 { "+" } else { "-" }, (point - 1).abs())
        }
    }
}
pub fn is_space(code: u16) -> bool {
    matches!(code, 9..=13 | 32 | 0xA0 | 0x1680 | 0x2000..=0x200A | 0x2028 | 0x2029 | 0x202F | 0x205F | 0x3000 | 0xFEFF)
}
pub fn trim(codes: Chars, start: bool, end: bool) -> (usize, usize) {
    let (mut from, mut to) = (0, codes.len());
    while start && from < to && is_space(codes.at(from)) {
        from += 1;
    }
    while end && to > from && is_space(codes.at(to - 1)) {
        to -= 1;
    }
    (from, to)
}
/// Число из текста целиком: `" 12 "` — 12, `"12px"` — NaN.
pub fn parse_number(codes: Chars) -> f64 {
    let (from, to) = trim(codes, true, true);
    let size = to - from;
    if size == 0 {
        return 0.0;
    }
    if size < 10 && codes.part(from, to).iter().all(|code| (48..58).contains(&code)) {
        return codes.part(from, to).iter().fold(0u32, |sum, code| sum * 10 + code as u32 - 48) as f64;
    }
    if size > 2 && codes.at(from) == 48 {
        let base = match codes.at(from + 1) | 32 {
            120 => 16,
            111 => 8,
            98 => 2,
            _ => 0,
        };
        if base != 0 {
            let mut sum = 0.0;
            for code in codes.part(from + 2, to).iter() {
                match char::from_u32(code as u32).and_then(|c| c.to_digit(base)) {
                    Some(digit) => sum = sum * base as f64 + digit as f64,
                    None => return f64::NAN,
                }
            }
            return sum;
        }
    }
    let text = codes.part(from, to).text();
    match text.as_str() {
        "Infinity" | "+Infinity" => f64::INFINITY,
        "-Infinity" => f64::NEG_INFINITY,
        _ if text.bytes().all(|byte| byte.is_ascii_digit() || matches!(byte, b'.' | b'e' | b'E' | b'+' | b'-')) => text.parse().unwrap_or(f64::NAN),
        _ => f64::NAN,
    }
}
/// Число как 32 бита со знаком: так его видят `|`, `&`, `<<`.
pub fn to_int32(number: f64) -> i32 {
    let quick = number as i32;
    if quick as f64 == number {
        return quick;
    }
    if !number.is_finite() {
        return 0;
    }
    // Старшие биты отбрасываются: нужен остаток от деления на 2³². Его видно прямо в записи числа.
    let bits = number.to_bits();
    let power = (bits >> 52 & 0x7FF) as i32 - 1075;
    let digits = bits & ((1 << 52) - 1) | 1 << 52;
    let whole = match power {
        32.. => 0,
        0..32 => (digits << power) as u32,
        -52..0 => (digits >> -power) as u32,
        _ => 0,
    };
    if number < 0.0 { whole.wrapping_neg() as i32 } else { whole as i32 }
}
#[derive(Clone, Copy, PartialEq)]
pub enum Hint {
    Any,
    Number,
    String,
}

impl Vm {
    // ───────── Числа ─────────

    #[inline]
    pub fn number(&mut self, number: f64) -> Value {
        let whole = number as i32;
        if whole as f64 == number && (INT_MIN..=INT_MAX).contains(&whole) && (whole != 0 || number.to_bits() == 0) {
            return Value::int(whole);
        }
        self.new_double(number)
    }
    pub fn uint(&mut self, number: u32) -> Value {
        if number <= INT_MAX as u32 { Value::int(number as i32) } else { self.new_double(number as f64) }
    }
    pub fn integer(&mut self, number: i32) -> Value {
        if (INT_MIN..=INT_MAX).contains(&number) { Value::int(number) } else { self.new_double(number as f64) }
    }
    #[inline(always)]
    pub fn double(value: Value) -> f64 {
        if value.is_int() { value.as_int() as f64 } else { f64::from_bits(rd(value.0 + 8) as u64 | (rd(value.0 + 12) as u64) << 32) }
    }
    pub fn number_text(&self, number: f64) -> String {
        number_text(number)
    }
    pub fn number_string(&mut self, value: Value) -> Value {
        if value.is_int() {
            let number = value.as_int();
            if (0..10).contains(&number) {
                return self.letters[48 + number as usize];
            }
            let (mut digits, mut at, mut left) = ([0u8; 12], 12, number.unsigned_abs());
            while left > 0 {
                at -= 1;
                digits[at] = 48 + (left % 10) as u8;
                left /= 10;
            }
            if number < 0 {
                at -= 1;
                digits[at] = b'-';
            }
            return self.chars_value(Chars::Narrow(&digits[at..]));
        }
        let text = number_text(Vm::double(value));
        self.text(&text)
    }
    pub fn to_number(&mut self, value: Value) -> Res<f64> {
        if value.is_int() {
            return Ok(value.as_int() as f64);
        }
        match value.kind() {
            kind::DOUBLE => Ok(Vm::double(value)),
            kind::STRING | kind::ROPE => Ok(parse_number(self.chars(value))),
            kind::SYMBOL => Err(self.type_error("Cannot convert a Symbol value to a number")),
            kind::BIGINT => Err(self.type_error("Cannot convert a BigInt value to a number")),
            kind::OBJECT => {
                let value = self.to_primitive(value, Hint::Number)?;
                self.to_number(value)
            }
            _ => Ok(match value {
                Value::NULL | Value::FALSE => 0.0,
                Value::TRUE => 1.0,
                _ => f64::NAN,
            }),
        }
    }
    /// Число или BigInt.
    pub fn to_numeric(&mut self, value: Value) -> Res<Value> {
        if value.is_number() || value.is_bigint() {
            return Ok(value);
        }
        let value = if value.is_object() { self.to_primitive(value, Hint::Number)? } else { value };
        if value.is_bigint() {
            return Ok(value);
        }
        let number = self.to_number(value)?;
        Ok(self.number(number))
    }
    /// Целое число: дробная часть отброшена, NaN — ноль.
    pub fn to_integer(&mut self, value: Value) -> Res<f64> {
        if value.is_int() {
            return Ok(value.as_int() as f64);
        }
        let number = self.to_number(value)?;
        Ok(if number.is_nan() { 0.0 } else { crate::float::trunc(number) + 0.0 })
    }
    pub fn to_i32(&mut self, value: Value) -> Res<i32> {
        if value.is_int() { Ok(value.as_int()) } else { Ok(to_int32(self.to_number(value)?)) }
    }
    /// Место в последовательности длиной `size`: отрицательное считается с конца. Не дали — `missing`.
    pub fn to_place(&mut self, value: Value, size: usize, missing: usize) -> Res<usize> {
        if value == Value::UNDEF {
            return Ok(missing);
        }
        let place = self.to_integer(value)?;
        Ok(if place < 0.0 { (size as f64 + place).max(0.0) as usize } else { place.min(size as f64) as usize })
    }
    pub fn to_length(&mut self, value: Value) -> Res<f64> {
        Ok(self.to_integer(value)?.clamp(0.0, 9007199254740991.0))
    }

    // ───────── Строки и имена ─────────

    pub fn to_string(&mut self, value: Value) -> Res<Value> {
        if value.is_int() {
            return Ok(self.number_string(value));
        }
        match value.kind() {
            kind::STRING | kind::ROPE => Ok(value),
            kind::DOUBLE => Ok(self.number_string(value)),
            kind::SYMBOL => Err(self.type_error("Cannot convert a Symbol value to a string")),
            kind::BIGINT => {
                let text = crate::std::bigint::text(value, 10);
                Ok(self.text(&text))
            }
            kind::OBJECT => {
                let value = self.to_primitive(value, Hint::String)?;
                self.to_string(value)
            }
            _ => Ok(match value {
                Value::NULL => self.name("null"),
                Value::TRUE => self.name("true"),
                Value::FALSE => self.name("false"),
                _ => self.n(N::undefined),
            }),
        }
    }
    /// Текст значения для Rust.
    pub fn string_of(&mut self, value: Value) -> Res<String> {
        let string = self.to_string(value)?;
        Ok(self.chars(string).text())
    }
    /// Имя свойства.
    #[inline]
    pub fn to_key(&mut self, value: Value) -> Res<Value> {
        if value.is_int() && value.as_int() >= 0 || value.is_symbol() {
            return Ok(value);
        }
        if value.is_string() {
            return Ok(self.string_key(value));
        }
        if value.is_object() {
            let value = self.to_primitive(value, Hint::String)?;
            return self.to_key(value);
        }
        let string = self.to_string(value)?;
        Ok(self.string_key(string))
    }
    pub fn truth(&self, value: Value) -> bool {
        if value.is_int() {
            return value.as_int() != 0;
        }
        match value.kind() {
            kind::STRING | kind::ROPE => rd(value.0 + 4) != 0,
            kind::DOUBLE => {
                let number = Vm::double(value);
                !(number == 0.0 || number.is_nan())
            }
            kind::BIGINT => crate::std::bigint::get(value) != 0,
            kind::FREE => value == Value::TRUE,
            _ => true,
        }
    }
    pub fn to_primitive(&mut self, value: Value, hint: Hint) -> Res<Value> {
        if !value.is_object() {
            return Ok(value);
        }
        let own = self.get(value, self.sym.to_primitive)?;
        if !own.is_nullish() {
            let word = match hint {
                Hint::Any => self.n(N::default),
                Hint::Number => self.name("number"),
                Hint::String => self.name("string"),
            };
            let result = self.call(own, value, &[word])?;
            return if result.is_object() { Err(self.type_error("Cannot convert object to primitive value")) } else { Ok(result) };
        }
        let order = if hint == Hint::String { [N::to_string, N::value_of] } else { [N::value_of, N::to_string] };
        for name in order {
            let method = self.get_n(value, name)?;
            if self.is_callable(method) {
                let result = self.call(method, value, &[])?;
                if !result.is_object() {
                    return Ok(result);
                }
            }
        }
        Err(self.type_error("Cannot convert object to primitive value"))
    }
    pub fn to_object(&mut self, value: Value) -> Res<Value> {
        if value.is_object() {
            return Ok(value);
        }
        let Some(proto) = self.primitive_proto(value) else { return Err(self.type_error("Cannot convert undefined or null to object")) };
        let object = self.new_class(class::WRAPPER, Value(proto));
        let value = if value.is_string() { Value(self.flat(value)) } else { value };
        set_data(object, 0, value.0);
        Ok(Value(object))
    }
    #[inline(always)]
    pub fn is_callable(&self, value: Value) -> bool {
        value.is_object() && has(value.0, CALLABLE)
    }
    pub fn type_of(&mut self, value: Value) -> Value {
        if value.is_int() {
            return self.name("number");
        }
        let name = match value.kind() {
            kind::STRING | kind::ROPE => "string",
            kind::DOUBLE => "number",
            kind::SYMBOL => "symbol",
            kind::BIGINT => "bigint",
            kind::OBJECT => {
                if has(value.0, CALLABLE) {
                    "function"
                } else {
                    "object"
                }
            }
            _ => match value {
                Value::NULL => "object",
                Value::TRUE | Value::FALSE => "boolean",
                _ => "undefined",
            },
        };
        self.name(name)
    }

    // ───────── Сравнения ─────────

    /// `===`
    #[inline]
    pub fn strict_equal(&mut self, a: Value, b: Value) -> bool {
        if a == b {
            return !a.is_double() || !Vm::double(a).is_nan();
        }
        if !a.is_cell() || !b.is_cell() {
            // Целое число и дробная ячейка равны не бывают: целые всегда лежат прямо в значении… кроме −0.
            return a.is_int() && b.is_double() && Vm::double(b) == a.as_int() as f64 || b.is_int() && a.is_double() && Vm::double(a) == b.as_int() as f64;
        }
        match (kind_of(a.0), kind_of(b.0)) {
            (kind::STRING | kind::ROPE, kind::STRING | kind::ROPE) => self.same_strings(a, b),
            (kind::DOUBLE, kind::DOUBLE) => Vm::double(a) == Vm::double(b),
            (kind::BIGINT, kind::BIGINT) => crate::std::bigint::get(a) == crate::std::bigint::get(b),
            _ => false,
        }
    }
    /// `==`
    pub fn loose_equal(&mut self, a: Value, b: Value) -> Res<bool> {
        if a.is_nullish() || b.is_nullish() {
            return Ok(a.is_nullish() && b.is_nullish());
        }
        if (a.is_object() && b.is_object()) || (a.is_string() && b.is_string()) || (a.is_number() && b.is_number()) || a == b {
            return Ok(self.strict_equal(a, b));
        }
        if a.is_object() {
            let a = self.to_primitive(a, Hint::Any)?;
            return self.loose_equal(a, b);
        }
        if b.is_object() {
            let b = self.to_primitive(b, Hint::Any)?;
            return self.loose_equal(a, b);
        }
        if a.is_symbol() || b.is_symbol() {
            return Ok(false);
        }
        let as_number = |vm: &mut Vm, value: Value| if value.is_bigint() { Ok(crate::std::bigint::get(value) as f64) } else { vm.to_number(value) };
        let (a, b) = (as_number(self, a)?, as_number(self, b)?);
        Ok(a == b)
    }
    /// Одно и то же значение: NaN равен себе, а 0 и −0 — разные.
    pub fn same_value(&mut self, a: Value, b: Value) -> bool {
        if a.is_number() && b.is_number() {
            let (a, b) = (Vm::double(a), Vm::double(b));
            return a.to_bits() == b.to_bits() || a.is_nan() && b.is_nan();
        }
        self.strict_equal(a, b)
    }
    /// То же, но 0 и −0 равны: так ищут `includes`, Map и Set.
    pub fn same_value_zero(&mut self, a: Value, b: Value) -> bool {
        self.strict_equal(a, b) || a.is_double() && b.is_double() && Vm::double(a).is_nan() && Vm::double(b).is_nan()
    }
    /// `a < b`. `None` — сравнить нельзя: одно из чисел NaN. `left_first` — чьё значение вычислять раньше.
    pub fn less(&mut self, a: Value, b: Value, left_first: bool) -> Res<Option<bool>> {
        let (a, b) = if left_first {
            let a = self.to_primitive(a, Hint::Number)?;
            (a, self.to_primitive(b, Hint::Number)?)
        } else {
            let b = self.to_primitive(b, Hint::Number)?;
            (self.to_primitive(a, Hint::Number)?, b)
        };
        if a.is_string() && b.is_string() {
            let (a, b) = (self.chars(a), self.chars(b));
            return Ok(Some(match (a, b) {
                (Chars::Narrow(a), Chars::Narrow(b)) => a < b,
                _ => a.iter().lt(b.iter()),
            }));
        }
        if a.is_bigint() && b.is_bigint() {
            return Ok(Some(crate::std::bigint::get(a) < crate::std::bigint::get(b)));
        }
        let as_number = |vm: &mut Vm, value: Value| if value.is_bigint() { Ok(crate::std::bigint::get(value) as f64) } else { vm.to_number(value) };
        let (a, b) = (as_number(self, a)?, as_number(self, b)?);
        Ok(if a.is_nan() || b.is_nan() { None } else { Some(a < b) })
    }
    pub fn instance_of(&mut self, value: Value, target: Value) -> Res<bool> {
        if !target.is_object() {
            return Err(self.type_error("Right-hand side of 'instanceof' is not callable"));
        }
        let own = self.get(target, self.sym.has_instance)?;
        if own != self.p.has_instance && !own.is_nullish() {
            let result = self.call(own, target, &[value])?;
            return Ok(self.truth(result));
        }
        if !self.is_callable(target) {
            return Err(self.type_error("Right-hand side of 'instanceof' is not callable"));
        }
        self.ordinary_instance(value, target)
    }
    pub fn ordinary_instance(&mut self, value: Value, target: Value) -> Res<bool> {
        if target.is_class(class::BOUND) {
            return self.instance_of(value, Value(data(target.0, 0)));
        }
        if !value.is_object() || !self.is_callable(target) {
            return Ok(false);
        }
        let proto = self.get_n(target, N::prototype)?;
        if !proto.is_object() {
            return Err(self.type_error("Function has non-object prototype in instanceof check"));
        }
        let mut at = value;
        loop {
            at = self.get_proto(at)?;
            if at == proto {
                return Ok(true);
            }
            if !at.is_object() {
                return Ok(false);
            }
        }
    }

    // ───────── Ошибки ─────────

    pub fn new_error(&mut self, proto: Value, message: &str) -> Value {
        let error = Value(self.new_class(class::ERROR, proto));
        let message = self.text(message);
        self.put(error, self.n(N::message), message, HIDDEN);
        self.put_stack(error);
        error
    }
    pub fn type_error(&mut self, message: &str) -> Thrown {
        Thrown(self.new_error(self.p.type_error, message))
    }
    pub fn range_error(&mut self, message: &str) -> Thrown {
        Thrown(self.new_error(self.p.range_error, message))
    }
    pub fn syntax_error(&mut self, message: &str) -> Thrown {
        Thrown(self.new_error(self.p.syntax_error, message))
    }
    pub fn reference_error(&mut self, message: &str) -> Thrown {
        Thrown(self.new_error(self.p.reference_error, message))
    }
    /// Коротко о значении — для сообщений об ошибках.
    pub fn about(&mut self, value: Value) -> String {
        if value.is_string() {
            let text = self.chars(value).text();
            let short: String = text.chars().take(60).collect();
            return format!("\"{short}\"");
        }
        if value.is_symbol() {
            return self.key_text(value);
        }
        if value.is_object() {
            if self.is_callable(value) {
                let name = self.function_name(value);
                return if name.is_empty() { "function".into() } else { format!("function {name}") };
            }
            return if class_of(value.0) == class::ARRAY { "[array]".into() } else { "#<Object>".into() };
        }
        self.string_of(value).unwrap_or_default()
    }
}
