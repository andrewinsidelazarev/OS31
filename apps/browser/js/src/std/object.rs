//! Object.
use super::*;
use crate::Desc;

fn new(vm: &mut Vm, call: &Call) -> Res<Value> {
    if call.is_new() && call.new_target != call.callee {
        let proto = vm.proto_for(call, vm.p.object)?;
        return Ok(vm.new_object_with(proto));
    }
    if call.at(0).is_nullish() { Ok(vm.new_object()) } else { vm.to_object(call.at(0)) }
}
fn desc_object(vm: &mut Vm, own: Own) -> Value {
    let object = vm.new_object();
    if own.flags & ACC != 0 {
        vm.put(object, vm.n(N::get), rdv(own.value.0 + 4), ALL);
        vm.put(object, vm.n(N::set), rdv(own.value.0 + 8), ALL);
    } else {
        vm.put(object, vm.n(N::value), own.value, ALL);
        vm.put(object, vm.n(N::writable), Value::bool(own.flags & W != 0), ALL);
    }
    vm.put(object, vm.n(N::enumerable), Value::bool(own.flags & E != 0), ALL);
    vm.put(object, vm.n(N::configurable), Value::bool(own.flags & C != 0), ALL);
    object
}
pub fn describe(vm: &mut Vm, own: Option<Own>) -> Value {
    own.map_or(Value::UNDEF, |own| desc_object(vm, own))
}
/// Прочитать описание свойства, которое дала программа.
pub fn read_desc(vm: &mut Vm, from: Value) -> Res<Desc> {
    if !from.is_object() {
        let what = vm.about(from);
        return Err(vm.type_error(&alloc::format!("Property description must be an object: {what}")));
    }
    let mut desc = Desc::default();
    for (name, flag) in [(N::enumerable, E), (N::configurable, C), (N::writable, W)] {
        if vm.has_property(from, vm.n(name))? {
            let value = vm.get_n(from, name)?;
            desc.named |= flag;
            if vm.truth(value) {
                desc.flags |= flag;
            }
        }
    }
    if vm.has_property(from, vm.n(N::value))? {
        desc.value = Some(vm.get_n(from, N::value)?);
    }
    for (name, get) in [(N::get, true), (N::set, false)] {
        if vm.has_property(from, vm.n(name))? {
            let function = vm.get_n(from, name)?;
            if function != Value::UNDEF && !vm.is_callable(function) {
                return Err(vm.type_error(if get { "Getter must be a function" } else { "Setter must be a function" }));
            }
            *(if get { &mut desc.get } else { &mut desc.set }) = Some(function);
        }
    }
    if (desc.get.is_some() || desc.set.is_some()) && (desc.value.is_some() || desc.named & W != 0) {
        return Err(vm.type_error("Invalid property descriptor. Cannot both specify accessors and a value or writable attribute"));
    }
    Ok(desc)
}
fn define_one(vm: &mut Vm, object: Value, key: Value, from: Value) -> Res<()> {
    let desc = read_desc(vm, from)?;
    if vm.define(object, key, desc)? {
        return Ok(());
    }
    let name = vm.key_text(key);
    Err(vm.type_error(&alloc::format!("Cannot redefine property: {name}")))
}
fn need_object(vm: &mut Vm, value: Value, name: &str) -> Res<()> {
    if value.is_object() { Ok(()) } else { Err(vm.type_error(&alloc::format!("Object.{name} called on non-object"))) }
}
fn define_property(vm: &mut Vm, call: &Call) -> Res<Value> {
    need_object(vm, call.at(0), "defineProperty")?;
    let key = vm.to_key(call.at(1))?;
    define_one(vm, call.at(0), key, call.at(2))?;
    Ok(call.at(0))
}
fn define_all(vm: &mut Vm, object: Value, from: Value) -> Res<Value> {
    let from = vm.to_object(from)?;
    for key in vm.own_keys(from)? {
        if vm.get_own(from, key)?.is_some_and(|own| own.flags & E != 0) {
            let desc = vm.get(from, key)?;
            define_one(vm, object, key, desc)?;
        }
    }
    Ok(object)
}
fn define_properties(vm: &mut Vm, call: &Call) -> Res<Value> {
    need_object(vm, call.at(0), "defineProperties")?;
    define_all(vm, call.at(0), call.at(1))
}
fn create(vm: &mut Vm, call: &Call) -> Res<Value> {
    if !call.at(0).is_object() && call.at(0) != Value::NULL {
        return Err(vm.type_error("Object prototype may only be an Object or null"));
    }
    let object = vm.new_object_with(call.at(0));
    if call.at(1) == Value::UNDEF { Ok(object) } else { define_all(vm, object, call.at(1)) }
}
fn get_proto(vm: &mut Vm, call: &Call) -> Res<Value> {
    let object = vm.to_object(call.at(0))?;
    vm.get_proto(object)
}
pub fn change_proto(vm: &mut Vm, object: Value, proto: Value) -> Res<bool> {
    if object.is_class(class::PROXY) {
        return vm.proxy_set_proto(object.0, proto);
    }
    if proto_of(object.0) == proto {
        return Ok(true);
    }
    // Прототип у Object.prototype менять нельзя: на нём держится всё остальное.
    if has(object.0, NOEXT) || object == vm.p.object {
        return Ok(false);
    }
    let mut at = proto;
    while at.is_object() && !at.is_class(class::PROXY) {
        if at == object {
            return Err(vm.type_error("Cyclic __proto__ value"));
        }
        at = proto_of(at.0);
    }
    vm.set_proto(object.0, proto);
    Ok(true)
}
fn set_proto(vm: &mut Vm, call: &Call) -> Res<Value> {
    if !call.at(1).is_object() && call.at(1) != Value::NULL {
        return Err(vm.type_error("Object prototype may only be an Object or null"));
    }
    if call.at(0).is_object() && !change_proto(vm, call.at(0), call.at(1))? {
        return Err(vm.type_error("#<Object> is not extensible"));
    }
    Ok(call.at(0))
}
/// Видимые собственные свойства: 0 — имена, 1 — значения, 2 — пары.
fn list(vm: &mut Vm, value: Value, what: u8) -> Res<Value> {
    let object = vm.to_object(value)?;
    let result = vm.new_array();
    for key in vm.own_keys(object)? {
        if key.is_symbol() || vm.get_own(object, key)?.is_none_or(|own| own.flags & E == 0) {
            continue;
        }
        let name = vm.key_string(key);
        if what == 0 {
            vm.push(result, name);
            continue;
        }
        let value = vm.get(object, key)?;
        let item = if what == 1 { value } else { vm.array_of(&[name, value]) };
        vm.push(result, item);
    }
    Ok(result)
}
fn keys(vm: &mut Vm, call: &Call) -> Res<Value> {
    list(vm, call.at(0), 0)
}
fn values(vm: &mut Vm, call: &Call) -> Res<Value> {
    list(vm, call.at(0), 1)
}
fn entries(vm: &mut Vm, call: &Call) -> Res<Value> {
    list(vm, call.at(0), 2)
}
fn assign(vm: &mut Vm, call: &Call) -> Res<Value> {
    let target = vm.to_object(call.at(0))?;
    for source in call.args().iter().skip(1) {
        if source.is_nullish() {
            continue;
        }
        let source = vm.to_object(*source)?;
        for key in vm.own_keys(source)? {
            if vm.get_own(source, key)?.is_some_and(|own| own.flags & E != 0) {
                let value = vm.get(source, key)?;
                if !vm.set(target, key, value)? {
                    vm.refuse(target, key, true)?;
                }
            }
        }
    }
    Ok(target)
}
fn freeze(vm: &mut Vm, call: &Call) -> Res<Value> {
    if call.at(0).is_object() && !call.at(0).is_class(class::PROXY) {
        vm.restrict(call.at(0).0, W | C);
    }
    Ok(call.at(0))
}
fn seal(vm: &mut Vm, call: &Call) -> Res<Value> {
    if call.at(0).is_object() && !call.at(0).is_class(class::PROXY) {
        vm.restrict(call.at(0).0, C);
    }
    Ok(call.at(0))
}
fn prevent(vm: &mut Vm, call: &Call) -> Res<Value> {
    if call.at(0).is_object() && !call.at(0).is_class(class::PROXY) {
        vm.restrict(call.at(0).0, 0);
    }
    Ok(call.at(0))
}
fn extensible(vm: &mut Vm, value: Value) -> Res<bool> {
    if value.is_class(class::PROXY) { vm.proxy_extensible(value.0) } else { Ok(value.is_object() && !has(value.0, NOEXT)) }
}
fn is_extensible(vm: &mut Vm, call: &Call) -> Res<Value> {
    Ok(Value::bool(extensible(vm, call.at(0))?))
}
fn restricted(vm: &mut Vm, object: Value, flags: u32) -> Res<Value> {
    if !object.is_object() {
        return Ok(Value::TRUE);
    }
    if extensible(vm, object)? {
        return Ok(Value::FALSE);
    }
    for key in vm.own_keys(object)? {
        if let Some(own) = vm.get_own(object, key)?
            && own.flags & (if own.flags & ACC != 0 { flags & C } else { flags }) != 0
        {
            return Ok(Value::FALSE);
        }
    }
    Ok(Value::TRUE)
}
fn is_frozen(vm: &mut Vm, call: &Call) -> Res<Value> {
    restricted(vm, call.at(0), W | C)
}
fn is_sealed(vm: &mut Vm, call: &Call) -> Res<Value> {
    restricted(vm, call.at(0), C)
}
fn own_names(vm: &mut Vm, value: Value, symbols: bool) -> Res<Value> {
    let object = vm.to_object(value)?;
    let result = vm.new_array();
    for key in vm.own_keys(object)? {
        if key.is_symbol() == symbols {
            let name = vm.key_string(key);
            vm.push(result, name);
        }
    }
    Ok(result)
}
fn get_names(vm: &mut Vm, call: &Call) -> Res<Value> {
    own_names(vm, call.at(0), false)
}
fn get_symbols(vm: &mut Vm, call: &Call) -> Res<Value> {
    own_names(vm, call.at(0), true)
}
fn get_desc(vm: &mut Vm, call: &Call) -> Res<Value> {
    let object = vm.to_object(call.at(0))?;
    let key = vm.to_key(call.at(1))?;
    let own = vm.get_own(object, key)?;
    Ok(describe(vm, own))
}
fn get_descs(vm: &mut Vm, call: &Call) -> Res<Value> {
    let object = vm.to_object(call.at(0))?;
    let result = vm.new_object();
    for key in vm.own_keys(object)? {
        let own = vm.get_own(object, key)?;
        let desc = describe(vm, own);
        vm.put(result, key, desc, ALL);
    }
    Ok(result)
}
fn is(vm: &mut Vm, call: &Call) -> Res<Value> {
    Ok(Value::bool(vm.same_value(call.at(0), call.at(1))))
}
fn from_entries(vm: &mut Vm, call: &Call) -> Res<Value> {
    let result = vm.new_object();
    vm.for_of(call.at(0), |vm, pair| {
        if !pair.is_object() {
            return Err(vm.type_error("Iterator value is not an entry object"));
        }
        let key = vm.get(pair, Value::int(0))?;
        let value = vm.get(pair, Value::int(1))?;
        let key = vm.to_key(key)?;
        vm.put(result, key, value, ALL);
        Ok(())
    })?;
    Ok(result)
}
fn has_own(vm: &mut Vm, call: &Call) -> Res<Value> {
    let object = vm.to_object(call.at(0))?;
    let key = vm.to_key(call.at(1))?;
    Ok(Value::bool(vm.get_own(object, key)?.is_some()))
}
fn group_by(vm: &mut Vm, call: &Call) -> Res<Value> {
    let result = vm.new_object_with(Value::NULL);
    let (function, mut index) = (vm.need_function(call.at(1))?, 0);
    vm.for_of(call.at(0), |vm, item| {
        let key = vm.call(function, Value::UNDEF, &[item, Value::int(index)])?;
        index += 1;
        let key = vm.to_key(key)?;
        let mut group = vm.get(result, key)?;
        if group == Value::UNDEF {
            group = vm.new_array();
            vm.put(result, key, group, ALL);
        }
        vm.push(group, item);
        Ok(())
    })?;
    Ok(result)
}

fn has_own_property(vm: &mut Vm, call: &Call) -> Res<Value> {
    let key = vm.to_key(call.at(0))?;
    let object = vm.to_object(call.this)?;
    Ok(Value::bool(vm.get_own(object, key)?.is_some()))
}
fn is_prototype_of(vm: &mut Vm, call: &Call) -> Res<Value> {
    let mut at = call.at(0);
    while at.is_object() {
        at = vm.get_proto(at)?;
        if at == call.this {
            return Ok(Value::TRUE);
        }
    }
    Ok(Value::FALSE)
}
fn is_enumerable(vm: &mut Vm, call: &Call) -> Res<Value> {
    let key = vm.to_key(call.at(0))?;
    let object = vm.to_object(call.this)?;
    Ok(Value::bool(vm.get_own(object, key)?.is_some_and(|own| own.flags & E != 0)))
}
pub fn to_string(vm: &mut Vm, call: &Call) -> Res<Value> {
    if call.this.is_nullish() {
        return Ok(vm.text(if call.this == Value::NULL { "[object Null]" } else { "[object Undefined]" }));
    }
    let object = vm.to_object(call.this)?;
    let tag = vm.get(object, vm.sym.to_string_tag)?;
    if tag.is_string() {
        let tag = vm.chars(tag).text();
        return Ok(vm.text(&alloc::format!("[object {tag}]")));
    }
    let name = match class_of(object.0) {
        _ if array::is_array(object) => "Array",
        _ if vm.is_callable(object) => "Function",
        class::ERROR => "Error",
        class::DATE => "Date",
        class::REGEXP => "RegExp",
        class::ARGUMENTS => "Arguments",
        class::WRAPPER => {
            let value = Value(data(object.0, 0));
            if value.is_string() {
                "String"
            } else if value.is_number() {
                "Number"
            } else if value.is_bool() {
                "Boolean"
            } else {
                "Object"
            }
        }
        _ => "Object",
    };
    Ok(vm.text(&alloc::format!("[object {name}]")))
}
fn to_locale(vm: &mut Vm, call: &Call) -> Res<Value> {
    vm.call_n(call.this, N::to_string, &[])
}
fn value_of(vm: &mut Vm, call: &Call) -> Res<Value> {
    vm.to_object(call.this)
}
fn proto_get(vm: &mut Vm, call: &Call) -> Res<Value> {
    let object = vm.to_object(call.this)?;
    vm.get_proto(object)
}
fn proto_set(vm: &mut Vm, call: &Call) -> Res<Value> {
    if call.this.is_object() && (call.at(0).is_object() || call.at(0) == Value::NULL) {
        change_proto(vm, call.this, call.at(0))?;
    }
    Ok(Value::UNDEF)
}
/// `__defineGetter__` и `__defineSetter__`: старая запись того же `defineProperty`.
fn old_define(vm: &mut Vm, call: &Call, get: bool) -> Res<Value> {
    let key = vm.to_key(call.at(0))?;
    let function = vm.need_function(call.at(1))?;
    let desc = Desc { get: get.then_some(function), set: (!get).then_some(function), flags: E | C, named: E | C, ..Desc::default() };
    let object = vm.to_object(call.this)?;
    vm.define(object, key, desc)?;
    Ok(Value::UNDEF)
}
fn old_define_get(vm: &mut Vm, call: &Call) -> Res<Value> {
    old_define(vm, call, true)
}
fn old_define_set(vm: &mut Vm, call: &Call) -> Res<Value> {
    old_define(vm, call, false)
}
fn old_lookup(vm: &mut Vm, call: &Call, at: u32) -> Res<Value> {
    let key = vm.to_key(call.at(0))?;
    let mut object = vm.to_object(call.this)?;
    while object.is_object() {
        if let Some(own) = vm.get_own(object, key)? {
            return Ok(if own.flags & ACC != 0 { rdv(own.value.0 + at) } else { Value::UNDEF });
        }
        object = vm.get_proto(object)?;
    }
    Ok(Value::UNDEF)
}
fn old_lookup_get(vm: &mut Vm, call: &Call) -> Res<Value> {
    old_lookup(vm, call, 4)
}
fn old_lookup_set(vm: &mut Vm, call: &Call) -> Res<Value> {
    old_lookup(vm, call, 8)
}
#[rustfmt::skip]
pub fn setup(vm: &mut Vm) {
    let proto = vm.p.object;
    vm.class("Object", 1, new, proto, &[
        ("hasOwnProperty", 1, has_own_property), ("isPrototypeOf", 1, is_prototype_of), ("propertyIsEnumerable", 1, is_enumerable),
        ("toString", 0, to_string), ("toLocaleString", 0, to_locale), ("valueOf", 0, value_of),
        ("get __proto__", 0, proto_get), ("set __proto__", 1, proto_set), ("__defineGetter__", 2, old_define_get), ("__defineSetter__", 2, old_define_set),
        ("__lookupGetter__", 1, old_lookup_get), ("__lookupSetter__", 1, old_lookup_set),
    ], &[
        ("defineProperty", 3, define_property), ("defineProperties", 2, define_properties), ("create", 2, create), ("getPrototypeOf", 1, get_proto),
        ("setPrototypeOf", 2, set_proto), ("keys", 1, keys), ("values", 1, values), ("entries", 1, entries), ("assign", 2, assign),
        ("freeze", 1, freeze), ("seal", 1, seal), ("preventExtensions", 1, prevent), ("isExtensible", 1, is_extensible),
        ("isFrozen", 1, is_frozen), ("isSealed", 1, is_sealed), ("getOwnPropertyNames", 1, get_names), ("getOwnPropertySymbols", 1, get_symbols),
        ("getOwnPropertyDescriptor", 2, get_desc), ("getOwnPropertyDescriptors", 1, get_descs), ("is", 2, is), ("fromEntries", 1, from_entries),
        ("hasOwn", 2, has_own), ("groupBy", 2, group_by),
    ]);
}
