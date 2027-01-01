//! Дерево разбора. Живёт недолго: пока одна функция переводится в команды.
use crate::value::Value;
use alloc::vec::Vec;

/// Номер узла. 0 — узла нет.
pub type Id = u32;
/// Место списка узлов: там их число, потом сами номера. 0 — пустой список.
pub type List = u32;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Node {
    None,
    Int(i32),
    Num(u32),
    Str(Value),
    Big(Value),
    Name(Value),
    This,
    Null,
    Bool(bool),
    NewTarget,
    Meta,
    Regex(Value, Value),
    /// Строка в обратных кавычках: куски текста и выражения по очереди.
    Template(List),
    /// Функция-обработчик, готовые куски, куски как записаны, выражения.
    Tagged(Id, List, List, List),
    Array(List),
    Object(List),
    Prop(Kind, Id, Id),
    /// Имя свойства, которое надо вычислить: `[выражение]`.
    Computed(Id),
    /// Функция — местом своих параметров в тексте.
    Func(u32),
    Class(u32),
    Unary(Op, Id),
    /// Действие, стоит ли знак впереди, над чем.
    Update(Op, bool, Id),
    Binary(Op, Id, Id),
    /// Присваивание; `Op::None` — простое.
    Assign(Op, Id, Id),
    Cond(Id, Id, Id),
    /// Последнее — вызов через `?.`.
    Call(Id, List, bool),
    New(Id, List),
    SuperCall(List),
    Dot(Id, Value, bool),
    Index(Id, Id, bool),
    PrivateDot(Id, Value, bool),
    SuperDot(Value),
    SuperIndex(Id),
    PrivateIn(Value, Id),
    /// Граница цепочки с `?.`: где-то внутри оборвалась — ответ undefined здесь.
    Chain(Id),
    Spread(Id),
    Seq(List),
    Yield(Id),
    YieldAll(Id),
    Await(Id),
    Import(Id),
    // образцы: куда раскладывают значение
    ArrayPat(List),
    ObjectPat(List),
    /// Цель и значение по умолчанию.
    Default(Id, Id),
    // команды
    Var(VarKind, List),
    /// Цель и начальное значение.
    Decl(Id, Id),
    Expr(Id),
    /// Область видимости и команды.
    Block(u32, List),
    Empty,
    If(Id, Id, Id),
    /// область, начало, условие, шаг, тело
    For(List),
    /// 0 — in, 1 — of, 2 — await of; область, вид переменной, цель, по чему, тело
    ForEach(u8, List),
    While(Id, Id),
    /// `with (объект) команда`: область с одной скрытой переменной, где лежит объект; объект; команда
    With(u32, Id, Id),
    DoWhile(Id, Id),
    Return(Id),
    Break(Value),
    Continue(Value),
    Throw(Id),
    /// блок, область catch, его переменная, его тело, блок finally
    Try(List),
    /// область, что сравнивать, случаи…
    Switch(List),
    Case(Id, List),
    Label(Value, Id),
    FuncDecl(u32, Value),
    ClassDecl(u32),
    /// Часть класса: признаки, имя, функция.
    Member(u32, Id, u32),
    /// Поле класса: имя и начальное значение.
    Field(Id, Id),
    /// Закрытый метод: его имя. Ставится каждому новому объекту.
    Install(Value),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Value,
    Get,
    Set,
    Method,
    Spread,
    Proto,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[rustfmt::skip]
pub enum Op {
    None, Add, Sub, Mul, Div, Mod, Pow, Shl, Sar, Shr, BitAnd, BitOr, BitXor, Lt, Gt, Le, Ge, Eq, Ne, StrictEq, StrictNe, In, InstanceOf,
    And, Or, Nullish, Not, BitNot, Minus, Plus, TypeOf, Void, Delete,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VarKind {
    Var,
    Let,
    Const,
    Class,
    Param,
    Catch,
    /// Собственное имя функции-выражения.
    Own,
    This,
    Arguments,
    NewTarget,
    /// Сама выполняемая функция: нужна `super(…)` внутри стрелочной.
    Running,
    /// Объект команды `with`. Скрытая переменная по имени `with`: такого имени у самой страницы быть не может, это служебное слово.
    With,
    /// Взято у другого модуля: на деле это переменная в его комнате, см. modules.rs.
    Import,
}
impl VarKind {
    /// До объявления обращаться нельзя.
    pub fn guarded(self) -> bool {
        matches!(self, VarKind::Let | VarKind::Const | VarKind::Class)
    }
}
#[derive(Clone, Copy, Debug)]
pub struct Var {
    pub name: Value,
    pub kind: VarKind,
    /// Ею пользуется вложенная функция: в регистре такой переменной не место.
    pub captured: bool,
    /// К ней обращаются выше объявления.
    pub early: bool,
    pub at: u32,
}
#[derive(Clone, Copy, Debug)]
pub struct Scope {
    pub from: u32,
    pub count: u32,
}

// Признаки функции.
pub const ARROW: u32 = 1;
pub const ASYNC: u32 = 2;
pub const GENERATOR: u32 = 4;
/// Метод: его нельзя вызвать с `new`.
pub const METHOD: u32 = 8;
pub const STRICT: u32 = 16;
pub const CONSTRUCTOR: u32 = 32;
pub const DERIVED: u32 = 64;
/// Не настоящая функция, а начальные значения полей класса.
pub const FIELDS: u32 = 128;
/// То же для `static`.
pub const STATICS: u32 = 256;
/// Тело — одно выражение без скобок.
pub const SHORT: u32 = 512;
/// Весь скрипт.
pub const PROGRAM: u32 = 1024;
pub const MODULE: u32 = 2048;
/// Конструктор, которого в тексте нет.
pub const IMPLIED: u32 = 4096;
/// Функция-выражение с именем: имя видно внутри неё самой.
pub const NAMED: u32 = 8192;
/// Внутри есть `super` — в самой функции или в стрелочной функции внутри неё: такой функции нужно помнить, где она объявлена.
pub const SUPER: u32 = 16384;

/// Что известно о функции после первого чтения.
#[derive(Clone, Copy, Debug)]
pub struct Meta {
    /// Где начинаются параметры; у полей класса — где его тело.
    pub start: u32,
    pub end: u32,
    /// Где начинается весь её текст: слово `function`, имя метода…
    pub from: u32,
    pub free: u32,
    pub frees: u32,
    pub flags: u32,
    pub length: u32,
    pub name: Value,
}
/// Те же сведения, уложенные плотно: у большой программы функций тысячи, а нужны они редко. Что не поместилось в отведённые биты,
/// лежит целиком в отдельном списке.
#[derive(Clone, Copy, Debug)]
pub struct Kept {
    pub start: u32,
    pub name: Value,
    /// Длина текста — 24 бита, `length` — 8.
    text: u32,
    /// Начало имён — 22 бита, их число — 10.
    free: u32,
    flags: u16,
    /// На сколько весь текст начинается раньше параметров.
    back: u16,
}
const _: () = assert!(size_of::<Kept>() == 20);
impl Kept {
    const ODD: u16 = u16::MAX;
    pub fn new(meta: &Meta, odd: &mut alloc::vec::Vec<Meta>) -> Kept {
        let (text, back) = (meta.end.wrapping_sub(meta.start), meta.start.wrapping_sub(meta.from));
        if text < 1 << 24 && meta.length < 1 << 8 && meta.free < 1 << 22 && meta.frees < 1 << 10 && back < 1 << 16 && meta.flags < Kept::ODD as u32 {
            return Kept { start: meta.start, name: meta.name, text: text << 8 | meta.length, free: meta.free << 10 | meta.frees, flags: meta.flags as u16, back: back as u16 };
        }
        odd.push(*meta);
        Kept { start: meta.start, name: meta.name, text: odd.len() as u32 - 1, free: 0, flags: Kept::ODD, back: 0 }
    }
    pub fn open(&self, odd: &[Meta]) -> Meta {
        if self.flags == Kept::ODD {
            return odd[self.text as usize];
        }
        Meta {
            start: self.start,
            end: self.start + (self.text >> 8),
            from: self.start - self.back as u32,
            free: self.free >> 10,
            frees: self.free & 1023,
            flags: self.flags as u32,
            length: self.text & 255,
            name: self.name,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ClassNode {
    pub name: Value,
    pub parent: Id,
    pub scope: u32,
    pub members: List,
    /// Места в тексте; `NOWHERE` — нет.
    pub constructor: u32,
    pub fields: u32,
    pub statics: u32,
    pub from: u32,
    pub to: u32,
}
pub const NOWHERE: u32 = u32::MAX;

pub struct Tree {
    pub nodes: Vec<Node>,
    pub lists: Vec<u32>,
    pub numbers: Vec<f64>,
    pub classes: Vec<ClassNode>,
    pub scopes: Vec<Scope>,
    pub vars: Vec<Var>,
    /// Где в тексте записаны вызовы: узел, начало, конец.
    pub places: Vec<(Id, u32, u32)>,
    /// Дерево так выросло, что памяти на него не хватило: этот скрипт не исполнить.
    pub lost: bool,
}
impl Default for Tree {
    fn default() -> Tree {
        Tree { nodes: alloc::vec![Node::None], lists: alloc::vec![0], numbers: Vec::new(), classes: Vec::new(), scopes: Vec::new(), vars: Vec::new(), places: Vec::new(), lost: false }
    }
}
impl Tree {
    pub fn add(&mut self, node: Node) -> Id {
        if self.nodes.len() == self.nodes.capacity() && !self.grow() {
            return 0;
        }
        self.nodes.push(node);
        self.nodes.len() as u32 - 1
    }
    /// Место для новых узлов. Большое дерево растёт понемногу и только пока есть куда.
    #[inline(never)]
    fn grow(&mut self) -> bool {
        let size = self.nodes.len();
        let more = (if size < 4096 { size } else { size / 4 }).max(64);
        self.lost |= size > 1024 && crate::room() < (size + more) * size_of::<Node>() + crate::LAST;
        if !self.lost {
            self.nodes.reserve_exact(more);
        }
        !self.lost
    }
    pub fn list(&mut self, items: &[u32]) -> List {
        if items.is_empty() {
            return 0;
        }
        self.lists.push(items.len() as u32);
        self.lists.extend_from_slice(items);
        (self.lists.len() - items.len() - 1) as u32
    }
    pub fn items(&self, list: List) -> &[u32] {
        let from = list as usize;
        &self.lists[from + 1..from + 1 + self.lists[from] as usize]
    }
    #[inline(always)]
    pub fn node(&self, id: Id) -> Node {
        self.nodes[id as usize]
    }
    pub fn vars(&self, scope: u32) -> &[Var] {
        let scope = self.scopes[scope as usize];
        &self.vars[scope.from as usize..(scope.from + scope.count) as usize]
    }
    /// Запомнить, сколько всего есть, — и выбросить всё, что добавили потом.
    pub fn mark(&self) -> [usize; 6] {
        [self.nodes.len(), self.lists.len(), self.numbers.len(), self.classes.len(), self.scopes.len(), self.vars.len()]
    }
    pub fn back(&mut self, mark: [usize; 6]) {
        self.nodes.truncate(mark[0]);
        self.lists.truncate(mark[1]);
        self.numbers.truncate(mark[2]);
        self.classes.truncate(mark[3]);
        self.scopes.truncate(mark[4]);
        self.vars.truncate(mark[5]);
        while self.places.last().is_some_and(|place| place.0 as usize >= mark[0]) {
            self.places.pop();
        }
    }
}
