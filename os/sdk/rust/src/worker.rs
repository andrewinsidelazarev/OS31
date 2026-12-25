//! Долгие дела — в отдельном потоке: окно не должно замирать, пока диск ищет папку.
//!
//! ```ignore
//! static DISKS: Worker<Job, Done> = Worker::new();
//! DISKS.start(|job, tell| tell(do_it(job)))?;     // один раз, в начале программы
//! DISKS.give(Job::List(path));                    // положить дело в очередь
//! for done in DISKS.take() { … }                  // забрать, что готово; пока busy(), заглядывать чаще
//! ```
use crate::{Mutex, Result, thread};
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU32, Ordering};
use core::time::Duration;

pub struct Worker<J, D> {
    queue: Mutex<Vec<J>>,
    bell: AtomicU32,
    /// Ответы и сколько дел закончено с тех пор, как их забирали.
    done: Mutex<(Vec<D>, u32)>,
    /// Сколько дел ещё не сделано.
    left: AtomicU32,
}
impl<J: Send + 'static, D: Send + 'static> Worker<J, D> {
    #[allow(clippy::new_without_default)]
    pub const fn new() -> Self {
        Worker { queue: Mutex::new(Vec::new()), bell: AtomicU32::new(0), done: Mutex::new((Vec::new(), 0)), left: AtomicU32::new(0) }
    }
    /// Завести поток. `work` делает одно дело; рассказать о сделанном можно сколько угодно раз.
    pub fn start(&'static self, work: fn(J, &dyn Fn(D))) -> Result {
        let thread = thread::spawn(32 * 1024, 4, move || {
            loop {
                let seen = self.bell.load(Ordering::Acquire);
                let mut queue = self.queue.lock();
                if queue.is_empty() {
                    drop(queue);
                    let _ = crate::wait(&self.bell, seen, crate::FOREVER);
                    continue;
                }
                let job = queue.remove(0);
                drop(queue);
                work(job, &|done| self.done.lock().0.push(done));
                self.done.lock().1 += 1;
            }
        })?;
        core::mem::forget(thread); // работает, пока работает программа
        Ok(())
    }
    /// Положить дело в очередь. Зовёт только главный поток.
    pub fn give(&self, job: J) {
        self.left.store(self.left.load(Ordering::Acquire) + 1, Ordering::Release);
        self.queue.lock().push(job);
        self.bell.store(self.bell.load(Ordering::Acquire).wrapping_add(1), Ordering::Release);
        let _ = crate::wake(&self.bell, 1);
    }
    /// Забрать сделанное.
    pub fn take(&self) -> Vec<D> {
        let (done, finished) = core::mem::take(&mut *self.done.lock());
        self.left.store(self.left.load(Ordering::Acquire).saturating_sub(finished), Ordering::Release);
        done
    }
    pub fn busy(&self) -> bool {
        self.left.load(Ordering::Acquire) > 0
    }
    /// Сколько ждать событий, если больше ждать нечего: пока идёт дело — недолго.
    pub fn pause(&self, otherwise: Duration) -> Duration {
        if self.busy() { otherwise.min(Duration::from_millis(30)) } else { otherwise }
    }
}
