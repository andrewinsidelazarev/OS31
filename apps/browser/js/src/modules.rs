//! Модули: файлы, которые берут друг у друга переменные через `import` и `export`.
//!
//! Обычный скрипт складывает свои имена в общую кучу страницы. У модуля имена свои, а чужие он называет в начале:
//! `import {sum} from "./math.js"`. Взятое имя — не копия, а окно в чужую переменную: изменит её хозяин — увидит и тот, кто взял.
//!
//! Поэтому все переменные верхнего уровня модуля живут не в регистрах, а в ячейке памяти — «комнате» модуля. Рядом вторая ячейка —
//! «окна»: про каждое взятое имя там два слова, адрес чужой комнаты и номер места в ней. Путь модуля такой:
//!   1. `load_module` читает текст, переводит его в команды и готовит обе ячейки. Окна ещё пусты.
//!   2. Браузер по списку `wants` скачивает соседей и называет их номера.
//!   3. `link_module` проходит по всем соседям, заполняет окна и заводит объявленные функции: они нужны раньше первой команды,
//!      потому что модули могут брать имена друг у друга по кругу.
//!   4. `run_module` исполняет сначала соседей, потом сам модуль. Кто-то из них может ждать (`await` на верхнем уровне), поэтому
//!      ответ — обещание. Пока один сосед ждёт, следующие по списку стоят: стандарт разрешил бы им начать, но на итог это не влияет.
use super::*;
use crate::{strings::N, tree::VarKind, value::*};

/// Что модуль сказал о себе в `import` и `export`. Имени нет (`undefined`) — речь о модуле целиком: `import * as all`, `export *`.
#[derive(Default)]
pub struct Links {
    /// Адреса соседей так, как они написаны в тексте.
    pub wants: Vec<Box<str>>,
    /// Взято: у какого соседа, какое имя, как оно зовётся здесь.
    pub imports: Vec<(u32, Value, Value)>,
    /// Отдано: под каким именем, какая переменная.
    pub exports: Vec<(Value, Value)>,
    /// Передано дальше: у какого соседа, какое имя, под каким именем.
    pub again: Vec<(u32, Value, Value)>,
}
/// Сосед, которого просит модуль.
pub struct Want {
    pub name: Box<str>,
    /// Номер файла у браузера.
    pub file: u32,
    /// Номер модуля; `NOBODY` — ещё не пришёл.
    pub module: u32,
}
pub const NOBODY: u32 = u32::MAX;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    Loaded,
    Linked,
    Running,
    /// Остановился на `await`.
    Waits,
    Done,
    Failed,
}
pub struct Module {
    pub script: u32,
    pub wants: Vec<Want>,
    pub state: State,
    links: Links,
    /// Функции: заводит объявленные функции; исполняет текст.
    hoist: u32,
    body: u32,
    env: u32,
    /// Комната и окна — ячейки кучи.
    room: Value,
    windows: Value,
    /// Комната на одно место, где лежит объект `import * as …`; 0 — такого ещё не просили.
    whole: Value,
    /// Ошибка или обещание, смотря по `state`.
    answer: Value,
    meta: Value,
}
impl Module {
    pub fn each_value(&self, run: &mut dyn FnMut(Value)) {
        [self.room, self.windows, self.whole, self.answer, self.meta].into_iter().filter(|value| value.0 != 0).for_each(&mut *run);
        for (_, a, b) in self.links.imports.iter().chain(&self.links.again) {
            run(*a);
            run(*b);
        }
        for (a, b) in &self.links.exports {
            run(*a);
            run(*b);
        }
    }
}
/// Где живёт отданное имя: комната и место в ней.
type Place = (Value, u32);

impl Vm {
    /// Прочитать модуль. Ответ — его номер.
    pub fn load_module(&mut self, text: impl Into<packed::Store>, url: &str) -> Res<u32> {
        let (script, function, meta, links) = self.read(text.into(), url, true)?;
        let mut windows: Vec<(Value, u16, VarKind)> = links.imports.iter().enumerate().map(|(at, one)| (one.2, at as u16, VarKind::Import)).collect();
        order::sort_by_key(&mut windows, |entry| entry.0.0);
        self.envs.push(code::Env { parent: code::NO_ENV, names: windows });
        let vars = function.tree.vars(function.scope);
        if vars.len() > 0xFFFF || links.imports.len() > 0x7FFF {
            return Err(self.syntax_error("The module has too many variables"));
        }
        let mut names: Vec<(Value, u16, VarKind)> = vars.iter().enumerate().map(|(at, var)| (var.name, at as u16, var.kind)).collect();
        order::sort_by_key(&mut names, |entry| entry.0.0);
        let env = self.envs.len() as u32;
        self.envs.push(code::Env { parent: env - 1, names });
        let windows = self.new_scope(Value(0), links.imports.len() as u32 * 2);
        let room = self.new_scope(windows, vars.len() as u32);
        for (at, var) in vars.iter().enumerate() {
            if !var.kind.guarded() {
                wrv(room.0 + 8 + at as u32 * 4, Value::UNDEF);
            }
        }
        // Одно и то же дерево переводим дважды: только объявленные функции и всё остальное.
        let own = OWN | (self.own_metas.len() as u32 - 1);
        let mut parts = [0; 2];
        for (part, flags) in [tree::MODULE | tree::STRICT, meta.flags].into_iter().enumerate() {
            let source = self.scripts[script as usize].script.clone();
            self.places = part == 1;
            let done = compile::compile(self, source, script, tree::Meta { flags, ..meta }, env, &function, None);
            self.places = false;
            let mut draft = match done {
                Ok((draft, _)) => draft,
                Err(why) => return Err(self.syntax_error(&why)),
            };
            if part == 1 {
                self.scripts[script as usize].places = core::mem::take(&mut draft.places);
            }
            // До исполнения может пройти сколько угодно времени, а второй раз главную функцию не перевести.
            draft.about.keep = true;
            self.functions.push(FuncInfo::new(script, own, flags, env));
            parts[part] = self.functions.len() as u32 - 1;
            self.set_code(parts[part], draft.pack());
        }
        let wants = links.wants.iter().map(|name| Want { name: name.clone(), file: 0, module: NOBODY }).collect();
        self.modules.push(Module { script, wants, state: State::Loaded, links, hoist: parts[0], body: parts[1], env, room, windows, whole: Value(0), answer: Value::UNDEF, meta: Value(0) });
        Ok(self.modules.len() as u32 - 1)
    }
    /// Область в куче на `count` мест: во всех «ещё не объявлено».
    fn new_scope(&mut self, parent: Value, count: u32) -> Value {
        let scope = self.heap.take(8 + count * 4);
        wr(scope, kind::SCOPE as u32 | count << 16);
        wrv(scope + 4, parent);
        (0..count).for_each(|index| wrv(scope + 8 + index * 4, Value::HOLE));
        Value(scope)
    }
    /// Модуль и все, кто ему нужен; сосед всегда стоит раньше того, кто его просит.
    fn with_neighbours(&self, root: u32) -> Vec<u32> {
        let (mut list, mut seen, mut way) = (Vec::new(), alloc::vec![false; self.modules.len()], alloc::vec![(root, 0)]);
        seen[root as usize] = true;
        while let Some((module, next)) = way.last_mut() {
            match self.modules[*module as usize].wants.get(*next) {
                Some(want) => {
                    *next += 1;
                    if want.module != NOBODY && !core::mem::replace(&mut seen[want.module as usize], true) {
                        way.push((want.module, 0));
                    }
                }
                None => {
                    list.push(*module);
                    way.pop();
                }
            }
        }
        list
    }
    /// Место переменной в комнате модуля.
    fn place_of(&self, module: u32, local: Value) -> Option<Place> {
        let module = &self.modules[module as usize];
        let names = &self.envs[module.env as usize].names;
        let at = names.binary_search_by_key(&local.0, |entry| entry.0.0).ok()?;
        Some((module.room, names[at].1 as u32))
    }
    /// Где на самом деле живёт имя, которое отдаёт модуль: он мог взять его у соседа, а тот — у своего. `None` — такого имени нет
    /// или `export *` дал два разных.
    fn find_export(&mut self, module: u32, name: Value, seen: &mut Vec<(u32, Value)>) -> Option<Place> {
        if module == NOBODY || seen.contains(&(module, name)) {
            return None;
        }
        seen.push((module, name));
        let one = &self.modules[module as usize];
        if let Some((_, local)) = one.links.exports.iter().find(|export| export.0 == name) {
            let local = *local;
            if let Some(place) = self.place_of(module, local) {
                return Some(place);
            }
            let (want, name, _) = *one.links.imports.iter().find(|import| import.2 == local)?;
            return self.find_import(one.wants[want as usize].module, name, seen);
        }
        if let Some((want, name, _)) = one.links.again.iter().find(|again| again.2 == name) {
            return self.find_import(one.wants[*want as usize].module, *name, seen);
        }
        if name == self.n(N::default) {
            return None; // `export *` имени default не передаёт
        }
        let stars: Vec<u32> = one.links.again.iter().filter(|again| again.2 == Value::UNDEF).map(|again| one.wants[again.0 as usize].module).collect();
        let mut found = None;
        for star in stars {
            if let Some(place) = self.find_export(star, name, seen) {
                if found.is_some_and(|other| other != place) {
                    return None;
                }
                found = Some(place);
            }
        }
        found
    }
    fn find_import(&mut self, module: u32, name: Value, seen: &mut Vec<(u32, Value)>) -> Option<Place> {
        if name != Value::UNDEF {
            return self.find_export(module, name, seen);
        }
        if module == NOBODY {
            return None;
        }
        self.namespace(module);
        Some((self.modules[module as usize].whole, 0))
    }
    fn export_names(&self, module: u32, names: &mut Vec<Value>, seen: &mut Vec<u32>) {
        if module == NOBODY || seen.contains(&module) {
            return;
        }
        let first = seen.is_empty();
        seen.push(module);
        let one = &self.modules[module as usize];
        let default = self.n(N::default);
        names.extend(one.links.exports.iter().map(|export| export.0).chain(one.links.again.iter().map(|again| again.2)).filter(|name| *name != Value::UNDEF && (first || *name != default)));
        for again in one.links.again.iter().filter(|again| again.2 == Value::UNDEF) {
            self.export_names(one.wants[again.0 as usize].module, names, seen);
        }
    }
    /// Объект со всеми отданными именами: его дают `import * as all` и `import()`.
    pub fn namespace(&mut self, module: u32) -> Value {
        let whole = self.modules[module as usize].whole;
        if whole.0 != 0 {
            return rdv(whole.0 + 8);
        }
        let object = self.new_object_with(Value::NULL);
        let whole = self.new_scope(Value(0), 1);
        wrv(whole.0 + 8, object);
        // Комнату запоминаем сразу: соседи по кругу могут попросить этот же объект.
        self.modules[module as usize].whole = whole;
        let mut names = Vec::new();
        self.export_names(module, &mut names, &mut Vec::new());
        let mut names: Vec<(String, Value)> = names.into_iter().map(|name| (self.key_text(name), name)).collect();
        order::sort_by(&mut names, |a, b| a.0 < b.0);
        names.dedup_by(|a, b| a.1 == b.1);
        for (_, name) in names {
            let Some((room, at)) = self.find_export(module, name, &mut Vec::new()) else { continue };
            // Значение каждый раз читается из комнаты: переменная могла измениться.
            let window = self.new_scope(Value(0), 3);
            wrv(window.0 + 8, room);
            wrv(window.0 + 12, Value::int(at as i32));
            wrv(window.0 + 16, name);
            let get = self.with_data("get", 0, look, window);
            let _ = self.define(object, name, Desc { get: Some(get), flags: objects::E, named: objects::ALL, ..Desc::default() });
        }
        self.tag(object, "Module");
        object
    }
    /// Открыть окна модуля и всех его соседей. Ошибка — кто-то просит имя, которого сосед не отдаёт.
    pub fn link_module(&mut self, root: u32) -> Res<()> {
        let fresh: Vec<u32> = self.with_neighbours(root).into_iter().filter(|module| self.modules[*module as usize].state == State::Loaded).collect();
        for module in &fresh {
            for at in 0..self.modules[*module as usize].links.imports.len() {
                let one = &self.modules[*module as usize];
                let (want, name, _) = one.links.imports[at];
                let (windows, from) = (one.windows.0, one.wants[want as usize].module);
                let Some((room, place)) = self.find_import(from, name, &mut Vec::new()) else {
                    return Err(self.no_export(*module, want, name));
                };
                wrv(windows + 8 + at as u32 * 8, room);
                wrv(windows + 12 + at as u32 * 8, Value::int(place as i32));
            }
            for at in 0..self.modules[*module as usize].links.again.len() {
                let one = &self.modules[*module as usize];
                let (want, name, under) = one.links.again[at];
                let from = one.wants[want as usize].module;
                if under != Value::UNDEF && self.find_import(from, name, &mut Vec::new()).is_none() {
                    return Err(self.no_export(*module, want, name));
                }
            }
            for at in 0..self.modules[*module as usize].links.exports.len() {
                let local = self.modules[*module as usize].links.exports[at].1;
                if self.place_of(*module, local).is_none() && !self.modules[*module as usize].links.imports.iter().any(|import| import.2 == local) {
                    let text = self.key_text(local);
                    return Err(self.syntax_error(&alloc::format!("Export '{text}' is not defined in module")));
                }
            }
        }
        for module in fresh {
            let one = &mut self.modules[module as usize];
            one.state = State::Linked;
            let (hoist, room) = (one.hoist, one.room);
            let function = self.closure(hoist, room, Value::UNDEF);
            self.call(function, Value::UNDEF, &[])?;
            self.forget_code(hoist);
        }
        Ok(())
    }
    fn no_export(&mut self, module: u32, want: u32, name: Value) -> Thrown {
        let one = &self.modules[module as usize];
        let from = one.wants[want as usize].name.clone();
        let name = if name == Value::UNDEF { "*".into() } else { self.key_text(name) };
        self.syntax_error(&alloc::format!("The requested module '{from}' does not provide an export named '{name}'"))
    }
    fn forget_code(&mut self, function: u32) {
        if let Some(code) = self.functions[function as usize].code.take() {
            self.code_bytes -= code.bytes();
        }
    }
    /// Исполнить модуль, а перед ним — соседей, которых ещё не исполняли. Ответ — обещание.
    pub fn run_module(&mut self, root: u32) -> Value {
        let promise = self.new_promise();
        let mut plan = alloc::vec![promise, Value::int(2)];
        plan.extend(self.with_neighbours(root).into_iter().map(|module| Value::int(module as i32)));
        let plan = self.array_of(&plan);
        self.go_on(plan);
        promise
    }
    /// Довести до конца `import()`: связать, исполнить и отдать обещанию объект со всеми именами модуля.
    pub fn finish_import(&mut self, root: u32, promise: Value) {
        if let Err(thrown) = self.link_module(root) {
            return self.reject(promise, thrown.0);
        }
        let done = self.run_module(root);
        let pair = self.array_of(&[promise, Value::int(root as i32)]);
        let (good, bad) = (self.with_data("", 0, imported, pair), self.with_data("", 1, refused, pair));
        self.when(done, good, bad);
    }
    /// План — массив: обещание, до кого дошли, номера модулей.
    fn go_on(&mut self, plan: Value) {
        let promise = item(plan, 0);
        loop {
            let at = item(plan, 1).as_int() as u32;
            if at >= data(plan.0, 0) {
                return self.resolve(promise, Value::UNDEF);
            }
            let number = item(plan, at).as_int() as usize;
            let one = &self.modules[number];
            match one.state {
                State::Failed => {
                    let error = one.answer;
                    return self.reject(promise, error);
                }
                State::Waits => {
                    let (answer, good, bad) = (one.answer, self.with_data("", 1, waited, plan), self.with_data("", 1, broke, plan));
                    return self.when(answer, good, bad);
                }
                State::Linked => {
                    let (body, room, script) = (one.body, one.room, one.script);
                    self.modules[number].state = State::Running;
                    let function = self.closure(body, room, Value::UNDEF);
                    let waits = self.functions[body as usize].flags & tree::ASYNC != 0;
                    let (state, answer) = match self.call(function, Value::UNDEF, &[]) {
                        Ok(answer) if waits => (State::Waits, answer),
                        Ok(_) => (State::Done, Value::UNDEF),
                        Err(thrown) if thrown == STOP => {
                            let error = self.type_error("The program was stopped");
                            (State::Failed, error.0)
                        }
                        Err(thrown) => (State::Failed, thrown.0),
                    };
                    let one = &mut self.modules[number];
                    (one.state, one.answer) = (state, answer);
                    if !waits {
                        // Текст исполняется один раз: его перевод больше не нужен.
                        self.forget_code(body);
                        self.scripts[script as usize].places = Vec::new();
                    }
                }
                State::Loaded | State::Running | State::Done => self.store_element(plan.0, 1, Value::int(at as i32 + 1)),
            }
        }
    }
    /// Объект `import.meta`: у модуля он один.
    pub fn module_meta(&mut self, script: u32) -> Value {
        let at = self.modules.iter().position(|module| module.script == script);
        if let Some(at) = at && self.modules[at].meta.0 != 0 {
            return self.modules[at].meta;
        }
        let url = self.scripts[script as usize].script.url.clone();
        let url = self.text(&url);
        let meta = self.new_object_with(Value::NULL);
        self.put_text(meta, "url", url);
        if let Some(at) = at {
            self.modules[at].meta = meta;
        }
        meta
    }
}
fn item(array: Value, index: u32) -> Value {
    Vm::element(array.0, index).unwrap_or(Value::UNDEF)
}
/// Прочитать переменную чужой комнаты через окно.
fn look(vm: &mut Vm, call: &Call) -> Res<Value> {
    let window = call.data().0;
    let value = rdv(rd(window + 8) + 8 + rdv(window + 12).as_int() as u32 * 4);
    if value == Value::HOLE { Err(vm.too_early(rdv(window + 16))) } else { Ok(value) }
}
fn imported(vm: &mut Vm, call: &Call) -> Res<Value> {
    let object = vm.namespace(item(call.data(), 1).as_int() as u32);
    vm.resolve(item(call.data(), 0), object);
    Ok(Value::UNDEF)
}
fn refused(vm: &mut Vm, call: &Call) -> Res<Value> {
    vm.reject(item(call.data(), 0), call.at(0));
    Ok(Value::UNDEF)
}
fn waited(vm: &mut Vm, call: &Call) -> Res<Value> {
    settle(vm, call.data(), State::Done, Value::UNDEF);
    Ok(Value::UNDEF)
}
fn broke(vm: &mut Vm, call: &Call) -> Res<Value> {
    settle(vm, call.data(), State::Failed, call.at(0));
    Ok(Value::UNDEF)
}
fn settle(vm: &mut Vm, plan: Value, state: State, answer: Value) {
    let number = item(plan, item(plan, 1).as_int() as u32).as_int() as usize;
    let one = &mut vm.modules[number];
    if one.state == State::Waits {
        (one.state, one.answer) = (state, answer);
    }
    vm.go_on(plan);
}
