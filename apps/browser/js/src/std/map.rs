//! Map, Set и слабые ссылки.
//!
//! Записи лежат подряд в порядке добавления, рядом — таблица «остаток хеша → номер первой записи». Удалённая запись остаётся дыркой,
//! пока таблица не перестроится. Обход, начатый до перестройки, помнит старый список; из него есть ссылка на новый, а новое место
//! равно числу живых записей перед старым.
use super::*;
use crate::strings::chars;

/// Запись: ключ, значение, номер следующей с тем же остатком. Перед ними в ячейке одно слово — новый список.
const FIRST: u32 = 12 + 4;
fn entry(entries: u32, index: u32) -> u32 {
    entries + FIRST + index * 12
}
pub fn hash(value: Value) -> u32 {
    let mix = |word: u32| (word ^ word >> 15).wrapping_mul(0x9E37_79B1).rotate_left(13);
    match value.kind() {
        kind::STRING => {
            let known = rd(value.0 + 8);
            if known != 0 {
                return mix(known);
            }
            let hash = chars(value.0).hash();
            wr(value.0 + 8, hash);
            mix(hash)
        }
        kind::DOUBLE => mix(rd(value.0 + 8) ^ rd(value.0 + 12)),
        kind::BIGINT => mix(rd(value.0 + 8)),
        _ => mix(value.0),
    }
}
/// −0 и 0 — один ключ; верёвка — та же строка.
fn normal(vm: &mut Vm, key: Value) -> Value {
    if key.is_double() && Vm::double(key) == 0.0 {
        return Value::int(0);
    }
    if key.kind() == kind::ROPE { Value(vm.flat(key)) } else { key }
}
pub fn new(vm: &mut Vm, class: u8, proto: Value) -> Value {
    let map = Value(vm.new_class(class, proto));
    rebuild(vm, map.0, 4);
    map
}
/// Новый список на `cap` записей, живые записи переписываются в него подряд. `false` — для него нет места.
fn rebuild(vm: &mut Vm, map: u32, cap: u32) -> bool {
    let (old, used) = (data(map, 0), data(map, 2));
    let words = 1 + cap * 3;
    let bytes = 12 + words * 4;
    // Вместе с таблицей поиска, она вдвое меньше.
    if vm.crowded(bytes as usize * 3 / 2) {
        return false;
    }
    let entries = vm.heap.take(bytes);
    wr(entries, kind::ELEMS as u32);
    wr(entries + 4, words);
    wr(entries + 8, words);
    for word in 0..words {
        wrv(entries + 12 + word * 4, Value::UNDEF);
    }
    let slots = (cap + cap / 2).next_power_of_two();
    let bytes = 8 + slots * 4;
    let table = vm.heap.take(bytes);
    wr(table, kind::RAW as u32);
    wr(table + 4, slots * 4);
    for slot in 0..slots {
        wr(table + 8 + slot * 4, 0);
    }
    set_data(map, 0, entries);
    set_data(map, 1, table);
    set_data(map, 4, slots);
    let mut live = 0;
    if old != 0 {
        for index in 0..used {
            let from = entry(old, index);
            if rdv(from) != Value::HOLE {
                insert(map, live, rdv(from), rdv(from + 4));
                live += 1;
            }
        }
        wr(old + 12, entries);
    }
    set_data(map, 2, live);
    set_data(map, 3, live);
    true
}
fn insert(map: u32, index: u32, key: Value, value: Value) {
    let (entries, table) = (data(map, 0), data(map, 1));
    let slot = table + 8 + (hash(key) & (data(map, 4) - 1)) * 4;
    let at = entry(entries, index);
    wrv(at, key);
    wrv(at + 4, value);
    wrv(at + 8, Value::int(rd(slot) as i32));
    wr(slot, index + 1);
}
fn find(vm: &mut Vm, map: u32, key: Value) -> Option<u32> {
    let mut index = rd(data(map, 1) + 8 + (hash(key) & (data(map, 4) - 1)) * 4);
    while index != 0 {
        let at = entry(data(map, 0), index - 1);
        if vm.same_value_zero(rdv(at), key) {
            return Some(at);
        }
        index = rdv(at + 8).as_int() as u32;
    }
    None
}
pub fn get(vm: &mut Vm, map: Value, key: Value) -> Option<Value> {
    let key = normal(vm, key);
    find(vm, map.0, key).map(|at| rdv(at + 4))
}
pub fn set(vm: &mut Vm, map: Value, key: Value, value: Value) {
    let key = normal(vm, key);
    if let Some(at) = find(vm, map.0, key) {
        wrv(at + 4, value);
        return;
    }
    let cap = (rd(data(map.0, 0) + 4) - 1) / 3;
    if data(map.0, 2) == cap {
        // Половина — дырки: хватит прежнего размера.
        let live = data(map.0, 3);
        if !rebuild(vm, map.0, if live * 2 < cap { cap } else { cap * 2 }) {
            return;
        }
    }
    let index = data(map.0, 2);
    insert(map.0, index, key, value);
    set_data(map.0, 2, index + 1);
    set_data(map.0, 3, data(map.0, 3) + 1);
}
pub fn remove(vm: &mut Vm, map: Value, key: Value) -> bool {
    let key = normal(vm, key);
    let Some(at) = find(vm, map.0, key) else { return false };
    wrv(at, Value::HOLE);
    wrv(at + 4, Value::UNDEF);
    set_data(map.0, 3, data(map.0, 3) - 1);
    true
}
/// Следующая живая запись. `entries` и `index` хранит обход.
pub fn next(map: u32, entries: &mut u32, index: &mut u32) -> Option<(Value, Value)> {
    if *entries == 0 || Value(*entries) == Value::UNDEF {
        *entries = data(map, 0);
    }
    while *entries != data(map, 0) {
        *index = (0..*index).filter(|at| rdv(entry(*entries, *at)) != Value::HOLE).count() as u32;
        *entries = rd(*entries + 12);
    }
    while *index < data(map, 2) {
        let at = entry(*entries, *index);
        *index += 1;
        if rdv(at) != Value::HOLE {
            return Some((rdv(at), rdv(at + 4)));
        }
    }
    None
}

fn new_map(vm: &mut Vm, call: &Call) -> Res<Value> {
    vm.need_new(call, "Map")?;
    let proto = vm.proto_for(call, vm.p.map)?;
    let map = new(vm, class::MAP, proto);
    fill_pairs(vm, map, call.at(0), N::set)?;
    Ok(map)
}
fn fill_pairs(vm: &mut Vm, map: Value, from: Value, method: N) -> Res<()> {
    if from.is_nullish() {
        return Ok(());
    }
    let add = vm.get_n(map, method)?;
    vm.for_of(from, |vm, item| {
        if method == N::add {
            return vm.call(add, map, &[item]).map(|_| ());
        }
        if !item.is_object() {
            let what = vm.about(item);
            return Err(vm.type_error(&alloc::format!("Iterator value {what} is not an entry object")));
        }
        let key = vm.get(item, Value::int(0))?;
        let value = vm.get(item, Value::int(1))?;
        vm.call(add, map, &[key, value]).map(|_| ())
    })
}
fn new_set(vm: &mut Vm, call: &Call) -> Res<Value> {
    vm.need_new(call, "Set")?;
    let proto = vm.proto_for(call, vm.p.set)?;
    let set = new(vm, class::SET, proto);
    fill_pairs(vm, set, call.at(0), N::add)?;
    Ok(set)
}
fn map_get(vm: &mut Vm, call: &Call) -> Res<Value> {
    vm.need(call.this, class::MAP, "Map.prototype.get")?;
    Ok(get(vm, call.this, call.at(0)).unwrap_or(Value::UNDEF))
}
fn map_set(vm: &mut Vm, call: &Call) -> Res<Value> {
    vm.need(call.this, class::MAP, "Map.prototype.set")?;
    set(vm, call.this, call.at(0), call.at(1));
    Ok(call.this)
}
fn set_add(vm: &mut Vm, call: &Call) -> Res<Value> {
    vm.need(call.this, class::SET, "Set.prototype.add")?;
    set(vm, call.this, call.at(0), call.at(0));
    Ok(call.this)
}
fn either(vm: &mut Vm, value: Value) -> Res<()> {
    if value.is_class(class::MAP) || value.is_class(class::SET) { Ok(()) } else { Err(vm.type_error("Method called on incompatible receiver")) }
}
fn has_it(vm: &mut Vm, call: &Call) -> Res<Value> {
    either(vm, call.this)?;
    Ok(Value::bool(get(vm, call.this, call.at(0)).is_some()))
}
fn delete(vm: &mut Vm, call: &Call) -> Res<Value> {
    either(vm, call.this)?;
    Ok(Value::bool(remove(vm, call.this, call.at(0))))
}
fn clear(vm: &mut Vm, call: &Call) -> Res<Value> {
    either(vm, call.this)?;
    for index in 0..data(call.this.0, 2) {
        wrv(entry(data(call.this.0, 0), index), Value::HOLE);
    }
    rebuild(vm, call.this.0, 4);
    Ok(Value::UNDEF)
}
fn size(vm: &mut Vm, call: &Call) -> Res<Value> {
    either(vm, call.this)?;
    Ok(Value::int(data(call.this.0, 3) as i32))
}
fn for_each(vm: &mut Vm, call: &Call) -> Res<Value> {
    either(vm, call.this)?;
    let function = vm.need_function(call.at(0))?;
    // Обход держит старый список записей: значит, список должен видеть и сборщик мусора.
    let it = iter::make(vm, vm.p.map_iterator, call.this, iter::MAP + iter::ENTRIES, Value::UNDEF);
    loop {
        let (mut entries, mut index) = (data(it.0, 3), data(it.0, 2));
        let found = next(call.this.0, &mut entries, &mut index);
        set_data(it.0, 3, entries);
        set_data(it.0, 2, index);
        let Some((key, value)) = found else { return Ok(Value::UNDEF) };
        vm.call(function, call.at(1), &[value, key, call.this])?;
    }
}
fn iterate(vm: &mut Vm, call: &Call, kind: u32) -> Res<Value> {
    either(vm, call.this)?;
    let proto = if call.this.is_class(class::MAP) { vm.p.map_iterator } else { vm.p.set_iterator };
    Ok(iter::make(vm, proto, call.this, iter::MAP + kind, Value::UNDEF))
}
fn keys(vm: &mut Vm, call: &Call) -> Res<Value> {
    iterate(vm, call, iter::KEYS)
}
fn values(vm: &mut Vm, call: &Call) -> Res<Value> {
    iterate(vm, call, iter::VALUES)
}
fn entries(vm: &mut Vm, call: &Call) -> Res<Value> {
    iterate(vm, call, iter::ENTRIES)
}
fn group_by(vm: &mut Vm, call: &Call) -> Res<Value> {
    let result = new(vm, class::MAP, vm.p.map);
    let (function, mut index) = (vm.need_function(call.at(1))?, 0);
    vm.for_of(call.at(0), |vm, item| {
        let key = vm.call(function, Value::UNDEF, &[item, Value::int(index)])?;
        index += 1;
        let group = match get(vm, result, key) {
            Some(group) => group,
            None => {
                let group = vm.new_array();
                set(vm, result, key, group);
                group
            }
        };
        vm.push(group, item);
        Ok(())
    })?;
    Ok(result)
}
/// Второе множество в действиях над множествами: им может быть всё, у чего есть `size`, `has` и `keys`.
struct Other {
    object: Value,
    size: f64,
    has: Value,
    keys: Value,
}
impl Other {
    fn read(vm: &mut Vm, call: &Call) -> Res<Other> {
        vm.need(call.this, class::SET, "Set.prototype method")?;
        let object = call.at(0);
        if !object.is_object() {
            return Err(vm.type_error("Set operation expects a set-like object"));
        }
        let size = vm.get_n(object, N::size)?;
        let size = vm.to_number(size)?;
        if size.is_nan() {
            return Err(vm.type_error("The .size property is NaN"));
        }
        let size = crate::float::trunc(size);
        if size < 0.0 {
            return Err(vm.range_error("The .size property is negative"));
        }
        let has = vm.get_n(object, N::has)?;
        let has = vm.need_function(has)?;
        let keys = vm.get_text(object, "keys")?;
        Ok(Other { object, size, has, keys: vm.need_function(keys)? })
    }
    fn has(&self, vm: &mut Vm, key: Value) -> Res<bool> {
        let answer = vm.call(self.has, self.object, &[key])?;
        Ok(vm.truth(answer))
    }
    /// Пройти по ключам второго множества; `each` отвечает, идти ли дальше.
    fn each(&self, vm: &mut Vm, mut each: impl FnMut(&mut Vm, Value) -> bool) -> Res<()> {
        let it = vm.call(self.keys, self.object, &[])?;
        vm.temps.push(it);
        let next = vm.get_n(it, N::next)?;
        loop {
            let step = vm.call(next, it, &[])?;
            if !step.is_object() {
                return Err(vm.type_error("Iterator result is not an object"));
            }
            let done = vm.get_n(step, N::done)?;
            if vm.truth(done) {
                return Ok(());
            }
            let key = vm.get_n(step, N::value)?;
            if !each(vm, key) {
                let close = vm.get_n(it, N::ret)?;
                if !close.is_nullish() {
                    vm.call(close, it, &[])?;
                }
                return Ok(());
            }
        }
    }
}
/// Действия над множествами: 0 — объединение, 1 — пересечение, 2 — разность, 3 — всё, что только в одном.
fn combine(vm: &mut Vm, call: &Call, how: u8) -> Res<Value> {
    let other = Other::read(vm, call)?;
    let result = new(vm, class::SET, vm.p.set);
    vm.temps.push(result);
    let this = call.this;
    // Идут по меньшему множеству: от этого зависит порядок ответа.
    let by_other = matches!(how, 1 | 2) && data(this.0, 3) as f64 > other.size;
    if !(how == 1 && by_other) {
        let (mut from, mut index) = (0, 0);
        while let Some((key, _)) = next(this.0, &mut from, &mut index) {
            if matches!(how, 0 | 3) || by_other || other.has(vm, key)? == (how == 1) {
                set(vm, result, key, key);
            }
        }
    }
    if matches!(how, 0 | 3) || by_other {
        other.each(vm, |vm, key| {
            match how {
                0 => set(vm, result, key, key),
                1 if get(vm, this, key).is_some() => set(vm, result, key, key),
                1 => {}
                3 if get(vm, this, key).is_none() => set(vm, result, key, key),
                _ => {
                    remove(vm, result, key);
                }
            }
            true
        })?;
    }
    Ok(result)
}
fn union(vm: &mut Vm, call: &Call) -> Res<Value> {
    combine(vm, call, 0)
}
fn intersection(vm: &mut Vm, call: &Call) -> Res<Value> {
    combine(vm, call, 1)
}
fn difference(vm: &mut Vm, call: &Call) -> Res<Value> {
    combine(vm, call, 2)
}
fn symmetric(vm: &mut Vm, call: &Call) -> Res<Value> {
    combine(vm, call, 3)
}
fn subset(vm: &mut Vm, call: &Call) -> Res<Value> {
    let other = Other::read(vm, call)?;
    if data(call.this.0, 3) as f64 > other.size {
        return Ok(Value::FALSE);
    }
    let (mut from, mut index) = (0, 0);
    while let Some((key, _)) = next(call.this.0, &mut from, &mut index) {
        if !other.has(vm, key)? {
            return Ok(Value::FALSE);
        }
    }
    Ok(Value::TRUE)
}
fn superset(vm: &mut Vm, call: &Call) -> Res<Value> {
    let other = Other::read(vm, call)?;
    if (data(call.this.0, 3) as f64) < other.size {
        return Ok(Value::FALSE);
    }
    let mut all = true;
    other.each(vm, |vm, key| {
        all = get(vm, call.this, key).is_some();
        all
    })?;
    Ok(Value::bool(all))
}
fn disjoint(vm: &mut Vm, call: &Call) -> Res<Value> {
    let other = Other::read(vm, call)?;
    let mut apart = true;
    if data(call.this.0, 3) as f64 > other.size {
        other.each(vm, |vm, key| {
            apart = get(vm, call.this, key).is_none();
            apart
        })?;
        return Ok(Value::bool(apart));
    }
    let (mut from, mut index) = (0, 0);
    while let Some((key, _)) = next(call.this.0, &mut from, &mut index) {
        if other.has(vm, key)? {
            return Ok(Value::FALSE);
        }
    }
    Ok(Value::TRUE)
}

// ───────── Слабые ─────────

// Значение WeakMap хранится у самого ключа, под закрытым именем. Умрёт ключ — умрёт и значение: ровно то, что нужно.
fn weak_name(vm: &mut Vm, value: Value) -> Res<Value> {
    vm.need(value, class::WEAKMAP, "WeakMap method")?;
    Ok(Value(data(value.0, 0)))
}
fn new_weak(vm: &mut Vm, call: &Call, usual: Value, method: N) -> Res<Value> {
    vm.need_new(call, "WeakMap")?;
    let proto = vm.proto_for(call, usual)?;
    let map = Value(vm.new_class(class::WEAKMAP, proto));
    let name = vm.new_symbol(Value::UNDEF, PRIVATE);
    set_data(map.0, 0, name.0);
    fill_pairs(vm, map, call.at(0), method)?;
    Ok(map)
}
fn new_weakmap(vm: &mut Vm, call: &Call) -> Res<Value> {
    new_weak(vm, call, vm.p.weakmap, N::set)
}
fn new_weakset(vm: &mut Vm, call: &Call) -> Res<Value> {
    new_weak(vm, call, vm.p.weakset, N::add)
}
fn weak_find(key: Value, name: Value) -> Option<u32> {
    if !key.is_object() {
        return None;
    }
    let (index, _) = crate::objects::find(shape_of(key.0), name)?;
    let at = slot(key.0, index);
    (rdv(at) != Value::HOLE).then_some(at)
}
fn weak_put(vm: &mut Vm, call: &Call, value: Value) -> Res<Value> {
    let (name, key) = (weak_name(vm, call.this)?, call.at(0));
    if !key.is_object() {
        return Err(vm.type_error("Invalid value used as weak map key"));
    }
    match crate::objects::find(shape_of(key.0), name) {
        Some((index, _)) => wrv(slot(key.0, index), value),
        None => vm.put_named(key.0, name, value, W),
    }
    Ok(call.this)
}
fn weak_set(vm: &mut Vm, call: &Call) -> Res<Value> {
    weak_put(vm, call, call.at(1))
}
fn weak_add(vm: &mut Vm, call: &Call) -> Res<Value> {
    weak_put(vm, call, Value::TRUE)
}
fn weak_get(vm: &mut Vm, call: &Call) -> Res<Value> {
    let name = weak_name(vm, call.this)?;
    Ok(weak_find(call.at(0), name).map_or(Value::UNDEF, rdv))
}
fn weak_has(vm: &mut Vm, call: &Call) -> Res<Value> {
    let name = weak_name(vm, call.this)?;
    Ok(Value::bool(weak_find(call.at(0), name).is_some()))
}
fn weak_delete(vm: &mut Vm, call: &Call) -> Res<Value> {
    let name = weak_name(vm, call.this)?;
    let found = weak_find(call.at(0), name);
    if let Some(at) = found {
        wrv(at, Value::HOLE);
    }
    Ok(Value::bool(found.is_some()))
}
fn new_weakref(vm: &mut Vm, call: &Call) -> Res<Value> {
    vm.need_new(call, "WeakRef")?;
    if !call.at(0).is_cell() {
        return Err(vm.type_error("WeakRef: target must be an object"));
    }
    let proto = vm.proto_for(call, vm.p.weakref)?;
    let weak = vm.new_class(class::WEAKREF, proto);
    set_data(weak, 0, call.at(0).0);
    Ok(Value(weak))
}
fn deref(vm: &mut Vm, call: &Call) -> Res<Value> {
    vm.need(call.this, class::WEAKREF, "WeakRef.prototype.deref")?;
    let target = data(call.this.0, 0);
    Ok(if target == 0 { Value::UNDEF } else { Value(target) })
}
/// О смерти объектов движок не сообщает: стандарт это разрешает.
fn new_finalization(vm: &mut Vm, call: &Call) -> Res<Value> {
    vm.need_new(call, "FinalizationRegistry")?;
    let proto = vm.proto_for(call, vm.p.finalization)?;
    Ok(vm.new_object_with(proto))
}
fn nothing(_: &mut Vm, _: &Call) -> Res<Value> {
    Ok(Value::UNDEF)
}
#[rustfmt::skip]
pub fn setup(vm: &mut Vm) {
    let map = vm.new_proto(vm.p.object);
    vm.p.map = map;
    vm.class("Map", 0, new_map, map, &[
        ("get", 1, map_get), ("set", 2, map_set), ("has", 1, has_it), ("delete", 1, delete), ("clear", 0, clear), ("get size", 0, size),
        ("forEach", 1, for_each), ("keys", 0, keys), ("values", 0, values), ("entries", 0, entries),
    ], &[("groupBy", 2, group_by), ("get @@species", 0, returns_this)]);
    let entries = vm.name("entries");
    let entries = vm.plain(map, entries);
    vm.hidden(map, "@@iterator", entries);
    vm.tag(map, "Map");
    let set = vm.new_proto(vm.p.object);
    vm.p.set = set;
    vm.class("Set", 0, new_set, set, &[
        ("add", 1, set_add), ("has", 1, has_it), ("delete", 1, delete), ("clear", 0, clear), ("get size", 0, size), ("forEach", 1, for_each),
        ("values", 0, values), ("entries", 0, self::entries), ("union", 1, union), ("intersection", 1, intersection), ("difference", 1, difference),
        ("symmetricDifference", 1, symmetric), ("isSubsetOf", 1, subset), ("isSupersetOf", 1, superset), ("isDisjointFrom", 1, disjoint),
    ], &[("get @@species", 0, returns_this)]);
    let values = vm.name("values");
    let values = vm.plain(set, values);
    vm.hidden(set, "@@iterator", values);
    vm.hidden(set, "keys", values);
    vm.tag(set, "Set");
    let weakmap = vm.new_proto(vm.p.object);
    vm.p.weakmap = weakmap;
    vm.class("WeakMap", 0, new_weakmap, weakmap, &[("get", 1, weak_get), ("set", 2, weak_set), ("has", 1, weak_has), ("delete", 1, weak_delete)], &[]);
    vm.tag(weakmap, "WeakMap");
    let weakset = vm.new_proto(vm.p.object);
    vm.p.weakset = weakset;
    vm.class("WeakSet", 0, new_weakset, weakset, &[("add", 1, weak_add), ("has", 1, weak_has), ("delete", 1, weak_delete)], &[]);
    vm.tag(weakset, "WeakSet");
    let weakref = vm.new_proto(vm.p.object);
    vm.p.weakref = weakref;
    vm.class("WeakRef", 1, new_weakref, weakref, &[("deref", 0, deref)], &[]);
    vm.tag(weakref, "WeakRef");
    let finalization = vm.new_proto(vm.p.object);
    vm.p.finalization = finalization;
    vm.class("FinalizationRegistry", 1, new_finalization, finalization, &[("register", 2, nothing), ("unregister", 1, nothing)], &[]);
}
