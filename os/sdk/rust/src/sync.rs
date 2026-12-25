//! Замок и ожидание на слове памяти. `core::sync::atomic` работает как обычно: см. `sdk/atomic.c`.
use crate::{abi, system::*};
use core::{
    cell::UnsafeCell,
    ops::Deref,
    ops::DerefMut,
    sync::atomic::{AtomicU32, Ordering},
    time::Duration,
};

unsafe extern "C" {
    fn os_lock(mutex: *mut u32);
    fn os_unlock(mutex: *mut u32);
}

/// Данные под замком: добраться до них можно, только взяв его.
pub struct Mutex<T: ?Sized> {
    state: UnsafeCell<u32>,
    value: UnsafeCell<T>,
}
unsafe impl<T: ?Sized + Send> Send for Mutex<T> {}
unsafe impl<T: ?Sized + Send> Sync for Mutex<T> {}

impl<T> Mutex<T> {
    pub const fn new(value: T) -> Self {
        Mutex { state: UnsafeCell::new(0), value: UnsafeCell::new(value) }
    }
}
impl<T: ?Sized> Mutex<T> {
    /// Взять замок. Отпустится сам, когда исчезнет `MutexGuard`.
    pub fn lock(&self) -> MutexGuard<'_, T> {
        unsafe { os_lock(self.state.get()) };
        MutexGuard { mutex: self, stay: core::marker::PhantomData }
    }
}

pub struct MutexGuard<'a, T: ?Sized> {
    mutex: &'a Mutex<T>,
    stay: core::marker::PhantomData<*mut ()>, // отпускает замок тот же поток, что взял
}
unsafe impl<T: ?Sized + Sync> Sync for MutexGuard<'_, T> {}
impl<T: ?Sized> Deref for MutexGuard<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        unsafe { &*self.mutex.value.get() }
    }
}
impl<T: ?Sized> DerefMut for MutexGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        unsafe { &mut *self.mutex.value.get() }
    }
}
impl<T: ?Sized> Drop for MutexGuard<'_, T> {
    fn drop(&mut self) {
        unsafe { os_unlock(self.mutex.state.get()) };
    }
}

/// Звонок: один поток сообщает «есть новое», другой ждёт.
///
/// ```ignore
/// loop {
///     let heard = bell.count();       // сначала запомнить, потом смотреть, что нового: иначе звонок между ними пропадёт
///     if !work() { bell.wait(heard, FOREVER); }
/// }
/// ```
pub struct Bell(AtomicU32);
impl Bell {
    pub const fn new() -> Bell {
        Bell(AtomicU32::new(0))
    }
    pub fn ring(&self) {
        self.0.fetch_add(1, Ordering::AcqRel);
        let _ = wake(&self.0, u32::MAX >> 1);
    }
    /// Сколько раз уже звонили.
    pub fn count(&self) -> u32 {
        self.0.load(Ordering::Acquire)
    }
    /// Ждать следующего звонка после `heard`. Он уже был — вернуться сразу.
    pub fn wait(&self, heard: u32, time: Duration) {
        let _ = wait(&self.0, heard, time);
    }
}
impl Default for Bell {
    fn default() -> Self {
        Bell::new()
    }
}

/// Спать, пока в слове лежит `expected` и никто не позвал [`wake`]. Слово уже другое — ошибка `CHANGED` сразу.
pub fn wait(word: &AtomicU32, expected: u32, time: Duration) -> Result {
    unsafe { ask(abi::OS_SYS_WAIT_WORD, [word.as_ptr() as usize, expected as usize, milliseconds(time), 0, 0]) }.map(drop)
}
/// Разбудить до `count` потоков, спящих на слове. Возвращает, сколько разбудили.
pub fn wake(word: &AtomicU32, count: u32) -> Result<u32> {
    unsafe { ask(abi::OS_SYS_WAKE_WORD, [word.as_ptr() as usize, count as usize, 0, 0, 0]) }
}
