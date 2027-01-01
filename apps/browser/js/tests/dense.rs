//! Плотные массивы проходят границы страниц и переживают GC.
use js::{Vm, value::Value};

#[test]
fn arrays_keep_values_across_growth_and_gc() {
    let mut vm = Vm::new(12 << 20, 1 << 20);
    let mark = 0usize;
    vm.set_stack(core::hint::black_box(&mark) as *const usize as usize, 1 << 20);
    let array = vm.new_array();
    vm.temps.push(array);
    for index in 0..5000 {
        vm.push(array, Value::int(index));
        if matches!(index, 0 | 1 | 2 | 10 | 99 | 498 | 499 | 500 | 501 | 1000 | 2000 | 4999) {
            vm.collect().unwrap();
            for n in 0..=index {
                assert_eq!(Vm::element(array.0, n as u32), Some(Value::int(n)));
            }
        }
    }
    vm.cut(array.0, 3);
    vm.collect().unwrap();
    assert_eq!(Vm::element(array.0, 3), None);
    vm.store_element(array.0, 6, Value::int(42));
    assert_eq!(Vm::element(array.0, 5), None);
    assert_eq!(Vm::element(array.0, 6), Some(Value::int(42)));
}

#[test]
fn splice_holes_and_map_keep_references() {
    let mut vm = Vm::new(12 << 20, 1 << 20);
    let mark = 0usize;
    vm.set_stack(core::hint::black_box(&mark) as *const usize as usize, 1 << 20);
    vm.eval("var a = [1,,{key:7},4], m = new Map(); m.set(1, a[2]); a.splice(0,1,6,7);", "").unwrap();
    vm.collect().unwrap();
    assert_eq!(vm.eval("a.length===5 && !(2 in a) && a[3]===m.get(1) && a[3].key===7 && a.pop()===4", ""), Ok(Value::TRUE));
    vm.eval("Object.defineProperty(a, 0, {value: 9, enumerable:false});", "").unwrap();
    vm.collect().unwrap();
    assert_eq!(vm.eval("a[0]===9 && Object.keys(a).join(',')==='1,3'", ""), Ok(Value::TRUE));
}

#[test]
fn arrays_at_page_boundary_and_small_arrays() {
    let mut vm = Vm::new(12 << 20, 1 << 20);
    let mark = 0usize;
    vm.set_stack(core::hint::black_box(&mark) as *const usize as usize, 1 << 20);
    for n in [1, 2, 3, 4, 498, 499, 500, 501, 502, 1500, 1534, 1535, 2048, 3200, 65534, 65535, 65536, 67001] {
        let a = vm.new_array();
        vm.temps.push(a);
        vm.reserve_exactly(a.0, n).unwrap();
        for index in 0..n+1 {
            vm.push(a, Value::int(index as i32));
        }
        vm.collect().unwrap();
        for index in 0..n+1 {
            assert_eq!(Vm::element(a.0, index), Some(Value::int(index as i32)));
        }
    }
    for _ in 0..10000 {
        let a = vm.array_of(&[Value::TRUE, Value::FALSE]);
        vm.temps.push(a);
    }
    vm.collect().unwrap();
    let mut count = 0;
    vm.heap.each_live(&mut |cell, bytes| {
        if js::value::kind_of(cell) == js::value::kind::DENSE && js::value::rd(cell + 4) == 2 {
            count += 1;
            assert_eq!(bytes, 16);
        }
    });
    assert!(count >= 10000);
}
