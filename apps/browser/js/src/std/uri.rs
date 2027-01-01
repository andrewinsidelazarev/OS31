//! Адреса: `encodeURIComponent("я")` → `%D1%8F` — и обратно. Буквы за пределами латиницы пишутся байтами UTF-8 через проценты.
use super::*;
use crate::strings::Text;

/// Эти знаки в части адреса пишутся как есть.
const PLAIN: &[u8] = b"-_.!~*'()";
/// А эти — разделители адреса: `encodeURI` их не трогает.
const MARKS: &[u8] = b";/?:@&=+$,#";

fn fail(vm: &mut Vm) -> crate::Thrown {
    crate::Thrown(vm.new_error(vm.p.uri_error, "URI malformed"))
}
fn encode(vm: &mut Vm, call: &Call, keep: &[u8]) -> Res<Value> {
    let text = vm.to_string(call.at(0))?;
    let codes = vm.chars(text);
    let mut result = Text::new();
    let mut at = 0;
    while at < codes.len() {
        let code = codes.at(at);
        at += 1;
        if code < 128 && ((code as u8).is_ascii_alphanumeric() || PLAIN.contains(&(code as u8)) || keep.contains(&(code as u8))) {
            result.push(code);
            continue;
        }
        let mut point = code as u32;
        if (0xD800..0xE000).contains(&code) {
            // Половина буквы: вторая обязана идти следом.
            let next = if at < codes.len() { codes.at(at) } else { 0 };
            if code >= 0xDC00 || !(0xDC00..0xE000).contains(&next) {
                return Err(fail(vm));
            }
            at += 1;
            point = 0x10000 + ((code as u32 - 0xD800) << 10) + (next as u32 - 0xDC00);
        }
        let mut bytes = [0; 4];
        for byte in char::from_u32(point).unwrap_or('\u{FFFD}').encode_utf8(&mut bytes).bytes() {
            result.push_str(&alloc::format!("%{byte:02X}"));
        }
    }
    Ok(vm.chars_value(result.chars()))
}
fn decode(vm: &mut Vm, call: &Call, keep: &[u8]) -> Res<Value> {
    let text = vm.to_string(call.at(0))?;
    let codes = vm.chars(text);
    let digit = |at: usize| if at < codes.len() { char::from_u32(codes.at(at) as u32).and_then(|letter| letter.to_digit(16)) } else { None };
    let byte = |at: usize| if at < codes.len() && codes.at(at) == b'%' as u16 { Some((digit(at + 1)? * 16 + digit(at + 2)?) as u8) } else { None };
    let mut result = Text::new();
    let mut at = 0;
    while at < codes.len() {
        if codes.at(at) != b'%' as u16 {
            result.push(codes.at(at));
            at += 1;
            continue;
        }
        let Some(first) = byte(at) else { return Err(fail(vm)) };
        let size = match first {
            0..=0x7F => 1,
            0xC2..=0xDF => 2,
            0xE0..=0xEF => 3,
            0xF0..=0xF4 => 4,
            _ => return Err(fail(vm)),
        };
        let mut bytes = [first, 0, 0, 0];
        for (index, place) in bytes.iter_mut().enumerate().take(size).skip(1) {
            let Some(next) = byte(at + index * 3) else { return Err(fail(vm)) };
            *place = next;
        }
        let Ok(letter) = core::str::from_utf8(&bytes[..size]) else { return Err(fail(vm)) };
        if size == 1 && keep.contains(&first) {
            // Разделитель, записанный процентами, — не разделитель: оставляем как было.
            (0..3).for_each(|index| result.push(codes.at(at + index)));
        } else {
            result.push_str(letter);
        }
        at += size * 3;
    }
    Ok(vm.chars_value(result.chars()))
}
/// Старый способ: `%u044F` и `%E9`.
fn escape(vm: &mut Vm, call: &Call) -> Res<Value> {
    let text = vm.to_string(call.at(0))?;
    let codes = vm.chars(text);
    let mut result = Text::new();
    for at in 0..codes.len() {
        match codes.at(at) {
            code if code < 128 && ((code as u8).is_ascii_alphanumeric() || b"@*_+-./".contains(&(code as u8))) => result.push(code),
            code if code < 256 => result.push_str(&alloc::format!("%{code:02X}")),
            code => result.push_str(&alloc::format!("%u{code:04X}")),
        }
    }
    Ok(vm.chars_value(result.chars()))
}
fn unescape(vm: &mut Vm, call: &Call) -> Res<Value> {
    let text = vm.to_string(call.at(0))?;
    let codes = vm.chars(text);
    let number = |from: usize, size: usize| {
        (from..from + size).try_fold(0, |sum, at| if at < codes.len() { Some(sum * 16 + char::from_u32(codes.at(at) as u32)?.to_digit(16)?) } else { None })
    };
    let mut result = Text::new();
    let mut at = 0;
    while at < codes.len() {
        let code = codes.at(at);
        let wide = code == b'%' as u16 && at + 1 < codes.len() && codes.at(at + 1) == b'u' as u16;
        let found = if code != b'%' as u16 { None } else if wide { number(at + 2, 4).map(|code| (code, 6)) } else { number(at + 1, 2).map(|code| (code, 3)) };
        let (code, size) = found.unwrap_or((code as u32, 1));
        result.push(code as u16);
        at += size;
    }
    Ok(vm.chars_value(result.chars()))
}
pub fn setup(vm: &mut Vm) {
    let global = vm.global;
    let table: &Table = &[
        ("encodeURIComponent", 1, |vm, call| encode(vm, call, b"")),
        ("encodeURI", 1, |vm, call| encode(vm, call, MARKS)),
        ("decodeURIComponent", 1, |vm, call| decode(vm, call, b"")),
        ("decodeURI", 1, |vm, call| decode(vm, call, MARKS)),
        ("escape", 1, escape),
        ("unescape", 1, unescape),
    ];
    vm.table(global, table);
}
