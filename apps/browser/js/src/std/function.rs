//! Функции: call, apply, bind — и создание функции из текста.
use super::*;
use alloc::{format, string::String};

fn call_it(vm: &mut Vm, call: &Call) -> Res<Value> {
    vm.need_function(call.this)?;
    vm.call(call.this, call.at(0), if call.argc > 1 { &call.args()[1..] } else { &[] })
}
/// Параметры из массива или похожего на него объекта.
pub fn list_of(vm: &mut Vm, value: Value) -> Res<alloc::vec::Vec<Value>> {
    if !value.is_object() {
        return Err(vm.type_error("CreateListFromArrayLike called on non-object"));
    }
    let size = vm.get_n(value, N::length)?;
    let size = vm.to_length(size)? as usize;
    if size > 40000 {
        return Err(vm.range_error("Maximum call stack size exceeded"));
    }
    let mut list = alloc::vec::Vec::with_capacity(size);
    for index in 0..size {
        let item = vm.get(value, Value::int(index as i32))?;
        vm.temps.push(item);
        list.push(item);
    }
    Ok(list)
}
fn apply(vm: &mut Vm, call: &Call) -> Res<Value> {
    vm.need_function(call.this)?;
    let args = if call.at(1).is_nullish() { Default::default() } else { list_of(vm, call.at(1))? };
    vm.call(call.this, call.at(0), &args)
}
fn bind(vm: &mut Vm, call: &Call) -> Res<Value> {
    let target = vm.need_function(call.this)?;
    let args = vm.array_of(if call.argc > 1 { &call.args()[1..] } else { &[] });
    let proto = vm.get_proto(target)?;
    let bound = Value(vm.new_class(class::BOUND, proto));
    set_flag(bound.0, CALLABLE);
    set_data(bound.0, 0, target.0);
    set_data(bound.0, 1, call.at(0).0);
    set_data(bound.0, 2, args.0);
    let size = if vm.get_own(target, vm.n(N::length))?.is_some() { vm.get_n(target, N::length)? } else { Value::int(0) };
    let size = if size.is_number() { vm.to_integer(size)? } else { 0.0 };
    let size = vm.number((size - (call.argc.max(1) - 1) as f64).max(0.0));
    vm.put(bound, vm.n(N::length), size, C);
    let name = vm.get_n(target, N::name)?;
    let name = if name.is_string() { vm.chars(name).text() } else { String::new() };
    let name = vm.text(&format!("bound {name}"));
    vm.put(bound, vm.n(N::name), name, C);
    Ok(bound)
}
fn to_string(vm: &mut Vm, call: &Call) -> Res<Value> {
    let function = vm.need_function(call.this)?;
    if function.is_class(class::FUNCTION) {
        let id = data(function.0, 0);
        let (from, to) = (vm.meta(id).from as usize, vm.text_end(id) as usize);
        let script = vm.scripts[vm.functions[id as usize].script as usize].script.clone();
        let text = script.text.part(&mut vm.shelf, from, to);
        return Ok(vm.text(&String::from_utf8_lossy(&text)));
    }
    let name = vm.function_name(function);
    Ok(vm.text(&format!("function {name}() {{ [native code] }}")))
}
fn has_instance(vm: &mut Vm, call: &Call) -> Res<Value> {
    Ok(Value::bool(vm.ordinary_instance(call.at(0), call.this)?))
}
/// `new Function("a", "b", "return a + b")`
fn build(vm: &mut Vm, call: &Call, start: &str) -> Res<Value> {
    let mut params = String::new();
    for (index, param) in call.args().iter().enumerate().take(call.argc.max(1) as usize - 1) {
        if index > 0 {
            params.push(',');
        }
        params.push_str(&vm.string_of(*param)?);
    }
    let body = if call.argc > 0 { vm.string_of(call.at(call.argc as usize - 1))? } else { String::new() };
    vm.eval(&format!("({start} anonymous({params}\n) {{\n{body}\n}})"), "Function")
}
fn new(vm: &mut Vm, call: &Call) -> Res<Value> {
    build(vm, call, "function")
}
fn new_generator(vm: &mut Vm, call: &Call) -> Res<Value> {
    build(vm, call, "function*")
}
fn new_async(vm: &mut Vm, call: &Call) -> Res<Value> {
    build(vm, call, "async function")
}
fn new_async_generator(vm: &mut Vm, call: &Call) -> Res<Value> {
    build(vm, call, "async function*")
}
/// `eval` видит только глобальные имена.
fn eval(vm: &mut Vm, call: &Call) -> Res<Value> {
    if !call.at(0).is_string() {
        return Ok(call.at(0));
    }
    let text = vm.string_of(call.at(0))?;
    vm.eval(&text, "eval")
}
pub fn setup(vm: &mut Vm) {
    let proto = vm.p.function;
    let base = vm.class(
        "Function",
        1,
        new,
        proto,
        &[("call", 1, call_it), ("apply", 2, apply), ("bind", 1, bind), ("toString", 0, to_string), ("@@hasInstance", 1, has_instance)],
        &[],
    );
    vm.p.has_instance = vm.plain(proto, vm.sym.has_instance);
    // У остальных видов функций конструкторы есть, но своего имени на верхнем уровне нет.
    let make: [(&'static str, crate::Native, Value, &str); 3] = [
        ("GeneratorFunction", new_generator, vm.p.generator, "GeneratorFunction"),
        ("AsyncFunction", new_async, Value::UNDEF, "AsyncFunction"),
        ("AsyncGeneratorFunction", new_async_generator, vm.p.async_generator, "AsyncGeneratorFunction"),
    ];
    for (index, (name, run, prototype, tag)) in make.into_iter().enumerate() {
        let proto = vm.new_proto(vm.p.function);
        let class = vm.class(name, 1, run, proto, &[], &[]);
        let key = vm.name(name);
        let _ = vm.delete(vm.global, key);
        vm.set_proto(class.0, base);
        vm.tag(proto, tag);
        if prototype != Value::UNDEF {
            vm.put(proto, vm.n(N::prototype), prototype, C);
            vm.put(prototype, vm.n(N::constructor), proto, C);
        }
        *[&mut vm.p.generator_function, &mut vm.p.async_function, &mut vm.p.async_generator_function][index] = proto;
    }
    let global = vm.global;
    vm.table(global, &[("eval", 1, eval)]);
}
