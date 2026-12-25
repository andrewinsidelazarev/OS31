//! Память для `Vec`, `String` и `Box` — та же куча, что у программ на C (`sdk/runtime.c`).
use alloc::alloc::{GlobalAlloc, Layout};
use core::ffi::c_void;

unsafe extern "C" {
    #[cfg_attr(not(target_arch = "riscv32"), link_name = "host_malloc")]
    fn malloc(bytes: usize) -> *mut c_void;
    #[cfg_attr(not(target_arch = "riscv32"), link_name = "host_calloc")]
    fn calloc(count: usize, bytes: usize) -> *mut c_void;
    #[cfg_attr(not(target_arch = "riscv32"), link_name = "host_realloc")]
    fn realloc(memory: *mut c_void, bytes: usize) -> *mut c_void;
    #[cfg_attr(not(target_arch = "riscv32"), link_name = "host_free")]
    fn free(memory: *mut c_void);
}

/// `malloc` выравнивает на 16 байтов. Кому нужно больше, получает кусок побольше, а перед самими данными
/// лежит его настоящее начало — чтобы было что вернуть.
const ALIGNED: usize = 16;
struct Heap;

unsafe impl GlobalAlloc for Heap {
    unsafe fn alloc(&self, want: Layout) -> *mut u8 {
        unsafe {
            if want.align() <= ALIGNED {
                return malloc(want.size()).cast();
            }
            let whole: *mut u8 = malloc(want.size() + want.align()).cast();
            if whole.is_null() {
                return whole;
            }
            let data = whole.add(want.align() - whole as usize % want.align()); // от 16 байтов до align: место под адрес есть
            data.cast::<*mut u8>().sub(1).write(whole);
            data
        }
    }
    unsafe fn dealloc(&self, data: *mut u8, had: Layout) {
        unsafe {
            let whole = if had.align() <= ALIGNED { data } else { data.cast::<*mut u8>().sub(1).read() };
            free(whole.cast());
        }
    }
    unsafe fn alloc_zeroed(&self, want: Layout) -> *mut u8 {
        unsafe {
            if want.align() <= ALIGNED {
                return calloc(1, want.size()).cast();
            }
            let data = self.alloc(want);
            if !data.is_null() {
                data.write_bytes(0, want.size());
            }
            data
        }
    }
    unsafe fn realloc(&self, data: *mut u8, had: Layout, bytes: usize) -> *mut u8 {
        unsafe {
            if had.align() <= ALIGNED {
                return realloc(data.cast(), bytes).cast();
            }
            let moved = self.alloc(Layout::from_size_align_unchecked(bytes, had.align()));
            if !moved.is_null() {
                moved.copy_from_nonoverlapping(data, bytes.min(had.size()));
                self.dealloc(data, had);
            }
            moved
        }
    }
}

#[global_allocator]
static HEAP: Heap = Heap;

/// Число, у которого годится любой набор битов.
///
/// # Safety
/// Без пустых мест внутри и без запрещённых значений.
pub unsafe trait Plain: Copy {}
unsafe impl Plain for u8 {}
unsafe impl Plain for i16 {}
unsafe impl Plain for u16 {}
unsafe impl Plain for i32 {}
unsafe impl Plain for u32 {}

/// Стереть пароль из памяти. Простую запись компилятор выбросил бы: ведь никто этого больше не прочтёт.
pub fn wipe(secret: &mut [u8]) {
    secret.iter_mut().for_each(|byte| unsafe { core::ptr::write_volatile(byte, 0) });
}

/// Те же числа байтами, младший первый: так их отдают службе и берут у неё.
pub fn bytes_of<T: Plain>(numbers: &[T]) -> &[u8] {
    unsafe { core::slice::from_raw_parts(numbers.as_ptr().cast(), size_of_val(numbers)) }
}
pub fn bytes_of_mut<T: Plain>(numbers: &mut [T]) -> &mut [u8] {
    unsafe { core::slice::from_raw_parts_mut(numbers.as_mut_ptr().cast(), size_of_val(numbers)) }
}
