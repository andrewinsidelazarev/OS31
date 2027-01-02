//! Кольцо из двух кадров в Tang. В памяти приложения только опись и
//! временные 24 строки. Любая обычная запись на экран отзывает ключ.
use super::{Engine, room, Glass};
use web::paint::Preview;

use super::{AWAY, DESK, HURRY, Order};
use core::sync::atomic::Ordering;
use os::{Mutex, alloc::sync::Arc};

/// Окно получает только диапазон уже готовых строк и ключ Tang. Здесь
/// нет ссылок на DOM, JS, опись растров или буферы потока страницы.
/// Публикация и отзыв под тем же замком, что и очередь исходных событий.
pub(super) struct WindowPan {
    glass: Arc<Mutex<Glass>>,
    key: u32,
    revision: u32,
    origin: i32,
    lo: i32,
    hi: i32,
    shown: i32,
    target: i32,
    top: i32,
    keys: bool,
    bar: Option<web::input::PageBar>,
    rail: bool,
    wheel: Option<(f32, f32)>,
    pub(super) moved: bool,
}
// Для полосы из 8 строк достаточно 40 КиБ RGBA и 20 КиБ RGB565.
// Ниже порога оставляем запас JS и не форсируем подготовку в простое.
const GUARD: usize = js::LAST + (64 << 10);
fn duration(_top: i32, delta: i32) -> u32 {
    // У каждой позиции Tang свой FLIP и копирование видимой части.
    // Стрелка проходит две позиции по 20 строк, колесо — четыре по 30.
    // Для длинных переходов сохраняем промежуточные кадры.
    delta.unsigned_abs().div_ceil(32).clamp(2, 6)
}
impl WindowPan {
    pub(super) fn input(&mut self, order: &Order) {
        // Перемещение мыши в очереди объединяется. Всегда берём абсолютное
        // смещение от точки захвата, в том числе у события отпускания.
        let drag = match order {
            Order::Press { down:true, button:0, x,y,.. } => self.bar.as_mut().and_then(|b| {
                b.shown(self.shown);
                b.grab(*x,*y)
            }),
            Order::Point { y,buttons,.. } if buttons & 1 != 0 => self.bar.as_mut().and_then(|b| b.drag(*y,false)),
            Order::Press { down:false, button:0,y,.. } => self.bar.as_mut().and_then(|b| b.drag(*y,true)),
            _ => None,
        };
        let step = match order {
            _ if drag.is_some() => {
                self.keys = false;
                self.wheel = None;
                Some(0.0)
            }
            Order::Key { down: false, .. } => return,
            Order::Key { name, bits, .. } if self.keys => web::input::vertical_step(name, *bits, 720.0),
            Order::Wheel { x, y, dx, dy, bits } if *dx == 0.0 && *bits == 0 && self.wheel == Some((*x,*y)) => Some(*dy),
            Order::Point { buttons: 0, .. } => {
                self.wheel = None;
                return
            }
            _ => None,
        };
        let Some(step) = step else {
            self.keys = false;
            self.wheel = None;
            return
        };
        self.target = drag.unwrap_or_else(||self.target.saturating_add(step as i32));
        let y = self.target.clamp(self.lo,self.hi);
        if y == self.shown || AWAY.load(Ordering::Acquire) || HURRY.load(Ordering::Acquire) { return }
        let start = os::clock_us();
        let glass = self.glass.lock();
        if !glass.can_pan() || glass.revision.get() != self.revision { return }
        let frames = duration(self.top, y-self.shown);
        let rail = self.bar.filter(|_|self.rail).map(|b|b.rail(self.shown,y));
        if glass.move_pan(self.key,(y-self.origin) as u32,frames,rail).is_ok() {
            self.shown = y;
            self.moved = true;
            os::info!("pan ui y={} target={} range={}..{} call={}ms",y,self.target,self.lo,self.hi,(os::clock_us()-start)/1000);
        }
    }
}
impl Engine {
    pub(super) fn lend_pan(&mut self) {
        if self.glide.key == 0 || self.tab.round() != self.glide.round { return }
        let Some(page) = self.tab.page.as_mut() else { return };
        Self::publish(&self.glide, &self.glass, page.world(),false);
    }
    fn publish(g: &Glide, glass: &Arc<Mutex<Glass>>, w: &web::world::World, writing:bool) {
        if AWAY.load(Ordering::Acquire) { return }
        if w.layout.scroll.1 as i32 != g.shown { return }
        let (keys,wheel) = w.window_scroll();
        let bar = w.page_bar();
        if !keys && wheel.is_none() && bar.is_none() { return }
        let (lo,hi) = if writing { g.range() } else { g.available() };
        if lo >= hi || g.shown < lo || g.shown > hi { return }
        let mut desk = DESK.lock();
        if !desk.orders.is_empty() { return }
        desk.pan = Some(WindowPan {
            glass: glass.clone(), key:g.key, revision:g.revision,
            origin:g.origin, lo, hi, top:g.top, keys,wheel,bar,rail:g.bottom==1440,
            target:g.shown,shown:g.shown,moved:false,
        });
    }
    /// События ещё в очереди. Меняем только положение видеоконтроллера.
    /// Страница сама применит каждый шаг ровно один раз с учётом preventDefault.
    pub(super) fn take_pan(&mut self) -> bool {
        let pan = DESK.lock().pan.take();
        if let Some(p) = pan && p.moved && self.glide.key == p.key {
            let g = &mut self.glide;
            if p.rail && p.bar.is_some() && let Some(page)=self.tab.page.as_mut() {
                page.world().rail_changed=true;
            }
            g.back = p.shown < g.shown;
            g.intent(p.target-g.shown,os::clock_us());
            if g.position(p.shown) && let Some(page)=self.tab.page.as_mut() {
                page.world().redraw=true;
            }
            self.displayed = Some((g.round,p.shown));
            // После остановки VM не ждём возможного продолжения JS.
            g.until = os::clock_us()+if self.tab.is_reading() { 46_000 } else { 540_000 };
            g.waiting = 0;
            g.next = 0;
            g.renewed = false;
            return true
        }
        false
    }
}


#[derive(Default)]
pub(super) struct Glide {
    pub(super) key: u32,
    revision: u32,
    round: u32,
    origin: i32,
    lo: i32,
    hi: i32,
    bottom: i32,
    top: i32, // Неподвижные верхние строки окна.
    shown: i32,
    until: u64,
    waiting: u64,
    next: u64,
    retry: u64,
    back: bool,
    renewed: bool,
    cropped: bool,
    // Документные строки, для которых пришли новые пиксели, но окно
    // ещё не подтвердило последнюю плитку. Две координаты, без буфера.
    pending: Option<(i32,i32)>,
    // Полные строки, уже записанные в Tang. Поступление новой версии
    // картинки не делает прежнюю версию непригодной для движения.
    buffered: Option<(i32,i32)>,
    // Направление длинного шага не меняется от одной встречной стрелки.
    page_up: bool,
    balance_at: u64,
    pub(super) list: Option<Preview>,
}

impl Glide {
    fn intent(&mut self, delta:i32, now:u64) {
        if delta.unsigned_abs() >= 500 { self.page_up = delta < 0 }
        // Щелчок колеса занимает 120 строк. Не отбирать у встречного
        // щелчка 30 из них, пока продолжается серия движений колеса.
        self.balance_at=now+if (90..500).contains(&delta.unsigned_abs()) {4_500_000} else {1_300_000};
    }
    fn idle_lead(&self,end:i32)->i32 {
        // 720 строк вне видимой части. Шаг PageDown/Up равен 7/8 окна.
        // Остальные 90 строк остаются для немедленного обратного хода.
        let extra=self.bottom-720;
        let prefer=if self.page_up {630} else {extra-630};
        prefer.clamp((extra-(end-self.shown)).max(0).min(self.shown),self.shown.min(extra))
    }
    fn available(&self)->(i32,i32) {
        let (a,b) = self.range();
        self.buffered.map_or((a,b),|(l,h)|(a.min(l),b.max(h)))
    }
    fn position(&mut self, y:i32) -> bool {
        let (lo,hi) = self.range();
        let changed = y<lo || y>hi;
        if changed {
            self.lo=self.lo.min(y-self.origin+self.top);
            self.hi=self.hi.max(y-self.origin+720);
        }
        self.shown = y;
        // Если во время отправки пришла стрелка, вчерашний видимый край
        // стал частью запаса. Проверяем его относительно НОВОГО окна.
        // Иначе полоса ровно в один шаг останется без части картинки.
        if let Some(band) = self.pending.take() { self.received(band) }
        changed
    }
    pub(super) fn received(&mut self, band:(i32,i32)) {
        self.refresh_band(band);
        if !self.retained() { return }
        let t=band.0.max(self.shown+self.top);
        let b=band.1.min(self.shown+720);
        if t < b {
            self.pending = Some(self.pending.map_or((t,b),|(l,h)| (t.min(l),b.max(h))));
        }
    }
    fn range(&self) -> (i32,i32) {
        (self.origin+(self.lo-self.top).max(0),self.origin+self.hi-720)
    }
    /// Растр появился после подготовки соседних строк. Укорачиваем только
    /// соответствующий край ленты. Видимое меняет обычная сверка после PAN.
    pub(super) fn refresh_band(&mut self, (top, bottom): (i32,i32)) {
        self.list = None;
        if self.key == 0 { return }
        if self.retained() { self.buffered=Some(self.available()) }
        let visible = self.shown - self.origin;
        let lo = top.saturating_sub(self.origin);
        let hi = bottom.saturating_sub(self.origin);
        if hi > self.lo && lo < visible + self.top {
            self.lo = hi.min(visible + self.top);
        }
        if lo < self.hi && hi > visible + 720 {
            self.hi = lo.max(visible + 720);
        }
    }
    pub(super) fn settling(&self, now: u64) -> bool {
        self.until != 0 && now < self.until + 350_000
    }
    pub(super) fn in_motion(&self) -> bool {
        self.key != 0 && (self.until != 0 || self.waiting != 0)
    }
    // У окна с неподвижной шапкой ни глобус, ни меню не входят в полосу
    // документа. У остальных режимов иной способ наложения поверх ленты.
    pub(super) fn retained(&self) -> bool {
        self.key != 0 && self.top >= crate::glass::STRIP && !self.cropped && self.bottom == 1440
    }
    // Одно внешнее уведомление может отозвать ключ, хотя холст окна
    // сохранился. Начать с текущего положения на экране, а не с цели
    // клавиши. Вариант с отдельным PIN требует заново собрать слой.
    fn renew(&mut self, glass: &Glass, delta: i32, now: u64) -> bool {
        if self.cropped || self.renewed || self.bottom != 1440 || delta.abs() > 720
            || self.revision != glass.revision.get() || !glass.can_pan() || room() < 256 << 10 {
            return false
        }
        let lead = if delta < 0 { self.shown.min(720) } else { 0 };
        let Ok(key) = glass.begin_pan(lead,self.top) else { return false };
        self.renewed = true;
        self.buffered=None;
        self.key = key;
        self.origin = self.shown-lead;
        self.lo = lead+self.top;
        self.hi = lead+720;
        self.waiting = now+280_000;
        self.back = delta < 0;
        self.list = None;
        os::info!("pan renewed at={} top={}", self.shown,self.top);
        true
    }
    fn send(&self, glass: &Glass, row: i32, frames: u32, dots: &[u16]) -> bool {
        if !glass.can_pan() { return false }
        match glass.screen.pan(glass.window,self.key,row as u32,frames,dots) {
            Ok(_) => true,
            Err(e) => { os::info!("pan interrupted row={} frames={} {:?}",row,frames,e); false }
        }
    }
    fn rebase(&mut self,glass: &Glass,lead: i32) -> bool {
        let d = lead - (self.shown - self.origin);
        if !self.send(glass,lead,0,&[]) { return false }
        self.origin -= d;
        if let Some((l,h))=self.buffered {
            // Перенос в Tang отбрасывает строки за границами двух кадров.
            self.buffered=Some((l.max(self.origin),h.min(self.origin+self.bottom-720)));
        }
        self.lo = (self.lo + d).max(0);
        self.hi = (self.hi + d).min(self.bottom);
        true
    }
}
impl Engine {
    pub(super) fn mark_pan(&mut self) {
        let g = &self.glide;
        if g.until != 0 && let Some(page) = &mut self.tab.page {
            let w = page.world();
            if g.shown == w.layout.scroll.1 as i32 && g.round == self.round {
                w.brush.shifted_below(g.top);
            } else {
                w.brush.forget();
            }
            w.redraw = true;
        }
    }
    pub(super) fn stop_pan(&mut self) {
        self.mark_pan();
        self.glide = Glide::default();
    }
    pub(super) fn displaced(&mut self) -> bool {
        let Some((round,old)) = self.displayed else { return false };
        round == self.tab.round() && self.tab.page.as_mut().is_some_and(|p| {
            let w = p.world();
            w.scroll_surface && w.layout.scroll.1 as i32 != old
                && (w.view.width as i32,w.view.height as i32) == self.glass.lock().size
        })
    }

    // Перенос в окне не зависит от того, успела ли ОС выдать новую ленту.
    // При временном отказе операции оставляем цель, до paint не доходим.
    fn copy_motion(&mut self, old:i32) -> bool {
        let start = os::clock_us();
        let glass = &self.glass;
        let end = glass.lock().page_end();
        let w = self.tab.page.as_mut().unwrap().world();
        self.glide = Default::default();
        w.brush.begin_strip();
        if room() < 256<<10 {
            w.stock.relieve(room(),320<<10);
            // Дать странице освободить JS и принять запрос ОС. До
            // следующей попытки displaced() запрещает обычную отрисовку.
            if room() < 144<<10 { return false }
        }
        let target = web::paint::MoveRows {top:crate::glass::STRIP,bottom:end,
            copy:&mut |from,to,n| glass.lock().scroll(from,to,n,room()>=1<<20)};
        let Some((count,pixels)) = w.slide_surface(old,target,&mut |area,dots|glass.lock().page(area,dots)) else {
            return false
        };
        glass.lock().finish_page();
        let y = w.layout.scroll.1 as i32;
        self.displayed = Some((self.round,y));
        self.cache.scan = true;
        os::info!("slide y={} from={} copy={} edges={} px {}ms",y,old,count,pixels,(os::clock_us()-start)/1000);
        true
    }
    pub(super) fn finish_motion(&mut self) {
        let retained = self.glide.retained();
        if retained { self.lend_pan() }
        let w = self.tab.page.as_mut().unwrap().world();
        let y = w.layout.scroll.1 as i32;
        let g = &mut self.glide;
        // DRAW полосы отзывает ключ. Пока мышь держит бегунок,
        // оставляем окну готовые строки и абсолютную точку захвата.
        if g.key != 0 && w.holds_page() {
            if retained { self.take_pan(); }
            return
        }
        let restore = g.key != 0 && g.top == 0 && (g.in_motion() || g.bottom == 1408);
        let moved = g.in_motion();
        if g.in_motion() {
            w.brush.shifted_below(g.top);
            g.until = 0;
            g.waiting = 0;
        }
        if retained && moved && w.bar_seen {
            // Движение и бегунок уже показаны одной командой PAN. Запрашиваем
            // недостающие ресурсы, не создавая экранных плиток. Снять полоску
            // потребуется только по таймеру или при смене её состояния.
            w.rail_changed = false;
            w.request_visible();
            self.cache.scan=true;
            self.take_pan();
            return
        }
        let glass = &self.glass;
        let top = if restore { crate::glass::STRIP } else { 0 };
        let target = web::paint::MoveRows {top,bottom:720,copy:&mut |_,_,_|false};
        let mut kept = retained;
        if let Some((_,pixels)) = w.slide_surface(y,target,&mut |area,dots| {
            // С тем же порядком замков, что у WindowPan::input. Нельзя
            // перейти на обычный DRAW, если пока ждали, уехала лента.
            let desk = kept.then(|| DESK.lock());
            if desk.as_ref().is_some_and(|d| d.pan.as_ref().is_some_and(|p| p.moved)) { return }
            let mut out = glass.lock();
            if kept && out.patch(g.key,g.revision,y-g.origin,area,dots) { return }
            kept = false;
            out.page(area,dots)
        }) {
            if pixels > 0 && !kept { self.glide = Default::default(); }
            os::info!("pan settled y={} rail={} px",y,pixels);
        }
        if retained { self.take_pan(); }
    }

    /// Картинки и реальные изменения DOM публикуются по готовности,
    /// без второй копии страницы. Сдвиг может прервать цикл между любыми
    /// двумя плитками. SCREEN_PAN проверяет позицию повторно под замком ОС.
    pub(super) fn patch_document(&mut self) -> bool {
        if !self.glide.retained() || self.glide.round != self.tab.round() { return false }
        let Some(page) = self.tab.page.as_mut() else { return false };
        if !page.world().redraw || !page.is_ready() || page.world().too_big { return false }
        if page.world().layout.scroll.1 as i32 != self.glide.shown { return false }
        self.glide.list = None;
        self.lend_pan();
        let g = &self.glide;
        let page = self.tab.page.as_mut().unwrap();
        // Лента сохраняет переданные строки даже когда JS уже завершён.
        // Сверяемся с ней и при получении нового растра без нового сдвига.
        page.world().brush.shifted_below(g.top);
        if g.in_motion() && page.world().bar_seen && page.world().brush.tang {
            page.world().rail_changed=false;
        }
        page.world().brush.check_strip(g.top,room()>=448<<10);
        let start = os::clock_us();
        let (mut pixels,mut count,mut failed) = (0,0,false);
        let glass = &self.glass;
        let movement = web::paint::MoveRows { top:g.top, bottom:720, copy:&mut |_,_,_|false };
        page.paint_while(&mut |area,dots| {
            if HURRY.load(Ordering::Acquire) { return false }
            {
                let d = DESK.lock();
                if d.pan.as_ref().is_some_and(|p|p.moved) ||
                    d.orders.iter().any(|o|matches!(o, Order::Press { button:0, .. } | Order::Wheel {..} | Order::Key {down:true,..})) {
                    return false
                }
            }
            let ok = glass.lock().patch(g.key,g.revision,g.shown-g.origin,area,dots);
            if ok { pixels += dots.len(); count += 1 }
            else { failed = true }
            ok
        },Some(movement));
        let w = page.world();
        let same = w.brush.pan_top() == Some(g.top) && w.layout.scroll.1 as i32 == g.shown;
        w.brush.committed(g.shown+g.top,g.shown+720);
        // На прерванном проходе остаются неотправленные строки. Они
        // относятся к координатам документа до получения события ввода.
        self.glide.pending = w.redraw.then_some((g.shown+g.top,g.shown+720));
        let moved = self.take_pan();
        let g = &mut self.glide;
        let end = os::clock_us();
        self.cache.scan = true;
        self.painted = (end,end-start);
        os::info!("pan patch y={} pixels={} blocks={} {}ms moved={} lost={}",g.shown,pixels,count,(end-start)/1000,moved,failed);
        if !moved {
            g.until = 0;
            g.waiting = 0;
            if failed || !same { self.glide = Default::default() }
        }
        true
    }
    /// Между шагами не просим страницу рисовать текущий экран. Движение
    /// выполняет видеоконтроллер, окончательная сверка — после паузы ввода.
    pub(super) fn moving(&mut self, direct: bool, now: u64) -> bool {
        let shifted = self.displaced();
        let old = self.displayed.map_or(0,|p|p.1);
        if shifted && self.glide.key == 0 {
            // После DRAW браузер может ещё не успеть подготовить ленту.
            // Начинаем с реально видимого кадра, а не с новой цели ввода.
            self.extend_pan(false);
            if self.glide.key == 0 { return self.copy_motion(old) }
        }
        let g = &mut self.glide;
        if g.key == 0 { return false }
        let valid = {
            let glass = self.glass.lock();
            glass.can_pan() && g.revision == glass.revision.get()
        };
        if self.tab.round() != g.round || self.tab.page.is_none() || !valid {
            if shifted { return self.copy_motion(old) }
            self.stop_pan();
            return false
        }
        let y = self.tab.page.as_mut().unwrap().world().layout.scroll.1 as i32;
        let delta = y - g.shown;
        if delta != 0 && (shifted || direct || g.until > now || g.waiting != 0) {
            if now < g.next { return true }
            let (lo,hi) = g.available();
            let ready = y.clamp(lo,hi);
            // Хвост до края экрана показываем сразу. Пока Tang движется,
            // готовим продолжение. При дальнем переходе общей части может не быть.
            // Не сбрасывать ленту из-за неполной следующей полосы.
            // Один шаг подготовки идёт между проверками ввода. Направление
            // можно изменить сразу, ожидание без прогресса ограничено.
            g.back = delta < 0;
            g.intent(delta,now);
            if ready != y && delta.abs() <= 720 && (ready-g.shown).abs() < 24 && room() >= 256 << 10 {
                if g.waiting == 0 { g.waiting = now + 280_000 }
                if now < g.waiting { return true }
            }
            g.waiting = 0;
            let y = if delta.abs() <= 720 && ready != g.shown { ready } else { y };
            let delta = y - g.shown;
            let row = y - g.origin;
            if row >= 0 && (lo..=hi).contains(&y) {
                let frames = duration(g.top, delta);
                let w = self.tab.page.as_mut().unwrap().world();
                let rail = w.page_bar().filter(|_|g.bottom==1440).map(|b|b.rail(g.shown,y));
                let ok = {
                    let glass=self.glass.lock();
                    glass.can_pan() && glass.revision.get()==g.revision &&
                        glass.move_pan(g.key,row as u32,frames,rail).is_ok()
                };
                if ok {
                    w.rail_changed |= rail.is_some();
                    if g.position(y) { w.redraw=true }
                    self.displayed = Some((g.round,y));
                    g.renewed = false;
                    // Следующий шаг уже можно передавать во время завершающего
                    // COPY. Дальше одной команды вперёд очередь не наращиваем.
                    g.next = now + (frames as u64 + 1)*17_000;
                    g.until = g.next + if self.tab.is_reading() { 46_000 } else { 540_000 };
                    os::info!("pan y={} frames={} range={}..{} call={}ms top={} free={} KB",y,frames,g.origin+(g.lo-g.top).max(0),g.origin+g.hi-720,(os::clock_us()-now)/1000,g.top,room()>>10);
                    return true
                }
                if g.renew(&self.glass.lock(),delta,now) {
                    w.brush.begin_strip();
                    return true
                }
            }
            os::info!("pan missed y={} range={}..{}",y,g.origin+(g.lo-g.top).max(0),g.origin+g.hi-720);
            return self.copy_motion(old)
        }
        g.waiting = 0;
        if g.until > now { return true }
        // Оставляем ключ окну до конца такта JS, включая паузу после жеста.
        if delta != 0 { self.stop_pan() }
        false
    }
    /// Один прерываемый шаг в свободное время. Нижние и верхние строки
    /// готовятся по мере приближения к краю, без второго холста в PSRAM.
    pub(super) fn prepare_pan(&mut self) -> Option<f64> {
        self.extend_pan(false)
    }
    /// После записи новых пикселей ключ отозван. Перед следующим тактом
    /// занятой страницы оставляем окну хотя бы по одному шагу в обе стороны.
    /// Работа ограничена одной полосой до очередного опроса ввода.
    pub(super) fn guard_pan(&mut self) -> bool {
        let g = &self.glide;
        if self.round != self.tab.round() || g.waiting != 0 || room() < GUARD { return false }
        let Some(page) = self.tab.page.as_mut() else { return false };
        let w = page.world();
        let y = w.layout.scroll.1 as i32;
        if y <= 0 || w.too_big || w.redraw && g.until == 0 || w.pan_limit() <= 0 { return false }
        let (lo,hi) = g.range();
        // После первого шага в обе стороны доводим запас по ходу движения
        // до одного щелчка колеса. Между полосами проверяется очередь ввода.
        // Если остановиться ровно на краю запаса, следующий такт JS
        // оставит окно без обратного хода. Бережём и обратный шаг.
        let (before,after) = if g.key!=0 {
            ((y-g.origin).clamp(0,120), (g.origin+g.bottom-720-y).clamp(0,120))
        } else { (120,120) };
        if g.key != 0 && (lo <= (y-before).max(0) && hi >= (y+after).min(w.pan_limit()) || g.shown != y) { return false }
        self.extend_pan(true) == Some(1.0) && self.glide.key != 0
    }
    fn extend_pan(&mut self, guard: bool) -> Option<f64> {
        let now = os::clock_us();
        self.ahead(now);
        let g = &mut self.glide;
        if now < g.retry { return Some((g.retry-now) as f64 / 1000.0) }
        let free = room() >> 10;
        // Короткая опись, холст 8 строк (40 КиБ) и запас на передачу.
        // Когда запас исчерпан, уже подготовленные строки остаются в Tang.
        let reuse = g.list.is_some() && g.in_motion() && g.key != 0;
        if free < (if reuse { 200 } else { 256 }) || self.tab.round() != self.round || guard && free < (GUARD >> 10) {
            g.list = None;
            return None
        }
        let page = self.tab.page.as_mut()?;
        let w = page.world();
        // Цель уже в окне. При давлении на память не начинать новую
        // опись ради скрытых строк, даже по запросу guard_pan. Ключ и
        // готовые строки остаются у окна, а реальное движение приоритетно.
        if g.key != 0 && g.shown == w.layout.scroll.1 as i32 && g.waiting == 0
            && free < 448 {
            g.list = None;
            return None
        }
        // Во время распаковки растров не конкурируем за последние
        // страницы. Заполненная часть ленты всё равно доступна вводу.
        if !guard && free < 896 && w.stock.decoding() && g.until == 0 && g.waiting == 0
            && self.displayed == Some((self.round,w.layout.scroll.1 as i32)) {
            g.list = None;
            return Some(100.0)
        }
        let end = w.pan_limit();
        let (round,visible) = self.displayed?;
        let cold = g.key == 0 && visible != w.layout.scroll.1 as i32;
        if end == 0 || round != self.round || visible > end
            || !cold && g.until == 0 && g.waiting == 0 && w.redraw
            || g.key != 0 && visible != g.shown { return None }
        if g.key == 0 {
            if !cold && !guard && now < self.painted.0 + 180_000 { return Some(100.0) }
            if !self.glass.lock().can_pan() { return None }
            let mut mask = None;
            g.top = match w.brush.pan_top() {
                Some(t) => t,
                None if free >= 320 && let Some(m) = w.brush.moving_regions() => { mask=Some(m); 0 }
                None if w.brush.can_pin() => 0,
                None => return None,
            };
            let layer = if g.top > 0 || mask.is_some() { None } else if w.brush.can_pin() && free < 512 {
                return None
            } else { match w.pan_layer() {
                Ok(layer) => layer,
                Err(()) => { g.retry = now + 1_000_000; return None }
            }};
            let glass = self.glass.lock();
            if !glass.can_pan() { return None }
            let y = visible;
            g.bottom = if layer.is_some() {1408} else {1440};
            let extra = g.bottom-720;
            let lead = 240.min(y).max(extra - (end-y)).clamp(0,extra);
            let regions = mask.as_ref().map_or(&[][..],|m| m.0.as_slice());
            match glass.begin_regions(lead,g.top,regions) {
                Ok(key) => {
                    w.brush.begin_strip();
                    if g.top >= crate::glass::STRIP && free >= 368 {
                        w.brush.committed(y+g.top,y+720);
                    }
                    g.cropped = mask.is_some();
                    if let Some((parts,column,pins)) = mask {
                        w.brush.column=column;
                        let mut preview=None;
                        for [_,t,_,b] in pins {
                            for row in (t..b).step_by(16) {
                                let mut sent=false;
                                w.pan_rows(&mut preview,y+row,(b-row).min(16), &mut |pixels| {
                                    sent=glass.screen.pan(glass.window,key,(lead+row) as u32,0,pixels).is_ok()
                                });
                                if !sent { g.retry=now+100_000; return Some(100.0) }
                            }
                        }
                        os::info!("pan regions={} column={:?}",parts.len()/4,column);
                    }
                    if let Some(pin) = layer {
                        let [x,y0,x1,y1] = pin.area;
                        let rect = os::screen::Rect::new(x,y0,x1-x,y1-y0);
                        if let Err(e) = glass.screen.pin(glass.window,key,rect,&pin.dots) {
                            os::info!("pan layer unavailable {:?}", e);
                            g.retry = now + 1_000_000;
                            return None
                        }
                        // Под значком в исходном кадре должен остаться настоящий фон.
                        let mut preview = None;
                        for row in (y0..y1).step_by(24) {
                            let mut sent = false;
                            w.pan_rows(&mut preview,y+row,(y1-row).min(24), &mut |pixels| {
                                sent = glass.screen.pan(glass.window,key,(lead+row) as u32,0,pixels).is_ok()
                            });
                            if !sent { g.retry = now + 300_000; return Some(300.0) }
                        }
                        os::info!("pan layer {} {} {}x{}",x,y0,x1-x,y1-y0);
                    }
                    g.revision = glass.revision.get();
                    g.key = key;
                    g.round = self.round;
                    g.shown = y;
                    // После DRAW у новой ленты нет истории. Берём направление
                    // документа, уже известное опережающему чтению.
                    g.back = if cold { (w.layout.scroll.1 as i32) < y } else { self.cache.back };
                    g.origin = y - lead;
                    // В исходном кадре под шапкой пока нет документа.
                    // Достроим его перед первым шагом назад.
                    g.lo = lead+g.top;
                    g.hi = lead+720;
                    os::info!("pan begin y={} end={} top={} free={} KB",y,end,g.top,free);
                }
                Err(e) => {
                    os::info!("pan idle {:?}",e);
                    g.retry = now + 80_000;
                    return None
                }
            }
            return Some(1.0)
        }
        let at = g.shown - g.origin;
        if !guard && !g.in_motion() && g.retained() && g.balance_at!=0 && now>=g.balance_at
            && g.shown == w.layout.scroll.1 as i32 && free>=384 {
            let lead=g.idle_lead(end);
            g.balance_at=0;
            g.back=g.page_up;
            if lead != at && !g.rebase(&self.glass.lock(),lead) {
                self.stop_pan();
                return Some(1.0)
            }
        } else if !g.back && at > (if g.page_up {680} else {528}) && g.origin+g.bottom < end+720
            || g.back && at < (if g.page_up {192} else {40}) && g.origin > 0 {
            let lead = if g.back { 576.min(g.shown) } else { 144.max(g.bottom-720 - (end-g.shown)) };
            if !g.rebase(&self.glass.lock(),lead) {
                self.stop_pan();
                return Some(1.0)
            }
        }
        let at = g.shown - g.origin;
        let up = g.lo.min(g.origin+g.lo-g.top);
        let down = (g.bottom-g.hi).min(end+720-g.origin-g.hi);
        if up <= 0 && down <= 0 {
            g.list = None;
            return None
        }
        // Первый полный шаг в направлении движения, затем обратный.
        // В том числе при нехватке памяти, когда готовим лишь 8 строк за такт.
        let prev = at + g.top - g.lo;
        let next = g.hi - at - 720;
        let balanced = guard || g.waiting == 0 && g.shown == w.layout.scroll.1 as i32;
        let above = up > 0 && (down <= 0 || if balanced && prev.min(next) < 120 {
            let step = if prev.min(next) < 40 { 40 } else { 120 };
            prev < step && (g.back || next >= step)
        } else { g.back || next >= 120 && prev < 120 });
        let mut rows = if above { up } else { down }.min(if free < 384 { 8 } else if free < 512 { 16 } else { 24 });
        let buffered=g.buffered.is_some_and(|(lo,hi)| {
            let stored=if above {g.origin+g.lo-(lo+g.top)} else {hi+720-(g.origin+g.hi)};
            if stored>0 { rows=rows.min(stored); true } else { false }
        });
        // Совместить следующий стык с сеткой документа. После первого
        // неполного блока все следующие полосы состоят из целых восьмёрок.
        if rows>=8 {
            let edge=if above {g.origin+g.lo} else {g.origin+g.hi};
            let cut=if above {rows-edge} else {rows+edge};
            rows-=cut.rem_euclid(8);
        }
        let row = if above { g.lo-rows } else { g.hi };
        let mut ok = false;
        // Начало ленты уже зафиксировано. Пока строим одну полосу за
        // экраном, окно вправе показывать только ранее готовые строки.
        Self::publish(g, &self.glass, w,true);
        let mut preview = g.list.take();
        let wrote=w.update_rows(&mut preview,g.origin+row,rows,buffered,&mut |dots| {
            ok = g.send(&self.glass.lock(),row,0,dots)
        });
        if !wrote { ok=true }
        if ok {
            if wrote && room() >= 264 << 10 && let Some(p) = preview.as_mut() {
                w.brush.sent_rows(p,g.origin+row,rows);
            } else if wrote {
                // Недостоверна только сейчас переданная полоса.
                w.brush.unsaved_rows(g.origin+row,rows);
            }
            if above { g.lo -= rows } else { g.hi += rows }
            // Во время одного движения следующие восемь строк используют
            // ту же опись. Не выкидывать её только из-за временного холста.
            if room() >= 288 << 10 || g.in_motion() && room()>=200 << 10 { g.list = preview; }
        }
        self.take_pan();
        if !ok {
            self.stop_pan();
            return Some(10.0)
        }
        Some(1.0)
    }
}
