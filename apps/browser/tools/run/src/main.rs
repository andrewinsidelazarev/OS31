//! Исполнить файлы JavaScript на ПК движком браузера: `run [-v] [-m] [-l МБ] файл.js …`.
//! `print` и `console.log` пишут в стандартный вывод; `-v` — сколько ушло времени и памяти; `-m` — модуль; `-g` — убирать мусор на каждом шаге; `-p` — только прочитать, `-n 10` — десять раз; `-P файл` — где ушло время.
use js::{Call, Res, Vm, value::Value};
use std::time::Instant;

mod memory;
mod profile;

#[global_allocator]
static MEMORY: memory::Counter = memory::Counter;

fn print(vm: &mut Vm, call: &Call) -> Res<Value> {
    let mut parts = Vec::new();
    for value in call.args() {
        parts.push(vm.string_of(*value).unwrap_or_else(|_| vm.about(*value)));
    }
    println!("{}", parts.join(" "));
    Ok(Value::UNDEF)
}
fn collect(vm: &mut Vm, _: &Call) -> Res<Value> {
    vm.collect()?;
    Ok(Value::UNDEF)
}
thread_local! {
    /// Прочитанные модули: путь и номер.
    static FILES: std::cell::RefCell<Vec<(String, u32)>> = const { std::cell::RefCell::new(Vec::new()) };
}
/// Прочитать модуль и всех его соседей с диска.
fn graph(vm: &mut Vm, path: &str) -> Res<u32> {
    if let Some(id) = FILES.with(|files| files.borrow().iter().find(|one| one.0 == path).map(|one| one.1)) {
        return Ok(id);
    }
    let text = std::fs::read(path).map_err(|error| vm.type_error(&format!("{path}: {error}")))?;
    let id = vm.load_module(text, path)?;
    FILES.with(|files| files.borrow_mut().push((path.into(), id)));
    for at in 0..vm.modules[id as usize].wants.len() {
        let next = beside(path, &vm.modules[id as usize].wants[at].name);
        let module = graph(vm, &next)?;
        vm.modules[id as usize].wants[at].module = module;
    }
    Ok(id)
}
fn beside(path: &str, name: &str) -> String {
    let folder = path.replace('\\', "/");
    let folder = folder.rsplit_once('/').map_or("", |parts| parts.0).to_string();
    format!("{folder}/{}", name.trim_start_matches("./"))
}
fn import(vm: &mut Vm, script: u32, name: Value) -> Res<Value> {
    let name = vm.string_of(name)?;
    let path = beside(&vm.scripts[script as usize].script.url.clone(), &name);
    let promise = vm.new_promise();
    match graph(vm, &path) {
        Ok(root) => vm.finish_import(root, promise),
        Err(thrown) => vm.reject(promise, thrown.0),
    }
    Ok(promise)
}
fn main() {
    // На плате стек маленький, а на ПК без оптимизации кадры большие: берём отдельный поток с запасом.
    let thread = std::thread::Builder::new().stack_size(64 << 20).spawn(work);
    let code = thread.expect("thread").join().unwrap_or(101);
    std::process::exit(code);
}
fn work() -> i32 {
    let bottom = 0usize;
    run(core::hint::black_box(&bottom) as *const usize as usize)
}
#[inline(never)]
fn run(bottom: usize) -> i32 {
    let (mut verbose, mut module, mut parse_only, mut limit, mut files) = (false, false, false, 64, Vec::new());
    let (mut sample, mut times): (Option<String>, u32) = (None, 1);
    let mut eager = 0;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-v" => verbose = true,
            "-m" => module = true,
            "-p" => parse_only = true,
            "-g" => eager = 1,
            "-P" => sample = args.next(),
            "-n" => times = args.next().and_then(|text| text.parse().ok()).unwrap_or(1),
            "-l" => limit = args.next().and_then(|text| text.parse().ok()).unwrap_or(64),
            _ => files.push(arg),
        }
    }
    let start = Instant::now();
    let mut vm = Vm::new(limit << 20, 40 << 20);
    vm.eager = eager;
    vm.set_stack(bottom, 40 << 20);
    if eager > 0 {
        let _ = vm.collect();
    }
    vm.hooks.now = || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |time| time.as_secs_f64() * 1000.0);
    vm.hooks.rejection = |vm, promise, lost| {
        if lost {
            let reason = Value(js::value::data(promise.0, 1));
            let text = vm.describe(js::Thrown(reason));
            eprintln!("Unhandled rejection: {text}");
        }
    };
    vm.hooks.import = import;
    let console = vm.new_object();
    let log = vm.native("log", 1, print);
    for name in ["log", "info", "warn", "error", "debug"] {
        vm.put_text(console, name, log);
    }
    let global = vm.global;
    vm.put_text(global, "console", console);
    vm.put_text(global, "print", log);
    let gc = vm.native("gc", 0, collect);
    vm.put_text(global, "gc", gc);
    if verbose {
        println!("engine: {:?}, heap {} KB", start.elapsed(), vm.heap.used() >> 10);
    }
    let profile = sample.as_ref().map(|_| profile::Profile::start());
    for file in files {
        let text = match std::fs::read(&file) {
            Ok(text) => text,
            Err(error) => {
                eprintln!("{file}: {error}");
                return 2;
            }
        };
        let start = Instant::now();
        for _ in 1..times {
            let _ = vm.load(text.clone(), &file);
        }
        if module {
            let promise = vm.new_promise();
            vm.temps.push(promise);
            match graph(&mut vm, &file) {
                Ok(root) => vm.finish_import(root, promise),
                Err(thrown) => vm.reject(promise, thrown.0),
            }
            if let Err(thrown) = vm.run_jobs() {
                println!("{}", vm.describe(thrown));
                return 1;
            }
            match vm.answer_of(promise) {
                Some((true, _)) => {}
                Some((false, reason)) => {
                    println!("{}", vm.describe(js::Thrown(reason)));
                    return 1;
                }
                None => {
                    println!("the module is still waiting");
                    return 1;
                }
            }
            continue;
        }
        let loaded = vm.load(text, &file);
        if verbose {
            println!("{file}: read in {:?}, heap {} KB, code {} KB, functions {}, {}", start.elapsed(), vm.heap.used() >> 10, vm.code_bytes >> 10, vm.functions.len(), memory::report());
        }
        let result = loaded.and_then(|id| {
            if parse_only {
                return Ok(());
            }
            let function = vm.closure(id, Value(0), Value::UNDEF);
            vm.call(function, Value::UNDEF, &[])?;
            vm.run_jobs()
        });
        if let Err(thrown) = result {
            println!("{}", vm.describe(thrown));
            return 1;
        }
        if verbose {
            println!("{file}: done in {:?}, heap {} KB, code {} KB, functions {}, {}", start.elapsed(), vm.heap.used() >> 10, vm.code_bytes >> 10, vm.functions.len(), memory::report());
        }
    }
    if let (Some(profile), Some(path)) = (profile, sample) {
        profile.save(&path);
    }
    0
}
