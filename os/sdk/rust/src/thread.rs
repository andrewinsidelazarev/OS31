//! Потоки внутри одного процесса.
use crate::system::*;
use alloc::boxed::Box;
use core::{ffi::c_void, marker::PhantomData, ptr, sync::atomic};

unsafe extern "C" {
    fn os_thread_start(alive: *mut u32, function: extern "C" fn(*mut c_void), argument: *mut c_void, stack: usize, priority: i32) -> i32;
    fn os_join(alive: *mut u32, ms: u32) -> i32;
}

/// Общее место потока и того, кто его запустил.
struct Packet<T> {
    alive: u32, // ядро запишет сюда 0, когда поток совсем кончится
    work: Option<Box<dyn FnOnce() -> T + Send>>,
    result: Option<T>,
}

/// Работающий поток. Если его не дождаться через [`join`](Thread::join), то ждать будет `drop`: ядро напишет в
/// его память, когда поток кончится, поэтому раньше её отдавать нельзя.
pub struct Thread<T> {
    packet: *mut Packet<T>,
    owns: PhantomData<T>,
}
unsafe impl<T: Send> Send for Thread<T> {}

extern "C" fn run<T>(packet: *mut c_void) {
    let packet: *mut Packet<T> = packet.cast();
    unsafe {
        if let Some(work) = (*ptr::addr_of_mut!((*packet).work)).take() {
            let result = work();
            ptr::addr_of_mut!((*packet).result).write(Some(result));
        }
    }
}

/// Запустить поток. `stack` — в байтах, `priority` — от 1 до 10.
pub fn spawn<T: Send + 'static>(stack: usize, priority: u32, work: impl FnOnce() -> T + Send + 'static) -> Result<Thread<T>> {
    let packet = Box::into_raw(Box::new(Packet { alive: 0, work: Some(Box::new(work)), result: None }));
    let thread = Thread { packet, owns: PhantomData }; // не запустится — память отдаст drop: alive остался нулём
    result(unsafe { os_thread_start(ptr::addr_of_mut!((*packet).alive), run::<T>, packet.cast(), stack, priority as i32) })?;
    Ok(thread)
}

impl<T> Thread<T> {
    /// Дождаться конца и забрать результат.
    pub fn join(self) -> T {
        self.finish();
        match unsafe { (*ptr::addr_of_mut!((*self.packet).result)).take() } {
            Some(result) => result,
            None => unreachable!("the thread ended without a result"),
        }
    }
    /// Поток уже кончился: `join` ждать не будет.
    pub fn finished(&self) -> bool {
        unsafe { atomic::AtomicU32::from_ptr(ptr::addr_of_mut!((*self.packet).alive)) }.load(atomic::Ordering::Acquire) == 0
    }
    fn finish(&self) {
        unsafe { os_join(ptr::addr_of_mut!((*self.packet).alive), crate::abi::OS_FOREVER) };
        atomic::fence(atomic::Ordering::Acquire); // увидели конец потока — видим и всё, что он написал
    }
}
impl<T> Drop for Thread<T> {
    fn drop(&mut self) {
        self.finish();
        drop(unsafe { Box::from_raw(self.packet) });
    }
}
