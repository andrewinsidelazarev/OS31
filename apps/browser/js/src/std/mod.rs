//! То, что язык даёт программам готовым.
//!
//! Каждый файл описывает свои функции таблицей: имя, сколько параметров, функция на Rust. `setup` превращает таблицы в объекты.
use crate::{Call, Native, NativeInfo, Res, Symbols, Vm, objects::*, strings::N, value::*};

pub mod array;
pub mod bigint;
pub mod compose;
pub mod date;
pub mod error;
pub mod function;
pub mod intl;
pub mod iter;
pub mod json;
pub mod map;
pub mod number;
pub mod object;
pub mod promise;
pub mod proxy;
pub mod regexp;
pub mod string;
pub mod symbol;
pub mod typed;
pub mod uri;

/// Имя, число параметров, функция. Имя `get x` — свойство с функцией get, `@@iterator` — символ языка.
pub type Table = [(&'static str, u8, Native)];

impl Vm {
    pub fn native_id(&mut self, name: &'static str, length: u8, run: Native, constructor: bool) -> u32 {
        self.natives.push(NativeInfo { run, name, length, constructor });
        self.natives.len() as u32 - 1
    }
    pub fn native(&mut self, name: &'static str, length: u8, run: Native) -> Value {
        let id = self.native_id(name, length, run, false);
        self.new_native(id, Value::UNDEF)
    }
    /// Функция, созданная движком на ходу: `with` она получает через `call.data()`. Номер в списке у одинаковых общий.
    pub fn with_data(&mut self, name: &'static str, length: u8, run: Native, with: Value) -> Value {
        let id = match self.made.iter().find(|entry| entry.0 == run as usize) {
            Some((_, id)) => *id,
            None => {
                let id = self.native_id(name, length, run, false);
                self.made.push((run as usize, id));
                id
            }
        };
        self.new_native(id, with)
    }
    /// Имя из таблицы — ключом.
    fn table_key(&mut self, name: &str) -> Value {
        let Some(symbol) = name.strip_prefix("@@") else { return self.name(name) };
        let s = &self.sym;
        match symbol {
            "iterator" => s.iterator,
            "asyncIterator" => s.async_iterator,
            "hasInstance" => s.has_instance,
            "toPrimitive" => s.to_primitive,
            "toStringTag" => s.to_string_tag,
            "species" => s.species,
            "match" => s.match_,
            "matchAll" => s.match_all,
            "replace" => s.replace,
            "search" => s.search,
            _ => s.split,
        }
    }
    pub fn table(&mut self, object: Value, table: &Table) {
        for (name, length, run) in table {
            let (kind, plain) = match name.split_once(' ') {
                Some((kind @ ("get" | "set"), plain)) => (kind, plain),
                _ => ("", *name),
            };
            let key = self.table_key(plain);
            let function = self.native(name, *length, *run);
            if kind.is_empty() {
                let flags = if plain == "@@toPrimitive" || plain == "@@hasInstance" { C } else { HIDDEN };
                self.put(object, key, function, flags);
                continue;
            }
            let had = self.own(object.0, key).filter(|own| own.flags & ACC != 0).map(|own| own.value);
            let (mut get, mut set) = had.map_or((Value::UNDEF, Value::UNDEF), |pair| (rdv(pair.0 + 4), rdv(pair.0 + 8)));
            if kind == "get" { get = function } else { set = function }
            let pair = self.new_pair(get, set);
            self.put(object, key, pair, C | ACC);
        }
    }
    pub fn hidden(&mut self, object: Value, name: &str, value: Value) {
        let key = self.table_key(name);
        self.put(object, key, value, HIDDEN);
    }
    pub fn fixed(&mut self, object: Value, name: &str, value: Value) {
        let key = self.table_key(name);
        self.put(object, key, value, 0);
    }
    pub fn tag(&mut self, object: Value, text: &str) {
        let text = self.name(text);
        self.put(object, self.sym.to_string_tag, text, C);
    }
    /// Новый прототип: у него своя форма, она меняется на месте.
    pub fn new_proto(&mut self, up: Value) -> Value {
        let object = self.new_object_with(up);
        self.make_unique(object.0);
        object
    }
    /// Конструктор и его прототип.
    pub fn class(&mut self, name: &'static str, length: u8, run: Native, proto: Value, own: &Table, fixed: &Table) -> Value {
        let id = self.native_id(name, length, run, true);
        let class = self.new_native(id, Value::UNDEF);
        self.wake(class.0);
        self.make_unique(class.0);
        self.put(class, self.n(N::prototype), proto, 0);
        self.put(proto, self.n(N::constructor), class, HIDDEN);
        self.table(proto, own);
        self.table(class, fixed);
        self.hidden(self.global, name, class);
        class
    }
    pub fn need_new(&mut self, call: &Call, name: &str) -> Res<()> {
        if call.is_new() { Ok(()) } else { Err(self.type_error(&alloc::format!("Class constructor {name} cannot be invoked without 'new'"))) }
    }
    pub fn need_function(&mut self, value: Value) -> Res<Value> {
        if self.is_callable(value) {
            return Ok(value);
        }
        let what = self.about(value);
        Err(self.type_error(&alloc::format!("{what} is not a function")))
    }
    /// `this` нужного вида.
    pub fn need(&mut self, value: Value, class: u8, name: &str) -> Res<u32> {
        if value.is_class(class) {
            return Ok(value.0);
        }
        let what = self.about(value);
        Err(self.type_error(&alloc::format!("Method {name} called on incompatible receiver {what}")))
    }
}
pub fn returns_this(_: &mut Vm, call: &Call) -> Res<Value> {
    Ok(call.this)
}

pub fn setup(vm: &mut Vm) {
    // Прототип функций сам — функция, и нужен он раньше всех: с него начинается любая другая.
    vm.p.object = Value(0);
    let shape = vm.root_shape(Value::NULL, 0, 0);
    vm.p.object = Value(vm.new_cell(class::PLAIN, shape));
    vm.make_unique(vm.p.object.0);
    let nothing = vm.native_id("", 0, |_, _| Ok(Value::UNDEF), false);
    vm.p.function = vm.p.object;
    vm.p.function = vm.new_native(nothing, Value::UNDEF);
    vm.wake(vm.p.function.0);
    vm.make_unique(vm.p.function.0);
    vm.function_shape = vm.root_shape(vm.p.function, 2, 0);
    let array_shape = vm.root_shape(vm.p.object, 1, 0);
    vm.p.array = Value(vm.new_cell(class::ARRAY, array_shape));
    vm.make_unique(vm.p.array.0);
    vm.array_shape = vm.root_shape(vm.p.array, 1, 0);
    vm.global = vm.new_object();
    vm.make_unique(vm.global.0);
    let global = vm.global;
    vm.hidden(global, "globalThis", global);
    vm.fixed(global, "undefined", Value::UNDEF);

    let mut symbols = [Value::UNDEF; size_of::<Symbols>() / 4];
    for (at, name) in ["iterator", "asyncIterator", "hasInstance", "toPrimitive", "toStringTag", "species", "isConcatSpreadable", "unscopables", "match", "matchAll", "replace", "search", "split"]
        .into_iter()
        .enumerate()
    {
        let about = vm.name(&alloc::format!("Symbol.{name}"));
        symbols[at] = vm.new_symbol(about, 0);
    }
    // SAFETY: в Symbols только Value, и ровно столько.
    vm.sym = unsafe { core::mem::transmute::<[Value; size_of::<Symbols>() / 4], Symbols>(symbols) };

    error::setup(vm);
    symbol::setup(vm, &symbols);
    iter::setup(vm);
    object::setup(vm);
    function::setup(vm);
    array::setup(vm);
    string::setup(vm);
    number::setup(vm);
    bigint::setup(vm);
    map::setup(vm);
    regexp::setup(vm);
    promise::setup(vm);
    json::setup(vm);
    date::setup(vm);
    typed::setup(vm);
    proxy::setup(vm);
    intl::setup(vm);
    uri::setup(vm);
}
