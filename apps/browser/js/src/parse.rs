//! Разбор программы.
//!
//! Он бывает двух видов, а код один.
//!
//! ПЕРВОЕ ЧТЕНИЕ идёт по всему скрипту. Каждую вложенную функцию разборщик разбирает полностью — иначе не найти ни ошибок, ни её
//! конца, — записывает о ней [`Meta`] и тут же выбрасывает её дерево. В `Meta` главное — какие имена функция берёт снаружи.
//!
//! ЧТЕНИЕ ОДНОЙ ФУНКЦИИ — когда её впервые вызвали. Теперь дерево нужно, а вложенные функции — нет: разборщик перепрыгивает их,
//! потому что знает, где каждая кончается.
//!
//! Зачем нужны имена, взятые снаружи. Переменная, которой пользуется только своя функция, живёт в регистре. А если её видит
//! вложенная, она должна пережить вызов и лежит в куче. Какая где — надо знать до перевода в команды.
use crate::{Vm, lex::*, modules::Links, packed::Store, strings::N, tree::*, value::Value};
use alloc::{format, vec::Vec};

/// Обращение к имени, для которого ещё не нашлось объявления.
#[derive(Clone, Copy)]
struct Ref {
    name: Value,
    captured: bool,
    order: u32,
}
struct Open {
    refs: usize,
    vars: Vec<Var>,
    function: bool,
}
/// Скрипт: текст и всё, что узнали о функциях при первом чтении.
#[derive(Default)]
pub struct Script {
    pub text: Store,
    pub url: alloc::string::String,
    metas: Vec<Kept>,
    odd: Vec<Meta>,
    pub free: Vec<Value>,
}
impl Script {
    pub fn learn(&mut self, metas: &[Meta]) {
        self.metas = metas.iter().map(|meta| Kept::new(meta, &mut self.odd)).collect();
    }
    /// Сколько функций в скрипте.
    pub fn functions(&self) -> usize {
        self.metas.len()
    }
    /// Описание по номеру.
    pub fn at(&self, at: usize) -> Meta {
        self.metas[at].open(&self.odd)
    }
    pub fn names(&self) -> impl Iterator<Item = Value> {
        self.metas.iter().map(|meta| meta.name)
    }
    /// Номер описания функции, которая начинается в этом месте текста.
    pub fn find(&self, start: u32) -> Option<usize> {
        self.metas.binary_search_by_key(&start, |meta| meta.start).ok()
    }
    pub fn meta(&self, start: u32) -> Option<Meta> {
        self.find(start).map(|at| self.at(at))
    }
}
/// Разобранная функция: всё, что нужно для перевода в команды.
pub struct Function {
    pub tree: Tree,
    pub params: List,
    pub body: List,
    pub scope: u32,
}

pub struct Parser<'a> {
    pub vm: &'a mut Vm,
    lex: Lexer<'a>,
    token: Token,
    /// Конец предыдущего слова.
    before: usize,
    script: &'a Script,
    /// Первое чтение: складываем сведения сюда.
    scan: bool,
    metas: Vec<Meta>,
    free: Vec<Value>,
    pub tree: Tree,
    refs: Vec<Ref>,
    order: u32,
    open: Vec<Open>,
    /// Признаки функций, внутри которых мы сейчас.
    flags: Vec<u32>,
    /// В этом месте `in` — не действие, а часть `for (x in …)`.
    no_in: bool,
    depth: u32,
    /// Что модуль берёт у других и что отдаёт.
    links: Links,
}
/// Вложенность, на которой разбор останавливается, чтобы не кончился стек процессора.
const DEEPEST: u32 = 400;

const STATIC: u32 = 8;
const HIDDEN: u32 = 16;

impl<'a> Parser<'a> {
    fn new(vm: &'a mut Vm, script: &'a Script, text: Source<'a>, at: usize, scan: bool) -> Parser<'a> {
        Parser {
            vm,
            lex: Lexer { text, at },
            token: START,
            before: at,
            script,
            scan,
            metas: Vec::new(),
            free: Vec::new(),
            tree: Tree::default(),
            refs: Vec::new(),
            order: 0,
            open: Vec::new(),
            flags: Vec::new(),
            no_in: false,
            depth: 0,
            links: Links::default(),
        }
    }
    /// Первое чтение скрипта. Ответ — дерево верхнего уровня и сведения о функциях.
    pub fn program(vm: &'a mut Vm, script: &'a Script, text: &'a [u8], module: bool) -> Parsed<(Function, Meta, Vec<Meta>, Vec<Value>, Links)> {
        let mut me = Parser::new(vm, script, Source::new(text, 0), 0, true);
        me.flags.push(if module { PROGRAM | MODULE | STRICT } else { PROGRAM });
        me.open_scope(true);
        if text.starts_with(b"#!") {
            me.lex.skip_line();
        }
        me.advance()?;
        let body = me.statements(T::End, true)?;
        let flags = me.flags[0];
        let mut left = Vec::new();
        let scope = me.close_scope(&mut left);
        let meta = me.new_meta(0, 0, flags, 0, Value::UNDEF, left);
        let mut metas = core::mem::take(&mut me.metas);
        metas.retain(|other| other.flags & PROGRAM == 0);
        crate::order::sort_by_key(&mut metas, |meta| meta.start);
        let meta = Meta { end: text.len() as u32, ..meta };
        Ok((Function { tree: me.tree, params: 0, body, scope }, meta, metas, me.free, me.links))
    }
    /// Чтение одной функции ради её дерева. `text` — та часть скрипта, где она стоит.
    pub fn function(vm: &'a mut Vm, script: &'a Script, text: Source<'a>, meta: Meta) -> Parsed<Function> {
        let mut me = Parser::new(vm, script, text, meta.start as usize, false);
        me.flags.push(meta.flags);
        me.open_scope(true);
        me.advance()?;
        let (params, body);
        if meta.flags & (FIELDS | STATICS) != 0 {
            params = 0;
            if meta.flags & STATICS != 0 {
                me.lex.at = meta.start as usize - 1; // место static-полей — на байт дальше самой скобки
                me.advance()?;
            }
            let mut class = ClassNode {
                name: Value::UNDEF,
                parent: 0,
                scope: 0,
                members: 0,
                constructor: NOWHERE,
                fields: NOWHERE,
                statics: NOWHERE,
                from: 0,
                to: 0,
            };
            body = me.class_body(&mut class, meta.flags & (FIELDS | STATICS))?;
        } else {
            if meta.flags & ARROW != 0 && me.token.kind != T::LParen {
                let name = me.take_name()?;
                me.declare(name, VarKind::Param);
                let node = me.tree.add(Node::Name(name));
                params = me.tree.list(&[node]);
            } else {
                params = me.params()?.0;
            }
            if meta.flags & ARROW != 0 {
                me.expect(T::Arrow)?;
            }
            if meta.flags & SHORT != 0 {
                let value = me.assignment()?;
                let node = me.tree.add(Node::Return(value));
                body = me.tree.list(&[node]);
            } else {
                me.expect(T::LBrace)?;
                body = me.statements(T::RBrace, true)?;
            }
        }
        if meta.flags & NAMED != 0 {
            me.own_name(meta.name);
        }
        me.implied(meta.flags);
        let scope = me.close_scope(&mut Vec::new());
        Ok(Function { tree: me.tree, params, body, scope })
    }

    // ───────── Слова ─────────

    fn advance(&mut self) -> Parsed<()> {
        self.before = self.token.to.max(self.before);
        if self.tree.lost {
            return self.fail("The script is too big");
        }
        self.lex.next(self.vm, &mut self.token)
    }
    fn is(&self, kind: T) -> bool {
        self.token.kind == kind
    }
    fn eat(&mut self, kind: T) -> Parsed<bool> {
        if self.token.kind != kind {
            return Ok(false);
        }
        self.advance()?;
        Ok(true)
    }
    fn expect(&mut self, kind: T) -> Parsed<()> {
        if self.token.kind != kind { self.unexpected() } else { self.advance() }
    }
    fn unexpected<X>(&self) -> Parsed<X> {
        if self.is(T::End) {
            return self.fail("Unexpected end of input");
        }
        let word = core::str::from_utf8(&self.lex.text[self.token.from..self.token.to.min(self.token.from + 40)]).unwrap_or("");
        self.fail(&format!("Unexpected token '{word}'"))
    }
    fn fail<X>(&self, why: &str) -> Parsed<X> {
        Err(Fail::new(self.token.from, why.into()))
    }
    /// Обычное имя, которое что-то значит только в этом месте: `of`, `get`, `async`.
    fn is_name(&self, name: N) -> bool {
        self.token.kind == T::Name && !self.token.escaped && self.token.value == self.vm.n(name)
    }
    /// Следующее слово, не сходя с места.
    fn peek(&mut self) -> Parsed<Token> {
        let at = self.lex.at;
        let mut next = START;
        let done = self.lex.next(self.vm, &mut next);
        self.lex.at = at;
        done.map(|()| next)
    }
    fn semicolon(&mut self) -> Parsed<()> {
        if self.eat(T::Semi)? || self.token.line || matches!(self.token.kind, T::RBrace | T::End) {
            return Ok(());
        }
        self.unexpected()
    }
    fn take_name(&mut self) -> Parsed<Value> {
        if !self.is(T::Name) {
            return self.unexpected();
        }
        let name = self.token.value;
        self.advance()?;
        Ok(name)
    }
    fn now(&self) -> u32 {
        *self.flags.last().unwrap_or(&0)
    }
    /// Встретилось `await`. На верхнем уровне модуля это значит, что и сам модуль — функция, которая умеет ждать.
    fn waits(&mut self) {
        if let Some(flags) = self.flags.last_mut() {
            *flags |= ASYNC;
        }
    }
    fn strict(&self) -> bool {
        self.now() & STRICT != 0
    }

    // ───────── Области видимости ─────────

    fn open_scope(&mut self, function: bool) {
        self.open.push(Open { refs: self.refs.len(), vars: Vec::new(), function });
    }
    fn refer(&mut self, name: Value, captured: bool) {
        self.refs.push(Ref { name, captured, order: self.order });
        self.order += 1;
    }
    fn declare(&mut self, name: Value, kind: VarKind) {
        let at = if kind == VarKind::Var { self.open.iter().rposition(|scope| scope.function).unwrap_or(0) } else { self.open.len() - 1 };
        let order = self.order;
        let vars = &mut self.open[at].vars;
        // `var` дважды — одно и то же; повтор ищем только в небольших областях, в больших разберёт close_scope.
        if kind == VarKind::Var && vars.len() < 64 && vars.iter().any(|var| var.name == name) {
            return;
        }
        vars.push(Var { name, kind, captured: false, early: false, at: order });
    }
    /// Область кончилась: обращения к её именам нашли своё объявление, остальные достаются области снаружи.
    /// У функции оставшиеся имена складываются в `left`, каждое один раз.
    fn close_scope(&mut self, left: &mut Vec<Value>) -> u32 {
        let Open { refs, mut vars, function } = self.open.pop().unwrap_or(Open { refs: 0, vars: Vec::new(), function: true });
        let mut order: Vec<u32> = Vec::new();
        if vars.len() > 12 {
            order = (0..vars.len() as u32).collect();
            crate::order::sort_by_key(&mut order, |at| vars[*at as usize].name.0);
        }
        // Имя, объявленное дважды, должно находиться одно и то же: первое в списке.
        if vars.len() > 1 {
            let mut gone = Vec::new();
            for index in 0..vars.len() {
                let first = place(&vars, &order, vars[index].name).unwrap_or(index);
                if first != index {
                    let kind = vars[index].kind;
                    if vars[first].kind == VarKind::Var && kind != VarKind::Var {
                        vars[first].kind = kind;
                    }
                    gone.push(index);
                }
            }
            if !gone.is_empty() {
                let mut index = 0;
                vars.retain(|_| {
                    index += 1;
                    gone.binary_search(&(index - 1)).is_err()
                });
                order = (0..vars.len() as u32).collect();
                crate::order::sort_by_key(&mut order, |at| vars[*at as usize].name.0);
            }
        }
        let mut to = refs;
        for from in refs..self.refs.len() {
            let one = self.refs[from];
            match place(&vars, &order, one.name) {
                Some(at) => {
                    vars[at].captured |= one.captured;
                    vars[at].early |= !one.captured && one.order < vars[at].at;
                }
                None => {
                    self.refs[to] = one;
                    to += 1;
                }
            }
        }
        self.refs.truncate(to);
        if function {
            left.extend(self.refs.drain(refs..).map(|one| one.name));
            crate::order::sort_by_key(left, |name| name.0);
            left.dedup();
        }
        let from = self.tree.vars.len() as u32;
        self.tree.scopes.push(Scope { from, count: vars.len() as u32 });
        self.tree.vars.extend(vars);
        self.tree.scopes.len() as u32 - 1
    }
    /// Имена, которые есть у каждой обычной функции, но объявлять их стоит, только если ими пользуются.
    fn implied(&mut self, flags: u32) {
        if flags & ARROW != 0 {
            return;
        }
        let from = self.open.last().map_or(0, |scope| scope.refs);
        for (name, kind) in
            [(N::arguments, VarKind::Arguments), (N::this, VarKind::This), (N::new_target, VarKind::NewTarget), (N::home, VarKind::Running)]
        {
            let name = self.vm.n(name);
            if self.refs[from..].iter().any(|one| one.name == name) && !self.open.last().is_some_and(|scope| scope.vars.iter().any(|var| var.name == name)) {
                self.declare(name, kind);
            }
        }
    }
    fn own_name(&mut self, name: Value) {
        let from = self.open.last().map_or(0, |scope| scope.refs);
        let taken = self.open.last().is_some_and(|scope| scope.vars.iter().any(|var| var.name == name));
        if !taken && self.refs[from..].iter().any(|one| one.name == name) {
            self.declare(name, VarKind::Own);
        }
    }

    // ───────── Функции ─────────

    fn new_meta(&mut self, start: usize, from: usize, flags: u32, length: u32, name: Value, left: Vec<Value>) -> Meta {
        let meta = Meta {
            start: start as u32,
            end: self.before as u32,
            from: from as u32,
            free: self.free.len() as u32,
            frees: left.len() as u32,
            flags,
            length,
            name,
        };
        self.free.extend(left);
        self.metas.push(meta);
        meta
    }
    /// Функция известна с первого чтения: взять её имена и перейти за её конец.
    fn jump(&mut self, start: usize) -> Parsed<u32> {
        let Some(meta) = self.script.meta(start as u32) else { return self.fail("Unexpected function") };
        self.pull(&meta);
        self.lex.at = meta.end as usize;
        self.before = meta.end as usize;
        self.token.to = meta.end as usize;
        self.advance()?;
        Ok(start as u32)
    }
    fn pull(&mut self, meta: &Meta) {
        for at in meta.free..meta.free + meta.frees {
            self.refer(self.script.free[at as usize], true);
        }
    }
    /// Параметры и тело. Стоим на открывающей скобке параметров.
    fn function_rest(&mut self, flags: u32, from: usize, name: Value) -> Parsed<u32> {
        let start = self.token.from;
        if !self.scan {
            return self.jump(start);
        }
        let mark = self.tree.mark();
        self.flags.push(flags | self.now() & STRICT);
        self.open_scope(true);
        let no_in = core::mem::replace(&mut self.no_in, false);
        let (_, length) = self.params()?;
        self.expect(T::LBrace)?;
        self.statements(T::RBrace, true)?;
        self.no_in = no_in;
        let flags = self.flags.pop().unwrap_or(0);
        if flags & NAMED != 0 {
            self.own_name(name);
        }
        self.finish(flags, start, from, length, name);
        self.tree.back(mark);
        Ok(start as u32)
    }
    fn finish(&mut self, flags: u32, start: usize, from: usize, length: u32, name: Value) {
        self.implied(flags);
        let mut left = Vec::new();
        self.close_scope(&mut left);
        left.iter().for_each(|name| self.refer(*name, true));
        self.new_meta(start, from, flags, length, name, left);
    }
    fn params(&mut self) -> Parsed<(List, u32)> {
        self.expect(T::LParen)?;
        let (mut items, mut length, mut counting) = (Vec::new(), 0, true);
        while !self.is(T::RParen) {
            let rest = self.eat(T::Dots)?;
            let mut target = self.binding(VarKind::Param)?;
            if rest {
                target = self.tree.add(Node::Spread(target));
                counting = false;
            } else if self.eat(T::Assign)? {
                let value = self.assignment()?;
                self.hint(value, target);
                target = self.tree.add(Node::Default(target, value));
                counting = false;
            }
            length += counting as u32;
            items.push(target);
            if !self.eat(T::Comma)? {
                break;
            }
        }
        self.expect(T::RParen)?;
        Ok((self.tree.list(&items), length))
    }
    /// Стрелочная функция. Параметры уже прочитаны как выражение: только теперь стало ясно, что это были они.
    fn arrow(&mut self, params: &[Id], refs: usize, start: usize, from: usize, flags: u32) -> Parsed<Id> {
        // `super` мог встретиться в параметрах, когда ещё не было ясно, что это стрелочная функция.
        self.flags.push(ARROW | flags | self.now() & (STRICT | SUPER));
        self.open.push(Open { refs, vars: Vec::new(), function: true });
        let (mut length, mut counting) = (0, true);
        for param in params {
            self.pattern(*param)?;
            self.declare_pattern(*param, VarKind::Param);
            counting &= !matches!(self.tree.node(*param), Node::Default(..) | Node::Spread(_));
            length += counting as u32;
        }
        // Имена в самих параметрах — объявления, а не обращения выше объявления.
        if let Some(scope) = self.open.last_mut() {
            scope.vars.iter_mut().for_each(|var| var.at = 0);
        }
        self.expect(T::Arrow)?;
        let no_in = self.no_in;
        if self.is(T::LBrace) {
            self.no_in = false;
            self.advance()?;
            self.statements(T::RBrace, true)?;
        } else {
            self.assignment()?;
            *self.flags.last_mut().unwrap_or(&mut 0) |= SHORT;
        }
        self.no_in = no_in;
        let flags = self.flags.pop().unwrap_or(0);
        self.finish(flags, start, from, length, Value::UNDEF);
        Ok(self.tree.add(Node::Func(start as u32)))
    }
    /// Безымянная функция получает имя того, чему её присваивают.
    fn hint(&mut self, value: Id, target: Id) {
        let name = match self.tree.node(target) {
            Node::Name(name) | Node::Str(name) => name,
            _ => return,
        };
        self.name_it(value, name);
    }
    fn name_it(&mut self, value: Id, name: Value) {
        match self.tree.node(value) {
            Node::Func(start) if self.scan => {
                if let Some(meta) = self.metas.iter_mut().rev().find(|meta| meta.start == start)
                    && meta.name == Value::UNDEF
                {
                    meta.name = name;
                }
            }
            Node::Class(at) => {
                let class = &mut self.tree.classes[at as usize];
                if class.name == Value::UNDEF {
                    class.name = name;
                }
            }
            _ => {}
        }
    }
    fn function_expression(&mut self, from: usize, flags: u32) -> Parsed<Id> {
        // стоим на слове function
        self.advance()?;
        let mut flags = flags;
        if self.eat(T::Star)? {
            flags |= GENERATOR;
        }
        let mut name = Value::UNDEF;
        if !self.is(T::LParen) {
            name = self.take_name()?;
            flags |= NAMED;
        }
        let start = self.function_rest(flags, from, name)?;
        Ok(self.tree.add(Node::Func(start)))
    }
    fn function_declaration(&mut self, from: usize, flags: u32) -> Parsed<Id> {
        self.advance()?;
        let flags = if self.eat(T::Star)? { flags | GENERATOR } else { flags };
        let name = if self.is(T::LParen) { self.vm.n(N::default) } else { self.take_name()? };
        let top = self.open.last().is_some_and(|scope| scope.function);
        self.declare(name, if top || !self.strict() { VarKind::Var } else { VarKind::Let });
        let start = self.function_rest(flags, from, name)?;
        Ok(self.tree.add(Node::FuncDecl(start, name)))
    }

    // ───────── Классы ─────────

    fn class(&mut self, declaration: bool) -> Parsed<Id> {
        let from = self.token.from;
        self.advance()?;
        let was = self.now();
        *self.flags.last_mut().unwrap_or(&mut 0) |= STRICT;
        let mut name = Value::UNDEF;
        if self.is(T::Name) {
            name = self.take_name()?;
        }
        if declaration {
            if name == Value::UNDEF {
                name = self.vm.n(N::default);
            }
            self.declare(name, VarKind::Class);
        }
        self.open_scope(false);
        if name != Value::UNDEF {
            self.declare(name, VarKind::Const);
        }
        let parent = if self.eat(T::Extends)? { self.left_side()? } else { 0 };
        let mut class =
            ClassNode { name, parent, scope: 0, members: 0, constructor: NOWHERE, fields: NOWHERE, statics: NOWHERE, from: from as u32, to: 0 };
        class.members = self.class_body(&mut class, 0)?;
        class.to = self.before as u32;
        class.scope = self.close_scope(&mut Vec::new());
        if let Some(flags) = self.flags.last_mut() {
            *flags = was;
        }
        self.tree.classes.push(class);
        let at = self.tree.classes.len() as u32 - 1;
        Ok(self.tree.add(if declaration { Node::ClassDecl(at) } else { Node::Class(at) }))
    }
    /// Тело класса. `mode` 0 — сам класс: методы и вычисляемые имена. `FIELDS` и `STATICS` — только начальные значения полей:
    /// они собраны в отдельную функцию, и тело класса ради них читается ещё раз.
    fn class_body(&mut self, class: &mut ClassNode, mode: u32) -> Parsed<List> {
        let body = self.token.from;
        self.expect(T::LBrace)?;
        let mut members = Vec::new();
        // Имена, которыми пользуются начальные значения: обычных полей и static.
        let mut used: [Vec<Value>; 2] = [Vec::new(), Vec::new()];
        let mut present = [false; 2];
        let mut ordinal = 0;
        while !self.is(T::RBrace) {
            if self.eat(T::Semi)? {
                continue;
            }
            ordinal += 1;
            let from = self.token.from;
            let (mut fixed, mut kind, mut flags) = (0, Kind::Method, METHOD);
            if self.is_name(N::static_) && !matches!(self.peek()?.kind, T::LParen | T::Assign | T::Semi | T::RBrace) {
                self.advance()?;
                fixed = 1;
                if self.is(T::LBrace) {
                    present[1] = true;
                    let mark = self.tree.mark();
                    if mode == STATICS {
                        self.open_scope(false);
                        self.advance()?;
                        let list = self.statements(T::RBrace, false)?;
                        let scope = self.close_scope(&mut Vec::new());
                        members.push(self.tree.add(Node::Block(scope, list)));
                    } else {
                        self.aside(&mut used[1], |me| {
                            me.advance()?;
                            me.statements(T::RBrace, false)?;
                            Ok(())
                        })?;
                        self.tree.back(mark);
                    }
                    continue;
                }
            }
            if self.is_name(N::async_) {
                let next = self.peek()?;
                if !next.line && !matches!(next.kind, T::LParen | T::Assign | T::Semi | T::RBrace) {
                    self.advance()?;
                    flags |= ASYNC;
                }
            }
            if self.eat(T::Star)? {
                flags |= GENERATOR;
            }
            if (self.is_name(N::get) || self.is_name(N::set)) && !matches!(self.peek()?.kind, T::LParen | T::Assign | T::Semi | T::RBrace) && !self.peek()?.line {
                kind = if self.is_name(N::get) { Kind::Get } else { Kind::Set };
                self.advance()?;
            }
            let mark = self.refs.len();
            let private = self.is(T::Private).then_some(self.token.value);
            let key = self.property_name()?;
            let bits = kind as u32 | if fixed == 1 { STATIC } else { 0 } | if private.is_some() { HIDDEN } else { 0 };
            if self.is(T::LParen) {
                let constructor = fixed == 0 && self.tree.node(key) == Node::Str(self.vm.n(N::constructor)) && kind == Kind::Method;
                let mut name = match self.tree.node(key) {
                    Node::Str(name) => name,
                    Node::Int(number) => self.vm.key_string(Value::int(number)),
                    _ => Value::UNDEF,
                };
                if constructor {
                    flags = CONSTRUCTOR | if class.parent != 0 { DERIVED } else { 0 };
                    name = class.name;
                } else if kind != Kind::Method && name != Value::UNDEF {
                    let text = format!("{} {}", if kind == Kind::Get { "get" } else { "set" }, self.vm.key_text(name));
                    name = self.vm.name(&text);
                }
                let start = self.function_rest(flags, if constructor { class.from as usize } else { from }, name)?;
                if let Some(name) = private
                    && fixed == 0
                {
                    // Закрытый метод объекта ставит функция полей, а сам он лежит в скрытой переменной класса.
                    let hidden = self.hidden_name(kind, name);
                    present[0] = true;
                    if mode == 0 {
                        self.declare(hidden, VarKind::Const);
                        self.declare(name, VarKind::Const);
                        used[0].extend([hidden, name]);
                    } else if mode == FIELDS {
                        self.refs.truncate(mark);
                        self.refer(hidden, false);
                        self.refer(name, false);
                        members.push(self.tree.add(Node::Install(hidden)));
                    }
                }
                if mode != 0 {
                    if private.is_none() || fixed == 1 || mode != FIELDS {
                        self.refs.truncate(mark);
                    }
                    continue;
                }
                if private.is_some() && fixed == 1 {
                    self.declare(private.unwrap_or(Value::UNDEF), VarKind::Const);
                }
                if constructor {
                    class.constructor = start;
                    // Текст конструктора для toString — весь класс.
                } else {
                    members.push(self.tree.add(Node::Member(bits, key, start)));
                }
                continue;
            }
            // Поле.
            present[fixed] = true;
            let computed = matches!(self.tree.node(key), Node::Computed(_));
            let hidden = if computed { self.vm.name(&format!("%k{ordinal}")) } else { Value::UNDEF };
            if mode == 0 {
                if computed {
                    self.declare(hidden, VarKind::Const);
                    let place = self.tree.add(Node::Name(hidden));
                    members.push(self.tree.add(Node::Field(place, key)));
                    used[fixed].push(hidden);
                }
                if let Some(name) = private {
                    self.declare(name, VarKind::Const);
                    used[fixed].push(name);
                    members.push(self.tree.add(Node::Field(key, 0))); // завести закрытое имя
                }
            }
            let mine = mode == if fixed == 1 { STATICS } else { FIELDS };
            if mine {
                self.refs.truncate(mark);
                let key = if computed {
                    self.refer(hidden, false);
                    self.tree.add(Node::Name(hidden))
                } else {
                    if let Some(name) = private {
                        self.refer(name, false);
                    }
                    key
                };
                let value = if self.eat(T::Assign)? { self.assignment()? } else { 0 };
                self.hint(value, key);
                members.push(self.tree.add(Node::Field(key, value)));
            } else {
                if mode != 0 {
                    self.refs.truncate(mark);
                }
                if self.eat(T::Assign)? {
                    let mark = self.tree.mark();
                    self.aside(&mut used[fixed], |me| {
                        let value = me.assignment()?;
                        me.hint(value, key);
                        Ok(())
                    })?;
                    self.tree.back(mark);
                }
            }
            self.semicolon()?;
        }
        let end = self.token.to;
        self.before = end;
        if mode == 0 {
            for (index, flag) in [(0, FIELDS), (1, STATICS)] {
                if !present[index] {
                    continue;
                }
                let start = body + index;
                if self.scan {
                    let mut left = core::mem::take(&mut used[index]);
                    crate::order::sort_by_key(&mut left, |name| name.0);
                    left.dedup();
                    left.iter().for_each(|name| self.refer(*name, true));
                    let meta = self.new_meta(start, body, flag | METHOD | STRICT, 0, Value::UNDEF, left);
                    debug_assert!(meta.start == start as u32);
                } else if let Some(meta) = self.script.meta(start as u32) {
                    self.pull(&meta);
                }
                if index == 0 { class.fields = start as u32 } else { class.statics = start as u32 }
            }
        }
        self.advance()?;
        Ok(self.tree.list(&members))
    }
    fn hidden_name(&mut self, kind: Kind, name: Value) -> Value {
        let mark = match kind {
            Kind::Get => 'g',
            Kind::Set => 's',
            _ => 'm',
        };
        let text = format!("%{mark}{}", self.vm.key_text(name));
        self.vm.name(&text)
    }
    /// Прочитать кусок так, будто он тело отдельной функции, и собрать имена, которые он берёт снаружи.
    fn aside(&mut self, used: &mut Vec<Value>, work: impl FnOnce(&mut Self) -> Parsed<()>) -> Parsed<()> {
        self.flags.push(METHOD | STRICT);
        self.open_scope(true);
        work(self)?;
        self.implied(METHOD);
        self.close_scope(used);
        self.flags.pop();
        Ok(())
    }

    // ───────── Команды ─────────

    fn statements(&mut self, end: T, directives: bool) -> Parsed<List> {
        let mut items = Vec::new();
        let mut directives = directives;
        while !self.is(end) {
            if self.is(T::End) {
                return self.unexpected();
            }
            if directives {
                directives = self.is(T::Str);
                if directives && !self.token.escaped && self.lex.text[self.token.from + 1..].starts_with(b"use strict") && self.token.to - self.token.from == 12 {
                    *self.flags.last_mut().unwrap_or(&mut 0) |= STRICT;
                }
            }
            let one = self.statement()?;
            if self.tree.node(one) != Node::Empty {
                items.push(one);
            }
        }
        if end != T::End {
            self.before = self.token.to;
            self.advance()?;
        }
        Ok(self.tree.list(&items))
    }
    fn block(&mut self) -> Parsed<Id> {
        self.expect(T::LBrace)?;
        self.open_scope(false);
        let list = self.statements(T::RBrace, false)?;
        let scope = self.close_scope(&mut Vec::new());
        Ok(self.tree.add(Node::Block(scope, list)))
    }
    fn statement(&mut self) -> Parsed<Id> {
        self.deeper()?;
        let node = self.statement_here();
        self.depth -= 1;
        node
    }
    fn deeper(&mut self) -> Parsed<()> {
        self.depth += 1;
        if self.depth > DEEPEST { self.fail("The program is nested too deeply") } else { Ok(()) }
    }
    fn statement_here(&mut self) -> Parsed<Id> {
        let from = self.token.from;
        let node = match { self.token.kind } {
            T::LBrace => return self.block(),
            T::Semi => {
                self.advance()?;
                Node::Empty
            }
            T::Var => return self.variables(VarKind::Var),
            T::Const => return self.variables(VarKind::Const),
            T::Function => return self.function_declaration(from, 0),
            T::Class => return self.class(true),
            T::If => {
                self.advance()?;
                let test = self.in_parens()?;
                let yes = self.statement()?;
                let no = if self.eat(T::Else)? { self.statement()? } else { 0 };
                Node::If(test, yes, no)
            }
            T::For => return self.for_loop(),
            T::While => {
                self.advance()?;
                let test = self.in_parens()?;
                Node::While(test, self.statement()?)
            }
            T::Do => {
                self.advance()?;
                let body = self.statement()?;
                self.expect(T::While)?;
                let test = self.in_parens()?;
                self.eat(T::Semi)?;
                Node::DoWhile(body, test)
            }
            T::Return => {
                self.advance()?;
                let value = if self.is(T::Semi) || self.is(T::RBrace) || self.is(T::End) || self.token.line { 0 } else { self.expression()? };
                self.semicolon()?;
                Node::Return(value)
            }
            T::Break | T::Continue => {
                let kind = self.token.kind;
                self.advance()?;
                let label = if self.is(T::Name) && !self.token.line { self.take_name()? } else { Value::UNDEF };
                self.semicolon()?;
                if kind == T::Break { Node::Break(label) } else { Node::Continue(label) }
            }
            T::Throw => {
                self.advance()?;
                if self.token.line {
                    return self.fail("Illegal newline after throw");
                }
                let value = self.expression()?;
                self.semicolon()?;
                Node::Throw(value)
            }
            T::Try => {
                self.advance()?;
                let body = self.block()?;
                let (mut scope, mut param, mut handler, mut last) = (0, 0, 0, 0);
                if self.eat(T::Catch)? {
                    self.open_scope(false);
                    if self.eat(T::LParen)? {
                        param = self.binding(VarKind::Catch)?;
                        self.expect(T::RParen)?;
                    }
                    handler = self.block()?;
                    scope = self.close_scope(&mut Vec::new());
                }
                if self.eat(T::Finally)? {
                    last = self.block()?;
                }
                if handler == 0 && last == 0 {
                    return self.fail("Missing catch or finally after try");
                }
                Node::Try(self.tree.list(&[body, scope, param, handler, last]))
            }
            T::Switch => {
                self.advance()?;
                let value = self.in_parens()?;
                self.expect(T::LBrace)?;
                self.open_scope(false);
                let mut items = alloc::vec![0, value];
                while !self.eat(T::RBrace)? {
                    let test = if self.eat(T::Default)? {
                        0
                    } else {
                        self.expect(T::Case)?;
                        self.expression()?
                    };
                    self.expect(T::Colon)?;
                    let mut body = Vec::new();
                    while !matches!(self.token.kind, T::Case | T::Default | T::RBrace) {
                        body.push(self.statement()?);
                    }
                    let list = self.tree.list(&body);
                    items.push(self.tree.add(Node::Case(test, list)));
                }
                items[0] = self.close_scope(&mut Vec::new());
                Node::Switch(self.tree.list(&items))
            }
            T::Debugger => {
                self.advance()?;
                self.semicolon()?;
                Node::Empty
            }
            T::With => {
                if self.strict() {
                    return self.fail("Strict mode code may not include a with statement");
                }
                self.advance()?;
                let object = self.in_parens()?;
                self.open_scope(false);
                let hidden = self.vm.n(N::with_);
                self.declare(hidden, VarKind::With);
                let body = self.statement()?;
                let scope = self.close_scope(&mut Vec::new());
                // Объект понадобится и функциям, созданным внутри, поэтому место ему — в куче.
                if let Some(hidden) = self.tree.vars.last_mut() {
                    hidden.captured = true;
                }
                Node::With(scope, object, body)
            }
            T::Import if !matches!(self.peek()?.kind, T::LParen | T::Dot) => {
                self.import_names()?;
                Node::Empty
            }
            T::Export => return self.export_names(),
            T::Name => {
                if self.is_name(N::async_) {
                    let next = self.peek()?;
                    if next.kind == T::Function && !next.line {
                        self.advance()?;
                        return self.function_declaration(from, ASYNC);
                    }
                }
                if self.is_name(N::let_) && matches!(self.peek()?.kind, T::Name | T::LBrace | T::LBracket) {
                    return self.variables(VarKind::Let);
                }
                if self.peek()?.kind == T::Colon {
                    let label = self.take_name()?;
                    self.advance()?;
                    let body = self.statement()?;
                    return Ok(self.tree.add(Node::Label(label, body)));
                }
                let value = self.expression()?;
                self.semicolon()?;
                Node::Expr(value)
            }
            _ => {
                let value = self.expression()?;
                self.semicolon()?;
                Node::Expr(value)
            }
        };
        Ok(self.tree.add(node))
    }

    // ───────── Модули ─────────

    /// `import` и `export` стоят только на верхнем уровне модуля.
    fn at_top(&mut self, what: &str) -> Parsed<()> {
        if self.now() & MODULE == 0 || self.open.len() != 1 {
            return self.fail(if what == "import" { "Cannot use import statement outside a module" } else { "Unexpected token 'export'" });
        }
        self.advance()
    }
    /// Имя, под которым переменную отдают: им может быть и слово языка, и строка.
    fn outer_name(&mut self) -> Parsed<Value> {
        let name = self.token.value;
        let name = match self.token.kind {
            T::Str => self.vm.string_key(name),
            kind if kind == T::Name || kind.is_word() => name,
            _ => return self.unexpected(),
        };
        self.advance()?;
        Ok(name)
    }
    fn word(&mut self, name: N) -> Parsed<()> {
        if !self.is_name(name) {
            return self.unexpected();
        }
        self.advance()
    }
    /// Адрес соседа и то, что бывает за ним: `with {type: "json"}`. Ответ — номер в списке соседей.
    fn neighbour(&mut self) -> Parsed<u32> {
        if !self.is(T::Str) {
            return self.unexpected();
        }
        let text = self.vm.chars(self.token.value).text();
        self.advance()?;
        if self.eat(T::With)? {
            self.expect(T::LBrace)?;
            while !self.eat(T::RBrace)? {
                self.outer_name()?;
                self.expect(T::Colon)?;
                if !self.is(T::Str) {
                    return self.unexpected();
                }
                self.advance()?;
                if !self.is(T::RBrace) {
                    self.expect(T::Comma)?;
                }
            }
        }
        self.semicolon()?;
        let wants = &mut self.links.wants;
        let at = wants.iter().position(|want| **want == *text).unwrap_or_else(|| {
            wants.push(text.into());
            wants.len() - 1
        });
        Ok(at as u32)
    }
    fn import_names(&mut self) -> Parsed<()> {
        self.at_top("import")?;
        let mut names = Vec::new();
        if !self.is(T::Str) {
            let mut more = true;
            if self.is(T::Name) {
                names.push((self.vm.n(N::default), self.take_name()?));
                more = self.eat(T::Comma)?;
            }
            if more && self.eat(T::Star)? {
                self.word(N::as_)?;
                names.push((Value::UNDEF, self.take_name()?));
            } else if more {
                self.expect(T::LBrace)?;
                while !self.eat(T::RBrace)? {
                    let plain = self.is(T::Name);
                    let name = self.outer_name()?;
                    let local = if self.is_name(N::as_) {
                        self.advance()?;
                        self.take_name()?
                    } else if plain {
                        name
                    } else {
                        return self.unexpected();
                    };
                    names.push((name, local));
                    if !self.is(T::RBrace) {
                        self.expect(T::Comma)?;
                    }
                }
            }
            self.word(N::from)?;
        }
        let from = self.neighbour()?;
        self.links.imports.extend(names.into_iter().map(|(name, local)| (from, name, local)));
        Ok(())
    }
    fn export_names(&mut self) -> Parsed<Id> {
        self.at_top("export")?;
        let default = self.vm.n(N::default);
        match { self.token.kind } {
            T::Star => {
                self.advance()?;
                let mut under = Value::UNDEF;
                if self.is_name(N::as_) {
                    self.advance()?;
                    under = self.outer_name()?;
                }
                self.word(N::from)?;
                let from = self.neighbour()?;
                self.links.again.push((from, Value::UNDEF, under));
            }
            T::LBrace => {
                self.advance()?;
                let mut names = Vec::new();
                while !self.eat(T::RBrace)? {
                    let local = self.outer_name()?;
                    let mut name = local;
                    if self.is_name(N::as_) {
                        self.advance()?;
                        name = self.outer_name()?;
                    }
                    names.push((name, local));
                    if !self.is(T::RBrace) {
                        self.expect(T::Comma)?;
                    }
                }
                if self.is_name(N::from) {
                    self.advance()?;
                    let from = self.neighbour()?;
                    self.links.again.extend(names.into_iter().map(|(name, local)| (from, local, name)));
                } else {
                    self.semicolon()?;
                    self.links.exports.extend(names);
                }
            }
            T::Default => {
                self.advance()?;
                let from = self.token.from;
                let next = self.peek()?;
                let node = match { self.token.kind } {
                    T::Function => self.function_declaration(from, 0)?,
                    T::Name if self.is_name(N::async_) && next.kind == T::Function && !next.line => {
                        self.advance()?;
                        self.function_declaration(from, ASYNC)?
                    }
                    T::Class => return self.export_class(true),
                    _ => {
                        // Значение без имени кладём в переменную `default`: своей такой быть не может, это слово языка.
                        let value = self.assignment()?;
                        self.semicolon()?;
                        self.declare(default, VarKind::Const);
                        let target = self.tree.add(Node::Name(default));
                        self.hint(value, target);
                        let one = self.tree.add(Node::Decl(target, value));
                        let list = self.tree.list(&[one]);
                        self.links.exports.push((default, default));
                        return Ok(self.tree.add(Node::Var(VarKind::Const, list)));
                    }
                };
                if let Node::FuncDecl(_, name) = self.tree.node(node) {
                    self.links.exports.push((default, name));
                }
                return Ok(node);
            }
            T::Class => return self.export_class(false),
            _ => {
                let node = self.statement()?;
                let mut names = Vec::new();
                match self.tree.node(node) {
                    Node::FuncDecl(_, name) => names.push(name),
                    Node::Var(_, list) => {
                        for at in 0..self.tree.items(list).len() {
                            if let Node::Decl(target, _) = self.tree.node(self.tree.items(list)[at]) {
                                self.names_in(target, &mut names);
                            }
                        }
                    }
                    _ => return self.unexpected(),
                }
                self.links.exports.extend(names.into_iter().map(|name| (name, name)));
                return Ok(node);
            }
        }
        Ok(self.tree.add(Node::Empty))
    }
    fn export_class(&mut self, default: bool) -> Parsed<Id> {
        // Имя класса — первое, что он объявляет.
        let mark = self.open[0].vars.len();
        let node = self.class(true)?;
        if let Some(name) = self.open[0].vars.get(mark).map(|var| var.name) {
            self.links.exports.push((if default { self.vm.n(N::default) } else { name }, name));
        }
        Ok(node)
    }
    /// Все имена, которые заводит образец: `{a, b: [c]}` — это a и c.
    fn names_in(&self, id: Id, names: &mut Vec<Value>) {
        match self.tree.node(id) {
            Node::Name(name) => names.push(name),
            Node::Default(target, _) | Node::Spread(target) | Node::Prop(_, _, target) => self.names_in(target, names),
            Node::ArrayPat(list) | Node::ObjectPat(list) => self.tree.items(list).iter().for_each(|one| self.names_in(*one, names)),
            _ => {}
        }
    }
    fn in_parens(&mut self) -> Parsed<Id> {
        self.expect(T::LParen)?;
        let value = self.expression()?;
        self.expect(T::RParen)?;
        Ok(value)
    }
    fn variables(&mut self, kind: VarKind) -> Parsed<Id> {
        let node = self.declarations(kind)?;
        self.semicolon()?;
        Ok(node)
    }
    fn declarations(&mut self, kind: VarKind) -> Parsed<Id> {
        self.advance()?;
        let mut items = Vec::new();
        loop {
            let target = self.binding(kind)?;
            let value = if self.eat(T::Assign)? { self.assignment()? } else { 0 };
            self.hint(value, target);
            items.push(self.tree.add(Node::Decl(target, value)));
            if !self.eat(T::Comma)? {
                break;
            }
        }
        let list = self.tree.list(&items);
        Ok(self.tree.add(Node::Var(kind, list)))
    }
    fn for_loop(&mut self) -> Parsed<Id> {
        self.advance()?;
        let wait = self.now() & (ASYNC | MODULE) != 0 && self.is_name(N::await_);
        if wait {
            self.waits();
            self.advance()?;
        }
        self.expect(T::LParen)?;
        self.open_scope(false);
        let kind = match { self.token.kind } {
            T::Var => Some(VarKind::Var),
            T::Const => Some(VarKind::Const),
            T::Name if self.is_name(N::let_) && matches!(self.peek()?.kind, T::Name | T::LBrace | T::LBracket) => Some(VarKind::Let),
            _ => None,
        };
        let mut init = 0;
        let was = core::mem::replace(&mut self.no_in, true);
        if let Some(kind) = kind {
            init = self.declarations(kind)?;
        } else if !self.is(T::Semi) {
            init = self.expression()?;
        }
        self.no_in = was;
        let each = if self.is(T::In) {
            Some(0)
        } else if self.is_name(N::of) {
            Some(1 + wait as u8)
        } else {
            None
        };
        if let Some(each) = each {
            self.advance()?;
            let target = match self.tree.node(init) {
                Node::Var(_, list) => match self.tree.node(self.tree.items(list)[0]) {
                    Node::Decl(target, _) => target,
                    _ => 0,
                },
                _ => {
                    self.pattern(init)?;
                    init
                }
            };
            let over = if each == 0 { self.expression()? } else { self.assignment()? };
            self.expect(T::RParen)?;
            let body = self.statement()?;
            let scope = self.close_scope(&mut Vec::new());
            let kind = kind.map_or(0, |kind| kind as u32 + 1);
            let list = self.tree.list(&[scope, kind, target, over, body]);
            return Ok(self.tree.add(Node::ForEach(each, list)));
        }
        self.expect(T::Semi)?;
        let test = if self.is(T::Semi) { 0 } else { self.expression()? };
        self.expect(T::Semi)?;
        let step = if self.is(T::RParen) { 0 } else { self.expression()? };
        self.expect(T::RParen)?;
        let body = self.statement()?;
        let scope = self.close_scope(&mut Vec::new());
        let list = self.tree.list(&[scope, init, test, step, body]);
        Ok(self.tree.add(Node::For(list)))
    }

    // ───────── Образцы ─────────

    /// Что объявляют: имя, `[a, b]` или `{a, b}`.
    fn binding(&mut self, kind: VarKind) -> Parsed<Id> {
        match { self.token.kind } {
            T::Name => {
                let name = self.take_name()?;
                self.declare(name, kind);
                Ok(self.tree.add(Node::Name(name)))
            }
            T::LBracket => {
                self.advance()?;
                let mut items = Vec::new();
                while !self.eat(T::RBracket)? {
                    if self.eat(T::Comma)? {
                        items.push(0);
                        continue;
                    }
                    let item = if self.eat(T::Dots)? {
                        let target = self.binding(kind)?;
                        self.tree.add(Node::Spread(target))
                    } else {
                        self.binding_default(kind)?
                    };
                    items.push(item);
                    if !self.is(T::RBracket) {
                        self.expect(T::Comma)?;
                    }
                }
                let list = self.tree.list(&items);
                Ok(self.tree.add(Node::ArrayPat(list)))
            }
            T::LBrace => {
                self.advance()?;
                let mut items = Vec::new();
                while !self.eat(T::RBrace)? {
                    let item = if self.eat(T::Dots)? {
                        let target = self.binding(kind)?;
                        self.tree.add(Node::Spread(target))
                    } else {
                        let named = self.is(T::Name).then_some(self.token.value);
                        let key = self.property_name()?;
                        let value = if self.eat(T::Colon)? {
                            self.binding_default(kind)?
                        } else {
                            let Some(name) = named else { return self.unexpected() };
                            self.declare(name, kind);
                            let target = self.tree.add(Node::Name(name));
                            self.default_for(target)?
                        };
                        self.tree.add(Node::Prop(Kind::Value, key, value))
                    };
                    items.push(item);
                    if !self.is(T::RBrace) {
                        self.expect(T::Comma)?;
                    }
                }
                let list = self.tree.list(&items);
                Ok(self.tree.add(Node::ObjectPat(list)))
            }
            _ => self.unexpected(),
        }
    }
    fn binding_default(&mut self, kind: VarKind) -> Parsed<Id> {
        let target = self.binding(kind)?;
        self.default_for(target)
    }
    fn default_for(&mut self, target: Id) -> Parsed<Id> {
        if !self.eat(T::Assign)? {
            return Ok(target);
        }
        let was = core::mem::replace(&mut self.no_in, false);
        let value = self.assignment()?;
        self.no_in = was;
        self.hint(value, target);
        Ok(self.tree.add(Node::Default(target, value)))
    }
    /// Выражение оказалось образцом: `[a, b] = …` прочитано как массив.
    fn pattern(&mut self, id: Id) -> Parsed<()> {
        let node = match self.tree.node(id) {
            Node::Array(list) => {
                for at in 0..self.tree.items(list).len() {
                    self.pattern(self.tree.items(list)[at])?;
                }
                Node::ArrayPat(list)
            }
            Node::Object(list) => {
                for at in 0..self.tree.items(list).len() {
                    match self.tree.node(self.tree.items(list)[at]) {
                        Node::Prop(Kind::Value | Kind::Proto, _, value) => self.pattern(value)?,
                        Node::Prop(Kind::Spread, _, value) => {
                            self.pattern(value)?;
                            let item = self.tree.items(list)[at];
                            self.tree.nodes[item as usize] = Node::Spread(value);
                        }
                        _ => return self.fail("Invalid destructuring assignment target"),
                    }
                }
                Node::ObjectPat(list)
            }
            Node::Assign(Op::None, target, value) => {
                self.pattern(target)?;
                Node::Default(target, value)
            }
            Node::Spread(target) => return self.pattern(target),
            Node::Default(target, _) => return self.pattern(target),
            Node::None | Node::Name(_) | Node::Dot(_, _, false) | Node::Index(_, _, false) | Node::PrivateDot(_, _, false) => return Ok(()),
            Node::SuperDot(_) | Node::SuperIndex(_) | Node::ArrayPat(_) | Node::ObjectPat(_) => return Ok(()),
            _ => return self.fail("Invalid assignment target"),
        };
        self.tree.nodes[id as usize] = node;
        Ok(())
    }
    fn declare_pattern(&mut self, id: Id, kind: VarKind) {
        match self.tree.node(id) {
            Node::Name(name) => self.declare(name, kind),
            Node::Default(target, _) | Node::Spread(target) | Node::Prop(_, _, target) => self.declare_pattern(target, kind),
            Node::ArrayPat(list) | Node::ObjectPat(list) => {
                for at in 0..self.tree.items(list).len() {
                    self.declare_pattern(self.tree.items(list)[at], kind);
                }
            }
            _ => {}
        }
    }

    // ───────── Выражения ─────────

    fn expression(&mut self) -> Parsed<Id> {
        let first = self.assignment()?;
        if !self.is(T::Comma) {
            return Ok(first);
        }
        let mut items = alloc::vec![first];
        while self.eat(T::Comma)? {
            items.push(self.assignment()?);
        }
        let list = self.tree.list(&items);
        Ok(self.tree.add(Node::Seq(list)))
    }
    fn assignment(&mut self) -> Parsed<Id> {
        self.deeper()?;
        let node = self.assignment_here();
        self.depth -= 1;
        node
    }
    fn assignment_here(&mut self) -> Parsed<Id> {
        if self.is(T::Name) {
            if self.now() & GENERATOR != 0 && self.is_name(N::yield_) {
                return self.yield_here();
            }
            let (from, refs) = (self.token.from, self.refs.len());
            // async x => …, async (x) => …
            if self.is_name(N::async_) {
                let next = self.peek()?;
                if !next.line && next.kind == T::Name {
                    self.advance()?;
                    let start = self.token.from;
                    if self.peek()?.kind != T::Arrow {
                        return self.unexpected();
                    }
                    return self.single_arrow(start, from, refs, ASYNC);
                }
                if !next.line && next.kind == T::LParen {
                    let start = next.from;
                    if !self.scan {
                        if self.script.meta(start as u32).is_some_and(|meta| meta.flags & ARROW != 0) {
                            let start = self.jump(start)?;
                            return Ok(self.tree.add(Node::Func(start)));
                        }
                    } else if self.closes_with_arrow(start) {
                        let mark = self.tree.mark();
                        self.advance()?;
                        let items = self.cover()?;
                        let node = self.arrow(&items, refs, start, from, ASYNC)?;
                        return Ok(self.keep(mark, node));
                    }
                }
            } else if self.peek_arrow() {
                return self.single_arrow(from, from, refs, 0);
            }
        }
        let (from, refs, mark) = (self.token.from, self.refs.len(), self.tree.mark());
        if self.is(T::LParen) {
            if !self.scan {
                if self.script.meta(from as u32).is_some_and(|meta| meta.flags & ARROW != 0) {
                    let start = self.jump(from)?;
                    return Ok(self.tree.add(Node::Func(start)));
                }
            } else if self.closes_with_arrow(from) {
                let items = self.cover()?;
                let node = self.arrow(&items, refs, from, from, 0)?;
                return Ok(self.keep(mark, node));
            }
        }
        let left = self.conditional()?;
        #[rustfmt::skip]
        let op = match { self.token.kind } {
            T::Assign => Op::None, T::AddTo => Op::Add, T::SubTo => Op::Sub, T::MulTo => Op::Mul, T::DivTo => Op::Div, T::ModTo => Op::Mod,
            T::PowTo => Op::Pow, T::ShlTo => Op::Shl, T::SarTo => Op::Sar, T::ShrTo => Op::Shr, T::AndTo => Op::BitAnd, T::OrTo => Op::BitOr,
            T::XorTo => Op::BitXor, T::AndAndTo => Op::And, T::OrOrTo => Op::Or, T::NullishTo => Op::Nullish,
            _ => return Ok(left),
        };
        if op == Op::None {
            self.pattern(left)?;
        } else if !matches!(
            self.tree.node(left),
            Node::Name(_) | Node::Dot(..) | Node::Index(..) | Node::PrivateDot(..) | Node::SuperDot(_) | Node::SuperIndex(_)
        ) {
            return self.fail("Invalid left-hand side in assignment");
        }
        self.advance()?;
        let value = self.assignment()?;
        self.hint(value, left);
        Ok(self.tree.add(Node::Assign(op, left, value)))
    }
    /// Имя, а за ним сразу `=>`? Ради скорости смотрим прямо на текст.
    fn peek_arrow(&self) -> bool {
        let mut at = self.token.to;
        while matches!(self.lex.text.get(at), Some(b' ' | b'\t')) {
            at += 1;
        }
        self.lex.text.get(at) == Some(&b'=') && self.lex.text.get(at + 1) == Some(&b'>')
    }
    fn single_arrow(&mut self, start: usize, from: usize, refs: usize, flags: u32) -> Parsed<Id> {
        if !self.scan {
            let start = self.jump(start)?;
            return Ok(self.tree.add(Node::Func(start)));
        }
        let mark = self.tree.mark();
        let name = self.take_name()?;
        let param = self.tree.add(Node::Name(name));
        let node = self.arrow(&[param], refs, start, from, flags)?;
        Ok(self.keep(mark, node))
    }
    /// Выбросить дерево функции и оставить от него один узел.
    fn keep(&mut self, mark: [usize; 6], node: Id) -> Id {
        let node = self.tree.node(node);
        self.tree.back(mark);
        self.tree.add(node)
    }
    /// Скобка в начале выражения: параметры стрелочной функции или обычные скобки? Найти ей пару и посмотреть, стоит ли дальше `=>`.
    /// Строки, примечания и регулярные выражения перешагиваем. Чаще всего ответ виден по первому слову в скобках.
    fn closes_with_arrow(&self, from: usize) -> bool {
        let text = self.lex.text;
        let blank = |at: usize| (at..text.len()).find(|at| !text[*at].is_ascii_whitespace()).unwrap_or(text.len());
        let first = blank(from + 1);
        match text.get(first) {
            Some(b'{' | b'[' | b')' | b'.' | b'/' | b'\\' | 128..) => {}
            Some(byte) if byte.is_ascii_alphabetic() || matches!(byte, b'_' | b'$') => {
                let end = (first..text.len()).find(|at| !text[*at].is_ascii_alphanumeric() && !matches!(text[*at], b'_' | b'$')).unwrap_or(text.len());
                let after = blank(end);
                match text.get(after) {
                    Some(b',' | b')' | b'/' | b'\\' | 128..) => {}
                    Some(b'=') if !matches!(text.get(after + 1), Some(b'=' | b'>')) => {}
                    _ => return false,
                }
            }
            _ => return false,
        }
        let (mut at, mut depth, mut last) = (from, 0i32, b'(');
        let mut nested: Vec<i32> = Vec::new(); // где внутри `…` открылось ${
        while at < text.len() {
            let byte = text[at];
            match byte {
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => {
                    depth -= 1;
                    if byte == b'}' && nested.last() == Some(&depth) {
                        nested.pop();
                        at = skip_template(text, at + 1);
                        if text.get(at.wrapping_sub(1)) == Some(&b'{') {
                            nested.push(depth);
                            depth += 1;
                        }
                        last = b'`';
                        continue;
                    }
                    if depth == 0 {
                        at += 1;
                        while text.get(at).is_some_and(|byte| byte.is_ascii_whitespace()) {
                            at += 1;
                        }
                        return text.get(at) == Some(&b'=') && text.get(at + 1) == Some(&b'>');
                    }
                }
                b'"' | b'\'' => {
                    at += 1;
                    while at < text.len() && text[at] != byte && text[at] != b'\n' {
                        at += if text[at] == b'\\' { 2 } else { 1 };
                    }
                }
                b'`' => {
                    at = skip_template(text, at + 1);
                    if text.get(at.wrapping_sub(1)) == Some(&b'{') {
                        nested.push(depth);
                        depth += 1;
                    }
                    last = b'`';
                    continue;
                }
                b'/' if text.get(at + 1) == Some(&b'/') => {
                    while at < text.len() && text[at] != b'\n' {
                        at += 1;
                    }
                    continue;
                }
                b'/' if text.get(at + 1) == Some(&b'*') => {
                    at += 2;
                    while at < text.len() && !text[at..].starts_with(b"*/") {
                        at += 1;
                    }
                    at += 2;
                    continue;
                }
                // Косая после значения — деление, после знака — начало регулярного выражения.
                b'/' if !(last.is_ascii_alphanumeric() || matches!(last, b')' | b']' | b'}' | b'_' | b'$' | b'"' | b'\'' | b'`')) || after_word(text, at) => {
                    let mut in_class = false;
                    at += 1;
                    while at < text.len() && (text[at] != b'/' || in_class) && text[at] != b'\n' {
                        match text[at] {
                            b'\\' => at += 1,
                            b'[' => in_class = true,
                            b']' => in_class = false,
                            _ => {}
                        }
                        at += 1;
                    }
                }
                _ => {}
            }
            if !byte.is_ascii_whitespace() {
                last = byte;
            }
            at += 1;
        }
        false
    }
    /// То, что в скобках: и параметры, и просто список. Стоим на открывающей.
    fn cover(&mut self) -> Parsed<Vec<Id>> {
        self.expect(T::LParen)?;
        let was = core::mem::replace(&mut self.no_in, false);
        let mut items = Vec::new();
        while !self.is(T::RParen) {
            if self.eat(T::Dots)? {
                let target = self.assignment()?;
                items.push(self.tree.add(Node::Spread(target)));
            } else {
                items.push(self.assignment()?);
            }
            if !self.eat(T::Comma)? {
                break;
            }
        }
        self.no_in = was;
        self.expect(T::RParen)?;
        Ok(items)
    }
    fn yield_here(&mut self) -> Parsed<Id> {
        self.advance()?;
        if !self.token.line && self.eat(T::Star)? {
            let value = self.assignment()?;
            return Ok(self.tree.add(Node::YieldAll(value)));
        }
        let nothing = self.token.line || matches!(self.token.kind, T::RParen | T::RBracket | T::RBrace | T::Comma | T::Semi | T::Colon | T::End | T::In);
        let value = if nothing { 0 } else { self.assignment()? };
        Ok(self.tree.add(Node::Yield(value)))
    }
    fn conditional(&mut self) -> Parsed<Id> {
        let test = self.binary(0)?;
        if !self.eat(T::Question)? {
            return Ok(test);
        }
        let was = core::mem::replace(&mut self.no_in, false);
        let yes = self.assignment()?;
        self.no_in = was;
        self.expect(T::Colon)?;
        let no = self.assignment()?;
        Ok(self.tree.add(Node::Cond(test, yes, no)))
    }
    #[rustfmt::skip]
    fn binary_op(&self) -> Option<(Op, u8)> {
        Some(match { self.token.kind } {
            T::Nullish => (Op::Nullish, 1), T::OrOr => (Op::Or, 2), T::AndAnd => (Op::And, 3), T::Or => (Op::BitOr, 4), T::Xor => (Op::BitXor, 5),
            T::And => (Op::BitAnd, 6), T::EqEq => (Op::Eq, 7), T::NotEq => (Op::Ne, 7), T::Eqq => (Op::StrictEq, 7), T::NotEqq => (Op::StrictNe, 7),
            T::Lt => (Op::Lt, 8), T::Gt => (Op::Gt, 8), T::Le => (Op::Le, 8), T::Ge => (Op::Ge, 8), T::Instanceof => (Op::InstanceOf, 8),
            T::In if !self.no_in => (Op::In, 8), T::Shl => (Op::Shl, 9), T::Sar => (Op::Sar, 9), T::Shr => (Op::Shr, 9),
            T::Plus => (Op::Add, 10), T::Minus => (Op::Sub, 10), T::Star => (Op::Mul, 11), T::Slash => (Op::Div, 11), T::Percent => (Op::Mod, 11),
            T::Pow => (Op::Pow, 12),
            _ => return None,
        })
    }
    fn binary(&mut self, least: u8) -> Parsed<Id> {
        let mut left = if self.is(T::Private) {
            // #поле in объект
            let name = self.token.value;
            self.advance()?;
            self.refer(name, false);
            self.expect(T::In)?;
            let object = self.binary(9)?;
            self.tree.add(Node::PrivateIn(name, object))
        } else {
            self.unary()?
        };
        while let Some((op, level)) = self.binary_op() {
            if level < least.max(1) {
                break;
            }
            self.advance()?;
            // Степень считается справа налево, остальное — слева направо.
            let right = self.binary(if op == Op::Pow { level } else { level + 1 })?;
            left = self.tree.add(Node::Binary(op, left, right));
        }
        Ok(left)
    }
    fn unary(&mut self) -> Parsed<Id> {
        let op = match { self.token.kind } {
            T::Not => Op::Not,
            T::Tilde => Op::BitNot,
            T::Plus => Op::Plus,
            T::Minus => Op::Minus,
            T::Typeof => Op::TypeOf,
            T::Void => Op::Void,
            T::Delete => Op::Delete,
            T::Inc | T::Dec => {
                let op = if self.is(T::Inc) { Op::Add } else { Op::Sub };
                self.advance()?;
                self.deeper()?;
                let target = self.unary()?;
                self.depth -= 1;
                return Ok(self.tree.add(Node::Update(op, true, target)));
            }
            T::Name if self.is_name(N::await_) && self.now() & (ASYNC | MODULE) != 0 => {
                self.waits();
                self.advance()?;
                let value = self.unary()?;
                return Ok(self.tree.add(Node::Await(value)));
            }
            _ => return self.postfix(),
        };
        self.advance()?;
        self.deeper()?;
        let value = self.unary()?;
        self.depth -= 1;
        // Отрицательное число сразу становится числом.
        if op == Op::Minus {
            match self.tree.node(value) {
                Node::Int(number) if number != 0 => return Ok(self.tree.add(Node::Int(-number))),
                Node::Num(at) => {
                    self.tree.numbers.push(-self.tree.numbers[at as usize]);
                    return Ok(self.tree.add(Node::Num(self.tree.numbers.len() as u32 - 1)));
                }
                _ => {}
            }
        }
        Ok(self.tree.add(Node::Unary(op, value)))
    }
    fn postfix(&mut self) -> Parsed<Id> {
        let target = self.left_side()?;
        if matches!(self.token.kind, T::Inc | T::Dec) && !self.token.line {
            let op = if self.is(T::Inc) { Op::Add } else { Op::Sub };
            self.advance()?;
            return Ok(self.tree.add(Node::Update(op, false, target)));
        }
        Ok(target)
    }
    /// Вызовы и обращения к свойствам: `a.b[c](d)?.e`.
    fn left_side(&mut self) -> Parsed<Id> {
        let from = self.token.from;
        let mut left = if self.is(T::New) { self.new_expression()? } else { self.primary()? };
        let mut chain = false;
        loop {
            let at = self.token.from;
            let node = match { self.token.kind } {
                T::Dot => {
                    self.advance()?;
                    self.member(left, false)?
                }
                T::OptDot => {
                    chain = true;
                    self.advance()?;
                    match { self.token.kind } {
                        T::LParen => {
                            let args = self.arguments()?;
                            Node::Call(left, args, true)
                        }
                        T::LBracket => {
                            let key = self.in_brackets()?;
                            Node::Index(left, key, true)
                        }
                        _ => self.member(left, true)?,
                    }
                }
                T::LBracket => {
                    let key = self.in_brackets()?;
                    Node::Index(left, key, false)
                }
                T::LParen => {
                    let args = self.arguments()?;
                    Node::Call(left, args, false)
                }
                T::Tick => self.tagged(left)?,
                _ => break,
            };
            left = self.tree.add(node);
            if self.vm.places && matches!(node, Node::Call(..)) {
                self.tree.places.push((left, from as u32, at as u32));
            }
        }
        Ok(if chain { self.tree.add(Node::Chain(left)) } else { left })
    }
    fn member(&mut self, object: Id, maybe: bool) -> Parsed<Node> {
        let name = self.token.value;
        if self.is(T::Private) {
            self.advance()?;
            self.refer(name, false);
            return Ok(Node::PrivateDot(object, name, maybe));
        }
        if !self.is(T::Name) && !self.token.kind.is_word() {
            return self.unexpected();
        }
        self.advance()?;
        Ok(Node::Dot(object, name, maybe))
    }
    fn in_brackets(&mut self) -> Parsed<Id> {
        self.expect(T::LBracket)?;
        let was = core::mem::replace(&mut self.no_in, false);
        let key = self.expression()?;
        self.no_in = was;
        self.expect(T::RBracket)?;
        Ok(key)
    }
    fn arguments(&mut self) -> Parsed<List> {
        self.expect(T::LParen)?;
        let was = core::mem::replace(&mut self.no_in, false);
        let mut items = Vec::new();
        while !self.is(T::RParen) {
            let spread = self.eat(T::Dots)?;
            let mut item = self.assignment()?;
            if spread {
                item = self.tree.add(Node::Spread(item));
            }
            items.push(item);
            if !self.eat(T::Comma)? {
                break;
            }
        }
        self.no_in = was;
        self.expect(T::RParen)?;
        Ok(self.tree.list(&items))
    }
    fn new_expression(&mut self) -> Parsed<Id> {
        let from = self.token.from;
        self.advance()?;
        if self.eat(T::Dot)? {
            if !self.is_name(N::target) {
                return self.unexpected();
            }
            self.advance()?;
            if self.now() & ARROW != 0 {
                self.refer(self.vm.n(N::new_target), false);
            }
            return Ok(self.tree.add(Node::NewTarget));
        }
        let mut what = if self.is(T::New) { self.new_expression()? } else { self.primary()? };
        loop {
            let node = match { self.token.kind } {
                T::Dot => {
                    self.advance()?;
                    self.member(what, false)?
                }
                T::LBracket => {
                    let key = self.in_brackets()?;
                    Node::Index(what, key, false)
                }
                T::Tick => self.tagged(what)?,
                _ => break,
            };
            what = self.tree.add(node);
        }
        let at = self.token.from;
        let args = if self.is(T::LParen) { self.arguments()? } else { 0 };
        let node = self.tree.add(Node::New(what, args));
        if self.vm.places {
            self.tree.places.push((node, from as u32, at as u32));
        }
        Ok(node)
    }
    fn tagged(&mut self, tag: Id) -> Parsed<Node> {
        let (mut cooked, mut raws, mut values) = (Vec::new(), Vec::new(), Vec::new());
        loop {
            let (text, raw, end) = self.lex.template(self.vm)?;
            cooked.push(if text == Value::UNDEF { 0 } else { self.tree.add(Node::Str(text)) });
            raws.push(self.tree.add(Node::Str(raw)));
            if end {
                break;
            }
            self.advance()?;
            values.push(self.expression()?);
            if !self.is(T::RBrace) {
                return self.unexpected();
            }
        }
        self.token.to = self.lex.at;
        self.advance()?;
        Ok(Node::Tagged(tag, self.tree.list(&cooked), self.tree.list(&raws), self.tree.list(&values)))
    }
    fn template(&mut self) -> Parsed<Id> {
        let from = self.token.from;
        let was = core::mem::replace(&mut self.no_in, false);
        let mut parts = Vec::new();
        loop {
            let (text, _, end) = self.lex.template(self.vm)?;
            if text == Value::UNDEF {
                return Err(Fail::new(from, "Invalid escape sequence in template".into()));
            }
            parts.push(self.tree.add(Node::Str(text)));
            if end {
                break;
            }
            self.advance()?;
            parts.push(self.expression()?);
            if !self.is(T::RBrace) {
                return self.unexpected();
            }
        }
        self.no_in = was;
        self.token.to = self.lex.at;
        self.advance()?;
        if let [only] = parts[..] {
            return Ok(only);
        }
        let list = self.tree.list(&parts);
        Ok(self.tree.add(Node::Template(list)))
    }
    fn primary(&mut self) -> Parsed<Id> {
        let token = self.token;
        let node = match token.kind {
            T::Name => {
                if self.is_name(N::async_) {
                    let next = self.peek()?;
                    if next.kind == T::Function && !next.line {
                        self.advance()?;
                        return self.function_expression(token.from, ASYNC);
                    }
                }
                self.refer(token.value, false);
                Node::Name(token.value)
            }
            T::Int => Node::Int(token.value.as_int()),
            T::Num => {
                self.tree.numbers.push(token.number);
                Node::Num(self.tree.numbers.len() as u32 - 1)
            }
            T::Big => Node::Big(token.value),
            T::Str => Node::Str(token.value),
            T::This => {
                if self.now() & ARROW != 0 {
                    self.refer(self.vm.n(N::this), false);
                }
                Node::This
            }
            T::Null => Node::Null,
            T::True => Node::Bool(true),
            T::False => Node::Bool(false),
            T::Tick => return self.template(),
            T::Slash | T::DivTo => {
                let (source, flags) = self.lex.regex(self.vm, token.from)?;
                self.token.to = self.lex.at;
                Node::Regex(source, flags)
            }
            T::LParen => {
                self.advance()?;
                let was = core::mem::replace(&mut self.no_in, false);
                let value = self.expression()?;
                self.no_in = was;
                self.expect(T::RParen)?;
                // Скобки вокруг цепочки обрывают её, а вокруг имени — ничего не значат.
                return Ok(value);
            }
            T::LBracket => {
                self.advance()?;
                let was = core::mem::replace(&mut self.no_in, false);
                let mut items = Vec::new();
                while !self.eat(T::RBracket)? {
                    if self.eat(T::Comma)? {
                        items.push(0);
                        continue;
                    }
                    let spread = self.eat(T::Dots)?;
                    let mut item = self.assignment()?;
                    if spread {
                        item = self.tree.add(Node::Spread(item));
                    }
                    items.push(item);
                    if !self.is(T::RBracket) {
                        self.expect(T::Comma)?;
                    }
                }
                self.no_in = was;
                let list = self.tree.list(&items);
                return Ok(self.tree.add(Node::Array(list)));
            }
            T::LBrace => return self.object(),
            T::Function => return self.function_expression(token.from, 0),
            T::Class => return self.class(false),
            T::Super => {
                for flags in self.flags.iter_mut().rev() {
                    *flags |= SUPER;
                    if *flags & ARROW == 0 {
                        break;
                    }
                }
                self.advance()?;
                match { self.token.kind } {
                    T::Dot => {
                        self.advance()?;
                        let name = self.token.value;
                        if !self.is(T::Name) && !self.token.kind.is_word() {
                            return self.unexpected();
                        }
                        if self.now() & ARROW != 0 {
                            self.refer(self.vm.n(N::this), false);
                        }
                        Node::SuperDot(name)
                    }
                    T::LBracket => {
                        if self.now() & ARROW != 0 {
                            self.refer(self.vm.n(N::this), false);
                        }
                        let key = self.in_brackets()?;
                        return Ok(self.tree.add(Node::SuperIndex(key)));
                    }
                    T::LParen => {
                        if self.now() & ARROW != 0 {
                            for name in [N::this, N::new_target, N::home] {
                                self.refer(self.vm.n(name), false);
                            }
                        }
                        let args = self.arguments()?;
                        return Ok(self.tree.add(Node::SuperCall(args)));
                    }
                    _ => return self.unexpected(),
                }
            }
            T::Import => {
                self.advance()?;
                if self.eat(T::Dot)? {
                    if !self.is_name(N::meta) {
                        return self.unexpected();
                    }
                    Node::Meta
                } else {
                    self.expect(T::LParen)?;
                    let what = self.assignment()?;
                    if self.eat(T::Comma)? && !self.is(T::RParen) {
                        self.assignment()?;
                    }
                    if !self.is(T::RParen) {
                        return self.unexpected();
                    }
                    Node::Import(what)
                }
            }
            _ => return self.unexpected(),
        };
        self.advance()?;
        Ok(self.tree.add(node))
    }
    /// Имя свойства в литерале, образце или классе.
    fn property_name(&mut self) -> Parsed<Id> {
        let token = self.token;
        let node = match token.kind {
            T::Str => match self.vm.string_key(token.value) {
                key if key.is_int() => Node::Int(key.as_int()),
                key => Node::Str(key),
            },
            T::Int => Node::Int(token.value.as_int()),
            T::Num => {
                let name = self.vm.number_text(token.number);
                Node::Str(self.vm.name(&name))
            }
            T::Big => Node::Str(token.value),
            T::LBracket => {
                let key = self.in_brackets()?;
                return Ok(self.tree.add(Node::Computed(key)));
            }
            T::Private => {
                self.refer(token.value, false);
                Node::Name(token.value)
            }
            T::Name => Node::Str(token.value),
            kind if kind.is_word() => Node::Str(token.value),
            _ => return self.unexpected(),
        };
        self.advance()?;
        Ok(self.tree.add(node))
    }
    fn object(&mut self) -> Parsed<Id> {
        self.advance()?;
        let was = core::mem::replace(&mut self.no_in, false);
        let mut items = Vec::new();
        while !self.eat(T::RBrace)? {
            let item = self.object_item()?;
            items.push(item);
            if !self.is(T::RBrace) {
                self.expect(T::Comma)?;
            }
        }
        self.no_in = was;
        let list = self.tree.list(&items);
        Ok(self.tree.add(Node::Object(list)))
    }
    fn object_item(&mut self) -> Parsed<Id> {
        let from = self.token.from;
        if self.eat(T::Dots)? {
            let value = self.assignment()?;
            return Ok(self.tree.add(Node::Prop(Kind::Spread, 0, value)));
        }
        let ends = |kind: T| matches!(kind, T::LParen | T::Colon | T::Comma | T::RBrace | T::Assign);
        let (mut kind, mut flags) = (Kind::Method, METHOD);
        if self.is_name(N::async_) && !ends(self.peek()?.kind) && !self.peek()?.line {
            self.advance()?;
            flags |= ASYNC;
        }
        if self.eat(T::Star)? {
            flags |= GENERATOR;
        }
        if (self.is_name(N::get) || self.is_name(N::set)) && !ends(self.peek()?.kind) {
            kind = if self.is_name(N::get) { Kind::Get } else { Kind::Set };
            self.advance()?;
        }
        let token = self.token;
        let key = self.property_name()?;
        if self.is(T::LParen) {
            let mut name = match self.tree.node(key) {
                Node::Str(name) => name,
                Node::Int(number) => self.vm.key_string(Value::int(number)),
                _ => Value::UNDEF,
            };
            if kind != Kind::Method && name != Value::UNDEF {
                let text = format!("{} {}", if kind == Kind::Get { "get" } else { "set" }, self.vm.key_text(name));
                name = self.vm.name(&text);
            }
            let start = self.function_rest(flags, from, name)?;
            let value = self.tree.add(Node::Func(start));
            return Ok(self.tree.add(Node::Prop(kind, key, value)));
        }
        if self.eat(T::Colon)? {
            let value = self.assignment()?;
            self.hint(value, key);
            let proto = self.tree.node(key) == Node::Str(self.vm.n(N::proto));
            return Ok(self.tree.add(Node::Prop(if proto { Kind::Proto } else { Kind::Value }, key, value)));
        }
        // {a} и {a = 1}: второе — только в образце.
        if token.kind != T::Name {
            return self.unexpected();
        }
        self.refer(token.value, false);
        let mut value = self.tree.add(Node::Name(token.value));
        if self.eat(T::Assign)? {
            let init = self.assignment()?;
            self.hint(init, value);
            value = self.tree.add(Node::Default(value, init));
        }
        Ok(self.tree.add(Node::Prop(Kind::Value, key, value)))
    }
}
/// Где переменная с таким именем. `order` — номера по возрастанию адреса имени; у небольших областей он пуст.
fn place(vars: &[Var], order: &[u32], name: Value) -> Option<usize> {
    if order.is_empty() {
        return vars.iter().position(|var| var.name == name);
    }
    let at = order.partition_point(|at| vars[*at as usize].name.0 < name.0);
    let at = *order.get(at)? as usize;
    (vars[at].name == name).then_some(at)
}
/// Конец текста внутри обратных кавычек: место после `` ` `` или после `${`.
fn skip_template(text: Source, at: usize) -> usize {
    let mut at = at;
    while at < text.len() {
        match text[at] {
            b'`' => return at + 1,
            b'$' if text.get(at + 1) == Some(&b'{') => return at + 2,
            b'\\' => at += 2,
            _ => at += 1,
        }
    }
    at
}
/// Перед косой чертой стоит слово, после которого начинается значение: `return /x/`.
fn after_word(text: Source, at: usize) -> bool {
    let mut end = at;
    while end > 0 && text[end - 1].is_ascii_whitespace() {
        end -= 1;
    }
    let mut from = end;
    while from > 0 && text[from - 1].is_ascii_alphabetic() {
        from -= 1;
    }
    matches!(&text[from..end], b"return" | b"typeof" | b"case" | b"in" | b"of" | b"delete" | b"void" | b"throw" | b"else" | b"do")
}
