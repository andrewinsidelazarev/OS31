//! То немногое из ящика `os`, что нужно каналу и приказам службы evo, — для стенда, где поток один и ядра нет.
//!
//! Замок здесь ещё и проверяет: на стенде взять его второй раз или ждать с ним в руках — ошибка, на плате это вечное ожидание.
use std::cell::UnsafeCell;
use std::ops::{Deref, DerefMut};
use std::sync::atomic::{AtomicU32, Ordering};

#[rustfmt::skip]
#[allow(dead_code)]
pub mod abi;
/// Структуры договоров этим помечены; стенду они не нужны.
pub unsafe trait Plain {}

#[derive(Clone, Copy)]
pub enum Level {
    Error = 1,
    Warning = 2,
    Info = 3,
}

static TAKEN: AtomicU32 = AtomicU32::new(0);

/// Сейчас служба собралась ждать: замков в руках быть не должно.
pub fn may_wait() {
    if TAKEN.load(Ordering::Relaxed) != 0 {
        die("ожидание под замком");
    }
}
pub fn die(text: &str) -> ! {
    eprintln!("стенд: {text}");
    std::process::abort()
}

pub struct Mutex<T> {
    taken: AtomicU32,
    value: UnsafeCell<T>,
}
unsafe impl<T: Send> Sync for Mutex<T> {}
impl<T> Mutex<T> {
    pub const fn new(value: T) -> Self {
        Mutex { taken: AtomicU32::new(0), value: UnsafeCell::new(value) }
    }
    pub fn lock(&self) -> MutexGuard<'_, T> {
        if self.taken.swap(1, Ordering::Relaxed) != 0 {
            die("замок берут второй раз");
        }
        TAKEN.fetch_add(1, Ordering::Relaxed);
        MutexGuard(self)
    }
}
pub struct MutexGuard<'a, T>(&'a Mutex<T>);
impl<T> Deref for MutexGuard<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        unsafe { &*self.0.value.get() }
    }
}
impl<T> DerefMut for MutexGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        unsafe { &mut *self.0.value.get() }
    }
}
impl<T> Drop for MutexGuard<'_, T> {
    fn drop(&mut self) {
        self.0.taken.store(0, Ordering::Relaxed);
        TAKEN.fetch_sub(1, Ordering::Relaxed);
    }
}
