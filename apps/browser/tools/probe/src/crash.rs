//! Программа сломалась — обратилась к чужой памяти: показать, где это случилось. Windows зовёт нашу функцию раньше, чем закрыть программу.
use std::ffi::c_void;

#[repr(C)]
struct Record {
    code: u32,
    flags: u32,
    next: *const Record,
    address: *const c_void,
    count: u32,
    details: [usize; 15],
}
#[repr(C)]
struct Pointers {
    record: *const Record,
    context: *const c_void,
}
unsafe extern "system" {
    fn GetModuleHandleW(name: *const u16) -> usize;
    fn AddVectoredExceptionHandler(first: u32, handler: extern "system" fn(*const Pointers) -> i32) -> *mut c_void;
}
extern "system" fn caught(about: *const Pointers) -> i32 {
    // SAFETY: Windows передаёт описание, которое живёт до конца этой функции.
    let record = unsafe { &*(*about).record };
    if record.code == 0xC000_0005 {
        // SAFETY: без имени — сама программа. По такому адресу строку исходника называет addr2line.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) };
        println!("crash at {:#x}, address {:#x}", record.address as usize - base + 0x1_4000_0000, record.details[1]);
        // Кто звал: адреса возврата лежат на стеке. В описании процессора вершина стека — слово 19. Имена даёт `tools/crash.py`.
        let mut at = unsafe { *((*about).context as *const usize).add(19) } as *const usize;
        let mut list = String::new();
        for _ in 0..600 {
            let word = unsafe { at.read_volatile() };
            if (base + 0x1000..base + 0x200_0000).contains(&word) {
                list.push_str(&format!(" {:#x}", word - base));
            }
            at = unsafe { at.add(1) };
        }
        println!("stack{list}");
        std::process::exit(139);
    }
    0
}
pub fn watch() {
    // SAFETY: функция живёт столько же, сколько программа.
    unsafe {
        AddVectoredExceptionHandler(1, caught);
    }
}
