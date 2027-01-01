//! Proxy — объект, который на всё отвечает функциями программы, — и Reflect: те же действия обычными функциями.
use super::*;
use crate::Desc;
use alloc::{format, vec::Vec};

fn target(proxy: u32) -> Value {
    Value(data(proxy, 0))
}
impl Vm {
    /// Функция-ловушка с этим именем. `None` — её нет, действие достаётся самому объекту.
    fn trap(&mut self, proxy: u32, name: N) -> Res<Option<(Value, Value)>> {
        self.deep()?;
        let handler = Value(data(proxy, 1));
        if handler == Value::NULL {
            let name = crate::strings::NAMES[name as usize];
            return Err(self.type_error(&format!("Cannot perform '{name}' on a proxy that has been revoked")));
        }
        let function = self.get_n(handler, name)?;
        if function.is_nullish() { Ok(None) } else { Ok(Some((function, handler))) }
    }
    pub fn proxy_get(&mut self, proxy: u32, key: Value, receiver: Value) -> Res<Value> {
        // Закрытые поля и записи WeakMap хранятся на самом Proxy и ловушек не касаются.
        let Some((function, handler)) = self.trap(proxy, N::get)? else { return self.get_as(target(proxy), key, receiver) };
        let name = self.key_string(key);
        self.call(function, handler, &[target(proxy), name, receiver])
    }
    pub fn proxy_set(&mut self, proxy: u32, key: Value, value: Value, receiver: Value) -> Res<bool> {
        let Some((function, handler)) = self.trap(proxy, N::set)? else { return self.set_as(target(proxy), key, value, receiver) };
        let name = self.key_string(key);
        let answer = self.call(function, handler, &[target(proxy), name, value, receiver])?;
        Ok(self.truth(answer))
    }
    fn ask(&mut self, proxy: u32, name: N, key: Value) -> Res<Option<bool>> {
        let Some((function, handler)) = self.trap(proxy, name)? else { return Ok(None) };
        let args = [target(proxy), if key == Value::HOLE { key } else { self.key_string(key) }];
        let answer = self.call(function, handler, if key == Value::HOLE { &args[..1] } else { &args })?;
        Ok(Some(self.truth(answer)))
    }
    pub fn proxy_delete(&mut self, proxy: u32, key: Value) -> Res<bool> {
        match self.ask(proxy, N::delete_property, key)? {
            Some(answer) => Ok(answer),
            None => self.delete(target(proxy), key),
        }
    }
    pub fn proxy_has(&mut self, proxy: u32, key: Value) -> Res<bool> {
        match self.ask(proxy, N::has, key)? {
            Some(answer) => Ok(answer),
            None => self.has_property(target(proxy), key),
        }
    }
    pub fn proxy_extensible(&mut self, proxy: u32) -> Res<bool> {
        match self.ask(proxy, N::is_extensible, Value::HOLE)? {
            Some(answer) => Ok(answer),
            None => {
                let object = target(proxy);
                if object.is_class(class::PROXY) { self.proxy_extensible(object.0) } else { Ok(!has(object.0, NOEXT)) }
            }
        }
    }
    pub fn proxy_own(&mut self, proxy: u32, key: Value) -> Res<Option<Own>> {
        let Some((function, handler)) = self.trap(proxy, N::get_own_property_descriptor)? else { return self.get_own(target(proxy), key) };
        let name = self.key_string(key);
        let answer = self.call(function, handler, &[target(proxy), name])?;
        if answer == Value::UNDEF {
            return Ok(None);
        }
        let desc = object::read_desc(self, answer)?;
        let accessor = desc.get.is_some() || desc.set.is_some();
        let value = if accessor {
            self.new_pair(desc.get.unwrap_or(Value::UNDEF), desc.set.unwrap_or(Value::UNDEF))
        } else {
            desc.value.unwrap_or(Value::UNDEF)
        };
        Ok(Some(Own { value, flags: if accessor { desc.flags & !W | ACC } else { desc.flags }, at: 0 }))
    }
    pub fn proxy_proto(&mut self, proxy: u32) -> Res<Value> {
        match self.trap(proxy, N::get_prototype_of)? {
            Some((function, handler)) => self.call(function, handler, &[target(proxy)]),
            None => self.get_proto(target(proxy)),
        }
    }
    pub fn proxy_set_proto(&mut self, proxy: u32, proto: Value) -> Res<bool> {
        let Some((function, handler)) = self.trap(proxy, N::set_prototype_of)? else { return object::change_proto(self, target(proxy), proto) };
        let answer = self.call(function, handler, &[target(proxy), proto])?;
        Ok(self.truth(answer))
    }
    pub fn proxy_keys(&mut self, proxy: u32) -> Res<Vec<Value>> {
        let Some((function, handler)) = self.trap(proxy, N::own_keys)? else { return self.own_keys(target(proxy)) };
        let list = self.call(function, handler, &[target(proxy)])?;
        if !list.is_object() {
            return Err(self.type_error("CreateListFromArrayLike called on non-object"));
        }
        let size = self.get_n(list, N::length)?;
        let size = self.to_length(size)?;
        let mut keys = Vec::new();
        for index in 0..size as u32 {
            let index = array::index_key(self, index as usize);
            let name = self.get(list, index)?;
            if !name.is_string() && !name.is_symbol() {
                let what = self.about(name);
                return Err(self.type_error(&format!("{what} is not a valid property name")));
            }
            keys.push(self.to_key(name)?);
        }
        self.temps.extend_from_slice(&keys);
        Ok(keys)
    }
    pub fn proxy_define(&mut self, proxy: u32, key: Value, want: Desc) -> Res<bool> {
        let Some((function, handler)) = self.trap(proxy, N::define_property)? else { return self.define(target(proxy), key, want) };
        let desc = self.new_object();
        for (name, value) in [(N::value, want.value), (N::get, want.get), (N::set, want.set)] {
            if let Some(value) = value {
                self.put(desc, self.n(name), value, ALL);
            }
        }
        for (name, flag) in [(N::writable, W), (N::enumerable, E), (N::configurable, C)] {
            if want.named & flag != 0 && !(flag == W && (want.get.is_some() || want.set.is_some())) {
                self.put(desc, self.n(name), Value::bool(want.flags & flag != 0), ALL);
            }
        }
        let name = self.key_string(key);
        let answer = self.call(function, handler, &[target(proxy), name, desc])?;
        Ok(self.truth(answer))
    }
    pub fn proxy_call(&mut self, proxy: Value, this: Value, args: &[Value], new_target: Value) -> Res<Value> {
        let new = new_target != Value::UNDEF;
        match self.trap(proxy.0, if new { N::construct } else { N::apply })? {
            None if new => self.construct(target(proxy.0), args, if new_target == proxy { target(proxy.0) } else { new_target }),
            None => self.call(target(proxy.0), this, args),
            Some((function, handler)) => {
                let list = self.array_of(args);
                if !new {
                    return self.call(function, handler, &[target(proxy.0), this, list]);
                }
                let result = self.call(function, handler, &[target(proxy.0), list, new_target])?;
                if result.is_object() { Ok(result) } else { Err(self.type_error("proxy [[Construct]] must return an object")) }
            }
        }
    }
}
fn make(vm: &mut Vm, target: Value, handler: Value) -> Res<Value> {
    if !target.is_object() || !handler.is_object() {
        return Err(vm.type_error("Cannot create proxy with a non-object as target or handler"));
    }
    let proxy = vm.new_class(class::PROXY, Value::NULL);
    set_data(proxy, 0, target.0);
    set_data(proxy, 1, handler.0);
    if vm.is_callable(target) {
        set_flag(proxy, CALLABLE);
    }
    Ok(Value(proxy))
}
fn new(vm: &mut Vm, call: &Call) -> Res<Value> {
    vm.need_new(call, "Proxy")?;
    make(vm, call.at(0), call.at(1))
}
fn revocable(vm: &mut Vm, call: &Call) -> Res<Value> {
    let proxy = make(vm, call.at(0), call.at(1))?;
    let revoke = vm.with_data("", 0, revoke, proxy);
    let result = vm.new_object();
    vm.put_text(result, "proxy", proxy);
    vm.put_text(result, "revoke", revoke);
    Ok(result)
}
fn revoke(_: &mut Vm, call: &Call) -> Res<Value> {
    set_data(call.data().0, 1, Value::NULL.0);
    Ok(Value::UNDEF)
}

// ───────── Reflect ─────────

fn need(vm: &mut Vm, call: &Call) -> Res<Value> {
    if call.at(0).is_object() {
        return Ok(call.at(0));
    }
    let name = vm.natives[data(call.callee.0, 0) as usize].name;
    Err(vm.type_error(&format!("Reflect.{name} called on non-object")))
}
fn r_apply(vm: &mut Vm, call: &Call) -> Res<Value> {
    vm.need_function(call.at(0))?;
    let args = function::list_of(vm, call.at(2))?;
    vm.call(call.at(0), call.at(1), &args)
}
fn r_construct(vm: &mut Vm, call: &Call) -> Res<Value> {
    let new_target = if call.argc > 2 { call.at(2) } else { call.at(0) };
    if !vm.is_constructor(call.at(0)) || !vm.is_constructor(new_target) {
        let what = vm.about(call.at(0));
        return Err(vm.type_error(&format!("{what} is not a constructor")));
    }
    let args = function::list_of(vm, call.at(1))?;
    vm.construct(call.at(0), &args, new_target)
}
fn r_get(vm: &mut Vm, call: &Call) -> Res<Value> {
    let object = need(vm, call)?;
    let key = vm.to_key(call.at(1))?;
    vm.get_as(object, key, if call.argc > 2 { call.at(2) } else { object })
}
fn r_set(vm: &mut Vm, call: &Call) -> Res<Value> {
    let object = need(vm, call)?;
    let key = vm.to_key(call.at(1))?;
    Ok(Value::bool(vm.set_as(object, key, call.at(2), if call.argc > 3 { call.at(3) } else { object })?))
}
fn r_has(vm: &mut Vm, call: &Call) -> Res<Value> {
    let object = need(vm, call)?;
    let key = vm.to_key(call.at(1))?;
    Ok(Value::bool(vm.has_property(object, key)?))
}
fn r_delete(vm: &mut Vm, call: &Call) -> Res<Value> {
    let object = need(vm, call)?;
    let key = vm.to_key(call.at(1))?;
    Ok(Value::bool(vm.delete(object, key)?))
}
fn r_define(vm: &mut Vm, call: &Call) -> Res<Value> {
    let object = need(vm, call)?;
    let key = vm.to_key(call.at(1))?;
    let desc = object::read_desc(vm, call.at(2))?;
    Ok(Value::bool(vm.define(object, key, desc)?))
}
fn r_desc(vm: &mut Vm, call: &Call) -> Res<Value> {
    let object = need(vm, call)?;
    let key = vm.to_key(call.at(1))?;
    let own = vm.get_own(object, key)?;
    Ok(object::describe(vm, own))
}
fn r_proto(vm: &mut Vm, call: &Call) -> Res<Value> {
    let object = need(vm, call)?;
    vm.get_proto(object)
}
fn r_set_proto(vm: &mut Vm, call: &Call) -> Res<Value> {
    let object = need(vm, call)?;
    Ok(Value::bool(object::change_proto(vm, object, call.at(1)).unwrap_or(false)))
}
fn r_keys(vm: &mut Vm, call: &Call) -> Res<Value> {
    let object = need(vm, call)?;
    let result = vm.new_array();
    for key in vm.own_keys(object)? {
        let name = vm.key_string(key);
        vm.push(result, name);
    }
    Ok(result)
}
fn r_extensible(vm: &mut Vm, call: &Call) -> Res<Value> {
    let object = need(vm, call)?;
    Ok(Value::bool(if object.is_class(class::PROXY) { vm.proxy_extensible(object.0)? } else { !has(object.0, NOEXT) }))
}
fn r_prevent(vm: &mut Vm, call: &Call) -> Res<Value> {
    let object = need(vm, call)?;
    if object.is_class(class::PROXY) {
        return Ok(Value::bool(vm.ask(object.0, N::prevent_extensions, Value::HOLE)?.unwrap_or(true)));
    }
    vm.restrict(object.0, 0);
    Ok(Value::TRUE)
}
#[rustfmt::skip]
pub fn setup(vm: &mut Vm) {
    let id = vm.native_id("Proxy", 2, new, true);
    let proxy = vm.new_native(id, Value::UNDEF);
    vm.wake(proxy.0);
    vm.table(proxy, &[("revocable", 2, revocable)]);
    vm.hidden(vm.global, "Proxy", proxy);
    let reflect = vm.new_object();
    vm.make_unique(reflect.0);
    vm.table(reflect, &[
        ("apply", 3, r_apply), ("construct", 2, r_construct), ("get", 2, r_get), ("set", 3, r_set), ("has", 2, r_has), ("deleteProperty", 2, r_delete),
        ("defineProperty", 3, r_define), ("getOwnPropertyDescriptor", 2, r_desc), ("getPrototypeOf", 1, r_proto), ("setPrototypeOf", 2, r_set_proto),
        ("ownKeys", 1, r_keys), ("isExtensible", 1, r_extensible), ("preventExtensions", 1, r_prevent),
    ]);
    vm.tag(reflect, "Reflect");
    vm.hidden(vm.global, "Reflect", reflect);
}
