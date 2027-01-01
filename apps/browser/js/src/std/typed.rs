//! Массивы чисел: ArrayBuffer, Uint8Array и родственники, DataView.
//!
//! Слова ArrayBuffer: 0 — ячейка с байтами, 1 — длина. Слова массива и DataView: 0 — буфер, 1 — первый байт, 2 — длина, 3 — вид.
use super::*;
use crate::convert::to_int32;
use alloc::vec::Vec;

const BIG: u32 = 9;
const NAMES: [&str; 11] = [
    "Int8Array", "Uint8Array", "Uint8ClampedArray", "Int16Array", "Uint16Array", "Int32Array", "Uint32Array", "Float32Array", "Float64Array", "BigInt64Array",
    "BigUint64Array",
];
const SIZES: [u32; 11] = [1, 1, 1, 2, 2, 4, 4, 4, 8, 8, 8];

pub fn length(object: u32) -> u32 {
    data(object, 2)
}
fn kind_of_array(object: u32) -> u32 {
    data(object, 3)
}
/// Первый байт массива в памяти.
fn start(object: u32) -> usize {
    (data(data(object, 0), 0) + 8 + data(object, 1)) as usize
}
/// Байты буфера, массива чисел или DataView.
pub fn bytes<'a>(value: Value) -> Option<&'a mut [u8]> {
    if !value.is_object() {
        return None;
    }
    let (from, size) = match class_of(value.0) {
        class::BUFFER => ((data(value.0, 0) + 8) as usize, data(value.0, 1)),
        class::TYPED => (start(value.0), data(value.0, 2) * SIZES[kind_of_array(value.0) as usize]),
        class::VIEW => (start(value.0), data(value.0, 2)),
        _ => return None,
    };
    // SAFETY: байты лежат в своей ячейке; пока объект жив, она на месте.
    Some(unsafe { core::slice::from_raw_parts_mut(from as *mut u8, size as usize) })
}
fn load(vm: &mut Vm, at: usize, kind: u32) -> Value {
    // SAFETY: номер элемента проверили; адрес может быть невыровненным (DataView).
    unsafe {
        match kind {
            0 => Value::int((at as *const i8).read() as i32),
            1 | 2 => Value::int((at as *const u8).read() as i32),
            3 => Value::int((at as *const i16).read_unaligned() as i32),
            4 => Value::int((at as *const u16).read_unaligned() as i32),
            5 => vm.integer((at as *const i32).read_unaligned()),
            6 => vm.uint((at as *const u32).read_unaligned()),
            7 => vm.number((at as *const f32).read_unaligned() as f64),
            8 => vm.number((at as *const f64).read_unaligned()),
            9 => bigint::make(vm, (at as *const i64).read_unaligned() as i128),
            _ => bigint::make(vm, (at as *const u64).read_unaligned() as i128),
        }
    }
}
/// Число, готовое к записи.
#[derive(Clone, Copy)]
enum Ready {
    Int(i32),
    Double(f64),
    Big(i128),
}
fn ready(vm: &mut Vm, value: Value, kind: u32) -> Res<Ready> {
    if kind >= BIG {
        let value = bigint::from(vm, value)?;
        return Ok(Ready::Big(bigint::get(value)));
    }
    if value.is_int() && kind < 7 {
        return Ok(Ready::Int(if kind == 2 { value.as_int().clamp(0, 255) } else { value.as_int() }));
    }
    let number = vm.to_number(value)?;
    Ok(match kind {
        2 => {
            // Половина округляется к чётному.
            let number = number.clamp(0.0, 255.0);
            let low = crate::float::floor(number);
            let up = number - low > 0.5 || number - low == 0.5 && low as i32 & 1 == 1;
            Ready::Int(low as i32 + up as i32)
        }
        0..=6 => Ready::Int(to_int32(number)),
        _ => Ready::Double(number),
    })
}
fn store(at: usize, kind: u32, value: Ready) {
    // SAFETY: см. load.
    unsafe {
        match (value, kind) {
            (Ready::Int(number), 0..=2) => (at as *mut u8).write(number as u8),
            (Ready::Int(number), 3 | 4) => (at as *mut u16).write_unaligned(number as u16),
            (Ready::Int(number), _) => (at as *mut i32).write_unaligned(number),
            (Ready::Double(number), 7) => (at as *mut f32).write_unaligned(number as f32),
            (Ready::Double(number), _) => (at as *mut f64).write_unaligned(number),
            (Ready::Big(number), _) => (at as *mut u64).write_unaligned(number as u64),
        }
    }
}
impl Vm {
    pub fn typed_get(&mut self, object: u32, index: u32) -> Option<Value> {
        if index >= length(object) {
            return None;
        }
        let kind = kind_of_array(object);
        Some(load(self, start(object) + (index * SIZES[kind as usize]) as usize, kind))
    }
    pub fn typed_set(&mut self, object: u32, index: u32, value: Value) -> Res<()> {
        let kind = kind_of_array(object);
        let value = ready(self, value, kind)?;
        if index < length(object) {
            store(start(object) + (index * SIZES[kind as usize]) as usize, kind, value);
        }
        Ok(())
    }
    pub fn new_buffer(&mut self, size: u32) -> Res<Value> {
        let raw = self.new_raw(size)?;
        let buffer = self.new_class(class::BUFFER, self.p.buffer);
        set_data(buffer, 0, raw);
        set_data(buffer, 1, size);
        Ok(Value(buffer))
    }
    fn view(&mut self, class: u8, proto: Value, buffer: Value, from: u32, size: u32) -> Value {
        let view = self.new_class(class, proto);
        set_data(view, 0, buffer.0);
        set_data(view, 1, from);
        set_data(view, 2, size);
        Value(view)
    }
    /// Новый массив чисел из `count` элементов.
    pub fn new_typed(&mut self, kind: u32, count: u32) -> Res<Value> {
        let buffer = self.new_buffer(count * SIZES[kind as usize])?;
        let proto = proto_of_kind(self, kind);
        let array = self.view(class::TYPED, proto, buffer, 0, count);
        set_data(array.0, 3, kind);
        Ok(array)
    }
}
fn proto_of_kind(vm: &mut Vm, kind: u32) -> Value {
    let p = &vm.p;
    [p.int8, p.uint8, p.clamped, p.int16, p.uint16, p.int32, p.uint32, p.float32, p.float64, p.bigint64, p.biguint64][kind as usize]
}
fn size_from(vm: &mut Vm, value: Value) -> Res<u32> {
    let size = vm.to_integer(value)?;
    if !(0.0..=(1u32 << 30) as f64).contains(&size) {
        return Err(vm.range_error("Invalid typed array length"));
    }
    Ok(size as u32)
}
fn new_buffer(vm: &mut Vm, call: &Call) -> Res<Value> {
    vm.need_new(call, "ArrayBuffer")?;
    let size = size_from(vm, call.at(0))?;
    let buffer = vm.new_buffer(size)?;
    let proto = vm.proto_for(call, vm.p.buffer)?;
    if proto != vm.p.buffer {
        vm.set_proto(buffer.0, proto);
    }
    Ok(buffer)
}
fn is_view(_: &mut Vm, call: &Call) -> Res<Value> {
    Ok(Value::bool(call.at(0).is_class(class::TYPED) || call.at(0).is_class(class::VIEW)))
}
fn buffer_size(vm: &mut Vm, call: &Call) -> Res<Value> {
    vm.need(call.this, class::BUFFER, "ArrayBuffer.prototype.byteLength")?;
    Ok(vm.uint(data(call.this.0, 1)))
}
fn buffer_slice(vm: &mut Vm, call: &Call) -> Res<Value> {
    vm.need(call.this, class::BUFFER, "ArrayBuffer.prototype.slice")?;
    let size = data(call.this.0, 1) as usize;
    let from = vm.to_place(call.at(0), size, 0)?;
    let to = vm.to_place(call.at(1), size, size)?.max(from);
    let copy = vm.new_buffer((to - from) as u32)?;
    if let (Some(target), Some(source)) = (bytes(copy), bytes(call.this)) {
        target.copy_from_slice(&source[from..to]);
    }
    Ok(copy)
}
fn new_typed(vm: &mut Vm, call: &Call, kind: u32) -> Res<Value> {
    vm.need_new(call, NAMES[kind as usize])?;
    let usual = proto_of_kind(vm, kind);
    let proto = vm.proto_for(call, usual)?;
    let (source, size) = (call.at(0), SIZES[kind as usize]);
    let array = if source.is_class(class::BUFFER) {
        let whole = data(source.0, 1);
        let from = size_from(vm, call.at(1))?;
        if from % size != 0 {
            return Err(vm.range_error("start offset of typed array should be a multiple of its element size"));
        }
        let count = if call.at(2) == Value::UNDEF {
            if whole % size != 0 {
                return Err(vm.range_error("byte length of typed array should be a multiple of its element size"));
            }
            whole.saturating_sub(from) / size
        } else {
            size_from(vm, call.at(2))?
        };
        if from > whole || count > (whole - from) / size {
            return Err(vm.range_error("Invalid typed array length"));
        }
        let array = vm.view(class::TYPED, proto, source, from, count);
        set_data(array.0, 3, kind);
        return Ok(array);
    } else if source.is_object() {
        let mut items = Vec::new();
        let method = vm.get(source, vm.sym.iterator)?;
        if !source.is_class(class::TYPED) && !method.is_nullish() {
            vm.for_of(source, |vm, item| {
                vm.temps.push(item);
                items.push(item);
                Ok(())
            })?;
            let array = vm.new_typed(kind, items.len() as u32)?;
            for (index, item) in items.into_iter().enumerate() {
                vm.typed_set(array.0, index as u32, item)?;
            }
            array
        } else {
            let count = if source.is_class(class::TYPED) { length(source.0) as usize } else { array::size_of_list(vm, source)? };
            let array = vm.new_typed(kind, count as u32)?;
            for index in 0..count {
                let item = array::item(vm, source, index)?;
                vm.typed_set(array.0, index as u32, item)?;
            }
            array
        }
    } else {
        let count = size_from(vm, source)?;
        vm.new_typed(kind, count)?
    };
    if proto != usual {
        vm.set_proto(array.0, proto);
    }
    Ok(array)
}
macro_rules! constructors {
    ($($name:ident $kind:literal)*) => {
        $(fn $name(vm: &mut Vm, call: &Call) -> Res<Value> { new_typed(vm, call, $kind) })*
        const CONSTRUCTORS: [crate::Native; 11] = [$($name),*];
    };
}
constructors! { new_0 0 new_1 1 new_2 2 new_3 3 new_4 4 new_5 5 new_6 6 new_7 7 new_8 8 new_9 9 new_10 10 }

fn this(vm: &mut Vm, call: &Call) -> Res<u32> {
    vm.need(call.this, class::TYPED, "TypedArray method")
}
fn get_length(vm: &mut Vm, call: &Call) -> Res<Value> {
    let array = this(vm, call)?;
    Ok(vm.uint(length(array)))
}
fn any_view(vm: &mut Vm, call: &Call) -> Res<u32> {
    if call.this.is_class(class::VIEW) { Ok(call.this.0) } else { this(vm, call) }
}
fn get_buffer(vm: &mut Vm, call: &Call) -> Res<Value> {
    Ok(Value(data(any_view(vm, call)?, 0)))
}
fn get_offset(vm: &mut Vm, call: &Call) -> Res<Value> {
    let from = data(any_view(vm, call)?, 1);
    Ok(vm.uint(from))
}
fn get_bytes(vm: &mut Vm, call: &Call) -> Res<Value> {
    any_view(vm, call)?;
    let size = bytes(call.this).map_or(0, |bytes| bytes.len());
    Ok(vm.uint(size as u32))
}
fn get_tag(vm: &mut Vm, call: &Call) -> Res<Value> {
    Ok(if call.this.is_class(class::TYPED) { vm.name(NAMES[kind_of_array(call.this.0) as usize]) } else { Value::UNDEF })
}
fn set(vm: &mut Vm, call: &Call) -> Res<Value> {
    let array = this(vm, call)?;
    let from = vm.to_integer(call.at(1))?;
    let source = vm.to_object(call.at(0))?;
    let count = if source.is_class(class::TYPED) { length(source.0) as usize } else { array::size_of_list(vm, source)? };
    if from < 0.0 || from + count as f64 > length(array) as f64 {
        return Err(vm.range_error("offset is out of bounds"));
    }
    let (from, kind) = (from as u32, kind_of_array(array));
    if source.is_class(class::TYPED) && kind_of_array(source.0) == kind {
        let size = SIZES[kind as usize] as usize;
        // SAFETY: длины проверены; куски одного буфера могут перекрываться, поэтому copy.
        unsafe { core::ptr::copy(start(source.0) as *const u8, (start(array) + from as usize * size) as *mut u8, count * size) };
        return Ok(Value::UNDEF);
    }
    let mut items = Vec::with_capacity(count);
    for index in 0..count {
        let item = array::item(vm, source, index)?;
        vm.temps.push(item);
        items.push(item);
    }
    for (index, item) in items.into_iter().enumerate() {
        vm.typed_set(array, from + index as u32, item)?;
    }
    Ok(Value::UNDEF)
}
fn subarray(vm: &mut Vm, call: &Call) -> Res<Value> {
    let array = this(vm, call)?;
    let (size, kind) = (length(array) as usize, kind_of_array(array));
    let from = vm.to_place(call.at(0), size, 0)?;
    let to = vm.to_place(call.at(1), size, size)?.max(from);
    let part = vm.view(class::TYPED, proto_of(array), Value(data(array, 0)), data(array, 1) + from as u32 * SIZES[kind as usize], (to - from) as u32);
    set_data(part.0, 3, kind);
    Ok(part)
}
fn slice(vm: &mut Vm, call: &Call) -> Res<Value> {
    let array = this(vm, call)?;
    let (size, kind) = (length(array) as usize, kind_of_array(array));
    let from = vm.to_place(call.at(0), size, 0)?;
    let to = vm.to_place(call.at(1), size, size)?.max(from);
    let copy = vm.new_typed(kind, (to - from) as u32)?;
    let step = SIZES[kind as usize] as usize;
    if let (Some(target), Some(source)) = (bytes(copy), bytes(call.this)) {
        target.copy_from_slice(&source[from * step..to * step]);
    }
    Ok(copy)
}
fn items(vm: &mut Vm, array: u32) -> Vec<Value> {
    let mut items = Vec::with_capacity(length(array) as usize);
    for index in 0..length(array) {
        let item = vm.typed_get(array, index).unwrap_or(Value::UNDEF);
        vm.temps.push(item);
        items.push(item);
    }
    items
}
fn from_items(vm: &mut Vm, kind: u32, items: &[Value]) -> Res<Value> {
    let result = vm.new_typed(kind, items.len() as u32)?;
    for (index, item) in items.iter().enumerate() {
        vm.typed_set(result.0, index as u32, *item)?;
    }
    Ok(result)
}
fn map(vm: &mut Vm, call: &Call) -> Res<Value> {
    let array = this(vm, call)?;
    let function = vm.need_function(call.at(0))?;
    let result = vm.new_typed(kind_of_array(array), length(array))?;
    for index in 0..length(array) {
        let item = vm.typed_get(array, index).unwrap_or(Value::UNDEF);
        let item = vm.call(function, call.at(1), &[item, Value::int(index as i32), call.this])?;
        vm.typed_set(result.0, index, item)?;
    }
    Ok(result)
}
fn filter(vm: &mut Vm, call: &Call) -> Res<Value> {
    let array = this(vm, call)?;
    let function = vm.need_function(call.at(0))?;
    let mut kept = Vec::new();
    for index in 0..length(array) {
        let item = vm.typed_get(array, index).unwrap_or(Value::UNDEF);
        let yes = vm.call(function, call.at(1), &[item, Value::int(index as i32), call.this])?;
        if vm.truth(yes) {
            vm.temps.push(item);
            kept.push(item);
        }
    }
    from_items(vm, kind_of_array(array), &kept)
}
fn sorted(vm: &mut Vm, call: &Call, array: u32) -> Res<Vec<Value>> {
    let mut items = items(vm, array);
    if call.at(0) != Value::UNDEF {
        vm.need_function(call.at(0))?;
        array::sort_list(vm, &mut items, call.at(0))?;
    } else if kind_of_array(array) >= BIG {
        crate::order::sort_by_key(&mut items, |item| bigint::get(*item));
    } else {
        crate::order::sort_by(&mut items, |a, b| Vm::double(*a).total_cmp(&Vm::double(*b)).is_lt());
    }
    Ok(items)
}
fn sort(vm: &mut Vm, call: &Call) -> Res<Value> {
    let array = this(vm, call)?;
    for (index, item) in sorted(vm, call, array)?.into_iter().enumerate() {
        vm.typed_set(array, index as u32, item)?;
    }
    Ok(call.this)
}
fn to_sorted(vm: &mut Vm, call: &Call) -> Res<Value> {
    let array = this(vm, call)?;
    let items = sorted(vm, call, array)?;
    from_items(vm, kind_of_array(array), &items)
}
fn to_reversed(vm: &mut Vm, call: &Call) -> Res<Value> {
    let array = this(vm, call)?;
    let mut items = items(vm, array);
    items.reverse();
    from_items(vm, kind_of_array(array), &items)
}
fn from(vm: &mut Vm, call: &Call) -> Res<Value> {
    if !vm.is_constructor(call.this) {
        return Err(vm.type_error("TypedArray.from requires a constructor"));
    }
    let mut source = call.at(0);
    if call.at(1) != Value::UNDEF {
        let list = vm.new_array();
        let method = vm.get(source, vm.sym.iterator)?;
        if method.is_nullish() {
            let object = vm.to_object(source)?;
            for index in 0..array::size_of_list(vm, object)? {
                let item = array::item(vm, object, index)?;
                vm.push(list, item);
            }
        } else {
            vm.spread(list, source)?;
        }
        for index in 0..data(list.0, 0) {
            let item = Vm::element(list.0, index).unwrap_or(Value::UNDEF);
            let item = vm.call(call.at(1), call.at(2), &[item, Value::int(index as i32)])?;
            vm.store_element(list.0, index, item);
        }
        source = list;
    }
    vm.construct(call.this, &[source], call.this)
}
fn of(vm: &mut Vm, call: &Call) -> Res<Value> {
    let list = vm.array_of(call.args());
    vm.construct(call.this, &[list], call.this)
}
fn values(vm: &mut Vm, call: &Call) -> Res<Value> {
    this(vm, call)?;
    iter::over(vm, call.this, iter::VALUES)
}
fn abstract_class(vm: &mut Vm, _: &Call) -> Res<Value> {
    Err(vm.type_error("Abstract class TypedArray not directly constructable"))
}

// ───────── DataView ─────────

fn new_view(vm: &mut Vm, call: &Call) -> Res<Value> {
    vm.need_new(call, "DataView")?;
    vm.need(call.at(0), class::BUFFER, "DataView")?;
    let (whole, from) = (data(call.at(0).0, 1), size_from(vm, call.at(1))?);
    let size = if call.at(2) == Value::UNDEF { whole.saturating_sub(from) } else { size_from(vm, call.at(2))? };
    if from > whole || size > whole - from {
        return Err(vm.range_error("Start offset is outside the bounds of the buffer"));
    }
    let proto = vm.proto_for(call, vm.p.view)?;
    Ok(vm.view(class::VIEW, proto, call.at(0), from, size))
}
fn in_view(vm: &mut Vm, call: &Call, size: u32) -> Res<usize> {
    let view = vm.need(call.this, class::VIEW, "DataView method")?;
    let at = size_from(vm, call.at(0))?;
    if at + size > data(view, 2) {
        return Err(vm.range_error("Offset is outside the bounds of the DataView"));
    }
    Ok(start(view) + at as usize)
}
fn turn(at: usize, size: u32, little: bool) -> [u8; 8] {
    let mut bytes = [0u8; 8];
    // SAFETY: место проверено.
    unsafe { core::ptr::copy_nonoverlapping(at as *const u8, bytes.as_mut_ptr(), size as usize) };
    if !little {
        bytes[..size as usize].reverse();
    }
    bytes
}
fn view_get(vm: &mut Vm, call: &Call, kind: u32) -> Res<Value> {
    let size = SIZES[kind as usize];
    let at = in_view(vm, call, size)?;
    let bytes = turn(at, size, vm.truth(call.at(1)));
    Ok(load(vm, bytes.as_ptr() as usize, kind))
}
fn view_set(vm: &mut Vm, call: &Call, kind: u32) -> Res<Value> {
    let value = ready(vm, call.at(1), kind)?;
    let size = SIZES[kind as usize];
    let at = in_view(vm, call, size)?;
    store(at, kind, value);
    if !vm.truth(call.at(2)) {
        let bytes = turn(at, size, false);
        // SAFETY: место проверено.
        unsafe { core::ptr::copy_nonoverlapping(bytes.as_ptr(), at as *mut u8, size as usize) };
    }
    Ok(Value::UNDEF)
}
macro_rules! view_methods {
    ($($get:ident $set:ident $kind:literal)*) => {
        $(fn $get(vm: &mut Vm, call: &Call) -> Res<Value> { view_get(vm, call, $kind) }
        fn $set(vm: &mut Vm, call: &Call) -> Res<Value> { view_set(vm, call, $kind) })*
    };
}
view_methods! { get_0 set_0 0 get_1 set_1 1 get_3 set_3 3 get_4 set_4 4 get_5 set_5 5 get_6 set_6 6 get_7 set_7 7 get_8 set_8 8 get_9 set_9 9 get_10 set_10 10 }

#[rustfmt::skip]
pub fn setup(vm: &mut Vm) {
    let buffer = vm.new_proto(vm.p.object);
    vm.p.buffer = buffer;
    vm.class("ArrayBuffer", 1, new_buffer, buffer, &[("get byteLength", 0, buffer_size), ("slice", 2, buffer_slice)],
        &[("isView", 1, is_view), ("get @@species", 0, returns_this)]);
    vm.tag(buffer, "ArrayBuffer");
    let typed = vm.new_proto(vm.p.object);
    vm.p.typed = typed;
    let base = vm.class("TypedArray", 0, abstract_class, typed, array::GENERIC, &[("from", 1, from), ("of", 0, of), ("get @@species", 0, returns_this)]);
    let name = vm.name("TypedArray");
    let _ = vm.delete(vm.global, name);
    vm.table(typed, &[
        ("get length", 0, get_length), ("get buffer", 0, get_buffer), ("get byteOffset", 0, get_offset), ("get byteLength", 0, get_bytes),
        ("get @@toStringTag", 0, get_tag), ("set", 1, set), ("subarray", 2, subarray), ("slice", 2, slice), ("map", 1, map), ("filter", 1, filter),
        ("sort", 1, sort), ("toSorted", 1, to_sorted), ("toReversed", 0, to_reversed), ("values", 0, values),
    ]);
    let key = vm.name("values");
    let values = vm.plain(typed, key);
    vm.hidden(typed, "@@iterator", values);
    let text = vm.plain(vm.p.array, vm.n(N::to_string));
    vm.hidden(typed, "toString", text);
    for kind in 0..11 {
        let proto = vm.new_proto(typed);
        let class = vm.class(NAMES[kind], 3, CONSTRUCTORS[kind], proto, &[], &[]);
        vm.set_proto(class.0, base);
        let size = Value::int(SIZES[kind] as i32);
        vm.fixed(class, "BYTES_PER_ELEMENT", size);
        vm.fixed(proto, "BYTES_PER_ELEMENT", size);
        let p = &mut vm.p;
        *[&mut p.int8, &mut p.uint8, &mut p.clamped, &mut p.int16, &mut p.uint16, &mut p.int32, &mut p.uint32, &mut p.float32, &mut p.float64,
            &mut p.bigint64, &mut p.biguint64][kind] = proto;
    }
    let view = vm.new_proto(vm.p.object);
    vm.p.view = view;
    vm.class("DataView", 1, new_view, view, &[
        ("get buffer", 0, get_buffer), ("get byteOffset", 0, get_offset), ("get byteLength", 0, get_bytes),
        ("getInt8", 1, get_0), ("setInt8", 2, set_0), ("getUint8", 1, get_1), ("setUint8", 2, set_1), ("getInt16", 1, get_3), ("setInt16", 2, set_3),
        ("getUint16", 1, get_4), ("setUint16", 2, set_4), ("getInt32", 1, get_5), ("setInt32", 2, set_5), ("getUint32", 1, get_6), ("setUint32", 2, set_6),
        ("getFloat32", 1, get_7), ("setFloat32", 2, set_7), ("getFloat64", 1, get_8), ("setFloat64", 2, set_8), ("getBigInt64", 1, get_9),
        ("setBigInt64", 2, set_9), ("getBigUint64", 1, get_10), ("setBigUint64", 2, set_10),
    ], &[]);
    vm.tag(view, "DataView");
}
