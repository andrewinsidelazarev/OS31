//! Значение JavaScript — 32 бита.
//!
//! ```text
//! …iiiiiiiiiii1   целое число от −2³⁰ до 2³⁰−1: оно лежит прямо здесь
//! …ppppppppp000   адрес ячейки в куче: строка, объект, дробное число…
//! …kkkkkkkkk010   одно из особых значений: undefined, null, true, false
//! ```
//! Ячейки выровнены на 8 байтов, поэтому три младших бита адреса всегда нули: по ним и видно, что перед нами.
//! Дробное число занимает отдельную ячейку. В программах страниц их мало, а экономия на всём остальном двойная.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(transparent)]
pub struct Value(pub u32);

pub const INT_MIN: i32 = -(1 << 30);
pub const INT_MAX: i32 = (1 << 30) - 1;

impl Value {
    pub const UNDEF: Value = Value(0x02);
    pub const NULL: Value = Value(0x0A);
    pub const FALSE: Value = Value(0x12);
    pub const TRUE: Value = Value(0x1A);
    /// «Здесь ничего нет»: дырка в массиве, переменная `let` до своего объявления. Программе страницы не видна никогда.
    pub const HOLE: Value = Value(0x22);

    /// Число должно помещаться: от `INT_MIN` до `INT_MAX`.
    #[inline(always)]
    pub const fn int(number: i32) -> Value {
        Value((number as u32) << 1 | 1)
    }
    #[inline(always)]
    pub const fn bool(yes: bool) -> Value {
        if yes { Value::TRUE } else { Value::FALSE }
    }
    #[inline(always)]
    pub const fn is_int(self) -> bool {
        self.0 & 1 != 0
    }
    #[inline(always)]
    pub const fn as_int(self) -> i32 {
        self.0 as i32 >> 1
    }
    /// Адрес ячейки в куче?
    #[inline(always)]
    pub const fn is_cell(self) -> bool {
        self.0 & 7 == 0
    }
    #[inline(always)]
    pub const fn is_nullish(self) -> bool {
        self.0 == Value::UNDEF.0 || self.0 == Value::NULL.0
    }
    #[inline(always)]
    pub const fn is_bool(self) -> bool {
        self.0 == Value::TRUE.0 || self.0 == Value::FALSE.0
    }
    #[inline(always)]
    pub fn kind(self) -> u8 {
        if self.is_cell() { kind_of(self.0) } else { kind::FREE }
    }
    #[inline(always)]
    pub fn is_object(self) -> bool {
        self.is_cell() && kind_of(self.0) == kind::OBJECT
    }
    #[inline(always)]
    pub fn is_string(self) -> bool {
        self.is_cell() && matches!(kind_of(self.0), kind::STRING | kind::ROPE)
    }
    #[inline(always)]
    pub fn is_symbol(self) -> bool {
        self.is_cell() && kind_of(self.0) == kind::SYMBOL
    }
    #[inline(always)]
    pub fn is_double(self) -> bool {
        self.is_cell() && kind_of(self.0) == kind::DOUBLE
    }
    #[inline(always)]
    pub fn is_number(self) -> bool {
        self.is_int() || self.is_double()
    }
    #[inline(always)]
    pub fn is_bigint(self) -> bool {
        self.is_cell() && kind_of(self.0) == kind::BIGINT
    }
    /// Объект названного вида.
    #[inline(always)]
    pub fn is_class(self, class: u8) -> bool {
        self.is_object() && class_of(self.0) == class
    }
}

/// Что лежит в ячейке. Первое слово любой ячейки: вид, признаки и ещё 16 битов, у каждого вида свои.
pub mod kind {
    pub const FREE: u8 = 0;
    pub const STRING: u8 = 1;
    /// Строка из двух половин: сложение строк в цикле не копирует их каждый раз заново.
    pub const ROPE: u8 = 2;
    pub const SYMBOL: u8 = 3;
    pub const DOUBLE: u8 = 4;
    pub const BIGINT: u8 = 5;
    pub const OBJECT: u8 = 6;
    /// Значения свойств, которым не хватило места в самом объекте.
    pub const SLOTS: u8 = 7;
    /// Элементы массива.
    pub const ELEMS: u8 = 8;
    /// Форма объекта: какие у него свойства и в каком порядке.
    pub const SHAPE: u8 = 9;
    /// Список свойств, общий для нескольких форм.
    pub const PROPS: u8 = 10;
    /// Переменные, которые видны вложенным функциям.
    pub const SCOPE: u8 = 11;
    /// Пара функций get и set.
    pub const PAIR: u8 = 12;
    /// Просто байты.
    pub const RAW: u8 = 13;
    /// Индексированные свойства. Занятое число слов, затем значения.
    pub const DENSE: u8 = 14;
}

// Признаки в первом слове.
/// Пометка сборщика — только у больших; у остальных пометки лежат в начале страницы.
pub const MARK: u32 = 1 << 14;
/// Строка: по 2 байта на знак. Без признака — по байту (коды до 255).
pub const WIDE: u32 = 1 << 8;
/// Строка — имя: такая строка в куче одна, и сравнивать имена можно по адресу.
pub const ATOM: u32 = 1 << 9;
/// Символ — имя закрытого поля `#имя`.
pub const PRIVATE: u32 = 1 << 8;
/// Объекту нельзя добавлять свойства.
pub const NOEXT: u32 = 1 << 8;
/// Объект служит кому-то прототипом: его новое свойство меняет то, что находят другие.
pub const IS_PROTO: u32 = 1 << 9;
/// Функция, у которой `name`, `length` и `prototype` ещё не заведены: большинству они не понадобятся.
pub const LAZY: u32 = 1 << 10;
/// Элементы нельзя менять (`Object.freeze`).
pub const FROZEN: u32 = 1 << 11;
/// Элементы нельзя удалять (`Object.seal`).
pub const SEALED: u32 = 1 << 12;
pub const CALLABLE: u32 = 1 << 13;
/// Форма принадлежит одному объекту и меняется на месте.
pub const UNIQUE: u32 = 1 << 8;

#[inline(always)]
pub fn rd(address: u32) -> u32 {
    // SAFETY: адреса ячеек выдаёт куча; ячейка жива, пока на неё есть ссылка.
    unsafe { (address as usize as *const u32).read() }
}
#[inline(always)]
pub fn wr(address: u32, word: u32) {
    // SAFETY: см. rd.
    unsafe { (address as usize as *mut u32).write(word) }
}
#[inline(always)]
pub fn rd8(address: u32) -> u32 {
    // SAFETY: см. rd.
    unsafe { (address as usize as *const u8).read() as u32 }
}
#[inline(always)]
pub fn wr8(address: u32, byte: u32) {
    // SAFETY: см. rd.
    unsafe { (address as usize as *mut u8).write(byte as u8) }
}
#[inline(always)]
pub fn rdv(address: u32) -> Value {
    Value(rd(address))
}
#[inline(always)]
pub fn wrv(address: u32, value: Value) {
    wr(address, value.0)
}
#[inline(always)]
pub fn kind_of(address: u32) -> u8 {
    rd(address) as u8
}
#[inline(always)]
pub fn class_of(address: u32) -> u8 {
    (rd(address) >> 16) as u8
}
#[inline(always)]
pub fn has(address: u32, flag: u32) -> bool {
    rd(address) & flag != 0
}
#[inline(always)]
pub fn set_flag(address: u32, flag: u32) {
    wr(address, rd(address) | flag)
}

/// Виды объектов.
pub mod class {
    pub const PLAIN: u8 = 0;
    pub const ARRAY: u8 = 1;
    pub const FUNCTION: u8 = 2;
    pub const NATIVE: u8 = 3;
    pub const BOUND: u8 = 4;
    pub const ERROR: u8 = 5;
    /// Обёртка простого значения: `new Number(5)`, `Object("текст")`.
    pub const WRAPPER: u8 = 6;
    pub const DATE: u8 = 7;
    pub const REGEXP: u8 = 8;
    pub const MAP: u8 = 9;
    pub const SET: u8 = 10;
    pub const WEAKMAP: u8 = 11;
    pub const WEAKREF: u8 = 12;
    /// Обход массива, строки, Map, Set или найденных совпадений.
    pub const ITERATOR: u8 = 13;
    pub const GENERATOR: u8 = 14;
    pub const PROMISE: u8 = 15;
    pub const PROXY: u8 = 16;
    pub const BUFFER: u8 = 17;
    pub const TYPED: u8 = 18;
    pub const VIEW: u8 = 19;
    pub const ARGUMENTS: u8 = 20;
    /// Объект браузера: узел страницы, событие…
    pub const HOST: u8 = 21;
    pub const COUNT: usize = 22;
}
/// Сколько у объекта этого вида собственных слов и какие из них — значения (по биту на слово).
pub const CLASS_WORDS: [(u8, u8); class::COUNT] = [
    (0, 0),            // PLAIN
    (1, 0),            // ARRAY: длина
    (4, 0b1110),       // FUNCTION: номер, переменные снаружи, где объявлена (для super), поля класса
    (2, 0b10),         // NATIVE: номер, данные
    (3, 0b111),        // BOUND: функция, this, параметры
    (1, 0),            // ERROR
    (1, 1),            // WRAPPER: значение
    (2, 0),            // DATE: время, 8 байтов
    (3, 0b110),        // REGEXP: номер, исходный текст, признаки
    (6, 0b11),         // MAP: записи, корзины, сколько записей, сколько живых, корзин, номер уборки
    (6, 0b11),         // SET
    (1, 1),            // WEAKMAP: закрытое имя, под которым ключи хранят значения
    (1, 0),            // WEAKREF: на кого смотрит — не значение, а адрес, сборщик его не держит
    (4, 0b1001),       // ITERATOR: по чему идём, вид, место, запас
    (6, 0b001111),     // GENERATOR: сохранённые регистры, переменные, функция, new.target, место, состояние
    (4, 0b1110),       // PROMISE: состояние, ответ, кто ждёт, связанное
    (2, 0b11),         // PROXY: объект, обработчики
    (2, 1),            // BUFFER: байты, длина
    (4, 1),            // TYPED: буфер, начало, длина, вид
    (3, 1),            // VIEW: буфер, начало, длина
    (1, 0),            // ARGUMENTS: длина
    (4, 0b100),        // HOST: вид, номер, значение, ещё число
];
/// Первое собственное слово объекта.
pub const DATA: u32 = 16;
#[inline(always)]
pub fn data(object: u32, index: u32) -> u32 {
    rd(object + DATA + index * 4)
}
#[inline(always)]
pub fn set_data(object: u32, index: u32, word: u32) {
    wr(object + DATA + index * 4, word)
}
/// У объекта есть свойства с номерами, которые лежат не среди элементов: номер слишком велик, или у свойства есть get и set.
pub const SPARSE: u32 = 1 << 24;
/// Объект браузера, у которого часть свойств вычисляется: `style.color`, `list[3]`, `localStorage.theme`.
pub const EXOTIC: u32 = 1 << 25;
