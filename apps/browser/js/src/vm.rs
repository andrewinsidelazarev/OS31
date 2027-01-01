//! Исполнение команд.
//!
//! Регистры всех вызванных функций лежат в одном длинном ряду. Функция видит свой отрезок: сначала `this`, за ним параметры, потом
//! переменные и временные значения. Перед `this` — сама функция. Вызывающий кладёт параметры в свои верхние регистры, и они же
//! становятся первыми регистрами вызванной: копировать ничего не надо.
use crate::{Call, FuncInfo, Lexical, Res, STOP, Thrown, Vm, access::at_place, code::*, compile::ENUMERABLE, convert::Hint, objects::*, strings::*, tree, value::*};
use alloc::{format, string::String, vec::Vec};

pub const REGISTERS: usize = 20 << 10;
pub const DEEPEST: usize = 2000;
/// Больше параметров, чем столько, встроенная функция получает прямо из списка: `String.fromCharCode(...bytes)` передаёт их
/// десятками тысяч, и держать ради этого большую таблицу регистров было бы жалко.
const MANY: usize = 128;

/// Работающая функция.
pub struct Frame {
    pub code: *const Code,
    /// Следующая команда.
    pub pc: *const u16,
    /// Номер регистра с `this`.
    pub base: u32,
    pub flags: u32,
    pub scope: Value,
    pub new_target: Value,
    /// Все параметры массивом — если они ей нужны.
    pub extras: Value,
    /// Объект, в котором хранится остановленная функция.
    pub generator: Value,
}
/// Её вызвал Rust, а не другая функция: после неё `run` кончается.
const LAST: u32 = 1;
const NEW: u32 = 2;
/// Первый проход async-функции: ответ вызвавшему — обещание.
const WAITS: u32 = 4;
/// Продолжение остановленной функции.
const RESUMED: u32 = 8;

/// Почему `run` вернулся в генераторе.
pub const FINISHED: u8 = 0;
pub const YIELDED: u8 = 1;
pub const AWAITS: u8 = 2;
/// Состояния генератора.
pub mod state {
    pub const START: u32 = 0;
    pub const YIELD: u32 = 1;
    pub const RAW: u32 = 2;
    pub const AWAIT: u32 = 3;
    pub const RUNNING: u32 = 4;
    pub const DONE: u32 = 5;
}

impl Vm {
    // ───────── Вызовы из Rust ─────────

    pub fn call(&mut self, function: Value, this: Value, args: &[Value]) -> Res<Value> {
        self.call_new(function, this, args, Value::UNDEF)
    }
    pub fn construct(&mut self, function: Value, args: &[Value], new_target: Value) -> Res<Value> {
        self.call_new(function, Value::HOLE, args, new_target)
    }
    pub fn call_n(&mut self, object: Value, name: N, args: &[Value]) -> Res<Value> {
        let method = self.get_n(object, name)?;
        self.call(method, object, args)
    }
    fn call_new(&mut self, function: Value, this: Value, args: &[Value], new_target: Value) -> Res<Value> {
        self.deep()?;
        let (top, at) = (self.top, self.top as usize);
        if args.len() > MANY && function.is_class(class::NATIVE) {
            return self.call_many(function, this, args, new_target);
        }
        if at + args.len() + 64 > REGISTERS {
            return Err(self.overflow());
        }
        self.regs[at] = function;
        self.regs[at + 1] = this;
        self.regs[at + 2..at + 2 + args.len()].copy_from_slice(args);
        let flags = LAST | if new_target != Value::UNDEF { NEW } else { 0 };
        // SAFETY: функция, `this` и параметры только что положены в регистры.
        if flags == LAST && unsafe { self.enter_easy(top + 1, args.len() as u32, LAST) } {
            let result = self.run(Value::UNDEF, false);
            self.top = top;
            return result;
        }
        let result = match self.enter(top + 1, args.len() as u32, new_target, flags) {
            Ok(None) => self.run(Value::UNDEF, false),
            Ok(Some(value)) => Ok(value),
            Err(thrown) => Err(thrown),
        };
        self.top = top;
        result
    }
    fn call_many(&mut self, callee: Value, this: Value, args: &[Value], new_target: Value) -> Res<Value> {
        let info = self.natives[data(callee.0, 0) as usize];
        if new_target != Value::UNDEF && !info.constructor {
            return Err(self.not_callable(callee, true));
        }
        let mark = self.temps.len();
        self.temps.extend_from_slice(args);
        let result = (info.run)(self, &Call { this, new_target, callee, args: args.as_ptr(), argc: args.len() as u32 });
        self.temps.truncate(mark);
        result
    }
    /// Хватит ли стека процессора ещё на один вложенный вызов.
    pub fn deep(&mut self) -> Res<()> {
        if crate::gc::here() < self.stack_end { Err(self.overflow()) } else { Ok(()) }
    }
    #[cold]
    fn overflow(&mut self) -> Thrown {
        self.range_error("Maximum call stack size exceeded")
    }

    /// Самый частый вызов: обычная функция, уже переведённая, без особых просьб. `false` — тогда разбираться будет `enter`.
    ///
    /// # Safety
    /// Функция, `this` и параметры лежат в регистрах, как для `enter`.
    #[inline(always)]
    unsafe fn enter_easy(&mut self, base: u32, argc: u32, flags: u32) -> bool {
        unsafe {
            let r = self.regs.as_mut_ptr().add(base as usize);
            let callee = *r.sub(1);
            if !callee.is_class(class::FUNCTION) {
                return false;
            }
            let info = &mut self.functions[data(callee.0, 0) as usize];
            let Some(code) = &info.code else { return false };
            let code: *const Code = &**code;
            let about = &(*code).about;
            let plain_this = about.flags & (tree::STRICT | tree::ARROW) != 0 || (*r).is_object();
            if !about.easy || !plain_this || (base + about.registers as u32) as usize + 300 > REGISTERS || self.frames.len() + 1 >= DEEPEST {
                return false;
            }
            info.idle = 0;
            for local in argc.min(about.params as u32) + 1..about.locals as u32 {
                *r.add(local as usize) = Value::UNDEF;
            }
            self.top = base + about.registers as u32;
            let count = self.frames.len();
            self.frames.as_mut_ptr().add(count).write(Frame {
                code,
                pc: (*code).first(),
                base,
                flags,
                scope: Value(data(callee.0, 1)),
                new_target: Value::UNDEF,
                extras: Value::UNDEF,
                generator: Value::UNDEF,
            });
            self.frames.set_len(count + 1);
            true
        }
    }
    /// Начать вызов: функция лежит в регистре `base − 1`, `this` — в `base`, параметры — дальше. `None` — добавлен `Frame`, пора
    /// исполнять; `Some` — это была встроенная функция, и вот её ответ.
    fn enter(&mut self, base: u32, argc: u32, new_target: Value, flags: u32) -> Res<Option<Value>> {
        let (at, mut argc, mut new_target) = (base as usize, argc, new_target);
        loop {
            let callee = self.regs[at - 1];
            if !callee.is_object() || !has(callee.0, CALLABLE) {
                return Err(self.not_callable(callee, flags & NEW != 0));
            }
            match class_of(callee.0) {
                class::FUNCTION => {
                    let id = data(callee.0, 0) as usize;
                    let info = &mut self.functions[id];
                    info.idle = 0;
                    if info.code.is_none() {
                        self.top = base + 1 + argc;
                        self.compile(id as u32)?;
                    }
                    let Some(code) = &self.functions[id].code else { return Err(STOP) };
                    let code: *const Code = &**code;
                    // SAFETY: перевод выбрасывают, только когда не работает ни одна функция, см. `rest`.
                    let known = unsafe { &*code };
                    if at + known.registers as usize + 300 > REGISTERS || self.frames.len() + 1 >= DEEPEST {
                        return Err(self.overflow());
                    }
                    let mut flags = flags;
                    if flags & NEW != 0 {
                        if known.flags & (tree::ARROW | tree::METHOD | tree::ASYNC | tree::GENERATOR) != 0 {
                            return Err(self.not_callable(callee, true));
                        }
                        self.regs[at] = if known.flags & tree::DERIVED != 0 { Value::HOLE } else { self.this_for(new_target)? };
                    } else if known.flags & tree::CONSTRUCTOR != 0 {
                        let name = self.function_name(callee);
                        return Err(self.type_error(&format!("Class constructor {name} cannot be invoked without 'new'")));
                    } else if known.flags & (tree::STRICT | tree::ARROW) == 0 {
                        // Прежний, нестрогий код: `this` — всегда объект.
                        let this = self.regs[at];
                        if this.is_nullish() {
                            self.regs[at] = self.global;
                        } else if !this.is_object() {
                            self.regs[at] = self.to_object(this)?;
                        }
                    }
                    if known.flags & (tree::ASYNC | tree::GENERATOR) == tree::ASYNC {
                        flags |= WAITS;
                    }
                    let mut extras = Value::UNDEF;
                    if known.extras != 0 {
                        let skip = if known.extras == 1 { (known.params as u32).saturating_sub(1) } else { 0 }.min(argc) as usize;
                        extras = self.new_array();
                        let args = unsafe { core::slice::from_raw_parts(self.regs.as_ptr().add(at + 1 + skip), argc as usize - skip) };
                        self.fill(extras, args);
                    }
                    let (from, to) = (at + 1 + argc.min(known.params as u32) as usize, at + known.locals as usize);
                    if from < to {
                        self.regs[from..to].fill(Value::UNDEF);
                    }
                    self.top = base + known.registers as u32;
                    self.frames.push(Frame {
                        code,
                        pc: known.first(),
                        base,
                        flags,
                        scope: Value(data(callee.0, 1)),
                        new_target,
                        extras,
                        generator: Value::UNDEF,
                    });
                    return Ok(None);
                }
                class::NATIVE => {
                    let info = self.natives[data(callee.0, 0) as usize];
                    if flags & NEW != 0 && !info.constructor {
                        return Err(self.not_callable(callee, true));
                    }
                    let (top, mark) = (self.top, self.temps.len());
                    self.top = base + 1 + argc;
                    let call = Call { this: self.regs[at], new_target, callee, args: unsafe { self.regs.as_ptr().add(at + 1) }, argc };
                    let result = (info.run)(self, &call);
                    self.temps.truncate(mark);
                    self.top = top;
                    return result.map(Some);
                }
                class::BOUND => {
                    let (target, this, more) = (Value(data(callee.0, 0)), Value(data(callee.0, 1)), Value(data(callee.0, 2)));
                    let count = data(more.0, 0);
                    if at + (argc + count) as usize + 64 > REGISTERS {
                        return Err(self.overflow());
                    }
                    self.regs.copy_within(at + 1..at + 1 + argc as usize, at + 1 + count as usize);
                    for index in 0..count {
                        self.regs[at + 1 + index as usize] = Vm::element(more.0, index).unwrap_or(Value::UNDEF);
                    }
                    argc += count;
                    self.regs[at - 1] = target;
                    self.regs[at] = this;
                    if new_target == callee {
                        new_target = target;
                    }
                }
                _ => {
                    self.top = base + 1 + argc;
                    let args = self.regs[at + 1..at + 1 + argc as usize].to_vec();
                    return self.proxy_call(callee, self.regs[at], &args, new_target).map(Some);
                }
            }
        }
    }
    /// Новый объект для `new`: прототип берётся у функции, которую назвали.
    fn this_for(&mut self, new_target: Value) -> Res<Value> {
        let proto = self.get_n(new_target, N::prototype)?;
        let proto = if proto.is_object() { proto } else { self.p.object };
        let inside = if new_target.is_class(class::FUNCTION) { self.functions[data(new_target.0, 0) as usize].inside } else { 4 };
        let shape = self.root_shape(proto, 0, (inside & 63) as u32);
        Ok(Value(self.new_cell(class::PLAIN, shape)))
    }
    /// Прототип для объекта встроенного вида, который создают через `new`: у наследника он свой.
    pub fn proto_for(&mut self, call: &Call, usual: Value) -> Res<Value> {
        if call.new_target == Value::UNDEF || call.new_target == call.callee {
            return Ok(usual);
        }
        let proto = self.get_n(call.new_target, N::prototype)?;
        Ok(if proto.is_object() { proto } else { usual })
    }
    #[cold]
    fn not_callable(&mut self, value: Value, new: bool) -> Thrown {
        let what = self.callee_text().unwrap_or_else(|| self.about(value));
        self.type_error(&format!("{what} is not a {}", if new { "constructor" } else { "function" }))
    }
    /// Как в тексте записано то, что сейчас пробуют вызвать.
    fn callee_text(&mut self) -> Option<String> {
        let frame = self.frames.last()?;
        let code = unsafe { &*frame.code };
        let at = (frame.pc as usize - code.first() as usize) as u32 / 2;
        let id = data(self.regs[frame.base as usize - 1].0, 0);
        let place = *self.places_of(id).iter().rev().find(|place| place.0 < at)?;
        if place.0 + 3 < at {
            return None;
        }
        let script = &self.scripts[self.functions[id as usize].script as usize].script;
        let text = script.text.part(&mut self.shelf, place.1 as usize, place.2 as usize);
        let text = String::from_utf8_lossy(&text).into_owned();
        Some(if text.len() > 120 { format!("…{}", text.chars().rev().take(100).collect::<Vec<_>>().into_iter().rev().collect::<String>()) } else { text })
    }

    // ───────── Функции ─────────

    /// Сколько мест в таблице регистров хоть раз понадобилось: для отчётов.
    pub fn registers_used(&self) -> usize {
        self.regs.iter().rposition(|value| *value != Value::UNDEF).map_or(0, |last| last + 1)
    }
    pub fn closure(&mut self, id: u32, scope: Value, home: Value) -> Value {
        let flags = self.functions[id as usize].flags;
        // Функций на странице десятки тысяч, а `super` внутри есть у единиц: остальным два последних слова не нужны. Начальные значения
        // полей класса исполняются как функция, и `super` там тоже бывает.
        let words = if flags & (tree::SUPER | tree::FIELDS | tree::STATICS) != 0 { 4 } else { 2 };
        let shape = match flags & (tree::ASYNC | tree::GENERATOR) {
            0 if words == 2 => self.function_shape,
            0 => self.root_shape(self.p.function, 4, 0),
            tree::ASYNC => self.root_shape(self.p.async_function, words, 0),
            tree::GENERATOR => self.root_shape(self.p.generator_function, words, 0),
            _ => self.root_shape(self.p.async_generator_function, words, 0),
        };
        let function = self.new_cell(class::FUNCTION, shape);
        set_flag(function, CALLABLE | LAZY);
        set_data(function, 0, id);
        set_data(function, 1, scope.0);
        if words == 4 {
            set_data(function, 2, home.0);
        }
        Value(function)
    }
    pub fn new_native(&mut self, id: u32, with: Value) -> Value {
        let shape = self.root_shape(self.p.function, 2, 0);
        let function = self.new_cell(class::NATIVE, shape);
        set_flag(function, CALLABLE | LAZY);
        set_data(function, 0, id);
        set_data(function, 1, with.0);
        Value(function)
    }
    /// Завести `length`, `name` и `prototype`: до первого вопроса о них функция их не имеет.
    pub fn wake(&mut self, function: u32) {
        wr(function, rd(function) & !LAZY);
        let object = Value(function);
        let (length, name, flags) = if class_of(function) == class::NATIVE {
            let info = self.natives[data(function, 0) as usize];
            (info.length as u32, self.name(info.name), tree::METHOD)
        } else {
            let meta = self.meta(data(function, 0));
            (meta.length, meta.name, meta.flags)
        };
        let name = if name == Value::UNDEF { self.empty } else { name };
        self.put_named(function, self.n(N::length), Value::int(length as i32), C);
        self.put_named(function, self.n(N::name), name, C);
        if flags & tree::GENERATOR != 0 {
            let proto = if flags & tree::ASYNC != 0 { self.p.async_generator } else { self.p.generator };
            let prototype = self.new_object_with(proto);
            self.put_named(function, self.n(N::prototype), prototype, W);
        } else if flags & (tree::ARROW | tree::METHOD | tree::ASYNC | tree::CONSTRUCTOR) == 0 {
            let prototype = self.new_object();
            self.make_unique(prototype.0);
            self.put_named(prototype.0, self.n(N::constructor), object, HIDDEN);
            self.put_named(function, self.n(N::prototype), prototype, W);
        }
    }
    pub fn function_name(&mut self, function: Value) -> String {
        if has(function.0, LAZY) {
            if class_of(function.0) == class::NATIVE {
                return self.natives[data(function.0, 0) as usize].name.into();
            }
            let name = self.meta(data(function.0, 0)).name;
            return if name == Value::UNDEF { String::new() } else { self.key_text(name) };
        }
        match find(shape_of(function.0), self.n(N::name)) {
            Some((index, _)) if rdv(slot(function.0, index)).is_string() => self.chars(rdv(slot(function.0, index))).text(),
            _ => String::new(),
        }
    }
    /// Дать имя безымянной функции: `{[key]: () => {}}`.
    pub fn name_function(&mut self, function: Value, key: Value, before: &str) {
        if !function.is_object() || !has(function.0, CALLABLE) {
            return;
        }
        if has(function.0, LAZY) {
            self.wake(function.0);
        }
        let text = if key.is_symbol() {
            let about = rdv(key.0 + 4);
            let about = if about.is_string() { self.chars(about).text() } else { String::new() };
            if has(key.0, PRIVATE) || about.is_empty() { about } else { format!("[{about}]") }
        } else {
            self.key_text(key)
        };
        let name = self.name(&format!("{before}{text}"));
        self.put(function, self.n(N::name), name, C);
    }
    fn new_class_object(&mut self, id: u32, parent: Value, scope: Value) -> Res<(Value, Value)> {
        let (up, up_proto) = if parent == Value::HOLE {
            (self.p.function, self.p.object)
        } else if parent == Value::NULL {
            (self.p.function, Value::NULL)
        } else {
            if !self.is_constructor(parent) {
                let what = self.about(parent);
                return Err(self.type_error(&format!("Class extends value {what} is not a constructor or null")));
            }
            let proto = self.get_n(parent, N::prototype)?;
            if !proto.is_object() && proto != Value::NULL {
                return Err(self.type_error("Class extends value does not have valid prototype property"));
            }
            (parent, proto)
        };
        let shape = self.root_shape(up_proto, 0, 0);
        let proto = Value(self.new_cell(class::PLAIN, shape));
        self.make_unique(proto.0);
        let shape = self.root_shape(up, 4, 4);
        let class = Value(self.new_cell(class::FUNCTION, shape));
        set_flag(class.0, CALLABLE);
        set_data(class.0, 0, id);
        set_data(class.0, 1, scope.0);
        set_data(class.0, 2, proto.0);
        let meta = self.meta(id);
        let name = if meta.name == Value::UNDEF { self.empty } else { meta.name };
        self.put_named(class.0, self.n(N::length), Value::int(meta.length as i32), C);
        self.put_named(class.0, self.n(N::name), name, C);
        self.put_named(class.0, self.n(N::prototype), proto, 0);
        self.put_named(proto.0, self.n(N::constructor), class, HIDDEN);
        Ok((class, proto))
    }
    pub fn is_constructor(&self, value: Value) -> bool {
        if !self.is_callable(value) {
            return false;
        }
        match class_of(value.0) {
            class::FUNCTION => {
                self.functions[data(value.0, 0) as usize].flags & (tree::ARROW | tree::METHOD | tree::ASYNC | tree::GENERATOR) == 0
            }
            class::NATIVE => self.natives[data(value.0, 0) as usize].constructor,
            _ => self.is_constructor(Value(data(value.0, 0))),
        }
    }
    /// Метод, get или set объекта. `bits` — вид (см. `tree::Kind`), `ENUMERABLE` — виден при переборе.
    fn define_method(&mut self, object: Value, key: Value, function: Value, bits: u16) {
        let kind = bits & 7;
        let flags = C | if bits as u32 & ENUMERABLE != 0 { E } else { 0 };
        if self.meta(data(function.0, 0)).name == Value::UNDEF {
            self.name_function(function, key, ["", "get ", "set "].get(kind as usize).unwrap_or(&""));
        }
        if kind != 1 && kind != 2 {
            self.put(object, key, function, flags | W);
            return;
        }
        let had = self.own(object.0, key).filter(|own| own.flags & ACC != 0);
        let (mut get, mut set) = had.map_or((Value::UNDEF, Value::UNDEF), |own| (rdv(own.value.0 + 4), rdv(own.value.0 + 8)));
        if kind == 1 { get = function } else { set = function }
        let pair = self.new_pair(get, set);
        self.put(object, key, pair, flags | ACC);
    }
    fn new_arguments(&mut self, extras: Value, callee: Value, strict: bool) -> Value {
        let object = Value(self.new_class(class::ARGUMENTS, self.p.object));
        wr(object.0 + 12, rd(extras.0 + 12)); // те же элементы: сам массив дальше не нужен
        let size = data(extras.0, 0);
        self.put(object, self.n(N::length), Value::int(size as i32), HIDDEN);
        self.put(object, self.sym.iterator, self.p.array_values, HIDDEN);
        if !strict {
            self.put(object, self.n(N::callee), callee, HIDDEN);
        }
        object
    }

    // ───────── Где мы: для сообщений об ошибках ─────────

    /// Свойство без вызова функций get.
    pub fn plain(&mut self, object: Value, key: Value) -> Value {
        let mut at = object;
        while at.is_object() && class_of(at.0) != class::PROXY {
            if let Some(own) = self.own(at.0, key) {
                return if own.flags & ACC == 0 { own.value } else { Value::UNDEF };
            }
            at = proto_of(at.0);
        }
        Value::UNDEF
    }
    pub fn put_stack(&mut self, error: Value) {
        let mut text = String::new();
        let (name, message) = (self.plain(error, self.n(N::name)), self.plain(error, self.n(N::message)));
        if name.is_string() {
            text = self.chars(name).text();
        }
        if message.is_string() && length(message) > 0 {
            text = format!("{text}: {}", self.chars(message).text());
        }
        let trace = self.where_we_are(10);
        text.push_str(&trace);
        let stack = self.text(&text);
        self.put(error, self.n(N::stack), stack, HIDDEN);
    }
    pub fn where_we_are(&mut self, most: usize) -> String {
        let mut text = String::new();
        for index in (0..self.frames.len()).rev().take(most) {
            let (code, base, pc) = (self.frames[index].code, self.frames[index].base, self.frames[index].pc);
            let code = unsafe { &*code };
            let callee = self.regs[base as usize - 1];
            if !callee.is_class(class::FUNCTION) {
                continue;
            }
            let id = data(callee.0, 0);
            let (script, meta) = (self.functions[id as usize].script as usize, self.meta(id));
            let at = (pc as usize - code.first() as usize) as u32 / 2;
            let byte = self.places_of(id).iter().rev().find(|place| place.0 < at).map_or(meta.from, |place| place.1);
            let name = if meta.name == Value::UNDEF { String::from("<anonymous>") } else { self.key_text(meta.name) };
            let info = &self.scripts[script];
            let (line, column) = info.script.text.place(&mut self.shelf, &info.lines, byte as usize);
            text.push_str(&format!("\n    at {name} ({}:{line}:{column})", info.script.url));
        }
        text
    }

    // ───────── Обходы ─────────

    /// Начать обход: в `state` — кого, в `state + 1` — его `next`. У обычного массива вместо `next` — номер элемента.
    fn iterate(&mut self, value: Value, state: *mut Value) -> Res<()> {
        let (it, next) = self.iterator(value)?;
        // SAFETY: регистры лежат на месте, см. run.
        unsafe {
            *state = it;
            *state.add(1) = next;
            *state.add(2) = Value::UNDEF;
        }
        Ok(())
    }
    pub fn iterator(&mut self, value: Value) -> Res<(Value, Value)> {
        let method = if value.is_nullish() { Value::UNDEF } else { self.get(value, self.sym.iterator)? };
        if method == self.p.array_values && value.is_class(class::ARRAY) && self.plain(self.p.array_iterator, self.n(N::next)) == self.p.array_next {
            return Ok((value, Value::int(0)));
        }
        if !self.is_callable(method) {
            let what = self.about(value);
            return Err(self.type_error(&format!("{what} is not iterable")));
        }
        let it = self.call(method, value, &[])?;
        if !it.is_object() {
            return Err(self.type_error("Result of the Symbol.iterator method is not an object"));
        }
        let next = self.get_n(it, N::next)?;
        Ok((it, next))
    }
    /// Следующее значение обхода; `None` — кончился. `next` — ячейка: у массива в ней растёт номер.
    #[inline(never)]
    pub fn step(&mut self, it: Value, next: &mut Value) -> Res<Option<Value>> {
        if next.is_int() {
            let index = next.as_int();
            if index as u32 >= data(it.0, 0) {
                return Ok(None);
            }
            *next = Value::int(index + 1);
            return match Vm::element(it.0, index as u32) {
                Some(value) => Ok(Some(value)),
                None => self.get(it, Value::int(index)).map(Some),
            };
        }
        if *next == self.p.array_next && it.is_class(class::ITERATOR) {
            return self.advance(it);
        }
        let result = self.call(*next, it, &[])?;
        if !result.is_object() {
            let what = self.about(result);
            return Err(self.type_error(&format!("Iterator result {what} is not an object")));
        }
        let done = self.get_n(result, N::done)?;
        if self.truth(done) { Ok(None) } else { self.get_n(result, N::value).map(Some) }
    }
    /// Уйти из обхода раньше конца.
    pub fn close(&mut self, it: Value, next: Value) -> Res<()> {
        if next.is_int() || *&next == self.p.array_next && it.is_class(class::ITERATOR) {
            return Ok(());
        }
        let method = self.get_n(it, N::ret)?;
        if !method.is_nullish() {
            let result = self.call(method, it, &[])?;
            if !result.is_object() {
                return Err(self.type_error("Iterator result is not an object"));
            }
        }
        Ok(())
    }
    /// Обойти всё и отдать каждое значение `each`. Ошибка внутри закрывает обход.
    pub fn for_of(&mut self, value: Value, mut each: impl FnMut(&mut Vm, Value) -> Res<()>) -> Res<()> {
        let (it, mut next) = self.iterator(value)?;
        let mark = self.temps.len();
        self.temps.extend([it, next]);
        while let Some(item) = self.step(it, &mut next)? {
            if let Err(thrown) = each(self, item) {
                let _ = self.close(it, next);
                return Err(thrown);
            }
        }
        self.temps.truncate(mark);
        Ok(())
    }
    /// Всё, что даёт обход, — массивом.
    pub fn spread(&mut self, array: Value, value: Value) -> Res<()> {
        if value.is_class(class::ARRAY) && !has(value.0, SPARSE) {
            let (it, next) = self.iterator(value)?;
            if it == value && next.is_int() {
                let size = data(value.0, 0);
                self.reserve(array.0, data(array.0, 0) + size)?;
                for index in 0..size {
                    let item = Vm::element(value.0, index).unwrap_or(Value::UNDEF);
                    self.push(array, item);
                }
                return Ok(());
            }
        }
        self.for_of(value, |vm, item| {
            vm.push(array, item);
            Ok(())
        })
    }
    pub fn iter_result(&mut self, value: Value, done: bool) -> Value {
        let shape = self.root_shape(self.p.object, 0, 2);
        let result = Value(self.new_cell(class::PLAIN, shape));
        self.put_named(result.0, self.n(N::value), value, ALL);
        self.put_named(result.0, self.n(N::done), Value::bool(done), ALL);
        result
    }
    /// Имена для `for (x in object)`: свои и унаследованные, каждое один раз.
    fn names_in(&mut self, value: Value) -> Res<Value> {
        let names = self.new_array();
        if value.is_nullish() {
            return Ok(names);
        }
        let mut at = self.to_object(value)?;
        let mut seen: Vec<Value> = Vec::new();
        let mut first = true;
        while at.is_object() {
            if class_of(at.0) != class::PROXY && !first && !has(at.0, EXOTIC | LAZY) && rd(at.0 + 12) == 0 && keys_of(shape_of(at.0)).all(|(_, flags)| flags & E == 0) {
                at = proto_of(at.0);
                continue;
            }
            for key in self.own_keys(at)? {
                if key.is_symbol() || !first && seen.contains(&key) {
                    continue;
                }
                let Some(own) = self.get_own(at, key)? else { continue };
                seen.push(key);
                if own.flags & E != 0 {
                    let name = self.key_string(key);
                    self.push(names, name);
                }
            }
            first = false;
            at = self.get_proto(at)?;
        }
        Ok(names)
    }

    // ───────── Остановка и продолжение ─────────

    pub fn new_generator(&mut self, proto: Value, about: Value) -> Value {
        let object = self.new_class(class::GENERATOR, proto);
        set_data(object, 1, Value::UNDEF.0);
        set_data(object, 2, about.0);
        set_data(object, 3, Value::UNDEF.0);
        Value(object)
    }
    /// Спрятать регистры верхней функции в объект и убрать её.
    fn suspend(&mut self, generator: Value, pc: *const u16, how: u32) {
        let Some(frame) = self.frames.pop() else { return };
        let code = unsafe { &*frame.code };
        let count = code.registers as u32 + 1;
        let mut saved = data(generator.0, 0);
        if saved == 0 {
            saved = self.heap.take(8 + count * 4);
            wr(saved, kind::SLOTS as u32);
            wr(saved + 4, count);
            set_data(generator.0, 0, saved);
        }
        for index in 0..count {
            // В неиспользованном регистре может лежать давно убранное: хранить можно только живое.
            let value = self.regs[(frame.base - 1 + index) as usize];
            let live = !value.is_cell() || value.0 == 0 || self.heap.owner(value.0) == Some(value.0);
            wrv(saved + 8 + index * 4, if live { value } else { Value::UNDEF });
        }
        set_data(generator.0, 1, frame.scope.0);
        set_data(generator.0, 3, if frame.new_target == Value::UNDEF { frame.extras.0 } else { frame.new_target.0 });
        set_data(generator.0, 4, (pc as usize - code.first() as usize) as u32 / 2);
        set_data(generator.0, 5, how);
    }
    /// Продолжить остановленную функцию. `mode`: 0 — дать ей значение, 1 — бросить в ней ошибку, 2 — попросить закончить.
    /// Ответ: значение и почему она остановилась снова.
    pub fn resume(&mut self, generator: Value, mode: u32, value: Value) -> Res<(Value, u8)> {
        let how = data(generator.0, 5);
        if how == state::RUNNING {
            return Err(self.type_error("Generator is already running"));
        }
        if how == state::DONE || how == state::START && mode != 0 {
            set_data(generator.0, 5, state::DONE);
            return match mode {
                0 => Ok((Value::UNDEF, FINISHED)),
                1 => Err(Thrown(value)),
                _ => Ok((value, FINISHED)),
            };
        }
        self.deep()?;
        let saved = data(generator.0, 0);
        let (top, count) = (self.top, rd(saved + 4));
        if top as usize + count as usize + 300 > REGISTERS || self.frames.len() + 1 >= DEEPEST {
            return Err(self.overflow());
        }
        for index in 0..count {
            self.regs[(top + index) as usize] = rdv(saved + 8 + index * 4);
        }
        let (base, id) = (top + 1, data(rd(saved + 8), 0) as usize);
        self.functions[id].idle = 0;
        if self.functions[id].code.is_none() {
            self.compile(id as u32)?;
        }
        let Some(code) = &self.functions[id].code else { return Err(STOP) };
        let code: *const Code = &**code;
        let mut pc = unsafe { (*code).first().add(data(generator.0, 4) as usize) };
        let mut throw = false;
        // SAFETY: место остановки — внутри команд функции.
        unsafe {
            match how {
                state::YIELD => match mode {
                    0 => pc = (*code).first().add(*pc as usize | (*pc.add(1) as usize) << 16),
                    1 => throw = true,
                    _ => pc = pc.add(2),
                },
                state::RAW => {
                    let register = *pc.sub(1) >> 8;
                    self.regs[base as usize + register as usize] = Value::int(mode as i32);
                }
                state::AWAIT => throw = mode == 1,
                _ => {}
            }
        }
        self.top = base + unsafe { (*code).about.registers as u32 };
        set_data(generator.0, 5, state::RUNNING);
        self.frames.push(Frame {
            code,
            pc,
            base,
            flags: LAST | RESUMED,
            scope: Value(data(generator.0, 1)),
            new_target: Value::UNDEF,
            extras: Value(data(generator.0, 3)),
            generator,
        });
        self.paused = FINISHED;
        let result = self.run(value, throw);
        self.top = top;
        let paused = core::mem::replace(&mut self.paused, FINISHED);
        result.map(|value| (value, paused))
    }

    // ───────── Ошибки ─────────

    /// Найти того, кто ловит. `Ok(false)` — нашёлся, верхний `Frame` готов продолжать с ошибкой в накопителе; `Ok(true)` — async-функция
    /// превратила ошибку в обещание, оно в `value`; `Err` — поймать некому до самого Rust.
    fn unwind(&mut self, thrown: Thrown, value: &mut Value) -> Result<bool, Thrown> {
        loop {
            let Some(frame) = self.frames.last_mut() else { return Err(thrown) };
            let code = unsafe { &*frame.code };
            if thrown != STOP {
                let at = (frame.pc as usize - code.first() as usize) as u32 / 2 - 1;
                if let Some(guard) = code.guards().iter().find(|guard| guard.from <= at && at < guard.end) {
                    frame.scope = self.regs[(frame.base + guard.scope as u32) as usize];
                    frame.pc = unsafe { code.first().add(guard.to as usize) };
                    self.top = frame.base + code.registers as u32;
                    *value = thrown.0;
                    return Ok(false);
                }
            }
            let (flags, generator) = (frame.flags, frame.generator);
            self.frames.pop();
            if flags & RESUMED != 0 {
                set_data(generator.0, 5, state::DONE);
            }
            if flags & WAITS != 0 && thrown != STOP {
                *value = self.settled(thrown.0, false);
                if flags & LAST != 0 {
                    // run вернёт обещание как обычный ответ.
                    return Ok(true);
                }
                let Some(frame) = self.frames.last() else { return Ok(true) };
                self.top = frame.base + unsafe { (*frame.code).about.registers as u32 };
                return Ok(false);
            }
            if flags & LAST != 0 {
                return Err(thrown);
            }
        }
    }
    /// Пора убрать мусор или спросить браузер, не хватит ли.
    #[inline(never)]
    fn pause(&mut self) -> Res<()> {
        if self.over {
            return Err(STOP);
        }
        if self.heap.taken > self.quota || self.heap.full {
            self.collect()?;
        }
        if self.ticks & 0x3FFF == 0 {
            if !(self.hooks.poll)(self) {
                return Err(STOP);
            }
            // Элементы страницы лежат не в куче скриптов, и сама она о них не узнает.
            if self.is_short() {
                self.collect()?;
            }
        }
        Ok(())
    }

    // ───────── Действия, для которых быстрого пути не нашлось ─────────

    #[inline(never)]
    pub fn arith(&mut self, op: O, a: Value, b: Value) -> Res<Value> {
        if op == O::Add {
            if a.is_string() && b.is_string() {
                return self.join(a, b);
            }
            if !(a.is_number() && b.is_number()) {
                let a = self.to_primitive(a, Hint::Any)?;
                let b = self.to_primitive(b, Hint::Any)?;
                if a.is_string() || b.is_string() {
                    let a = self.to_string(a)?;
                    let b = self.to_string(b)?;
                    return self.join(a, b);
                }
                let (a, b) = (self.to_numeric(a)?, self.to_numeric(b)?);
                return self.numeric(op, a, b);
            }
        }
        let a = self.to_numeric(a)?;
        let b = self.to_numeric(b)?;
        self.numeric(op, a, b)
    }
    fn numeric(&mut self, op: O, a: Value, b: Value) -> Res<Value> {
        if a.is_bigint() || b.is_bigint() {
            return crate::std::bigint::apply(self, op, a, b);
        }
        let (x, y) = (Vm::double(a), Vm::double(b));
        let int = crate::convert::to_int32;
        let result = match op {
            O::Add => x + y,
            O::Sub => x - y,
            O::Mul => x * y,
            O::Div => crate::float::div(x, y),
            O::Mod => crate::float::modulo(x, y),
            O::Pow => crate::float::pow(x, y),
            O::Shl => return Ok(self.integer(int(x) << (int(y) & 31))),
            O::Sar => return Ok(self.integer(int(x) >> (int(y) & 31))),
            O::Shr => return Ok(self.uint(int(x) as u32 >> (int(y) & 31))),
            O::BitAnd => return Ok(self.integer(int(x) & int(y))),
            O::BitOr => return Ok(self.integer(int(x) | int(y))),
            O::BitXor => return Ok(self.integer(int(x) ^ int(y))),
            _ => f64::NAN,
        };
        Ok(self.number(result))
    }
    #[inline(never)]
    fn compare(&mut self, op: O, a: Value, b: Value) -> Res<Value> {
        let answer = match op {
            O::Lt => self.less(a, b, true)? == Some(true),
            O::Gt => self.less(b, a, false)? == Some(true),
            O::Le => self.less(b, a, false)? == Some(false),
            O::Ge => self.less(a, b, true)? == Some(false),
            O::Eq => self.loose_equal(a, b)?,
            O::Ne => !self.loose_equal(a, b)?,
            O::StrictEq => self.strict_equal(a, b),
            O::StrictNe => !self.strict_equal(a, b),
            O::InstanceOf => self.instance_of(a, b)?,
            _ => {
                if !b.is_object() {
                    let (what, whom) = (self.about(a), self.about(b));
                    return Err(self.type_error(&format!("Cannot use 'in' operator to search for {what} in {whom}")));
                }
                let key = self.to_key(a)?;
                self.has_property(b, key)?
            }
        };
        Ok(Value::bool(answer))
    }
    #[inline(never)]
    fn unary(&mut self, op: O, a: Value) -> Res<Value> {
        let a = self.to_numeric(a)?;
        if a.is_bigint() {
            return crate::std::bigint::unary(self, op, a);
        }
        let number = Vm::double(a);
        Ok(match op {
            O::BitNot => self.integer(!crate::convert::to_int32(number)),
            O::Minus => self.number(-number),
            O::Inc => self.number(number + 1.0),
            O::Dec => self.number(number - 1.0),
            _ => a,
        })
    }
    #[cold]
    pub(crate) fn too_early(&mut self, name: Value) -> Thrown {
        let name = self.key_text(name);
        self.reference_error(&format!("Cannot access '{name}' before initialization"))
    }
    fn super_home(&mut self, callee: Value) -> Value {
        let home = Value(data(callee.0, 2));
        if home.is_object() { proto_of(home.0) } else { Value::UNDEF }
    }
    /// `yield*`: передать вложенному обходу то, что прислали нам. `None` — у него нет `return`, заканчиваем сами.
    fn delegate(&mut self, it: Value, next: &mut Value, mode: i32, value: Value) -> Res<Option<Value>> {
        if next.is_int() {
            return match mode {
                0 => {
                    let item = self.step(it, next)?;
                    Ok(Some(self.iter_result(item.unwrap_or(Value::UNDEF), item.is_none())))
                }
                1 => Err(Thrown(value)),
                _ => Ok(None),
            };
        }
        let method = match mode {
            0 => *next,
            1 => self.get_n(it, N::throw)?,
            _ => self.get_n(it, N::ret)?,
        };
        if method.is_nullish() && mode != 0 {
            if mode == 2 {
                return Ok(None);
            }
            self.close(it, *next)?;
            return Err(self.type_error("The iterator does not provide a 'throw' method"));
        }
        self.call(method, it, &[value]).map(Some)
    }

    // ───────── Исполнение ─────────

    /// Исполнять верхнюю функцию и всё, что она вызовет, пока не вернётся та, которую позвал Rust. `throw` — начать с ошибки `start`.
    pub(crate) fn run(&mut self, start: Value, throw: bool) -> Res<Value> {
        let mut a = start;
        let mut thrown = throw.then_some(Thrown(start));
        'frame: loop {
            if let Some(error) = thrown.take()
                && self.unwind(error, &mut a)?
            {
                return Ok(a);
            }
            // SAFETY (для всего цикла): ряд регистров и список `frames` заведены сразу во весь размер и не переезжают; номера
            // регистров, постоянных и переходов пишет compile.rs, программа страницы на них не влияет.
            unsafe {
                let frame: *mut Frame = {
                    let last = self.frames.len() - 1;
                    self.frames.as_mut_ptr().add(last)
                };
                let code: &Code = &*(*frame).code;
                let ops = code.first();
                let values = code.constants();
                let notes = code.notes();
                let r: *mut Value = self.regs.as_mut_ptr().add((*frame).base as usize);
                let mut pc = (*frame).pc;
                let error: Thrown = 'run: loop {
                    macro_rules! t {
                        ($what:expr) => {
                            match $what {
                                Ok(value) => value,
                                Err(error) => {
                                    (*frame).pc = pc;
                                    break 'run error;
                                }
                            }
                        };
                    }
                    macro_rules! slow {
                        ($what:expr) => {{
                            (*frame).pc = pc;
                            t!($what)
                        }};
                    }
                    macro_rules! unit {
                        () => {{
                            let unit = *pc;
                            pc = pc.add(1);
                            unit
                        }};
                    }
                    macro_rules! constant {
                        () => {
                            *values.add(unit!() as usize)
                        };
                    }
                    macro_rules! memo {
                        () => {
                            &*notes.add(unit!() as usize)
                        };
                    }
                    macro_rules! safe {
                        () => {
                            self.ticks = self.ticks.wrapping_add(1);
                            if self.heap.taken > self.quota || self.heap.full || self.ticks & 0x3FFF == 0 {
                                slow!(self.pause());
                            }
                        };
                    }
                    // Перейти, если условие верно: место перехода — в двух добавках.
                    macro_rules! jump_if {
                        ($when:expr) => {
                            if $when {
                                let to = ops.add(*pc as usize | (*pc.add(1) as usize) << 16);
                                let back = to < pc;
                                pc = to;
                                if back {
                                    safe!();
                                }
                            } else {
                                pc = pc.add(2);
                            }
                        };
                    }
                    // Новая функция готова начать. Начало вызова — ещё одно место, где можно убрать мусор.
                    macro_rules! entered {
                        () => {{
                            if self.heap.taken > self.quota || self.heap.full {
                                if let Err(error) = self.pause() {
                                    thrown = Some(error);
                                }
                            }
                            continue 'frame;
                        }};
                    }
                    macro_rules! enter {
                        ($at:expr, $argc:expr, $target:expr, $flags:expr) => {{
                            (*frame).pc = pc;
                            match self.enter((*frame).base + $at as u32 + 1, $argc as u32, $target, $flags) {
                                Ok(None) => entered!(),
                                Ok(Some(value)) => {
                                    a = value;
                                    self.top = (*frame).base + code.registers as u32;
                                }
                                Err(error) => {
                                    self.top = (*frame).base + code.registers as u32;
                                    break 'run error;
                                }
                            }
                        }};
                    }
                    // Готовое значение чаще всего тут же кладут в регистр. Выбор следующей команды стоит дороже самой записи, поэтому
                    // «положить» исполняется здесь же, без нового круга.
                    macro_rules! keep {
                        () => {{
                            let next = *pc;
                            if next as u8 == O::Store as u8 {
                                *r.add(next as usize >> 8) = a;
                                pc = pc.add(1);
                            }
                        }};
                    }
                    // Числовое действие: сначала быстро для целых, потом для дробных, потом по всем правилам.
                    let word = *pc;
                    pc = pc.add(1);
                    let at = word as usize >> 8;
                    macro_rules! math {
                        ($op:expr, $x:ident, $y:ident, $quick:expr, $float:expr) => {{
                            let ($x, $y) = (*r.add(word as usize >> 8), a);
                            if $x.is_int() && $y.is_int() {
                                a = $quick;
                            } else if $x.is_number() && $y.is_number() {
                                let ($x, $y) = (Vm::double($x), Vm::double($y));
                                a = self.number($float);
                            } else {
                                a = slow!(self.arith($op, $x, $y));
                            }
                        }};
                    }
                    macro_rules! bits {
                        ($op:expr, $x:ident, $y:ident, $quick:expr) => {{
                            let ($x, $y) = (*r.add(word as usize >> 8), a);
                            a = if $x.is_int() && $y.is_int() {
                                let ($x, $y) = ($x.as_int(), $y.as_int());
                                $quick
                            } else {
                                slow!(self.arith($op, $x, $y))
                            };
                        }};
                    }
                    macro_rules! order {
                        ($op:expr, $sign:tt) => {{
                            let (x, y) = (*r.add(word as usize >> 8), a);
                            a = if x.is_int() && y.is_int() {
                                Value::bool((x.0 as i32) $sign (y.0 as i32))
                            } else if x.is_number() && y.is_number() {
                                Value::bool(Vm::double(x) $sign Vm::double(y))
                            } else {
                                slow!(self.compare($op, x, y))
                            };
                        }};
                    }
                    #[cfg(feature = "tally")]
                    self.tally.count(data(self.regs[(*frame).base as usize - 1].0, 0), word as u8);
                    match core::mem::transmute::<u8, O>(word as u8) {
                        O::Undef => {
                            a = Value::UNDEF;
                            keep!();
                        }
                        O::Null => {
                            a = Value::NULL;
                            keep!();
                        }
                        O::True => a = Value::TRUE,
                        O::False => a = Value::FALSE,
                        O::Hole => a = Value::HOLE,
                        O::Small => {
                            a = Value::int(at as u8 as i8 as i32);
                            keep!();
                        }
                        O::Int => {
                            let number = (*pc as u32 | (*pc.add(1) as u32) << 16) as i32;
                            pc = pc.add(2);
                            a = Value::int(number);
                        }
                        O::Const => {
                            a = constant!();
                            keep!();
                        }
                        O::Load => {
                            a = *r.add(at);
                            keep!();
                        }
                        O::Store => {
                            *r.add(at) = a;
                            // За записью обычно готовят следующее значение: `Load`, а за ним опять `Store`.
                            let mut next = *pc;
                            while next as u8 == O::Load as u8 {
                                a = *r.add(next as usize >> 8);
                                pc = pc.add(1);
                                next = *pc;
                                if next as u8 != O::Store as u8 {
                                    break;
                                }
                                *r.add(next as usize >> 8) = a;
                                pc = pc.add(1);
                                next = *pc;
                            }
                        }
                        O::Move => *r.add(at) = *r.add(unit!() as usize),

                        O::LoadScope => {
                            let mut scope = (*frame).scope.0;
                            for _ in 0..at {
                                scope = rd(scope + 4);
                            }
                            a = rdv(scope + 8 + unit!() as u32 * 4);
                            keep!();
                        }
                        O::LoadScopeChecked => {
                            let mut scope = (*frame).scope.0;
                            for _ in 0..at {
                                scope = rd(scope + 4);
                            }
                            a = rdv(scope + 8 + unit!() as u32 * 4);
                            let name = constant!();
                            if a == Value::HOLE {
                                slow!(Err(self.too_early(name)));
                            }
                            keep!();
                        }
                        O::StoreScope | O::StoreScopeChecked => {
                            let mut scope = (*frame).scope.0;
                            for _ in 0..at {
                                scope = rd(scope + 4);
                            }
                            wrv(scope + 8 + unit!() as u32 * 4, a);
                        }
                        O::PushScope => {
                            let count = unit!() as u32;
                            let bytes = 8 + count * 4;
                            let scope = self.heap.take(bytes);
                            wr(scope, kind::SCOPE as u32 | count << 16);
                            wrv(scope + 4, (*frame).scope);
                            for index in 0..count {
                                wrv(scope + 8 + index * 4, Value::HOLE);
                            }
                            (*frame).scope = Value(scope);
                        }
                        O::PopScope => (*frame).scope = rdv((*frame).scope.0 + 4),
                        O::CloneScope => {
                            let old = (*frame).scope.0;
                            let count = rd(old) >> 16;
                            let scope = self.heap.take(8 + count * 4);
                            for index in 0..count + 2 {
                                wr(scope + index * 4, rd(old + index * 4));
                            }
                            (*frame).scope = Value(scope);
                        }
                        O::SaveScope => *r.add(at) = (*frame).scope,
                        O::RestoreScope => (*frame).scope = *r.add(at),
                        O::CheckHole => {
                            let name = constant!();
                            if a == Value::HOLE {
                                slow!(Err(self.too_early(name)));
                            }
                        }
                        O::CheckThis => {
                            if a == Value::HOLE {
                                let why = "Must call super constructor in derived class before accessing 'this' or returning from derived constructor";
                                slow!(Err(self.reference_error(why)));
                            }
                        }

                        O::LoadGlobal => {
                            let name = constant!();
                            let memo = memo!();
                            a = match self.known_global(memo) {
                                Some(value) if value != Value::HOLE => value,
                                _ => match slow!(self.global(name, Some(memo))) {
                                    Some(value) => value,
                                    None => {
                                        let name = self.key_text(name);
                                        slow!(Err(self.reference_error(&format!("{name} is not defined"))))
                                    }
                                },
                            };
                        }
                        O::StoreGlobal => {
                            let name = constant!();
                            pc = pc.add(1);
                            slow!(self.set_global(name, a, code.flags & tree::STRICT != 0));
                        }
                        O::TypeofGlobal => {
                            let name = constant!();
                            pc = pc.add(1);
                            let value = slow!(self.global(name, None)).unwrap_or(Value::UNDEF);
                            a = self.type_of(value);
                        }
                        O::DeclareVar => {
                            let name = constant!();
                            let global = self.global;
                            if self.own(global.0, name).is_none() {
                                self.put(global, name, Value::UNDEF, W | E);
                            }
                        }
                        O::DefineGlobal => {
                            let name = constant!();
                            self.put(self.global, name, a, W | E);
                        }
                        O::DeclareLexical => {
                            let name = constant!();
                            if self.lexicals.iter().any(|one| one.name == name) {
                                let name = self.key_text(name);
                                slow!(Err(self.syntax_error(&format!("Identifier '{name}' has already been declared"))));
                            }
                            self.lexicals.push(Lexical { name, value: Value::HOLE, fixed: at != 0 });
                            self.epoch = self.epoch.wrapping_add(1);
                        }
                        O::InitLexical => {
                            let name = constant!();
                            if let Some(one) = self.lexicals.iter_mut().find(|one| one.name == name) {
                                one.value = a;
                            }
                        }
                        O::ConstError => {
                            pc = pc.add(1);
                            slow!(Err(self.type_error("Assignment to constant variable.")));
                        }

                        O::Add => {
                            let (x, y) = (*r.add(at), a);
                            if x.is_int() && y.is_int() {
                                // Метка целого — единица в младшем бите: одну из двух надо вычесть.
                                let (sum, over) = (x.0 as i32).overflowing_add(y.0 as i32 - 1);
                                a = if over { self.new_double(x.as_int() as f64 + y.as_int() as f64) } else { Value(sum as u32) };
                            } else if x.is_number() && y.is_number() {
                                a = self.number(Vm::double(x) + Vm::double(y));
                            } else {
                                a = slow!(self.arith(O::Add, x, y));
                            }
                        }
                        O::Sub => math!(O::Sub, x, y, self.integer(x.as_int() - y.as_int()), x - y),
                        O::Mul => math!(O::Mul, x, y, {
                            let product = x.as_int() as i64 * y.as_int() as i64;
                            if product != 0 && (INT_MIN as i64..=INT_MAX as i64).contains(&product) {
                                Value::int(product as i32)
                            } else {
                                self.number(x.as_int() as f64 * y.as_int() as f64)
                            }
                        }, x * y),
                        O::Div => math!(O::Div, x, y, {
                            let (x, y) = (x.as_int(), y.as_int());
                            if y > 0 && x % y == 0 && x != 0 { self.integer(x / y) } else { self.number(crate::float::div(x as f64, y as f64)) }
                        }, crate::float::div(x, y)),
                        O::Mod => math!(O::Mod, x, y, {
                            let (x, y) = (x.as_int(), y.as_int());
                            if x >= 0 && y > 0 { Value::int(x % y) } else { self.number(crate::float::modulo(x as f64, y as f64)) }
                        }, crate::float::modulo(x, y)),
                        O::Pow => a = slow!(self.arith(O::Pow, *r.add(at), a)),
                        O::Shl => bits!(O::Shl, x, y, self.integer(x << (y & 31))),
                        O::Sar => bits!(O::Sar, x, y, Value::int(x >> (y & 31))),
                        O::Shr => bits!(O::Shr, x, y, self.uint(x as u32 >> (y & 31))),
                        O::BitAnd => bits!(O::BitAnd, x, y, Value::int(x & y)),
                        O::BitOr => bits!(O::BitOr, x, y, Value::int(x | y)),
                        O::BitXor => bits!(O::BitXor, x, y, Value::int(x ^ y)),
                        O::Lt => order!(O::Lt, <),
                        O::Gt => order!(O::Gt, >),
                        O::Le => order!(O::Le, <=),
                        O::Ge => order!(O::Ge, >=),
                        O::StrictEq => {
                            let x = *r.add(at);
                            a = Value::bool(if x == a && !x.is_double() { true } else { self.strict_equal(x, a) });
                        }
                        O::StrictNe => {
                            let x = *r.add(at);
                            a = Value::bool(if x == a && !x.is_double() { false } else { !self.strict_equal(x, a) });
                        }
                        O::Eq => a = slow!(self.compare(O::Eq, *r.add(at), a)),
                        O::Ne => a = slow!(self.compare(O::Ne, *r.add(at), a)),
                        O::In => a = slow!(self.compare(O::In, *r.add(at), a)),
                        O::InstanceOf => a = slow!(self.compare(O::InstanceOf, *r.add(at), a)),
                        O::AddSmall => {
                            let y = at as u8 as i8 as i32;
                            if a.is_int() {
                                a = self.integer(a.as_int() + y);
                            } else {
                                a = slow!(self.arith(O::Add, a, Value::int(y)));
                            }
                        }
                        O::Inc => {
                            let x = *r.add(at);
                            a = if x.is_int() { self.integer(x.as_int() + 1) } else { slow!(self.unary(O::Inc, x)) };
                            *r.add(at) = a;
                        }
                        O::Dec => {
                            let x = *r.add(at);
                            a = if x.is_int() { self.integer(x.as_int() - 1) } else { slow!(self.unary(O::Dec, x)) };
                            *r.add(at) = a;
                        }
                        O::Not => a = Value::bool(!self.truth(a)),
                        O::BitNot => a = slow!(self.unary(O::BitNot, a)),
                        O::Minus => {
                            a = if a.is_int() && a.as_int() != 0 { self.integer(-a.as_int()) } else { slow!(self.unary(O::Minus, a)) };
                        }
                        O::Plus => {
                            if !a.is_number() {
                                let number = slow!(self.to_number(a));
                                a = self.number(number);
                            }
                        }
                        O::Typeof => a = self.type_of(a),
                        O::ToNumeric => {
                            if !a.is_number() {
                                a = slow!(self.to_numeric(a));
                            }
                        }
                        O::ToKey => a = slow!(self.to_key(a)),
                        O::Concat => {
                            let x = *r.add(at);
                            let text = slow!(self.to_string(a));
                            *r.add(at) = slow!(self.join(x, text));
                        }

                        O::Jump => jump_if!(true),
                        O::JumpTrue => jump_if!(a == Value::TRUE || a != Value::FALSE && self.truth(a)),
                        O::JumpFalse => jump_if!(a == Value::FALSE || a != Value::TRUE && !self.truth(a)),
                        O::JumpNullish => jump_if!(a.is_nullish()),
                        O::JumpNotNullish => jump_if!(!a.is_nullish()),
                        O::JumpDefined => jump_if!(a != Value::UNDEF),
                        O::JumpObject => jump_if!(a.is_object()),
                        O::JumpNot => {
                            let want = Value::int(unit!() as i32);
                            jump_if!(*r.add(at) != want)
                        }

                        O::GetField => {
                            let name = constant!();
                            let memo = memo!();
                            a = match self.known(a, memo) {
                                Some(value) => value,
                                None => slow!(self.get_field(a, name, memo)),
                            };
                            keep!();
                        }
                        O::LoadField => {
                            let name = constant!();
                            let memo = memo!();
                            let object = *r.add(at);
                            a = match self.known(object, memo) {
                                Some(value) => value,
                                None => slow!(self.get_field(object, name, memo)),
                            };
                            keep!();
                        }
                        O::SetField => {
                            let name = constant!();
                            let memo = memo!();
                            let object = *r.add(at);
                            if !self.store_known(object, a, memo) {
                                slow!(self.set_field(object, name, a, memo, code.flags & tree::STRICT != 0));
                            }
                        }
                        O::InitField => {
                            let name = constant!();
                            let memo = memo!();
                            let object = *r.add(at);
                            let one = memo.get();
                            // Литерал заводит свойство сам, прототипы его не касаются: поколение не важно.
                            if one.shape == shape_of(object.0) && one.place & (ADDED | OUTSIDE) == ADDED {
                                wr(object.0 + 4, one.holder);
                                wrv(at_place(object.0, one.place), a);
                            } else {
                                self.init_field(object, name, a, memo);
                            }
                        }
                        O::GetElem => {
                            let object = *r.add(at);
                            if a.is_int() && a.as_int() >= 0 && object.is_object() {
                                a = match Vm::element(object.0, a.as_int() as u32) {
                                    Some(value) => value,
                                    None => slow!(self.get(object, a)),
                                };
                            } else {
                                a = slow!(self.get_elem(object, a));
                            }
                            keep!();
                        }
                        O::SetElem => {
                            let (object, key) = (*r.add(at), *r.add(unit!() as usize));
                            slow!(self.set_elem(object, key, a, code.flags & tree::STRICT != 0));
                        }
                        O::InitElem => {
                            let (object, key) = (*r.add(at), *r.add(unit!() as usize));
                            let key = slow!(self.to_key(key));
                            if class_of(object.0) == class::PROXY {
                                slow!(self.define(object, key, crate::Desc::data(a, ALL)));
                            } else {
                                self.put(object, key, a, ALL);
                            }
                        }
                        O::With => {
                            let name = constant!();
                            if at != 0 {
                                a = slow!(self.to_object(a));
                            } else if !slow!(self.with_has(a, name)) {
                                a = Value::UNDEF;
                            }
                        }
                        O::DeleteField | O::DeleteElem => {
                            let (object, key, strict) = if word as u8 == O::DeleteField as u8 {
                                (a, constant!(), at != 0)
                            } else {
                                let strict = unit!() != 0;
                                (*r.add(at), slow!(self.to_key(a)), strict)
                            };
                            let object = slow!(self.to_object(object));
                            let done = slow!(self.delete(object, key));
                            if !done && strict {
                                let name = self.key_text(key);
                                slow!(Err(self.type_error(&format!("Cannot delete property '{name}'"))));
                            }
                            a = Value::bool(done);
                        }
                        O::GetSuper => {
                            let home = self.super_home(*r.sub(1));
                            let key = slow!(self.to_key(a));
                            a = slow!(self.get_as(home, key, *r.add(at)));
                        }
                        O::SetSuper => {
                            let home = self.super_home(*r.sub(1));
                            let key = slow!(self.to_key(*r.add(unit!() as usize)));
                            slow!(self.set_as(home, key, a, *r.add(at)));
                        }
                        O::GetPrivate => a = slow!(self.get_private(*r.add(at), a)),
                        O::SetPrivate => {
                            let key = *r.add(unit!() as usize);
                            slow!(self.set_private(*r.add(at), key, a));
                        }
                        O::InitPrivate => {
                            let key = *r.add(unit!() as usize);
                            let how = unit!();
                            slow!(self.init_private(*r.add(at), key, a, how));
                        }
                        O::HasPrivate => {
                            let object = *r.add(at);
                            if !object.is_object() {
                                slow!(Err(self.type_error("Cannot use 'in' operator to search for a private field in a non-object")));
                            }
                            a = Value::bool(find(shape_of(object.0), a).is_some());
                        }

                        O::NewObject => {
                            let shape = self.plain_shape(at as u32);
                            a = Value(self.new_cell(class::PLAIN, shape));
                        }
                        O::NewArray => {
                            a = self.new_array();
                            if at != 0 {
                                slow!(self.reserve_exactly(a.0, at as u32));
                            }
                        }
                        O::Push => self.push(*r.add(at), a),
                        O::PushHole => {
                            let array = (*r.add(at)).0;
                            set_data(array, 0, data(array, 0) + 1);
                            let size = data(array, 0);
                            slow!(self.reserve(array, size));
                            let elems = rd(array + 12);
                            for hole in rd(elems + 4)..size {
                                wrv(elems + 8 + hole * 4, Value::HOLE);
                            }
                            wr(elems + 4, size);
                        }
                        O::SpreadArray => slow!(self.spread(*r.add(at), a)),
                        O::CopyProps => slow!(self.copy_from(*r.add(at), a, &[])),
                        O::Rest => {
                            let except: Vec<Value> = (0..data(a.0, 0)).filter_map(|index| Vm::element(a.0, index)).collect();
                            let object = self.new_object();
                            slow!(self.copy_from(object, *r.add(at), &except));
                            a = object;
                        }
                        O::SetProto => {
                            if a.is_object() || a == Value::NULL {
                                self.set_proto((*r.add(at)).0, a);
                            }
                        }
                        O::Regex => {
                            let (source, flags) = (constant!(), constant!());
                            a = slow!(self.new_regexp(source, flags));
                        }
                        O::Closure => {
                            let id = constant!().0 >> 1;
                            // Стрелочная функция внутри метода видит его `super`.
                            let home = if self.functions[id as usize].flags & (tree::ARROW | tree::SUPER) == tree::ARROW | tree::SUPER { Value(data((*r.sub(1)).0, 2)) } else { Value::UNDEF };
                            a = self.closure(id, (*frame).scope, home);
                        }
                        O::MethodClosure => {
                            let id = constant!().0 >> 1;
                            a = self.closure(id, (*frame).scope, *r.add(at));
                        }
                        O::Method => {
                            let id = constant!().0 >> 1;
                            let bits = unit!();
                            let function = self.closure(id, (*frame).scope, *r.add(at));
                            self.define_method(*r.add(at), a, function, bits);
                        }
                        O::Class => {
                            let id = constant!().0 >> 1;
                            let (class, proto) = slow!(self.new_class_object(id, a, (*frame).scope));
                            *r.add(at) = class;
                            *r.add(at + 1) = proto;
                        }
                        O::SetFields => {
                            let id = constant!().0 >> 1;
                            let fields = self.closure(id, (*frame).scope, *r.add(at + 1));
                            set_data((*r.add(at)).0, 3, fields.0);
                        }
                        O::InitFields => {
                            let fields = Value(data(a.0, 3));
                            if fields.0 != 0 {
                                slow!(self.call(fields, *r.add(at), &[]));
                            }
                        }
                        O::NameIt => self.name_function(a, *r.add(at), ""),

                        O::Call => {
                            let argc = unit!();
                            if self.enter_easy((*frame).base + at as u32 + 1, argc as u32, 0) {
                                (*frame).pc = pc;
                                entered!();
                            }
                            enter!(at, argc, Value::UNDEF, 0);
                        }
                        O::CallPlain => {
                            let argc = unit!();
                            *r.add(at + 1) = Value::UNDEF;
                            if self.enter_easy((*frame).base + at as u32 + 1, argc as u32, 0) {
                                (*frame).pc = pc;
                                entered!();
                            }
                            enter!(at, argc, Value::UNDEF, 0);
                        }
                        O::New => {
                            let argc = unit!();
                            let target = *r.add(at);
                            enter!(at, argc, target, NEW);
                        }
                        O::Construct => {
                            let argc = unit!();
                            enter!(at, argc, a, NEW);
                        }
                        O::CallArray | O::NewArgs | O::ConstructArray => {
                            let (list, target, flags) = match core::mem::transmute::<u8, O>(word as u8) {
                                O::CallArray => (a, Value::UNDEF, 0),
                                O::NewArgs => (a, *r.add(at), NEW),
                                _ => (*r.add(unit!() as usize), a, NEW),
                            };
                            let argc = data(list.0, 0);
                            if argc as usize > MANY {
                                let args: Vec<Value> = (0..argc).map(|index| Vm::element(list.0, index).unwrap_or(Value::UNDEF)).collect();
                                a = slow!(self.call_new(*r.add(at), *r.add(at + 1), &args, target));
                                continue;
                            }
                            let first = (*frame).base as usize + at + 2;
                            if first + argc as usize + 300 > REGISTERS {
                                slow!(Err(self.overflow()));
                            }
                            for index in 0..argc {
                                self.regs[first + index as usize] = Vm::element(list.0, index).unwrap_or(Value::UNDEF);
                            }
                            enter!(at, argc, target, flags);
                        }
                        O::SuperParent => {
                            a = proto_of(a.0);
                            if !self.is_constructor(a) {
                                slow!(Err(self.type_error("Super constructor is not a constructor")));
                            }
                        }
                        O::Return => {
                            let flags = (*frame).flags;
                            if flags != 0 {
                                if flags & NEW != 0 && !a.is_object() {
                                    a = *r;
                                    self.learn_size(a, (*frame).new_target, *r.sub(1));
                                }
                                if flags & WAITS != 0 {
                                    a = self.settled(a, true);
                                }
                                if flags & RESUMED != 0 {
                                    set_data((*frame).generator.0, 5, state::DONE);
                                    self.paused = FINISHED;
                                }
                            }
                            self.frames.set_len(self.frames.len() - 1);
                            if flags & LAST != 0 {
                                return Ok(a);
                            }
                            let caller = &*frame.sub(1);
                            self.top = caller.base + (*caller.code).about.registers as u32;
                            continue 'frame;
                        }
                        O::Throw => {
                            (*frame).pc = pc;
                            break 'run Thrown(a);
                        }

                        O::Iterate => slow!(self.iterate(a, r.add(at))),
                        O::Next => {
                            let (it, next) = (*r.add(at), *r.add(at + 1));
                            if next.is_int()
                                && let Some(value) = Vm::element(it.0, next.as_int() as u32)
                                && (next.as_int() as u32) < data(it.0, 0)
                            {
                                *r.add(at + 1) = Value::int(next.as_int() + 1);
                                a = value;
                                pc = pc.add(2);
                            } else {
                                match slow!(self.step(it, &mut *r.add(at + 1))) {
                                    Some(value) => {
                                        a = value;
                                        pc = pc.add(2);
                                    }
                                    None => jump_if!(true),
                                }
                            }
                        }
                        O::Close => slow!(self.close(*r.add(at), *r.add(at + 1))),
                        O::CloseQuiet => {
                            (*frame).pc = pc;
                            if self.close(*r.add(at), *r.add(at + 1)) == Err(STOP) {
                                break 'run STOP;
                            }
                        }
                        O::Collect => {
                            let rest = self.new_array();
                            let done = a == Value::TRUE;
                            a = rest;
                            while !done && let Some(item) = slow!(self.step(*r.add(at), &mut *r.add(at + 1))) {
                                self.push(rest, item);
                            }
                        }
                        O::ForIn => {
                            let names = slow!(self.names_in(a));
                            *r.add(at) = names;
                            *r.add(at + 1) = Value::int(0);
                            *r.add(at + 2) = a;
                        }
                        O::ForInNext => {
                            let names = (*r.add(at)).0;
                            loop {
                                let index = (*r.add(at + 1)).as_int() as u32;
                                let Some(name) = Vm::element(names, index) else {
                                    jump_if!(true);
                                    break;
                                };
                                *r.add(at + 1) = Value::int(index as i32 + 1);
                                // Имя могли удалить, пока до него дошла очередь.
                                let object = slow!(self.to_object(*r.add(at + 2)));
                                let key = self.string_key(name);
                                if object.is_class(class::PROXY) || slow!(self.has_property(object, key)) {
                                    a = name;
                                    pc = pc.add(2);
                                    break;
                                }
                            }
                        }

                        O::GeneratorStart => {
                            let callee = *r.sub(1);
                            let mut proto = slow!(self.get_n(callee, N::prototype));
                            if !proto.is_object() {
                                proto = if code.flags & tree::ASYNC != 0 { self.p.async_generator } else { self.p.generator };
                            }
                            let queue = if code.flags & tree::ASYNC != 0 { self.new_array() } else { Value::UNDEF };
                            let generator = self.new_generator(proto, queue);
                            let flags = (*frame).flags;
                            self.suspend(generator, pc, state::START);
                            a = generator;
                            if flags & LAST != 0 {
                                return Ok(a);
                            }
                            let caller = &*frame.sub(1);
                            self.top = caller.base + (*caller.code).about.registers as u32;
                            continue 'frame;
                        }
                        O::Yield | O::YieldRaw => {
                            let how = if word as u8 == O::Yield as u8 { state::YIELD } else { state::RAW };
                            self.suspend((*frame).generator, pc, how);
                            self.paused = YIELDED;
                            return Ok(a);
                        }
                        O::Await => {
                            if (*frame).flags & RESUMED != 0 {
                                self.suspend((*frame).generator, pc, state::AWAIT);
                                self.paused = AWAITS;
                                return Ok(a);
                            }
                            // Первая остановка: вызвавший получает обещание, а функция — место, где её подождут.
                            let promise = self.new_promise();
                            let generator = self.new_generator(self.p.object, promise);
                            let flags = (*frame).flags;
                            self.suspend(generator, pc, state::AWAIT);
                            self.await_then(a, generator);
                            a = promise;
                            if flags & LAST != 0 {
                                return Ok(a);
                            }
                            let caller = &*frame.sub(1);
                            self.top = caller.base + (*caller.code).about.registers as u32;
                            continue 'frame;
                        }
                        O::Delegate => {
                            let received = unit!() as usize;
                            let (value, mode) = (*r.add(received), (*r.add(received + 1)).as_int());
                            match slow!(self.delegate(*r.add(at), &mut *r.add(at + 1), mode, value)) {
                                Some(result) => {
                                    a = result;
                                    pc = pc.add(2);
                                }
                                None => {
                                    a = value;
                                    jump_if!(true);
                                }
                            }
                        }
                        O::DelegateUnpack => {
                            if !a.is_object() {
                                slow!(Err(self.type_error("Iterator result is not an object")));
                            }
                            let done = slow!(self.get_n(a, N::done));
                            a = slow!(self.get_n(a, N::value));
                            jump_if!(self.truth(done));
                        }
                        O::IterateAsync => {
                            let method = if a.is_nullish() { Value::UNDEF } else { slow!(self.get(a, self.sym.async_iterator)) };
                            if method.is_nullish() {
                                // Обычный обход: ждать надо сами значения.
                                slow!(self.iterate(a, r.add(at)));
                                *r.add(at + 2) = Value::TRUE;
                            } else {
                                let it = slow!(self.call(method, a, &[]));
                                *r.add(at) = it;
                                *r.add(at + 1) = slow!(self.get_n(it, N::next));
                                *r.add(at + 2) = Value::UNDEF;
                            }
                        }
                        O::NextCall => {
                            if *r.add(at + 2) == Value::UNDEF {
                                a = slow!(self.call(*r.add(at + 1), *r.add(at), &[]));
                            } else {
                                match slow!(self.step(*r.add(at), &mut *r.add(at + 1))) {
                                    Some(value) => a = value,
                                    None => *r.add(at + 2) = Value::NULL,
                                }
                            }
                        }
                        O::NextUnpack => {
                            let how = *r.add(at + 2);
                            if how == Value::UNDEF {
                                if !a.is_object() {
                                    slow!(Err(self.type_error("Iterator result is not an object")));
                                }
                                let done = slow!(self.get_n(a, N::done));
                                a = slow!(self.get_n(a, N::value));
                                jump_if!(self.truth(done));
                            } else {
                                jump_if!(how == Value::NULL);
                            }
                        }
                        O::CloseCall => {
                            let (it, next) = (*r.add(at), *r.add(at + 1));
                            a = Value::UNDEF;
                            if *r.add(at + 2) == Value::UNDEF {
                                let method = slow!(self.get_n(it, N::ret));
                                if !method.is_nullish() {
                                    a = slow!(self.call(method, it, &[]));
                                }
                            } else {
                                slow!(self.close(it, next));
                            }
                        }

                        O::Arguments => a = self.new_arguments((*frame).extras, *r.sub(1), code.flags & tree::STRICT != 0),
                        O::RestArguments => {
                            a = (*frame).extras;
                            if code.extras != 1 {
                                let rest = self.new_array();
                                for index in at as u32 - 1..data(a.0, 0) {
                                    let item = Vm::element(a.0, index).unwrap_or(Value::UNDEF);
                                    self.push(rest, item);
                                }
                                a = rest;
                            }
                        }
                        O::NewTarget => a = (*frame).new_target,
                        O::Running => a = *r.sub(1),
                        O::Import => {
                            let script = self.functions[data((*r.sub(1)).0, 0) as usize].script as u32;
                            let hook = self.hooks.import;
                            a = slow!(hook(self, script, a));
                        }
                        O::ImportMeta => {
                            let script = self.functions[data((*r.sub(1)).0, 0) as usize].script as u32;
                            a = self.module_meta(script);
                        }
                        O::LoadImport => {
                            let mut windows = (*frame).scope.0;
                            for _ in 0..at {
                                windows = rd(windows + 4);
                            }
                            let one = windows + 8 + unit!() as u32 * 8;
                            a = rdv(rd(one) + 8 + rdv(one + 4).as_int() as u32 * 4);
                            let name = constant!();
                            if a == Value::HOLE {
                                slow!(Err(self.too_early(name)));
                            }
                            keep!();
                        }
                        O::Error => slow!(Err(self.type_error("Internal error: unknown command"))),
                    }
                };
                thrown = Some(error);
            }
        }
    }
    /// Конструктор отработал: сколько свойств он завёл, столько мест и готовить следующим объектам.
    fn learn_size(&mut self, this: Value, new_target: Value, callee: Value) {
        if new_target != callee || !callee.is_class(class::FUNCTION) || !this.is_object() {
            return;
        }
        let info: &mut FuncInfo = &mut self.functions[data(callee.0, 0) as usize];
        if info.inside & 64 == 0 {
            info.inside = rd(shape_of(this.0) + 12).clamp(1, 40) as u8 | 64;
        }
    }
}
