//! Долгие дела — в отдельном потоке: окно не должно замирать, пока диск ищет папку.
//!
//! ```ignore
//! static DISKS: Worker<Job, Done> = Worker::new();
//! DISKS.start(|job, tell| tell(do_it(job)))?;     // один раз, в начале программы
//! DISKS.give(Job::List(path));                    // положить дело в очередь
//! for done in DISKS.take() { … }                  // забрать, что готово; пока busy(), заглядывать чаще
//! ```
//!
//! ПОТОК ЖИВЁТ, ПОКА ЕСТЬ ДЕЛА. Его стек — 32 КБ, а программам нужно по нескольку таких потоков: у «Музыки» их семь. Дела занимают доли секунды, а стек
//! лежал бы занятым всегда. Поэтому поток заводится под первое дело и, не дождавшись следующего, через пару секунд уходит. Не хватило памяти на поток —
//! дело остаётся в очереди, и `take` попробует снова.
use crate::{
    Mutex, Result,
    thread::{self, Thread},
};
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU32, Ordering};
use core::time::Duration;

/// Столько поток ждёт следующего дела: они часто идут одно за другим.
const STAYS: Duration = Duration::from_secs(2);

struct Queue<J> {
    jobs: Vec<J>,
    /// Поток работает или ждёт дела. Меняется только под замком вместе с очередью: иначе дело, положенное в миг, когда поток уходит, осталось бы лежать.
    alive: bool,
}
pub struct Worker<J, D> {
    queue: Mutex<Queue<J>>,
    work: Mutex<Option<fn(J, &dyn Fn(D))>>,
    /// Последний поток: его память отдаём, когда он кончился.
    thread: Mutex<Option<Thread<()>>>,
    bell: AtomicU32,
    /// Ответы и сколько дел закончено с тех пор, как их забирали.
    done: Mutex<(Vec<D>, u32)>,
    /// Сколько дел ещё не сделано.
    left: AtomicU32,
}
impl<J: Send + 'static, D: Send + 'static> Worker<J, D> {
    #[allow(clippy::new_without_default)]
    pub const fn new() -> Self {
        Worker {
            queue: Mutex::new(Queue { jobs: Vec::new(), alive: false }),
            work: Mutex::new(None),
            thread: Mutex::new(None),
            bell: AtomicU32::new(0),
            done: Mutex::new((Vec::new(), 0)),
            left: AtomicU32::new(0),
        }
    }
    /// Сказать, как делать дела. `work` делает одно; рассказать о сделанном можно сколько угодно раз.
    pub fn start(&'static self, work: fn(J, &dyn Fn(D))) -> Result {
        *self.work.lock() = Some(work);
        Ok(())
    }
    /// Положить дело в очередь. Зовёт только главный поток.
    pub fn give(&'static self, job: J) {
        self.left.store(self.left.load(Ordering::Acquire) + 1, Ordering::Release);
        self.queue.lock().jobs.push(job);
        self.bell.store(self.bell.load(Ordering::Acquire).wrapping_add(1), Ordering::Release);
        let _ = crate::wake(&self.bell, 1);
        self.hire();
    }
    /// Дела есть, а потока нет — завести; потока больше нет — отдать его память. Зовёт только главный поток.
    fn hire(&'static self) {
        let mut thread = self.thread.lock();
        if thread.as_ref().is_some_and(Thread::finished) {
            *thread = None;
        }
        let Some(work) = *self.work.lock() else { return };
        {
            let mut queue = self.queue.lock();
            if queue.alive || queue.jobs.is_empty() {
                return;
            }
            queue.alive = true;
        }
        *thread = None; // прежний уже попрощался и вот-вот кончится: дождаться его — мгновение
        match thread::spawn(32 * 1024, 4, move || self.serve(work)) {
            Ok(new) => *thread = Some(new),
            Err(_) => self.queue.lock().alive = false, // памяти сейчас нет: попробуем снова из take
        }
    }
    fn serve(&'static self, work: fn(J, &dyn Fn(D))) {
        loop {
            let seen = self.bell.load(Ordering::Acquire);
            let mut queue = self.queue.lock();
            if queue.jobs.is_empty() {
                drop(queue);
                let waited = crate::wait(&self.bell, seen, STAYS);
                let mut queue = self.queue.lock();
                if waited.is_err() && queue.jobs.is_empty() {
                    queue.alive = false;
                    return;
                }
                continue;
            }
            let job = queue.jobs.remove(0);
            drop(queue);
            work(job, &|done| self.done.lock().0.push(done));
            self.done.lock().1 += 1;
        }
    }
    /// Забрать сделанное.
    pub fn take(&'static self) -> Vec<D> {
        self.hire();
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
