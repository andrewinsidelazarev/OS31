//! Последовательное чтение сжатой части локального фильма. Пока декодеры
//! заняты предыдущим пакетом, следующий запрос к диску уже выполняется.
use core::time::Duration;
use os::{Bell, Call, Mutex, Result, Service, abi::*, alloc::{collections::VecDeque, sync::Arc, vec::Vec}, thread};

const PART: usize = 30 * 1024;
const LIMIT: usize = 96;
const START: usize = 76;
const BACK: usize = 4;
// С быстрого носителя подкачиваем чаще, оставляя место кадрам,
// декодеру и двум поверхностям службы экрана.
const FAST: usize = 16;
const MIN: usize = BACK + 2;

struct Queue {
    base: u64,
    blocks: VecDeque<Vec<u8>>,
    spare: Vec<Vec<u8>>,
    failed: bool,
    closed: bool,
    started: bool,
    limit: usize,
}

impl Queue {
    fn restrict(&mut self, blocks: usize) {
        self.limit = self.limit.min(blocks.max(MIN));
        self.spare.clear();
        self.blocks.truncate(self.limit);
        self.started |= self.blocks.len() >= self.limit;
    }
}

struct Shared {
    queue: Mutex<Queue>,
    changed: Bell,
}

pub struct Reader {
    shared: Arc<Shared>,
    _worker: thread::Thread<()>,
    begin: u64,
    end: u64,
}

impl Reader {
    pub fn start(files: Arc<Service>, handle: u32, begin: u64, end: u64) -> Result<Self> {
        let shared = Arc::new(Shared {
            queue: Mutex::new(Queue { base: begin, blocks: VecDeque::new(), spare: Vec::new(),
                closed: false, failed: false, started: false, limit: LIMIT }),
            changed: Bell::new(),
        });
        let state = shared.clone();
        let worker = thread::spawn(12 * 1024, 6, move || loop {
            let heard = state.changed.count();
            let (at, spare) = {
                let mut q = state.queue.lock();
                if q.closed || q.failed { break }
                let at = q.base + (q.blocks.len() * PART) as u64;
                if at >= end || q.blocks.len() >= q.limit {
                    drop(q);
                    state.changed.wait(heard, Duration::from_secs(1));
                    continue;
                }
                // Не отбираем последние страницы у декодера и экрана.
                let count = q.blocks.len();
                if count >= MIN && count % 4 == 0 && q.spare.is_empty()
                    && os::memory().is_ok_and(|m| m.pages_free.saturating_mul(m.page_size) < 4 * 1024 * 1024) {
                    q.restrict(count);
                    drop(q);
                    state.changed.ring();
                    continue;
                }
                (at, q.spare.pop())
            };
            let mut data = spare.unwrap_or_default();
            let size = (end - at).min(PART as u64) as usize;
            let start = os::clock_us();
            let allocated = data.try_reserve_exact(size.saturating_sub(data.len())).is_ok();
            let ok = allocated && {
                data.resize(size, 0);
                let args = [handle, at as u32, (at >> 32) as u32, FILES_READ_FAST];
                files.call(Call::new(FILES_READ).args(args).receive(&mut data)).is_ok_and(|r| r.size == size)
            };
            let mut q = state.queue.lock();
            if q.base + (q.blocks.len() * PART) as u64 != at || q.blocks.len() >= q.limit { continue }
            if ok {
                q.blocks.push_back(data);
                if !q.started && q.blocks.len() == 1 && os::clock_us() - start < 40_000 {
                    q.restrict(FAST);
                    q.started = true;
                }
                q.started |= q.blocks.len() >= START.min(q.limit) || at + size as u64 == end;
            } else if !allocated && q.blocks.len() >= MIN {
                let n = q.blocks.len();
                q.restrict(n);
            } else {
                q.blocks.clear();
                q.spare.clear();
                q.failed = true;
            }
            drop(q);
            state.changed.ring();
        })?;
        Ok(Self { shared, _worker: worker, begin, end })
    }

    pub fn ready(&self) -> bool {
        let q = self.shared.queue.lock();
        q.started || q.failed
    }

    pub fn direct_limit(&self, pos: u64, size: usize) -> usize {
        if pos < self.begin { (self.begin - pos).min(size as u64) as usize } else { size }
    }

    /// За пределами movi или при ошибке остаётся проверяемое чтение файла.
    pub fn copy(&self, pos: u64, out: &mut [u8]) -> usize {
        if !(self.begin..self.end).contains(&pos) { return 0 }
        loop {
            let heard = self.shared.changed.count();
            let mut q = self.shared.queue.lock();
            if q.failed { return 0 }
            let from = pos.saturating_sub(q.base);
            let n = (from / PART as u64) as usize;
            // Если очередь полна, запрос сразу за последним блоком
            // тоже требует перемотки. Иначе обе стороны ждут места.
            if pos < q.base || n > q.blocks.len() || n >= q.limit {
                q.blocks.clear();
                q.base = self.begin + (pos - self.begin) / PART as u64 * PART as u64;
                drop(q);
                self.shared.changed.ring();
                continue;
            }
            if let Some(part) = q.blocks.get(n) {
                let rest = &part[(from % PART as u64) as usize..];
                let take = rest.len().min(out.len());
                out[..take].copy_from_slice(&rest[..take]);
                if n > BACK {
                    for _ in BACK..n {
                        if let Some(used) = q.blocks.pop_front() {
                            q.spare.push(used);
                            q.base += PART as u64;
                        }
                    }
                    drop(q);
                    self.shared.changed.ring();
                }
                return take;
            }
            drop(q);
            self.shared.changed.wait(heard, Duration::from_millis(100));
        }
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        self.shared.queue.lock().closed = true;
        self.shared.changed.ring();
    }
}
