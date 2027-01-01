//! JavaScript браузера.
//!
//! Путь программы: `lex.rs` читает слова, `parse.rs` строит дерево, `compile.rs` переводит его в команды, `vm.rs` их исполняет.
//! Данные живут в куче `heap.rs`: строки (`strings.rs`), объекты (`objects.rs`); мусор убирает `gc.rs`. В папке `std` — то, что язык
//! даёт программам готовым: массивы, строки, регулярные выражения, обещания.
#![no_std]
// Имена в `N` названы так же, как обычные переменные: спутать их нельзя, у них разный вид.
#![allow(bindings_with_variant_name)]
extern crate alloc;
#[cfg(test)]
extern crate std as rust_std;

pub mod access;
pub mod code;
pub mod compile;
pub mod convert;
pub mod float;
pub mod gc;
pub mod heap;
mod letters;
pub mod lex;
pub mod modules;
pub mod objects;
pub mod order;
pub mod packed;
pub mod parse;
pub mod regex;
pub mod std;
pub mod strings;
pub mod tree;
pub mod value;
pub mod vm;

use alloc::{boxed::Box, collections::{BTreeMap, VecDeque}, rc::Rc, string::String, vec::Vec};
use heap::Heap;
use objects::Moves;
use strings::{Atoms, NAMES};
use value::*;

/// Брошенное исключение. `Value::HOLE` — программу останавливают совсем: `catch` такое не ловит.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Thrown(pub Value);
pub type Res<T> = core::result::Result<T, Thrown>;
pub const STOP: Thrown = Thrown(Value::HOLE);
/// Меньше этого осталось у программы — пора отдать то, без чего можно обойтись.
pub const TIGHT: usize = 2 << 20;
/// Последний запас: ниже страницу закрывают, пока программа ещё жива и может сказать об этом человеку. Он невелик, потому что ОС в нужде
/// даёт взаймы ещё 512 КБ сверх доли программы.
pub const LAST: usize = 256 << 10;
/// Функция браузера, которая знает, сколько памяти ещё можно взять (`Hooks::room`), — её адрес. Она одна на всю программу: строке,
/// которая растёт, неоткуда узнать, чья она.
static ROOM: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
pub fn set_room(room: fn() -> usize) {
    ROOM.store(room as usize, core::sync::atomic::Ordering::Relaxed);
}
/// Сколько памяти ещё можно взять.
pub fn room() -> usize {
    match ROOM.load(core::sync::atomic::Ordering::Relaxed) {
        0 => usize::MAX,
        // SAFETY: кроме нуля, туда кладут только адрес такой функции.
        at => unsafe { core::mem::transmute::<usize, fn() -> usize>(at)() },
    }
}

/// Описание свойства для `defineProperty`: чего не назвали — остаётся как было.
#[derive(Clone, Copy, Default)]
pub struct Desc {
    pub value: Option<Value>,
    pub get: Option<Value>,
    pub set: Option<Value>,
    pub flags: u32,
    /// Какие признаки названы.
    pub named: u32,
}
impl Desc {
    pub fn data(value: Value, flags: u32) -> Desc {
        Desc { value: Some(value), flags, named: objects::ALL, ..Desc::default() }
    }
}

/// Вызов встроенной функции: `this` и параметры лежат в регистрах.
#[derive(Clone, Copy)]
pub struct Call {
    pub this: Value,
    /// Функция, которую позвали с `new`; обычный вызов — undefined.
    pub new_target: Value,
    pub callee: Value,
    args: *const Value,
    pub argc: u32,
}
impl Call {
    /// Параметр номер `index`; которого не дали — undefined.
    #[inline(always)]
    pub fn at(&self, index: usize) -> Value {
        // SAFETY: регистры не переезжают, а новые вызовы кладут своё выше этих параметров.
        if index < self.argc as usize { unsafe { *self.args.add(index) } } else { Value::UNDEF }
    }
    pub fn args(&self) -> &'static [Value] {
        // SAFETY: см. at.
        unsafe { core::slice::from_raw_parts(self.args, self.argc as usize) }
    }
    pub fn is_new(&self) -> bool {
        self.new_target != Value::UNDEF
    }
    /// То, что функция несёт с собой: у функций, созданных самим движком.
    pub fn data(&self) -> Value {
        Value(data(self.callee.0, 1))
    }
}
pub type Native = fn(&mut Vm, &Call) -> Res<Value>;
#[derive(Clone, Copy)]
pub struct NativeInfo {
    pub run: Native,
    pub name: &'static str,
    pub length: u8,
    /// Можно звать с `new`.
    pub constructor: bool,
}

pub struct FuncInfo {
    pub code: Option<code::Packed>,
    pub env: u32,
    /// Номер описания у скрипта, а с признаком `OWN` — в `Vm::own_metas`.
    pub meta: u32,
    pub flags: u32,
    /// Где записано, какие номера получили вложенные функции: см. `Vm::births`.
    pub born: u32,
    pub script: u16,
    /// Сколько свойств заводить сразу внутри объекта, который создаёт этот конструктор.
    pub inside: u8,
    /// Сколько уборок мусора подряд её никто не звал.
    pub idle: u8,
}
pub const OWN: u32 = 1 << 31;
impl FuncInfo {
    /// Ещё не переводили.
    pub const NEW: u32 = u32::MAX;
    /// Переводили, вложенных функций и областей у неё нет.
    pub const NONE: u32 = u32::MAX - 1;
    pub fn new(script: u32, meta: u32, flags: u32, env: u32) -> FuncInfo {
        FuncInfo { code: None, env, meta, flags, born: FuncInfo::NEW, script: script as u16, inside: 4, idle: 0 }
    }
}
/// Список, который только растёт. Обычный список, вырастая, переезжает на новое место вдвое больше прежнего, и половина стоит
/// пустой; этот прирастает кусками.
pub struct Chunks<T> {
    parts: Vec<Vec<T>>,
}
/// Сколько штук в куске: такая степень двойки, при которой кусок почти без остатка заполняет страницы памяти по 4 КБ, — выдают её
/// только страницами. Ищем от 128 штук и до 40 КБ.
const fn chunk(size: usize) -> usize {
    let (mut best, mut least, mut count) = (128, usize::MAX, 128);
    while count == 128 || count * size <= 40 << 10 {
        let whole = (count * size).next_multiple_of(4096);
        let lost = (whole - count * size) * 1000 / whole;
        if lost + 15 < least {
            (best, least) = (count, lost);
        }
        count *= 2;
    }
    best
}
impl<T> Chunks<T> {
    const COUNT: usize = chunk(if size_of::<T>() == 0 { 1 } else { size_of::<T>() });
    pub const fn new() -> Chunks<T> {
        Chunks { parts: Vec::new() }
    }
    pub fn len(&self) -> usize {
        self.parts.last().map_or(0, |last| (self.parts.len() - 1) * Self::COUNT + last.len())
    }
    pub fn is_empty(&self) -> bool {
        self.parts.is_empty()
    }
    pub fn push(&mut self, item: T) {
        if self.parts.last().is_none_or(|last| last.len() == Self::COUNT) {
            self.parts.push(Vec::with_capacity(Self::COUNT));
        }
        if let Some(last) = self.parts.last_mut() {
            last.push(item);
        }
    }
    /// Укоротить список без новых выделений, вернув память целых кусков.
    pub fn truncate(&mut self, len: usize) {
        if len >= self.len() {
            return;
        }
        self.parts.truncate(len.div_ceil(Self::COUNT));
        if let Some(last) = self.parts.last_mut() {
            last.truncate((len - 1) % Self::COUNT + 1);
        }
    }
    pub fn iter(&self) -> impl Iterator<Item = &T> {
        self.parts.iter().flatten()
    }
    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut T> {
        self.parts.iter_mut().flatten()
    }
    pub fn get(&self, at: usize) -> Option<&T> {
        self.parts.get(at / Self::COUNT)?.get(at % Self::COUNT)
    }
}
impl<T> Default for Chunks<T> {
    fn default() -> Chunks<T> {
        Chunks::new()
    }
}
impl<T> core::ops::Index<usize> for Chunks<T> {
    type Output = T;
    #[inline(always)]
    fn index(&self, at: usize) -> &T {
        &self.parts[at / Self::COUNT][at % Self::COUNT]
    }
}
impl<T> core::ops::IndexMut<usize> for Chunks<T> {
    #[inline(always)]
    fn index_mut(&mut self, at: usize) -> &mut T {
        &mut self.parts[at / Self::COUNT][at % Self::COUNT]
    }
}
/// Сколько команд исполнила каждая функция и сколько раз встретилась каждая команда. Только для отчётов: сборка с признаком `tally`.
#[cfg(feature = "tally")]
#[derive(Default)]
pub struct Tally {
    pub functions: Vec<u32>,
    pub ops: Vec<u32>,
    /// Пары: какая команда за какой.
    pub pairs: Vec<u32>,
    pub last: u8,
    /// Прочие события по названиям.
    pub events: alloc::collections::BTreeMap<alloc::string::String, u32>,
}
#[cfg(feature = "tally")]
impl Tally {
    pub fn event(&mut self, name: impl Into<alloc::string::String>) {
        *self.events.entry(name.into()).or_default() += 1;
    }
    pub fn count(&mut self, function: u32, op: u8) {
        for (list, at) in [(&mut self.functions, function as usize), (&mut self.ops, op as usize)] {
            if list.len() <= at {
                list.resize(at + 1000, 0);
            }
            list[at] += 1;
        }
        self.pairs.resize(65536, 0);
        self.pairs[(self.last as usize) << 8 | op as usize] += 1;
        self.last = op;
    }
}
pub struct ScriptInfo {
    pub script: Rc<parse::Script>,
    pub module: bool,
    /// Сколько строк кончилось до каждого куска текста по 4 КБ. По ним, прочитав один кусок, находят номер строки для сообщения об ошибке.
    pub lines: Vec<u32>,
    /// После которой уборки мусора его прочитали.
    pub born: u32,
    /// Вызовы главной функции и их места в тексте. Её саму второй раз не перевести, поэтому они хранятся.
    pub places: Vec<(u32, u32, u32)>,
    /// Номер, под которым точно такой же текст лежит на диске; 0 — его там нет.
    pub kept: u64,
}

macro_rules! values {
    ($(#[$about:meta])* $name:ident: $($field:ident)*) => {
        $(#[$about])*
        #[derive(Clone, Copy)]
        #[repr(C)]
        pub struct $name { $(pub $field: Value,)* }
        impl Default for $name {
            fn default() -> $name { $name { $($field: Value::NULL,)* } }
        }
        impl $name {
            pub fn all(&self) -> &[Value] {
                // SAFETY: в структуре только Value, они лежат подряд.
                unsafe { core::slice::from_raw_parts(self as *const $name as *const Value, size_of::<$name>() / size_of::<Value>()) }
            }
        }
    };
}
values! {
    /// Прототипы и другие объекты языка, которые нужны самому движку.
    Protos: object function array string number boolean symbol bigint error type_error range_error syntax_error reference_error eval_error uri_error
        aggregate_error iterator async_iterator array_iterator string_iterator map_iterator set_iterator regexp_iterator iterator_helper
        generator async_generator
        generator_function async_function async_generator_function promise regexp date map set weakmap weakset weakref finalization buffer view typed
        int8 uint8 clamped int16 uint16 int32 uint32 float32 float64 bigint64 biguint64
        promise_constructor promise_then array_values array_next has_instance regexp_exec array_constructor
}
values! {
    /// Символы, которыми язык договорился с программами.
    Symbols: iterator async_iterator has_instance to_primitive to_string_tag species is_concat_spreadable unscopables match_ match_all replace search
        split
}

/// Объекты браузера, часть свойств которых вычисляется, и участие браузера в уборке мусора.
#[derive(Clone, Copy)]
pub struct Hooks {
    pub get: fn(&mut Vm, u32, Value) -> Option<Value>,
    pub set: fn(&mut Vm, u32, Value, Value) -> Res<bool>,
    pub delete: fn(&mut Vm, u32, Value) -> bool,
    pub keys: fn(&mut Vm, u32, &mut Vec<Value>),
    /// Пометить всё, что держит браузер.
    pub trace: fn(&mut Vm),
    /// Пометка дошла до конца; может быть, у помеченных есть соседи по дереву страницы? `true` — нашлись новые.
    pub mates: fn(&mut Vm) -> bool,
    /// Обещание отклонено, а слушать это некому (`true`) — или кто-то всё-таки нашёлся (`false`).
    pub rejection: fn(&mut Vm, Value, bool),
    /// Программа работает долго. `false` — пора остановить.
    pub poll: fn(&mut Vm) -> bool,
    /// Сколько ещё байтов система даст программе.
    pub room: fn() -> usize,
    /// Память кончилась совсем: освободить всё, что потом можно получить заново.
    pub save: fn(&mut Vm),
    pub import: fn(&mut Vm, u32, Value) -> Res<Value>,
    /// Глобального имени нет ни у скриптов, ни у `window`. По стандарту так зовут и элементы страницы: по их `id`.
    pub named: fn(&mut Vm, Value) -> Option<Value>,
    /// Миллисекунды с 1970 года; минуты от UTC до местного времени в этот момент.
    pub now: fn() -> f64,
    pub zone: fn(f64) -> i32,
}
impl Default for Hooks {
    fn default() -> Hooks {
        Hooks {
            get: |_, _, _| None,
            set: |_, _, _, _| Ok(false),
            delete: |_, _, _| false,
            keys: |_, _, _| {},
            trace: |_| {},
            mates: |_| false,
            rejection: |_, _, _| {},
            poll: |_| true,
            room: || usize::MAX >> 1,
            save: |_| {},
            import: |vm, _, _| Err(vm.type_error("Dynamic import is not supported")),
            named: |_, _| None,
            now: || 0.0,
            zone: |_| 0,
        }
    }
}
/// Дело, которое ждёт конца текущего скрипта: продолжение обещания.
#[derive(Clone, Copy)]
pub struct Job {
    pub run: fn(&mut Vm, [Value; 4]) -> Res<()>,
    pub with: [Value; 4],
}
/// `let`, `const` и `class` верхнего уровня: они видны всем скриптам страницы, но свойствами `window` не становятся.
pub struct Lexical {
    pub name: Value,
    pub value: Value,
    pub fixed: bool,
}

pub struct Vm {
    pub heap: Heap,
    pub atoms: Atoms,
    pub moves: Moves,
    pub names: Vec<Value>,
    pub empty: Value,
    pub letters: [Value; 128],
    pub p: Protos,
    pub sym: Symbols,
    pub array_shape: u32,
    pub function_shape: u32,
    /// Формы пустых `{}` по числу мест внутри, см. `plain_shape`. После уборки мусора ищутся заново.
    pub plain: [u32; 16],
    /// Растёт, когда меняется чей-то прототип: память о прошлых поисках свойств после этого не годится.
    pub epoch: u32,
    /// Значения в руках встроенных функций, которых не видно на стеке процессора: те, что лежат в `Vec`.
    pub temps: Vec<Value>,
    pub hooks: Hooks,
    pub global: Value,
    pub lexicals: Vec<Lexical>,
    pub functions: Chunks<FuncInfo>,
    /// Описания функций, которых нет среди описаний скрипта, и где кончается их текст: главные функции и конструкторы.
    pub own_metas: Vec<(tree::Meta, u32)>,
    /// Номер первой вложенной функции и первой области: их заводит перевод, и повторный перевод берёт те же.
    pub births: Vec<(u32, u32)>,
    places_seen: Vec<(u32, Vec<(u32, u32, u32)>)>,
    /// После какой уборки мусора выбрасывали старые переводы.
    rested: u32,
    rested_at: f64,
    pub scripts: Vec<ScriptInfo>,
    pub modules: Vec<modules::Module>,
    #[cfg(feature = "tally")]
    pub tally: Tally,
    /// Куски сжатых текстов, развёрнутые недавно.
    pub shelf: packed::Shelf,
    /// Память кончилась, и программу страницы оборвали: дальше такой странице нельзя верить.
    pub over: bool, // ставит `crowded`, `collect` и перевод функций; снять нельзя
    pub envs: Chunks<code::Env>,
    pub natives: Vec<NativeInfo>,
    /// Номера функций, которые движок создаёт на ходу.
    pub made: Vec<(usize, u32)>,
    pub jobs: VecDeque<Job>,
    pub code_bytes: usize,
    /// Сейчас функцию переводят ради мест в тексте, см. `places_of`.
    places: bool,
    /// Язык, когда программа его не назвала.
    pub language: String,
    /// Символы из `Symbol.for`.
    pub registry: Vec<(Value, Value)>,
    /// Последнее состояние генератора Math.random.
    pub seed: u64,
    /// Программы поиска и их номера по тексту и признакам выражения.
    pub regexes: Vec<Rc<regex::Program>>,
    pub regex_ids: BTreeMap<(u32, u32), u32>,
    pub regex_stack: Vec<regex::Entry>,
    pub weakrefs: Vec<u32>,
    /// Массивы, которые сейчас превращаются в строку: среди них может встретиться он сам.
    pub joining: Vec<u32>,
    regs: Vec<Value>,
    frames: Vec<vm::Frame>,
    top: u32,
    /// Почему остановился генератор, см. vm.rs.
    paused: u8,
    /// Уборка — когда взято больше этого.
    quota: usize,
    /// Убирать мусор каждые столько байтов, а при единице — при каждой возможности: так на ПК ищут забытые ссылки. 0 — как обычно.
    pub eager: usize,
    bottom: usize,
    /// Ниже этого адреса стек процессора занимать нельзя.
    pub stack_end: usize,
    ticks: u32,
    pub host: *mut core::ffi::c_void,
}

impl Vm {
    /// `limit` — сколько памяти можно занять данным программ, `stack` — сколько стека процессора есть у движка.
    /// Откуда начинается стек и сколько его можно занять. Всё, что хранит значения JavaScript, должно лежать ниже `bottom`.
    pub fn set_stack(&mut self, bottom: usize, size: usize) {
        self.bottom = bottom;
        self.stack_end = bottom - size;
    }
    pub fn new(limit: usize, stack: usize) -> Box<Vm> {
        let here = gc::here();
        let mut vm = Box::new(Vm {
            heap: Heap::new(limit),
            atoms: Atoms::default(),
            moves: Moves::default(),
            names: Vec::new(),
            empty: Value::UNDEF,
            letters: [Value::UNDEF; 128],
            p: Protos::default(),
            sym: Symbols::default(),
            array_shape: 0,
            function_shape: 0,
            plain: [0; 16],
            epoch: 1,
            temps: Vec::new(),
            hooks: Hooks::default(),
            global: Value::UNDEF,
            lexicals: Vec::new(),
            functions: Chunks::new(),
            own_metas: Vec::new(),
            births: Vec::new(),
            places_seen: Vec::new(),
            rested: 0,
            rested_at: 0.0,
            scripts: Vec::new(),
            modules: Vec::new(),
            #[cfg(feature = "tally")]
            tally: Tally::default(),
            shelf: packed::Shelf::default(),
            over: false,
            envs: Chunks::new(),
            natives: Vec::new(),
            made: Vec::new(),
            jobs: VecDeque::new(),
            code_bytes: 0,
            places: false,
            language: "en-US".into(),
            registry: Vec::new(),
            seed: 0x9E37_79B9_7F4A_7C15,
            regexes: Vec::new(),
            regex_ids: BTreeMap::new(),
            regex_stack: Vec::new(),
            weakrefs: Vec::new(),
            joining: Vec::new(),
            regs: alloc::vec![Value::UNDEF; vm::REGISTERS],
            frames: Vec::with_capacity(vm::DEEPEST),
            top: 0,
            paused: 0,
            quota: 1 << 20,
            eager: 0,
            bottom: here,
            stack_end: here - stack,
            ticks: 0,
            host: core::ptr::null_mut(),
        });
        // Пустая строка и буквы нужны раньше имён.
        vm.empty = vm.atom_of(strings::Chars::Narrow(b""));
        for code in 0..128u8 {
            vm.letters[code as usize] = vm.atom_of(strings::Chars::Narrow(&[code]));
        }
        vm.names = NAMES.iter().map(|text| vm.name(text)).collect();
        std::setup(&mut vm);
        vm
    }
    /// Что известно о функции из текста скрипта.
    pub fn meta(&self, id: u32) -> tree::Meta {
        let info = &self.functions[id as usize];
        if info.meta & OWN != 0 { self.own_metas[(info.meta & !OWN) as usize].0 } else { self.scripts[info.script as usize].script.at(info.meta as usize) }
    }
    /// Где кончается её текст: у конструктора это конец всего класса.
    pub fn text_end(&self, id: u32) -> u32 {
        let info = &self.functions[id as usize];
        if info.meta & OWN != 0 { self.own_metas[(info.meta & !OWN) as usize].1 } else { self.meta(id).end }
    }
    /// Прочитать текст скрипта или модуля. Ответ — номер скрипта, дерево главной функции, её описание и связи с другими модулями.
    fn read(&mut self, store: packed::Store, url: &str, module: bool) -> Res<(u32, parse::Function, tree::Meta, modules::Links)> {
        let mut script = parse::Script::default();
        script.url = url.into();
        let text = store.part(&mut self.shelf, 0, store.len());
        self.places = true;
        let lines = packed::lines(&text);
        let read = parse::Parser::program(self, &script, &text, module);
        self.places = false;
        let (function, meta, links) = match read {
            Ok((function, meta, metas, free, links)) => {
                script.learn(&metas);
                script.free = free;
                script.free.shrink_to_fit();
                (function, meta, links)
            }
            Err(fail) => {
                let (line, column) = lex::line_of(&text, fail.at);
                return Err(self.syntax_error(&alloc::format!("{} ({url}:{line}:{column})", fail.why)));
            }
        };
        drop(text);
        script.text = store;
        let id = self.scripts.len() as u32;
        self.scripts.push(ScriptInfo { script: Rc::new(script), module, lines, born: self.heap.collections, places: Vec::new(), kept: 0 });
        self.own_metas.push((meta, meta.end));
        Ok((id, function, meta, links))
    }
    /// Прочитать скрипт. Ответ — номер его главной функции. Модули читает `load_module`.
    pub fn load(&mut self, text: impl Into<packed::Store>, url: &str) -> Res<u32> {
        let (id, function, meta, _) = self.read(text.into(), url, false)?;
        let script = self.scripts[id as usize].script.clone();
        let own = OWN | (self.own_metas.len() as u32 - 1);
        self.places = true;
        let done = compile::compile(self, script, id, meta, code::NO_ENV, &function, None);
        self.places = false;
        match done {
            Ok((mut draft, _)) => {
                self.scripts[id as usize].places = core::mem::take(&mut draft.places);
                self.functions.push(FuncInfo::new(id, own, meta.flags, code::NO_ENV));
                let main = self.functions.len() as u32 - 1;
                self.set_code(main, draft.pack());
                Ok(main)
            }
            Err(why) => Err(self.syntax_error(&why)),
        }
    }
    /// Прочитать и исполнить. Дела обещаний остаются в очереди: их запускает `run_jobs`.
    pub fn eval(&mut self, text: &str, url: &str) -> Res<Value> {
        self.run_text(text.as_bytes().to_vec(), url)
    }
    /// То же с текстом, который уже лежит там, где будет жить: копия не нужна.
    pub fn run_text(&mut self, text: impl Into<packed::Store>, url: &str) -> Res<Value> {
        let id = self.load(text, url)?;
        let function = self.closure(id, Value(0), Value::UNDEF);
        self.call(function, Value::UNDEF, &[])
    }
    /// Исполнить всё, что ждёт в очереди. Ошибки дел уходят в ответ по одной.
    pub fn run_jobs(&mut self) -> Res<()> {
        while let Some(job) = self.jobs.pop_front() {
            let mark = self.temps.len();
            self.temps.extend(job.with);
            let result = (job.run)(self, job.with);
            self.temps.truncate(mark);
            result?;
        }
        Ok(())
    }
    /// Текст ошибки для журнала.
    pub fn describe(&mut self, thrown: Thrown) -> String {
        if thrown == STOP {
            return "The program was stopped".into();
        }
        let value = thrown.0;
        if value.is_class(class::ERROR) {
            let stack = self.get_n(value, strings::N::stack).unwrap_or(Value::UNDEF);
            if stack.is_string() {
                return self.chars(stack).text();
            }
        }
        match self.to_string(value) {
            Ok(text) => self.chars(text).text(),
            Err(_) => "An exception without a description".into(),
        }
    }
}
