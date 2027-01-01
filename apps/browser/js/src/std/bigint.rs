//! BigInt. Хватает 128 битов: страницам он нужен для номеров и отметок времени длиннее 53 битов.
use super::*;
use crate::{code::O, convert::trim, strings::Chars};
use alloc::string::String;

pub fn get(value: Value) -> i128 {
    let word = |at: u32| rd(value.0 + 8 + at * 4) as u128;
    (word(0) | word(1) << 32 | word(2) << 64 | word(3) << 96) as i128
}
pub fn make(vm: &mut Vm, number: i128) -> Value {
    let cell = vm.heap.take(24);
    wr(cell, kind::BIGINT as u32);
    wr(cell + 4, 0);
    (0..4).for_each(|at| wr(cell + 8 + at * 4, (number as u128 >> (at * 32)) as u32));
    Value(cell)
}
pub fn text(value: Value, radix: u32) -> String {
    let number = get(value);
    let mut left = number.unsigned_abs();
    let mut digits = alloc::vec::Vec::new();
    while left > 0 || digits.is_empty() {
        digits.push(char::from_digit((left % radix as u128) as u32, radix).unwrap_or('0'));
        left /= radix as u128;
    }
    if number < 0 {
        digits.push('-');
    }
    digits.iter().rev().collect()
}
fn read(codes: Chars) -> Option<i128> {
    let (from, to) = trim(codes, true, true);
    let text = codes.part(from, to).text();
    if text.is_empty() {
        return Some(0);
    }
    let radix = match text.get(..2) {
        Some("0x" | "0X") => 16,
        Some("0o" | "0O") => 8,
        Some("0b" | "0B") => 2,
        _ => return text.parse().ok(),
    };
    i128::from_str_radix(&text[2..], radix).ok()
}
impl Vm {
    pub fn bigint_literal(&mut self, digits: Value) -> Value {
        let number = read(self.chars(digits)).unwrap_or(0);
        make(self, number)
    }
}
fn too_big(vm: &mut Vm) -> crate::Thrown {
    vm.range_error("Maximum BigInt size exceeded")
}
pub fn apply(vm: &mut Vm, op: O, a: Value, b: Value) -> Res<Value> {
    if !a.is_bigint() || !b.is_bigint() {
        return Err(vm.type_error("Cannot mix BigInt and other types, use explicit conversions"));
    }
    let (x, y) = (get(a), get(b));
    let shift = |x: i128, by: i128| if by >= 0 { if by < 127 { x.checked_mul(1i128.checked_shl(by as u32)?) } else { None } } else { Some(x >> (-by).min(127)) };
    let result = match op {
        O::Add => x.checked_add(y),
        O::Sub => x.checked_sub(y),
        O::Mul => x.checked_mul(y),
        O::Div | O::Mod if y == 0 => return Err(vm.range_error("Division by zero")),
        O::Div => x.checked_div(y),
        O::Mod => x.checked_rem(y),
        O::Pow if y < 0 => return Err(vm.range_error("Exponent must be non-negative")),
        O::Pow => u32::try_from(y).ok().and_then(|power| x.checked_pow(power)),
        O::Shl => shift(x, y),
        O::Sar => shift(x, y.saturating_neg()),
        O::BitAnd => Some(x & y),
        O::BitOr => Some(x | y),
        O::BitXor => Some(x ^ y),
        _ => return Err(vm.type_error("BigInts have no unsigned right shift, use >> instead")),
    };
    match result {
        Some(number) => Ok(make(vm, number)),
        None => Err(too_big(vm)),
    }
}
pub fn unary(vm: &mut Vm, op: O, a: Value) -> Res<Value> {
    let number = get(a);
    let result = match op {
        O::BitNot => Some(!number),
        O::Minus => number.checked_neg(),
        O::Inc => number.checked_add(1),
        O::Dec => number.checked_sub(1),
        _ => return Ok(a),
    };
    match result {
        Some(number) => Ok(make(vm, number)),
        None => Err(too_big(vm)),
    }
}
/// Любое значение — в BigInt: `BigInt(…)`, запись в BigInt64Array.
pub fn from(vm: &mut Vm, value: Value) -> Res<Value> {
    let value = vm.to_primitive(value, crate::convert::Hint::Number)?;
    if value.is_bigint() {
        return Ok(value);
    }
    if value.is_bool() {
        return Ok(make(vm, (value == Value::TRUE) as i128));
    }
    if value.is_string() {
        return match read(vm.chars(value)) {
            Some(number) => Ok(make(vm, number)),
            None => {
                let what = vm.about(value);
                Err(vm.syntax_error(&alloc::format!("Cannot convert {what} to a BigInt")))
            }
        };
    }
    if value.is_number() {
        let number = Vm::double(value);
        if !number.is_finite() || crate::float::trunc(number) != number || crate::float::abs(number) > 1e38 {
            let what = vm.about(value);
            return Err(vm.range_error(&alloc::format!("The number {what} cannot be converted to a BigInt because it is not an integer")));
        }
        return Ok(make(vm, number as i128));
    }
    let what = vm.about(value);
    Err(vm.type_error(&alloc::format!("Cannot convert {what} to a BigInt")))
}
fn new(vm: &mut Vm, call: &Call) -> Res<Value> {
    if call.is_new() {
        return Err(vm.type_error("BigInt is not a constructor"));
    }
    from(vm, call.at(0))
}
fn this(vm: &mut Vm, call: &Call) -> Res<Value> {
    let value = if call.this.is_class(class::WRAPPER) { Value(data(call.this.0, 0)) } else { call.this };
    if value.is_bigint() { Ok(value) } else { Err(vm.type_error("BigInt.prototype.valueOf requires that 'this' be a BigInt")) }
}
fn to_string(vm: &mut Vm, call: &Call) -> Res<Value> {
    let value = this(vm, call)?;
    let radix = if call.at(0) == Value::UNDEF { 10 } else { vm.to_i32(call.at(0))? };
    if !(2..=36).contains(&radix) {
        return Err(vm.range_error("toString() radix must be between 2 and 36"));
    }
    let text = text(value, radix as u32);
    Ok(vm.text(&text))
}
fn value_of(vm: &mut Vm, call: &Call) -> Res<Value> {
    this(vm, call)
}
/// Оставить младшие `bits` битов: со знаком или без.
fn cut(vm: &mut Vm, call: &Call, signed: bool) -> Res<Value> {
    let bits = vm.to_integer(call.at(0))?.clamp(0.0, 128.0) as u32;
    let value = from(vm, call.at(1))?;
    let number = get(value);
    let number = match bits {
        0 => 0,
        128 => number,
        _ if signed => number << (128 - bits) >> (128 - bits),
        _ => number & ((1i128 << bits) - 1),
    };
    Ok(make(vm, number))
}
fn as_int(vm: &mut Vm, call: &Call) -> Res<Value> {
    cut(vm, call, true)
}
fn as_uint(vm: &mut Vm, call: &Call) -> Res<Value> {
    cut(vm, call, false)
}
pub fn setup(vm: &mut Vm) {
    let proto = vm.new_proto(vm.p.object);
    vm.p.bigint = proto;
    vm.class(
        "BigInt",
        1,
        new,
        proto,
        &[("toString", 0, to_string), ("valueOf", 0, value_of), ("toLocaleString", 0, to_string)],
        &[("asIntN", 2, as_int), ("asUintN", 2, as_uint)],
    );
    vm.tag(proto, "BigInt");
}
