//! Временный кэш готовых растров. Поток страницы не открывает xmem, не ждёт
//! очередь SPI и не держит замок при обмене. На промахе остаются photos и карта.
use super::{AWAY, BELL, Engine, LACK, room};
use core::{
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use os::{
    Bell, Error, Mutex, Result,
    alloc::sync::Arc,
    bytes_of, bytes_of_mut,
    thread::{self, Thread},
    xmem::{Memory, PAGE, Pages},
};
use web::paint::{
    image::{Stock, Wish},
    ink::Dots,
    pool::Pool,
};

const MAX: usize = 16;
const GUARD: usize = js::LAST + (80 << 10);

#[derive(Clone, Copy)]
struct Entry {
    wish: Wish,
    first: usize,
    bytes: usize,
    serial: u32,
    width: usize,
    height: usize,
    band: (i32, i32),
    fetched: Option<i32>,
}

impl Entry {
    fn end(&self) -> usize {
        self.first + self.bytes.div_ceil(PAGE)
    }
    fn overlaps(&self, other: Self) -> bool {
        self.first < other.end() && other.first < self.end()
    }

    fn from(wish: Wish, dots: &Dots, band: (i32, i32)) -> Option<Self> {
        let (width, height) = (dots.width, dots.height);
        let count = width.checked_mul(height)?;
        if width != dots.stride || count > 65536 || dots.dots.len() < count {
            return None;
        }
        let bytes = dots.bytes();
        if !(8 << 10..=128 << 10).contains(&bytes) {
            return None;
        }
        if let Some(mask) = dots.mask() {
            if mask.len() != if count >= 65536 { count.div_ceil(2) } else { count } {
                return None;
            }
        }
        Some(Self { wish, first: 0, bytes, serial: dots.serial, width, height, band, fetched: None })
    }
}

enum Job {
    Save(Entry, Arc<Dots>),
    Fetch(Entry, Pool),
    Release,
}
enum Done {
    Saved(Entry, usize),
    Fetched(Entry, Option<Arc<Dots>>),
    Released,
}

struct Pipe {
    wake: Bell,
    slot: Mutex<(Option<Job>, Option<Result<Done>>)>,
    quit: AtomicBool,
    cancel: AtomicBool,
}

fn stop(pipe: &Pipe) -> bool {
    pipe.quit.load(Ordering::Acquire) || pipe.cancel.load(Ordering::Acquire) || AWAY.load(Ordering::Acquire) || LACK.load(Ordering::Acquire) != 0
}

fn transfer(job: Job, block: &mut Option<Pages>, pipe: &Pipe) -> Result<Done> {
    if matches!(job, Job::Release) {
        *block = None;
        return Ok(Done::Released);
    }
    if stop(pipe) {
        return Err(Error::BUSY);
    }
    // Открываем драйвер только вместе с первой записью. Если сначала
    // ждать Open, следующий кадр успевает выбросить предложенный растр.
    if let Job::Save(e, _) = &job && block.is_none() {
        // При занятом устройстве помещаемся и в меньшую долю. Выбор
        // физического драйвера и проверка квоты остаются за OS31.
        for n in [MAX, 8, 4] {
            if n < e.end() { break }
            if stop(pipe) {
                return Err(Error::BUSY);
            }
            match Memory::open()?.with_timeout(Duration::from_millis(250)).alloc(n) {
                Ok(pages) => {
                    os::info!("xmem online driver={} session={} pages={}", pages.driver(), pages.session(), n);
                    *block = Some(pages);
                    break;
                }
                Err(Error::NO_SPACE) => continue,
                Err(why) => return Err(why),
            }
        }
        if block.is_none() { return Err(Error::NO_SPACE) }
    }
    let pages = block.as_ref().ok_or(Error::BAD_HANDLE)?;
    let start = os::clock_us();
    match job {
        Job::Save(e, dots) => {
            let at = e.first * PAGE;
            let data = bytes_of(&dots.dots);
            let rgb = e.width * e.height * 2;
            if dots.solid.is_none() {
                // У picture 1.4 RGB и маска уже подряд.
                for (i, piece) in data[..e.bytes].chunks(PAGE).enumerate() {
                    if stop(pipe) {
                        return Err(Error::BUSY);
                    }
                    pages.write(at + i * PAGE, piece)?;
                }
            } else {
                for (offset, source) in [(0, &data[..rgb]), (rgb, dots.mask().ok_or(Error::IO)?)] {
                    for (i, piece) in source.chunks(PAGE).enumerate() {
                        if stop(pipe) {
                            return Err(Error::BUSY);
                        }
                        pages.write(at + offset + i * PAGE, piece)?;
                    }
                }
            }
            os::info!("xmem saved #{} bytes={} us={}", e.wish.number, e.bytes, os::clock_us() - start);
            Ok(Done::Saved(e, pages.len()/PAGE))
        }
        Job::Fetch(e, pool) => {
            if room() < e.bytes + GUARD {
                return Ok(Done::Fetched(e, None));
            }
            let n = e.bytes.div_ceil(2);
            let Some(mut buf) = pool.block::<u16>(n) else { return Ok(Done::Fetched(e, None)) };
            buf.fill_zero(n);
            for (i, piece) in bytes_of_mut(&mut buf)[..e.bytes].chunks_mut(PAGE).enumerate() {
                if stop(pipe) {
                    return Err(Error::BUSY);
                }
                pages.read((e.first + i) * PAGE, piece)?;
            }
            // Содержимое исходного растра неизменно, сохраняем и его serial.
            let dots = Dots { serial: e.serial, width: e.width, height: e.height, stride: e.width, dots: buf, solid: None };
            os::info!("xmem read #{} bytes={} us={}", e.wish.number, e.bytes, os::clock_us() - start);
            Ok(Done::Fetched(e, Some(Arc::new(dots))))
        }
        _ => unreachable!(),
    }
}

fn worker(pipe: Arc<Pipe>) {
    let mut pages = None;
    loop {
        let heard = pipe.wake.count();
        if pipe.quit.load(Ordering::Acquire) {
            break;
        }
        let job = pipe.slot.lock().0.take();
        if let Some(job) = job {
            let result = transfer(job, &mut pages, &pipe);
            if result.is_err() {
                pages = None
            }
            pipe.slot.lock().1 = Some(result);
            BELL.ring();
        } else {
            pipe.wake.wait(heard, Duration::from_secs(30));
        }
    }
}

struct Link {
    pipe: Arc<Pipe>,
    _thread: Thread<()>,
}
impl Link {
    fn start() -> Result<Self> {
        let pipe = Arc::new(Pipe { wake: Bell::new(), slot: Mutex::new((None, None)), quit: AtomicBool::new(false), cancel: AtomicBool::new(false) });
        let task = pipe.clone();
        let thread = thread::spawn(12 << 10, 3, move || worker(task))?;
        Ok(Self { pipe, _thread: thread })
    }
}
impl Drop for Link {
    fn drop(&mut self) {
        self.pipe.quit.store(true, Ordering::Release);
        self.pipe.wake.ring();
    }
}

#[derive(Default)]
pub(super) struct Cache {
    link: Option<Link>,
    entries: [Option<Entry>; MAX],
    count: usize,
    cursor: usize,
    busy: bool,
    discard: bool,
    round: u32,
    retry: u64,
    y: i32,
    pub(super) back: bool,
    hits: u32,
    pub(super) scan: bool,
}
impl Cache {
    fn submit(&mut self, job: Job) {
        let pipe = &self.link.as_ref().unwrap().pipe;
        debug_assert!(!self.busy);
        self.busy = true;
        pipe.cancel.store(false, Ordering::Release);
        pipe.slot.lock().0 = Some(job);
        pipe.wake.ring();
    }
    pub(super) fn pressure(&mut self) {
        self.reset(self.round);
        self.retry = os::clock_us() + 2_000_000;
    }
    fn reset(&mut self, round: u32) {
        if self.busy
            && let Some(link) = &self.link
        {
            link.pipe.cancel.store(true, Ordering::Release);
        }
        self.scan = false;
        self.entries = [None; MAX];
        self.cursor = 0;
        self.round = round;
        self.back = false;
        self.y = 0;
        self.hits = 0;
        self.discard |= self.count > 0 || self.busy;
    }
    // Результат прежней страницы нельзя принять даже при тех же номере и размере.
    fn poll(&mut self, stock: Option<&mut Stock>, now: u64) -> Option<((i32, i32), bool)> {
        if self.busy {
            let result = self.link.as_ref().unwrap().pipe.slot.lock().1.take();
            let result = result?;
            self.busy = false;
            match result {
                Err(why) => {
                    self.entries = [None; MAX];
                    self.count = 0;
                    self.cursor = 0;
                    self.discard = false;
                    self.retry = now + if matches!(why, Error::ABSENT | Error::DENIED) { 300_000_000 } else { 5_000_000 };
                    os::info!("xmem fallback {:?}", why);
                }
                Ok(Done::Released) => {
                    self.count = 0;
                    self.discard = false;
                }
                Ok(Done::Saved(e,n)) => {
                    self.count = n;
                    if !self.discard {
                        self.entries[e.first] = Some(e);
                        self.cursor = e.end();
                    }
                }
                Ok(Done::Fetched(e, Some(dots))) if !self.discard => {
                    let s = stock?;
                    let queued = s.requested(e.wish);
                    if s.accept_ahead(e.wish, dots) {
                        if !queued {
                            s.warm = Some(e.wish);
                        }
                        os::info!("xmem ahead #{} doc={}..{} y={}", e.wish.number, e.band.0, e.band.1, self.y);
                        return Some((e.band, queued));
                    }
                }
                _ => {}
            }
        }
        if self.discard && !self.busy {
            self.discard = false;
            if self.count != 0 {
                self.count = 0;
                self.submit(Job::Release);
            }
        }
        None
    }

    fn approach(&mut self, stock: &mut Stock, free: usize, top: i32, height: i32) -> bool {
        if self.busy || self.count == 0 || free < GUARD + 8192 {
            return false;
        }
        let y = self.y;
        let mut next = None;
        let mut nearest = 541;
        let mut kept = false;
        for entry in self.entries.iter_mut().flatten() {
            if let Some(band) = stock.band(entry.wish.number) {
                entry.band = band
            }
            // Координаты служат только подсказкой. Для подстановки движок
            // заново сверяет номер рисунка и размер, включая масштаб CSS.
            let distance = if self.back { y.saturating_add(top).saturating_sub(entry.band.1) } else { entry.band.0.saturating_sub(y.saturating_add(height)) };
            // При переходе между копированием и PAN высота неподвижной
            // шапки может на один такт стать нулевой. Это не новый подход
            // к картинке. Повтор разрешаем по пройденному пути или развороту.
            if !(-128..=540).contains(&distance) {
                continue;
            }
            if stock.warm == Some(entry.wish) && stock.has_raster(entry.wish) {
                kept = true;
            }
            // Не читать один и тот же растр на каждый шаг, если места для него
            // всё равно нет. У края экрана оставляем шанс срочной подкачке.
            if distance >= nearest
                || entry.fetched.is_some_and(|last| last == y || (last.abs_diff(y) < 128 && distance > 80))
                || entry.bytes + GUARD > free
                || stock.has_raster(entry.wish)
                || entry.bytes > stock.pool.free()
            {
                continue;
            }
            nearest = distance;
            next = Some(entry.first);
        }
        if kept {
            return false;
        }
        stock.warm = None;
        if let Some(i) = next {
            let entry = self.entries[i].as_mut().unwrap();
            entry.fetched = Some(y);
            let e = *entry;
            self.submit(Job::Fetch(e, stock.pool.clone()));
            return true;
        }
        false
    }

    fn store(&mut self, stock: &mut Stock, now:u64) {
        if self.busy || !self.scan {
            return;
        }
        self.scan = false;
        let mut candidate = None;
        stock.cold(&mut |wish, dots, band| {
            let Some(band) = band else { return false };
            if self.entries.iter().flatten().any(|e| e.wish == wish) {
                return false;
            }
            if let Some(e) = Entry::from(wish, dots, band)
                && (self.count==0 || e.end() <= self.count)
            {
                candidate = Some((e, dots.clone()));
                return true;
            }
            false
        });
        let Some((mut e, dots)) = candidate else { return };
        if self.link.is_none() {
            let Ok(link) = Link::start() else {
                self.retry = now + 5_000_000;
                return;
            };
            self.link = Some(link);
        }

        e.fetched = Some(self.y);
        if self.cursor + e.end() <= self.count {
            e.first = self.cursor
        }
        // Кольцо из страниц. Индекс публикуется только после подтверждения
        // последней части. Повторно использованные адреса забываем до записи.
        for slot in &mut self.entries {
            if slot.is_some_and(|old| e.overlaps(old)) {
                *slot = None
            }
        }
        self.submit(Job::Save(e, dots));
    }
}

impl Engine {
    pub(super) fn ahead(&mut self, now: u64) {
        let round = self.tab.round();
        let cache = &mut self.cache;
        let away = AWAY.load(Ordering::Acquire) || LACK.load(Ordering::Acquire) != 0;
        if round != cache.round || (away || self.tab.page.is_none()) && cache.count != 0 {
            cache.reset(round);
        }
        if away || self.tab.page.is_none() {
            cache.poll(None, now);
            return;
        }
        let w = self.tab.page.as_mut().unwrap().world();
        let stock = &mut w.stock;
        let y = w.layout.scroll.1 as i32;
        if y != cache.y {
            // При чистом PAN не вызывается paint. Новый набор видимых
            // растров всё равно может вытеснить предыдущий.
            cache.scan=true;
            let back = y < cache.y;
            if back != cache.back {
                for entry in cache.entries.iter_mut().flatten() {
                    entry.fetched = None;
                }
                stock.warm = None;
            }
            cache.back = back;
            cache.y = y
        }
        if let Some((band, queued)) = cache.poll(Some(stock), now) {
            self.glide.refresh_band(band);
            // Успели между paint и send. Задание photos уже снято, оно
            // не вызовет следующую сверку пустого места на экране.
            w.redraw |= queued;
        }
        if stock.ahead_hits != cache.hits {
            cache.hits = stock.ahead_hits;
            os::info!("xmem hits={} y={}", cache.hits, y);
        }
        stock.cache_cold = now >= cache.retry;
        if cache.busy || now < cache.retry {
            return;
        }
        if cache.count > 0 && !cache.scan && cache.entries.iter().all(Option::is_none) {
            return;
        }
        let free = room();
        if cache.count == 0 {
            // Пока всё помещается локально, отмечаем положение картинок,
            // но не резервируем страницы и стек фонового потока.
            if free < 448 << 10 || w.layout.root == 0 {
                return;
            }
        }
        if cache.approach(stock, free, w.brush.pan_top().unwrap_or(0), w.view.height as i32) {
            return;
        }
        if !self.glide.in_motion() && free >= 384 << 10 && (free < js::TIGHT || stock.pool.free() < 128 << 10) {
            cache.store(stock, now)
        }
    }
}
