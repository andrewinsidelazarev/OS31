//! Массивы.
//!
//! Методы по стандарту работают с любым объектом, у которого есть `length` и номера. Для настоящего массива есть короткий путь.
use super::*;
use crate::strings::Text;
use alloc::vec::Vec;

pub fn is_array(value: Value) -> bool {
    value.is_class(class::ARRAY) || value.is_class(class::PROXY) && is_array(Value(data(value.0, 0)))
}
/// Обычный массив без особенностей: элементы можно брать и класть напрямую.
#[inline(always)]
fn simple(value: Value) -> bool {
    value.is_class(class::ARRAY) && rd(value.0) & (SPARSE | FROZEN | SEALED | NOEXT) == 0
}
pub fn size_of_list(vm: &mut Vm, object: Value) -> Res<usize> {
    if object.is_class(class::ARRAY) {
        return Ok(data(object.0, 0) as usize);
    }
    let size = vm.get_n(object, N::length)?;
    Ok(vm.to_length(size)? as usize)
}
/// Имя элемента номер `index`.
pub fn index_key(vm: &mut Vm, index: usize) -> Value {
    if index <= INT_MAX as usize { Value::int(index as i32) } else { vm.name(&alloc::format!("{index}")) }
}
#[inline]
pub fn item(vm: &mut Vm, object: Value, index: usize) -> Res<Value> {
    if object.is_class(class::ARRAY)
        && let Some(value) = Vm::element(object.0, index as u32)
    {
        return Ok(value);
    }
    let key = index_key(vm, index);
    vm.get(object, key)
}
/// Элемент, если он есть: дырки в массиве многие методы пропускают.
fn present(vm: &mut Vm, object: Value, index: usize) -> Res<Option<Value>> {
    if object.is_class(class::ARRAY)
        && let Some(value) = Vm::element(object.0, index as u32)
    {
        return Ok(Some(value));
    }
    let key = index_key(vm, index);
    if vm.has_property(object, key)? { vm.get(object, key).map(Some) } else { Ok(None) }
}
fn put_item(vm: &mut Vm, object: Value, index: usize, value: Value) -> Res<()> {
    if simple(object) && index < data(object.0, 0) as usize {
        vm.store_element(object.0, index as u32, value);
        return Ok(());
    }
    let key = index_key(vm, index);
    if vm.set(object, key, value)? { Ok(()) } else { vm.refuse(object, key, true) }
}
fn drop_item(vm: &mut Vm, object: Value, index: usize) -> Res<()> {
    let key = index_key(vm, index);
    if vm.delete(object, key)? { Ok(()) } else { Err(vm.type_error("Cannot delete property of a frozen array")) }
}
fn put_size(vm: &mut Vm, object: Value, size: usize) -> Res<()> {
    if simple(object) {
        vm.cut(object.0, size as u32);
        return Ok(());
    }
    let size = vm.number(size as f64);
    let key = vm.n(N::length);
    if vm.set(object, key, size)? { Ok(()) } else { vm.refuse(object, key, true) }
}
/// Массив для ответа `map`, `filter`, `slice`…: наследник Array получает наследника.
fn species(vm: &mut Vm, of: Value, size: usize) -> Res<Value> {
    if is_array(of) {
        let mut class = vm.get_n(of, N::constructor)?;
        if class == vm.p.array_constructor {
            return Ok(vm.new_array());
        }
        if class.is_object() {
            class = vm.get(class, vm.sym.species)?;
        }
        if !class.is_nullish() && class != vm.p.array_constructor {
            let size = vm.number(size as f64);
            return vm.construct(class, &[size], class);
        }
    }
    Ok(vm.new_array())
}
fn add(vm: &mut Vm, target: Value, index: usize, value: Value) -> Res<()> {
    if simple(target) && index == data(target.0, 0) as usize {
        vm.push(target, value);
        return Ok(());
    }
    let key = index_key(vm, index);
    if vm.define(target, key, crate::Desc::data(value, ALL))? { Ok(()) } else { Err(vm.type_error("Cannot add an array element")) }
}

fn new(vm: &mut Vm, call: &Call) -> Res<Value> {
    let proto = vm.proto_for(call, vm.p.array)?;
    let shape = vm.root_shape(proto, 1, 0);
    let array = Value(vm.new_cell(class::ARRAY, shape));
    if call.argc == 1 && call.at(0).is_number() {
        let size = Vm::double(call.at(0));
        if size != (size as u32) as f64 {
            return Err(vm.range_error("Invalid array length"));
        }
        set_data(array.0, 0, size as u32);
        return Ok(array);
    }
    vm.fill(array, call.args());
    Ok(array)
}
fn is_array_it(_: &mut Vm, call: &Call) -> Res<Value> {
    Ok(Value::bool(is_array(call.at(0))))
}
fn made_by(vm: &mut Vm, class: Value, args: &[Value]) -> Res<Value> {
    if class == vm.p.array_constructor || !vm.is_constructor(class) { Ok(vm.new_array()) } else { vm.construct(class, args, class) }
}
fn of(vm: &mut Vm, call: &Call) -> Res<Value> {
    let result = made_by(vm, call.this, &[Value::int(call.argc as i32)])?;
    for (index, value) in call.args().iter().enumerate() {
        add(vm, result, index, *value)?;
    }
    put_size(vm, result, call.argc as usize)?;
    Ok(result)
}
fn from(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (source, change) = (call.at(0), call.at(1));
    if change != Value::UNDEF {
        vm.need_function(change)?;
    }
    let method = if source.is_nullish() { return Err(vm.type_error("Cannot convert undefined or null to object")) } else { vm.get(source, vm.sym.iterator)? };
    let mut index = 0;
    if !method.is_nullish() {
        let result = made_by(vm, call.this, &[])?;
        let this = call.at(2);
        vm.for_of(source, |vm, value| {
            let value = if change == Value::UNDEF { value } else { vm.call(change, this, &[value, Value::int(index as i32)])? };
            add(vm, result, index, value)?;
            index += 1;
            Ok(())
        })?;
        put_size(vm, result, index)?;
        return Ok(result);
    }
    let source = vm.to_object(source)?;
    let size = size_of_list(vm, source)?;
    let result = made_by(vm, call.this, &[Value::int(size as i32)])?;
    while index < size {
        let mut value = item(vm, source, index)?;
        if change != Value::UNDEF {
            value = vm.call(change, call.at(2), &[value, Value::int(index as i32)])?;
        }
        add(vm, result, index, value)?;
        index += 1;
    }
    put_size(vm, result, size)?;
    Ok(result)
}

fn push(vm: &mut Vm, call: &Call) -> Res<Value> {
    if simple(call.this) {
        vm.fill(call.this, call.args());
        return Ok(vm.uint(data(call.this.0, 0)));
    }
    let object = vm.to_object(call.this)?;
    let size = size_of_list(vm, object)?;
    for (index, value) in call.args().iter().enumerate() {
        put_item(vm, object, size + index, *value)?;
    }
    let size = vm.number((size + call.argc as usize) as f64);
    vm.set_n(object, N::length, size)?;
    Ok(size)
}
fn pop(vm: &mut Vm, call: &Call) -> Res<Value> {
    let object = vm.to_object(call.this)?;
    let size = size_of_list(vm, object)?;
    if size == 0 {
        put_size(vm, object, 0)?;
        return Ok(Value::UNDEF);
    }
    let value = item(vm, object, size - 1)?;
    if !simple(object) {
        drop_item(vm, object, size - 1)?;
    }
    put_size(vm, object, size - 1)?;
    Ok(value)
}
/// Элементы настоящего массива — подряд, без дырок в конце. Тогда их можно двигать целиком.
fn dense(object: Value) -> Option<(u32, u32)> {
    if !simple(object) {
        return None;
    }
    let (elems, size) = (rd(object.0 + 12), data(object.0, 0));
    (elems != 0 && rd(elems + 4) == size).then_some((elems + 8, size))
}
fn shift(vm: &mut Vm, call: &Call) -> Res<Value> {
    let object = vm.to_object(call.this)?;
    if let Some((from, size)) = dense(object)
        && size > 0
    {
        let first = item(vm, object, 0)?;
        unsafe { core::ptr::copy((from + 4) as usize as *const u32, from as usize as *mut u32, size as usize - 1) };
        vm.cut(object.0, size - 1);
        return Ok(first);
    }
    let size = size_of_list(vm, object)?;
    if size == 0 {
        put_size(vm, object, 0)?;
        return Ok(Value::UNDEF);
    }
    let first = item(vm, object, 0)?;
    move_items(vm, object, 1, 0, size - 1)?;
    drop_item(vm, object, size - 1)?;
    put_size(vm, object, size - 1)?;
    Ok(first)
}
/// Передвинуть элементы внутри объекта, вместе с дырками.
fn move_items(vm: &mut Vm, object: Value, from: usize, to: usize, count: usize) -> Res<()> {
    for step in 0..count {
        let step = if from > to { step } else { count - 1 - step };
        match present(vm, object, from + step)? {
            Some(value) => {
                let key = index_key(vm, to + step);
                if !vm.set(object, key, value)? {
                    vm.refuse(object, key, true)?;
                }
            }
            None => drop_item(vm, object, to + step)?,
        }
    }
    Ok(())
}
fn unshift(vm: &mut Vm, call: &Call) -> Res<Value> {
    let object = vm.to_object(call.this)?;
    let (size, count) = (size_of_list(vm, object)?, call.argc as usize);
    replace_part(vm, object, 0, 0, call.args(), size)?;
    Ok(vm.number((size + count) as f64))
}
/// Заменить `gone` элементов с места `at` на `items`.
fn replace_part(vm: &mut Vm, object: Value, at: usize, gone: usize, items: &[Value], size: usize) -> Res<()> {
    let new_size = size + items.len() - gone;
    if let Some((_, _)) = dense(object).or((simple(object) && size == 0).then_some((0, 0))) {
        vm.reserve(object.0, new_size as u32)?;
        let elems = rd(object.0 + 12);
        if elems != 0 {
            let place = |index: usize| (elems + 8 + index as u32 * 4) as usize as *mut u32;
            unsafe { core::ptr::copy(place(at + gone), place(at + items.len()), size - at - gone) };
            items.iter().enumerate().for_each(|(index, value)| unsafe { place(at + index).write(value.0) });
            wr(elems + 4, new_size as u32);
        }
        set_data(object.0, 0, new_size as u32);
        return Ok(());
    }
    if items.len() != gone {
        move_items(vm, object, at + gone, at + items.len(), size - at - gone)?;
        for index in new_size..size {
            drop_item(vm, object, index)?;
        }
    }
    for (index, value) in items.iter().enumerate() {
        put_item(vm, object, at + index, *value)?;
    }
    put_size(vm, object, new_size)
}
fn splice(vm: &mut Vm, call: &Call) -> Res<Value> {
    let object = vm.to_object(call.this)?;
    let size = size_of_list(vm, object)?;
    let at = vm.to_place(call.at(0), size, 0)?;
    let gone = match call.argc {
        0 => 0,
        1 => size - at,
        _ => (vm.to_integer(call.at(1))?.max(0.0) as usize).min(size - at),
    };
    let result = species(vm, object, gone)?;
    for index in 0..gone {
        if let Some(value) = present(vm, object, at + index)? {
            add(vm, result, index, value)?;
        }
    }
    put_size(vm, result, gone)?;
    replace_part(vm, object, at, gone, if call.argc > 2 { &call.args()[2..] } else { &[] }, size)?;
    Ok(result)
}
fn slice(vm: &mut Vm, call: &Call) -> Res<Value> {
    let object = vm.to_object(call.this)?;
    let size = size_of_list(vm, object)?;
    let from = vm.to_place(call.at(0), size, 0)?;
    let to = vm.to_place(call.at(1), size, size)?;
    let count = to.saturating_sub(from);
    let result = species(vm, object, count)?;
    if let Some((first, _)) = dense(object)
        && simple(result)
    {
        let items = unsafe { core::slice::from_raw_parts((first as usize as *const Value).add(from), count) };
        vm.fill(result, items);
        return Ok(result);
    }
    for index in 0..count {
        if let Some(value) = present(vm, object, from + index)? {
            add(vm, result, index, value)?;
        }
    }
    put_size(vm, result, count)?;
    Ok(result)
}
fn concat(vm: &mut Vm, call: &Call) -> Res<Value> {
    let object = vm.to_object(call.this)?;
    let result = species(vm, object, 0)?;
    let mut at = 0;
    for part in core::iter::once(&object).chain(call.args()) {
        let mut open = is_array(*part);
        if part.is_object() {
            let own = vm.get(*part, vm.sym.is_concat_spreadable)?;
            if own != Value::UNDEF {
                open = vm.truth(own);
            }
        }
        if !open {
            add(vm, result, at, *part)?;
            at += 1;
            continue;
        }
        let size = size_of_list(vm, *part)?;
        for index in 0..size {
            if let Some(value) = present(vm, *part, index)? {
                add(vm, result, at + index, value)?;
            }
        }
        at += size;
        put_size(vm, result, at)?;
    }
    Ok(result)
}
fn join(vm: &mut Vm, call: &Call) -> Res<Value> {
    let object = vm.to_object(call.this)?;
    let comma = if call.at(0) == Value::UNDEF { vm.name(",") } else { vm.to_string(call.at(0))? };
    glue(vm, object, comma, false)
}
fn glue(vm: &mut Vm, object: Value, comma: Value, local: bool) -> Res<Value> {
    // Массив, который содержит сам себя, пишется пустым местом.
    if vm.joining.contains(&object.0) {
        return Ok(vm.empty);
    }
    vm.joining.push(object.0);
    let result = (|| {
        let size = size_of_list(vm, object)?;
        let mut text = Text::new();
        for index in 0..size {
            if index > 0 {
                let comma = vm.chars(comma);
                text.push_chars(comma);
            }
            let mut value = item(vm, object, index)?;
            if value.is_nullish() {
                continue;
            }
            if local {
                let name = vm.name("toLocaleString");
                let method = vm.get(value, name)?;
                value = vm.call(method, value, &[])?;
            }
            let string = vm.to_string(value)?;
            let codes = vm.chars(string);
            text.push_chars(codes);
        }
        vm.built(text)
    })();
    vm.joining.pop();
    result
}
fn to_string(vm: &mut Vm, call: &Call) -> Res<Value> {
    let object = vm.to_object(call.this)?;
    let method = vm.get_n(object, N::join)?;
    if vm.is_callable(method) {
        return vm.call(method, object, &[]);
    }
    object::to_string(vm, call)
}
fn to_locale(vm: &mut Vm, call: &Call) -> Res<Value> {
    let object = vm.to_object(call.this)?;
    let comma = vm.name(",");
    glue(vm, object, comma, true)
}
fn reverse(vm: &mut Vm, call: &Call) -> Res<Value> {
    let object = vm.to_object(call.this)?;
    let size = size_of_list(vm, object)?;
    for low in 0..size / 2 {
        let high = size - 1 - low;
        let (a, b) = (present(vm, object, low)?, present(vm, object, high)?);
        for (index, value) in [(low, b), (high, a)] {
            match value {
                Some(value) => put_item(vm, object, index, value)?,
                None => drop_item(vm, object, index)?,
            }
        }
    }
    Ok(object)
}
fn index_of(vm: &mut Vm, call: &Call) -> Res<Value> {
    let object = vm.to_object(call.this)?;
    let size = size_of_list(vm, object)?;
    let from = vm.to_place(call.at(1), size, 0)?;
    for index in from..size {
        if let Some(value) = present(vm, object, index)?
            && vm.strict_equal(value, call.at(0))
        {
            return Ok(Value::int(index as i32));
        }
    }
    Ok(Value::int(-1))
}
fn last_index_of(vm: &mut Vm, call: &Call) -> Res<Value> {
    let object = vm.to_object(call.this)?;
    let size = size_of_list(vm, object)?;
    let mut from = size as f64 - 1.0;
    if call.argc > 1 {
        let place = vm.to_integer(call.at(1))?;
        from = if place < 0.0 { size as f64 + place } else { place.min(from) };
    }
    let mut index = from;
    while index >= 0.0 {
        if let Some(value) = present(vm, object, index as usize)?
            && vm.strict_equal(value, call.at(0))
        {
            return Ok(Value::int(index as i32));
        }
        index -= 1.0;
    }
    Ok(Value::int(-1))
}
fn includes(vm: &mut Vm, call: &Call) -> Res<Value> {
    let object = vm.to_object(call.this)?;
    let size = size_of_list(vm, object)?;
    let from = vm.to_place(call.at(1), size, 0)?;
    for index in from..size {
        let value = item(vm, object, index)?;
        if vm.same_value_zero(value, call.at(0)) {
            return Ok(Value::TRUE);
        }
    }
    Ok(Value::FALSE)
}
fn at(vm: &mut Vm, call: &Call) -> Res<Value> {
    let object = vm.to_object(call.this)?;
    let size = size_of_list(vm, object)? as f64;
    let place = vm.to_integer(call.at(0))?;
    let place = if place < 0.0 { size + place } else { place };
    if place < 0.0 || place >= size { Ok(Value::UNDEF) } else { item(vm, object, place as usize) }
}
fn fill(vm: &mut Vm, call: &Call) -> Res<Value> {
    let object = vm.to_object(call.this)?;
    let size = size_of_list(vm, object)?;
    let from = vm.to_place(call.at(1), size, 0)?;
    let to = vm.to_place(call.at(2), size, size)?;
    if simple(object) && to > from {
        vm.reserve(object.0, to as u32)?;
    }
    for index in from..to {
        put_item(vm, object, index, call.at(0))?;
    }
    Ok(object)
}
fn copy_within(vm: &mut Vm, call: &Call) -> Res<Value> {
    let object = vm.to_object(call.this)?;
    let size = size_of_list(vm, object)?;
    let to = vm.to_place(call.at(0), size, 0)?;
    let from = vm.to_place(call.at(1), size, 0)?;
    let end = vm.to_place(call.at(2), size, size)?;
    move_items(vm, object, from, to, end.saturating_sub(from).min(size - to))?;
    Ok(object)
}

// ───────── Методы с функцией ─────────

/// Обойти элементы: `each` получает номер, элемент и ответ функции; `true` — хватит.
fn walk(vm: &mut Vm, call: &Call, holes: bool, mut each: impl FnMut(&mut Vm, usize, Value, Value) -> Res<bool>) -> Res<Value> {
    let object = vm.to_object(call.this)?;
    let size = size_of_list(vm, object)?;
    let function = vm.need_function(call.at(0))?;
    for index in 0..size {
        let value = if holes {
            item(vm, object, index)?
        } else {
            match present(vm, object, index)? {
                Some(value) => value,
                None => continue,
            }
        };
        let number = vm.number(index as f64);
        let answer = vm.call(function, call.at(1), &[value, number, object])?;
        if each(vm, index, value, answer)? {
            break;
        }
    }
    Ok(object)
}
fn for_each(vm: &mut Vm, call: &Call) -> Res<Value> {
    walk(vm, call, false, |_, _, _, _| Ok(false))?;
    Ok(Value::UNDEF)
}
fn map(vm: &mut Vm, call: &Call) -> Res<Value> {
    let object = vm.to_object(call.this)?;
    let size = size_of_list(vm, object)?;
    vm.need_function(call.at(0))?;
    let result = species(vm, object, size)?;
    if simple(result) {
        vm.reserve(result.0, size.min(1 << 16) as u32)?;
    }
    walk(vm, call, false, |vm, index, _, answer| add(vm, result, index, answer).map(|_| false))?;
    if (data(result.0, 0) as usize) < size || !simple(result) {
        put_size(vm, result, size)?;
    }
    Ok(result)
}
fn filter(vm: &mut Vm, call: &Call) -> Res<Value> {
    let object = vm.to_object(call.this)?;
    vm.need_function(call.at(0))?;
    let result = species(vm, object, 0)?;
    let mut at = 0;
    walk(vm, call, false, |vm, _, value, answer| {
        if vm.truth(answer) {
            add(vm, result, at, value)?;
            at += 1;
        }
        Ok(false)
    })?;
    Ok(result)
}
fn some(vm: &mut Vm, call: &Call) -> Res<Value> {
    let mut found = false;
    walk(vm, call, false, |vm, _, _, answer| {
        found = vm.truth(answer);
        Ok(found)
    })?;
    Ok(Value::bool(found))
}
fn every(vm: &mut Vm, call: &Call) -> Res<Value> {
    let mut all = true;
    walk(vm, call, false, |vm, _, _, answer| {
        all = vm.truth(answer);
        Ok(!all)
    })?;
    Ok(Value::bool(all))
}
fn find(vm: &mut Vm, call: &Call) -> Res<Value> {
    let mut found = Value::UNDEF;
    walk(vm, call, true, |vm, _, value, answer| {
        let yes = vm.truth(answer);
        if yes {
            found = value;
        }
        Ok(yes)
    })?;
    Ok(found)
}
fn find_index(vm: &mut Vm, call: &Call) -> Res<Value> {
    let mut found = -1;
    walk(vm, call, true, |vm, index, _, answer| {
        let yes = vm.truth(answer);
        if yes {
            found = index as i32;
        }
        Ok(yes)
    })?;
    Ok(Value::int(found))
}
fn find_from_end(vm: &mut Vm, call: &Call, want_index: bool) -> Res<Value> {
    let object = vm.to_object(call.this)?;
    let function = vm.need_function(call.at(0))?;
    for index in (0..size_of_list(vm, object)?).rev() {
        let value = item(vm, object, index)?;
        let answer = vm.call(function, call.at(1), &[value, Value::int(index as i32), object])?;
        if vm.truth(answer) {
            return Ok(if want_index { Value::int(index as i32) } else { value });
        }
    }
    Ok(if want_index { Value::int(-1) } else { Value::UNDEF })
}
fn find_last(vm: &mut Vm, call: &Call) -> Res<Value> {
    find_from_end(vm, call, false)
}
fn find_last_index(vm: &mut Vm, call: &Call) -> Res<Value> {
    find_from_end(vm, call, true)
}
fn fold(vm: &mut Vm, call: &Call, back: bool) -> Res<Value> {
    let object = vm.to_object(call.this)?;
    let size = size_of_list(vm, object)?;
    let function = vm.need_function(call.at(0))?;
    let mut sum = if call.argc > 1 { Some(call.at(1)) } else { None };
    for step in 0..size {
        let index = if back { size - 1 - step } else { step };
        let Some(value) = present(vm, object, index)? else { continue };
        sum = Some(match sum {
            None => value,
            Some(sum) => vm.call(function, Value::UNDEF, &[sum, value, Value::int(index as i32), object])?,
        });
    }
    sum.ok_or_else(|| vm.type_error("Reduce of empty array with no initial value"))
}
fn reduce(vm: &mut Vm, call: &Call) -> Res<Value> {
    fold(vm, call, false)
}
fn reduce_right(vm: &mut Vm, call: &Call) -> Res<Value> {
    fold(vm, call, true)
}
fn flatten(vm: &mut Vm, target: Value, source: Value, depth: f64) -> Res<()> {
    for index in 0..size_of_list(vm, source)? {
        let Some(value) = present(vm, source, index)? else { continue };
        if depth >= 1.0 && is_array(value) {
            flatten(vm, target, value, depth - 1.0)?;
        } else {
            vm.push(target, value);
        }
    }
    Ok(())
}
fn flat(vm: &mut Vm, call: &Call) -> Res<Value> {
    let object = vm.to_object(call.this)?;
    let depth = if call.at(0) == Value::UNDEF { 1.0 } else { vm.to_integer(call.at(0))? };
    let result = vm.new_array();
    flatten(vm, result, object, depth.min(1000.0))?;
    Ok(result)
}
fn flat_map(vm: &mut Vm, call: &Call) -> Res<Value> {
    let result = vm.new_array();
    walk(vm, call, false, |vm, _, _, answer| {
        if is_array(answer) {
            flatten(vm, result, answer, 0.0)?;
        } else {
            vm.push(result, answer);
        }
        Ok(false)
    })?;
    Ok(result)
}

// ───────── Сортировка ─────────

/// Сортировка слиянием: равные остаются в прежнем порядке, а сравнений — почти наименьшее возможное число. `before(a, b)` — «b меньше a».
pub fn sort_values(vm: &mut Vm, items: &mut Vec<Value>, less: &mut dyn FnMut(&mut Vm, Value, Value) -> Res<bool>) -> Res<()> {
    let size = items.len();
    // Маленькие куски — вставками.
    for start in (0..size).step_by(8) {
        for at in start + 1..(start + 8).min(size) {
            let value = items[at];
            let mut to = at;
            while to > start && less(vm, value, items[to - 1])? {
                items[to] = items[to - 1];
                to -= 1;
            }
            items[to] = value;
        }
    }
    let mut width = 8;
    let mut other = items.clone();
    while width < size {
        for start in (0..size).step_by(width * 2) {
            let (middle, end) = ((start + width).min(size), (start + width * 2).min(size));
            let (mut left, mut right) = (start, middle);
            for place in &mut other[start..end] {
                let take_right = right < end && (left >= middle || less(vm, items[right], items[left])?);
                *place = if take_right { items[right] } else { items[left] };
                if take_right { right += 1 } else { left += 1 }
            }
        }
        core::mem::swap(items, &mut other);
        width *= 2;
    }
    Ok(())
}
pub fn sort_list(vm: &mut Vm, items: &mut Vec<Value>, function: Value) -> Res<()> {
    let holes = items.iter().filter(|value| **value == Value::UNDEF).count();
    items.retain(|value| *value != Value::UNDEF);
    let mark = vm.temps.len();
    vm.temps.extend_from_slice(items);
    if function != Value::UNDEF {
        sort_values(vm, items, &mut |vm, a, b| {
            let answer = vm.call(function, Value::UNDEF, &[a, b])?;
            Ok(if answer.is_int() { answer.as_int() < 0 } else { vm.to_number(answer)? < 0.0 })
        })?;
    } else {
        // Без функции сравниваются строки. Превращаем каждую один раз.
        let mut pairs = Vec::with_capacity(items.len());
        for value in items.iter() {
            let text = vm.to_string(*value)?;
            let text = Value(vm.flat(text));
            vm.temps.push(text);
            pairs.push((text, *value));
        }
        let mut order: Vec<Value> = (0..pairs.len() as i32).map(Value::int).collect();
        sort_values(vm, &mut order, &mut |_, a, b| {
            let (a, b) = (crate::strings::chars(pairs[a.as_int() as usize].0.0), crate::strings::chars(pairs[b.as_int() as usize].0.0));
            Ok(a.iter().lt(b.iter()))
        })?;
        *items = order.iter().map(|at| pairs[at.as_int() as usize].1).collect();
    }
    vm.temps.truncate(mark);
    items.extend(core::iter::repeat_n(Value::UNDEF, holes));
    Ok(())
}
fn sort_function(vm: &mut Vm, call: &Call) -> Res<Value> {
    if call.at(0) == Value::UNDEF { Ok(Value::UNDEF) } else { vm.need_function(call.at(0)) }
}
fn sort(vm: &mut Vm, call: &Call) -> Res<Value> {
    let function = sort_function(vm, call)?;
    let object = vm.to_object(call.this)?;
    let size = size_of_list(vm, object)?;
    let mut items = Vec::new();
    for index in 0..size {
        if let Some(value) = present(vm, object, index)? {
            items.push(value);
        }
    }
    sort_list(vm, &mut items, function)?;
    for (index, value) in items.iter().enumerate() {
        put_item(vm, object, index, *value)?;
    }
    for index in items.len()..size {
        drop_item(vm, object, index)?;
    }
    Ok(object)
}
fn copy(vm: &mut Vm, value: Value) -> Res<Vec<Value>> {
    let object = vm.to_object(value)?;
    let mut items = Vec::new();
    for index in 0..size_of_list(vm, object)? {
        items.push(item(vm, object, index)?);
    }
    Ok(items)
}
fn to_sorted(vm: &mut Vm, call: &Call) -> Res<Value> {
    let function = sort_function(vm, call)?;
    let mut items = copy(vm, call.this)?;
    sort_list(vm, &mut items, function)?;
    Ok(vm.array_of(&items))
}
fn to_reversed(vm: &mut Vm, call: &Call) -> Res<Value> {
    let mut items = copy(vm, call.this)?;
    items.reverse();
    Ok(vm.array_of(&items))
}
fn to_spliced(vm: &mut Vm, call: &Call) -> Res<Value> {
    let mut items = copy(vm, call.this)?;
    let at = vm.to_place(call.at(0), items.len(), 0)?;
    let gone = match call.argc {
        0 => 0,
        1 => items.len() - at,
        _ => (vm.to_integer(call.at(1))?.max(0.0) as usize).min(items.len() - at),
    };
    items.splice(at..at + gone, call.args().iter().skip(2).copied());
    Ok(vm.array_of(&items))
}
fn with(vm: &mut Vm, call: &Call) -> Res<Value> {
    let mut items = copy(vm, call.this)?;
    let place = vm.to_integer(call.at(0))?;
    let place = if place < 0.0 { items.len() as f64 + place } else { place };
    if place < 0.0 || place >= items.len() as f64 {
        return Err(vm.range_error("Invalid index"));
    }
    items[place as usize] = call.at(1);
    Ok(vm.array_of(&items))
}
fn values(vm: &mut Vm, call: &Call) -> Res<Value> {
    iter::over(vm, call.this, iter::VALUES)
}
fn keys(vm: &mut Vm, call: &Call) -> Res<Value> {
    iter::over(vm, call.this, iter::KEYS)
}
fn entries(vm: &mut Vm, call: &Call) -> Res<Value> {
    iter::over(vm, call.this, iter::ENTRIES)
}
#[rustfmt::skip]
pub const GENERIC: &Table = &[
    ("join", 1, join), ("reverse", 0, reverse), ("indexOf", 1, index_of), ("lastIndexOf", 1, last_index_of), ("includes", 1, includes), ("at", 1, at),
    ("fill", 1, fill), ("copyWithin", 2, copy_within), ("forEach", 1, for_each), ("some", 1, some), ("every", 1, every), ("find", 1, find),
    ("findIndex", 1, find_index), ("findLast", 1, find_last), ("findLastIndex", 1, find_last_index), ("reduce", 1, reduce),
    ("reduceRight", 1, reduce_right), ("keys", 0, keys), ("entries", 0, entries), ("toLocaleString", 0, to_locale),
];
#[rustfmt::skip]
pub fn setup(vm: &mut Vm) {
    let proto = vm.p.array;
    vm.p.array_constructor = vm.class("Array", 1, new, proto, &[
        ("push", 1, push), ("pop", 0, pop), ("shift", 0, shift), ("unshift", 1, unshift), ("splice", 2, splice), ("slice", 2, slice),
        ("concat", 1, concat), ("map", 1, map), ("filter", 1, filter), ("flat", 0, flat), ("flatMap", 1, flat_map), ("sort", 1, sort),
        ("toString", 0, to_string), ("toSorted", 1, to_sorted), ("toReversed", 0, to_reversed), ("toSpliced", 2, to_spliced), ("with", 2, with),
        ("values", 0, values),
    ], &[("isArray", 1, is_array_it), ("of", 0, of), ("from", 1, from), ("get @@species", 0, returns_this)]);
    vm.table(proto, GENERIC);
    let values = vm.name("values");
    vm.p.array_values = vm.plain(proto, values);
    vm.put(proto, vm.sym.iterator, vm.p.array_values, HIDDEN);
    let hidden = vm.new_object_with(Value::NULL);
    for name in ["at", "copyWithin", "entries", "fill", "find", "findIndex", "findLast", "findLastIndex", "flat", "flatMap", "includes", "keys", "values"] {
        vm.put_text(hidden, name, Value::TRUE);
    }
    vm.put(proto, vm.sym.unscopables, hidden, C);
}
