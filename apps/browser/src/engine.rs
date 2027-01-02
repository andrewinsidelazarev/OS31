//! Поток страницы: здесь живёт вкладка — разбор HTML, скрипты, раскладка и рисование.
//!
//! ПОЧЕМУ ОТДЕЛЬНЫЙ ПОТОК. Скрипты сайта думают столько, сколько им нужно, иногда секунды. Окно всё это время должно отвечать: глобус крутится,
//! панель выезжает, «Стоп» нажимается. Поэтому окно и мышь — в главном потоке (`lib.rs`), а страница — в этом, и у платы как раз два ядра.
//!
//! КАК ОНИ ГОВОРЯТ. Окно кладёт распоряжения (`Order`) в очередь и звонит в `BELL`; страница рассказывает о себе через `Face`, `Aim` и `Choice`,
//! а готовые точки отдаёт стеклу (`glass.rs`). Сеть и распаковщик картинок тоже звонят в `BELL`, когда у них что-то готово.
use crate::{book, cache, disk, glass::Glass, net, pages, photos, saving};
use core::{
    cell::RefCell,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
    time::Duration,
};
use os::{
    Bell, Error, Mutex, Result,
    abi::*,
    alloc::{boxed::Box, format, rc::Rc, string::String, sync::Arc, vec::Vec},
    clipboard,
    screen::Rect,
    thread::{self, Thread},
    time::Clock,
    words::Words,
};
use web::{css::sheet::View, input::Shape, net::Answer, shared::Shared, tab::{Excuse, Outgoing, Tab}, world::System};

/// Звонок потоку страницы: есть новое.
pub static BELL: Bell = Bell::new();
/// Человек уже просит другое: скрипту, который сейчас работает, пора остановиться.
static HURRY: AtomicBool = AtomicBool::new(false);
/// Столько памяти даём данным скриптов и столько стека — им самим.
const MEMORY: usize = 12 << 20;
const STACK: usize = 256 << 10;
/// Печенье и записки сайтов пишем на диск не чаще.
const WRITES: u64 = 60_000_000;

/// Распоряжение окна.
pub enum Order {
    /// Открыть то, что набрали: адрес или слова для поиска.
    Go(String),
    Translation(String, String),
    Travel(i32),
    Reload,
    Stop,
    Point { x: f32, y: f32, buttons: i32, bits: i32 },
    Press { down: bool, x: f32, y: f32, button: i32, buttons: i32, bits: i32 },
    Wheel { x: f32, y: f32, dx: f32, dy: f32, bits: i32 },
    Leave,
    Key { down: bool, name: String, code: String, number: i32, bits: i32, again: bool },
    /// Выбран пункт раскрытого списка.
    Choose(u32, i32),
    Size(View),
    /// Это место экрана освободила плашка.
    Paint(Rect),
    /// К браузеру вернулись.
    Wake,
    Save(String),
    Speak(Words),
    Bye,
}
/// Что показать о странице.
#[derive(Clone, Default, PartialEq)]
pub struct Face {
    pub address: String,
    pub title: String,
    pub loading: bool,
    pub back: bool,
    pub forward: bool,
    /// Программы страницы пришлось остановить: им не хватило памяти.
    pub stopped: bool,
    pub reading: bool,
    pub snapshot: bool,
    pub languages: Option<Arc<Vec<(String, String)>>>,
}
/// Что под мышью.
#[derive(Clone, Default, PartialEq)]
pub struct Aim {
    /// Для какого места на странице это узнали.
    pub at: (i32, i32),
    pub link: Option<String>,
    pub picture: Option<String>,
    pub hint: Option<String>,
}
/// Страница просит раскрыть список `<select>`: где он на экране и его пункты — слова, можно ли выбрать, выбран ли сейчас.
pub struct Choice {
    pub list: u32,
    pub at: Rect,
    pub options: Vec<(String, bool, bool)>,
}
struct Desk {
    orders: Vec<Order>,
    pan: Option<glide::WindowPan>,
    face: Face,
    aim: Aim,
    choice: Option<Choice>,
    /// Кнопка своей страницы просит открыть строку адреса.
    address: bool,
}
static DESK: Mutex<Desk> = Mutex::new(Desk {
    orders: Vec::new(),
    pan: None,
    face: Face { address: String::new(), title: String::new(), loading: false, back: false, forward: false, stopped: false, reading: false, snapshot: false, languages: None },
    aim: Aim { at: (-1, -1), link: None, picture: None, hint: None },
    choice: None,
    address: false,
});
pub fn face() -> Face {
    DESK.lock().face.clone()
}
pub fn aim() -> Aim {
    DESK.lock().aim.clone()
}
pub fn choice() -> Option<Choice> {
    DESK.lock().choice.take()
}
/// Просили ли открыть строку адреса.
pub fn asks_address() -> bool {
    core::mem::take(&mut DESK.lock().address)
}
pub fn order(order: Order) {
    let mut desk = DESK.lock();
    // Метка ставится и снимается под одним замком с очередью: иначе страница, забрав прежние распоряжения, стёрла бы метку только что пришедшего.
    if matches!(order, Order::Go(_) | Order::Translation(..) | Order::Travel(_) | Order::Reload | Order::Stop | Order::Bye) {
        HURRY.store(true, Ordering::Release);
    }
    // Пока страница занята, мышь успевает уйти далеко: важно только, где она сейчас. То же с колесом — складываем обороты.
    if let Some(pan) = &mut desk.pan { pan.input(&order) }
    match (desk.orders.last_mut(), &order) {
        (Some(last @ Order::Point { .. }), Order::Point { .. }) => *last = order,
        (Some(Order::Wheel { dx: across, dy: down, .. }), Order::Wheel { dx, dy, .. }) => (*across, *down) = (*across + dx, *down + dy),
        _ => desk.orders.push(order),
    }
    drop(desk);
    BELL.ring();
}

// ---- Время ----

/// Который час: миллисекунды с 1970 года в миг `at` по часам платы и пояс в минутах. Спрашивать службу часов при каждом `Date.now()` дорого.
struct Time {
    at: u64,
    milliseconds: f64,
    zone: i32,
}
static TIME: Mutex<Time> = Mutex::new(Time { at: 0, milliseconds: 0.0, zone: 0 });
pub fn set_time(clock: &Clock) {
    if let Some(now) = clock.now() {
        *TIME.lock() = Time { at: os::clock_us(), milliseconds: f64::from(now.seconds) * 1000.0 + f64::from(now.microseconds) / 1000.0, zone: now.zone / 60 };
    }
}
pub fn now() -> f64 {
    let time = TIME.lock();
    time.milliseconds + (os::clock_us() - time.at) as f64 / 1000.0
}
const SYSTEM: System = System {
    now,
    zone: |_| TIME.lock().zone,
    random: |bytes| {
        let _ = os::random(bytes);
    },
    poll: || !HURRY.load(Ordering::Acquire),
    wanted: || NEED.swap(false, Ordering::AcqRel),
    room,
    kept: cache::read,
};
/// Сколько ещё памяти система даст программе.
pub fn room() -> usize {
    os::memory().map_or(0, |info| info.pages_free as usize * info.page_size as usize)
}
/// Декодер может взять картинку мельче. Просить страницу освободить память здесь нельзя:
/// она выбрасывала соседние видимые картинки, и декодер начинал их по кругу.
/// Крупная распаковка должна оставить запас ещё и под рисование следующей полосы.
pub fn spare(bytes: usize) -> Result {
    // На Еве при накоплении 300 КиБ RGB и остатке 300 КиБ первый же
    // обработчик прокрутки вытеснял страницу. Для крупных картинок оставляем
    // три LAST под JS, холст и следующий ответ сети. Миниатюра может взять меньше.
    let reserve = if bytes >= 80 << 10 { 3 * js::LAST } else { js::LAST + (16 << 10) };
    if room() < bytes.saturating_add(reserve) {
        return Err(Error::NO_MEMORY);
    }
    os::fits(bytes)
}
/// То же для ответа сервера. Картинку, которой не хватило места, страница покажет рамкой, а без списка или куска программы она пуста, и второй
/// раз сайт его не попросит. Поэтому ждём долго: большая программа сайта досчитает и отдаст своё.
pub fn spare_answer(bytes: usize) -> Result {
    patient(bytes, ANSWER_TURNS)
}
fn patient(bytes: usize, turns: usize) -> Result {
    let need = bytes + js::LAST;
    let (mut busy, mut calm) = (0, 0);
    loop {
        if room() >= need && os::fits(bytes).is_ok() {
            return Ok(());
        }
        // Пока просьба не услышана, страница занята: на плате большая программа сайта считает по многу секунд. Терпение считаем с уборки —
        // иначе файл, пришедший посреди такого счёта, пропал бы, и на странице осталось бы пустое место.
        if NEED.load(Ordering::Acquire) {
            busy += 1;
        } else {
            if calm % 10 == 0 {
                NEED.store(true, Ordering::Release);
                BELL.ring();
            }
            calm += 1;
        }
        if busy > SPARE_BUSY || calm > turns {
            return Err(Error::NO_MEMORY);
        }
        os::sleep(Duration::from_millis(100));
    }
}
/// Кому-то не хватает памяти: странице пора убрать лишнее.
static NEED: AtomicBool = AtomicBool::new(false);
/// Сколько байтов просит другая программа; 0 — никто не просит.
static LACK: AtomicUsize = AtomicUsize::new(0);
/// Впереди сейчас другое окно.
static AWAY: AtomicBool = AtomicBool::new(false);
/// Система просит отдать лишнее: другой программе не хватает `bytes` байтов. Ждать она будет полторы секунды.
pub fn lend(bytes: usize) {
    LACK.fetch_max(bytes.max(1), Ordering::AcqRel);
    NEED.store(true, Ordering::Release);
    BELL.ring();
}
/// Впереди наше окно или чужое.
pub fn front(ours: bool) {
    AWAY.store(!ours, Ordering::Release);
    // При смене окна указатель мог остаться над карточкой. Уведомляем страницу,
    // пока она ещё может закрыть подсказку и вернуть обычный вид.
    order(if ours { Order::Wake } else { Order::Leave });
}
/// Сколько раз по 100 мс ждать, пока место найдётся: после уборки и пока до неё не дошло.
const ANSWER_TURNS: usize = 150;
const SPARE_BUSY: usize = 200;

/// С чем страница начинает.
pub struct Start {
    pub view: View,
    pub words: Words,
    pub first: String,
}
pub fn start(glass: Arc<Mutex<Glass>>, start: Start) -> Result<Thread<()>> {
    // Сверх стека скриптов нужен стек тому, кто их зовёт: раскладке и рисованию.
    thread::spawn(STACK + (128 << 10), 5, move || Engine::new(glass, start).run())
}

#[path = "glide.rs"]
mod glide;
#[path = "ahead.rs"]
mod ahead;

struct Engine {
    // Последняя подтверждённая позиция документа в холсте окна.
    // Отзыв ключа PAN не меняет ни холст, ни эту координату.
    displayed: Option<(u32,i32)>,
    // Пока Tang занят вводом, картинки для видимых мест могут быть в пути.
    decoding_until: u64,
    cache: ahead::Cache,
    glide: glide::Glide,
    glass: Arc<Mutex<Glass>>,
    tab: Tab,
    saved: Option<crate::snapshot::Copy>,
    words: Words,
    /// Когда рисовали в последний раз и сколько это заняло, мкс.
    painted: (u64, u64),
    /// Что уже записано на диск о сайтах и когда смотрели.
    sites: (u32, u64),
    /// Страница, о которой история уже знает: адрес, название и сколько раз оно менялось.
    noted: (String, String, u32),
    /// Где мышь была в последний раз, и на какой странице мы об этом спрашивали: на новой под мышью уже другое.
    mouse: Option<(f32, f32)>,
    round: u32,
    // Плашка и смена обложки пишут в экран и отзывают у Tang ленту.
    // Показываем смену режима по окончании первого действительного кадра.
    announce_reading: bool,
    first: Option<String>,
    last_pool: (u32,usize,usize),
}
impl Engine {
    fn new(glass: Arc<Mutex<Glass>>, start: Start) -> Engine {
        let mut shared = Shared { agent: "Mozilla/5.0 (OS31; rv:1.0) TSafari/1.0".into(), ..Shared::default() };
        shared.language = tongue(&start.words).into();
        if let Some(text) = disk::read("sites") {
            disk::take_sites(&mut shared, &text);
        }
        if disk::fonts(&mut shared.fonts) == 0 {
            os::warn!("no fonts in SYSTEM31/FONTS");
        }
        let sites = (sum(&disk::sites(&shared, now())), os::clock_us());
        let mut tab = Tab::new(Rc::new(RefCell::new(shared)), SYSTEM, start.view, MEMORY, STACK);
        tab.excuse = excuse(start.words);
        Engine { displayed:None, decoding_until:0, announce_reading:false, cache: Default::default(), glide: Default::default(), glass, tab, saved: None, last_pool: (0,0,0), words: start.words, painted: (0, 0), sites, noted: Default::default(), mouse: None, round: 0, first: Some(start.first) }
    }
    fn run(&mut self) {
        if let Some(first) = self.first.take() {
            self.go(&first);
        }
        loop {
            let heard = BELL.count();
            let orders = {
                let mut desk = DESK.lock();
                HURRY.store(false, Ordering::Release);
                core::mem::take(&mut desk.orders)
            };
            // Обходим паузу на прокрутке, сохраняя группировку быстрых нажатий при наборе текста.
            let mut direct = orders.iter().any(|o| match o {
                Order::Wheel { .. } => true,
                Order::Key { down: true, name, .. } => matches!(name.as_str(),
                    "ArrowUp" | "ArrowDown" | "ArrowLeft" | "ArrowRight" | "PageUp" | "PageDown" | "Home" | "End" | " "),
                _ => false,
            });
            if self.glide.key != 0 && orders.iter().any(|o| !matches!(o, Order::Point {..} | Order::Wheel {..} | Order::Key {..} | Order::Press { button:0, .. })
                && !(matches!(o,Order::Leave) && self.glide.retained() && !AWAY.load(Ordering::Acquire))) {
                self.stop_pan();
            }
            for order in orders {
                if matches!(order, Order::Bye) {
                    self.write_sites();
                    return;
                }
                // Кнопка на полосе сохраняет ключ PAN. Клик по содержимому
                // и вложенные области обрабатываются как прежде.
                if let Order::Press {down,x,y,button:0,..} = &order {
                    let bar = self.tab.page.as_mut().is_some_and(|p| {
                        let w = p.world();
                        if *down { w.page_bar().is_some_and(|b| b.hit(*x,*y)) } else { w.holds_page() }
                    });
                    if bar { direct = true }
                    else if self.glide.key != 0 { self.stop_pan() }
                } else if matches!(&order, Order::Point {buttons,..} if buttons & 1 != 0)
                    && self.tab.page.as_mut().is_some_and(|p| p.world().holds_page()) {
                    direct = true;
                }
                self.obey(order);
            }
            // Сначала передать готовое движение. Очередной такт скрипта
            // или разбор ответа сети может занять заметную часть секунды.
            // Не начинать тяжёлый такт JS между двумя движениями. Запросы
            // остаются в очереди до паузы, обработка клавиш идёт на каждом
            // обороте. Системный запрос памяти и уход с экрана не задерживаем.
            if (direct || self.glide.in_motion() || self.displaced()) && !AWAY.load(Ordering::Acquire)
                && LACK.load(Ordering::Acquire) == 0 && self.moving(direct,os::clock_us())
            {
                if HURRY.load(Ordering::Acquire) { continue }
                let wait = self.prepare_pan().unwrap_or(12.0).clamp(1.0,12.0);
                self.lend_pan();
                BELL.wait(heard, Duration::from_micros((wait * 1000.0) as u64));
                self.take_pan();
                continue
            }
            if !direct && !AWAY.load(Ordering::Acquire) && LACK.load(Ordering::Acquire) == 0
                && !NEED.load(Ordering::Acquire) && !HURRY.load(Ordering::Acquire) && self.guard_pan() { continue }
            if !DESK.lock().orders.is_empty() { continue }
            // ЛКМ уже захватила бегунок. Не входить между захватом и
            // первым движением в скрипт, который может работать секунды.
            if self.glide.key != 0 && !AWAY.load(Ordering::Acquire)
                && LACK.load(Ordering::Acquire)==0 && !NEED.load(Ordering::Acquire)
                && self.tab.page.as_mut().is_some_and(|p|p.world().holds_page()) {
                self.lend_pan();
                BELL.wait(heard,Duration::from_millis(12));
                self.take_pan();
                continue
            }
            // На холостом такте список нужен соседней полосе. Его сборка
            // обходит документ. Отдаём ссылки на растры перед работой JS
            // или при запросе памяти, не после каждой порции из 8–24 строк.
            if self.glide.list.is_some() && (NEED.load(Ordering::Acquire)
                || room() < js::TIGHT && (self.glide.in_motion()
                    || self.tab.page.as_mut().is_some_and(|p| {
                        let w = p.world();
                        !w.tasks.is_empty() || !w.waiting.is_empty() || w.redraw
                    }))) {
                self.glide.list = None
            }
            self.lend_pan();
            let work = os::clock_us();
            let decoded = self.receive();
            if let Some(copy) = &self.saved && !copy.valid(self.tab.round()) {
                copy.detach(&mut self.tab);
                self.saved = None;
            }
            self.save_memory();
            // Сборщик JS видит уже уменьшенный запас. Вернуть холсты и
            // временные отпечатки до входа в задачу страницы. Готовые
            // строки в Tang и ключ управления окном при этом сохраняются.
            if self.glide.key != 0 && room() < 384<<10 && let Some(page)=self.tab.page.as_mut() {
                page.world().release_paint_buffers();
            }
            let running = self.tab.page.as_ref().is_some_and(|p| !p.scripts_off());
            let mut wait = self.tab.step_observed(|page| {
                let (why,used,held,nodes,laid,boxes) = page.pressure();
                os::warn!("pressure {} free={} KB JS={}/{} KB DOM={} laid={} boxes={}",
                    why,room()>>10,used>>10,held>>10,nodes,laid,boxes);
            });
            if running && self.tab.is_reading() && self.glide.in_motion() {
                self.announce_reading = true;
            }
            if running && let Some(page) = &mut self.tab.page && page.scripts_off() {
                let w = page.world();
                os::warn!("scripts stopped: {} KB free after release, {} requests, {} pictures, {} KB drawn",
                    room() >> 10, w.sent.len(), w.pictures.list.len(), w.stock.bytes() >> 10);
                // После освобождения кучи не посылать пустые места поверх
                // уже показанных картинок. Сначала поставить в очередь
                // распаковку. Окно по-прежнему распоряжается лентой.
                self.decoding_until=0;
                if (self.announce_reading || self.glide.retained()) && room()>=1<<20 && w.scroll_surface {
                    w.stock.memory_released();
                    w.request_visible();
                    self.decoding_until=os::clock_us()+400_000;
                }
            }
            if self.send() {
                wait = Some(0.0); // своя страница уже пришла: ждать некого, пора её разбирать
            }
            // Не позволяем уведомлению о нехватке памяти отозвать PAN
            // посреди сверки. Переход на другой документ сообщаем сразу.
            self.announce_reading &= self.tab.is_reading() && self.glide.in_motion()
                && self.tab.round() == self.round && !AWAY.load(Ordering::Acquire);
            if !self.announce_reading { self.tell() }
            let moved = self.take_pan();
            // Сначала получить реальную позицию окна. Пока декодер
            // работал, UI мог перенести любую из этих строк на экран.
            if let Some(band) = decoded && self.round == self.tab.round() {
                self.glide.received(band)
            }
            let elapsed = (os::clock_us()-work)/1000;
            if elapsed >= 750 { os::info!("page work {}ms ui={} free={} KB",elapsed,moved,room()>>10); }
            if moved { continue }
            let mut again = self.paint(wait.is_some_and(|wait| wait <= 0.0), direct);
            if self.announce_reading && !self.glide.in_motion() {
                self.announce_reading = false;
                self.tell();
            }
            if !HURRY.load(Ordering::Acquire) && let Some(due) = self.prepare_pan() {
                again = Some(again.unwrap_or(due).min(due));
            }
            // Рисуя, страница узнаёт, каких картинок ей не хватает: просим их сразу, а не на следующем круге.
            if self.send() {
                wait = Some(0.0);
            }
            if let Some(page) = self.tab.page.as_ref() {
                let ((js,peak,packed),compiled,gc,(rgb,high,reused)) = page.memory_stats();
                let sample = (self.tab.round(),rgb,peak >> 19);
                if sample != self.last_pool && (rgb != 0 || peak >= 512 << 10) {
                    self.last_pool = sample;
                    os::info!("pools KB: JS {} peak {} packed {} compiled {} GC {} RGB {} peak {} reused {} free {}",
                        js>>10,peak>>10,packed,compiled>>10,gc,rgb>>10,high>>10,reused,room()>>10);
                }
            }
            if self.tab.is_snapshot() && let Some(copy) = &mut self.saved {
                copy.report(&mut self.tab);
            }
            if again.is_none() && self.tab.page.as_mut().is_some_and(|page| page.world().redraw) {
                again = Some(16.0);
            }
            if let Some(again) = again {
                wait = Some(wait.unwrap_or(again).min(again));
            }
            if self.tab.is_loading() || wait.is_some_and(|wait| wait <= 0.0) {
                // Есть чем заняться: новое посмотрим на следующем круге.
                if wait.is_some_and(|wait| wait <= 0.0) {
                    continue;
                }
            } else if os::clock_us() - self.sites.1 > WRITES {
                self.write_sites();
            }
            let pause = wait.unwrap_or(1000.0).clamp(1.0, 1000.0);
            // Готовая лента доступна окну и в ожидании. Нажатие больше
            // не ждёт выхода потока документа из сна и вызова page.key.
            self.lend_pan();
            BELL.wait(heard, Duration::from_micros((pause * 1000.0) as u64));
            self.take_pan();
        }
    }

    /// Отдать лишнее, если просят. Сначала то, что страница потом сделает заново сама. Другой программе этого мало — закрываем и страницу,
    /// но только пока работают не с браузером: вернутся — откроется снова.
    fn save_memory(&mut self) {
        let lack = LACK.swap(0, Ordering::AcqRel);
        if (NEED.swap(false, Ordering::AcqRel) || lack != 0)
            && let Some(page) = &mut self.tab.page
        {
            self.cache.pressure();
            page.save_memory();
        }
        // Другой программе ядро даст не всё свободное, а около двух третей: остальное она обязана оставить (`share.hpp` в ядре).
        // Даже если сосед получил всё без просьбы к нам, страница могла остаться без места.
        // В фоне не стоит заново загружать её на последних страницах памяти. Tab::rest бережёт
        // незавершённый ввод и отправку формы, а вернуться к сайту можно по Order::Wake.
        if AWAY.load(Ordering::Acquire)
            && ((lack != 0 && room() < lack.saturating_mul(2))
                || self.tab.page.as_mut().is_some_and(|page| room() < 2 * js::LAST || page.is_short()))
        {
            let on_disk = self.tab.is_snapshot() && self.saved.is_some();
            if let Some(page) = &mut self.tab.page {
                let w = page.world();
                os::info!("HTML check: allowed {}, scroll {}, site JS {}, pictures {}", w.may_record, w.layout.scroll.1 as i32, w.site_scripts, w.pictures.list.len());
            }
            let can_save = self.tab.page.as_mut().is_some_and(|page| page.world().may_record)
                && crate::snapshot::available();
            if self.tab.prepare_reading(lack.saturating_mul(2).max(2 * js::LAST), can_save) {
                if can_save && let Some(mut copy) = crate::snapshot::Copy::save(&mut self.tab) && self.tab.rest() {
                    copy.round = self.tab.round();
                    self.saved = Some(copy);
                    os::info!("HTML parked: page released, {} KB free", room() >> 10);
                } else {
                    os::info!("the page is kept for reading, disk {}, {} KB free", can_save, room() >> 10);
                }
            } else if self.tab.rest() {
                if on_disk && let Some(copy) = &mut self.saved { copy.round = self.tab.round(); }
                os::info!("the page is closed for now, {} KB free", room() >> 10);
            }
        }
    }

    fn wake(&mut self) {
        if self.tab.is_resting() && let Some(copy) = &mut self.saved {
            if copy.restore(&mut self.tab).is_some() { return }
            self.saved = None;
            os::warn!("HTML unavailable, opening the page normally");
        }
        self.tab.wake();
    }

    // ---- Распоряжения ----

    fn go(&mut self, text: &str) {
        if !self.tab.open(text) {
            self.tab.open(&pages::search(text.trim()));
        }
    }
    fn obey(&mut self, order: Order) {
        match order {
            Order::Go(text) => return self.go(&text),
            Order::Translation(code, address) => {
                if let Some(url) = web::url::Url::parse(&address, None) {
                    self.tab.shared.borrow_mut().site_language = Some((url.origin(), code));
                    self.go(&address);
                }
                return;
            }
            Order::Travel(steps) => return self.tab.travel(steps),
            Order::Reload => return self.tab.reload(),
            Order::Stop => return self.tab.stop(),
            Order::Size(view) => {
                self.wake(); // окно новое и пустое
                return self.tab.resize(view);
            }
            Order::Wake => return self.wake(),
            Order::Press { .. } | Order::Key { .. } | Order::Wheel { .. } if self.tab.is_resting() => return self.wake(),
            Order::Save(address) => return self.tab.save(&address),
            Order::Speak(words) => {
                self.tab.excuse = excuse(words);
                self.tab.shared.borrow_mut().language = tongue(&words).into();
                self.words = words;
                return;
            }
            _ => {}
        }
        let shared = self.tab.shared.clone();
        let Some(page) = &mut self.tab.page else { return };
        match order {
            Order::Point { x, y, buttons, bits } => {
                self.mouse = Some((x, y));
                let shape = page.point(x, y, buttons, bits);
                let world = page.world();
                let over = world.live.hover;
                let aim = Aim { at: (x as i32, y as i32), link: world.link_at(over), picture: world.picture_at(over), hint: world.hint_at(over).map(String::from) };
                DESK.lock().aim = aim;
                self.glass.lock().pointer(match shape {
                    Shape::Hand => SCREEN_HAND,
                    Shape::Busy => SCREEN_BUSY,
                    Shape::Arrow | Shape::Text => SCREEN_ARROW,
                });
            }
            Order::Press { down, x, y, button, buttons, bits } => {
                page.press(down, x, y, button, buttons, bits);
            }
            Order::Wheel { x, y, dx, dy, bits } => page.wheel(x, y, dx, dy, bits),
            Order::Leave => {
                self.mouse = None;
                page.leave();
                DESK.lock().aim = Aim::default();
            }
            Order::Key { down, name, code, number, bits, again } => {
                // Буфер обмена у ОС один на всех: перед вставкой берём, что в нём, после копирования — кладём.
                let command = down && bits & 1 != 0;
                if command && code == "KeyV" {
                    shared.borrow_mut().clip = clipboard::text().unwrap_or_default();
                }
                let before = if command { shared.borrow().clip.clone() } else { String::new() };
                page.key(down, &name, &code, number, bits, again);
                if command && matches!(code.as_str(), "KeyC" | "KeyX") && shared.borrow().clip != before {
                    let _ = clipboard::put_text(&shared.borrow().clip);
                }
            }
            Order::Choose(list, index) => page.choose(list, index),
            Order::Paint(at) => {
                let world = page.world();
                world.brush.forget_in([at.x, at.y, at.right(), at.bottom()]);
                world.redraw = true;
            }
            _ => {}
        }
    }

    // ---- Сеть и картинки ----

    fn receive(&mut self) -> Option<(i32,i32)> {
        for done in net::take() {
            match done {
                net::Done::Answer(id, answer) | net::Done::Preview(id, answer) => self.tab.answer(id, answer),
                net::Done::Kept(id) => self.tab.kept(id),
            }
        }
        let round = self.tab.round();
        let mut decoded:Option<(i32,i32)> = None;
        for done in photos::take() {
            if let Some(page) = self.tab.page.as_mut().filter(|_| done.round == round) {
                if let Some(dots) = done.dots.as_ref().filter(|_| done.keep != 0) {
                    photos::keep(done.keep, dots);
                }
                if done.dots.is_some() && let Some(copy) = &mut self.saved { copy.decoded(); }
                // В ленте уже могут лежать строки за нижней или верхней
                // границей окна. Они были подготовлены до прихода картинки.
                // Возвращаем их в очередь подготовки, как при чтении xmem.
                let changed = if done.retry { page.unavailable(done.wish, done.dots) }
                    else {
                        let ready = done.dots.is_some();
                        page.unpacked(done.wish, done.dots);
                        ready
                    };
                if changed && self.glide.key != 0 {
                    if let Some((t,b)) = page.world().stock.band(done.wish.number) {
                        decoded = Some(decoded.map_or((t,b),|(l,h)| (t.min(l),b.max(h))));
                    } else { self.glide.list = None }
                }
            }
        }
        decoded
    }
    /// Отдать сети запросы страницы, а картинки — на распаковку. Ответ `true` — на что-то ответили сами.
    fn send(&mut self) -> bool {
        let mut own = false;
        for one in self.tab.requests() {
            // В читаемой копии никакой сети для подресурсов. Новый переход или F5 — обычный запрос.
            if self.tab.is_snapshot() && !one.page {
                let answer = self.saved.as_mut().map_or_else(Answer::default, |copy| copy.answer(&one));
                self.tab.answer(one.id, answer);
                own = true;
                continue;
            }
            if one.url.scheme == "about" {
                let query = one.url.query.as_deref().unwrap_or("");
                own = true;
                if let Some(command) = pages::command(&one.url.path, query) {
                    self.tab.kept(one.id); // не страница, а дело: прежняя страница остаётся
                    match command {
                        pages::Command::Back => self.tab.travel(-1),
                        pages::Command::Address => DESK.lock().address = true,
                        pages::Command::Go(text) if text.trim().is_empty() => {}
                        pages::Command::Go(text) => self.go(&text),
                    }
                    continue;
                }
                let body = pages::own(&one.url.path, query, &self.words).into_bytes();
                self.tab.answer(one.id, Answer { status: 200, reason: String::new(), headers: Vec::from([("Content-Type".into(), "text/html; charset=utf-8".into())]), body, ..Answer::default() });
                continue;
            }
            net::give(job(one));
        }
        for id in self.tab.dropped() {
            net::drop_job(id);
        }
        for one in core::mem::take(&mut self.tab.downloads) {
            saving::keep(&one.name, &one.body);
        }
        let round = self.tab.round();
        while let Some((wish, file)) = self.tab.page.as_mut().and_then(|page| page.wish()) {
            let target = self.tab.page.as_mut().unwrap().world().stock.target(wish);
            photos::give(round, wish, file, target);
        }
        own
    }

    // ---- Рисование ----

    /// На первом кадре после освобождения JS геометрия может измениться
    /// целиком. До готовности всех изменённых участков окно продолжает
    /// листать прежнюю ленту. Первый DRAW отзывает ключ, поэтому собираем
    /// только изменённые участки и не выдаём ни одного до проверки ввода.
    fn reconcile_reading(&mut self) -> bool {
        self.glide.list = None;
        self.lend_pan();
        if DESK.lock().pan.is_none() { return false }
        let start = os::clock_us();
        self.mark_pan();
        let mut draft = web::paint::Draft::new(&self.tab.page.as_mut().unwrap().world().brush);
        let mut discard = false;
        let mut no_room = false;
        let movement = web::paint::MoveRows { top: crate::glass::STRIP, bottom: 720, copy: &mut |_,_,_| false };
        let page = self.tab.page.as_mut().unwrap();
        page.paint_while(&mut |area, dots| {
            discard = HURRY.load(Ordering::Acquire) || DESK.lock().pan.as_ref().is_some_and(|p| p.moved);
            if discard { return false }
            no_room = room() < (1 << 20) + dots.len()*5 || !draft.push(area,dots);
            !no_room
        }, Some(movement));
        let moved = self.take_pan();
        let w = self.tab.page.as_mut().unwrap().world();
        if moved || discard || no_room {
            // Возвращаем отпечатки настоящего экрана вместе с положением
            // ленты. Так после отмены не теряется в том числе неподвижная шапка.
            draft.cancel(&mut w.brush);
            w.redraw = true;
            os::info!("pan draft cancelled moved={} low={} {}ms",moved,no_room,(os::clock_us()-start)/1000);
            return moved || discard
        }
        self.glide = Default::default();
        let commit = os::clock_us();
        let (pixels,bytes) = draft.commit(|area,dots| self.glass.lock().page(area,dots));
        self.displayed = Some((self.round,w.layout.scroll.1 as i32));
        let end = os::clock_us();
        self.cache.scan = true;
        self.painted = (end,end-start);
        os::info!("pan settled y={} upload={} px {} ms commit={} ms free={} KB draft={} KB",w.layout.scroll.1 as i32,pixels,(end-start)/1000,(end-commit)/1000,room()>>10,bytes>>10);
        true
    }

    /// Нарисовать, что изменилось. `busy` — страница занята: разбирает файлы, исполняет программы. Ответ — через сколько миллисекунд нужен
    /// следующий кадр; `None` — не нужен, пока что-нибудь не случится.
    fn paint(&mut self, busy: bool, direct: bool) -> Option<f64> {
        let start = os::clock_us();
        if self.moving(direct,start) { return Some(12.0) }
        // Пока палец держит бегунок, документ не заменяет видимые строки.
        // Очередь ввода, сеть и пополнение запаса продолжают работать.
        if self.glide.key != 0 && self.tab.page.as_mut().is_some_and(|p| p.world().holds_page()) {
            return Some(16.0)
        }
        let (last, cost) = self.painted;
        // Пока странице есть чем заняться, рисование берёт не больше пятой части времени: иначе оно мешает самой загрузке. Свободна — рисуем
        // сразу, но между кадрами оставляем немного другим программам.
        let pause = if busy { cost * 4 } else { cost.min(100_000) }.max(16_000);
        if !direct && start - last < pause && !(self.glide.in_motion() && self.tab.is_reading()) {
            return Some((pause + last - start) as f64 / 1000.0);
        }
        if self.decoding_until != 0 {
            if start < self.decoding_until && (self.glide.in_motion() || self.glide.retained()) && self.tab.is_reading()
                && self.tab.page.as_mut().is_some_and(|p|p.world().stock.decoding()) {
                return Some(12.0)
            }
            self.decoding_until=0;
        }
        // Что-то движется — страница попросит ещё кадр.
        // requestAnimationFrame и IntersectionObserver тоже выполняют JS.
        // Отзываем у окна ленту только перед первой записью новых пикселей.
        self.lend_pan();
        let again = self.tab.frame().then_some(pause as f64 / 1000.0);
        if self.take_pan() { return Some(0.0) }
        if self.displaced() && !AWAY.load(Ordering::Acquire) { return Some(0.0) }
        // Лента уже на экране. Если документ не менялся, достаточно
        // запросить новые видимые изображения и обновить сам бегунок.
        if let Some(page) = &mut self.tab.page {
            let w = page.world();
            if w.scroll_surface && !w.redraw && (self.glide.in_motion() || w.rail_changed) {
                self.finish_motion();
                return again
            }
        }
        if self.glide.in_motion() {
            if let Some(page) = self.tab.page.as_mut() && !page.scripts_off() {
                let w = page.world();
                // После уведомления о видимости часто уже поставлена задача
                // или запрошен следующий блок. Дать ей такт на старой ленте,
                // не начиная между ними многосекундную сверку большого шага.
                let pending = !w.requests.is_empty() || !w.waiting.is_empty() || !w.tasks.is_empty();
                if w.too_big || pending && self.glide.settling(start) { return Some(12.0) }
            }
            if self.patch_document() { return Some(0.0) }
            if self.tab.is_reading() && room() >= 4 << 20 && self.reconcile_reading() {
                return Some(0.0)
            }
            self.stop_pan()
        }
        if self.patch_document() { return Some(0.0) }
        let current = self.tab.round();
        let page = self.tab.page.as_mut()?;
        if !page.world().redraw {
            return again;
        }
        if !page.is_ready() {
            return Some(20.0);
        }
        let glass = &self.glass;
        // Обычному кадру не нужна опись опережающей отрисовки.
        self.glide.list = None;
        let free = room() >> 10;
        let bottom = glass.lock().page_end();
        let checked = self.glide.key == 0 && page.world().brush.after_pan();
        let mut copied = 0;
        let mut pixels = 0;
        let mut sends = 0;
        let mut sending = 0;
        let mut shift = |from, to, lines| {
            // В тесноте не держим пакет между двумя холстами.
            let collect = room() >= 1 << 20;
            let ok = glass.lock().scroll(from, to, lines, collect);
            if ok { copied = lines }
            ok
        };
        let movement = web::paint::MoveRows { top: crate::glass::STRIP, bottom, copy: &mut shift };
        page.world().brush.tang = glass.lock().can_pan();
        page.paint_moving(&mut |area, dots| {
            pixels += dots.len();
            let sent = os::clock_us();
            glass.lock().page(area, dots);
            sending += os::clock_us() - sent;
            sends += 1;
        }, Some(movement));
        let w = page.world();
        w.scroll_surface = true;
        self.displayed = Some((current,w.layout.scroll.1 as i32));
        if copied > 0 {
            let sent = os::clock_us();
            glass.lock().finish_page();
            sending += os::clock_us() - sent;
        }
        let end = os::clock_us();
        if checked {
            os::info!("pan settled y={} upload={} px {} ms free={} KB",page.world().layout.scroll.1 as i32,pixels,(end-start)/1000,free);
        } else if copied > 0 || direct && pixels > 0 {
            os::info!("scroll y={} copy={} rows upload={} px {} ms ({} blocks, send {} ms) free={} KB", page.world().layout.scroll.1 as i32, copied, pixels, (end - start)/1000, sends, sending/1000, free);
        }
        if pixels > 0 || copied > 0 { self.glide = Default::default() }
        self.cache.scan = true;
        self.painted = (end, end - start);
        let round = self.tab.round();
        if core::mem::replace(&mut self.round, round) != round {
            // Страница сменилась, а мышь стоит на месте: узнать, что под ней теперь.
            if let Some((x, y)) = self.mouse {
                self.obey(Order::Point { x, y, buttons: 0, bits: 0 });
            }
        }
        again
    }

    // ---- Что видно окну ----

    fn tell(&mut self) {
        let mut face = Face {
            address: self.tab.address(),
            title: self.tab.title(),
            loading: self.tab.is_loading(),
            back: self.tab.can_travel(-1),
            forward: self.tab.can_travel(1),
            stopped: self.tab.page.as_ref().is_some_and(|page| page.scripts_off())
                && (!self.tab.is_reading() || !AWAY.load(Ordering::Acquire)),
            reading: self.tab.is_reading(),
            snapshot: self.tab.is_snapshot(),
            languages: self.tab.page.as_mut().and_then(|p| p.world().languages.clone()),
        };
        if face.title.trim().is_empty() {
            face.title.clone_from(&face.address);
        }
        // Название страница может и поменять: сайты-программы делают это при каждом переходе.
        // Но бывает и бегущая строка вместо названия, а каждая запись изнашивает flash, поэтому первых трёх перемен довольно.
        let same = self.noted.0 == face.address;
        if !face.loading && (!same || self.noted.1 != face.title && self.noted.2 < 3) {
            self.noted = (face.address.clone(), face.title.clone(), if same { self.noted.2 + 1 } else { 0 });
            book::visited(&face.address, &face.title);
        }
        let choice = self.tab.page.as_mut().and_then(|page| {
            let world = page.world();
            let list = core::mem::take(&mut world.popup);
            if list == 0 { return None }
            let at = world.screen_rect(list)?;
            let at = Rect::new(at[0] as i32, at[1] as i32, at[2] as i32, at[3] as i32);
            Some(Choice { list, at, options: world.options(list) })
        });
        let mut desk = DESK.lock();
        desk.face = face;
        if choice.is_some() {
            desk.choice = choice;
        }
    }
    fn write_sites(&mut self) {
        let text = disk::sites(&self.tab.shared.borrow(), now());
        let sum = sum(&text);
        if sum != self.sites.0
            && let Err(why) = disk::write("sites", &text)
        {
            os::warn!("cookies are not saved: {:?}", why);
        }
        self.sites = (sum, os::clock_us());
    }
}
fn job(one: Outgoing) -> net::Job {
    let secure = one.url.scheme == "https";
    let home = net::Home { secure, host: one.url.host.clone(), port: one.url.port.unwrap_or(if secure { 443 } else { 80 }) };
    let path = one.url.query.as_ref().map_or_else(|| one.url.path.clone(), |query| format!("{}?{query}", one.url.path));
    net::Job { id: one.id, home, path, method: one.method, headers: one.headers, body: one.body, kind: one.kind, page: one.page, save: one.save, address: one.url.text() }
}
/// Язык человека, как его называют сайтам.
fn tongue(words: &Words) -> &'static str {
    match words.mark() {
        "ru" => "ru-RU",
        "it" => "it-IT",
        _ => "en-US",
    }
}
/// Вместо страницы, которая не открылась, — наша, с объяснением.
fn excuse(words: Words) -> Box<dyn Fn(&Excuse) -> String> {
    Box::new(move |excuse| pages::failure(excuse, &words))
}
/// Число, по которому видно, что текст другой.
fn sum(text: &str) -> u32 {
    text.bytes().fold(0x811C_9DC5, |sum, byte| (sum ^ u32::from(byte)).wrapping_mul(0x0100_0193))
}
