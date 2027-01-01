//! Перевод дерева функции в команды.
//!
//! Главное правило: значение каждого выражения оказывается в накопителе `A`. Временные регистры берутся и возвращаются по порядку, как
//! стопка: внутри выражения — следующий свободный, после него — всё возвращено.
use crate::{FuncInfo, OWN, Res, Vm, code::*, objects::*, parse::Function, strings::N, tree::*, value::Value};
use alloc::{format, rc::Rc, string::String, vec::Vec};

type Label = usize;
#[derive(Clone, Copy, PartialEq)]
enum Loc {
    Reg(u8),
    Slot(u16),
    /// Имя верхнего уровня скрипта: свойство глобального объекта или общая для скриптов `let`.
    Global,
}
struct CVar {
    name: Value,
    kind: VarKind,
    loc: Loc,
    /// Объявление уже выполнено: проверять не надо.
    ready: bool,
}
struct CScope {
    vars: Vec<CVar>,
    /// Есть ли у области своя ячейка в куче.
    heap: bool,
}
enum Jumpable {
    Loop { labels: Vec<Value>, stop: Label, next: Option<Label>, scopes: usize },
    /// Обход, который надо закрыть, если уходят раньше конца.
    Iterator { register: u8, wait: bool },
    Finally { kind: u8, value: u8, start: Label, exits: Vec<Exit>, scopes: usize },
}
#[derive(Clone, Copy, PartialEq)]
enum Exit {
    Return,
    Break(Value),
    Continue(Value),
}
/// Куда положить значение из `A`.
#[derive(Clone, Copy, PartialEq)]
enum Into {
    Assign,
    Declare(VarKind),
}

struct Gen<'a> {
    vm: &'a mut Vm,
    tree: &'a Tree,
    code: Draft,
    /// Номера функций и областей от первого перевода этой же функции: второй обязан взять те же.
    again: Option<(u32, u32)>,
    first: (u32, u32),
    born: (u32, u32),
    script: Rc<crate::parse::Script>,
    script_id: u32,
    meta: Meta,
    env: u32,
    scopes: Vec<CScope>,
    heap_scopes: usize,
    free: u32,
    /// Внутри скольких команд `with` мы сейчас, считая и те, что в функциях снаружи.
    withs: usize,
    labels: Vec<u32>,
    patches: Vec<(usize, Label)>,
    jumps: Vec<Jumpable>,
    chains: Vec<Label>,
    /// Регистр для ответа скрипта: значение последней команды-выражения.
    result: Option<u8>,
    /// Имена, приставленные к следующему циклу.
    pending: Vec<Value>,
    known: Vec<(Value, u16)>,
    error: Option<String>,
}
/// Переменных в регистрах — не больше: остальные регистры нужны выражениям.
const LOCALS: u32 = 170;

/// Перевести функцию. `env` — области видимости, внутри которых она создана.
pub fn compile(vm: &mut Vm, script: Rc<crate::parse::Script>, script_id: u32, meta: Meta, env: u32, function: &Function, again: Option<(u32, u32)>) -> core::result::Result<(Draft, Option<(u32, u32)>), String> {
    let first = (vm.functions.len() as u32, vm.envs.len() as u32);
    let mut withs = 0;
    let mut at = env;
    while at != NO_ENV {
        let here = &vm.envs[at as usize];
        withs += here.names.iter().any(|one| one.2 == VarKind::With) as usize;
        at = here.parent;
    }
    let mut gen_ = Gen {
        withs,
        vm,
        tree: &function.tree,
        again,
        first: again.unwrap_or(first),
        born: (0, 0),
        code: Draft::default(),
        script,
        script_id,
        meta,
        env,
        scopes: Vec::new(),
        heap_scopes: 0,
        free: 1,
        labels: Vec::new(),
        patches: Vec::new(),
        jumps: Vec::new(),
        chains: Vec::new(),
        result: None,
        pending: Vec::new(),
        known: Vec::new(),
        error: None,
    };
    gen_.function(function);
    for (at, label) in &gen_.patches {
        let to = gen_.labels[*label];
        gen_.code.ops[*at] = to as u16;
        gen_.code.ops[*at + 1] = (to >> 16) as u16;
    }
    match gen_.error {
        Some(why) => Err(why),
        None => Ok((gen_.code, (gen_.born != (0, 0)).then_some(gen_.first))),
    }
}

impl Gen<'_> {
    // ───────── Запись команд ─────────

    fn op(&mut self, op: O, register: u8) {
        self.code.ops.push(op as u16 | (register as u16) << 8);
    }
    fn op0(&mut self, op: O) {
        self.op(op, 0);
    }
    fn unit(&mut self, unit: u16) {
        self.code.ops.push(unit);
    }
    fn wide(&mut self, word: u32) {
        self.unit(word as u16);
        self.unit((word >> 16) as u16);
    }
    fn label(&mut self) -> Label {
        self.labels.push(u32::MAX);
        self.labels.len() - 1
    }
    fn bind(&mut self, label: Label) {
        self.labels[label] = self.code.ops.len() as u32;
    }
    fn jump(&mut self, op: O, label: Label) {
        self.op0(op);
        self.target(label);
    }
    fn target(&mut self, label: Label) {
        self.patches.push((self.code.ops.len(), label));
        self.wide(0);
    }
    fn value(&mut self, value: Value) -> u16 {
        // Повторы ищем среди последних: имена в функции повторяются часто.
        if let Some((_, at)) = self.known.iter().rev().take(24).find(|(known, _)| *known == value) {
            return *at;
        }
        if self.code.values.len() >= 0xFFFF {
            self.fail("The function has too many constants");
            return 0;
        }
        self.code.values.push(value);
        let at = self.code.values.len() as u16 - 1;
        self.known.push((value, at));
        at
    }
    fn memo(&mut self) -> u16 {
        self.code.memos += 1;
        if self.code.memos > 0xFFFF {
            self.fail("The function is too large");
        }
        (self.code.memos - 1) as u16
    }
    fn fail(&mut self, why: &str) {
        self.error.get_or_insert_with(|| why.into());
    }
    fn named(&mut self, op: O, register: u8, name: Value) {
        let (name, memo) = (self.value(name), self.memo());
        self.op(op, register);
        self.unit(name);
        self.unit(memo);
    }
    fn constant(&mut self, value: Value) {
        let at = self.value(value);
        self.op0(O::Const);
        self.unit(at);
    }
    fn int(&mut self, number: i32) {
        if (-128..128).contains(&number) {
            self.op(O::Small, number as i8 as u8);
        } else {
            self.op0(O::Int);
            self.wide(number as u32);
        }
    }
    fn temp(&mut self) -> u8 {
        self.temps(1)
    }
    fn temps(&mut self, count: u32) -> u8 {
        let first = self.free;
        self.free += count;
        self.code.about.registers = self.code.about.registers.max(self.free as u16);
        if self.free > 255 {
            self.fail("The expression is too complex");
            self.free = first;
            return 200;
        }
        first as u8
    }
    fn load(&mut self, register: u8) {
        self.op(O::Load, register);
    }
    fn store(&mut self, register: u8) {
        self.op(O::Store, register);
    }

    // ───────── Переменные ─────────

    fn enter(&mut self, scope: u32) {
        self.enter_vars(scope, false);
    }
    /// Войти в область: раздать переменным регистры и места в куче.
    fn enter_vars(&mut self, scope: u32, copies: bool) {
        let (mut vars, mut names) = (Vec::new(), Vec::new());
        let tree = self.tree;
        let global = self.meta.flags & (PROGRAM | MODULE) == PROGRAM && self.scopes.is_empty();
        for var in tree.vars(scope) {
            let loc = if global {
                Loc::Global
            } else if var.captured || self.free >= LOCALS {
                names.push((var.name, names.len() as u16, var.kind));
                Loc::Slot(names.len() as u16 - 1)
            } else {
                Loc::Reg(self.temp())
            };
            vars.push(CVar { name: var.name, kind: var.kind, loc, ready: !var.kind.guarded() || !(var.early || matches!(loc, Loc::Slot(_))) });
        }
        self.code.about.locals = self.code.about.locals.max(self.free as u16);
        let heap = !names.is_empty();
        if heap {
            self.op0(O::PushScope);
            self.unit(names.len() as u16);
            crate::order::sort_by_key(&mut names, |entry| entry.0.0);
            // Номера идут подряд, поэтому для повторного перевода достаточно помнить первый.
            let id = self.first.1 + self.born.1;
            self.born.1 += 1;
            if self.again.is_none() {
                self.vm.envs.push(Env { parent: self.env, names });
            }
            self.env = id;
            self.heap_scopes += 1;
        }
        for var in &vars {
            match var.loc {
                // Область в куче создаётся с дырками: для var и параметров это неверно.
                Loc::Slot(at) if !var.kind.guarded() => {
                    self.code.ops.push(O::Undef as u16);
                    self.code.ops.push(O::StoreScope as u16);
                    self.code.ops.push(at);
                }
                Loc::Reg(register) if !var.ready => {
                    self.code.ops.push(O::Hole as u16);
                    self.code.ops.push(O::Store as u16 | (register as u16) << 8);
                }
                _ => {}
            }
        }
        let _ = copies;
        self.scopes.push(CScope { vars, heap });
    }
    /// Выйти из области. Регистры вернёт тот, кто запомнил `free`.
    fn leave(&mut self) {
        if let Some(scope) = self.scopes.pop()
            && scope.heap
        {
            self.op0(O::PopScope);
            self.heap_scopes -= 1;
            self.env = self.vm.envs[self.env as usize].parent;
        }
    }
    /// Где живёт имя: место, на сколько областей кучи наружу, вид, надо ли проверять.
    fn find(&self, name: Value) -> (Loc, u8, VarKind, bool) {
        let mut depth = 0;
        for scope in self.scopes.iter().rev() {
            if let Some(var) = scope.vars.iter().find(|var| var.name == name) {
                return (var.loc, depth, var.kind, !var.ready);
            }
            depth += scope.heap as u8;
        }
        // Дальше — области тех функций, внутри которых эта написана.
        let mut env = self.env;
        for _ in 0..self.heap_scopes {
            env = self.vm.envs[env as usize].parent;
        }
        while env != NO_ENV {
            let here = &self.vm.envs[env as usize];
            if let Ok(at) = here.names.binary_search_by_key(&name.0, |entry| entry.0.0) {
                let (_, slot, kind) = here.names[at];
                return (Loc::Slot(slot), depth, kind, kind.guarded() || kind == VarKind::This);
            }
            env = here.parent;
            depth = depth.saturating_add(1);
        }
        (Loc::Global, 0, VarKind::Var, false)
    }
    /// Объекты команд `with`, которые стоят между этим местом и объявлением имени, ближние — первыми: на сколько областей наружу и
    /// номер места. Чьё это имя — объекта или переменной, — видно только во время работы: свойства у объекта появляются и исчезают.
    fn crossed(&self, name: Value) -> Vec<(u8, u16)> {
        let (mut found, mut depth) = (Vec::new(), 0u8);
        if self.withs == 0 {
            return found;
        }
        for scope in self.scopes.iter().rev() {
            if scope.vars.iter().any(|var| var.name == name) {
                return found;
            }
            if let Some(CVar { loc: Loc::Slot(at), .. }) = scope.vars.iter().find(|var| var.kind == VarKind::With) {
                found.push((depth, *at));
            }
            depth += scope.heap as u8;
        }
        let mut env = self.env;
        for _ in 0..self.heap_scopes {
            env = self.vm.envs[env as usize].parent;
        }
        while env != NO_ENV {
            let here = &self.vm.envs[env as usize];
            if here.names.binary_search_by_key(&name.0, |entry| entry.0.0).is_ok() {
                break;
            }
            if let Some(one) = here.names.iter().find(|one| one.2 == VarKind::With) {
                found.push((depth, one.1));
            }
            env = here.parent;
            depth = depth.saturating_add(1);
        }
        found
    }
    /// Спросить эти объекты по очереди. Перейти к метке, если имя нашлось: в `A` будет сам объект.
    fn ask(&mut self, objects: &[(u8, u16)], name: Value) -> Label {
        let found = self.label();
        let name = self.value(name);
        for (depth, slot) in objects {
            self.op(O::LoadScope, *depth);
            self.unit(*slot);
            self.op0(O::With);
            self.unit(name);
            self.jump(O::JumpDefined, found);
        }
        found
    }
    /// Прочитать имя, как оно написано в программе.
    fn read_name(&mut self, name: Value) {
        let objects = self.crossed(name);
        if objects.is_empty() {
            return self.load_name(name);
        }
        let (found, end) = (self.ask(&objects, name), self.label());
        self.load_name(name);
        self.jump(O::Jump, end);
        self.bind(found);
        self.named(O::GetField, 0, name);
        self.bind(end);
    }
    fn load_name(&mut self, name: Value) {
        let (loc, depth, kind, check) = self.find(name);
        match loc {
            Loc::Slot(at) if kind == VarKind::Import => {
                let name = self.value(name);
                self.op(O::LoadImport, depth);
                self.unit(at);
                self.unit(name);
            }
            Loc::Reg(register) => {
                self.load(register);
                if check {
                    let name = self.value(name);
                    self.op0(O::CheckHole);
                    self.unit(name);
                }
            }
            Loc::Slot(slot) => {
                self.op(if check { O::LoadScopeChecked } else { O::LoadScope }, depth);
                self.unit(slot);
                if check {
                    let name = self.value(name);
                    self.unit(name);
                }
            }
            Loc::Global => self.named(O::LoadGlobal, 0, name),
        }
    }
    /// Регистр, в котором переменная лежит прямо сейчас.
    fn register_of(&self, id: Id) -> Option<u8> {
        match self.tree.node(id) {
            Node::Name(name) => match self.find(name) {
                (Loc::Reg(register), _, _, false) if self.crossed(name).is_empty() => Some(register),
                _ => None,
            },
            Node::This if self.meta.flags & (ARROW | DERIVED | PROGRAM) == 0 => Some(0),
            _ => None,
        }
    }
    fn store_name(&mut self, name: Value, into: Into) {
        // `var x = 1` внутри `with` тоже пишет в объект, если `x` у него есть.
        let objects = if matches!(into, Into::Assign | Into::Declare(VarKind::Var)) { self.crossed(name) } else { Vec::new() };
        if objects.is_empty() {
            return self.store_plain(name, into);
        }
        let place = self.temps(2);
        self.store(place + 1);
        let (found, end) = (self.ask(&objects, name), self.label());
        self.load(place + 1);
        self.store_plain(name, into);
        self.jump(O::Jump, end);
        self.bind(found);
        self.store(place);
        self.load(place + 1);
        self.named(O::SetField, place, name);
        self.bind(end);
        self.free -= 2;
    }
    fn store_plain(&mut self, name: Value, into: Into) {
        let (loc, depth, kind, check) = self.find(name);
        if let Into::Declare(declared) = into {
            // `var x = 1` внутри catch(x) пишет в ту x, которая ближе, — так же ведут себя и браузеры.
            if declared != VarKind::Var {
                if let Some(var) = self.scopes.iter_mut().rev().find_map(|scope| scope.vars.iter_mut().find(|var| var.name == name)) {
                    var.ready = true;
                }
            }
            return match loc {
                Loc::Reg(register) => self.store(register),
                Loc::Slot(slot) => {
                    self.op(O::StoreScope, depth);
                    self.unit(slot);
                }
                Loc::Global if declared == VarKind::Var => self.named(O::StoreGlobal, 0, name),
                Loc::Global => {
                    let name = self.value(name);
                    self.op0(O::InitLexical);
                    self.unit(name);
                }
            };
        }
        if check && !matches!(kind, VarKind::Const) {
            // Записать в переменную до её объявления тоже нельзя.
            let value = self.temp();
            self.store(value);
            self.load_name(name);
            self.load(value);
            self.free -= 1;
        }
        match kind {
            VarKind::Const | VarKind::Import => {
                let name = self.value(name);
                self.op0(O::ConstError);
                self.unit(name);
                return;
            }
            // Имя функции-выражения внутри неё самой: запись молча не действует, а в строгом коде это ошибка.
            VarKind::Own => {
                if self.meta.flags & STRICT != 0 {
                    let name = self.value(name);
                    self.op0(O::ConstError);
                    self.unit(name);
                }
                return;
            }
            _ => {}
        }
        match loc {
            Loc::Reg(register) => self.store(register),
            Loc::Slot(slot) => {
                self.op(O::StoreScope, depth);
                self.unit(slot);
            }
            Loc::Global => self.named(O::StoreGlobal, 0, name),
        }
    }
    fn load_this(&mut self) {
        if self.meta.flags & ARROW != 0 {
            let name = self.vm.n(N::this);
            let (loc, depth, ..) = self.find(name);
            if let Loc::Slot(slot) = loc {
                self.op(O::LoadScope, depth);
                self.unit(slot);
                self.op0(O::CheckThis);
            } else {
                // Стрелочная функция верхнего уровня: this — глобальный объект, а в модуле его нет.
                self.top_this();
            }
        } else if self.meta.flags & PROGRAM != 0 {
            self.top_this();
        } else {
            if self.meta.flags & DERIVED != 0 {
                // `super()` могла вызвать стрелочная функция внутри: она кладёт `this` в общую переменную, а не в наш регистр.
                let name = self.vm.n(N::this);
                if let (Loc::Slot(slot), depth, ..) = self.find(name) {
                    self.op(O::LoadScope, depth);
                    self.unit(slot);
                } else {
                    self.load(0);
                }
                self.op0(O::CheckThis);
            } else {
                self.load(0);
            }
        }
    }
    fn top_this(&mut self) {
        if self.script.functions() > 0 && self.vm.scripts[self.script_id as usize].module || self.meta.flags & MODULE != 0 {
            self.op0(O::Undef);
        } else {
            let name = self.vm.n(N::global_this);
            self.named(O::LoadGlobal, 0, name);
        }
    }

    // ───────── Функция ─────────

    fn function(&mut self, function: &Function) {
        let flags = self.meta.flags;
        let tree = self.tree;
        let params: Vec<Id> = tree.items(function.params).to_vec();
        self.free = 1 + params.len() as u32;
        if self.free >= LOCALS {
            self.fail("Too many parameters");
            return;
        }
        self.code.about.registers = self.free as u16;
        self.code.about.locals = self.free as u16;
        self.code.about.params = params.len() as u16;
        self.code.about.flags = flags;
        if flags & MODULE != 0 {
            // Переменные модуля живут в его комнате, она готова до первой команды. Объявленные функции заводит отдельная функция.
            let body: Vec<Id> = tree.items(function.body).to_vec();
            if flags & PROGRAM == 0 {
                self.hoist(&body);
            } else {
                body.iter().for_each(|id| self.statement(*id));
            }
            self.op0(O::Undef);
            self.op0(O::Return);
            return;
        }
        if flags & PROGRAM != 0 {
            self.result = Some(self.temp());
        }
        self.enter_function(function.scope, &params);
        if flags & CONSTRUCTOR != 0 && flags & DERIVED == 0 {
            self.op0(O::Running);
            self.op(O::InitFields, 0);
        }
        for (index, param) in params.iter().enumerate() {
            self.param(*param, 1 + index as u8);
        }
        if flags & GENERATOR != 0 {
            self.op0(O::GeneratorStart);
        }
        let body: Vec<Id> = tree.items(function.body).to_vec();
        self.hoist(&body);
        if flags & (FIELDS | STATICS) != 0 {
            self.fields(&body);
        } else {
            body.iter().for_each(|id| self.statement(*id));
        }
        match self.result {
            Some(result) => self.load(result),
            None if flags & DERIVED != 0 => self.load_this(),
            None => self.op0(O::Undef),
        }
        self.op0(O::Return);
    }
    /// Вход в область самой функции: параметры уже лежат в регистрах.
    fn enter_function(&mut self, scope: u32, params: &[Id]) {
        let tree = self.tree;
        self.enter(scope);
        // Простой параметр живёт там, куда его положил вызов.
        if let Some(own) = self.scopes.last_mut() {
            for var in &mut own.vars {
                if var.kind != VarKind::Param {
                    continue;
                }
                if let (Loc::Reg(_), Some(index)) = (var.loc, params.iter().rposition(|param| tree.node(*param) == Node::Name(var.name))) {
                    var.loc = Loc::Reg(1 + index as u8);
                }
            }
        }
        for (name, op) in [(N::arguments, O::Arguments), (N::new_target, O::NewTarget), (N::home, O::Running)] {
            let kind = [VarKind::Arguments, VarKind::NewTarget, VarKind::Running][[O::Arguments, O::NewTarget, O::Running].iter().position(|one| *one == op).unwrap_or(0)];
            if tree.vars(scope).iter().any(|var| var.kind == kind) {
                if op == O::Arguments {
                    self.code.about.extras |= 2;
                }
                self.op0(op);
                self.store_name(self.vm.n(name), Into::Declare(kind));
            }
        }
        for var in tree.vars(scope) {
            match var.kind {
                VarKind::Own => {
                    self.op0(O::Running);
                    self.store_name(var.name, Into::Declare(VarKind::Own));
                }
                VarKind::This => {
                    self.load(0);
                    self.store_name(var.name, Into::Declare(VarKind::This));
                }
                _ => {}
            }
        }
    }
    fn param(&mut self, param: Id, register: u8) {
        match self.tree.node(param) {
            Node::Name(name) => {
                if self.find(name).0 != Loc::Reg(register) {
                    self.load(register);
                    self.store_name(name, Into::Declare(VarKind::Param));
                }
            }
            Node::Spread(target) => {
                self.code.about.extras |= 1;
                self.op(O::RestArguments, register);
                self.assign_to(target, Into::Declare(VarKind::Param));
            }
            _ => {
                self.load(register);
                self.assign_to(param, Into::Declare(VarKind::Param));
            }
        }
    }
    /// Функции, объявленные в этом списке команд, готовы до первой из них.
    fn hoist(&mut self, list: &[Id]) {
        if self.scopes.len() == 1 && self.meta.flags & (PROGRAM | MODULE) == PROGRAM {
            let names: Vec<(Value, VarKind)> = self.scopes[0].vars.iter().map(|var| (var.name, var.kind)).collect();
            for (name, kind) in names {
                let name = self.value(name);
                self.op(if kind == VarKind::Var { O::DeclareVar } else { O::DeclareLexical }, (kind == VarKind::Const) as u8);
                self.unit(name);
            }
        }
        for id in list {
            let mut id = *id;
            while let Node::Label(_, body) = self.tree.node(id) {
                id = body;
            }
            if let Node::FuncDecl(start, name) = self.tree.node(id) {
                self.closure(start);
                if self.find(name).0 == Loc::Global {
                    let name = self.value(name);
                    self.op0(O::DefineGlobal);
                    self.unit(name);
                } else {
                    self.store_name(name, Into::Declare(VarKind::Let));
                }
            }
        }
    }
    /// Завести функцию, которую ещё никто не переводил, и вернуть её номер.
    fn info(&mut self, start: u32) -> u16 {
        let Some(at) = self.script.find(start) else {
            self.fail("A function was lost");
            return 0;
        };
        self.info_of(at as u32, self.script.at(at).flags)
    }
    fn info_of(&mut self, meta: u32, flags: u32) -> u16 {
        let id = self.first.0 + self.born.0;
        self.born.0 += 1;
        if self.again.is_none() {
            self.vm.functions.push(FuncInfo::new(self.script_id, meta, flags, self.env));
        }
        self.value(Value(id << 1 | 1))
    }
    fn closure(&mut self, start: u32) {
        let info = self.info(start);
        self.op0(O::Closure);
        self.unit(info);
    }
    /// Начальные значения полей класса: `this` здесь — новый объект, а у static — сам класс.
    fn fields(&mut self, items: &[Id]) {
        // Закрытые методы нужны уже первому полю.
        for id in items {
            let Node::Install(hidden) = self.tree.node(*id) else { continue };
            let text = self.vm.key_text(hidden);
            let name = self.vm.name(&text[2..]);
            let key = self.temp();
            self.load_name(name);
            self.store(key);
            self.load_name(hidden);
            self.op(O::InitPrivate, 0);
            self.unit(key as u16);
            self.unit(match text.as_bytes()[1] {
                b'g' => 1,
                b's' => 2,
                _ => 3,
            });
            self.free -= 1;
        }
        for id in items {
            match self.tree.node(*id) {
                Node::Field(key, value) => {
                    let free = self.free;
                    let place = self.temp();
                    let private = match self.tree.node(key) {
                        Node::Name(name) => {
                            self.load_name(name);
                            self.vm.key_text(name).starts_with('#')
                        }
                        _ => {
                            self.key(key);
                            false
                        }
                    };
                    self.store(place);
                    if value == 0 {
                        self.op0(O::Undef);
                    } else {
                        self.expr(value);
                        if matches!(self.tree.node(key), Node::Name(_)) && self.is_unnamed(value) {
                            self.op(O::NameIt, place);
                        }
                    }
                    if private {
                        self.op(O::InitPrivate, 0);
                        self.unit(place as u16);
                        self.unit(0);
                    } else {
                        self.op(O::InitElem, 0);
                        self.unit(place as u16);
                    }
                    self.free = free;
                }
                Node::Install(_) => {}
                _ => self.statement(*id),
            }
        }
    }

    // ───────── Команды ─────────

    fn list(&mut self, list: List) {
        let tree = self.tree;
        let items = tree.items(list);
        self.hoist(items);
        items.iter().for_each(|id| self.statement(*id));
    }
    fn statement(&mut self, id: Id) {
        let tree = self.tree;
        let free = self.free;
        let labels = core::mem::take(&mut self.pending);
        match tree.node(id) {
            Node::None | Node::Empty | Node::FuncDecl(..) => {}
            Node::Expr(value) => match self.result {
                Some(result) => {
                    self.expr(value);
                    self.store(result);
                }
                None => self.effect(value),
            },
            Node::Var(kind, list) => {
                for item in tree.items(list) {
                    let Node::Decl(target, value) = tree.node(*item) else { continue };
                    if value == 0 {
                        if kind == VarKind::Var {
                            continue;
                        }
                        self.op0(O::Undef);
                    } else {
                        self.expr(value);
                    }
                    self.assign_to(target, Into::Declare(kind));
                    self.free = free;
                }
            }
            Node::Block(scope, list) => {
                self.enter(scope);
                self.list(list);
                self.leave();
            }
            Node::If(test, yes, no) => {
                let (other, end) = (self.label(), self.label());
                self.branch(test, other, false);
                self.statement(yes);
                if no != 0 {
                    self.jump(O::Jump, end);
                }
                self.bind(other);
                if no != 0 {
                    self.statement(no);
                }
                self.bind(end);
            }
            Node::With(scope, object, body) => {
                self.expr(object);
                let name = self.vm.n(N::with_);
                let name = self.value(name);
                self.op(O::With, 1);
                self.unit(name);
                let place = self.temp();
                self.store(place);
                self.enter(scope);
                self.load(place);
                self.op(O::StoreScope, 0);
                self.unit(0);
                self.withs += 1;
                self.statement(body);
                self.withs -= 1;
                self.leave();
            }
            Node::While(test, body) => {
                let (next, stop) = (self.label(), self.label());
                self.bind(next);
                self.branch(test, stop, false);
                self.looped(labels, stop, next, body);
                self.jump(O::Jump, next);
                self.bind(stop);
            }
            Node::DoWhile(body, test) => {
                let (again, next, stop) = (self.label(), self.label(), self.label());
                self.bind(again);
                self.looped(labels, stop, next, body);
                self.bind(next);
                self.branch(test, again, true);
                self.bind(stop);
            }
            Node::For(list) => self.for_loop(tree.items(list), labels),
            Node::ForEach(kind, list) => self.for_each(kind, tree.items(list), labels),
            Node::Return(value) => {
                if value == 0 {
                    self.op0(O::Undef);
                } else {
                    self.expr(value);
                    if self.meta.flags & (ASYNC | GENERATOR) == ASYNC | GENERATOR {
                        self.op0(O::Await);
                    }
                }
                self.exit(Exit::Return);
            }
            Node::Break(label) => self.exit(Exit::Break(label)),
            Node::Continue(label) => self.exit(Exit::Continue(label)),
            Node::Throw(value) => {
                self.expr(value);
                self.op0(O::Throw);
            }
            Node::Try(list) => self.try_block(tree.items(list)),
            Node::Switch(list) => {
                let items = tree.items(list);
                let value = self.temp();
                self.expr(items[1]);
                self.store(value);
                self.enter(items[0]);
                let stop = self.label();
                let mut starts = Vec::new();
                let mut default = None;
                for item in &items[2..] {
                    let Node::Case(test, body) = tree.node(*item) else { continue };
                    let start = self.label();
                    starts.push((start, body));
                    self.hoist(tree.items(body));
                    if test == 0 {
                        default = Some(start);
                        continue;
                    }
                    self.expr(test);
                    self.op(O::StrictEq, value);
                    self.jump(O::JumpTrue, start);
                }
                self.jump(O::Jump, default.unwrap_or(stop));
                self.jumps.push(Jumpable::Loop { labels, stop, next: None, scopes: self.heap_scopes });
                for (start, body) in starts {
                    self.bind(start);
                    // Объявление в одном случае видно в других, но выполниться могло и не оно: проверки остаются.
                    let ready: Vec<bool> = self.scopes.last().map_or(Vec::new(), |scope| scope.vars.iter().map(|var| var.ready).collect());
                    tree.items(body).iter().for_each(|id| self.statement(*id));
                    if let Some(scope) = self.scopes.last_mut() {
                        scope.vars.iter_mut().zip(ready).for_each(|(var, was)| var.ready = was);
                    }
                }
                self.jumps.pop();
                self.bind(stop);
                self.leave();
            }
            Node::Label(label, body) => {
                if matches!(tree.node(body), Node::While(..) | Node::DoWhile(..) | Node::For(_) | Node::ForEach(..) | Node::Label(..) | Node::Switch(_)) {
                    self.pending = labels;
                    self.pending.push(label);
                    self.statement(body);
                } else {
                    let stop = self.label();
                    self.jumps.push(Jumpable::Loop { labels: alloc::vec![label, Value::HOLE], stop, next: None, scopes: self.heap_scopes });
                    self.statement(body);
                    self.jumps.pop();
                    self.bind(stop);
                }
            }
            Node::ClassDecl(at) => {
                self.class(at);
                let name = tree.classes[at as usize].name;
                self.store_name(name, Into::Declare(VarKind::Class));
            }
            _ => self.fail("Unknown statement"),
        }
        self.free = free;
    }
    fn looped(&mut self, labels: Vec<Value>, stop: Label, next: Label, body: Id) {
        self.jumps.push(Jumpable::Loop { labels, stop, next: Some(next), scopes: self.heap_scopes });
        self.statement(body);
        self.jumps.pop();
    }
    fn for_loop(&mut self, items: &[u32], labels: Vec<Value>) {
        let [scope, init, test, step, body] = *items else { return };
        let (again, next, stop) = (self.label(), self.label(), self.label());
        self.enter(scope);
        let heap = self.scopes.last().is_some_and(|scope| scope.heap);
        match self.tree.node(init) {
            Node::None => {}
            Node::Var(..) => self.statement(init),
            _ => self.effect(init),
        }
        self.bind(again);
        if test != 0 {
            self.branch(test, stop, false);
        }
        self.looped(labels, stop, next, body);
        self.bind(next);
        if heap {
            // У каждого круга свои переменные: функция, созданная в прошлом круге, помнит прошлые.
            self.op0(O::CloneScope);
        }
        if step != 0 {
            self.effect(step);
        }
        self.jump(O::Jump, again);
        self.bind(stop);
        self.leave();
    }
    fn for_each(&mut self, kind: u8, items: &[u32], labels: Vec<Value>) {
        let [scope, declared, target, over, body] = *items else { return };
        let (next, stop) = (self.label(), self.label());
        let state = self.temps(3);
        self.expr(over);
        self.op([O::ForIn, O::Iterate, O::IterateAsync][kind as usize], state);
        self.bind(next);
        match kind {
            0 => {
                self.op(O::ForInNext, state);
                self.target(stop);
            }
            1 => {
                self.op(O::Next, state);
                self.target(stop);
            }
            _ => {
                self.op(O::NextCall, state);
                self.op0(O::Await);
                self.op(O::NextUnpack, state);
                self.target(stop);
            }
        }
        let saved = self.temp();
        self.op(O::SaveScope, saved);
        let from = self.code.ops.len() as u32;
        let value = self.temp();
        self.store(value);
        self.enter(scope);
        self.load(value);
        self.assign_to(
            target,
            match declared {
                0 => Into::Assign,
                kind => Into::Declare([VarKind::Var, VarKind::Let, VarKind::Const][kind as usize - 1]),
            },
        );
        let inner = self.label();
        if kind != 0 {
            self.jumps.push(Jumpable::Loop { labels: labels.clone(), stop, next: None, scopes: self.heap_scopes - self.scopes.last().map_or(0, |s| s.heap as usize) });
            // Уход наружу мимо этой отметки закрывает обход; `continue` остаётся внутри.
            self.jumps.push(Jumpable::Iterator { register: state, wait: kind == 2 });
        }
        self.jumps.push(Jumpable::Loop {
            labels: if kind == 0 { labels } else { labels.into_iter().chain([Value::HOLE]).collect() },
            stop: if kind == 0 { stop } else { usize::MAX },
            next: Some(inner),
            scopes: self.heap_scopes,
        });
        self.statement(body);
        self.jumps.pop();
        if kind != 0 {
            self.jumps.pop();
            self.jumps.pop();
        }
        self.bind(inner);
        self.leave();
        let end = self.code.ops.len() as u32;
        self.jump(O::Jump, next);
        if kind != 0 {
            // Ошибка в теле: закрыть обход и бросить её дальше.
            self.code.guards.push(Guard { from, end, to: self.code.ops.len() as u32, scope: saved });
            let error = self.temp();
            self.store(error);
            self.op(O::CloseQuiet, state);
            self.load(error);
            self.op0(O::Throw);
        }
        self.bind(stop);
        if kind == 0 {
            // break из for-in приходит сюда из середины тела: область тела он закрыл сам.
        }
    }
    fn try_block(&mut self, items: &[u32]) {
        let [body, scope, param, handler, last] = *items else { return };
        let saved = self.temp();
        self.op(O::SaveScope, saved);
        let (kind, value) = (self.temp(), self.temp());
        let (finish, start) = (self.label(), self.label());
        if last != 0 {
            self.jumps.push(Jumpable::Finally { kind, value, start, exits: Vec::new(), scopes: self.heap_scopes });
        }
        let whole = self.code.ops.len() as u32;
        self.statement(body);
        let end = self.code.ops.len() as u32;
        if handler != 0 {
            let after = self.label();
            self.jump(O::Jump, after);
            self.code.guards.push(Guard { from: whole, end, to: self.code.ops.len() as u32, scope: saved });
            let error = self.temp();
            self.store(error);
            self.enter(scope);
            if param != 0 {
                self.load(error);
                self.assign_to(param, Into::Declare(VarKind::Catch));
            }
            self.statement(handler);
            self.leave();
            self.bind(after);
        }
        if last == 0 {
            return;
        }
        let end = self.code.ops.len() as u32;
        self.op(O::Small, 0);
        self.store(kind);
        self.jump(O::Jump, start);
        // Ошибка в блоке или в catch: сначала finally, потом она летит дальше.
        self.code.guards.push(Guard { from: whole, end, to: self.code.ops.len() as u32, scope: saved });
        self.store(value);
        self.op(O::Small, 1);
        self.store(kind);
        self.bind(start);
        let Some(Jumpable::Finally { exits, .. }) = self.jumps.pop() else { return };
        let result = self.result.take(); // ответ скрипта — не из finally
        self.statement(last);
        self.result = result;
        let skip = self.label();
        self.op(O::JumpNot, kind);
        self.unit(1);
        self.target(skip);
        self.load(value);
        self.op0(O::Throw);
        self.bind(skip);
        for (index, exit) in exits.iter().enumerate() {
            let skip = self.label();
            self.op(O::JumpNot, kind);
            self.unit(index as u16 + 2);
            self.target(skip);
            self.load(value);
            self.exit(*exit);
            self.bind(skip);
        }
        self.bind(finish);
    }
    /// Уйти из этого места: `return` (ответ в `A`), `break` или `continue`. По дороге закрыть области и обходы, выполнить finally.
    fn exit(&mut self, exit: Exit) {
        let mut scopes = self.heap_scopes;
        for at in (0..self.jumps.len()).rev() {
            match &mut self.jumps[at] {
                Jumpable::Loop { labels, stop, next, scopes: keep } => {
                    let named = |label: Value| if label == Value::UNDEF { !labels.contains(&Value::HOLE) } else { labels.contains(&label) };
                    let to = match exit {
                        Exit::Break(label) if named(label) || (*stop != usize::MAX && label == Value::UNDEF && !labels.contains(&Value::HOLE)) => *stop,
                        Exit::Continue(label) if next.is_some() && (label == Value::UNDEF || labels.contains(&label)) => next.unwrap_or(0),
                        _ => continue,
                    };
                    if to == usize::MAX {
                        continue;
                    }
                    let keep = *keep;
                    self.pop_scopes(scopes - keep);
                    self.jump(O::Jump, to);
                    return;
                }
                Jumpable::Iterator { register, wait } => {
                    let (register, wait) = (*register, *wait);
                    if exit == Exit::Return || wait {
                        let value = self.temp();
                        self.store(value);
                        if wait {
                            self.op(O::CloseCall, register);
                            self.op0(O::Await);
                        } else {
                            self.op(O::Close, register);
                        }
                        self.load(value);
                        self.free -= 1;
                    } else {
                        self.op(O::Close, register);
                    }
                }
                Jumpable::Finally { kind, value, start, exits, scopes: keep } => {
                    let index = exits.iter().position(|other| *other == exit).unwrap_or(exits.len());
                    if index == exits.len() {
                        exits.push(exit);
                    }
                    let (kind, value, start, keep) = (*kind, *value, *start, *keep);
                    self.store(value);
                    self.int(index as i32 + 2);
                    self.store(kind);
                    self.pop_scopes(scopes - keep);
                    self.jump(O::Jump, start);
                    return;
                }
            }
            if let Jumpable::Finally { scopes: keep, .. } = &self.jumps[at] {
                scopes = scopes.min(*keep);
            }
        }
        if exit != Exit::Return {
            self.fail("Illegal break or continue statement");
            return;
        }
        if self.meta.flags & DERIVED != 0 {
            let object = self.label();
            self.jump(O::JumpObject, object);
            self.load_this();
            self.bind(object);
        }
        self.op0(O::Return);
    }
    fn pop_scopes(&mut self, count: usize) {
        (0..count).for_each(|_| self.op0(O::PopScope));
    }

    // ───────── Условия ─────────

    /// Перейти к `to`, если правдивость выражения равна `when`; иначе — дальше.
    fn branch(&mut self, id: Id, to: Label, when: bool) {
        match self.tree.node(id) {
            Node::Unary(Op::Not, value) => self.branch(value, to, !when),
            Node::Binary(op @ (Op::And | Op::Or), left, right) => {
                // `a && b` ложно, если ложно любое; `a || b` истинно, если истинно любое.
                if when == (op == Op::Or) {
                    self.branch(left, to, when);
                    self.branch(right, to, when);
                } else {
                    let skip = self.label();
                    self.branch(left, skip, !when);
                    self.branch(right, to, when);
                    self.bind(skip);
                }
            }
            Node::Bool(value) => {
                if value == when {
                    self.jump(O::Jump, to);
                }
            }
            _ => {
                self.expr(id);
                self.jump(if when { O::JumpTrue } else { O::JumpFalse }, to);
            }
        }
    }

    // ───────── Выражения ─────────

    /// Только ради действия: ответ никому не нужен.
    fn effect(&mut self, id: Id) {
        match self.tree.node(id) {
            Node::Update(op, false, target) => self.update(op, true, target),
            Node::Seq(list) => self.tree.items(list).iter().for_each(|id| self.effect(*id)),
            Node::Binary(op @ (Op::And | Op::Or), left, right) => {
                let end = self.label();
                self.branch(left, end, op == Op::Or);
                self.effect(right);
                self.bind(end);
            }
            Node::Cond(test, yes, no) => {
                let (other, end) = (self.label(), self.label());
                self.branch(test, other, false);
                self.effect(yes);
                self.jump(O::Jump, end);
                self.bind(other);
                self.effect(no);
                self.bind(end);
            }
            Node::Unary(Op::Not | Op::Void, value) => self.effect(value),
            _ => self.expr(id),
        }
    }
    /// Вычислить и положить в новый временный регистр.
    fn expr_temp(&mut self, id: Id) -> u8 {
        let register = self.temp();
        self.expr(id);
        self.store(register);
        register
    }
    /// Регистр со значением: если это переменная из регистра и дальше её никто не изменит, копия не нужна.
    fn operand(&mut self, id: Id, after: &[Id]) -> u8 {
        if let Some(register) = self.register_of(id)
            && (register == 0 || after.iter().all(|id| self.calm(*id)))
        {
            return register;
        }
        self.expr_temp(id)
    }
    /// Выражение точно ничего не присваивает переменным этой функции.
    fn calm(&self, id: Id) -> bool {
        match self.tree.node(id) {
            Node::Int(_) | Node::Num(_) | Node::Str(_) | Node::Name(_) | Node::This | Node::Null | Node::Bool(_) | Node::Func(_) | Node::None => true,
            Node::Dot(object, ..) => self.calm(object),
            Node::Index(object, key, _) => self.calm(object) && self.calm(key),
            Node::Unary(_, value) | Node::Chain(value) | Node::Spread(value) => self.calm(value),
            Node::Binary(_, left, right) => self.calm(left) && self.calm(right),
            Node::Call(callee, args, _) => self.calm(callee) && self.tree.items(args).iter().all(|id| self.calm(*id)),
            _ => false,
        }
    }
    fn is_unnamed(&self, id: Id) -> bool {
        match self.tree.node(id) {
            Node::Func(start) => self.script.meta(start).is_some_and(|meta| meta.name == Value::UNDEF),
            Node::Class(at) => self.tree.classes[at as usize].name == Value::UNDEF,
            _ => false,
        }
    }
    fn expr(&mut self, id: Id) {
        let tree = self.tree;
        let free = self.free;
        match tree.node(id) {
            Node::Int(number) => self.int(number),
            Node::Num(at) => {
                let value = self.vm.number(tree.numbers[at as usize]);
                self.constant(value);
            }
            Node::Str(value) => self.constant(value),
            Node::Big(digits) => {
                let value = self.vm.bigint_literal(digits);
                self.constant(value);
            }
            Node::Name(name) => {
                if name == self.vm.n(N::undefined) && self.find(name).0 == Loc::Global {
                    self.op0(O::Undef);
                } else {
                    self.read_name(name);
                }
            }
            Node::This => self.load_this(),
            Node::Null => self.op0(O::Null),
            Node::Bool(true) => self.op0(O::True),
            Node::Bool(false) => self.op0(O::False),
            Node::NewTarget => {
                if self.meta.flags & ARROW != 0 {
                    let name = self.vm.n(N::new_target);
                    if self.find(name).0 == Loc::Global { self.op0(O::Undef) } else { self.load_name(name) }
                } else {
                    self.op0(O::NewTarget);
                }
            }
            Node::Meta => self.op0(O::ImportMeta),
            Node::Regex(source, flags) => {
                let (source, flags) = (self.value(source), self.value(flags));
                self.op0(O::Regex);
                self.unit(source);
                self.unit(flags);
            }
            Node::Template(list) => {
                let items = tree.items(list);
                let sum = self.expr_temp(items[0]);
                for item in &items[1..] {
                    if tree.node(*item) == Node::Str(self.vm.empty) {
                        continue;
                    }
                    self.expr(*item);
                    self.op(O::Concat, sum);
                }
                self.load(sum);
            }
            Node::Tagged(tag, cooked, raws, values) => {
                let object = self.template_object(cooked, raws);
                let place = self.temps(2);
                self.callee(tag, place, false);
                let first = self.temp();
                self.constant(object);
                self.store(first);
                for value in tree.items(values) {
                    self.expr_temp(*value);
                }
                self.op(O::Call, place);
                self.unit(1 + tree.items(values).len() as u16);
            }
            Node::Array(list) => self.array(list),
            Node::Object(list) => self.object(list),
            Node::Func(start) => self.closure(start),
            Node::Class(at) => self.class(at),
            Node::Unary(op, value) => self.unary(op, value),
            Node::Update(op, first, target) => self.update(op, first, target),
            Node::Binary(op, left, right) => self.binary(op, left, right),
            Node::Assign(op, target, value) => self.assign(op, target, value),
            Node::Cond(test, yes, no) => {
                let (other, end) = (self.label(), self.label());
                self.branch(test, other, false);
                self.expr(yes);
                self.jump(O::Jump, end);
                self.bind(other);
                self.expr(no);
                self.bind(end);
            }
            Node::Call(callee, args, maybe) => self.call(id, callee, args, maybe),
            Node::New(what, args) => {
                let place = self.temps(2);
                self.expr(what);
                self.store(place);
                if self.wants_array(args) {
                    self.args_array(args);
                    self.op(O::NewArgs, place);
                } else {
                    let count = self.args(args);
                    self.place(id);
                    self.op(O::New, place);
                    self.unit(count);
                }
            }
            Node::SuperCall(args) => self.super_call(args),
            Node::Dot(object, name, maybe) => {
                if !maybe && let Some(register) = self.register_of(object) {
                    self.named(O::LoadField, register, name);
                } else {
                    self.expr(object);
                    self.maybe(maybe);
                    self.named(O::GetField, 0, name);
                }
            }
            Node::Index(object, key, maybe) => {
                if maybe {
                    let place = self.temp();
                    self.expr(object);
                    self.maybe(true);
                    self.store(place);
                    self.expr(key);
                    self.op(O::GetElem, place);
                } else {
                    let place = self.operand(object, &[key]);
                    self.expr(key);
                    self.op(O::GetElem, place);
                }
            }
            Node::PrivateDot(object, name, maybe) => {
                let place = self.temp();
                self.expr(object);
                self.maybe(maybe);
                self.store(place);
                self.load_name(name);
                self.op(O::GetPrivate, place);
            }
            Node::SuperDot(name) => {
                let this = self.temp();
                self.load_this();
                self.store(this);
                self.constant(name);
                self.op(O::GetSuper, this);
            }
            Node::SuperIndex(key) => {
                let this = self.temp();
                self.load_this();
                self.store(this);
                self.expr(key);
                self.op(O::GetSuper, this);
            }
            Node::PrivateIn(name, object) => {
                let place = self.expr_temp(object);
                self.load_name(name);
                self.op(O::HasPrivate, place);
            }
            Node::Chain(value) => {
                let (nothing, end) = (self.label(), self.label());
                self.chains.push(nothing);
                self.expr(value);
                self.chains.pop();
                self.jump(O::Jump, end);
                self.bind(nothing);
                self.op0(O::Undef);
                self.bind(end);
            }
            Node::Seq(list) => {
                let items = tree.items(list);
                items[..items.len() - 1].iter().for_each(|id| self.effect(*id));
                self.expr(items[items.len() - 1]);
            }
            Node::Yield(value) => {
                if value == 0 { self.op0(O::Undef) } else { self.expr(value) }
                if self.meta.flags & ASYNC != 0 {
                    self.op0(O::Await);
                }
                self.op0(O::Yield);
                self.after_yield();
            }
            Node::YieldAll(value) => self.yield_all(value),
            Node::Await(value) => {
                self.expr(value);
                self.op0(O::Await);
            }
            Node::Import(what) => {
                self.expr(what);
                self.op0(O::Import);
            }
            Node::Default(..) => self.fail("Invalid shorthand property initializer"),
            _ => self.fail("Unknown expression"),
        }
        self.free = free;
    }
    /// После остановки генератора: продолжить (место после перехода) или закончить, если его попросили `return()`.
    fn after_yield(&mut self) {
        let go_on = self.label();
        self.target(go_on);
        self.exit(Exit::Return);
        self.bind(go_on);
    }
    fn yield_all(&mut self, value: Id) {
        let state = self.temps(3);
        self.expr(value);
        self.op(if self.meta.flags & ASYNC != 0 { O::IterateAsync } else { O::Iterate }, state);
        let received = self.temp();
        let mode = self.temp();
        self.op0(O::Undef);
        self.store(received);
        self.op(O::Small, 0);
        self.store(mode);
        let (again, done, finish) = (self.label(), self.label(), self.label());
        self.bind(again);
        // Передать тому, кого обходим, то, что прислали нам: следующее значение, ошибку или просьбу закончить.
        self.op(O::Delegate, state);
        self.unit(received as u16);
        self.target(finish);
        if self.meta.flags & ASYNC != 0 {
            self.op0(O::Await);
        }
        self.op(O::DelegateUnpack, state);
        self.target(done);
        self.op(O::YieldRaw, mode);
        self.store(received);
        self.jump(O::Jump, again);
        self.bind(finish);
        self.exit(Exit::Return);
        self.bind(done);
        let go_on = self.label();
        self.op(O::JumpNot, mode);
        self.unit(2);
        self.target(go_on);
        self.exit(Exit::Return);
        self.bind(go_on);
    }
    fn maybe(&mut self, maybe: bool) {
        if maybe {
            match self.chains.last() {
                Some(end) => self.jump(O::JumpNullish, *end),
                None => self.fail("Invalid optional chain"),
            }
        }
    }
    /// Запомнить, где в тексте этот вызов: пригодится для сообщения об ошибке.
    fn place(&mut self, id: Id) {
        if self.vm.places
            && let Ok(at) = self.tree.places.binary_search_by_key(&id, |place| place.0)
        {
            let (_, from, to) = self.tree.places[at];
            self.code.places.push((self.code.ops.len() as u32, from, to));
        }
    }
    fn unary(&mut self, op: Op, value: Id) {
        match (op, self.tree.node(value)) {
            (Op::TypeOf | Op::Delete, Node::Name(name)) if !self.crossed(name).is_empty() => {
                let objects = self.crossed(name);
                let (found, end) = (self.ask(&objects, name), self.label());
                if op == Op::Delete {
                    self.op0(O::True);
                } else if self.find(name).0 == Loc::Global {
                    self.named(O::TypeofGlobal, 0, name);
                } else {
                    self.load_name(name);
                    self.op0(O::Typeof);
                }
                self.jump(O::Jump, end);
                self.bind(found);
                if op == Op::Delete {
                    let name = self.value(name);
                    self.op0(O::DeleteField);
                    self.unit(name);
                } else {
                    self.named(O::GetField, 0, name);
                    self.op0(O::Typeof);
                }
                self.bind(end);
                return;
            }
            (Op::TypeOf, Node::Name(name)) if self.find(name).0 == Loc::Global => {
                self.named(O::TypeofGlobal, 0, name);
                return;
            }
            (Op::Delete, Node::Chain(inner)) => {
                let (nothing, end) = (self.label(), self.label());
                self.chains.push(nothing);
                self.unary(Op::Delete, inner);
                self.chains.pop();
                self.jump(O::Jump, end);
                self.bind(nothing);
                self.op0(O::True);
                self.bind(end);
                return;
            }
            (Op::Delete, Node::Dot(object, name, maybe)) => {
                self.expr(object);
                self.maybe(maybe);
                let name = self.value(name);
                self.op(O::DeleteField, (self.meta.flags & STRICT != 0) as u8);
                self.unit(name);
                return;
            }
            (Op::Delete, Node::Index(object, key, maybe)) => {
                let place = self.temp();
                self.expr(object);
                self.maybe(maybe);
                self.store(place);
                self.expr(key);
                self.op(O::DeleteElem, place);
                self.unit((self.meta.flags & STRICT != 0) as u16);
                return;
            }
            (Op::Delete, _) => {
                self.effect(value);
                self.op0(O::True);
                return;
            }
            (Op::Not, _) => {
                self.expr(value);
                self.op0(O::Not);
                return;
            }
            _ => {}
        }
        self.expr(value);
        self.op0(match op {
            Op::BitNot => O::BitNot,
            Op::Minus => O::Minus,
            Op::Plus => O::Plus,
            Op::TypeOf => O::Typeof,
            _ => O::Undef,
        });
    }
    #[rustfmt::skip]
    fn action(op: Op) -> O {
        match op {
            Op::Add => O::Add, Op::Sub => O::Sub, Op::Mul => O::Mul, Op::Div => O::Div, Op::Mod => O::Mod, Op::Pow => O::Pow, Op::Shl => O::Shl,
            Op::Sar => O::Sar, Op::Shr => O::Shr, Op::BitAnd => O::BitAnd, Op::BitOr => O::BitOr, Op::BitXor => O::BitXor, Op::Lt => O::Lt,
            Op::Gt => O::Gt, Op::Le => O::Le, Op::Ge => O::Ge, Op::Eq => O::Eq, Op::Ne => O::Ne, Op::StrictEq => O::StrictEq,
            Op::StrictNe => O::StrictNe, Op::In => O::In, Op::InstanceOf => O::InstanceOf,
            _ => O::Error,
        }
    }
    fn binary(&mut self, op: Op, left: Id, right: Id) {
        if matches!(op, Op::And | Op::Or | Op::Nullish) {
            let end = self.label();
            self.expr(left);
            self.jump([O::JumpFalse, O::JumpTrue, O::JumpNotNullish][op as usize - Op::And as usize], end);
            self.expr(right);
            self.bind(end);
            return;
        }
        if let (Op::Add | Op::Sub, Node::Int(number @ -127..=127)) = (op, self.tree.node(right)) {
            self.expr(left);
            if op == Op::Sub {
                // Вычитание всегда числовое, а сложение может оказаться склейкой строк.
                self.op0(O::ToNumeric);
                self.op(O::AddSmall, -number as i8 as u8);
            } else {
                self.op(O::AddSmall, number as i8 as u8);
            }
            return;
        }
        let place = self.operand(left, &[right]);
        self.expr(right);
        self.op(Self::action(op), place);
    }
    /// Место, куда пишут: объект и ключ в регистрах.
    fn update(&mut self, op: Op, first: bool, target: Id) {
        if let (Some(register), Node::Name(name)) = (self.register_of(target), self.tree.node(target))
            && !matches!(self.find(name).2, VarKind::Const | VarKind::Own)
        {
            if !first {
                self.load(register);
                self.op0(O::ToNumeric);
                let old = self.temp();
                self.store(old);
                self.op(if op == Op::Add { O::Inc } else { O::Dec }, register);
                self.load(old);
                return;
            }
            self.op(if op == Op::Add { O::Inc } else { O::Dec }, register);
            return;
        }
        let place = self.temps(3);
        self.reference(target, place);
        self.load_reference(target, place);
        self.op0(O::ToNumeric);
        let old = self.temp();
        self.store(old);
        self.op(if op == Op::Add { O::Inc } else { O::Dec }, old);
        if first {
            self.store_reference(target, place);
            return;
        }
        // Inc изменил и регистр: прежнее значение вычислим обратно.
        let new = self.temp();
        self.store(new);
        self.op(if op == Op::Add { O::Dec } else { O::Inc }, old);
        self.load(new);
        self.store_reference(target, place);
        self.load(old);
    }
    /// Вычислить объект и ключ того, куда будем писать: `place` — объект, `place + 1` — ключ.
    fn reference(&mut self, target: Id, place: u8) {
        match self.tree.node(target) {
            Node::Name(_) => {}
            Node::Dot(object, ..) => {
                self.expr(object);
                self.store(place);
            }
            Node::Index(object, key, _) => {
                self.expr(object);
                self.store(place);
                self.expr(key);
                self.store(place + 1);
            }
            Node::PrivateDot(object, name, _) => {
                self.expr(object);
                self.store(place);
                self.load_name(name);
                self.store(place + 1);
            }
            Node::SuperDot(name) => {
                self.load_this();
                self.store(place);
                self.constant(name);
                self.store(place + 1);
            }
            Node::SuperIndex(key) => {
                self.load_this();
                self.store(place);
                self.expr(key);
                self.store(place + 1);
            }
            _ => self.fail("Invalid assignment target"),
        }
    }
    fn load_reference(&mut self, target: Id, place: u8) {
        match self.tree.node(target) {
            Node::Name(name) => self.read_name(name),
            Node::Dot(_, name, _) => self.named(O::LoadField, place, name),
            Node::Index(..) => {
                self.load(place + 1);
                self.op0(O::ToKey);
                self.store(place + 1);
                self.op(O::GetElem, place);
            }
            Node::PrivateDot(..) => {
                self.load(place + 1);
                self.op(O::GetPrivate, place);
            }
            _ => {
                self.load(place + 1);
                self.op(O::GetSuper, place);
            }
        }
    }
    /// Записать `A`. После записи `A` не изменилось.
    fn store_reference(&mut self, target: Id, place: u8) {
        match self.tree.node(target) {
            Node::Name(name) => self.store_name(name, Into::Assign),
            Node::Dot(_, name, _) => self.named(O::SetField, place, name),
            Node::Index(..) => {
                self.op(O::SetElem, place);
                self.unit(place as u16 + 1);
            }
            Node::PrivateDot(..) => {
                self.op(O::SetPrivate, place);
                self.unit(place as u16 + 1);
            }
            _ => {
                self.op(O::SetSuper, place);
                self.unit(place as u16 + 1);
            }
        }
    }
    fn assign(&mut self, op: Op, target: Id, value: Id) {
        if op == Op::None {
            match self.tree.node(target) {
                Node::Name(name) => {
                    self.expr(value);
                    self.store_name(name, Into::Assign);
                }
                Node::Dot(object, name, _) => {
                    let place = self.operand(object, &[value]);
                    self.expr(value);
                    self.named(O::SetField, place, name);
                }
                Node::Index(object, key, _) => {
                    let place = self.operand(object, &[key, value]);
                    let key = self.operand(key, &[value]);
                    self.expr(value);
                    self.op(O::SetElem, place);
                    self.unit(key as u16);
                }
                Node::ArrayPat(_) | Node::ObjectPat(_) => {
                    let whole = self.expr_temp(value);
                    self.assign_to(target, Into::Assign);
                    self.load(whole);
                }
                _ => {
                    let place = self.temps(2);
                    self.reference(target, place);
                    self.expr(value);
                    self.store_reference(target, place);
                }
            }
            return;
        }
        let place = self.temps(2);
        self.reference(target, place);
        self.load_reference(target, place);
        if matches!(op, Op::And | Op::Or | Op::Nullish) {
            let end = self.label();
            self.jump([O::JumpFalse, O::JumpTrue, O::JumpNotNullish][op as usize - Op::And as usize], end);
            self.expr(value);
            self.store_reference(target, place);
            self.bind(end);
            return;
        }
        let left = self.temp();
        self.store(left);
        self.expr(value);
        self.op(Self::action(op), left);
        self.store_reference(target, place);
    }
    /// Разложить `A` по образцу.
    fn assign_to(&mut self, target: Id, into: Into) {
        let tree = self.tree;
        let free = self.free;
        match tree.node(target) {
            Node::Name(name) => self.store_name(name, into),
            Node::Default(target, value) => {
                let had = self.label();
                self.jump(O::JumpDefined, had);
                self.expr(value);
                self.bind(had);
                self.assign_to(target, into);
            }
            Node::ObjectPat(list) => {
                let from = self.temp();
                self.store(from);
                let items = tree.items(list);
                let rest = items.iter().any(|item| matches!(tree.node(*item), Node::Spread(_)));
                if items.is_empty() || rest {
                    // Разложить undefined или null нельзя, даже если ничего не берут.
                    let key = self.vm.empty;
                    self.named(O::LoadField, from, key);
                }
                let taken = if rest { Some(self.temp()) } else { None };
                if let Some(taken) = taken {
                    self.op0(O::NewArray);
                    self.store(taken);
                }
                for item in items {
                    let free = self.free;
                    match tree.node(*item) {
                        Node::Prop(_, key, value) => {
                            // Цель вычисляется раньше, чем берётся значение, но заметно это лишь с функциями get: не усложняем.
                            match tree.node(key) {
                                Node::Str(name) if taken.is_none() => self.named(O::LoadField, from, name),
                                _ => {
                                    let place = self.temp();
                                    self.key(key);
                                    self.store(place);
                                    if let Some(taken) = taken {
                                        self.op(O::Push, taken);
                                        self.load(place);
                                    }
                                    self.op(O::GetElem, from);
                                }
                            }
                            self.assign_to(value, into);
                        }
                        Node::Spread(target) => {
                            self.load(taken.unwrap_or(0));
                            self.op(O::Rest, from);
                            self.assign_to(target, into);
                        }
                        _ => self.fail("Invalid destructuring target"),
                    }
                    self.free = free;
                }
            }
            Node::ArrayPat(list) => {
                let state = self.temps(3);
                self.op(O::Iterate, state);
                let done = self.temp();
                self.op0(O::False);
                self.store(done);
                for item in tree.items(list) {
                    let free = self.free;
                    if let Node::Spread(target) = tree.node(*item) {
                        self.load(done);
                        self.op(O::Collect, state);
                        self.assign_to(target, into);
                        self.op0(O::True);
                        self.store(done);
                        break;
                    }
                    // Обход мог кончиться раньше: дальше везде undefined.
                    let (over, go) = (self.label(), self.label());
                    self.load(done);
                    self.jump(O::JumpTrue, over);
                    self.op(O::Next, state);
                    let ended = self.label();
                    self.target(ended);
                    self.jump(O::Jump, go);
                    self.bind(ended);
                    self.op0(O::True);
                    self.store(done);
                    self.bind(over);
                    self.op0(O::Undef);
                    self.bind(go);
                    if *item != 0 {
                        self.assign_to(*item, into);
                    }
                    self.free = free;
                }
                let end = self.label();
                self.load(done);
                self.jump(O::JumpTrue, end);
                self.op(O::Close, state);
                self.bind(end);
            }
            _ => {
                let value = self.temp();
                self.store(value);
                let place = self.temps(2);
                self.reference(target, place);
                self.load(value);
                self.store_reference(target, place);
            }
        }
        self.free = free;
    }

    // ───────── Вызовы ─────────

    /// Функция в `place`, её `this` — в `place + 1`. `plain` — можно оставить `this` незаписанным. Ответ: записан ли он.
    fn callee(&mut self, callee: Id, place: u8, plain: bool) -> bool {
        match self.tree.node(callee) {
            // Функцию нашли в объекте `with`: он и станет её `this`.
            Node::Name(name) if !self.crossed(name).is_empty() => {
                let objects = self.crossed(name);
                let (found, end) = (self.ask(&objects, name), self.label());
                self.load_name(name);
                self.store(place);
                self.op0(O::Undef);
                self.store(place + 1);
                self.jump(O::Jump, end);
                self.bind(found);
                self.store(place + 1);
                self.named(O::GetField, 0, name);
                self.store(place);
                self.bind(end);
            }
            Node::Dot(object, name, maybe) => {
                if !maybe && let Some(register) = self.register_of(object) {
                    self.op(O::Move, place + 1);
                    self.unit(register as u16);
                    self.named(O::LoadField, register, name);
                } else {
                    self.expr(object);
                    self.maybe(maybe);
                    self.store(place + 1);
                    self.named(O::GetField, 0, name);
                }
                self.store(place);
            }
            Node::Index(object, key, maybe) => {
                self.expr(object);
                self.maybe(maybe);
                self.store(place + 1);
                self.expr(key);
                self.op(O::GetElem, place + 1);
                self.store(place);
            }
            Node::PrivateDot(object, name, maybe) => {
                self.expr(object);
                self.maybe(maybe);
                self.store(place + 1);
                self.load_name(name);
                self.op(O::GetPrivate, place + 1);
                self.store(place);
            }
            Node::SuperDot(_) | Node::SuperIndex(_) => {
                self.expr(callee);
                self.store(place);
                self.load_this();
                self.store(place + 1);
            }
            // (a?.b)() — this остаётся a.
            Node::Chain(inner) if matches!(self.tree.node(inner), Node::Dot(..) | Node::Index(..)) => {
                let (nothing, end) = (self.label(), self.label());
                self.chains.push(nothing);
                self.callee(inner, place, false);
                self.chains.pop();
                self.jump(O::Jump, end);
                self.bind(nothing);
                self.op0(O::Undef);
                self.store(place);
                self.bind(end);
            }
            _ => {
                self.expr(callee);
                self.store(place);
                if plain {
                    return false;
                }
                self.op0(O::Undef);
                self.store(place + 1);
            }
        }
        true
    }
    fn wants_array(&self, args: List) -> bool {
        let items = self.tree.items(args);
        items.len() > 40 || items.iter().any(|id| matches!(self.tree.node(*id), Node::Spread(_)))
    }
    /// Параметры — в регистры подряд. Ответ — сколько их.
    fn args(&mut self, args: List) -> u16 {
        let tree = self.tree;
        for item in tree.items(args) {
            self.expr_temp(*item);
        }
        tree.items(args).len() as u16
    }
    fn args_array(&mut self, args: List) {
        self.array(args);
    }
    fn call(&mut self, id: Id, callee: Id, args: List, maybe: bool) {
        let place = self.temps(2);
        let array = self.wants_array(args);
        let with_this = self.callee(callee, place, !array);
        if maybe {
            self.load(place);
            self.maybe(true);
        }
        if array {
            self.args_array(args);
            self.place(id);
            self.op(O::CallArray, place);
            return;
        }
        let count = self.args(args);
        self.place(id);
        self.op(if with_this { O::Call } else { O::CallPlain }, place);
        self.unit(count);
    }
    fn super_call(&mut self, args: List) {
        let (running, target) = (self.temp(), self.temp());
        for (name, op, place) in [(N::home, O::Running, running), (N::new_target, O::NewTarget, target)] {
            if self.meta.flags & ARROW != 0 { self.load_name(self.vm.n(name)) } else { self.op0(op) }
            self.store(place);
        }
        let place = self.temps(2);
        self.load(running);
        self.op0(O::SuperParent);
        self.store(place);
        if self.wants_array(args) {
            let list = self.temp();
            self.args_array(args);
            self.store(list);
            self.load(target);
            self.op(O::ConstructArray, place);
            self.unit(list as u16);
        } else {
            let count = self.args(args);
            self.load(target);
            self.op(O::Construct, place);
            self.unit(count);
        }
        // Теперь `this` есть. Второй раз super() вызвать нельзя.
        let this = self.temp();
        self.store(this);
        let name = self.vm.n(N::this);
        let (loc, depth, ..) = self.find(name);
        if self.meta.flags & ARROW == 0 {
            self.load(this);
            self.store(0);
        }
        if let Loc::Slot(slot) = loc {
            self.load(this);
            self.op(O::StoreScope, depth);
            self.unit(slot);
        }
        self.load(running);
        self.op(O::InitFields, this);
        self.load(this);
    }

    // ───────── Литералы ─────────

    fn array(&mut self, list: List) {
        let place = self.temp();
        self.op(O::NewArray, self.tree.items(list).len().min(255) as u8);
        self.store(place);
        for item in self.tree.items(list) {
            match self.tree.node(*item) {
                Node::None => self.op(O::PushHole, place),
                Node::Spread(value) => {
                    self.expr(value);
                    self.op(O::SpreadArray, place);
                }
                _ => {
                    self.expr(*item);
                    self.op(O::Push, place);
                }
            }
        }
        self.load(place);
    }
    /// Имя свойства в `A`.
    fn key(&mut self, key: Id) {
        match self.tree.node(key) {
            Node::Computed(value) => {
                self.expr(value);
                self.op0(O::ToKey);
            }
            Node::Name(name) => self.load_name(name),
            _ => self.expr(key),
        }
    }
    fn object(&mut self, list: List) {
        let tree = self.tree;
        let place = self.temp();
        let items = tree.items(list);
        let plain = items.iter().filter(|item| matches!(tree.node(**item), Node::Prop(Kind::Value | Kind::Method, ..))).count();
        self.op(O::NewObject, plain.min(30) as u8);
        self.store(place);
        for item in items {
            let free = self.free;
            let Node::Prop(kind, key, value) = tree.node(*item) else { continue };
            match (kind, tree.node(key)) {
                (Kind::Spread, _) => {
                    self.expr(value);
                    self.op(O::CopyProps, place);
                }
                (Kind::Proto, _) => {
                    self.expr(value);
                    self.op(O::SetProto, place);
                }
                (Kind::Value, Node::Str(name)) => {
                    self.expr(value);
                    self.named(O::InitField, place, name);
                }
                (Kind::Value, _) => {
                    let name = self.temp();
                    self.key(key);
                    self.store(name);
                    self.expr(value);
                    if self.is_unnamed(value) {
                        self.op(O::NameIt, name);
                    }
                    self.op(O::InitElem, place);
                    self.unit(name as u16);
                }
                _ => {
                    let Node::Func(start) = tree.node(value) else { continue };
                    self.key(key);
                    self.method(place, start, kind as u32 | ENUMERABLE);
                }
            }
            self.free = free;
        }
        self.load(place);
    }
    /// Метод объекта в регистре `place`; имя — в `A`.
    fn method(&mut self, place: u8, start: u32, bits: u32) {
        let info = self.info(start);
        self.op(O::Method, place);
        self.unit(info);
        self.unit(bits as u16);
    }
    fn template_object(&mut self, cooked: List, raws: List) -> Value {
        self.code.about.keep = true;
        let tree = self.tree;
        let (cooked_array, raw_array) = (self.vm.new_array(), self.vm.new_array());
        for (list, array) in [(cooked, cooked_array), (raws, raw_array)] {
            for item in tree.items(list) {
                let value = if let Node::Str(value) = tree.node(*item) { value } else { Value::UNDEF };
                self.vm.push(array, value);
            }
        }
        self.vm.restrict(raw_array.0, W | C);
        let name = self.vm.n(N::raw);
        self.vm.put(cooked_array, name, raw_array, 0);
        self.vm.restrict(cooked_array.0, W | C);
        cooked_array
    }
    fn class(&mut self, at: u32) {
        let tree = self.tree;
        let class = tree.classes[at as usize];
        let place = self.temps(2); // конструктор и прототип
        self.enter(class.scope);
        let privates: Vec<Value> = tree.vars(class.scope).iter().map(|var| var.name).collect();
        for name in privates {
            let text = self.vm.key_text(name);
            if text.starts_with('#') {
                let about = self.vm.new_symbol(name, crate::value::PRIVATE);
                // Каждое выполнение класса заводит новое закрытое имя: `Symbol` в постоянных — только образец.
                self.constant(about);
                self.op0(O::ToKey);
                self.store_name(name, Into::Declare(VarKind::Const));
            }
        }
        if class.parent == 0 { self.op0(O::Hole) } else { self.expr(class.parent) }
        let meta = match self.script.meta(class.constructor) {
            Some(meta) => Meta { name: class.name, from: class.from, ..meta },
            None => Meta {
                start: class.from,
                end: class.to,
                from: class.from,
                free: 0,
                frees: 0,
                flags: CONSTRUCTOR | IMPLIED | STRICT | if class.parent != 0 { DERIVED } else { 0 },
                length: 0,
                name: class.name,
            },
        };
        // У конструктора своё описание: зовут его как класс, и текст его — весь класс.
        let own = if self.again.is_none() {
            self.vm.own_metas.push((meta, class.to));
            OWN | (self.vm.own_metas.len() as u32 - 1)
        } else {
            0
        };
        let info = self.info_of(own, meta.flags);
        self.op(O::Class, place);
        self.unit(info);
        for item in tree.items(class.members) {
            let free = self.free;
            match tree.node(*item) {
                Node::Member(bits, key, start) => {
                    let target = if bits & 8 != 0 { place } else { place + 1 };
                    if bits & 16 != 0 && bits & 8 == 0 {
                        // Закрытый метод: функция ждёт в скрытой переменной, новым объектам её поставят «поля».
                        let Node::Name(name) = tree.node(key) else { continue };
                        let text = format!("%{}{}", ['?', 'g', 's', 'm'][(bits & 3) as usize], self.vm.key_text(name));
                        let hidden = self.vm.name(&text);
                        let info = self.info(start);
                        self.op(O::MethodClosure, target);
                        self.unit(info);
                        self.store_name(hidden, Into::Declare(VarKind::Const));
                    } else {
                        self.key(key);
                        self.method(target, start, bits & 0xF);
                    }
                }
                Node::Field(place, key) if key != 0 => {
                    self.key(key);
                    let Node::Name(hidden) = tree.node(place) else { continue };
                    self.store_name(hidden, Into::Declare(VarKind::Const));
                }
                _ => {}
            }
            self.free = free;
        }
        // Имя класса внутри него самого.
        if class.name != Value::UNDEF && tree.vars(class.scope).iter().any(|var| var.name == class.name) {
            self.load(place);
            self.store_name(class.name, Into::Declare(VarKind::Const));
        }
        if class.fields != NOWHERE {
            let info = self.info(class.fields);
            self.op(O::SetFields, place);
            self.unit(info);
        }
        if class.statics != NOWHERE {
            let info = self.info(class.statics);
            let call = self.temps(2);
            self.op(O::MethodClosure, place);
            self.unit(info);
            self.store(call);
            self.op(O::Move, call + 1);
            self.unit(place as u16);
            self.op(O::Call, call);
            self.unit(0);
        }
        self.load(place);
        self.leave();
    }
}
/// Метод литерала виден при переборе, метод класса — нет.
pub const ENUMERABLE: u32 = 64;

impl Vm {
    /// Перевести функцию, если этого ещё не сделали.
    pub fn compile(&mut self, id: u32) -> Res<()> {
        // Перевод лежит не в куче скриптов, и она о нём не знает. Места мало — пусть на ближайшей остановке займётся уборкой, а если нет
        // и на сам перевод, скрипт дальше не пойдёт.
        let room = (self.hooks.room)();
        if room < crate::LAST {
            self.heap.full = true;
            if room < crate::LAST / 4 {
                self.over = true;
                return Err(crate::STOP);
            }
        }
        match self.draft(id) {
            Ok(draft) => {
                self.set_code(id, draft.pack());
                Ok(())
            }
            Err(why) => Err(self.syntax_error(&why)),
        }
    }
    pub(crate) fn set_code(&mut self, id: u32, code: Packed) {
        self.code_bytes += code.bytes();
        self.functions[id as usize].code = Some(code);
    }
    fn draft(&mut self, id: u32) -> core::result::Result<Draft, String> {
        let info = &self.functions[id as usize];
        let (script_id, env, born) = (info.script as u32, info.env, info.born);
        let meta = self.meta(id);
        if meta.flags & IMPLIED != 0 {
            return Ok(implied_constructor(meta));
        }
        let script = self.scripts[script_id as usize].script.clone();
        let function = if meta.flags & PROGRAM != 0 {
            // Главную функцию скрипта выбросили и позвали опять: такого не бывает, она исполняется один раз.
            return Err("The script has already been executed".into());
        } else {
            // Полям класса нужна и скобка перед ними.
            let from = (meta.start as usize).saturating_sub(1);
            let text = script.text.part(&mut self.shelf, from, meta.end as usize);
            crate::parse::Parser::function(self, &script, crate::lex::Source::new(&text, from), meta).map_err(|fail| fail.why)?
        };
        let again = (born != FuncInfo::NEW).then(|| self.births.get(born as usize).copied().unwrap_or_default());
        let (draft, first) = compile(self, script, script_id, meta, env, &function, again)?;
        if again.is_none() {
            self.functions[id as usize].born = match first {
                Some(first) => {
                    self.births.push(first);
                    self.births.len() as u32 - 1
                }
                None => FuncInfo::NONE,
            };
        }
        Ok(draft)
    }
    /// Какие вызовы есть в функции и где они в тексте. Нужно редко, только для сообщения об ошибке, поэтому не хранится.
    pub fn places_of(&mut self, id: u32) -> &[(u32, u32, u32)] {
        if self.meta(id).flags & PROGRAM != 0 {
            return &self.scripts[self.functions[id as usize].script as usize].places;
        }
        let at = match self.places_seen.iter().position(|one| one.0 == id) {
            Some(at) => at,
            None => {
                self.places = true;
                let draft = self.draft(id);
                self.places = false;
                if self.places_seen.len() >= 8 {
                    self.places_seen.remove(0);
                }
                self.places_seen.push((id, draft.map(|draft| draft.places).unwrap_or_default()));
                self.places_seen.len() - 1
            }
        };
        &self.places_seen[at].1
    }
    /// Сжать, а если они есть на диске и памяти мало — забыть тексты скриптов, прочитанных не меньше `age` уборок мусора назад.
    pub fn pack_scripts(&mut self, age: u32) {
        use crate::packed::{BLOCK, Packed, Store};
        let tight = (self.hooks.room)() < crate::TIGHT;
        for info in &mut self.scripts {
            if info.born + age > self.heap.collections || info.script.text.len() < BLOCK {
                continue;
            }
            // Если скрипт сейчас кто-то читает, он подождёт следующего раза.
            let Some(script) = Rc::get_mut(&mut info.script) else { continue };
            let next = match &script.text {
                // С диска текст читается в десятки раз дольше, чем разворачивается, поэтому из памяти уходим, только когда её мало.
                Store::Whole(_) | Store::Packed(_) if tight && info.kept != 0 => Store::Away(info.kept, script.text.len()),
                Store::Whole(text) => Store::Packed(Packed::new(text)),
                _ => continue,
            };
            script.text = next;
        }
    }
    /// Забыть перевод функций, которых давно не звали: понадобятся — переведутся снова. Звать, когда ни одна функция не работает.
    pub fn rest(&mut self) {
        if !self.frames.is_empty() || self.rested == self.heap.collections {
            return;
        }
        self.rested = self.heap.collections;
        self.pack_scripts(PACKED_AFTER);
        // Когда памяти мало, уборки идут часто, и счёт по ним выбрасывал бы то, что звали секунду назад. Поэтому ещё смотрим на часы.
        let now = (self.hooks.now)();
        if now - self.rested_at < REST_EVERY && !self.is_short() {
            return;
        }
        self.rested_at = now;
        for id in 0..self.functions.len() {
            let info = &mut self.functions[id];
            let Some(code) = &info.code else { continue };
            if info.idle < IDLE || code.keep {
                info.idle = info.idle.saturating_add(1);
                continue;
            }
            self.code_bytes -= code.bytes();
            info.code = None;
        }
    }
}
/// Сжать тексты скриптов через столько уборок мусора после загрузки: сначала скрипт читают много, потом почти не трогают.
const PACKED_AFTER: u32 = 3;
/// После стольких уборок мусора без единого вызова перевод функции выбрасывается.
const IDLE: u8 = 2;
/// А считаем уборки не чаще, чем раз в столько миллисекунд.
const REST_EVERY: f64 = 1500.0;
/// Конструктор, которого в тексте нет: `constructor(...args) { super(...args); }` или пустой.
fn implied_constructor(meta: Meta) -> Draft {
    let about = About { registers: 8, locals: 1, params: 0, flags: meta.flags, extras: (meta.flags & DERIVED != 0) as u8, ..About::default() };
    let mut code = Draft { about, ..Draft::default() };
    let mut put = |op: O, register: u8, units: &[u16]| {
        code.ops.push(op as u16 | (register as u16) << 8);
        code.ops.extend_from_slice(units);
    };
    if meta.flags & DERIVED != 0 {
        put(O::RestArguments, 1, &[]);
        put(O::Store, 1, &[]);
        put(O::Running, 0, &[]);
        put(O::Store, 2, &[]);
        put(O::SuperParent, 0, &[]);
        put(O::Store, 3, &[]);
        put(O::NewTarget, 0, &[]);
        put(O::ConstructArray, 3, &[1]);
        put(O::Store, 0, &[]);
        put(O::Load, 2, &[]);
        put(O::InitFields, 0, &[]);
        put(O::Load, 0, &[]);
        put(O::Return, 0, &[]);
    } else {
        put(O::Running, 0, &[]);
        put(O::InitFields, 0, &[]);
        put(O::Undef, 0, &[]);
        put(O::Return, 0, &[]);
    }
    code
}
