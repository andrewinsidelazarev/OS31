//! Пул RGB565 и непрозрачности одной страницы. Память берём по мере появления картинок.
//! На экране, в очереди ответов, у писателя кэша и у декодера один и тот же бюджет.
//! Блок возвращает место только после последнего владельца готовой картинки.
use alloc::{sync::Arc, vec::Vec};
use core::{ops::{Deref, DerefMut}, sync::atomic::{AtomicUsize, Ordering::Relaxed}};

pub const LIMIT: usize = 2 << 20;
#[derive(Default)]
struct Usage {
    used: AtomicUsize,
    peak: AtomicUsize,
    recycled: AtomicUsize,
}
#[derive(Clone, Default)]
pub struct Pool(Arc<Usage>, bool);

fn charge(bytes: usize) -> Option<usize> {
    // Крупные куски OS31 выдаёт целыми страницами. Мелкие считаем с выравниванием.
    bytes.checked_next_multiple_of(if bytes > 2032 { 4096 } else { 16 })
}
pub struct Block<T> {
    data: Vec<T>,
    pool: Pool,
    bytes: usize,
}
impl Pool {
    pub fn stats(&self) -> (usize,usize,usize) {
        (self.0.used.load(Relaxed),self.0.peak.load(Relaxed),self.0.recycled.load(Relaxed))
    }
    pub fn free(&self) -> usize {
        LIMIT.saturating_sub(self.0.used.load(Relaxed))
    }
    /// Обычный кэш ограничен LIMIT. Декодер получает право занять
    /// избыток свободной памяти под видимое. При смене кадра Stock::sweep
    /// первым делом отдаёт ушедшие за экран растры сверх бюджета.
    pub(super) fn visible(&self) -> Self {
        Pool(self.0.clone(), true)
    }
    pub fn block<T>(&self, count: usize) -> Option<Block<T>> {
        self.allocate(count, js::room)
    }
    fn allocate<T>(&self, count: usize, room: fn() -> usize) -> Option<Block<T>> {
        let bytes = charge(count.checked_mul(size_of::<T>())?)?;
        let used = self.0.used.load(Relaxed);
        let ceiling = if self.1 && bytes > LIMIT.saturating_sub(used) {
            // Отчёт ОС уже вычел ранее выданные страницы. Новая выдача
            // сохраняет полный резерв JS, включая полосу и сетевой ответ.
            LIMIT.max(used.saturating_add(room().saturating_sub(js::TIGHT)))
        } else {
            LIMIT
        };
        let old = self.0.used.try_update(Relaxed, Relaxed, |n| {
            n.checked_add(bytes).filter(|sum| *sum <= ceiling)
        }).ok()?;
        let mut block = Block { data: Vec::new(), pool: self.clone(), bytes };
        block.data.try_reserve_exact(count).ok()?;
        self.0.peak.fetch_max(old + bytes, Relaxed);
        Some(block)
    }
}
impl<T> Block<T> {
    pub fn recycle(mut self) -> Self {
        self.data.clear();
        self.pool.0.recycled.fetch_add(1, Relaxed);
        self
    }
    /// Убирает из рисунка неиспользованный хвост. За блок по-прежнему
    /// начислена полная ёмкость, пока последний владелец не отпустит его.
    pub fn truncate(&mut self, count: usize) {
        self.data.truncate(count);
    }
    pub fn push(&mut self, value: T) {
        assert!(self.data.len() < self.data.capacity());
        self.data.push(value);
    }
    pub fn fill_zero(&mut self, count: usize) where T: Default + Clone {
        assert!(count <= self.data.capacity());
        self.data.resize(count, T::default());
    }
}
impl<T> Deref for Block<T> {
    type Target = [T];
    fn deref(&self) -> &[T] { &self.data }
}
impl<T> DerefMut for Block<T> {
    fn deref_mut(&mut self) -> &mut [T] { &mut self.data }
}
impl<T> Drop for Block<T> {
    fn drop(&mut self) {
        // Сначала вернуть страницы, затем разрешить выделение другому потоку.
        self.data = Vec::new();
        self.pool.0.used.fetch_sub(self.bytes, Relaxed);
    }
}
#[test]
fn visible_borrows_only_above_the_live_reserve() {
    let a = Pool::default();
    let image = a.block::<u16>(LIMIT/2).unwrap();
    let job = a.visible();
    assert!(job.allocate::<u8>(4096,|| js::TIGHT+4095).is_none());
    let icon = job.allocate::<u8>(4096,|| js::TIGHT+4096).unwrap();
    assert_eq!(a.stats().0,LIMIT+4096);
    assert_eq!(a.free(),0);
    assert!(a.block::<u8>(1).is_none());
    assert!(job.allocate::<u8>(1,|| js::TIGHT).is_none());
    drop(image);
    assert_eq!(a.free(),LIMIT-4096);
    drop(icon);
    assert_eq!(a.free(),LIMIT);
}
#[test]
fn shared_budget_follows_last_owner() {
    let a = Pool::default();
    let b = a.clone();
    let block = Arc::new(a.block::<u16>(LIMIT/2).unwrap());
    let writer = block.clone();
    drop(block);
    assert!(b.block::<u8>(1).is_none());
    drop(writer);
    assert_eq!(a.free(),LIMIT);
    assert_eq!(a.stats().1,LIMIT);
    assert!(a.block::<u16>(usize::MAX).is_none());
    let _rgb = a.block::<u16>(1025).unwrap();
    let _alpha = b.block::<u8>(1025).unwrap();
    assert_eq!(a.stats().0,4096+1040);
}