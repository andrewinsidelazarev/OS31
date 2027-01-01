//! Числа, логические значения и Math.
use super::*;
use crate::{
    convert::{is_space, parse_number, to_int32},
    float,
    strings::Chars,
};
use alloc::{format, string::String, vec::Vec};

fn wrap(vm: &mut Vm, call: &Call, usual: Value, value: Value) -> Res<Value> {
    if !call.is_new() {
        return Ok(value);
    }
    let proto = vm.proto_for(call, usual)?;
    let object = Value(vm.new_class(class::WRAPPER, proto));
    set_data(object.0, 0, value.0);
    Ok(object)
}
fn new(vm: &mut Vm, call: &Call) -> Res<Value> {
    let value = if call.argc == 0 { Value::int(0) } else { vm.to_numeric(call.at(0))? };
    let value = if value.is_bigint() { vm.number(bigint::get(value) as f64) } else { value };
    wrap(vm, call, vm.p.number, value)
}
fn this(vm: &mut Vm, call: &Call) -> Res<f64> {
    if call.this.is_number() {
        return Ok(Vm::double(call.this));
    }
    if call.this.is_class(class::WRAPPER) && Value(data(call.this.0, 0)).is_number() {
        return Ok(Vm::double(Value(data(call.this.0, 0))));
    }
    let name = vm.natives[data(call.callee.0, 0) as usize].name;
    Err(vm.type_error(&format!("Number.prototype.{name} requires that 'this' be a Number")))
}
fn value_of(vm: &mut Vm, call: &Call) -> Res<Value> {
    let number = this(vm, call)?;
    Ok(vm.number(number))
}
pub fn in_radix(number: f64, radix: u32) -> String {
    if number.is_nan() || number.is_infinite() || radix == 10 {
        return crate::convert::number_text(number);
    }
    let digit = |value: u32| core::char::from_digit(value, radix).unwrap_or('0');
    let size = float::abs(number);
    let mut whole = float::trunc(size);
    let mut part = size - whole;
    let mut text = Vec::new();
    if whole == 0.0 {
        text.push('0');
    }
    while whole > 0.0 {
        // Дальше 53 битов точных цифр у числа нет, там пишут нули.
        let exact = whole < 9_007_199_254_740_992.0;
        text.push(if exact { digit(float::modulo(whole, radix as f64) as u32) } else { '0' });
        whole /= radix as f64;
        if exact {
            whole = float::trunc(whole);
        }
    }
    if number < 0.0 {
        text.push('-');
    }
    text.reverse();
    if part > 0.0 {
        text.push('.');
        // Столько знаков, сколько нужно, чтобы число нельзя было спутать с соседним.
        let mut error = (f64::from_bits(size.to_bits() + 1) - size) * 0.5;
        loop {
            part *= radix as f64;
            error *= radix as f64;
            let next = part as u32;
            part -= next as f64;
            text.push(digit(next));
            if part > 0.5 || part == 0.5 && next & 1 == 1 {
                if part + error > 1.0 {
                    // Округление вверх может пройти по нескольким знакам.
                    while let Some(last) = text.pop() {
                        if last == '.' {
                            break;
                        }
                        let value = last.to_digit(radix).unwrap_or(0) + 1;
                        if value < radix {
                            text.push(digit(value));
                            break;
                        }
                    }
                    break;
                }
            }
            if part < error {
                break;
            }
        }
    }
    text.into_iter().collect()
}
fn to_string(vm: &mut Vm, call: &Call) -> Res<Value> {
    let number = this(vm, call)?;
    let radix = if call.at(0) == Value::UNDEF { 10.0 } else { vm.to_integer(call.at(0))? };
    if !(2.0..=36.0).contains(&radix) {
        return Err(vm.range_error("toString() radix must be between 2 and 36"));
    }
    if radix == 10.0 {
        let value = vm.number(number);
        return Ok(vm.number_string(value));
    }
    let text = in_radix(number, radix as u32);
    Ok(vm.text(&text))
}
/// Десятичная запись с `digits` знаками после точки. Ровно посередине — в большую сторону, как велит стандарт.
pub fn fixed(number: f64, digits: usize) -> String {
    let long = format!("{:.*}", digits + 30, float::abs(number));
    let cut = long.len() - 30;
    let text = if long.as_bytes()[cut] == b'5' && long.as_bytes()[cut + 1..].iter().all(|byte| *byte == b'0') {
        round_up(&long[..cut])
    } else {
        format!("{:.*}", digits, float::abs(number))
    };
    let text = if digits == 0 { text.trim_end_matches('.').into() } else { text };
    let zero = text.bytes().all(|byte| matches!(byte, b'0' | b'.'));
    if number < 0.0 && !(zero && number == 0.0) { format!("-{text}") } else { text }
}
/// Прибавить единицу последнего знака.
fn round_up(text: &str) -> String {
    let mut bytes = text.as_bytes().to_vec();
    let mut at = bytes.len();
    while at > 0 {
        at -= 1;
        match bytes[at] {
            b'9' => bytes[at] = b'0',
            b'0'..=b'8' => {
                bytes[at] += 1;
                return bytes.iter().map(|byte| *byte as char).collect();
            }
            _ => {}
        }
    }
    format!("1{}", bytes.iter().map(|byte| *byte as char).collect::<String>())
}
fn to_fixed(vm: &mut Vm, call: &Call) -> Res<Value> {
    let number = this(vm, call)?;
    let digits = vm.to_integer(call.at(0))?;
    if !(0.0..=100.0).contains(&digits) {
        return Err(vm.range_error("toFixed() digits argument must be between 0 and 100"));
    }
    let text = if float::abs(number) < 1e21 { fixed(number, digits as usize) } else { crate::convert::number_text(number) };
    Ok(vm.text(&text))
}
/// Знаки числа и его порядок: 1234 с тремя знаками — («123», 3).
fn digits_of(number: f64, count: usize) -> (String, i32) {
    let split = |text: &str| {
        let (digits, power) = text.split_once('e').unwrap_or((text, "0"));
        (digits.chars().filter(|sign| *sign != '.').collect::<String>(), power.parse::<i32>().unwrap_or(0))
    };
    let (long, power) = split(&format!("{:.*e}", count - 1 + 30, number));
    if long.as_bytes()[count] == b'5' && long.as_bytes()[count + 1..].iter().all(|byte| *byte == b'0') {
        let up = round_up(&long[..count]);
        return if up.len() > count { (up[..count].into(), power + 1) } else { (up, power) };
    }
    split(&format!("{:.*e}", count - 1, number))
}
fn with_power(digits: &str, power: i32) -> String {
    let point = if digits.len() > 1 { "." } else { "" };
    format!("{}{point}{}e{}{}", &digits[..1], &digits[1..], if power < 0 { '-' } else { '+' }, power.abs())
}
fn to_precision(vm: &mut Vm, call: &Call) -> Res<Value> {
    let number = this(vm, call)?;
    if call.at(0) == Value::UNDEF || number.is_nan() || number.is_infinite() {
        let value = vm.number(number);
        return vm.to_string(value);
    }
    let count = vm.to_integer(call.at(0))?;
    if !(1.0..=100.0).contains(&count) {
        return Err(vm.range_error("toPrecision() argument must be between 1 and 100"));
    }
    let count = count as usize;
    let (digits, power) = if number == 0.0 { ("0".repeat(count), 0) } else { digits_of(float::abs(number), count) };
    let text = if power < -6 || power >= count as i32 {
        with_power(&digits, power)
    } else if power < 0 {
        format!("0.{}{digits}", "0".repeat((-power - 1) as usize))
    } else if power as usize + 1 == count {
        digits
    } else {
        format!("{}.{}", &digits[..power as usize + 1], &digits[power as usize + 1..])
    };
    Ok(vm.text(&if number < 0.0 { format!("-{text}") } else { text }))
}
fn to_exponential(vm: &mut Vm, call: &Call) -> Res<Value> {
    let number = this(vm, call)?;
    let count = vm.to_integer(call.at(0))?;
    if number.is_nan() || number.is_infinite() {
        let value = vm.number(number);
        return vm.to_string(value);
    }
    if !(0.0..=100.0).contains(&count) {
        return Err(vm.range_error("toExponential() argument must be between 0 and 100"));
    }
    let size = float::abs(number);
    let text = if call.at(0) == Value::UNDEF {
        let text = format!("{size:e}");
        let (digits, power) = text.split_once('e').unwrap_or((&text, "0"));
        with_power(&digits.replace('.', ""), power.parse().unwrap_or(0))
    } else if size == 0.0 {
        with_power(&"0".repeat(count as usize + 1), 0)
    } else {
        let (digits, power) = digits_of(size, count as usize + 1);
        with_power(&digits, power)
    };
    Ok(vm.text(&if number < 0.0 { format!("-{text}") } else { text }))
}
fn whole(value: Value) -> bool {
    value.is_int() || value.is_double() && Vm::double(value).is_finite() && float::trunc(Vm::double(value)) == Vm::double(value)
}
fn is_integer(_: &mut Vm, call: &Call) -> Res<Value> {
    Ok(Value::bool(whole(call.at(0))))
}
fn is_safe(_: &mut Vm, call: &Call) -> Res<Value> {
    Ok(Value::bool(whole(call.at(0)) && float::abs(Vm::double(call.at(0))) <= 9007199254740991.0))
}
fn is_finite(_: &mut Vm, call: &Call) -> Res<Value> {
    Ok(Value::bool(call.at(0).is_number() && Vm::double(call.at(0)).is_finite()))
}
fn is_nan(_: &mut Vm, call: &Call) -> Res<Value> {
    Ok(Value::bool(call.at(0).is_double() && Vm::double(call.at(0)).is_nan()))
}
fn any_finite(vm: &mut Vm, call: &Call) -> Res<Value> {
    Ok(Value::bool(vm.to_number(call.at(0))?.is_finite()))
}
fn any_nan(vm: &mut Vm, call: &Call) -> Res<Value> {
    Ok(Value::bool(vm.to_number(call.at(0))?.is_nan()))
}
fn parse_int(vm: &mut Vm, call: &Call) -> Res<Value> {
    if call.at(0).is_int() && call.at(1) == Value::UNDEF {
        return Ok(call.at(0));
    }
    let text = vm.to_string(call.at(0))?;
    let mut radix = vm.to_i32(call.at(1))?;
    let codes = vm.chars(text);
    let mut at = (0..codes.len()).find(|at| !is_space(codes.at(*at))).unwrap_or(codes.len());
    let sign = |at: usize| at < codes.len() && (codes.at(at) == b'-' as u16 || codes.at(at) == b'+' as u16);
    let minus = sign(at) && codes.at(at) == b'-' as u16;
    at += sign(at) as usize;
    if (radix == 0 || radix == 16) && at + 1 < codes.len() && codes.at(at) == b'0' as u16 && codes.at(at + 1) | 32 == b'x' as u16 {
        at += 2;
        radix = 16;
    }
    let radix = if radix == 0 { 10 } else { radix };
    if !(2..=36).contains(&radix) {
        return Ok(vm.number(f64::NAN));
    }
    let start = at;
    let mut number = 0.0;
    while at < codes.len() {
        let Some(digit) = char::from_u32(codes.at(at) as u32).and_then(|sign| sign.to_digit(radix as u32)) else { break };
        number = number * radix as f64 + digit as f64;
        at += 1;
    }
    if at == start {
        return Ok(vm.number(f64::NAN));
    }
    if radix == 10 && number >= 9007199254740992.0 {
        number = parse_number(codes.part(start, at));
    }
    Ok(vm.number(if minus { -number } else { number }))
}
fn parse_float(vm: &mut Vm, call: &Call) -> Res<Value> {
    if call.at(0).is_int() {
        return Ok(call.at(0));
    }
    let text = vm.to_string(call.at(0))?;
    let codes = vm.chars(text);
    let from = (0..codes.len()).find(|at| !is_space(codes.at(*at))).unwrap_or(codes.len());
    let at = |index: usize| if index < codes.len() && codes.at(index) < 128 { codes.at(index) as u8 } else { 0 };
    let mut end = from + matches!(at(from), b'-' | b'+') as usize;
    if codes.find(&Chars::Narrow(b"Infinity"), end) == Some(end) {
        return Ok(vm.number(if at(from) == b'-' { f64::NEG_INFINITY } else { f64::INFINITY }));
    }
    let digits = |mut end: usize| {
        while at(end).is_ascii_digit() {
            end += 1;
        }
        end
    };
    let first = digits(end);
    let mut count = first - end;
    end = first;
    if at(end) == b'.' {
        let last = digits(end + 1);
        count += last - end - 1;
        if count > 0 {
            end = last;
        }
    }
    if count == 0 {
        return Ok(vm.number(f64::NAN));
    }
    if at(end) | 32 == b'e' {
        let start = end + 1 + matches!(at(end + 1), b'-' | b'+') as usize;
        let last = digits(start);
        if last > start {
            end = last;
        }
    }
    Ok(vm.number(parse_number(codes.part(from, end))))
}

fn new_boolean(vm: &mut Vm, call: &Call) -> Res<Value> {
    let value = Value::bool(vm.truth(call.at(0)));
    wrap(vm, call, vm.p.boolean, value)
}
fn boolean_value(vm: &mut Vm, call: &Call) -> Res<Value> {
    let value = if call.this.is_class(class::WRAPPER) { Value(data(call.this.0, 0)) } else { call.this };
    if value.is_bool() { Ok(value) } else { Err(vm.type_error("Boolean.prototype.valueOf requires that 'this' be a Boolean")) }
}
fn boolean_text(vm: &mut Vm, call: &Call) -> Res<Value> {
    let value = boolean_value(vm, call)?;
    vm.to_string(value)
}

// ───────── Math ─────────

macro_rules! math {
    ($($name:ident $function:expr;)*) => {
        $(fn $name(vm: &mut Vm, call: &Call) -> Res<Value> {
            let number = vm.to_number(call.at(0))?;
            let function: fn(f64) -> f64 = $function;
            Ok(vm.number(function(number)))
        })*
    };
}
math! {
    m_sqrt float::sqrt; m_sin float::sin; m_cos float::cos; m_tan float::tan; m_asin float::asin; m_acos float::acos; m_atan float::atan;
    m_exp float::exp; m_log float::log; m_log2 float::log2; m_log10 float::log10; m_cbrt float::cbrt; m_expm1 float::expm1; m_log1p float::log1p;
    m_fround |x| x as f32 as f64;
    m_sign |x| if x > 0.0 { 1.0 } else if x < 0.0 { -1.0 } else { x };
    m_sinh |x| if float::abs(x) < 1e-5 { x } else { (float::exp(x) - float::exp(-x)) / 2.0 };
    m_cosh |x| (float::exp(x) + float::exp(-x)) / 2.0;
    m_tanh |x| if float::abs(x) > 20.0 { if x > 0.0 { 1.0 } else { -1.0 } } else if x == 0.0 { x } else { let e = float::expm1(2.0 * x); e / (e + 2.0) };
    m_asinh |x| if x == 0.0 || x.is_infinite() { x } else if x > 0.0 { float::log(x + float::sqrt(x * x + 1.0)) } else { -float::log(-x + float::sqrt(x * x + 1.0)) };
    m_acosh |x| float::log(x + float::sqrt(x * x - 1.0));
    m_atanh |x| if x == 0.0 { x } else { float::log1p(2.0 * x / (1.0 - x)) / 2.0 };
}
macro_rules! whole {
    ($($name:ident $function:expr;)*) => {
        $(fn $name(vm: &mut Vm, call: &Call) -> Res<Value> {
            if call.at(0).is_int() {
                return Ok(call.at(0));
            }
            let number = vm.to_number(call.at(0))?;
            Ok(vm.number($function(number)))
        })*
    };
}
whole! { m_floor float::floor; m_ceil float::ceil; m_round float::round; m_trunc float::trunc; }
fn m_abs(vm: &mut Vm, call: &Call) -> Res<Value> {
    if call.at(0).is_int() && call.at(0).as_int() > INT_MIN {
        return Ok(Value::int(call.at(0).as_int().abs()));
    }
    let number = vm.to_number(call.at(0))?;
    Ok(vm.number(float::abs(number)))
}
fn extreme(vm: &mut Vm, call: &Call, most: bool) -> Res<Value> {
    if call.argc == 2 && call.at(0).is_int() && call.at(1).is_int() {
        let (a, b) = (call.at(0).as_int(), call.at(1).as_int());
        return Ok(Value::int(if most { a.max(b) } else { a.min(b) }));
    }
    let mut best = if most { f64::NEG_INFINITY } else { f64::INFINITY };
    for value in call.args() {
        let number = vm.to_number(*value)?;
        if best.is_nan() || number.is_nan() {
            best = f64::NAN;
        } else if number == 0.0 && best == 0.0 {
            // 0 больше, чем −0.
            if number.is_sign_negative() != most {
                best = number;
            }
        } else if (number > best) == most && number != best {
            best = number;
        }
    }
    Ok(vm.number(best))
}
fn m_max(vm: &mut Vm, call: &Call) -> Res<Value> {
    extreme(vm, call, true)
}
fn m_min(vm: &mut Vm, call: &Call) -> Res<Value> {
    extreme(vm, call, false)
}
fn m_pow(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (a, b) = (vm.to_number(call.at(0))?, vm.to_number(call.at(1))?);
    Ok(vm.number(float::pow(a, b)))
}
fn m_atan2(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (a, b) = (vm.to_number(call.at(0))?, vm.to_number(call.at(1))?);
    Ok(vm.number(float::atan2(a, b)))
}
fn m_hypot(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (mut most, mut sum) = (0.0, 0.0);
    let mut numbers = Vec::new();
    for value in call.args() {
        let number = float::abs(vm.to_number(*value)?);
        if number.is_infinite() {
            return Ok(vm.number(f64::INFINITY));
        }
        most = if number > most || number.is_nan() { number } else { most };
        numbers.push(number);
    }
    if most == 0.0 {
        return Ok(Value::int(0));
    }
    numbers.iter().for_each(|number| sum += number / most * (number / most));
    Ok(vm.number(float::sqrt(sum) * most))
}
fn m_imul(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (a, b) = (vm.to_i32(call.at(0))?, vm.to_i32(call.at(1))?);
    Ok(vm.integer(a.wrapping_mul(b)))
}
fn m_clz32(vm: &mut Vm, call: &Call) -> Res<Value> {
    let number = to_int32(vm.to_number(call.at(0))?) as u32;
    Ok(Value::int(number.leading_zeros() as i32))
}
fn m_random(vm: &mut Vm, _: &Call) -> Res<Value> {
    // xorshift*: каждое состояние перемешивает биты предыдущего.
    vm.seed ^= vm.seed >> 12;
    vm.seed ^= vm.seed << 25;
    vm.seed ^= vm.seed >> 27;
    let bits = vm.seed.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 12;
    Ok(vm.number(f64::from_bits(0x3FF << 52 | bits) - 1.0))
}
#[rustfmt::skip]
pub fn setup(vm: &mut Vm) {
    let proto = Value(vm.new_class(class::WRAPPER, vm.p.object));
    set_data(proto.0, 0, Value::int(0).0);
    vm.make_unique(proto.0);
    vm.p.number = proto;
    let global = vm.global;
    vm.table(global, &[("parseInt", 2, parse_int), ("parseFloat", 1, parse_float), ("isNaN", 1, any_nan), ("isFinite", 1, any_finite)]);
    let class = vm.class("Number", 1, new, proto, &[
        ("toString", 1, to_string), ("valueOf", 0, value_of), ("toFixed", 1, to_fixed), ("toPrecision", 1, to_precision),
        ("toExponential", 1, to_exponential), ("toLocaleString", 0, intl::number_to_locale),
    ], &[("isInteger", 1, is_integer), ("isSafeInteger", 1, is_safe), ("isFinite", 1, is_finite), ("isNaN", 1, is_nan)]);
    for name in ["parseInt", "parseFloat"] {
        let key = vm.name(name);
        let same = vm.plain(global, key);
        vm.hidden(class, name, same);
    }
    for (name, number) in [
        ("MAX_SAFE_INTEGER", 9007199254740991.0), ("MIN_SAFE_INTEGER", -9007199254740991.0), ("MAX_VALUE", f64::MAX), ("MIN_VALUE", 5e-324),
        ("EPSILON", f64::EPSILON), ("POSITIVE_INFINITY", f64::INFINITY), ("NEGATIVE_INFINITY", f64::NEG_INFINITY), ("NaN", f64::NAN),
    ] {
        let number = vm.number(number);
        vm.fixed(class, name, number);
    }
    for (name, number) in [("NaN", f64::NAN), ("Infinity", f64::INFINITY)] {
        let number = vm.number(number);
        vm.fixed(global, name, number);
    }
    let proto = Value(vm.new_class(class::WRAPPER, vm.p.object));
    set_data(proto.0, 0, Value::FALSE.0);
    vm.make_unique(proto.0);
    vm.p.boolean = proto;
    vm.class("Boolean", 1, new_boolean, proto, &[("toString", 0, boolean_text), ("valueOf", 0, boolean_value)], &[]);
    let math = vm.new_object();
    vm.make_unique(math.0);
    vm.hidden(global, "Math", math);
    vm.tag(math, "Math");
    vm.table(math, &[
        ("abs", 1, m_abs), ("floor", 1, m_floor), ("ceil", 1, m_ceil), ("round", 1, m_round), ("trunc", 1, m_trunc), ("max", 2, m_max),
        ("min", 2, m_min), ("pow", 2, m_pow), ("sqrt", 1, m_sqrt), ("random", 0, m_random), ("sin", 1, m_sin), ("cos", 1, m_cos), ("tan", 1, m_tan),
        ("asin", 1, m_asin), ("acos", 1, m_acos), ("atan", 1, m_atan), ("atan2", 2, m_atan2), ("exp", 1, m_exp), ("log", 1, m_log),
        ("log2", 1, m_log2), ("log10", 1, m_log10), ("cbrt", 1, m_cbrt), ("expm1", 1, m_expm1), ("log1p", 1, m_log1p), ("sign", 1, m_sign),
        ("sinh", 1, m_sinh), ("cosh", 1, m_cosh), ("tanh", 1, m_tanh), ("asinh", 1, m_asinh), ("acosh", 1, m_acosh), ("atanh", 1, m_atanh),
        ("hypot", 2, m_hypot), ("fround", 1, m_fround), ("imul", 2, m_imul), ("clz32", 1, m_clz32),
    ]);
    for (name, number) in [
        ("PI", core::f64::consts::PI), ("E", core::f64::consts::E), ("LN2", core::f64::consts::LN_2), ("LN10", core::f64::consts::LN_10),
        ("LOG2E", core::f64::consts::LOG2_E), ("LOG10E", core::f64::consts::LOG10_E), ("SQRT2", core::f64::consts::SQRT_2),
        ("SQRT1_2", core::f64::consts::FRAC_1_SQRT_2),
    ] {
        let number = vm.number(number);
        vm.fixed(math, name, number);
    }
}
