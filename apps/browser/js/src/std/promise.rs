//! Обещания и всё, что на них стоит: async-функции и async-генераторы.
//!
//! Слова объекта: 0 — состояние, 1 — ответ, 2 — массив ждущих, 3 — не занято. Ждущий занимает в массиве четыре места: что делать при
//! успехе, что при неудаче, кому передать итог и как это сделать.
use super::*;
use crate::{
    Job, STOP, Thrown,
    vm::{AWAITS, FINISHED, state},
};

const WAITING: u32 = 0;
const KEPT: u32 = 1;
const BROKEN: u32 = 2;
/// Кто-то уже слушает.
const HEARD: u32 = 4;

/// Кому передать итог.
const TO_PROMISE: i32 = 0;
/// Продолжить остановленную функцию.
const TO_FUNCTION: i32 = 1;
/// Чужое обещание: массив [обещание, resolve, reject].
const TO_FOREIGN: i32 = 2;
/// Обещание повторяет судьбу другого: без лишних функций.
const FOLLOW: i32 = 3;
/// Закончившийся async-генератор ждал значение для `return`.
const TO_FINISHED: i32 = 4;

fn condition(promise: Value) -> u32 {
    data(promise.0, 0) & 3
}
impl Vm {
    pub fn new_promise(&mut self) -> Value {
        self.promise_with(self.p.promise)
    }
    fn promise_with(&mut self, proto: Value) -> Value {
        let promise = self.new_class(class::PROMISE, proto);
        (1..4).for_each(|word| set_data(promise, word, Value::UNDEF.0));
        Value(promise)
    }
    /// Обещание, у которого ответ уже есть: им отвечает async-функция.
    pub fn settled(&mut self, value: Value, good: bool) -> Value {
        let promise = self.new_promise();
        if good { self.resolve(promise, value) } else { self.finish(promise, value, false) }
        promise
    }
    /// Ответ получен: ждущие встают в очередь.
    fn finish(&mut self, promise: Value, value: Value, good: bool) {
        if condition(promise) != WAITING {
            return;
        }
        let waiters = Value(data(promise.0, 2));
        let heard = data(promise.0, 0) & HEARD;
        set_data(promise.0, 0, if good { KEPT } else { BROKEN } | heard);
        set_data(promise.0, 1, value.0);
        set_data(promise.0, 2, Value::UNDEF.0);
        if waiters.is_object() {
            for one in 0..data(waiters.0, 0) / 4 {
                let handler = part(waiters, one * 4 + !good as u32);
                self.later(handler, value, good, part(waiters, one * 4 + 2), part(waiters, one * 4 + 3));
            }
        }
        if !good && heard == 0 {
            let hook = self.hooks.rejection;
            hook(self, promise, true);
        }
    }
    fn later(&mut self, handler: Value, value: Value, good: bool, to: Value, how: Value) {
        // В деле четыре значения; пятое — хорошая ли новость — прячем в `how`.
        let how = Value::int(how.as_int() * 2 + good as i32);
        self.jobs.push_back(Job { run: react, with: [handler, value, to, how] });
    }
    pub fn resolve(&mut self, promise: Value, value: Value) {
        if condition(promise) != WAITING {
            return;
        }
        if !value.is_object() {
            return self.finish(promise, value, true);
        }
        if value == promise {
            let error = self.type_error("Chaining cycle detected for promise #<Promise>");
            return self.finish(promise, error.0, false);
        }
        match self.get_n(value, N::then) {
            Err(thrown) => self.finish(promise, thrown.0, false),
            Ok(then) if !self.is_callable(then) => self.finish(promise, value, true),
            Ok(then) => self.jobs.push_back(Job { run: adopt, with: [promise, value, then, Value::UNDEF] }),
        }
    }
    pub fn reject(&mut self, promise: Value, reason: Value) {
        self.finish(promise, reason, false);
    }
    /// Встать в очередь к обещанию.
    fn wait_for(&mut self, promise: Value, good: Value, bad: Value, to: Value, how: i32) {
        let word = data(promise.0, 0);
        let how = Value::int(how);
        match word & 3 {
            WAITING => {
                let mut waiters = Value(data(promise.0, 2));
                if !waiters.is_object() {
                    waiters = self.new_array();
                    set_data(promise.0, 2, waiters.0);
                }
                self.fill(waiters, &[good, bad, to, how]);
            }
            known => {
                if known == BROKEN && word & HEARD == 0 {
                    let hook = self.hooks.rejection;
                    hook(self, promise, false);
                }
                let handler = if known == KEPT { good } else { bad };
                self.later(handler, Value(data(promise.0, 1)), known == KEPT, to, how);
            }
        }
        set_data(promise.0, 0, word | HEARD);
    }
    /// `Promise.resolve(value)` встроенного класса.
    fn promise_of(&mut self, value: Value) -> Res<Value> {
        if value.is_class(class::PROMISE) && self.get_n(value, N::constructor)? == self.p.promise_constructor {
            return Ok(value);
        }
        let promise = self.new_promise();
        self.resolve(promise, value);
        Ok(promise)
    }
    /// Когда у `value` появится ответ, продолжить остановленную функцию.
    pub fn await_then(&mut self, value: Value, generator: Value) {
        let promise = match self.promise_of(value) {
            Ok(promise) => promise,
            Err(thrown) => self.settled(thrown.0, false),
        };
        self.wait_for(promise, Value::UNDEF, Value::UNDEF, generator, TO_FUNCTION);
    }
    /// Ответ, если он уже есть: удача ли это и сам ответ.
    pub fn answer_of(&self, promise: Value) -> Option<(bool, Value)> {
        (condition(promise) != WAITING).then(|| (condition(promise) == KEPT, Value(data(promise.0, 1))))
    }
    /// Для браузера: позвать функции, когда обещание получит ответ.
    pub fn when(&mut self, promise: Value, good: Value, bad: Value) {
        let after = self.new_promise();
        self.wait_for(promise, good, bad, after, TO_PROMISE);
    }
}
fn react(vm: &mut Vm, [handler, value, to, how]: [Value; 4]) -> Res<()> {
    let (good, how) = (how.as_int() & 1 != 0, how.as_int() >> 1);
    match how {
        TO_FUNCTION => return carry_on(vm, to, !good as u32, value),
        TO_FINISHED => return finished_with(vm, to, good, value),
        FOLLOW => {
            vm.finish(to, value, good);
            return Ok(());
        }
        _ => {}
    }
    let result = if handler != Value::UNDEF {
        vm.call(handler, Value::UNDEF, &[value])
    } else if good {
        Ok(value)
    } else {
        Err(Thrown(value))
    };
    if result == Err(STOP) {
        return Err(STOP);
    }
    if how == TO_FOREIGN {
        let (function, answer) = match result {
            Ok(value) => (part(to, 1), value),
            Err(thrown) => (part(to, 2), thrown.0),
        };
        return vm.call(function, Value::UNDEF, &[answer]).map(|_| ());
    }
    match result {
        Ok(value) => vm.resolve(to, value),
        Err(thrown) => vm.finish(to, thrown.0, false),
    }
    Ok(())
}
/// Ответом обещания стало другое обещание (или объект с `then`): взять ответ у него.
fn adopt(vm: &mut Vm, [promise, value, then, _]: [Value; 4]) -> Res<()> {
    if value.is_class(class::PROMISE) && then == vm.p.promise_then {
        vm.wait_for(value, Value::UNDEF, Value::UNDEF, promise, FOLLOW);
        return Ok(());
    }
    let (resolve, reject) = functions(vm, promise);
    if let Err(thrown) = vm.call(then, value, &[resolve, reject]) {
        if thrown == STOP {
            return Err(STOP);
        }
        vm.call(reject, Value::UNDEF, &[thrown.0])?;
    }
    Ok(())
}
/// Пара функций resolve и reject. Сработать может только одна и только раз: общий массив — [обещание, уже ли].
fn functions(vm: &mut Vm, promise: Value) -> (Value, Value) {
    let shared = vm.array_of(&[promise, Value::FALSE]);
    (vm.with_data("", 1, resolve_it, shared), vm.with_data("", 1, reject_it, shared))
}
fn first_time(vm: &mut Vm, call: &Call) -> Option<Value> {
    let shared = call.data();
    if part(shared, 1) == Value::TRUE {
        return None;
    }
    vm.store_element(shared.0, 1, Value::TRUE);
    Some(part(shared, 0))
}
fn resolve_it(vm: &mut Vm, call: &Call) -> Res<Value> {
    if let Some(promise) = first_time(vm, call) {
        vm.resolve(promise, call.at(0));
    }
    Ok(Value::UNDEF)
}
fn reject_it(vm: &mut Vm, call: &Call) -> Res<Value> {
    if let Some(promise) = first_time(vm, call) {
        vm.finish(promise, call.at(0), false);
    }
    Ok(Value::UNDEF)
}
/// Обещание класса `class` вместе с его функциями: [обещание, resolve, reject].
fn capability(vm: &mut Vm, class: Value) -> Res<Value> {
    if class == vm.p.promise_constructor {
        let promise = vm.new_promise();
        let (resolve, reject) = functions(vm, promise);
        return Ok(vm.array_of(&[promise, resolve, reject]));
    }
    if !vm.is_constructor(class) {
        return Err(vm.type_error("Promise resolve or reject function is not callable"));
    }
    let parts = vm.array_of(&[Value::UNDEF, Value::UNDEF, Value::UNDEF]);
    let keep = vm.with_data("", 2, keep_functions, parts);
    let promise = vm.construct(class, &[keep], class)?;
    vm.store_element(parts.0, 0, promise);
    for index in [1, 2] {
        vm.need_function(part(parts, index))?;
    }
    Ok(parts)
}
fn keep_functions(vm: &mut Vm, call: &Call) -> Res<Value> {
    let parts = call.data();
    if part(parts, 1) != Value::UNDEF {
        return Err(vm.type_error("Promise executor has already been invoked with non-undefined arguments"));
    }
    vm.store_element(parts.0, 1, call.at(0));
    vm.store_element(parts.0, 2, call.at(1));
    Ok(Value::UNDEF)
}
fn part(parts: Value, index: u32) -> Value {
    Vm::element(parts.0, index).unwrap_or(Value::UNDEF)
}

fn new(vm: &mut Vm, call: &Call) -> Res<Value> {
    vm.need_new(call, "Promise")?;
    if !vm.is_callable(call.at(0)) {
        let what = vm.about(call.at(0));
        return Err(vm.type_error(&alloc::format!("Promise resolver {what} is not a function")));
    }
    let proto = vm.proto_for(call, vm.p.promise)?;
    let promise = vm.promise_with(proto);
    let (resolve, reject) = functions(vm, promise);
    if let Err(thrown) = vm.call(call.at(0), Value::UNDEF, &[resolve, reject]) {
        if thrown == STOP {
            return Err(STOP);
        }
        vm.call(reject, Value::UNDEF, &[thrown.0])?;
    }
    Ok(promise)
}
/// Класс, которым отвечать: у наследника Promise — он сам.
fn species(vm: &mut Vm, promise: Value) -> Res<Value> {
    let class = vm.get_n(promise, N::constructor)?;
    if class == Value::UNDEF || class == vm.p.promise_constructor {
        return Ok(vm.p.promise_constructor);
    }
    if !class.is_object() {
        return Err(vm.type_error("The .constructor property is not an object"));
    }
    let class = vm.get(class, vm.sym.species)?;
    Ok(if class.is_nullish() { vm.p.promise_constructor } else { class })
}
fn then(vm: &mut Vm, call: &Call) -> Res<Value> {
    vm.need(call.this, class::PROMISE, "Promise.prototype.then")?;
    let class = species(vm, call.this)?;
    let handler = |vm: &Vm, value: Value| if vm.is_callable(value) { value } else { Value::UNDEF };
    let (good, bad) = (handler(vm, call.at(0)), handler(vm, call.at(1)));
    if class == vm.p.promise_constructor {
        let after = vm.new_promise();
        vm.wait_for(call.this, good, bad, after, TO_PROMISE);
        return Ok(after);
    }
    let after = capability(vm, class)?;
    vm.wait_for(call.this, good, bad, after, TO_FOREIGN);
    Ok(part(after, 0))
}
fn catch(vm: &mut Vm, call: &Call) -> Res<Value> {
    vm.call_n(call.this, N::then, &[Value::UNDEF, call.at(0)])
}
fn finally(vm: &mut Vm, call: &Call) -> Res<Value> {
    if !call.this.is_object() {
        return Err(vm.type_error("Promise.prototype.finally called on a non-object"));
    }
    let class = if call.this.is_class(class::PROMISE) { species(vm, call.this)? } else { vm.p.promise_constructor };
    if !vm.is_callable(call.at(0)) {
        return vm.call_n(call.this, N::then, &[call.at(0), call.at(0)]);
    }
    let about = vm.array_of(&[call.at(0), class]);
    let (good, bad) = (vm.with_data("", 1, finally_good, about), vm.with_data("", 1, finally_bad, about));
    vm.call_n(call.this, N::then, &[good, bad])
}
fn after_finally(vm: &mut Vm, call: &Call, next: Value) -> Res<Value> {
    let (function, class) = (part(call.data(), 0), part(call.data(), 1));
    let answer = vm.call(function, Value::UNDEF, &[])?;
    let promise = resolve_with(vm, class, answer)?;
    vm.call_n(promise, N::then, &[next])
}
fn give_back(_: &mut Vm, call: &Call) -> Res<Value> {
    Ok(call.data())
}
fn throw_back(_: &mut Vm, call: &Call) -> Res<Value> {
    Err(Thrown(call.data()))
}
fn finally_good(vm: &mut Vm, call: &Call) -> Res<Value> {
    let next = vm.with_data("", 0, give_back, call.at(0));
    after_finally(vm, call, next)
}
fn finally_bad(vm: &mut Vm, call: &Call) -> Res<Value> {
    let next = vm.with_data("", 0, throw_back, call.at(0));
    after_finally(vm, call, next)
}
fn resolve_with(vm: &mut Vm, class: Value, value: Value) -> Res<Value> {
    if value.is_class(class::PROMISE) && vm.get_n(value, N::constructor)? == class {
        return Ok(value);
    }
    if class == vm.p.promise_constructor {
        let promise = vm.new_promise();
        vm.resolve(promise, value);
        return Ok(promise);
    }
    let parts = capability(vm, class)?;
    vm.call(part(parts, 1), Value::UNDEF, &[value])?;
    Ok(part(parts, 0))
}
fn resolve(vm: &mut Vm, call: &Call) -> Res<Value> {
    if !call.this.is_object() {
        return Err(vm.type_error("PromiseResolve called on non-object"));
    }
    resolve_with(vm, call.this, call.at(0))
}
fn reject(vm: &mut Vm, call: &Call) -> Res<Value> {
    let parts = capability(vm, call.this)?;
    vm.call(part(parts, 2), Value::UNDEF, &[call.at(0)])?;
    Ok(part(parts, 0))
}
fn with_resolvers(vm: &mut Vm, call: &Call) -> Res<Value> {
    let parts = capability(vm, call.this)?;
    let result = vm.new_object();
    for (index, name) in [N::promise, N::resolve, N::reject].into_iter().enumerate() {
        vm.put(result, vm.n(name), part(parts, index as u32), ALL);
    }
    Ok(result)
}
fn attempt(vm: &mut Vm, call: &Call) -> Res<Value> {
    let parts = capability(vm, call.this)?;
    let args = if call.argc > 1 { &call.args()[1..] } else { &[] };
    match vm.call(call.at(0), Value::UNDEF, args) {
        Err(STOP) => return Err(STOP),
        Ok(value) => vm.call(part(parts, 1), Value::UNDEF, &[value])?,
        Err(thrown) => vm.call(part(parts, 2), Value::UNDEF, &[thrown.0])?,
    };
    Ok(part(parts, 0))
}

// ───────── Несколько обещаний сразу ─────────

const ALL_GOOD: i32 = 0;
const ALL_DONE: i32 = 1;
const ANY: i32 = 2;
const RACE: i32 = 3;
/// Общее для всех: [ответы, сколько осталось, resolve, reject, что ждём]. У каждого своё: [общее, номер, уже ли, удача ли].
fn together(vm: &mut Vm, call: &Call, what: i32) -> Res<Value> {
    let parts = capability(vm, call.this)?;
    let (promise, good, bad) = (part(parts, 0), part(parts, 1), part(parts, 2));
    if let Err(thrown) = gather(vm, call, what, good, bad) {
        if thrown == STOP {
            return Err(STOP);
        }
        vm.call(bad, Value::UNDEF, &[thrown.0])?;
    }
    Ok(promise)
}
fn gather(vm: &mut Vm, call: &Call, what: i32, good: Value, bad: Value) -> Res<()> {
    let class = call.this;
    let resolve = vm.get_n(class, N::resolve)?;
    vm.need_function(resolve)?;
    let answers = vm.new_array();
    let shared = vm.array_of(&[answers, Value::int(1), good, bad, Value::int(what)]);
    let mut index = 0;
    vm.for_of(call.at(0), |vm, value| {
        let next = vm.call(resolve, class, &[value])?;
        if what == RACE {
            return vm.call_n(next, N::then, &[good, bad]).map(|_| ());
        }
        vm.push(answers, Value::UNDEF);
        let left = part(shared, 1).as_int();
        vm.store_element(shared.0, 1, Value::int(left + 1));
        let done = vm.array_of(&[Value::FALSE]);
        let one = vm.array_of(&[shared, Value::int(index), done, Value::TRUE]);
        let other = vm.array_of(&[shared, Value::int(index), done, Value::FALSE]);
        let (one, other) = (vm.with_data("", 1, one_ready, one), vm.with_data("", 1, one_ready, other));
        index += 1;
        let (on_good, on_bad) = match what {
            ALL_GOOD => (one, bad),
            ANY => (good, other),
            _ => (one, other),
        };
        vm.call_n(next, N::then, &[on_good, on_bad]).map(|_| ())
    })?;
    if what == RACE { Ok(()) } else { one_less(vm, shared) }
}
fn one_ready(vm: &mut Vm, call: &Call) -> Res<Value> {
    let about = call.data();
    let (shared, index, done, lucky) = (part(about, 0), part(about, 1), part(about, 2), part(about, 3) == Value::TRUE);
    if part(done, 0) == Value::TRUE {
        return Ok(Value::UNDEF);
    }
    vm.store_element(done.0, 0, Value::TRUE);
    let mut value = call.at(0);
    if part(shared, 4) == Value::int(ALL_DONE) {
        let result = vm.new_object();
        let status = vm.n(if lucky { N::fulfilled } else { N::rejected });
        vm.put(result, vm.n(N::status), status, ALL);
        vm.put(result, vm.n(if lucky { N::value } else { N::reason }), value, ALL);
        value = result;
    }
    vm.store_element(part(shared, 0).0, index.as_int() as u32, value);
    one_less(vm, shared)?;
    Ok(Value::UNDEF)
}
fn one_less(vm: &mut Vm, shared: Value) -> Res<()> {
    let left = part(shared, 1).as_int() - 1;
    vm.store_element(shared.0, 1, Value::int(left));
    if left > 0 {
        return Ok(());
    }
    let answers = part(shared, 0);
    if part(shared, 4) != Value::int(ANY) {
        return vm.call(part(shared, 2), Value::UNDEF, &[answers]).map(|_| ());
    }
    let error = vm.new_error(vm.p.aggregate_error, "All promises were rejected");
    vm.put(error, vm.n(N::errors), answers, HIDDEN);
    vm.call(part(shared, 3), Value::UNDEF, &[error]).map(|_| ())
}
fn all(vm: &mut Vm, call: &Call) -> Res<Value> {
    together(vm, call, ALL_GOOD)
}
fn all_settled(vm: &mut Vm, call: &Call) -> Res<Value> {
    together(vm, call, ALL_DONE)
}
fn any(vm: &mut Vm, call: &Call) -> Res<Value> {
    together(vm, call, ANY)
}
fn race(vm: &mut Vm, call: &Call) -> Res<Value> {
    together(vm, call, RACE)
}

// ───────── Продолжение остановленных функций ─────────

/// Дождались: продолжить функцию. У async-функции в слове 2 — её обещание, у async-генератора — очередь просьб.
fn carry_on(vm: &mut Vm, generator: Value, mode: u32, value: Value) -> Res<()> {
    let about = Value(data(generator.0, 2));
    if !about.is_class(class::PROMISE) {
        run_generator(vm, generator, mode, value)?;
        return drain(vm, generator);
    }
    match vm.resume(generator, mode, value) {
        Ok((value, AWAITS)) => vm.await_then(value, generator),
        Ok((value, _)) => vm.resolve(about, value),
        Err(STOP) => return Err(STOP),
        Err(thrown) => vm.finish(about, thrown.0, false),
    }
    Ok(())
}
/// Первая просьба исполнена — убрать её из очереди. Ответ — её обещание.
fn take_request(vm: &mut Vm, generator: Value) -> Value {
    let queue = Value(data(generator.0, 2));
    let promise = part(queue, 2);
    let size = data(queue.0, 0);
    for index in 3..size {
        let value = part(queue, index);
        vm.store_element(queue.0, index - 3, value);
    }
    vm.cut(queue.0, size.saturating_sub(3));
    promise
}
fn run_generator(vm: &mut Vm, generator: Value, mode: u32, value: Value) -> Res<()> {
    match vm.resume(generator, mode, value) {
        Ok((value, AWAITS)) => vm.await_then(value, generator),
        Ok((value, why)) => {
            let promise = take_request(vm, generator);
            let result = vm.iter_result(value, why == FINISHED);
            vm.resolve(promise, result);
        }
        Err(STOP) => return Err(STOP),
        Err(thrown) => {
            let promise = take_request(vm, generator);
            vm.finish(promise, thrown.0, false);
        }
    }
    Ok(())
}
/// Исполнять просьбы, пока генератор не встанет ждать.
fn drain(vm: &mut Vm, generator: Value) -> Res<()> {
    loop {
        let (queue, how) = (Value(data(generator.0, 2)), data(generator.0, 5));
        if data(queue.0, 0) == 0 || how == state::AWAIT || how == state::RUNNING {
            return Ok(());
        }
        let (mode, value) = (part(queue, 0).as_int() as u32, part(queue, 1));
        if how != state::DONE && !(how == state::START && mode != 0) {
            run_generator(vm, generator, mode, value)?;
            continue;
        }
        set_data(generator.0, 5, state::DONE);
        match mode {
            0 => {
                let promise = take_request(vm, generator);
                let result = vm.iter_result(Value::UNDEF, true);
                vm.resolve(promise, result);
            }
            1 => {
                let promise = take_request(vm, generator);
                vm.finish(promise, value, false);
            }
            _ => {
                // Значение для return сначала ждут; на это время генератор занят.
                set_data(generator.0, 5, state::AWAIT);
                let promise = match vm.promise_of(value) {
                    Ok(promise) => promise,
                    Err(thrown) => vm.settled(thrown.0, false),
                };
                vm.wait_for(promise, Value::UNDEF, Value::UNDEF, generator, TO_FINISHED);
            }
        }
    }
}
fn finished_with(vm: &mut Vm, generator: Value, good: bool, value: Value) -> Res<()> {
    set_data(generator.0, 5, state::DONE);
    let promise = take_request(vm, generator);
    if good {
        let result = vm.iter_result(value, true);
        vm.resolve(promise, result);
    } else {
        vm.finish(promise, value, false);
    }
    drain(vm, generator)
}
fn request(vm: &mut Vm, call: &Call, mode: i32) -> Res<Value> {
    let promise = vm.new_promise();
    if !call.this.is_class(class::GENERATOR) || !Value(data(call.this.0, 2)).is_class(class::ARRAY) {
        let error = vm.type_error("Method called on incompatible receiver");
        vm.finish(promise, error.0, false);
        return Ok(promise);
    }
    vm.fill(Value(data(call.this.0, 2)), &[Value::int(mode), call.at(0), promise]);
    drain(vm, call.this)?;
    Ok(promise)
}
fn async_next(vm: &mut Vm, call: &Call) -> Res<Value> {
    request(vm, call, 0)
}
fn async_throw(vm: &mut Vm, call: &Call) -> Res<Value> {
    request(vm, call, 1)
}
fn async_return(vm: &mut Vm, call: &Call) -> Res<Value> {
    request(vm, call, 2)
}
fn queue_microtask(vm: &mut Vm, call: &Call) -> Res<Value> {
    let function = vm.need_function(call.at(0))?;
    let run = |vm: &mut Vm, with: [Value; 4]| vm.call(with[0], Value::UNDEF, &[]).map(|_| ());
    vm.jobs.push_back(Job { run, with: [function, Value::UNDEF, Value::UNDEF, Value::UNDEF] });
    Ok(Value::UNDEF)
}
#[rustfmt::skip]
pub fn setup(vm: &mut Vm) {
    let proto = vm.new_proto(vm.p.object);
    vm.p.promise = proto;
    vm.p.promise_constructor = vm.class("Promise", 1, new, proto, &[("then", 2, then), ("catch", 1, catch), ("finally", 1, finally)], &[
        ("resolve", 1, resolve), ("reject", 1, reject), ("all", 1, all), ("allSettled", 1, all_settled), ("any", 1, any), ("race", 1, race),
        ("withResolvers", 0, with_resolvers), ("try", 1, attempt), ("get @@species", 0, returns_this),
    ]);
    vm.p.promise_then = vm.plain(proto, vm.n(N::then));
    vm.tag(proto, "Promise");
    vm.table(vm.p.async_generator, &[("next", 1, async_next), ("return", 1, async_return), ("throw", 1, async_throw)]);
    vm.table(vm.global, &[("queueMicrotask", 1, queue_microtask)]);
}
