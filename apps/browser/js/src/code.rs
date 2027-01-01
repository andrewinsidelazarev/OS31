//! Команды исполнителя.
//!
//! Машина устроена так: есть накопитель `A` и регистры. Команда берёт одно слагаемое из регистра, другое из накопителя и кладёт ответ
//! в накопитель: `x + 1` — это «A = 1; A = x + A». Так команды короткие: 16 битов, из них 8 — номер команды, 8 — номер регистра. Чему
//! этого мало, у того дальше идут добавки по 16 битов.
use crate::{tree, value::Value};
use alloc::vec::Vec;
use core::{alloc::Layout, cell::Cell, ptr::NonNull};

/// `r` — регистр из старших восьми битов команды, `u1`, `u2` — добавки, `→` — переход: место в двух добавках.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
#[rustfmt::skip]
pub enum O {
    // Значения.
    Undef, Null, True, False, Hole,
    /// A = r как маленькое число со знаком
    Small,
    /// A = 32-битное число в u1, u2
    Int,
    /// A = постоянная u1
    Const,
    /// A = r; r = A; r = регистр u1
    Load, Store, Move,
    // Переменные вложенных областей: r — на сколько областей наружу, u1 — номер.
    LoadScope, LoadScopeChecked, StoreScope, StoreScopeChecked,
    /// Новая область на u1 переменных; уйти из области; переписать текущую заново (новый круг цикла)
    PushScope, PopScope, CloneScope,
    /// r = текущая область; текущая область = r
    SaveScope, RestoreScope,
    /// A — дырка: переменная u1 ещё не объявлена
    CheckHole,
    /// `this` ещё не создан: не вызвали super()
    CheckThis,
    // Глобальные имена: u1 — имя, u2 — память о прошлом поиске.
    LoadGlobal, StoreGlobal, TypeofGlobal, DeclareVar, DefineGlobal, DeclareLexical, InitLexical,
    /// Присвоить постоянной
    ConstError,
    // Действия: A = r ? A.
    Add, Sub, Mul, Div, Mod, Pow, Shl, Sar, Shr, BitAnd, BitOr, BitXor, Lt, Gt, Le, Ge, Eq, Ne, StrictEq, StrictNe, In, InstanceOf,
    /// A = A + маленькое число
    AddSmall,
    /// r = r + 1; r = r − 1; ответ и в A
    Inc, Dec,
    Not, BitNot, Minus, Plus, Typeof, ToNumeric, ToKey,
    /// r = r + строка(A)
    Concat,
    // Переходы.
    Jump, JumpTrue, JumpFalse, JumpNullish, JumpNotNullish, JumpDefined, JumpObject,
    /// r — счётчик в finally: перейти, если он не u3
    JumpNot,
    // Свойства: u1 — имя, u2 — память о прошлом поиске.
    GetField, LoadField, SetField, InitField,
    GetElem, SetElem, InitElem,
    DeleteField, DeleteElem,
    /// Команда `with`, u1 — имя. r = 1: A = объект(A). r = 0: A — объект; если такого свойства у него нет, A = undefined
    With,
    GetSuper, SetSuper,
    GetPrivate, SetPrivate, InitPrivate, HasPrivate,
    // Объекты.
    NewObject, NewArray, Push, PushHole, SpreadArray, CopyProps, Rest, SetProto, Regex,
    /// A = новая функция u1
    Closure,
    /// Метод: r — объект, u1 — функция, u2 — вид; имя в A
    Method, MethodClosure,
    /// r = конструктор, r+1 = прототип; родитель в A, функция u1
    Class, SetFields, InitFields, NameIt,
    // Вызовы: r — функция, r+1 — this, дальше u1 параметров.
    Call, CallPlain, CallArray, New, NewArgs, SuperParent, Construct, ConstructArray,
    Return, Throw,
    // Обходы.
    Iterate, IterateAsync, Next, NextCall, NextUnpack, Close, CloseQuiet, CloseCall,
    ForIn, ForInNext,
    /// A = остаток обхода массивом
    Collect,
    // Остановки.
    Yield, Await, Delegate, DelegateUnpack, YieldRaw, GeneratorStart,
    // Прочее.
    Arguments, RestArguments, NewTarget, Running, Import, ImportMeta,
    /// Переменная другого модуля: r — на сколько областей наружу лежат окна, u1 — номер окна, u2 — имя для сообщения
    LoadImport, Error,
}

/// Память о прошлом поиске свойства: у объекта с такой формой оно нашлось вот тут.
#[derive(Clone, Copy, Default)]
pub struct Memo {
    pub shape: u32,
    /// 0 — в самом объекте, иначе — у прототипа с этим адресом. Для нового свойства — следующая форма.
    pub holder: u32,
    /// Где значение: номер слова в объекте, а с признаком `OUTSIDE` — в ячейке значений.
    pub place: u32,
    /// Поколение прототипов, при котором это верно.
    pub epoch: u32,
}
pub const OUTSIDE: u32 = 1 << 31;
/// Там не значение, а пара get и set.
pub const PAIRED: u32 = 1 << 30;
/// Свойства нет нигде.
pub const NOTHING: u32 = 1 << 29;
/// Запись добавляет объекту новое свойство: `holder` — форма, которую он получит.
pub const ADDED: u32 = 1 << 28;

/// Кусок команд, ошибка в котором ведёт в `to`.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Guard {
    pub from: u32,
    pub end: u32,
    pub to: u32,
    /// Регистр, где лежит область видимости на входе.
    pub scope: u8,
}
/// Перевод функции, пока он пишется.
#[derive(Default)]
pub struct Draft {
    pub ops: Vec<u16>,
    pub values: Vec<Value>,
    /// Сколько нужно памяток о прошлых поисках.
    pub memos: usize,
    pub guards: Vec<Guard>,
    pub about: About,
    /// Вызовы — для сообщений об ошибках: номер команды, начало и конец текста того, что зовут. Готовому переводу они не нужны:
    /// понадобятся — функцию переведут ещё раз.
    pub places: Vec<(u32, u32, u32)>,
}
/// Готовый перевод. Это начало куска памяти, а сразу за ним в том же куске — команды, постоянные, памятки и защищённые участки.
/// Кусок один, чтобы не платить за каждый список отдельно, а команды первые, чтобы они приходили из памяти вместе с началом.
#[repr(C, align(4))]
pub struct Code {
    pub about: About,
    ops: u32,
    values: u32,
    memos: u32,
    guards: u32,
}
/// Владелец перевода: вместе с ним память возвращается.
pub struct Packed(NonNull<Code>);
impl core::ops::Deref for Packed {
    type Target = Code;
    #[inline(always)]
    fn deref(&self) -> &Code {
        // SAFETY: кусок взят в `Draft::pack` и живёт до `drop`.
        unsafe { self.0.as_ref() }
    }
}
impl Drop for Packed {
    fn drop(&mut self) {
        // SAFETY: взято в `Draft::pack` с тем же размером.
        unsafe { alloc::alloc::dealloc(self.0.as_ptr() as *mut u8, Code::layout(self.bytes())) }
    }
}
impl core::ops::Deref for Code {
    type Target = About;
    #[inline(always)]
    fn deref(&self) -> &About {
        &self.about
    }
}
impl Draft {
    pub fn pack(self) -> Packed {
        let mut about = self.about;
        about.easy = about.extras == 0 && about.flags & (tree::CONSTRUCTOR | tree::ASYNC | tree::GENERATOR) == 0;
        let head = Code { about, ops: self.ops.len() as u32, values: self.values.len() as u32, memos: self.memos as u32, guards: self.guards.len() as u32 };
        let layout = Code::layout(head.bytes());
        // SAFETY: места в куске ровно на начало и все четыре списка.
        unsafe {
            let Some(place) = NonNull::new(alloc::alloc::alloc_zeroed(layout) as *mut Code) else { alloc::alloc::handle_alloc_error(layout) };
            place.write(head);
            let code = place.as_ref();
            (code.first() as *mut u16).copy_from_nonoverlapping(self.ops.as_ptr(), self.ops.len());
            (code.constants() as *mut Value).copy_from_nonoverlapping(self.values.as_ptr(), self.values.len());
            (code.guards().as_ptr() as *mut Guard).copy_from_nonoverlapping(self.guards.as_ptr(), self.guards.len());
            Packed(place)
        }
    }
}
impl Code {
    fn layout(bytes: usize) -> Layout {
        // SAFETY: выравнивание — степень двойки, а размеры здесь далеки от предела.
        unsafe { Layout::from_size_align_unchecked(bytes, 4) }
    }
    /// Сколько памяти занимает.
    pub fn bytes(&self) -> usize {
        size_of::<Code>() + (self.ops as usize).div_ceil(2) * 4 + self.values as usize * 4 + self.memos as usize * size_of::<Memo>() + self.guards as usize * size_of::<Guard>()
    }
    // SAFETY (для всех списков): `Draft::pack` положил списки один за другим, и каждому хватает выравнивания на 4 байта.
    /// Первая команда.
    #[inline(always)]
    pub fn first(&self) -> *const u16 {
        unsafe { (self as *const Code).add(1) as *const u16 }
    }
    #[inline(always)]
    pub fn constants(&self) -> *const Value {
        unsafe { self.first().add((self.ops as usize + 1) & !1) as *const Value }
    }
    #[inline(always)]
    pub fn notes(&self) -> *const Cell<Memo> {
        unsafe { self.constants().add(self.values as usize) as *const Cell<Memo> }
    }
    pub fn ops(&self) -> &[u16] {
        unsafe { core::slice::from_raw_parts(self.first(), self.ops as usize) }
    }
    pub fn values(&self) -> &[Value] {
        unsafe { core::slice::from_raw_parts(self.constants(), self.values as usize) }
    }
    pub fn memos(&self) -> &[Cell<Memo>] {
        unsafe { core::slice::from_raw_parts(self.notes(), self.memos as usize) }
    }
    pub fn guards(&self) -> &[Guard] {
        unsafe { core::slice::from_raw_parts(self.notes().add(self.memos as usize) as *const Guard, self.guards as usize) }
    }
}
#[derive(Default)]
pub struct About {
    /// Признаки функции: те же, что в `Meta`.
    pub flags: u32,
    pub registers: u16,
    pub params: u16,
    /// Столько первых регистров — переменные: при входе они становятся undefined.
    pub locals: u16,
    /// Функции нужны все её параметры: 1 — только `...остаток`, 2 — `arguments`.
    pub extras: u8,
    /// Обычная функция: при вызове ничего особенного делать не надо.
    pub easy: bool,
    /// Перевод хранит объект, который должен быть один на всю жизнь страницы: такой перевод не выбрасывают.
    pub keep: bool,
}
/// Имена переменных области, которая живёт в куче: по ним вложенные функции находят номера. По возрастанию адреса имени.
pub struct Env {
    pub parent: u32,
    pub names: Vec<(Value, u16, crate::tree::VarKind)>,
}
pub const NO_ENV: u32 = u32::MAX;
