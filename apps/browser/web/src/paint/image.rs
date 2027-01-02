//! Картинки на странице: `<img>`, картинки фона и всё, что рисуется внутри своей коробки само.
//!
//! Файл картинки маленький, а распакованная она большая: снимок 1000×700 — это почти полтора мегабайта. Поэтому распаковывается только
//! то, что видно, и сразу в том размере, в каком видно. Готовое лежит в запасе (`Stock`), пока хватает места; когда места мало, уходит
//! то, на что дольше всех не смотрели.
//!
//! Распаковывает не страница, а программа браузера: страница говорит, чего ей не хватает (`wish`), и получает ответ (`put`).
use super::{
    ink::{Dots, Shown},
    list::{Painter, Place, inner_radii, mapping, radii, shrunk, snapped},
    shade::is_sharp,
};
use crate::{
    css::{props::p, style::Style, word::w},
    dom::{Id, Space},
    float::{ceil, round},
    font::Fonts,
    layout::At,
    names::n,
    pictures::{Format, Pictures, State},
};
use alloc::{rc::Rc, sync::Arc, vec::Vec};

/// Просьба распаковать картинку: её номер и место, в которое она должна поместиться.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Wish {
    pub number: u32,
    pub width: u32,
    pub height: u32,
}
impl Wish {
    /// Постоянный предел RGB565 + прозрачность. Если файл сообщает об альфе,
    /// не запускаем два дорогих прохода в размере, который в пул не войдёт.
    pub fn for_file(self, file: &[u8]) -> Wish {
        let alpha = if file.starts_with(b"RIFF") && file.get(8..12) == Some(b"WEBP") {
            match file.get(12..16) {
                Some(b"VP8X") => file.get(20).is_some_and(|v| v & 16 != 0),
                Some(b"VP8L") => file.get(24).is_some_and(|v| v & 16 != 0),
                _ => false,
            }
        } else {
            file.starts_with(b"\x89PNG\r\n\x1A\n") && matches!(file.get(25), Some(4 | 6))
        };
        let mut size = self;
        while size.width as usize * size.height as usize * 2
            + if alpha { size.mask_bytes() + 8192 } else { 0 } > super::pool::LIMIT {
            let Some(half) = size.half() else { break };
            size = half;
        }
        size
    }
    /// У больших изображений и карточек сохраняем все цветные точки,
    /// уплотняем только маску (два A4 в байте, младшее первым).
    /// Мелкие значки сохраняют восемь бит прозрачности.
    pub fn mask_bytes(&self) -> usize {
        let n = self.width as usize * self.height as usize;
        if n >= 256 * 256 { n.div_ceil(2) } else { n }
    }
    /// Какой буфер годится следующей картинке при текущем запасе.
    pub fn preferred(self, room: usize) -> Wish {
        let mut size = self;
        // Резерв для следующих карточек и восьми строк ленты. При
        // освобождении кучи перезапрашиваем исходный размер видимых фото.
        if room < 6 * js::LAST && (80 << 10..=256 << 10).contains(&self.need(false))
            && let Some(small) = self.half() {
            size = small;
        }
        while size.need(false) >= 80 << 10 && size.need(false) + 3 * js::LAST > room {
            let Some(half) = size.half() else { break };
            size = half;
        }
        size
    }
    /// Сколько байтов займёт распаковка. Точка — это два байта; пока готовые точки перекладываются на своё место, они лежат в памяти дважды. У
    /// картинки с прозрачностью (`clear`) к этому добавляется байт непрозрачности.
    pub fn need(&self, clear: bool) -> usize {
        self.width as usize * self.height as usize * if clear { 5 } else { 4 }
    }
    /// То же вдвое мельче — если на такой размер не хватило памяти. Нерезкая картинка лучше пустого места: краска сама растянет её до нужного.
    pub fn half(&self) -> Option<Wish> {
        (self.width.max(self.height) > 128).then(|| Wish { number: self.number, width: self.width.div_ceil(2), height: self.height.div_ceil(2) })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preflight_counts_alpha_without_changing_the_box() {
        let full = Wish { number: 7, width: 900, height: 900 };
        assert_eq!(full.for_file(b"RIFF....WEBPVP8X....\x10"), full);
        assert_eq!(full.mask_bytes(),405000);
        let w = Wish { number: 7, width: 960, height: 960 };
        assert_eq!(w.for_file(b"RIFF....WEBPVP8X....\x10"), w.half().unwrap());
        assert_eq!(w.for_file(b"RIFF....WEBPVP8X....\x00"), w);
        assert_eq!(w.for_file(b"RIFF....WEBPVP8L........\x10"), w.half().unwrap());
        assert_eq!(w.for_file(b"RIFF....WEBPVP8L"), w);
        assert_eq!(w.for_file(b"\xff\xd8"),w);
    }
    #[test]
    fn large_photo_and_three_thumbnails_share_one_pool() {
        let pool = super::super::pool::Pool::default();
        let mut keep = Vec::new();
        let _icons = pool.block::<u8>(32 << 10).unwrap();
        for n in [780,260,260,260] {
            let w = Wish { number: 7, width:n, height:n };
            keep.push((pool.block::<u16>((n*n) as usize).unwrap(), pool.block::<u8>(w.mask_bytes()).unwrap()));
        }
        assert_eq!(keep.len(),4);
    }
    fn pair() -> Stock {
        let mut stock = Stock::default();
        for number in [1, 2] {
            stock.wishes.push(Wish { number, width: 256, height: 192 });
        }
        stock
    }
    #[test]
    fn same_decoded_raster_survives_eviction_but_alpha_and_last_word_count() {
        let pool = super::super::pool::Pool::default();
        let mut dots = pool.block::<u16>(9).unwrap();
        dots.fill_zero(9);
        let mut d = Dots { serial:1, width:3, height:3, stride:3, dots, solid:None };
        let key = d.raster_mark();
        d.serial = 93;
        assert_eq!(key,d.raster_mark());
        d.dots[8]=42;
        assert_ne!(key,d.raster_mark());
        d.dots[8]=0;
        let mut mask = pool.block::<u8>(9).unwrap();
        mask.fill_zero(9);
        d.solid=Some(mask);
        let hidden = d.raster_mark();
        assert_ne!(key,hidden);
        d.solid.as_mut().unwrap()[8]=255;
        assert_ne!(hidden,d.raster_mark());
    }
    #[test]
    fn pictures_wait_for_responses_only_when_tight() {
        let mut stock = pair();
        assert_eq!(stock.next_picture(true, true, 0.0), None);
        let one = stock.next_picture(true, false, 120.0).unwrap();
        assert_eq!(one.number, 1);
        assert_eq!(stock.next_picture(true, false, 140.0), None);
        stock.put(one, None);
        assert_eq!(stock.next_picture(true, false, 200.0).unwrap().number, 2);
        let mut free = pair();
        assert!(free.next_picture(false, true, 0.0).is_some());
        assert!(free.next_picture(false, true, 0.0).is_some());
    }
    #[test]
    fn release_reopens_exhausted_thumbnail_and_preserves_pixels() {
        let mut s = Stock::default();
        let (w, dots) = sample(&s, 1);
        assert!(s.unavailable(w, Some(dots.clone()), 0.0));
        for _ in 0..DELAYS.len() { s.unavailable(w, None, 1.0); }
        assert_eq!(s.retry_at(), None);
        assert!(s.retries[0].attempts > DELAYS.len());
        s.memory_released();
        assert_eq!(s.retries[0].attempts, 0);
        assert_eq!(s.retries[0].due, None);
        assert!(Arc::ptr_eq(s.list[0].dots.as_ref().unwrap(), &dots));
        assert_eq!(s.wish(), None);
    }
    #[test]
    fn recycling_matches_resolution_and_keeps_the_current_frame() {
        let mut s = Stock::default();
        let wish = Wish { number: 2, width: 256, height: 192 };
        assert_eq!(wish.preferred(3 << 20), wish);
        assert_eq!(wish.preferred(1280 << 10), wish.half().unwrap());
        assert_eq!(wish.preferred(1536 << 10), wish);
        assert_eq!(wish.preferred(768 << 10), wish.half().unwrap());
        s.begin();
        let mut dots = s.pool.block::<u16>(128 * 96).unwrap();
        dots.fill_zero(128 * 96);
        let d = Dots { serial:1, width:128, height:96, stride:128, dots, solid:None };
        s.put(Wish { number:1,..wish }, Some(Arc::new(d)));
        assert!(s.target_for(wish, 500 << 10).1.is_none());
        s.begin();
        let writer = s.list[0].dots.clone();
        assert!(s.target_for(wish, 500 << 10).1.is_none());
        drop(writer);
        let recycled = s.target_for(wish, 500 << 10).1.unwrap();
        assert_eq!(recycled.len(), 128 * 96);
        assert_eq!(s.pool.stats().0, 24576);
        drop(recycled);
        assert_eq!(s.pool.stats().0, 0);
    }
    #[test]
    fn visible_blocks_survive_lru_and_pressure() {
        let mut s = Stock::default();
        for n in 1..=2 {
            s.begin();
            let mut dots = s.pool.block::<u16>(4096).unwrap();
            dots.fill_zero(4096);
            let d = Dots { serial: n, width:64, height:64, stride:64, dots, solid:None };
            s.put(Wish{number:n,width:64,height:64}, Some(Arc::new(d)));
        }
        s.sweep(true);
        assert_eq!(s.list.len(), 1);
        assert_eq!(s.list[0].wish.number, 2);
        assert_eq!(s.pool.stats().0, 8192);
        s.clear();
        assert_eq!(s.pool.stats().0, 0);
    }
    #[test]
    fn long_poll_does_not_starve_images() {
        let mut stock = pair();
        assert_eq!(stock.next_picture(true, true, 40.0), None);
        assert_eq!(stock.next_picture(true, true, 12_000.0), None);
        let one = stock.next_picture(true, true, 12_040.0).unwrap();
        stock.put(one, None);
        assert_eq!(stock.next_picture(true, true, 12_041.0).unwrap().number, 2);
    }
    fn sample(stock: &Stock, number: u32) -> (Wish, Arc<Dots>) {
        let mut dots = stock.pool.block::<u16>(4096).unwrap();
        dots.fill_zero(4096);
        let raster = Dots { serial: number, width: 64, height: 64, stride: 64, dots, solid: None };
        (Wish { number, width: 64, height: 64 }, Arc::new(raster))
    }
    #[test]
    fn cold_skips_current_working_and_retry_and_stops_at_first_acceptance() {
        let mut s = Stock::default();
        s.cache_cold = true;
        for n in 1..=6 {
            s.begin();
            let (wish, dots) = sample(&s, n);
            s.put(wish, Some(dots));
        }
        let wish = |number| Wish { number, width: 64, height: 64 };
        s.working.push(wish(5));
        s.unavailable(wish(4), None, 0.0);
        let mut order = Vec::new();
        s.cold(&mut |w, d, _| {
            order.push(d.serial);
            w.number == 2
        });
        assert_eq!(order, [3, 2]);
        assert!(!s.has_raster(wish(2)));
        assert!(s.has_raster(wish(1)) && s.has_raster(wish(6)));
    }
    #[test]
    fn preview_from_external_memory_cannot_cancel_the_full_image() {
        let mut s=Stock::default();
        s.cache_cold=true;
        s.begin();
        let (small,dots)=sample(&s,3);
        let original=Wish {width:128,height:128,..small};
        s.remember_band(3,10,138);
        assert!(s.unavailable(original,Some(dots),0.0));
        s.begin();
        s.keep_edges(420,720,640<<10);
        s.sweep(true);
        let mut entry=None;
        s.cold(&mut |w,d,_| {entry=Some((w,d.clone()));true});
        let (w,dots)=entry.expect("cold preview");
        assert_eq!(w,small);
        s.enqueue(original);
        assert!(s.accept_ahead(w,dots));
        assert_eq!(s.preview_dots(original).unwrap().width,64);
        assert_eq!(s.wish(),Some(original));
    }
    #[test]
    fn tight_sweep_holds_one_raster_and_preserves_recycling() {
        let mut s = Stock::default();
        s.cache_cold = true;
        for n in 1..=3 {
            s.remember_band(n,0,64);
            s.begin();
            let (wish, dots) = sample(&s, n);
            s.put(wish, Some(dots));
        }
        s.begin();
        let next = Wish { number: 4, width: 64, height: 64 };
        s.enqueue(next);
        s.sweep(true);
        assert_eq!(s.bytes(), 2 * 8192);
        let mut offered = Vec::new();
        s.cold(&mut |w, _, _| { offered.push(w.number); false });
        assert_eq!(offered, [3]);
        assert_eq!(s.bytes(), 8192);
        assert!(s.target_for(next, js::LAST).1.is_some());
        assert_eq!(s.pool.stats().0, 0);
    }
    #[test]
    fn ahead_cancels_only_queued_work_and_counts_first_preview_once() {
        let mut s = Stock::default();
        let (w, dots) = sample(&s, 1);
        s.enqueue(w);
        assert!(s.requested(w));
        assert!(s.accept_ahead(w, dots.clone()));
        assert!(!s.requested(w));
        assert_eq!(s.wish(), None);
        assert!(!s.accept_ahead(w, dots.clone()));
        assert!(s.closest(1, false).is_some());
        assert_eq!(s.ahead_hits, 0);
        assert!(s.preview_dots(w).is_some());
        assert_eq!(s.ahead_hits, 1);
        assert!(s.closest(1, true).is_some());
        assert_eq!(s.ahead_hits, 1);
        s.clear();
        s.enqueue(w);
        assert_eq!(s.wish(), Some(w));
        assert!(!s.accept_ahead(w, dots.clone()));
        s.unavailable(w, None, 0.0);
        assert!(!s.accept_ahead(w, dots.clone()));
        s.put(w, None);
        assert!(!s.accept_ahead(w, dots));
    }
    #[test]
    fn approaching_raster_survives_steps_but_yields_to_memory_request() {
        let mut s = Stock::default();
        s.cache_cold = true;
        let (w, dots) = sample(&s, 1);
        assert!(s.accept_ahead(w, dots));
        s.warm = Some(w);
        for _ in 0..4 {
            s.begin();
            s.sweep(true);
            s.cold(&mut |_,_,_| panic!("lost upcoming image"));
            assert!(s.has_raster(w));
        }
        s.sweep(true);
        assert_eq!(s.warm, None);
        assert!(!s.has_raster(w));
        assert_eq!(s.bytes(), 0);
    }
    #[test]
    fn bands_keep_last_position_for_32_distinct_pictures() {
        let mut s = Stock::default();
        for n in 1..=32 { s.remember_band(n, 100, 120); }
        s.remember_band(1, 200, 220);
        s.remember_band(33, 300, 320);
        assert_eq!(s.band(1), Some((200, 220)));
        assert_eq!(s.band(2), None);
        assert_eq!(s.band(33), Some((300, 320)));
        s.clear();
        assert_eq!(s.band(1), None);
    }
}
struct Ready {
    wish: Wish,
    ahead: bool,
    /// `None` — распаковать не вышло.
    dots: Option<Arc<Dots>>,
    used: u32,
}
impl Ready {
    fn show(&mut self, hits: &mut u32) -> Option<Arc<Dots>> {
        let dots = self.dots.as_ref()?;
        if core::mem::take(&mut self.ahead) { *hits = hits.wrapping_add(1); }
        Some(dots.clone())
    }
}
/// Временная нехватка памяти не означает повреждённый файл. Повторяем
/// только пока размер всё ещё нужен. После ухода с экрана бюджет сбрасывается.
struct Retry {
    wish: Wish,
    due: Option<f64>,
    attempts: usize,
    used: u32,
}
const DELAYS: [f64; 3] = [350.0, 1500.0, 5000.0];
pub struct Stock {
    // Последние места уже использованных растров, включая предпросмотр.
    // Это только геометрия, ни один блок пула она не удерживает.
    shown: Vec<(u32,[i32;4])>,
    retries: Vec<Retry>,
    pub pool: super::pool::Pool,
    list: Vec<Ready>,
    /// Предлагать ушедшие с экрана растры внешнему кэшу после показа кадра.
    pub cache_cold: bool,
    /// Число упреждающих чтений, результат которых пригодился при рисовании.
    pub ahead_hits: u32,
    /// Один ближайший растр может пережить следующий шаг до появления на экране.
    /// При явном запросе памяти и для видимой очереди сразу уступает место.
    pub warm: Option<Wish>,
    frame: bool,
    candidate: Option<Ready>,
    recycle: Option<Wish>,
    bands: Vec<(u32, i32, i32)>,
    wishes: Vec<Wish>,
    working: Vec<Wish>,
    /// Когда впервые отложили распаковку ради ещё загружающейся страницы.
    deferred: Option<f64>,
    /// Растёт с каждым рисованием: по нему видно, что давно не нужно.
    turn: u32,
    /// Сколько байтов можно держать.
    pub limit: usize,
    pub(super) preview: bool,
}
impl Default for Stock {
    fn default() -> Stock {
        Stock {
            shown:Vec::new(),
            retries: Vec::new(), preview: false, pool: super::pool::Pool::default(), list: Vec::new(),
            cache_cold: false, ahead_hits: 0, warm: None, frame: false, candidate: None, recycle: None, bands: Vec::new(),
            wishes: Vec::new(), working: Vec::new(), deferred: None, turn: 0, limit: super::pool::LIMIT,
        }
    }
}
/// Больше этого по каждой стороне не распаковываем: экран всё равно меньше.
const MOST: u32 = 2048;
impl Stock {
    fn seen_at(&mut self, number:u32, area:[i32;4]) {
        if self.shown.contains(&(number,area)) { return }
        if self.shown.len()>=32 { self.shown.remove(0); }
        if self.shown.try_reserve(1).is_ok() { self.shown.push((number,area)) }
    }
    /// Последнее место картинки в документе. Только подсказка для упреждающего чтения.
    pub fn band(&self, number: u32) -> Option<(i32, i32)> {
        self.bands.iter().rev().find(|r| r.0 == number).map(|r| (r.1, r.2))
    }
    fn remember_band(&mut self, number: u32, top: i32, bottom: i32) {
        if let Some(at) = self.bands.iter().rposition(|r| r.0 == number) {
            self.bands.remove(at);
        } else if self.bands.len() == 32 {
            self.bands.remove(0);
        } else if self.bands.try_reserve(1).is_err() {
            return;
        }
        self.bands.push((number, top, bottom));
    }
    // У временного превью может оставаться запрос полного размера.
    // Передаём в xmem его настоящий размер. Возврат такого растра
    // никогда не удовлетворяет и не отменяет запрос оригинала.
    fn preview_wish(r:&Ready) -> Option<Wish> {
        let d=r.dots.as_ref()?;
        if d.width==0 || d.height==0 || d.width>=r.wish.width as usize || d.height>=r.wish.height as usize {return None}
        Some(Wish{number:r.wish.number,width:d.width as u32,height:d.height as u32})
    }
    fn busy(&self, wish: Wish) -> bool {
        self.working.contains(&wish) || self.retries.iter().any(|r| r.wish == wish)
    }
    /// Даже постоянный отказ или незаконченная распаковка исключают подмену из кэша.
    pub fn has_raster(&self, wish: Wish) -> bool {
        self.list.iter().any(|r| r.wish == wish) || self.busy(wish)
    }
    /// Ответ успел до начала распаковки. Предпросмотр сразу увидит точки в обычном запасе.
    pub fn requested(&self, wish: Wish) -> bool { self.wishes.contains(&wish) }
    pub fn accept_ahead(&mut self, wish: Wish, dots: Arc<Dots>) -> bool {
        if self.has_raster(wish) || self.list.try_reserve(1).is_err() { return false }
        self.wishes.retain(|one| *one != wish);
        if !self.is_waiting() { self.deferred = None }
        self.list.push(Ready { wish, dots: Some(dots), used: self.turn, ahead: true });
        true
    }
    /// Кэш забирает не больше одного растра. Идём от последнего видимого кадра к
    /// более старым, не сортируя запас: порядок важен для повторного использования буферов.
    pub fn cold(&mut self, f: &mut dyn FnMut(Wish, &Arc<Dots>, Option<(i32, i32)>) -> bool) {
        let candidate = self.candidate.take();
        if !self.cache_cold { return }
        let candidate = candidate.filter(|r| !self.has_raster(r.wish));
        let mut age = 0;
        loop {
            let Some(next) = self.list.iter().chain(&candidate)
                .filter(|r| r.dots.is_some() && self.recycle != Some(r.wish) && self.warm != Some(r.wish))
                .map(|r| self.turn.wrapping_sub(r.used)).filter(|&n| n > age).min() else { return };
            age = next;
            let accepted = self.list.iter().chain(&candidate).position(|r| {
                self.turn.wrapping_sub(r.used) == age && self.recycle != Some(r.wish) && self.warm != Some(r.wish) &&
                    !self.busy(r.wish) && r.dots.as_ref().is_some_and(|dots| f(r.wish, dots, self.band(r.wish.number)))
            });
            if let Some(at) = accepted {
                if at < self.list.len() { self.list.swap_remove(at); }
                return;
            }
        }
    }
    fn preview_dots(&mut self, wish: Wish) -> Option<Arc<Dots>> {
        let at = self.list.iter().position(|r| r.wish == wish)
            .or_else(|| self.list.iter().position(|r| r.wish.number == wish.number && r.dots.is_some()))?;
        self.list[at].show(&mut self.ahead_hits)
    }
    /// Точки картинки для места `width`×`height`. Нужного размера ещё нет — вернётся другой, если он есть, а нужный попадёт в просьбы.
    pub fn dots(&mut self, pictures: &Pictures, number: u32, width: u32, height: u32, fonts: &mut Fonts) -> Option<Arc<Dots>> {
        let picture = pictures.get(number).filter(|one| one.state == State::Ready)?;
        let vector = picture.format == Format::Svg;
        let (own_w, own_h) = (picture.size.0.max(1.0), picture.size.1.max(1.0));
        let (mut width, mut height) = (width.clamp(1, MOST), height.clamp(1, MOST));
        if !vector {
            // Увеличивать при распаковке незачем: увеличенную нарисует сама краска.
            let scale = (width as f32 / own_w).max(height as f32 / own_h).min(1.0);
            (width, height) = (ceil(own_w * scale - 0.01).max(1.0) as u32, ceil(own_h * scale - 0.01).max(1.0) as u32);
        }
        let wish = Wish { number, width, height };
        // Предпросмотр не создаёт очередь декодирования и не вытесняет
        // видимые картинки ради ещё не показанной части страницы.
        if self.preview {
            return self.preview_dots(wish)
        }
        if self.warm == Some(wish) { self.warm = None }
        let turn = self.turn;
        if let Some(retry) = self.retries.iter_mut().find(|r| r.wish == wish) {
            retry.used = turn;
            if retry.due.is_none() && retry.attempts <= DELAYS.len() {
                self.enqueue(wish);
            }
            return self.closest(number, true);
        }
        if let Some(ready) = self.list.iter_mut().find(|one| one.wish == wish) {
            ready.used = turn;
            return ready.show(&mut self.ahead_hits);
        }
        if vector {
            // Три байта на точку и полоса, в которой рисуют. Не хватает памяти — рисуем вдвое мельче, а краска растянет.
            let (mut wide, mut high) = (width, height);
            while wide.max(high) > 1 && (js::room() < (wide * high * 3 + wide * 128) as usize + js::LAST
                || self.pool.free() < (wide * high * 3) as usize + 8192) {
                (wide, high) = (wide.div_ceil(2), high.div_ceil(2));
            }
            let dots = super::svg::draw_file(&self.pool, picture.file.bytes(), wide, high, fonts).map(Arc::new);
            self.list.push(Ready { wish, dots: dots.clone(), used: turn, ahead: false });
            return dots;
        }
        self.enqueue(wish);
        self.closest(number, true)
    }
    fn enqueue(&mut self, wish: Wish) {
        if !self.wishes.contains(&wish) && !self.working.contains(&wish) {
            self.wishes.push(wish);
        }
    }
    fn closest(&mut self, number: u32, painting: bool) -> Option<Arc<Dots>> {
        let near = self.list.iter_mut().filter(|one| one.wish.number == number && one.dots.is_some()).max_by_key(|one| one.wish.width)?;
        near.used = self.turn;
        if painting { near.show(&mut self.ahead_hits) } else { near.dots.clone() }
    }
    /// Когда памяти мало, не держим готовые точки поверх буферов TLS и ответов сайта.
    /// На бесконечной ленте ждать полного покоя нельзя. После паузы обслуживаем всю
    /// очередь по одной картинке. Таймер относится ко всей очереди, а не к каждой просьбе.
    pub(crate) fn next_picture(&mut self, tight: bool, busy: bool, now: f64) -> Option<Wish> {
        if !self.is_waiting() || !tight || !busy {
            self.deferred = None;
        }
        if tight && (!self.working.is_empty() || busy && !self.wishes.is_empty()
            && now - *self.deferred.get_or_insert(now) < 12_000.0) {
            return None;
        }
        self.wish()
    }
    /// Следующая просьба.
    pub fn wish(&mut self) -> Option<Wish> {
        if self.wishes.is_empty() {
            return None;
        }
        let wish = self.wishes.remove(0);
        self.working.push(wish);
        Some(wish)
    }
    /// Результат с временным понижением качества или без точек. При повторном
    /// отказе оставляем более чёткий из уже показанных вариантов.
    pub(crate) fn unavailable(&mut self, wish: Wish, dots: Option<Arc<Dots>>, now: f64) -> bool {
        self.working.retain(|one| *one != wish);
        let attempts = self.retries.iter().find(|r| r.wish == wish).map_or(0, |r| r.attempts);
        let changed = if let Some(new) = dots
            && !self.list.iter().any(|r| r.wish == wish && r.dots.as_ref().is_some_and(|d| d.width >= new.width && d.height >= new.height))
        {
            self.put(wish, Some(new));
            true
        } else { false };
        self.retries.retain(|r| r.wish != wish);
        self.retries.push(Retry { wish, due: DELAYS.get(attempts).map(|ms| now + ms), attempts: attempts + 1, used: self.turn });
        changed
    }
    /// Очередь заполнит следующий обход видимой области. Не выкидываем
    /// промежуточный растр и не запускаем распаковку за пределами окна.
    pub fn memory_released(&mut self) {
        for r in &mut self.retries {
            r.attempts = 0;
            r.due = None;
        }
        self.deferred = None;
    }
    pub(crate) fn retry_at(&self) -> Option<f64> {
        self.retries.iter().filter(|r| r.used == self.turn).filter_map(|r| r.due).reduce(f64::min)
    }
    pub(crate) fn retry_due(&mut self, now: f64) {
        for i in 0..self.retries.len() {
            let r = &mut self.retries[i];
            if r.used == self.turn && r.due.is_some_and(|due| due <= now) {
                // Пока декодер всё равно вернул бы такое же превью, оставляем
                // его на месте. После освобождения JS таймер сбрасывается.
                let size = r.wish.preferred(js::room());
                if size != r.wish && self.list.iter().any(|old| old.wish == r.wish
                    && old.dots.as_ref().is_some_and(|d| d.width >= size.width as usize && d.height >= size.height as usize)) {
                    r.due = Some(now + 1500.0);
                    continue
                }
                r.due = None;
                let wish = r.wish;
                self.enqueue(wish);
            }
        }
    }
    /// decode() запрашивает точки даже у new Image(), который вне документа.
    /// У видимой картинки используем уже выбранный при рисовании размер.
    pub(crate) fn decode(&mut self, pictures: &Pictures, number: u32, fonts: &mut Fonts) -> Option<bool> {
        let Some(picture) = pictures.get(number) else { return Some(false) };
        match picture.state {
            State::Broken => return Some(false),
            State::Ready => {}
            _ => return None,
        }
        if self.closest(number, false).is_some() { return Some(true) }
        if self.working.iter().chain(&self.wishes).any(|w| w.number == number) { return None }
        if let Some(retry) = self.retries.iter_mut().find(|r| r.wish.number == number) {
            retry.used = self.turn;
            if retry.attempts > DELAYS.len() { return Some(false) }
            if retry.due.is_none() {
                let wish = retry.wish;
                self.enqueue(wish);
            }
            return None;
        }
        let (w,h) = picture.size;
        let dots = self.dots(pictures, number, w as u32, h as u32, fonts);
        (picture.format == Format::Svg).then_some(dots.is_some())
    }
    pub fn put(&mut self, wish: Wish, dots: Option<Arc<Dots>>) {
        self.retries.retain(|r| r.wish != wish);
        self.working.retain(|one| *one != wish);
        if !self.is_waiting() { self.deferred = None }
        self.list.retain(|one| one.wish != wish);
        self.list.push(Ready { wish, dots, used: self.turn, ahead: false });
    }
    /// Начать новое рисование: старые просьбы забыть, их повторят, если они ещё нужны.
    pub fn begin(&mut self) {
        self.frame = true;
        self.candidate = None;
        self.recycle = None;
        // Если картинку пропустили на целый кадр, при возвращении ей положен
        // новый шанс. Временное превью не должно стать копией полного размера.
        self.retries.retain(|r| {
            if r.used == self.turn || self.list.iter().any(|one| one.wish == r.wish && one.used == self.turn && one.dots.is_some()) { return true }
            self.list.retain(|one| one.wish != r.wish);
            false
        });
        self.turn = self.turn.wrapping_add(1);
        self.wishes.clear();
    }
    /// Растр, начатый на предыдущем экране, нужен для следующих строк
    /// ленты даже при развороте. Не копируем точки, сохраняем не более
    /// 96 КиБ в том же пуле. Не ставим заэкранные повторы в очередь.
    pub(super) fn keep_edges(&mut self, y:i32, height:i32, room:usize) {
        let mut budget = room.saturating_sub(320 << 10).min(96 << 10);
        if budget == 0 { return }
        // Один уже ушедший с экрана уменьшенный растр за такт можно
        // отдать драйверу. Остальные, включая частично видимые, остаются.
        let mut offer_preview=self.cache_cold && room>=448<<10;
        for &(number, t, b) in self.bands.iter().rev() {
            if t >= y + 2*height || b <= y-height || (t >= y && b <= y+height) { continue }
            if let Some(old) = self.list.iter_mut().find(|old| old.wish.number==number
                && old.used != self.turn && old.dots.is_some()) {
                let bytes = old.dots.as_ref().unwrap().bytes();
                if offer_preview && (b<=y || t>=y+height) && (8192..=128<<10).contains(&bytes)
                    && Self::preview_wish(old).is_some() && self.retries.iter().any(|r| r.wish==old.wish)
                    && !self.working.contains(&old.wish) {
                    offer_preview=false;
                    continue
                }
                if bytes <= budget {
                    budget -= bytes;
                    old.used = self.turn;
                    if budget == 0 { break }
                }
            }
        }
    }
    /// Освободить место от того, чего давно не видно. `tight` — памяти мало: оставить только то, что на экране сейчас.
    pub fn sweep(&mut self, tight: bool) {
        // Только первый проход после begin. При прямом запросе памяти (save_memory,
        // relieve) ничего не задерживаем.
        self.candidate = None;
        let offer = core::mem::take(&mut self.frame) && self.cache_cold && !self.preview && js::room() >= 384 << 10;
        if !offer || !self.wishes.is_empty() || js::room() < 448 << 10 { self.warm = None }
        let pending = self.wishes.iter().map(|w| w.width as usize * w.height as usize * 2 + w.mask_bytes() + 8192)
            .fold(0usize, usize::saturating_add);
        let limit = if tight { 0 } else { self.limit.saturating_sub(pending) };
        // Не держим пустой кэш «про запас». При прокрутке можно передать один старый
        // буфер из прошлого кадра прямо следующему заданию того же размера.
        let reuse = if tight && js::room() >= js::LAST { self.wishes.first().copied() } else { None };
        let spare = reuse.map(|w| w.preferred(js::room())).and_then(|wish| self.list.iter().find(|r| r.used != self.turn &&
            r.dots.as_ref().is_some_and(|d| d.dots.len() == wish.width as usize * wish.height as usize))
            .map(|r| r.wish));
        self.recycle = spare;
        let mut total: usize = self.bytes();
        while total > limit {
            let turn = self.turn;
            let old = self.list.iter().enumerate().filter(|(_, one)| one.used != turn && Some(one.wish) != spare && Some(one.wish) != self.warm && one.dots.is_some()).min_by_key(|(_, one)| one.used).map(|(at, _)| at);
            let Some(at) = old else { return };
            let mut old = self.list.swap_remove(at);
            let bytes = old.dots.as_ref().unwrap().bytes();
            total -= bytes;
            if offer && !self.working.contains(&old.wish) && self.retries.iter().any(|r| r.wish==old.wish)
                && let Some(small)=Self::preview_wish(&old) {
                old.wish=small;
            }
            // Сначала уходят самые старые. До cold доживёт один из самых недавних.
            if offer && (8192..=128 << 10).contains(&bytes) && !self.busy(old.wish) && self.band(old.wish.number).is_some() {
                self.candidate = Some(old);
            }
        }
    }
    /// Пропускаем уже использованное в этом кадре, в том числе повтор того же файла на фоне.
    pub(super) fn window(&mut self, layout: &crate::layout::Layout) {
        self.list.retain(|one| one.used == self.turn || one.dots.is_none() || Some(one.wish) == self.warm || !layout.distant_picture(one.wish.number));
    }
    /// Отдаём сначала невидимое. При критическом остатке освобождаем по одной
    /// самой большой картинке до запаса на полосу, а не все обложки по кругу.
    pub fn relieve(&mut self, room: usize, reserve: usize) {
        self.frame = false;
        self.candidate = None;
        if self.list.is_empty() { return }
        self.sweep(true);
        let mut available = room.max(js::room().min(reserve));
        while available < reserve {
            let Some((at,_)) = self.list.iter().enumerate().filter(|(_,r)| r.dots.is_some())
                .max_by_key(|(_,r)| r.dots.as_ref().unwrap().bytes()) else { break };
            let old = self.list.swap_remove(at).dots.unwrap();
            if Arc::strong_count(&old) == 1 { available += old.bytes() }
        }
    }
    /// Передаём старый буфер декодеру напрямую, если вытесняемая картинка была такого же размера.
    pub fn target(&mut self, wish: Wish) -> (super::pool::Pool, Option<super::pool::Block<u16>>) {
        self.target_for(wish, js::room())
    }
    fn target_for(&mut self, wish: Wish, room: usize) -> (super::pool::Pool, Option<super::pool::Block<u16>>) {
        let size = wish.preferred(room);
        let count = size.width as usize * size.height as usize;
        let pressure = room < js::TIGHT || self.pool.free() < count * 3 + 8192;
        let old = self.list.iter().enumerate().filter(|(_,r)| pressure && r.used != self.turn
            && r.dots.as_ref().is_some_and(|d| d.dots.len() == count && Arc::strong_count(d) == 1))
            .min_by_key(|(_,r)| (self.warm == Some(r.wish), r.used)).map(|(i,_)| i);
        let buffer = old.and_then(|i| Arc::try_unwrap(self.list.swap_remove(i).dots?).ok())
            .map(|d| d.dots);
        (self.pool.visible(), buffer)
    }
    /// Забыть всё нарисованное: при следующем рисовании картинки развернутся из файлов снова.
    pub fn drop_drawn(&mut self) {
        self.warm = None;
        self.candidate = None;
        self.recycle = None;
        self.frame = false;
        self.list.retain(|one| one.dots.is_none());
    }
    pub fn bytes(&self) -> usize {
        self.list.iter().chain(&self.candidate).filter_map(|one| one.dots.as_ref()).map(|dots| dots.bytes()).sum()
    }
    pub fn decoding(&self) -> bool { !self.working.is_empty() }
    pub fn is_waiting(&self) -> bool {
        !self.wishes.is_empty() || !self.working.is_empty() || self.retry_at().is_some()
    }
    pub fn clear(&mut self) {
        self.warm = None;
        self.candidate = None;
        self.recycle = None;
        self.frame = false;
        self.bands.clear();
        self.list.clear();
        self.wishes.clear();
        self.working.clear();
        self.retries.clear();
        self.deferred = None;
    }
}

impl Painter<'_> {
    /// Содержимое коробки, которое рисует не раскладка.
    pub(super) fn image(&mut self, at: At) {
        let bx = &self.layout[at];
        let (style, id) = (bx.style.clone(), bx.node);
        let place = self.places_of(at).0;
        let inside = [0.0, 0.0, bx.w, bx.h];
        let frame: [f32; 4] = core::array::from_fn(|side| bx.border[side] + bx.padding[side]);
        let content = shrunk(inside, &frame);
        let corners = inner_radii(&radii(&style, bx.w, bx.h), &frame);
        let node = &self.dom[id];
        if node.space == Space::Svg {
            if style.is(p::visibility, w::visible) || self.aim.is_none() {
                self.svg(id, &style, &place, content);
            }
            return;
        }
        if self.aim.is_some() || !style.is(p::visibility, w::visible) || content[2] <= 0.0 || content[3] <= 0.0 {
            return;
        }
        match node.tag {
            n::img => self.picture(id, &style, &place, content, &corners),
            n::input if node.attr(n::r#type).is_some_and(|kind| kind.eq_ignore_ascii_case("image")) => self.picture(id, &style, &place, content, &corners),
            n::input | n::textarea | n::select | n::progress | n::meter | n::audio => self.control(id, &style, &place, content, inside),
            n::iframe => self.outside(id, &style, &place, content),
            _ => {}
        }
    }
    /// Чужая страница внутри этой (`<iframe>`). Самой её здесь нет: видны её место и адрес, а нажатие открывает её целиком.
    fn outside(&mut self, id: Id, style: &Rc<Style>, place: &Place, content: [f32; 4]) {
        let address = self.dom[id].attr(n::src).unwrap_or("").trim();
        let name = address.trim_start_matches("https:").trim_start_matches("http:").trim_start_matches('/').split(['/', '?']).next().unwrap_or("");
        let font = self.fonts.of(style);
        let (wide, line) = (self.fonts.width(font, name), self.fonts.list[font as usize].line);
        if name.is_empty() || address.starts_with("javascript:") || address.starts_with("about:") || content[2] < wide + 8.0 || content[3] < line {
            return;
        }
        self.rect(place, content, Painter::plain(0x14808080));
        let spot = (content[0] + (content[2] - wide) / 2.0, content[1] + (content[3] - line) / 2.0);
        self.letters_with(style, place, spot, name, 0.0, crate::layout::inline::Tail::None, Some(Painter::plain(0xFF808080)));
    }
    fn picture(&mut self, id: Id, style: &Rc<Style>, place: &Place, content: [f32; 4], corners: &[(f32, f32); 4]) {
        let number = self.dom[id].extra.as_ref().map_or(0, |extra| extra.image);
        let Some(picture) = self.pictures.get(number) else { return };
        if picture.state == State::Broken {
            // Картинки не будет: вместо неё — подпись.
            let alt = self.dom[id].attr(n::alt).unwrap_or("");
            if !alt.is_empty() && content[2] > 16.0 && content[3] > 8.0 {
                let clip = self.clip(place, content, &[(0.0, 0.0); 4]);
                self.letters(style, &Place { matrix: place.matrix, clip }, (content[0], content[1]), alt, 0.0, crate::layout::inline::Tail::None);
            }
            return;
        }
        if picture.state != State::Ready {
            return;
        }
        let (own_w, own_h) = picture.size;
        let (room_w, room_h) = (content[2], content[3]);
        let (by_w, by_h) = (room_w / own_w.max(1e-3), room_h / own_h.max(1e-3));
        let scale = match style.word(p::object_fit) {
            w::contain => Some(by_w.min(by_h)),
            w::cover => Some(by_w.max(by_h)),
            w::none => Some(1.0),
            w::scale_down => Some(by_w.min(by_h).min(1.0)),
            _ => None,
        };
        let (wide, high) = scale.map_or((room_w, room_h), |scale| (own_w * scale, own_h * scale));
        let spot = style.get(p::object_position).parts();
        let x = content[0] + spot.first().and_then(|val| val.length(room_w - wide)).unwrap_or((room_w - wide) / 2.0);
        let y = content[1] + spot.get(1).and_then(|val| val.length(room_h - high)).unwrap_or((room_h - high) / 2.0);
        let mut target = [x, y, wide, high];
        let zoom = place.zoom();
        if place.is_plain() {
            // На целых точках картинка нужного размера ложится точка в точку.
            let area = snapped(place, target);
            target = [area[0] as f32 - place.matrix[4], area[1] as f32 - place.matrix[5], (area[2] - area[0]).max(1) as f32, (area[3] - area[1]).max(1) as f32];
        }
        // За краем экрана распаковывать нечего.
        if place.is_plain() {
            let area = snapped(place, target);
            if super::ink::is_empty(super::ink::cross(area, self.list.clips[place.clip as usize].area)) {
                return;
            }
            // Тот же диапазон нужен для достройки изображения в ленте,
            // в том числе когда нет внешней памяти или она ещё не открыта.
            let scroll = round(self.layout.scroll.1) as i32;
            self.stock.remember_band(number, area[1].saturating_add(scroll), area[3].saturating_add(scroll));
        }
        let sharp = is_sharp(style);
        let dots = self.stock.dots(self.pictures, number, ceil(target[2] * zoom - 0.01) as u32, ceil(target[3] * zoom - 0.01) as u32, &mut *self.fonts);
        if place.is_plain() {
            let a = snapped(place,target);
            let y = round(self.layout.scroll.1) as i32;
            let doc = [a[0],a[1].saturating_add(y),a[2],a[3].saturating_add(y)];
            if dots.is_some() {
                self.stock.seen_at(number,doc);
            } else if self.stock.shown.contains(&(number,doc))
                && self.list.deferred.try_reserve(1).is_ok() {
                self.list.deferred.push(super::ink::cross(a,self.list.clips[place.clip as usize].area));
            }
        }
        let Some(dots) = dots else { return };
        let back = mapping(&place.matrix, target, (dots.width as f32, dots.height as f32));
        let stable = self.list.tang && place.is_plain() && picture.format!=Format::Svg
            && dots.mask().is_none() && dots.width!=0 && dots.height!=0;
        let revision=picture.revision;
        let op=self.list.items.len();
        let paint = self.dots(dots, Shown { back, again: false, smooth: !sharp, part: 255 });
        // Видно то, что попало и в картинку, и в содержимое коробки.
        let (x0, y0) = (target[0].max(content[0]), target[1].max(content[1]));
        let (x1, y1) = ((target[0] + target[2]).min(content[0] + room_w), (target[1] + target[3]).min(content[1] + room_h));
        let near = |a: f32, b: f32| (a - b).abs() < 1.0;
        let whole = near(x0, content[0]) && near(y0, content[1]) && near(x1, content[0] + room_w) && near(y1, content[1] + room_h);
        if whole {
            self.rounded(place, content, corners, None, paint);
        } else if corners.iter().any(|one| one.0 >= 0.5 && one.1 >= 0.5) {
            let clip = self.clip(place, content, corners);
            self.rect(&Place { matrix: place.matrix, clip }, [x0, y0, x1 - x0, y1 - y0], paint);
        } else {
            self.rect(place, [x0, y0, x1 - x0, y1 - y0], paint);
        }
        if stable && self.list.items.len()==op+1 && self.list.sources.try_reserve(1).is_ok() {
            self.list.sources.push((op,number,revision,snapped(place,target)));
        }
    }
}
/// Размер, округлённый до целых точек.
pub fn whole(size: (f32, f32)) -> (u32, u32) {
    (round(size.0).max(0.0) as u32, round(size.1).max(0.0) as u32)
}
