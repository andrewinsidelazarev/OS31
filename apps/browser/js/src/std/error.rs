//! Ошибки.
use super::*;
use crate::Protos;

fn make(vm: &mut Vm, call: &Call, usual: Value, message: Value, options: Value) -> Res<Value> {
    let proto = vm.proto_for(call, usual)?;
    let error = Value(vm.new_class(class::ERROR, proto));
    if message != Value::UNDEF {
        let message = vm.to_string(message)?;
        vm.put(error, vm.n(N::message), message, HIDDEN);
    }
    if options.is_object() && vm.has_property(options, vm.n(N::cause))? {
        let cause = vm.get_n(options, N::cause)?;
        vm.put(error, vm.n(N::cause), cause, HIDDEN);
    }
    vm.put_stack(error);
    Ok(error)
}
macro_rules! kinds {
    ($($name:literal $field:ident $function:ident)*) => {
        $(fn $function(vm: &mut Vm, call: &Call) -> Res<Value> {
            make(vm, call, vm.p.$field, call.at(0), call.at(1))
        })*
        const KINDS: &[(&str, crate::Native, fn(&mut Protos) -> &mut Value)] = &[$(($name, $function, |p| &mut p.$field),)*];
    };
}
kinds! {
    "Error" error new_error "TypeError" type_error new_type_error "RangeError" range_error new_range_error
    "SyntaxError" syntax_error new_syntax_error "ReferenceError" reference_error new_reference_error
    "EvalError" eval_error new_eval_error "URIError" uri_error new_uri_error
}
fn aggregate(vm: &mut Vm, call: &Call) -> Res<Value> {
    let errors = vm.new_array();
    vm.spread(errors, call.at(0))?;
    let error = make(vm, call, vm.p.aggregate_error, call.at(1), call.at(2))?;
    vm.put(error, vm.n(N::errors), errors, HIDDEN);
    Ok(error)
}
fn to_string(vm: &mut Vm, call: &Call) -> Res<Value> {
    if !call.this.is_object() {
        return Err(vm.type_error("Error.prototype.toString requires that 'this' be an Object"));
    }
    let name = vm.get_n(call.this, N::name)?;
    let name = if name == Value::UNDEF { vm.name("Error") } else { vm.to_string(name)? };
    let message = vm.get_n(call.this, N::message)?;
    let message = if message == Value::UNDEF { vm.empty } else { vm.to_string(message)? };
    if name == vm.empty || message == vm.empty {
        return Ok(if name == vm.empty { message } else { name });
    }
    let colon = vm.text(": ");
    let start = vm.join(name, colon)?;
    vm.join(start, message)
}
fn capture(vm: &mut Vm, call: &Call) -> Res<Value> {
    if call.at(0).is_object() {
        vm.put_stack(call.at(0));
    }
    Ok(Value::UNDEF)
}
pub fn setup(vm: &mut Vm) {
    let mut base = Value::UNDEF;
    for (name, run, field) in KINDS {
        let up = if *name == "Error" { vm.p.object } else { vm.p.error };
        let proto = vm.new_proto(up);
        *field(&mut vm.p) = proto;
        let class = vm.class(name, 1, *run, proto, &[], &[]);
        let text = vm.name(name);
        vm.hidden(proto, "name", text);
        let empty = vm.empty;
        vm.hidden(proto, "message", empty);
        if *name == "Error" {
            base = class;
            vm.table(proto, &[("toString", 0, to_string)]);
            vm.table(class, &[("captureStackTrace", 2, capture)]);
            vm.hidden(class, "stackTraceLimit", Value::int(10));
        } else {
            vm.set_proto(class.0, base);
        }
    }
    let proto = vm.new_proto(vm.p.error);
    vm.p.aggregate_error = proto;
    let class = vm.class("AggregateError", 2, aggregate, proto, &[], &[]);
    vm.set_proto(class.0, base);
    let text = vm.name("AggregateError");
    vm.hidden(proto, "name", text);
    let empty = vm.empty;
    vm.hidden(proto, "message", empty);
}
