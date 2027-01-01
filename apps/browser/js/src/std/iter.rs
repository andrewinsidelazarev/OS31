//! Обходы: по массивам, строкам, Map, Set, совпадениям регулярного выражения — и генераторы.
use super::*;
use crate::vm::{FINISHED, state};

pub const VALUES: u32 = 0;
pub const KEYS: u32 = 1;
pub const ENTRIES: u32 = 2;
const STRING: u32 = 3;
/// Map и Set: к виду прибавляется VALUES, KEYS или ENTRIES.
pub const MAP: u32 = 4;
pub const MATCHES: u32 = 8;
/// Обход чужого обхода: `iterator.map(…)` и подобные.
const HELPER: u32 = 16;
const OVER: u32 = 99;

pub fn make(vm: &mut Vm, proto: Value, of: Value, kind: u32, spare: Value) -> Value {
    let it = vm.new_class(class::ITERATOR, proto);
    set_data(it, 0, of.0);
    set_data(it, 1, kind);
    set_data(it, 3, spare.0);
    Value(it)
}
pub fn over(vm: &mut Vm, value: Value, kind: u32) -> Res<Value> {
    let object = vm.to_object(value)?;
    Ok(make(vm, vm.p.array_iterator, object, kind, Value::UNDEF))
}
pub fn over_string(vm: &mut Vm, string: Value) -> Value {
    make(vm, vm.p.string_iterator, string, STRING, Value::UNDEF)
}
impl Vm {
    /// Следующее значение встроенного обхода.
    pub fn advance(&mut self, it: Value) -> Res<Option<Value>> {
        let (of, kind, at) = (Value(data(it.0, 0)), data(it.0, 1), data(it.0, 2));
        match kind {
            VALUES..=ENTRIES => {
                let size = if of.is_class(class::TYPED) { typed::length(of.0) as usize } else { array::size_of_list(self, of)? };
                if at as usize >= size {
                    set_data(it.0, 1, OVER);
                    return Ok(None);
                }
                set_data(it.0, 2, at + 1);
                let index = self.uint(at);
                Ok(Some(match kind {
                    KEYS => index,
                    VALUES => array::item(self, of, at as usize)?,
                    _ => {
                        let value = array::item(self, of, at as usize)?;
                        self.array_of(&[index, value])
                    }
                }))
            }
            STRING => {
                let codes = self.chars(of);
                if at as usize >= codes.len() {
                    set_data(it.0, 1, OVER);
                    return Ok(None);
                }
                let (_, step) = codes.point(at as usize);
                set_data(it.0, 2, at + step as u32);
                Ok(Some(self.part(of, at as usize, at as usize + step)))
            }
            4..=6 => {
                let (mut entries, mut index) = (data(it.0, 3), at);
                let found = map::next(of.0, &mut entries, &mut index);
                set_data(it.0, 2, index);
                set_data(it.0, 3, entries);
                let Some((key, value)) = found else {
                    set_data(it.0, 1, OVER);
                    return Ok(None);
                };
                Ok(Some(match kind - MAP {
                    KEYS => key,
                    VALUES => value,
                    _ => self.array_of(&[key, value]),
                }))
            }
            MATCHES => {
                let found = regexp::next_match(self, of, Value(data(it.0, 3)))?;
                if found == Value::NULL || at != 0 {
                    set_data(it.0, 1, OVER);
                }
                if found == Value::NULL {
                    return Ok(None);
                }
                let flags = self.get_n(of, N::flags)?;
                let flags = self.string_of(flags)?;
                if !flags.contains('g') {
                    set_data(it.0, 1, OVER);
                }
                Ok(Some(found))
            }
            HELPER.. if kind < OVER => self.helper_next(it),
            _ => Ok(None),
        }
    }
    /// `spare` вспомогательного обхода: [сам обход, его next, функция или число, номер, вложенный обход, его next].
    fn helper_next(&mut self, it: Value) -> Res<Option<Value>> {
        let (kind, about) = (data(it.0, 1) - HELPER, Value(data(it.0, 3)));
        let field = |index: u32| Vm::element(about.0, index).unwrap_or(Value::UNDEF);
        let (source, mut next, with) = (field(0), field(1), field(2));
        let mut index = field(3).as_int();
        let end = |it: Value| set_data(it.0, 1, OVER);
        loop {
            if kind == 4 && field(4) != Value::UNDEF {
                let (inner, mut inner_next) = (field(4), field(5));
                if let Some(value) = self.step(inner, &mut inner_next)? {
                    self.store_element(about.0, 5, inner_next);
                    return Ok(Some(value));
                }
                self.store_element(about.0, 4, Value::UNDEF);
            }
            if kind == 2 && index >= with.as_int() {
                end(it);
                self.close(source, next)?;
                return Ok(None);
            }
            let Some(value) = self.step(source, &mut next)? else {
                end(it);
                return Ok(None);
            };
            self.store_element(about.0, 1, next);
            index += 1;
            self.store_element(about.0, 3, Value::int(index));
            if kind == 2 {
                return Ok(Some(value));
            }
            if kind == 3 {
                if index <= with.as_int() {
                    continue;
                }
                return Ok(Some(value));
            }
            let answer = match self.call(with, Value::UNDEF, &[value, Value::int(index - 1)]) {
                Ok(answer) => answer,
                Err(thrown) => {
                    let _ = self.close(source, next);
                    return Err(thrown);
                }
            };
            match kind {
                0 => return Ok(Some(answer)),
                1 if self.truth(answer) => return Ok(Some(value)),
                1 => {}
                _ => {
                    let (inner, inner_next) = self.iterator(answer)?;
                    self.store_element(about.0, 4, inner);
                    self.store_element(about.0, 5, inner_next);
                }
            }
        }
    }
}
fn next(vm: &mut Vm, call: &Call) -> Res<Value> {
    vm.need(call.this, class::ITERATOR, "Iterator.prototype.next")?;
    let value = vm.advance(call.this)?;
    Ok(vm.iter_result(value.unwrap_or(Value::UNDEF), value.is_none()))
}
fn helper_return(vm: &mut Vm, call: &Call) -> Res<Value> {
    if call.this.is_class(class::ITERATOR) && (HELPER..OVER).contains(&data(call.this.0, 1)) {
        set_data(call.this.0, 1, OVER);
        let about = data(call.this.0, 3);
        let (source, next) = (Vm::element(about, 0).unwrap_or(Value::UNDEF), Vm::element(about, 1).unwrap_or(Value::UNDEF));
        vm.close(source, next)?;
    }
    Ok(vm.iter_result(Value::UNDEF, true))
}

// ───────── Методы любого обхода ─────────

fn source(vm: &mut Vm, call: &Call) -> Res<(Value, Value)> {
    if !call.this.is_object() {
        return Err(vm.type_error("Iterator method called on non-object"));
    }
    Ok((call.this, vm.get_n(call.this, N::next)?))
}
fn helper(vm: &mut Vm, call: &Call, kind: u32) -> Res<Value> {
    let with = if kind == 2 || kind == 3 {
        let count = vm.to_number(call.at(0))?;
        if count.is_nan() || count < 0.0 {
            return Err(vm.range_error("must be positive"));
        }
        Value::int(count.min(INT_MAX as f64) as i32)
    } else {
        vm.need_function(call.at(0))?
    };
    let (it, next) = source(vm, call)?;
    let about = vm.array_of(&[it, next, with, Value::int(0), Value::UNDEF, Value::UNDEF]);
    Ok(make(vm, vm.p.iterator_helper, Value::UNDEF, HELPER + kind, about))
}
fn map(vm: &mut Vm, call: &Call) -> Res<Value> {
    helper(vm, call, 0)
}
fn filter(vm: &mut Vm, call: &Call) -> Res<Value> {
    helper(vm, call, 1)
}
fn take(vm: &mut Vm, call: &Call) -> Res<Value> {
    helper(vm, call, 2)
}
fn drop(vm: &mut Vm, call: &Call) -> Res<Value> {
    helper(vm, call, 3)
}
fn flat_map(vm: &mut Vm, call: &Call) -> Res<Value> {
    helper(vm, call, 4)
}
/// Пройти до конца или пока `each` не скажет «хватит».
fn walk(vm: &mut Vm, call: &Call, mut each: impl FnMut(&mut Vm, Value, i32) -> Res<bool>) -> Res<()> {
    let (it, mut next) = source(vm, call)?;
    let mut index = 0;
    while let Some(value) = vm.step(it, &mut next)? {
        match each(vm, value, index) {
            Ok(false) => {}
            Ok(true) => return vm.close(it, next),
            Err(thrown) => {
                let _ = vm.close(it, next);
                return Err(thrown);
            }
        }
        index += 1;
    }
    Ok(())
}
fn to_array(vm: &mut Vm, call: &Call) -> Res<Value> {
    let result = vm.new_array();
    walk(vm, call, |vm, value, _| {
        vm.push(result, value);
        Ok(false)
    })?;
    Ok(result)
}
fn for_each(vm: &mut Vm, call: &Call) -> Res<Value> {
    let function = vm.need_function(call.at(0))?;
    walk(vm, call, |vm, value, index| vm.call(function, Value::UNDEF, &[value, Value::int(index)]).map(|_| false))?;
    Ok(Value::UNDEF)
}
fn search(vm: &mut Vm, call: &Call, stop: bool) -> Res<Option<Value>> {
    let function = vm.need_function(call.at(0))?;
    let mut found = None;
    walk(vm, call, |vm, value, index| {
        let answer = vm.call(function, Value::UNDEF, &[value, Value::int(index)])?;
        if vm.truth(answer) == stop {
            found = Some(value);
        }
        Ok(found.is_some())
    })?;
    Ok(found)
}
fn some(vm: &mut Vm, call: &Call) -> Res<Value> {
    Ok(Value::bool(search(vm, call, true)?.is_some()))
}
fn every(vm: &mut Vm, call: &Call) -> Res<Value> {
    Ok(Value::bool(search(vm, call, false)?.is_none()))
}
fn find(vm: &mut Vm, call: &Call) -> Res<Value> {
    Ok(search(vm, call, true)?.unwrap_or(Value::UNDEF))
}
fn reduce(vm: &mut Vm, call: &Call) -> Res<Value> {
    let function = vm.need_function(call.at(0))?;
    let mut sum = (call.argc > 1).then(|| call.at(1));
    walk(vm, call, |vm, value, index| {
        sum = Some(match sum {
            None => value,
            Some(sum) => vm.call(function, Value::UNDEF, &[sum, value, Value::int(index)])?,
        });
        Ok(false)
    })?;
    sum.ok_or_else(|| vm.type_error("Reduce of a done iterator with no initial value"))
}
fn from(vm: &mut Vm, call: &Call) -> Res<Value> {
    let (it, next) = vm.iterator(call.at(0))?;
    let about = vm.array_of(&[it, next, Value::int(0), Value::int(0), Value::UNDEF, Value::UNDEF]);
    Ok(make(vm, vm.p.iterator_helper, Value::UNDEF, HELPER + 3, about))
}
fn new(vm: &mut Vm, call: &Call) -> Res<Value> {
    vm.need_new(call, "Iterator")?;
    let proto = vm.proto_for(call, vm.p.iterator)?;
    Ok(vm.new_object_with(proto))
}

// ───────── Генераторы ─────────

fn resume(vm: &mut Vm, call: &Call, mode: u32) -> Res<Value> {
    vm.need(call.this, class::GENERATOR, "Generator.prototype.next")?;
    let (value, why) = vm.resume(call.this, mode, call.at(0))?;
    Ok(vm.iter_result(value, why == FINISHED))
}
fn generator_next(vm: &mut Vm, call: &Call) -> Res<Value> {
    resume(vm, call, 0)
}
fn generator_throw(vm: &mut Vm, call: &Call) -> Res<Value> {
    resume(vm, call, 1)
}
fn generator_return(vm: &mut Vm, call: &Call) -> Res<Value> {
    if call.this.is_class(class::GENERATOR) && data(call.this.0, 5) == state::DONE {
        return Ok(vm.iter_result(call.at(0), true));
    }
    resume(vm, call, 2)
}
#[rustfmt::skip]
pub fn setup(vm: &mut Vm) {
    let proto = vm.new_proto(vm.p.object);
    vm.p.iterator = proto;
    vm.class("Iterator", 0, new, proto, &[
        ("@@iterator", 0, returns_this), ("map", 1, map), ("filter", 1, filter), ("take", 1, take), ("drop", 1, drop), ("flatMap", 1, flat_map),
        ("toArray", 0, to_array), ("forEach", 1, for_each), ("some", 1, some), ("every", 1, every), ("find", 1, find), ("reduce", 1, reduce),
    ], &[("from", 1, from)]);
    let step = vm.native("next", 0, next);
    vm.p.array_next = step;
    for (index, name) in ["Array Iterator", "String Iterator", "Map Iterator", "Set Iterator", "RegExp String Iterator", "Iterator Helper"].into_iter().enumerate() {
        let one = vm.new_proto(proto);
        vm.hidden(one, "next", step);
        vm.tag(one, name);
        let p = &mut vm.p;
        *[&mut p.array_iterator, &mut p.string_iterator, &mut p.map_iterator, &mut p.set_iterator, &mut p.regexp_iterator, &mut p.iterator_helper][index] = one;
    }
    vm.table(vm.p.iterator_helper, &[("return", 0, helper_return)]);
    let generator = vm.new_proto(proto);
    vm.p.generator = generator;
    vm.table(generator, &[("next", 1, generator_next), ("return", 1, generator_return), ("throw", 1, generator_throw)]);
    vm.tag(generator, "Generator");
    vm.p.async_iterator = vm.new_proto(vm.p.object);
    vm.table(vm.p.async_iterator, &[("@@asyncIterator", 0, returns_this)]);
    vm.p.async_generator = vm.new_proto(vm.p.async_iterator);
    vm.tag(vm.p.async_generator, "AsyncGenerator");
}
