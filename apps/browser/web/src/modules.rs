//! Модули страницы: кто кого просит, что уже пришло и когда пора исполнять.
//!
//! Модуль приходит одним файлом, но исполнить его нельзя, пока не пришли все, чьи имена он берёт, — и те, чьи имена берут они.
//! Каждый файл скачивается один раз, сколько бы модулей его ни просили. Как модули связаны внутри движка — см. `js::modules`.
use alloc::{string::String, vec::Vec};
use js::{Res, Vm, modules::NOBODY, value::Value};

use crate::{
    bind::{window::report, world},
    charset::{Charset, decode},
    net::{Answer, Purpose, Request},
    url::Url,
    world::World,
};

#[derive(Default)]
pub struct Modules {
    files: Vec<File>,
    /// `import()`, которые ждут своих файлов: номер файла и обещание.
    wishes: Vec<(u32, Value)>,
    map: Map,
}
struct File {
    url: String,
    state: State,
}
#[derive(Clone, Copy)]
enum State {
    Waits,
    /// Прочитан; номер модуля в движке.
    Ready(u32),
    /// Пришёл, но прочитать его не вышло: вот ошибка.
    Broken(Value),
    /// Не пришёл.
    Lost,
}
/// Можно ли уже исполнять модуль.
#[derive(Clone, Copy)]
enum Look {
    Waits,
    Ready(u32),
    Broken(Value),
    Lost,
}
/// `<script type="importmap">`: какой адрес стоит за коротким именем. Адреса нет — имя запрещено.
#[derive(Default)]
struct Map {
    all: Vec<(String, Option<Url>)>,
    /// То же, но только для модулей, чей адрес начинается так.
    parts: Vec<(String, Vec<(String, Option<Url>)>)>,
}
impl Modules {
    pub fn each_value(&self, run: &mut dyn FnMut(Value)) {
        self.wishes.iter().for_each(|wish| run(wish.1));
        for file in &self.files {
            if let State::Broken(error) = file.state {
                run(error);
            }
        }
    }
}
impl Map {
    fn find(list: &[(String, Option<Url>)], name: &str) -> Option<Option<Url>> {
        if let Some(one) = list.iter().find(|one| one.0 == name) {
            return Some(one.1.clone());
        }
        // Имя с косой чертой в конце — целая папка; из подходящих берут самое длинное.
        let (folder, url) = list.iter().filter(|one| one.0.ends_with('/') && name.starts_with(&*one.0)).max_by_key(|one| one.0.len())?;
        Some(url.as_ref().and_then(|url| Url::parse(&name[folder.len()..], Some(url))))
    }
}
/// Адрес, который написан целиком или начинается с `/`, `./`, `../`. Всё остальное — короткое имя.
fn plain_url(name: &str, base: &Url) -> Option<Url> {
    let near = ["/", "./", "../"].iter().any(|start| name.starts_with(start));
    Url::parse(name, near.then_some(base))
}
fn resolve(world: &World, name: &str, base: &Url) -> Option<Url> {
    let url = plain_url(name, base);
    let name = url.as_ref().map_or(String::from(name), Url::text);
    let (map, from) = (&world.modules.map, base.text());
    let mut parts: Vec<_> = map.parts.iter().filter(|part| part.0 == from || part.0.ends_with('/') && from.starts_with(&*part.0)).collect();
    js::order::sort_by(&mut parts, |one, other| one.0.len() > other.0.len());
    parts.into_iter().map(|part| &part.1).chain([&map.all]).find_map(|list| Map::find(list, &name)).unwrap_or(url)
}
/// Прочитать карту имён.
pub fn read_map(vm: &mut Vm, text: &str) -> Res<()> {
    let base = world(vm).base();
    let text = vm.text(text);
    let all = js::std::json::parse_text(vm, text)?;
    vm.temps.push(all);
    let (names, parts) = (vm.get_text(all, "imports")?, vm.get_text(all, "scopes")?);
    let names = read_names(vm, names, &base)?;
    let mut list = Vec::new();
    if parts.is_object() {
        for key in vm.own_keys(parts)? {
            let one = vm.get(parts, key)?;
            if let Some(url) = Url::parse(&vm.key_text(key), Some(&base)) {
                list.push((url.text(), read_names(vm, one, &base)?));
            }
        }
    }
    vm.temps.pop();
    // Карт может быть несколько: сказанное раньше важнее.
    let map = &mut world(vm).modules.map;
    map.all.extend(names);
    map.parts.extend(list);
    Ok(())
}
fn read_names(vm: &mut Vm, from: Value, base: &Url) -> Res<Vec<(String, Option<Url>)>> {
    let mut list = Vec::new();
    if from.is_object() {
        for key in vm.own_keys(from)? {
            let value = vm.get(from, key)?;
            let url = if value.is_string() { plain_url(&vm.string_of(value)?, base) } else { None };
            let name = vm.key_text(key);
            list.push((plain_url(&name, base).map_or(name, |url| url.text()), url));
        }
    }
    Ok(list)
}
/// Номер файла с таким адресом; если его ещё не просили — попросить.
pub fn file(world: &mut World, url: Url) -> u32 {
    let text = url.text();
    let files = &mut world.modules.files;
    if let Some(at) = files.iter().position(|file| file.url == text) {
        return at as u32;
    }
    files.push(File { url: text, state: State::Waits });
    let number = files.len() as u32 - 1;
    let mut request = Request::new(url, Purpose::Module(number));
    // Модуль с чужого сайта можно читать, только если тот сайт разрешил.
    let own = world.url.origin();
    request.cookies = request.url.origin() == own;
    request.origin = Some(own);
    world.send(request);
    number
}
/// Модуль, текст которого стоит прямо в странице. Адреса у него нет, поэтому и найти его больше никто не сможет.
pub fn inline(vm: &mut Vm, text: String) -> u32 {
    let base = world(vm).base();
    let state = read(vm, text.into_bytes(), 0, &base);
    let files = &mut world(vm).modules.files;
    files.push(File { url: String::new(), state });
    files.len() as u32 - 1
}
/// Прочитать текст и попросить всех, кто ему нужен.
fn read(vm: &mut Vm, text: Vec<u8>, kept: u64, base: &Url) -> State {
    let module = match vm.load_module(text, &base.text()) {
        Ok(module) => module,
        Err(thrown) => return State::Broken(thrown.0),
    };
    if let Some(info) = vm.scripts.last_mut() {
        info.kept = kept;
    }
    for at in 0..vm.modules[module as usize].wants.len() {
        let name = vm.modules[module as usize].wants[at].name.clone();
        match resolve(world(vm), &name, base) {
            Some(url) => vm.modules[module as usize].wants[at].file = file(world(vm), url),
            None => return State::Broken(no_such(vm, &name).0),
        }
    }
    State::Ready(module)
}
fn no_such(vm: &mut Vm, name: &str) -> js::Thrown {
    vm.type_error(&alloc::format!("Failed to resolve module specifier \"{name}\". Relative references must start with either \"/\", \"./\", or \"../\"."))
}
/// Файл пришёл.
pub fn arrived(vm: &mut Vm, number: u32, url: &Url, answer: Answer) {
    let good = (200..300).contains(&answer.status);
    let kind = answer.header("content-type").unwrap_or("").to_ascii_lowercase();
    let state = if !good {
        world(vm).say("error", alloc::format!("Failed to load module {}: {}", url.text(), answer.status));
        State::Lost
    } else if kind.contains("json") {
        // Данные — тоже модуль: он отдаёт их целиком.
        let mut text = b"export default ".to_vec();
        text.extend(&answer.body);
        read(vm, text, 0, url)
    } else {
        // Модули всегда в UTF-8. На диске лежит точно такой же текст, если его не пришлось править.
        let (text, kept) = if core::str::from_utf8(&answer.body).is_ok() { (answer.body, answer.kept) } else { (decode(&answer.body, Charset::Utf8).into_owned().into_bytes(), 0) };
        read(vm, text, kept, url)
    };
    world(vm).modules.files[number as usize].state = state;
    settle(vm);
}
/// Кому теперь есть всё, что нужно.
fn settle(vm: &mut Vm) {
    let world = world(vm);
    for at in 0..world.scripts.len() {
        if let Some(root) = world.scripts[at].module && !world.scripts[at].gathered {
            world.scripts[at].gathered = !matches!(look(vm, root), Look::Waits);
        }
    }
}
fn look(vm: &mut Vm, root: u32) -> Look {
    let files = &world(vm).modules.files;
    let (mut way, mut seen) = (alloc::vec![root], alloc::vec![false; files.len()]);
    let (mut waits, mut broken) = (false, None);
    seen[root as usize] = true;
    while let Some(number) = way.pop() {
        match files[number as usize].state {
            State::Waits => waits = true,
            // Не пришёл хоть один — остальных ждать незачем.
            State::Lost => return Look::Lost,
            State::Broken(error) => broken = broken.or(Some(error)),
            State::Ready(module) => {
                for want in &mut vm.modules[module as usize].wants {
                    if want.module == NOBODY && let State::Ready(module) = files[want.file as usize].state {
                        want.module = module;
                    }
                    if !core::mem::replace(&mut seen[want.file as usize], true) {
                        way.push(want.file);
                    }
                }
            }
        }
    }
    match (broken, files[root as usize].state) {
        _ if waits => Look::Waits,
        (Some(error), _) => Look::Broken(error),
        (None, State::Ready(module)) => Look::Ready(module),
        _ => Look::Lost,
    }
}
/// Собран ли модуль с этим номером файла: можно исполнять или уже ясно, что не выйдет.
pub fn gathered(vm: &mut Vm, root: u32) -> bool {
    !matches!(look(vm, root), Look::Waits)
}
/// Исполнить модуль из `<script>`. Ответ `false` — файл не пришёл, и элемент получит событие `error`.
pub fn run(vm: &mut Vm, root: u32) -> bool {
    match look(vm, root) {
        Look::Ready(module) => {
            if let Err(thrown) = vm.link_module(module) {
                report(vm, thrown);
                return true;
            }
            let done = vm.run_module(module);
            match vm.answer_of(done) {
                Some((false, error)) => {
                    forgive(vm, done);
                    report(vm, js::Thrown(error));
                }
                Some(_) => {}
                None => {
                    let bad = vm.with_data("", 1, |vm, call| {
                        report(vm, js::Thrown(call.at(0)));
                        Ok(Value::UNDEF)
                    }, Value::UNDEF);
                    vm.when(done, Value::UNDEF, bad);
                }
            }
            true
        }
        Look::Broken(error) => {
            report(vm, js::Thrown(error));
            true
        }
        _ => false,
    }
}
/// Ошибку модуля показываем сами: второй раз, как забытое обещание, она не нужна.
fn forgive(vm: &mut Vm, promise: Value) {
    world(vm).lost.retain(|one| *one != promise);
}
/// `import("./file.js")`: ответ — обещание.
pub fn import(vm: &mut Vm, script: u32, name: Value) -> Res<Value> {
    let promise = vm.new_promise();
    vm.temps.push(promise);
    let name = match vm.string_of(name) {
        Ok(name) => name,
        Err(thrown) => {
            vm.reject(promise, thrown.0);
            return Ok(promise);
        }
    };
    let from = Url::parse(&vm.scripts[script as usize].script.url, None);
    let world = world(vm);
    // У скрипта, который стоит в странице, адрес — сама страница, а короткие адреса считаются от `<base>`.
    let base = from.filter(|url| url.text() != world.url.text()).unwrap_or_else(|| world.base());
    match resolve(world, &name, &base) {
        Some(url) => {
            let root = file(world, url);
            world.modules.wishes.push((root, promise));
        }
        None => {
            let error = no_such(vm, &name);
            vm.reject(promise, error.0);
        }
    }
    Ok(promise)
}
/// Исполнить один `import()`, которому всё пришло. `false` — таких нет.
pub fn wish(vm: &mut Vm) -> bool {
    for at in 0..world(vm).modules.wishes.len() {
        let (root, promise) = world(vm).modules.wishes[at];
        let found = look(vm, root);
        if matches!(found, Look::Waits) {
            continue;
        }
        world(vm).modules.wishes.remove(at);
        vm.temps.push(promise);
        match found {
            Look::Ready(module) => vm.finish_import(module, promise),
            Look::Broken(error) => vm.reject(promise, error),
            _ => {
                let url = world(vm).modules.files[root as usize].url.clone();
                let error = vm.type_error(&alloc::format!("Failed to fetch dynamically imported module: {url}"));
                vm.reject(promise, error.0);
            }
        }
        return true;
    }
    false
}
