//! Объекты, их формы и свойства.
//!
//! Объект: `[вид][форма][ещё значения][элементы][собственные слова вида…][первые значения…]`.
//!
//! Форма говорит, какие у объекта свойства и под каким номером лежит значение каждого. Сто объектов `{x, y}` делят одну форму и
//! хранят только значения. Добавили свойство — объект переходит к следующей форме; переходы запоминаются, поэтому второй объект
//! придёт к той же. Списки имён у форм одной цепочки общие: каждая следующая видит на одно имя больше.
//!
//! Если свойств много или их удаляют, объект получает собственную форму с признаком `UNIQUE`: она меняется на месте.
use crate::{Desc, Res, Vm, heap::Heap, strings::N, strings::chars, value::*};
use alloc::vec::Vec;

/// Свойство можно менять, видно при переборе, можно удалить; вместо значения — пара get и set.
pub const W: u32 = 1;
pub const E: u32 = 2;
pub const C: u32 = 4;
pub const ACC: u32 = 8;
pub const ALL: u32 = W | E | C;
/// Обычные признаки встроенных методов.
pub const HIDDEN: u32 = W | C;

/// Список имён: `[вид][мест][занято][корзин][имена…][признаки, по байту…][корзины…]`. Имена стоят подряд, чтобы при поиске в одну строку
/// кэша их помещалось больше.
const ENTRIES: u32 = 16;
#[inline(always)]
pub fn name_at(props: u32, index: u32) -> u32 {
    props + ENTRIES + index * 4
}
#[inline(always)]
pub fn flags_at(props: u32, index: u32) -> u32 {
    props + ENTRIES + rd(props + 4) * 4 + index
}
/// Начало корзин и сколько байтов в номере: коротким спискам хватает одного.
#[inline(always)]
fn buckets(props: u32) -> (u32, u32) {
    let cap = rd(props + 4);
    (props + ENTRIES + cap * 4 + ((cap + 3) & !3), bucket_size(cap))
}
#[inline(always)]
fn bucket_size(cap: u32) -> u32 {
    if cap < 256 { 1 } else { 4 }
}
#[inline(always)]
fn bucket(table: (u32, u32), at: u32) -> u32 {
    if table.1 == 1 { rd8(table.0 + at) } else { rd(table.0 + at * 4) }
}
/// Списки короче этого просматриваются подряд, длиннее — через таблицу.
const HASHED: u32 = 8;
/// После стольких свойств объект — уже словарь, а не запись с полями.
const MANY: u32 = 128;

/// Собственное свойство объекта, как его нашли.
#[derive(Clone, Copy)]
pub struct Own {
    /// Значение или, с признаком `ACC`, пара функций.
    pub value: Value,
    pub flags: u32,
    /// Где значение лежит. 0 — нигде, его вычислили.
    pub at: u32,
}

#[inline(always)]
pub fn shape_of(object: u32) -> u32 {
    rd(object + 4)
}
#[inline(always)]
pub fn proto_of(object: u32) -> Value {
    rdv(shape_of(object) + 4)
}
#[inline(always)]
fn spread(key: u32) -> u32 {
    (key >> 1).wrapping_mul(0x9E37_79B1) >> 7
}
/// Найти свойство в форме: его номер и признаки.
#[inline]
pub fn find(shape: u32, key: Value) -> Option<(u32, u32)> {
    let (props, count) = (rd(shape + 8), rd(shape + 12));
    if count == 0 {
        return None;
    }
    let slots = rd(props + 12);
    if slots == 0 {
        for index in 0..count {
            if rd(name_at(props, index)) == key.0 {
                return Some((index, rd8(flags_at(props, index))));
            }
        }
        return None;
    }
    let table = buckets(props);
    let mut at = spread(key.0) & (slots - 1);
    loop {
        let index = bucket(table, at);
        if index == 0 {
            return None;
        }
        if rd(name_at(props, index - 1)) == key.0 {
            // Список общий: дальние имена принадлежат другим формам.
            return (index <= count).then(|| (index - 1, rd8(flags_at(props, index - 1))));
        }
        at = (at + 1) & (slots - 1);
    }
}
fn index_entry(props: u32, index: u32) {
    let slots = rd(props + 12);
    if slots != 0 {
        let table = buckets(props);
        let mut at = spread(rd(name_at(props, index))) & (slots - 1);
        while bucket(table, at) != 0 {
            at = (at + 1) & (slots - 1);
        }
        if table.1 == 1 { wr8(table.0 + at, index + 1) } else { wr(table.0 + at * 4, index + 1) }
    }
}
/// Адрес значения номер `index`.
#[inline(always)]
pub fn slot(object: u32, index: u32) -> u32 {
    let head = rd(shape_of(object));
    let (base, inside) = (head >> 16 & 0xFF, head >> 24);
    if index < inside { object + (base + index) * 4 } else { rd(object + 8) + 8 + (index - inside) * 4 }
}
/// Мест в таблице быстрого поиска и байтов во всём списке из `cap` имён.
fn props_size(cap: u32) -> (u32, u32) {
    let slots = if cap > HASHED { (cap * 2).next_power_of_two() } else { 0 };
    (slots, ENTRIES + cap * 4 + ((cap + 3) & !3) + (slots * bucket_size(cap) + 3 & !3))
}
fn new_props(heap: &mut Heap, cap: u32) -> u32 {
    let (slots, bytes) = props_size(cap);
    let props = heap.take(bytes);
    wr(props, kind::PROPS as u32);
    wr(props + 4, cap);
    wr(props + 8, 0);
    wr(props + 12, slots);
    for word in 0..(bytes - ENTRIES) / 4 {
        wr(props + ENTRIES + word * 4, 0);
    }
    props
}
/// Дописать имя в список, где есть место.
#[inline]
fn add_entry(props: u32, key: u32, flags: u32) {
    let count = rd(props + 8);
    wr(name_at(props, count), key);
    wr8(flags_at(props, count), flags);
    wr(props + 8, count + 1);
    index_entry(props, count);
}
fn push_prop(heap: &mut Heap, props: u32, count: u32, key: Value, flags: u32) -> u32 {
    let mut props = props;
    // Дописать можно, только если имена этой формы — весь список. Иначе за ними уже стоят чужие.
    if props == 0 || rd(props + 8) != count || count == rd(props + 4) {
        let cap = if props != 0 && rd(props + 8) != count { count + 1 } else { (count * 2).max(4) };
        let more = new_props(heap, cap);
        for index in 0..count {
            add_entry(more, rd(name_at(props, index)), rd8(flags_at(props, index)));
        }
        props = more;
    }
    add_entry(props, key.0, flags);
    props
}

/// Переходы между формами: «была такая, добавили такое свойство — стала вот какая».
#[derive(Default)]
pub struct Moves {
    /// Формы, к которым переходят. С чего и чем — написано в самой форме, см. `origin`.
    table: Vec<u32>,
    count: usize,
}
/// Откуда эта форма взялась: прежняя форма, добавленное имя и его признаки. У формы без свойств — прототип, 0 и устройство объекта.
fn origin(shape: u32) -> (u32, u32, u32) {
    let (parent, count) = (rd(shape + 16), rd(shape + 12));
    if parent == 0 {
        return (rd(shape + 4), 0, rd(shape) & 0xFFFF_0000);
    }
    let props = rd(shape + 8);
    (parent, rd(name_at(props, count - 1)), rd8(flags_at(props, count - 1)))
}
impl Moves {
    fn hash((from, key, flags): (u32, u32, u32)) -> u32 {
        spread(from) ^ spread(key).rotate_left(9) ^ flags ^ flags >> 16
    }
    fn place(&self, (from, key, flags): (u32, u32, u32)) -> usize {
        let mask = self.table.len() - 1;
        let mut at = Self::hash((from, key, flags)) as usize & mask;
        while self.table[at] != 0 && origin(self.table[at]) != (from, key, flags) {
            at = (at + 1) & mask;
        }
        at
    }
    fn get(&mut self, from: u32, key: u32, flags: u32) -> u32 {
        if let Some(size) = crate::strings::wider(self.table.len(), self.count) {
            self.rebuild(size);
        }
        self.table[self.place((from, key, flags))]
    }
    fn put(&mut self, to: u32) {
        let at = self.place(origin(to));
        self.table[at] = to;
        self.count += 1;
    }
    fn rebuild(&mut self, size: usize) {
        let old = core::mem::replace(&mut self.table, alloc::vec![0; size]);
        self.count = 0;
        old.into_iter().filter(|shape| *shape != 0).for_each(|shape| self.put(shape));
    }
    pub fn purge(&mut self, heap: &Heap) {
        // Живая форма держит и прежнюю форму, и прототип: проверять их отдельно не надо.
        let (count, size) = crate::strings::purge_table(&mut self.table, |shape| heap.marked(shape), |shape| Self::hash(origin(shape)));
        self.count = count;
        if let Some(size) = size {
            self.rebuild(size);
        }
    }
}

impl Vm {
    // ───────── Формы ─────────

    fn new_shape(&mut self, flags: u32, proto: Value, props: u32, count: u32, parent: u32) -> u32 {
        let shape = self.heap.take(24);
        wr(shape, kind::SHAPE as u32 | flags);
        wrv(shape + 4, proto);
        wr(shape + 8, props);
        wr(shape + 12, count);
        wr(shape + 16, parent);
        wr(shape + 20, 0);
        shape
    }
    /// Форма без свойств. `words` — сколько собственных слов у вида, `inside` — сколько значений поместить в сам объект.
    pub fn root_shape(&mut self, proto: Value, words: u32, inside: u32) -> u32 {
        // Даже при нечётном числе слов память округляется до пары.
        let inside = if inside < 255 { inside + ((words + inside) & 1) } else { inside };
        let layout = (4 + words) << 16 | inside << 24;
        let known = self.moves.get(proto.0, 0, layout);
        if known != 0 {
            return known;
        }
        if proto.is_cell() {
            set_flag(proto.0, IS_PROTO);
        }
        let shape = self.new_shape(layout, proto, 0, 0, 0);
        self.moves.put(shape);
        shape
    }
    fn next_shape(&mut self, shape: u32, key: Value, flags: u32) -> u32 {
        let known = self.moves.get(shape, key.0, flags);
        if known != 0 {
            return known;
        }
        let count = rd(shape + 12);
        let props = push_prop(&mut self.heap, rd(shape + 8), count, key, flags);
        let next = self.new_shape(rd(shape) & 0xFFFF_0000, rdv(shape + 4), props, count + 1, shape);
        self.moves.put(next);
        next
    }
    /// Дать объекту собственную форму.
    pub fn make_unique(&mut self, object: u32) {
        let shape = shape_of(object);
        if has(shape, UNIQUE) {
            return;
        }
        let count = rd(shape + 12);
        let props = self.copy_props(rd(shape + 8), count);
        let own = self.new_shape(rd(shape) & 0xFFFF_0000 | UNIQUE, rdv(shape + 4), props, count, 0);
        wr(object + 4, own);
    }
    fn copy_props(&mut self, props: u32, count: u32) -> u32 {
        if count == 0 {
            return 0;
        }
        let copy = new_props(&mut self.heap, (count + count / 4).max(2));
        for index in 0..count {
            add_entry(copy, rd(name_at(props, index)), rd8(flags_at(props, index)));
        }
        copy
    }
    /// Свойство собственной формы изменилось не добавлением: кто помнит форму по адресу, должен увидеть новую.
    fn refresh_unique(&mut self, object: u32) {
        let shape = shape_of(object);
        let fresh = self.new_shape(rd(shape), rdv(shape + 4), rd(shape + 8), rd(shape + 12), 0);
        wr(object + 4, fresh);
    }
    /// То, что находили через этот объект, могло измениться.
    #[inline]
    fn touched(&mut self, object: u32) {
        if has(object, IS_PROTO) {
            self.epoch = self.epoch.wrapping_add(1);
        }
    }
    pub fn set_proto(&mut self, object: u32, proto: Value) {
        if proto_of(object) == proto {
            return;
        }
        if proto.is_cell() {
            set_flag(proto.0, IS_PROTO);
        }
        self.touched(object);
        let shape = shape_of(object);
        if rd(shape + 12) == 0 && !has(shape, UNIQUE) {
            let head = rd(shape);
            let root = self.root_shape(proto, (head >> 16 & 0xFF) - 4, head >> 24);
            wr(object + 4, root);
            return;
        }
        self.make_unique(object);
        self.refresh_unique(object);
        wrv(shape_of(object) + 4, proto);
    }

    // ───────── Новые объекты ─────────

    /// Объект вида `class` с формой `shape`. Собственные слова обнулены.
    pub fn new_cell(&mut self, class: u8, shape: u32) -> u32 {
        let head = rd(shape);
        let (base, inside) = (head >> 16 & 0xFF, head >> 24);
        let object = self.heap.take((base + inside) * 4);
        wr(object, kind::OBJECT as u32 | (class as u32) << 16);
        wr(object + 4, shape);
        wr(object + 8, 0);
        wr(object + 12, 0);
        for word in 4..base {
            wr(object + word * 4, 0);
        }
        for word in base..base + inside {
            wrv(object + word * 4, Value::UNDEF);
        }
        object
    }
    pub fn new_class(&mut self, class: u8, proto: Value) -> u32 {
        let shape = self.root_shape(proto, CLASS_WORDS[class as usize].0 as u32, 0);
        self.new_cell(class, shape)
    }
    /// Форма пустого `{}`, в котором есть место на `inside` свойств. Такие объекты заводят на каждом шагу, поэтому формы под рукой.
    #[inline(always)]
    pub fn plain_shape(&mut self, inside: u32) -> u32 {
        match self.plain.get(inside as usize) {
            Some(shape) if *shape != 0 => *shape,
            _ => self.find_plain_shape(inside),
        }
    }
    #[inline(never)]
    fn find_plain_shape(&mut self, inside: u32) -> u32 {
        let shape = self.root_shape(self.p.object, 0, inside);
        if let Some(place) = self.plain.get_mut(inside as usize) {
            *place = shape;
        }
        shape
    }
    pub fn new_object(&mut self) -> Value {
        let shape = self.plain_shape(4);
        Value(self.new_cell(class::PLAIN, shape))
    }
    pub fn new_object_with(&mut self, proto: Value) -> Value {
        let shape = self.root_shape(proto, 0, 4);
        Value(self.new_cell(class::PLAIN, shape))
    }
    pub fn new_array(&mut self) -> Value {
        let shape = self.array_shape;
        Value(self.new_cell(class::ARRAY, shape))
    }
    pub fn array_of(&mut self, items: &[Value]) -> Value {
        let array = self.new_array();
        self.fill(array, items);
        array
    }
    /// Дописать в конец массива.
    pub fn push(&mut self, array: Value, item: Value) {
        let size = data(array.0, 0);
        self.store_element(array.0, size, item);
        set_data(array.0, 0, size + 1);
    }
    pub fn fill(&mut self, array: Value, items: &[Value]) {
        if items.is_empty() {
            return;
        }
        let size = data(array.0, 0);
        if self.reserve(array.0, size + items.len() as u32).is_err() {
            return;
        }
        items.iter().for_each(|item| self.push(array, *item));
    }
    pub fn new_double(&mut self, number: f64) -> Value {
        let cell = self.heap.take(16);
        wr(cell, kind::DOUBLE as u32);
        wr(cell + 4, 0);
        let bits = number.to_bits();
        wr(cell + 8, bits as u32);
        wr(cell + 12, (bits >> 32) as u32);
        Value(cell)
    }
    pub fn new_pair(&mut self, get: Value, set: Value) -> Value {
        let cell = self.heap.take(16);
        wr(cell, kind::PAIR as u32);
        wrv(cell + 4, get);
        wrv(cell + 8, set);
        wr(cell + 12, 0);
        Value(cell)
    }
    pub fn new_raw(&mut self, bytes: u32) -> Res<u32> {
        if !self.heap.room(bytes as usize + 8) {
            return Err(self.range_error("Array buffer allocation failed"));
        }
        let cell = self.heap.take(bytes + 8);
        wr(cell, kind::RAW as u32);
        wr(cell + 4, bytes);
        unsafe { core::ptr::write_bytes((cell + 8) as usize as *mut u8, 0, bytes as usize) };
        Ok(cell)
    }

    // ───────── Элементы ─────────

    /// Ячейка элементов: `[вид][занято][значения…]`. Ёмкость даёт сама куча.
    #[inline(always)]
    pub fn element(object: u32, index: u32) -> Option<Value> {
        let elems = rd(object + 12);
        if elems != 0 && index < rd(elems + 4) {
            let value = rdv(elems + 8 + index * 4);
            return (value != Value::HOLE).then_some(value);
        }
        None
    }
    /// Приготовить место для стольких элементов. Не поместятся — программу страницы останавливаем.
    pub fn reserve(&mut self, object: u32, want: u32) -> Res<()> {
        let elems = rd(object + 12);
        // Биты 16..31 свободны у DENSE. При обычном push не ищем
        // адрес в таблице больших ячеек. Бит 14 оставлен сборщику.
        let mut cap = if elems == 0 { 0 } else { rd(elems) >> 16 };
        if cap == 0xffff && want > cap { cap = (self.heap.cell_bytes(elems) - 8) / 4; }
        if want <= cap {
            return Ok(());
        }
        self.reserve_exactly(object, if cap < 16 { want } else { want.max(cap + cap / 4 + 2) })
    }
    pub fn reserve_exactly(&mut self, object: u32, cap: u32) -> Res<()> {
        let elems = rd(object + 12);
        let bytes = 8 + cap * 4;
        if self.crowded(bytes as usize) {
            return Err(crate::STOP);
        }
        let more = self.heap.take(bytes);
        // Место, которое всё равно округлится вверх, пусть тоже пригодится.
        let capacity = (self.heap.cell_bytes(more) - 8) / 4;
        wr(more, kind::DENSE as u32 | capacity.min(0xffff) << 16);
        let used = if elems == 0 { 0 } else { rd(elems + 4) };
        wr(more + 4, used);
        for index in 0..used {
            wr(more + 8 + index * 4, rd(elems + 8 + index * 4));
        }
        wr(object + 12, more);
        Ok(())
    }
    /// Записать элемент без всяких проверок. Далёкий номер уходит к обычным свойствам: иначе `a[1000000] = 1` заняло бы мегабайты.
    pub fn store_element(&mut self, object: u32, index: u32, value: Value) {
        let elems = rd(object + 12);
        let used = if elems == 0 { 0 } else { rd(elems + 4) };
        if index < used {
            wrv(elems + 8 + index * 4, value);
            return;
        }
        if index > used + 1024 && index > used * 3 || !self.heap.room(index as usize * 6 + 64) {
            set_flag(object, SPARSE);
            self.put_named(object, Value::int(index as i32), value, ALL);
            return;
        }
        if self.reserve(object, index + 1).is_err() {
            return; // программа уже остановлена
        }
        let elems = rd(object + 12);
        for hole in used..index {
            wrv(elems + 8 + hole * 4, Value::HOLE);
        }
        wrv(elems + 8 + index * 4, value);
        wr(elems + 4, index + 1);
    }

    // ───────── Собственные свойства ─────────

    /// Свойство самого объекта. Прокси сюда не приходят.
    pub fn own(&mut self, object: u32, key: Value) -> Option<Own> {
        let class = class_of(object);
        if key.is_int() {
            let index = key.as_int() as u32;
            if key.as_int() < 0 {
                return None;
            }
            if let Some(value) = Vm::element(object, index) {
                let flags = if has(object, FROZEN) {
                    E
                } else if has(object, SEALED) {
                    E | W
                } else {
                    ALL
                };
                return Some(Own { value, flags, at: rd(object + 12) + 8 + index * 4 });
            }
            match class {
                class::TYPED => return self.typed_get(object, index).map(|value| Own { value, flags: ALL, at: 0 }),
                class::WRAPPER if rdv(object + DATA).is_string() => {
                    let string = rdv(object + DATA);
                    if index < rd(string.0 + 4) {
                        return Some(Own { value: self.part(string, index as usize, index as usize + 1), flags: E, at: 0 });
                    }
                }
                _ => {}
            }
            if !has(object, SPARSE | EXOTIC) {
                return None;
            }
        } else if key == self.n(N::length) {
            match class {
                class::ARRAY => {
                    let flags = if has(object, FROZEN) { 0 } else { W };
                    return Some(Own { value: self.number(data(object, 0) as f64), flags, at: 0 });
                }
                class::WRAPPER if rdv(object + DATA).is_string() => {
                    return Some(Own { value: Value::int(rd(data(object, 0) + 4) as i32), flags: 0, at: 0 });
                }
                _ => {}
            }
        }
        if has(object, LAZY) && (key == self.n(N::name) || key == self.n(N::length) || key == self.n(N::prototype)) {
            self.wake(object);
        }
        if let Some((index, flags)) = find(shape_of(object), key) {
            let at = slot(object, index);
            return Some(Own { value: rdv(at), flags, at });
        }
        if has(object, EXOTIC) {
            let hook = self.hooks.get;
            return hook(self, object, key).map(|value| Own { value, flags: ALL, at: 0 });
        }
        None
    }
    /// Новое свойство с обычным именем. Такого ещё нет.
    pub fn put_named(&mut self, object: u32, key: Value, value: Value, flags: u32) {
        let shape = shape_of(object);
        let count = rd(shape + 12);
        let head = rd(shape);
        let inside = head >> 24;
        if count >= inside {
            let slots = rd(object + 8);
            let index = count - inside;
            if slots == 0 || index >= rd(slots + 4) {
                // Первые два поля вместе с заголовком занимают одну минимальную ячейку.
                let cap = if index < 12 { index + 2 } else { index + index / 3 + 2 };
                let bytes = 8 + cap * 4;
                // Рядом удвоится и список имён: проверяем оба сразу, пока ничего не изменили.
                if self.crowded((bytes + props_size(count * 2 + 4).1) as usize) {
                    return;
                }
                let more = self.heap.take(bytes);
                wr(more, kind::SLOTS as u32);
                wr(more + 4, cap);
                for at in 0..cap {
                    wr(more + 8 + at * 4, if at < index { rd(slots + 8 + at * 4) } else { Value::UNDEF.0 });
                }
                wr(object + 8, more);
            }
        }
        if has(shape, UNIQUE) {
            let names = rd(shape + 8);
            if names != 0 && count == rd(names + 4) && self.crowded(props_size(count * 2).1 as usize) {
                return;
            }
            let props = push_prop(&mut self.heap, names, count, key, flags);
            wr(shape + 8, props);
            wr(shape + 12, count + 1);
        } else if count >= MANY {
            self.make_unique(object);
            return self.put_named(object, key, value, flags);
        } else {
            let next = self.next_shape(shape, key, flags);
            wr(object + 4, next);
        }
        wrv(slot(object, count), value);
        self.touched(object);
    }
    fn set_flags(&mut self, object: u32, index: u32, flags: u32) {
        self.make_unique(object);
        self.refresh_unique(object);
        wr8(flags_at(rd(shape_of(object) + 8), index), flags);
        self.touched(object);
    }
    /// Завести или заменить свойство, не спрашивая разрешения: так строятся встроенные объекты и литералы.
    pub fn put(&mut self, object: Value, key: Value, value: Value, flags: u32) {
        let object = object.0;
        if key.is_int() {
            let index = key.as_int() as u32;
            if flags == ALL && !has(object, SPARSE) {
                self.store_element(object, index, value);
                if class_of(object) == class::ARRAY && index >= data(object, 0) {
                    set_data(object, 0, index + 1);
                }
                return;
            }
            // Необычное свойство с номером живёт среди обычных, а на его месте среди элементов — дырка.
            if Vm::element(object, index).is_some() {
                wrv(rd(object + 12) + 8 + index * 4, Value::HOLE);
            }
            set_flag(object, SPARSE);
            if class_of(object) == class::ARRAY && index >= data(object, 0) {
                set_data(object, 0, index + 1);
            }
        }
        if has(object, LAZY) {
            self.wake(object);
        }
        match find(shape_of(object), key) {
            Some((index, had)) => {
                wrv(slot(object, index), value);
                if had != flags {
                    self.set_flags(object, index, flags);
                }
            }
            None => self.put_named(object, key, value, flags),
        }
    }
    /// То же с именем из текста.
    pub fn put_text(&mut self, object: Value, key: &str, value: Value) {
        let key = self.name(key);
        let key = self.string_key(key);
        self.put(object, key, value, ALL);
    }

    // ───────── Чтение и запись ─────────

    /// Прототип, у которого ищут свойства простого значения.
    pub fn primitive_proto(&mut self, value: Value) -> Option<u32> {
        let proto = match value.kind() {
            _ if value.is_int() => self.p.number,
            kind::STRING | kind::ROPE => self.p.string,
            kind::DOUBLE => self.p.number,
            kind::SYMBOL => self.p.symbol,
            kind::BIGINT => self.p.bigint,
            _ if value.is_bool() => self.p.boolean,
            _ => return None,
        };
        Some(proto.0)
    }
    pub fn get(&mut self, object: Value, key: Value) -> Res<Value> {
        self.get_as(object, key, object)
    }
    pub fn get_n(&mut self, object: Value, name: N) -> Res<Value> {
        self.get_as(object, self.n(name), object)
    }
    pub fn get_text(&mut self, object: Value, name: &str) -> Res<Value> {
        let key = self.name(name);
        self.get(object, key)
    }
    /// `receiver` — тот, у кого спросили: свойство могло найтись у прототипа, а `this` в функции get — всё равно он.
    pub fn get_as(&mut self, object: Value, key: Value, receiver: Value) -> Res<Value> {
        let mut at = if object.is_object() {
            object.0
        } else if object.is_string() {
            if key == self.n(N::length) {
                return Ok(Value::int(rd(object.0 + 4) as i32));
            }
            if key.is_int() && (key.as_int() as u32) < rd(object.0 + 4) {
                let index = key.as_int() as usize;
                return Ok(self.part(object, index, index + 1));
            }
            self.p.string.0
        } else {
            match self.primitive_proto(object) {
                Some(proto) => proto,
                None => {
                    let what = if object == Value::NULL { "null" } else { "undefined" };
                    let name = self.key_text(key);
                    return Err(self.type_error(&alloc::format!("Cannot read properties of {what} (reading '{name}')")));
                }
            }
        };
        loop {
            if class_of(at) == class::PROXY {
                return self.proxy_get(at, key, receiver);
            }
            if let Some(own) = self.own(at, key) {
                if own.flags & ACC == 0 {
                    return Ok(own.value);
                }
                let getter = rdv(own.value.0 + 4);
                return if getter == Value::UNDEF { Ok(getter) } else { self.call(getter, receiver, &[]) };
            }
            if key.is_int() && class_of(at) == class::TYPED {
                return Ok(Value::UNDEF);
            }
            let proto = proto_of(at);
            if !proto.is_cell() {
                return Ok(Value::UNDEF);
            }
            at = proto.0;
        }
    }
    /// Записать, как это делает `object[key] = value`. `false` — нельзя: в строгом коде это ошибка, в прежнем — молчание.
    pub fn set(&mut self, object: Value, key: Value, value: Value) -> Res<bool> {
        self.set_as(object, key, value, object)
    }
    pub fn set_n(&mut self, object: Value, name: N, value: Value) -> Res<bool> {
        self.set(object, self.n(name), value)
    }
    pub fn set_as(&mut self, object: Value, key: Value, value: Value, receiver: Value) -> Res<bool> {
        let mut at = if object.is_object() {
            object.0
        } else {
            match self.primitive_proto(object) {
                Some(proto) => proto,
                None => {
                    let what = if object == Value::NULL { "null" } else { "undefined" };
                    let name = self.key_text(key);
                    return Err(self.type_error(&alloc::format!("Cannot set properties of {what} (setting '{name}')")));
                }
            }
        };
        loop {
            if class_of(at) == class::PROXY {
                return self.proxy_set(at, key, value, receiver);
            }
            if key.is_int() && class_of(at) == class::TYPED {
                self.typed_set(at, key.as_int() as u32, value)?;
                return Ok(true);
            }
            if has(at, EXOTIC) {
                let hook = self.hooks.set;
                if hook(self, at, key, value)? {
                    return Ok(true);
                }
            }
            if let Some(own) = self.own(at, key) {
                if own.flags & ACC != 0 {
                    let setter = rdv(own.value.0 + 8);
                    if setter == Value::UNDEF {
                        return Ok(false);
                    }
                    self.call(setter, receiver, &[value])?;
                    return Ok(true);
                }
                if own.flags & W == 0 {
                    return Ok(false);
                }
                if receiver.0 == at {
                    if own.at != 0 {
                        wrv(own.at, value);
                        return Ok(true);
                    }
                    if class_of(at) == class::ARRAY && key == self.n(N::length) {
                        return self.set_length(at, value);
                    }
                    return Ok(false);
                }
                break;
            }
            let proto = proto_of(at);
            if !proto.is_cell() {
                break;
            }
            at = proto.0;
        }
        if !receiver.is_object() {
            return Ok(false);
        }
        if class_of(receiver.0) == class::PROXY || receiver != object {
            // Пишут через чужой объект (Reflect.set, super.x = …): свойство у получателя может уже быть.
            if class_of(receiver.0) != class::PROXY
                && let Some(own) = self.own(receiver.0, key)
            {
                if own.flags & ACC != 0 || own.flags & W == 0 {
                    return Ok(false);
                }
                return self.define(receiver, key, Desc { value: Some(value), ..Desc::default() });
            }
            return self.define(receiver, key, Desc::data(value, ALL));
        }
        if has(receiver.0, NOEXT) {
            return Ok(false);
        }
        self.put(receiver, key, value, ALL);
        Ok(true)
    }
    /// `array.length = …`
    pub fn set_length(&mut self, array: u32, value: Value) -> Res<bool> {
        let number = self.to_number(value)?;
        let size = number as u32;
        if size as f64 != number {
            return Err(self.range_error("Invalid array length"));
        }
        if has(array, FROZEN) {
            return Ok(false);
        }
        self.cut(array, size);
        Ok(true)
    }
    pub fn cut(&mut self, array: u32, size: u32) {
        let elems = rd(array + 12);
        if elems != 0 && size < rd(elems + 4) {
            wr(elems + 4, size);
        }
        if has(array, SPARSE) {
            let shape = shape_of(array);
            let far: Vec<Value> = keys_of(shape).filter(|(key, _)| key.is_int() && key.as_int() as u32 >= size).map(|(key, _)| key).collect();
            far.into_iter().for_each(|key| self.remove(array, key));
        }
        set_data(array, 0, size);
    }
    /// Убрать свойство с обычным именем.
    fn remove(&mut self, object: u32, key: Value) {
        self.make_unique(object);
        self.refresh_unique(object);
        let shape = shape_of(object);
        let Some((index, _)) = find(shape, key) else { return };
        let props = rd(shape + 8);
        wrv(slot(object, index), Value::UNDEF);
        wrv(name_at(props, index), Value::HOLE);
        self.touched(object);
        // Дырок стало больше половины — пора сдвинуть.
        let count = rd(shape + 12);
        let left = keys_of(shape).count() as u32;
        if count > 16 && left * 2 < count {
            let fresh = new_props(&mut self.heap, (left * 2).max(4));
            let mut to = 0;
            for index in 0..count {
                if rdv(name_at(props, index)) == Value::HOLE {
                    continue;
                }
                add_entry(fresh, rd(name_at(props, index)), rd8(flags_at(props, index)));
                let value = rdv(slot(object, index));
                wrv(slot(object, to), value);
                to += 1;
            }
            for index in to..count {
                wrv(slot(object, index), Value::UNDEF);
            }
            wr(shape + 8, fresh);
            wr(shape + 12, to);
        }
    }
    pub fn delete(&mut self, object: Value, key: Value) -> Res<bool> {
        if class_of(object.0) == class::PROXY {
            return self.proxy_delete(object.0, key);
        }
        if has(object.0, EXOTIC) {
            let hook = self.hooks.delete;
            if hook(self, object.0, key) {
                return Ok(true);
            }
        }
        let Some(own) = self.own(object.0, key) else { return Ok(true) };
        if own.flags & C == 0 {
            return Ok(false);
        }
        if key.is_int() && Vm::element(object.0, key.as_int() as u32).is_some() {
            wrv(own.at, Value::HOLE);
            return Ok(true);
        }
        self.remove(object.0, key);
        Ok(true)
    }
    pub fn has_property(&mut self, object: Value, key: Value) -> Res<bool> {
        let mut at = object.0;
        loop {
            if class_of(at) == class::PROXY {
                return self.proxy_has(at, key);
            }
            if self.own(at, key).is_some() {
                return Ok(true);
            }
            let proto = proto_of(at);
            if !proto.is_cell() {
                return Ok(false);
            }
            at = proto.0;
        }
    }
    pub fn get_own(&mut self, object: Value, key: Value) -> Res<Option<Own>> {
        if class_of(object.0) == class::PROXY { self.proxy_own(object.0, key) } else { Ok(self.own(object.0, key)) }
    }
    pub fn get_proto(&mut self, object: Value) -> Res<Value> {
        if class_of(object.0) == class::PROXY { self.proxy_proto(object.0) } else { Ok(proto_of(object.0)) }
    }
    /// Имена собственных свойств: сначала номера по возрастанию, потом имена, потом символы — в порядке появления.
    pub fn own_keys(&mut self, object: Value) -> Res<Vec<Value>> {
        if class_of(object.0) == class::PROXY {
            return self.proxy_keys(object.0);
        }
        let object = object.0;
        if has(object, LAZY) {
            self.wake(object);
        }
        let mut keys = Vec::new();
        let elems = rd(object + 12);
        if elems != 0 {
            keys.extend((0..rd(elems + 4)).filter(|index| rdv(elems + 8 + index * 4) != Value::HOLE).map(|index| Value::int(index as i32)));
        }
        match class_of(object) {
            class::TYPED => keys.extend((0..data(object, 2)).map(|index| Value::int(index as i32))),
            class::WRAPPER if rdv(object + DATA).is_string() => {
                keys.extend((0..rd(data(object, 0) + 4)).map(|index| Value::int(index as i32)));
                keys.push(self.n(N::length));
            }
            class::ARRAY => keys.push(self.n(N::length)),
            _ => {}
        }
        if has(object, EXOTIC) {
            let hook = self.hooks.keys;
            hook(self, object, &mut keys);
        }
        let shape = shape_of(object);
        if has(object, SPARSE) {
            keys.extend(keys_of(shape).map(|(key, _)| key).filter(|key| key.is_int()));
            crate::order::sort_by_key(&mut keys, |key| if key.is_int() { key.as_int() } else { i32::MAX });
        }
        keys.extend(keys_of(shape).map(|(key, _)| key).filter(|key| key.is_string()));
        keys.extend(keys_of(shape).map(|(key, _)| key).filter(|key| key.is_symbol() && !has(key.0, PRIVATE)));
        self.temps.extend_from_slice(&keys);
        Ok(keys)
    }
    /// Определить свойство по всем правилам `Object.defineProperty`.
    pub fn define(&mut self, object: Value, key: Value, want: Desc) -> Res<bool> {
        if class_of(object.0) == class::PROXY {
            return self.proxy_define(object.0, key, want);
        }
        let at = object.0;
        if class_of(at) == class::TYPED && key.is_int() {
            if let Some(value) = want.value {
                self.typed_set(at, key.as_int() as u32, value)?;
            }
            return Ok(true);
        }
        let accessor = want.get.is_some() || want.set.is_some();
        let Some(own) = self.own(at, key) else {
            if has(at, NOEXT) {
                return Ok(false);
            }
            let mut flags = want.flags & want.named;
            let value = if accessor {
                flags = flags & !W | ACC;
                self.new_pair(want.get.unwrap_or(Value::UNDEF), want.set.unwrap_or(Value::UNDEF))
            } else {
                want.value.unwrap_or(Value::UNDEF)
            };
            self.put(object, key, value, flags);
            return Ok(true);
        };
        let had_accessor = own.flags & ACC != 0;
        if own.flags & C == 0 {
            // Запретили менять — разрешить обратно нельзя. Можно только то, что ничего не меняет, и запрет записи.
            if want.named & want.flags & C != 0 || (want.named & E != 0 && (want.flags ^ own.flags) & E != 0) {
                return Ok(false);
            }
            if accessor != had_accessor && (accessor || want.value.is_some() || want.named & W != 0) {
                return Ok(false);
            }
            if had_accessor {
                if want.get.is_some_and(|get| get != rdv(own.value.0 + 4)) || want.set.is_some_and(|set| set != rdv(own.value.0 + 8)) {
                    return Ok(false);
                }
            } else if own.flags & W == 0 && (want.named & want.flags & W != 0 || want.value.is_some_and(|value| !self.same_value(value, own.value))) {
                return Ok(false);
            }
        }
        if class_of(at) == class::ARRAY && key == self.n(N::length) {
            if let Some(value) = want.value
                && !self.set_length(at, value)?
            {
                return Ok(false);
            }
            if want.named & W != 0 && want.flags & W == 0 {
                set_flag(at, FROZEN);
            }
            return Ok(true);
        }
        let mut flags = own.flags & !want.named | want.flags & want.named;
        let value = if accessor {
            flags = flags & !W | ACC;
            let (get, set) = if had_accessor { (rdv(own.value.0 + 4), rdv(own.value.0 + 8)) } else { (Value::UNDEF, Value::UNDEF) };
            self.new_pair(want.get.unwrap_or(get), want.set.unwrap_or(set))
        } else if had_accessor && (want.value.is_some() || want.named & W != 0) {
            flags = flags & !ACC & !W | want.flags & want.named & W;
            want.value.unwrap_or(Value::UNDEF)
        } else {
            want.value.unwrap_or(own.value)
        };
        if own.at != 0 && flags == own.flags {
            wrv(own.at, value);
            if flags & ACC != 0 {
                self.touched(at);
            }
            return Ok(true);
        }
        self.put(object, key, value, flags);
        Ok(true)
    }
    /// Запретить добавлять свойства, а с `flags` — ещё и удалять (`C`) или менять (`W`) те, что есть.
    pub fn restrict(&mut self, object: u32, flags: u32) {
        if has(object, LAZY) {
            self.wake(object);
        }
        set_flag(object, NOEXT);
        if flags & W != 0 {
            set_flag(object, FROZEN);
        } else if flags & C != 0 {
            set_flag(object, SEALED);
        }
        if flags == 0 || rd(shape_of(object) + 12) == 0 {
            return;
        }
        self.make_unique(object);
        self.refresh_unique(object);
        let shape = shape_of(object);
        for index in 0..rd(shape + 12) {
            let entry = flags_at(rd(shape + 8), index);
            let mut now = rd8(entry) & !(flags & C);
            if now & ACC == 0 {
                now &= !(flags & W);
            }
            wr8(entry, now);
        }
        self.touched(object);
    }
    pub fn key_text(&mut self, key: Value) -> alloc::string::String {
        if key.is_symbol() {
            let about = rdv(key.0 + 4);
            let text = if about.is_string() { self.chars(about).text() } else { Default::default() };
            return if has(key.0, PRIVATE) { text } else { alloc::format!("Symbol({text})") };
        }
        if key.is_int() { alloc::format!("{}", key.as_int()) } else { chars(self.flat(key)).text() }
    }
}
/// Имена и признаки формы, без удалённых.
pub fn keys_of(shape: u32) -> impl Iterator<Item = (Value, u32)> {
    let props = rd(shape + 8);
    (0..rd(shape + 12)).map(move |index| (rdv(name_at(props, index)), rd8(flags_at(props, index)))).filter(|(key, _)| *key != Value::HOLE)
}
