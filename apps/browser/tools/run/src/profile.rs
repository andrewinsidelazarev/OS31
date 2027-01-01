//! Где программа проводит время: отдельный поток пять раз за миллисекунду смотрит, какую команду исполняет главный.
//! Ответ — файл с адресами; имена функций к ним подставляет tools/profile.py.
use std::{
    collections::HashMap,
    ffi::c_void,
    io::Write,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
};

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentThreadId() -> u32;
    fn OpenThread(access: u32, inherit: i32, id: u32) -> *mut c_void;
    fn SuspendThread(thread: *mut c_void) -> u32;
    fn ResumeThread(thread: *mut c_void) -> u32;
    fn GetThreadContext(thread: *mut c_void, context: *mut Context) -> i32;
    fn GetModuleHandleW(name: *const u16) -> usize;
}
/// Состояние процессора, как его отдаёт Windows. Нужен только указатель команд.
#[repr(C, align(16))]
struct Context([u8; 1232]);
const FLAGS: usize = 0x30;
const RIP: usize = 0xF8;

pub struct Profile {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<HashMap<usize, u32>>>,
}
impl Profile {
    /// Следить за потоком, который это вызвал.
    pub fn start() -> Profile {
        // SAFETY: обычные вызовы Windows; поток жив, пока его слушают.
        let target = unsafe { OpenThread(0x0002 | 0x0008 | 0x0040, 0, GetCurrentThreadId()) } as usize;
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let thread = std::thread::spawn(move || {
            let (mut hits, target) = (HashMap::new(), target as *mut c_void);
            // SAFETY: модуль без имени — это сама программа.
            let base = unsafe { GetModuleHandleW(core::ptr::null()) };
            while !flag.load(Relaxed) {
                let start = std::time::Instant::now();
                while start.elapsed().as_micros() < 200 {
                    std::hint::spin_loop();
                }
                let mut context = Context([0; 1232]);
                context.0[FLAGS..FLAGS + 4].copy_from_slice(&0x10_0001u32.to_le_bytes());
                // SAFETY: пока поток стоит, здесь не берут память: он мог остановиться внутри распределителя.
                let good = unsafe {
                    SuspendThread(target);
                    let good = GetThreadContext(target, &mut context);
                    ResumeThread(target);
                    good
                };
                if good != 0 {
                    let mut at = [0; 8];
                    at.copy_from_slice(&context.0[RIP..RIP + 8]);
                    *hits.entry(usize::from_le_bytes(at).wrapping_sub(base)).or_insert(0) += 1;
                }
            }
            hits
        });
        Profile { stop, thread: Some(thread) }
    }
    pub fn save(mut self, path: &str) {
        self.stop.store(true, Relaxed);
        let Some(Ok(hits)) = self.thread.take().map(|thread| thread.join()) else { return };
        let Ok(mut file) = std::fs::File::create(path) else { return };
        for (at, count) in hits {
            let _ = writeln!(file, "{at:x} {count}");
        }
    }
}
