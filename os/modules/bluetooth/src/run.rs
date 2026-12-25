//! Много дел в одном потоке.
//!
//! Разговор с устройством — это «спросил, дождался ответа, спросил дальше», и таких разговоров сразу несколько. Каждый написан как
//! обычная последовательная функция, `async fn`: где надо ждать, она уступает место другим. Своего потока со стеком ей не нужно.
//!
//! Обычно за тем, что пора продолжить, следит «будильник» (`Waker`). Здесь проще: дел мало, поэтому после каждого сообщения из эфира
//! [`Tasks::turn`] спрашивает каждое, дождалось ли оно своего. Дело, которое изменило что-то для других, зовёт [`stir`], и круг повторяется.
use crate::fault::{Done, Fault};
use core::{
    cell::RefCell,
    future::{Future, poll_fn},
    pin::{Pin, pin},
    sync::atomic::{AtomicBool, Ordering::Relaxed},
    task::{Context, Poll, Waker},
    time::Duration,
};
use os::{
    Mutex,
    alloc::{boxed::Box, vec::Vec},
};

type Task = Pin<Box<dyn Future<Output = ()>>>;

/// Время этого круга и ближайший срок, которого кто-то ждёт; микросекунды.
static CLOCK: Mutex<(u64, u64)> = Mutex::new((0, u64::MAX));
static STIRRED: AtomicBool = AtomicBool::new(false);

/// Переменилось что-то, чего могут ждать другие дела.
pub fn stir() {
    STIRRED.store(true, Relaxed);
}
/// Который час: микросекунды с включения.
pub fn now() -> u64 {
    CLOCK.lock().0
}
pub fn after(time: Duration) -> u64 {
    now() + time.as_micros() as u64
}

/// Проснулись: узнать время заново. Иначе всё, что начнётся до следующего круга, отсчитает свой срок от мига, когда мы заснули.
pub fn woke() {
    CLOCK.lock().0 = os::clock_us();
}

#[derive(Default)]
pub struct Tasks {
    old: RefCell<Vec<Task>>,
    fresh: RefCell<Vec<Task>>,
}
impl Tasks {
    /// Начать ещё одно дело. Можно и из другого дела.
    pub fn add(&self, work: impl Future<Output = ()> + 'static) {
        self.fresh.borrow_mut().push(Box::pin(work));
        stir();
    }
    /// Продвинуть всё, что можно. Возвращает, сколько времени можно спать, если ничего не случится.
    pub fn turn(&self) -> Duration {
        let mut context = Context::from_waker(Waker::noop());
        loop {
            STIRRED.store(false, Relaxed);
            *CLOCK.lock() = (os::clock_us(), u64::MAX);
            let mut old = self.old.take();
            old.append(&mut self.fresh.borrow_mut());
            old.retain_mut(|task| task.as_mut().poll(&mut context).is_pending());
            self.old.replace(old);
            if !STIRRED.load(Relaxed) {
                let (now, next) = *CLOCK.lock();
                return if next == u64::MAX { os::FOREVER } else { Duration::from_micros(next.saturating_sub(now)) };
            }
        }
    }
}

/// Прошёл ли срок. Не прошёл — `turn` проснётся к нему.
pub fn passed(end: u64) -> bool {
    let mut clock = CLOCK.lock();
    if clock.0 < end {
        clock.1 = clock.1.min(end);
    }
    clock.0 >= end
}

/// Ждать, пока `look` не найдёт, что искал.
pub async fn until<T>(mut look: impl FnMut() -> Option<T>) -> T {
    poll_fn(move |_| look().map_or(Poll::Pending, Poll::Ready)).await
}
pub async fn pause(time: Duration) {
    let end = after(time);
    until(|| passed(end).then_some(())).await;
}
/// Дождаться этого часа: микросекунды с включения.
pub async fn at(time: u64) {
    until(|| passed(time).then_some(())).await;
}
/// Вести сразу несколько дел одного разговора. Кончилось любое — кончился и разговор, остальные брошены.
pub async fn race(mut works: Vec<Pin<Box<dyn Future<Output = Done> + '_>>>) -> Done {
    poll_fn(move |context| works.iter_mut().map(|work| work.as_mut().poll(context)).find(Poll::is_ready).unwrap_or(Poll::Pending)).await
}
/// Не дольше этого времени.
pub async fn within<T>(time: Duration, work: impl Future<Output = Done<T>>) -> Done<T> {
    let (end, mut work) = (after(time), pin!(work));
    poll_fn(move |context| match work.as_mut().poll(context) {
        Poll::Pending if passed(end) => Poll::Ready(Err(Fault::Timeout)),
        other => other,
    })
    .await
}
/// Делать `work`, пока `stop` не скажет «хватит» — тогда бросить на полпути.
pub async fn unless<T>(stop: impl FnMut() -> Option<Fault>, work: impl Future<Output = Done<T>>) -> Done<T> {
    let (mut stop, mut work) = (stop, pin!(work));
    poll_fn(move |context| match work.as_mut().poll(context) {
        Poll::Pending => stop().map_or(Poll::Pending, |why| Poll::Ready(Err(why))),
        ready => ready,
    })
    .await
}
