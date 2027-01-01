//! Память для `Vec`, `String` и `Box` — та же куча, что у программ на C (`sdk/runtime.c`).
use crate::{Error, Result};
use alloc::alloc::{GlobalAlloc, Layout};
use core::{
    ffi::c_void,
    hint::black_box,
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
};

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

/// `malloc` выравнивает на 16 байтов, а всё, что больше двух килобайтов, — на целую страницу (`sdk/heap.c`). Кому этого мало, получает
/// кусок побольше, а перед самими данными лежит его настоящее начало — чтобы было что вернуть.
const ALIGNED: usize = 16;
const LARGE: usize = 2048;
/// В проверках на ПК память даёт Windows, и на страницу она не выравнивает.
const PAGE: usize = if cfg!(target_arch = "riscv32") { 4096 } else { ALIGNED };
/// Годится ли кусок таким, каким его даёт `malloc`.
fn ready(layout: Layout) -> bool {
    layout.align() <= ALIGNED || layout.align() <= PAGE && layout.size() > LARGE
}
struct Heap;

unsafe impl GlobalAlloc for Heap {
    unsafe fn alloc(&self, want: Layout) -> *mut u8 {
        unsafe {
            if ready(want) {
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
            let whole = if ready(had) { data } else { data.cast::<*mut u8>().sub(1).read() };
            free(whole.cast());
        }
    }
    unsafe fn alloc_zeroed(&self, want: Layout) -> *mut u8 {
        unsafe {
            if ready(want) {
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
            if ready(had) && ready(Layout::from_size_align_unchecked(bytes, had.align())) {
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

/// Проверяем запас, когда столько набралось с прошлой проверки: одним куском или многими.
const STEP: usize = 16 << 10;
/// Сколько программа должна оставить себе на мелочи.
const SPARE: usize = 128 << 10;
/// Сколько взято с прошлой проверки.
static TAKEN: AtomicUsize = AtomicUsize::new(0);

/// Программа только что взяла кусок в `bytes` байтов, без которого могла бы обойтись. Хватит ли ей теперь на мелочи?
/// Нет — `NO_MEMORY`: кусок надо отдать назад и обойтись меньшим.
///
/// Отказ в таком куске ждут: песню тогда читают по восемь битов, картинку берут мельче. Отказа в сотне байтов под
/// имя или список не ждёт никто, на нём программа падает. А без этой проверки данные забирают всё до последней страницы:
/// 29.12.2026 модуль трекеров, читая песню из сотни звуков, не получил 242 байта — рядом в это время открывали картинку.
/// Поэтому пробуем взять запас и тут же его отдаём: важно не держать его, а знать, что он есть. Небольшие куски
/// считаем вместе: сотня звуков по девять килобайтов съедает память так же, как один на мегабайт.
pub fn spare(bytes: usize) -> Result {
    if TAKEN.fetch_add(bytes, Relaxed) + bytes < STEP {
        return Ok(());
    }
    fits(0)?;
    TAKEN.store(0, Relaxed); // а после отказа счёт остаётся: следующий кусок проверим снова
    Ok(())
}
/// Поместится ли ещё `bytes` байтов, и чтобы на мелочи тоже осталось. Спросить перед делом, в котором память берут, не ожидая отказа:
/// нет её — лучше отказаться сразу и вслух, чем упасть посередине.
pub fn fits(bytes: usize) -> Result {
    // black_box — чтобы компилятор не выбросил пару «взять и сразу отдать» как бесполезную.
    let try_out = black_box(unsafe { malloc(bytes + SPARE) });
    if try_out.is_null() {
        return Err(Error::NO_MEMORY);
    }
    unsafe { free(try_out) };
    Ok(())
}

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
unsafe impl Plain for f32 {}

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
