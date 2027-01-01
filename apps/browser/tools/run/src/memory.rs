//! Счётчик памяти: сколько кусков взяли, сколько байтов занято сейчас и сколько было занято больше всего.
use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
};

pub struct Counter;
pub static CALLS: AtomicUsize = AtomicUsize::new(0);
pub static NOW: AtomicUsize = AtomicUsize::new(0);
pub static PEAK: AtomicUsize = AtomicUsize::new(0);

/// Кто взял каждый занятый кусок: место в памяти → размер и цепочка вызовов. Ведётся, только если попросили.
static WATCHED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
type Book = std::collections::HashMap<usize, (usize, [usize; DEEP])>;
static BOOK: std::sync::Mutex<Option<Book>> = std::sync::Mutex::new(None);
const DEEP: usize = 24;
thread_local! {
    /// Сама книга тоже берёт память: себя она не записывает.
    static WRITING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
unsafe extern "system" {
    fn RtlCaptureStackBackTrace(skip: u32, count: u32, to: *mut usize, hash: *mut u32) -> u16;
}
fn note(at: usize, size: Option<usize>) {
    if !WATCHED.load(Relaxed) || WRITING.try_with(|flag| flag.replace(true)).unwrap_or(true) {
        return;
    }
    if let Ok(mut book) = BOOK.lock() {
        let book = book.get_or_insert_default();
        match size {
            Some(size) => {
                let mut chain = [0; DEEP];
                // SAFETY: в `chain` ровно `DEEP` мест.
                unsafe { RtlCaptureStackBackTrace(2, DEEP as u32, chain.as_mut_ptr(), std::ptr::null_mut()) };
                book.insert(at, (size, chain));
            }
            None => {
                book.remove(&at);
            }
        }
    }
    let _ = WRITING.try_with(|flag| flag.set(false));
}
pub fn watch() {
    WATCHED.store(true, Relaxed);
}
/// Записать, кто что держит: «байтов кусков адреса…» от самой программы; разбирает `tools/holders.py`.
pub fn write_book(path: &str, base: usize) {
    WATCHED.store(false, Relaxed);
    WRITING.set(true);
    let mut sums: std::collections::HashMap<[usize; DEEP], (usize, usize)> = Default::default();
    if let Some(book) = BOOK.lock().ok().and_then(|mut book| book.take()) {
        for (size, chain) in book.values() {
            let one = sums.entry(*chain).or_default();
            *one = (one.0 + size, one.1 + 1);
        }
    }
    let lines: Vec<String> = sums.iter().map(|(chain, (bytes, count))| format!("{bytes} {count} {}\n", chain.iter().filter(|at| **at != 0).map(|at| format!("{:x}", at.wrapping_sub(base))).collect::<Vec<_>>().join(" "))).collect();
    let _ = std::fs::write(path, lines.concat());
    drop((sums, lines));
    WRITING.set(false);
}
/// Больше этого не давать, байты: так проверяют, что программа переживёт нехватку памяти. 0 — сколько угодно.
pub static LIMIT: AtomicUsize = AtomicUsize::new(0);
/// Столько занято тем, что на плате в память программы не входит: шрифты и кадр экрана.
pub static ASIDE: AtomicUsize = AtomicUsize::new(0);
/// Сверх предела ОС даёт ещё немного: на нужду.
const BORROW: usize = 512 << 10;
/// Занято программой, вместе с кучей JavaScript.
fn all() -> usize {
    (NOW.load(Relaxed) + js::heap::held()).saturating_sub(ASIDE.load(Relaxed))
}
/// Сколько ещё можно взять.
#[allow(dead_code)]
pub fn room() -> Option<usize> {
    let limit = LIMIT.load(Relaxed);
    (limit != 0).then(|| limit.saturating_sub(all()))
}
/// Страница своё сделала: дальше память берёт только проба, и ни счёт, ни предел её не касаются.
static OVER: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
#[allow(dead_code)]
pub fn stop() {
    OVER.store(true, Relaxed);
    LIMIT.store(0, Relaxed);
}
/// Всё, что занято сейчас, — шрифты и кадр: дальше считается только страница.
#[allow(dead_code)]
pub fn set_aside() {
    ASIDE.store(NOW.load(Relaxed), Relaxed);
    PEAK.store(0, Relaxed);
}
/// Сделать работу стенда, которой у настоящей программы нет: ни счёт, ни предел её не касаются. Что взято внутри, внутри и отдать.
#[allow(dead_code)]
pub fn quietly<T>(work: impl FnOnce() -> T) -> T {
    let old = WRITING.replace(true);
    let done = work();
    WRITING.set(old);
    done
}
/// Память самой книги странице не в счёт.
fn own() -> bool {
    WRITING.try_with(|flag| flag.get()).unwrap_or(true)
}
fn gave(size: usize) {
    if !own() {
        NOW.fetch_sub(size, Relaxed);
    }
}
fn took(size: usize) {
    if own() {
        return;
    }
    CALLS.fetch_add(1, Relaxed);
    NOW.fetch_add(size, Relaxed);
    if !OVER.load(Relaxed) {
        PEAK.fetch_max(all(), Relaxed);
    }
    let limit = LIMIT.load(Relaxed);
    if limit != 0 && all() > limit + BORROW {
        LIMIT.store(0, Relaxed);
        eprintln!("no memory for {size} bytes\n{}", std::backtrace::Backtrace::force_capture());
        std::process::exit(3);
    }
}
// SAFETY: всю работу делает системный распределитель, здесь только счёт.
unsafe impl GlobalAlloc for Counter {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        took(layout.size());
        let at = unsafe { System.alloc(layout) };
        note(at as usize, Some(layout.size()));
        at
    }
    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        gave(layout.size());
        note(at as usize, None);
        unsafe { System.dealloc(at, layout) }
    }
    unsafe fn realloc(&self, at: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        gave(layout.size());
        took(size);
        note(at as usize, None);
        let at = unsafe { System.realloc(at, layout, size) };
        note(at as usize, Some(size));
        at
    }
}
/// «Кусков …, занято …, было …» с прошлого вопроса.
pub fn report() -> String {
    let (calls, now, peak) = (CALLS.swap(0, Relaxed), all(), PEAK.swap(all(), Relaxed));
    format!("allocations {calls}, memory {} KB, peak {} KB", now >> 10, peak >> 10)
}
