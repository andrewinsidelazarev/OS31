//! Символы.
use super::*;

fn new(vm: &mut Vm, call: &Call) -> Res<Value> {
    if call.is_new() {
        return Err(vm.type_error("Symbol is not a constructor"));
    }
    let about = if call.at(0) == Value::UNDEF { Value::UNDEF } else { vm.to_string(call.at(0))? };
    let about = if about.is_string() { Value(vm.flat(about)) } else { about };
    Ok(vm.new_symbol(about, 0))
}
fn this(vm: &mut Vm, value: Value) -> Res<Value> {
    if value.is_symbol() {
        return Ok(value);
    }
    if value.is_class(class::WRAPPER) && Value(data(value.0, 0)).is_symbol() {
        return Ok(Value(data(value.0, 0)));
    }
    Err(vm.type_error("not a symbol"))
}
fn to_string(vm: &mut Vm, call: &Call) -> Res<Value> {
    let symbol = this(vm, call.this)?;
    let text = vm.key_text(symbol);
    Ok(vm.text(&text))
}
fn value_of(vm: &mut Vm, call: &Call) -> Res<Value> {
    this(vm, call.this)
}
fn description(vm: &mut Vm, call: &Call) -> Res<Value> {
    let symbol = this(vm, call.this)?;
    Ok(rdv(symbol.0 + 4))
}
fn known(vm: &mut Vm, call: &Call) -> Res<Value> {
    let text = vm.string_of(call.at(0))?;
    let key = vm.name(&text);
    if let Some((_, symbol)) = vm.registry.iter().find(|(known, _)| *known == key) {
        return Ok(*symbol);
    }
    let symbol = vm.new_symbol(key, 0);
    vm.registry.push((key, symbol));
    Ok(symbol)
}
fn key_for(vm: &mut Vm, call: &Call) -> Res<Value> {
    let symbol = this(vm, call.at(0))?;
    Ok(vm.registry.iter().find(|(_, known)| *known == symbol).map_or(Value::UNDEF, |(key, _)| *key))
}
pub fn setup(vm: &mut Vm, symbols: &[Value]) {
    let proto = vm.new_proto(vm.p.object);
    vm.p.symbol = proto;
    let class = vm.class(
        "Symbol",
        0,
        new,
        proto,
        &[("toString", 0, to_string), ("valueOf", 0, value_of), ("get description", 0, description), ("@@toPrimitive", 1, value_of)],
        &[("for", 1, known), ("keyFor", 1, key_for)],
    );
    vm.tag(proto, "Symbol");
    for symbol in symbols {
        let text = vm.chars(rdv(symbol.0 + 4)).text();
        vm.fixed(class, &text["Symbol.".len()..], *symbol);
    }
}
