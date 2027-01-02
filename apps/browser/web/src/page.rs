//! Жизнь страницы: текст превращается в дерево, скрипты исполняются по очереди, таймеры и ответы сети дожидаются своего часа.
//!
//! Страница ничего не делает сама: программа зовёт `step`, и каждый раз исполняется одно дело. Между делами программа успевает
//! показать картинку и принять нажатия, поэтому даже тяжёлая страница не мешает её закрыть.
use crate::{
    names::n,
    bind::{self, window},
    charset::{Charset, Decoder, decode},
    css::sheet::View,
    dom::Id,
    html::Stop,
    net::{Answer, Next, Purpose, Request},
    tab::Outgoing,
    paint::{image::Wish, ink::Dots},
    pictures::File,
    shared::Shared,
    tab::Entry,
    url::Url,
    world::{Order, Retry, ScrollTarget, System, Task, World},
};
use alloc::{boxed::Box, format, rc::Rc, string::String, sync::Arc, vec::Vec};
use core::cell::RefCell;
use js::{Vm, value::*};

pub struct Page {
    // Движок раньше состояния: он исчезает первым и ещё может в него заглянуть.
    vm: Box<Vm>,
    world: Box<World>,
    decoder: Decoder,
    /// Начало страницы, пока её кодировка не ясна.
    head: Vec<u8>,
    known: bool,
    /// Сколько памяти и какая доля стека процессора отданы скриптам.
    memory: usize,
    stack: usize,
    /// События о готовности уже разосланы.
    content_ready: bool,
    loaded: bool,
    trimmed_for_pictures: bool,
}
/// Что нужно странице, чтобы открыться.
pub struct Start {
    pub url: Url,
    pub referrer: String,
    pub view: View,
    /// Сколько памяти можно занять данным скриптов и сколько стека процессора им дать.
    pub memory: usize,
    pub stack: usize,
    /// Сколько мест в истории до этой страницы и после неё.
    pub around: (u32, u32),
    /// Что страница записала для себя в прошлый раз (JSON) и где она была прокручена.
    pub state: String,
    pub scroll: (f32, f32),
}
impl Page {
    pub fn new(shared: Rc<RefCell<Shared>>, system: System, start: Start) -> Box<Page> {
        let mut world = World::new(start.url, shared, system, start.view);
        world.referrer = start.referrer;
        let mut page = Box::new(Page {
            vm: new_engine(&mut world, start.memory, start.stack),
            world,
            decoder: Decoder::default(),
            head: Vec::new(),
            known: false,
            memory: start.memory,
            stack: start.stack,
            content_ready: false,
            loaded: false,
            trimmed_for_pictures: false,
        });
        page.enter(bind::setup);
        page.world.around = start.around;
        if start.scroll != (0.0, 0.0) {
            // Ограничиваем и ожидание сайта с бесконечными запросами. Обычная загрузка закончится раньше.
            page.world.want_scroll = Some(ScrollTarget { position: start.scroll, until: page.world.now() + 120_000.0, document: true, quiet_since: None });
        }
        if !start.state.is_empty() {
            page.enter(|vm| {
                let text = vm.text(&start.state);
                if let Ok(state) = js::std::json::parse_text(vm, text) {
                    bind::world(vm).visits[0].state = state;
                }
            });
        }
        page
    }
    pub fn title(&mut self) -> String {
        self.world.dom.title(crate::dom::DOCUMENT)
    }
    /// Места, которые страница занимает в истории.
    pub fn places(&mut self) -> Vec<Entry> {
        self.enter(|vm| {
            let world = bind::world(vm);
            world.visits[world.visit].scroll = world.saved_scroll();
            let mut list = Vec::with_capacity(world.visits.len());
            for at in 0..world.visits.len() {
                let (url, state, scroll) = (world.visits[at].url.clone(), world.visits[at].state, world.visits[at].scroll);
                let state = if state.is_nullish() { String::new() } else { js::std::json::write(vm, state).and_then(|text| vm.string_of(text)).unwrap_or_default() };
                list.push(Entry { url, title: world.dom.title(crate::dom::DOCUMENT), state, scroll });
            }
            vm.temps.clear();
            list
        })
    }
    /// Со страницы уходят: последнее, что она узнаёт.
    pub fn bye(&mut self) {
        self.enter(|vm| {
            fire(vm, 0, "pagehide");
            after(vm);
        });
    }
    /// Состояние до выгрузки VM. После неё свободная память уже другая.
    pub fn pressure(&self) -> (&'static str, usize, usize, usize, usize, usize) {
        let why = if self.world.too_big { "layout" }
            else if self.vm.heap.live > self.vm.heap.limit { "heap limit" }
            else if self.vm.over { "VM" } else { "memory" };
        (why, self.vm.heap.used(), self.vm.heap.held(), self.world.dom.nodes.len(),
            self.world.laid, self.world.layout.boxes.len())
    }
    pub fn memory_stats(&self) -> ((usize,usize,u32),usize,u32,(usize,usize,usize)) {
        (self.vm.heap.arena_stats(), self.vm.code_bytes, self.vm.heap.collections, self.world.stock.pool.stats())
    }
    pub fn world(&mut self) -> &mut World {
        &mut self.world
    }
    /// Человек здесь что-то пишет, и отправить ещё не успел: такую страницу закрывать нельзя.
    pub fn is_filling(&mut self) -> bool {
        self.enter(|vm| {
            let run = bind::world(vm).calls.filling;
            vm.call(run, Value::UNDEF, &[]).is_ok_and(|answer| answer == Value::TRUE)
        })
    }
    /// Исполнить что-то движком. Всё, что держит значения JavaScript, лежит на стеке ниже этого места: так их находит уборка мусора.
    #[inline(never)]
    pub fn enter<T>(&mut self, run: impl FnOnce(&mut Vm) -> T) -> T {
        let mark = 0usize;
        self.vm.set_stack(core::hint::black_box(&mark) as *const usize as usize, self.stack);
        inside(&mut self.vm, run)
    }

    // ───────── Текст страницы ─────────

    /// Ответ сервера: по заголовку `Content-Type` бывает ясна кодировка.
    pub fn begin(&mut self, kind: &str) {
        if let Some(charset) = Charset::from_type(kind) {
            self.decoder.charset = charset;
            self.known = true;
        }
    }
    pub fn feed(&mut self, bytes: &[u8]) {
        if !self.known {
            // Кодировку страница называет в начале: ждём, пока начала хватит.
            self.head.extend_from_slice(bytes);
            if self.head.len() < 1024 {
                return;
            }
            self.guess();
            return;
        }
        let text = self.decoder.take(bytes, false);
        self.give(&text);
    }
    fn guess(&mut self) {
        self.known = true;
        let head = core::mem::take(&mut self.head);
        self.decoder.charset = Charset::sniff(&head).unwrap_or_default();
        let text = self.decoder.take(&head, false);
        self.give(&text);
    }
    fn give(&mut self, text: &str) {
        if let Some(parser) = &mut self.world.parser {
            parser.feed(text);
        }
    }
    /// Страница пришла целиком.
    pub fn close(&mut self) {
        if !self.known {
            self.guess();
        }
        let text = self.decoder.take(&[], true);
        self.give(&text);
        if let Some(parser) = &mut self.world.parser {
            parser.close();
        }
    }

    // ───────── Сеть ─────────

    /// Запросы, которые пора отправить. Ответ на каждый страница ждёт в `answer`.
    ///
    /// Просим понемногу: файл, до которого не дойдёт очередь, только занимал бы память. Картинки — после стилей и программ.
    pub fn requests(&mut self) -> Vec<Outgoing> {
        let world = &mut *self.world;
        let ready: usize = world.tasks.iter().map(|task| if let Task::Answer(_, answer, _) = task { answer.body.len() } else { 0 }).sum();
        let count = if ready > CROWD { 0 } else { ON_THE_WAY.saturating_sub(world.waiting.len()) };
        if count < world.requests.len() {
            js::order::sort_by_key(&mut world.requests, |one| matches!(one.purpose, Purpose::Picture(_)));
        }
        let rest = world.requests.split_off(count.min(world.requests.len()));
        core::mem::replace(&mut world.requests, rest)
            .into_iter()
            .map(|mut request| {
                let body = core::mem::take(&mut request.body);
                let send = Outgoing { id: request.id, url: request.url.clone(), method: request.method.clone(), headers: request.headers.clone(), body: body.clone(), kind: request.purpose.kind(), page: false, save: false };
                // Тело понадобится ещё раз, если сервер назовёт другой адрес.
                request.body = body;
                world.waiting.insert(request.id, request);
                send
            })
            .collect()
    }
    /// Номера запросов, ответы на которые больше не нужны.
    pub fn dropped(&mut self) -> Vec<u32> {
        let list = core::mem::take(&mut self.world.dropped);
        list.iter().for_each(|id| {
            self.world.waiting.remove(id);
        });
        list
    }
    pub fn answer(&mut self, id: u32, answer: Answer) {
        let Some(mut request) = self.world.waiting.remove(&id) else { return };
        // Не повторяем запросы программ и слишком большие файлы. Небольшая обложка могла
        // не поместиться лишь на время открытия соединения или распаковки другой картинки.
        if answer.status == 0 && answer.no_memory && matches!(request.purpose, Purpose::Picture(_))
            && request.method == "GET" && request.picture_retries < 2
        {
            self.save_memory();
            let due = self.world.now() + if request.picture_retries == 0 { 750.0 } else { 3000.0 };
            request.picture_retries += 1;
            self.world.tasks.push_back(Task::Answer(request, answer, Some(Retry { due, until: due })));
            return;
        }
        let world = &mut *self.world;
        let now = (world.system.now)();
        let next = world.shared.borrow_mut().check(&mut request, &answer, now);
        match next {
            Next::Give => world.tasks.push_back(Task::Answer(request, answer, None)),
            Next::Fail => {
                let text = format!("Failed to load {}", request.url.text());
                world.say("error", text);
                world.tasks.push_back(Task::Answer(request, Answer::default(), None));
            }
            Next::Again => {
                world.shared.borrow().prepare(&mut request, Some(&world.url), now);
                world.requests.push(request);
            }
        }
    }

    // ───────── Картинка на экране ─────────

    /// Нарисовать то, что изменилось с прошлого раза: `out` получает место на экране и готовые точки.
    /// Пора ли показывать страницу. Только что открытая ещё пуста, а без стилей она выглядит не так, как задумано: до первого раза ждём начала
    /// содержимого и всех стилей, и на экране остаётся прежняя. Но не вечно: стиль может и не прийти.
    pub fn is_ready(&mut self) -> bool {
        if self.world.snapshot && !self.loaded { return false }
        const LONGEST: f64 = 5000.0;
        let world = &mut self.world;
        if !world.shown {
            let body = world.dom.body();
            let begun = world.parser.is_none() || body != 0 && world.dom[body].first != 0;
            world.shown = begun && !world.sheets_wait() && !world.sheets_changed || world.now() > LONGEST;
        }
        world.shown
    }
    pub fn paint(&mut self, out: &mut dyn FnMut(crate::paint::ink::Area, &[u16])) {
        self.paint_moving(out, None);
    }
    pub fn paint_moving(&mut self, out: &mut dyn FnMut(crate::paint::ink::Area, &[u16]), movement: Option<crate::paint::MoveRows>) {
        self.paint_while(&mut |area,dots| { out(area,dots); true }, movement);
    }
    pub fn paint_while(&mut self, out: &mut dyn FnMut(crate::paint::ink::Area, &[u16]) -> bool, movement: Option<crate::paint::MoveRows>) {
        if self.world.snapshot && self.loaded && self.world.sent.is_empty() && !self.world.pictures_wait() {
            self.world.layout.reading = true;
        }
        self.world.paint_while(out, movement);
    }
    /// Картинка, которую пора распаковать, и её файл. Ответ страница ждёт в `unpacked`.
    pub fn wish(&mut self) -> Option<(Wish, File)> {
        let w = &mut self.world;
        // Рисование между step() и wish() сбрасывает очередь предыдущего кадра.
        // Явную просьбу decode() вне окна оно не повторит.
        if !w.decoding.is_empty() { w.settle_images() }
        if !w.stock.is_waiting() { return None }
        let tight = (w.system.room)() < js::TIGHT;
        let busy = tight && !w.scripts_off
            && (w.parser.is_some() || !w.sent.is_empty() || !w.tasks.is_empty() || !w.requests.is_empty() || w.pictures_wait());
        let now = if busy { w.now() } else { 0.0 };
        let wish = w.stock.next_picture(tight, busy, now)?;
        if tight && !w.scripts_off && !self.trimmed_for_pictures {
            // Один раз за документ и до запуска декодера. Иначе при каждой перерисовке
            // заново переводятся только что вызванные функции.
            self.trimmed_for_pictures = true;
            self.enter(|vm| vm.trim_for_pictures());
        }
        self.world.pictures.get(wish.number).map(|picture| (wish, picture.file.clone()))
    }
    pub fn unpacked(&mut self, wish: Wish, dots: Option<Arc<Dots>>) {
        if dots.is_none()
            && let Some(p) = self.world.pictures.list.get_mut(wish.number.wrapping_sub(1) as usize)
        {
            // Постоянный отказ декодера, в том числе у повреждённой копии на карте.
            // Размер для раскладки сохраняем, на месте картинки показываем alt.
            p.state = crate::pictures::State::Broken;
        }
        self.world.stock.put(wish, dots);
        self.world.redraw = true;
    }
    /// Временный отказ или распаковка меньшего размера из-за нехватки памяти.
    /// Файл остаётся пригодным. Новый запрос к сайту не нужен.
    pub fn unavailable(&mut self, wish: Wish, dots: Option<Arc<Dots>>) -> bool {
        let now = self.world.now();
        // Пустой ответ только планирует повтор. На экране ничего не изменилось.
        let changed = self.world.stock.unavailable(wish, dots, now);
        self.world.redraw |= changed;
        changed
    }

    // ───────── Очередь дел ─────────

    /// Исполнить одно дело. Ответ — через сколько миллисекунд звать снова; `None` — делать нечего, пока что-нибудь не случится.
    pub fn step(&mut self) -> Option<f64> {
        // Отказ мог случиться в обработчике кадра или ввода. Прежде
        // следующего задания Tab должен освободить исчерпанную VM.
        if self.world.too_big || self.vm.over { return Some(0.0) }
        self.world.settle_images();
        if self.world.stock.retry_at().is_some() {
            let now = self.world.now();
            self.world.stock.retry_due(now);
        }
        let done = self.enter(|vm| {
            let done = one_task(vm);
            vm.rest();
            done
        });
        if done {
            return Some(0.0);
        }
        let pending = self.world.tasks.len();
        self.finish_loading();
        if self.world.tasks.len() != pending {
            return Some(0.0);
        }
        let now = self.world.now();
        if self.world.next_due().is_some_and(|due| due <= now) {
            self.tend(); // здесь, а не при рисовании: рисуют реже, и до тех пор страница считалась бы занятой
        }
        self.world.tasks.iter().map(due).chain(self.world.next_due()).chain(self.world.stock.retry_at()).reduce(f64::min).map(|time| (time - now).max(0.0))
    }
    /// Кому-то рядом со страницей — файлу из сети, картинке — не хватило памяти: отдать всё, без чего страница обойдётся.
    pub fn save_memory(&mut self) {
        let _ = self.enter(|vm| vm.save_memory());
    }
    /// Памяти почти не осталось, и уборка не помогла. Дальше страница погубила бы всю программу.
    pub fn is_short(&mut self) -> bool {
        if self.world.too_big || self.vm.over {
            return true;
        }
        if (self.world.system.room)() >= js::LAST && self.vm.heap.live <= self.vm.heap.limit {
            return false;
        }
        self.enter(|vm| {
            let _ = vm.collect();
            vm.over
        })
    }
    /// Программам страницы не хватило памяти. Обычно виноваты реклама и счётчики, а сам текст уже пришёл, и терять его незачем:
    /// выбросить движок со всем, что он нажил, и показывать страницу дальше так, будто скрипты выключены. `false` — это уже сделано.
    pub fn stop_scripts(&mut self) -> bool {
        if !self.release_scripts() {
            return false;
        }
        self.world.dom.open_noscripts();
        true
    }
    /// В фоне оставляем уже построенную страницу. Вставлять вместо неё содержимое noscript
    /// нельзя: это поменяет высоту документа и сдвинет прочитанное место.
    pub(crate) fn release_scripts(&mut self) -> bool {
        if self.world.scripts_off {
            return false;
        }
        self.world.forget_scripts();
        // Прежний движок должен вернуть память раньше, чем её попросит новый.
        // SAFETY: место тут же занимает новый движок, а между двумя строками к старому никто не обращается.
        unsafe {
            core::ptr::drop_in_place(&mut self.vm);
            core::ptr::write(&mut self.vm, new_engine(&mut self.world, self.memory, self.stack));
        }
        self.enter(bind::setup);
        true
    }
    /// Копируем внешние стили из той же версии, с которой посчитана раскладка.
    pub fn each_style(&mut self, mut save: impl FnMut(&str, &[u8]) -> Option<()>) -> Option<()> {
        for slot in self.world.slots.values() {
            if !slot.url.is_empty() && let Some(sheet) = &slot.sheet {
                save(&slot.url, sheet.text(&mut self.vm.shelf).as_bytes())?;
            }
            for (url, style) in &slot.imports {
                if let Some(sheet) = style {
                    save(url, sheet.text(&mut self.vm.shelf).as_bytes())?;
                }
            }
        }
        Some(())
    }
    pub fn scripts_off(&self) -> bool {
        self.world.scripts_off
    }
    /// Показать на странице нечего: без своих программ она пуста.
    pub fn is_empty(&self) -> bool {
        let dom = &self.world.dom;
        let texts = dom.below(dom.body()).filter(|id| dom[*id].kind == crate::dom::Kind::Text && !matches!(dom[dom[*id].parent].tag, n::script | n::style | n::noscript | n::textarea));
        let mut letters = 0;
        for id in texts {
            letters += dom[id].text.chars().filter(|one| !one.is_whitespace()).count();
            if letters >= 100 {
                return false;
            }
        }
        true
    }
    /// Разослать `DOMContentLoaded` и `load`, когда для них всё готово.
    fn finish_loading(&mut self) {
        let world = &mut *self.world;
        if world.parser.is_some() || self.loaded {
            return;
        }
        if !self.content_ready && !world.scripts.iter().any(|script| script.order == Order::After) {
            self.content_ready = true;
            world.tasks.push_back(Task::Fire(crate::dom::DOCUMENT, "DOMContentLoaded"));
            return;
        }
        if self.content_ready && world.scripts.is_empty() && !world.sheets_wait() && !world.sheets_changed && !world.pictures_wait() {
            self.loaded = true;
            world.ready = "complete";
            world.tasks.push_back(Task::Fire(crate::dom::DOCUMENT, "readystatechange"));
            world.tasks.push_back(Task::Fire(0, "load"));
            world.tasks.push_back(Task::Fire(0, "pageshow"));
        }
    }
    pub fn is_loaded(&self) -> bool {
        self.loaded
    }
    /// Подготовить кадр: движение программ, наблюдатели, стили, раскладка. Ответ — нужен ли скоро ещё один.
    pub fn frame(&mut self) -> bool {
        // У снимка весь HTML уже прочитан, а подресурсы только локальные.
        // Кадр посреди разбора ещё не знает целевой высоты. Он бы распаковал
        // верхние обложки, а после прокрутки — ещё раз уже нужный ряд.
        // Парсер и опрос файлов идут в step(), load не зависит от распаковки.
        if self.world.snapshot && !self.loaded { return false }
        self.tend();
        self.enter(|vm| {
            let world = bind::world(vm);
            let frames = core::mem::take(&mut world.frames);
            if !frames.is_empty() {
                let mark = vm.temps.len();
                vm.temps.extend(frames.iter().map(|frame| frame.1));
                let now = vm.number(js::float::floor(world.now() * 10.0) / 10.0);
                for (_, run) in frames {
                    if let Err(thrown) = vm.call(run, Value::UNDEF, &[now]) {
                        window::report(vm, thrown);
                    }
                    window::rest(vm);
                }
                vm.temps.truncate(mark);
            }
            world.fresh();
            world.wake_pictures();
            if core::mem::take(&mut world.look) {
                let run = world.calls.look;
                let again = window::call(vm, run, &[]);
                world.look |= vm.truth(again);
                after(vm);
                world.fresh();
            }
            !world.frames.is_empty() || world.look
        })
    }
}
/// Сколько байтов уже пришедших файлов может ждать своей очереди и сколько запросов — быть в пути.
const CROWD: usize = 512 << 10;
const ON_THE_WAY: usize = 16;
fn new_engine(world: &mut World, memory: usize, stack: usize) -> Box<Vm> {
    let system = world.system;
    let mut vm = Vm::new(memory, stack);
    vm.host = world as *mut World as *mut core::ffi::c_void;
    vm.hooks.now = system.now;
    vm.shelf.kept = Some(system.kept);
    vm.hooks.zone = system.zone;
    vm.hooks.room = system.room;
    js::set_room(system.room);
    vm.hooks.poll = |vm| {
        let world = bind::world(vm);
        if world.too_big { return false }
        if (world.system.wanted)() {
            world.save_memory();
            vm.heap.full = true; // мусор уберут на ближайшей проверке
        }
        (bind::world(vm).system.poll)()
    };
    vm.hooks.rejection = |vm, promise, lost| {
        let list = &mut bind::world(vm).lost;
        if lost { list.push(promise) } else { list.retain(|one| *one != promise) }
    };
    vm.language = String::from(world.shared.borrow().language_for(&world.url));
    let mut seed = [0; 8];
    (system.random)(&mut seed);
    vm.seed = u64::from_le_bytes(seed) | 1;
    vm
}
#[inline(never)]
fn inside<T>(vm: &mut Vm, run: impl FnOnce(&mut Vm) -> T) -> T {
    run(vm)
}
/// После каждого дела: обещания, потом жалобы на отказы, которых никто не ждал.
pub(crate) fn after(vm: &mut Vm) {
    window::rest(vm);
    let world = bind::world(vm);
    while let Some(promise) = world.lost.pop() {
        vm.temps.push(promise);
        let (run, reason) = (world.calls.rejection, Value(data(promise.0, 1)));
        window::call(vm, run, &[promise, reason]);
        window::rest(vm);
        vm.temps.clear();
    }
    vm.temps.clear();
}
fn one_task(vm: &mut Vm) -> bool {
    let done = pick(vm);
    if done {
        after(vm);
    }
    done
}
fn due(task: &Task) -> f64 {
    match task {
        Task::Answer(_, _, Some(retry)) => retry.due,
        _ => 0.0,
    }
}
fn pick(vm: &mut Vm) -> bool {
    let world = bind::world(vm);
    if world.sheets_changed {
        world.gather_sheets();
    }
    // Отложенный ответ не должен задержать таймер или другое дело, которое как раз освободит память.
    let now = world.now();
    if let Some(at) = world.tasks.iter().position(|task| due(task) <= now) {
        let task = world.tasks.remove(at).unwrap();
        run_task(vm, task);
        return true;
    }
    // Скрипты, которым пора: «ждать» — первый по порядку, остальные — кто готов.
    let parsing = world.parser.is_some();
    let wait = world.sheets_wait();
    let mut blocked = false;
    let (mut seen_after, mut seen_queue) = (false, false);
    let mut chosen = None;
    for (at, script) in world.scripts.iter().enumerate() {
        let ready = script.text.is_some() || script.failed || script.gathered;
        let turn = match script.order {
            Order::Now => {
                blocked = true;
                !wait
            }
            Order::After => !parsing && !core::mem::replace(&mut seen_after, true) && !wait,
            Order::Queue => !core::mem::replace(&mut seen_queue, true),
            Order::Any => true,
        };
        if ready && turn && chosen.is_none() {
            chosen = Some(at);
        }
    }
    if let Some(at) = chosen {
        let mut script = world.scripts.remove(at);
        let by_parser = script.order == Order::Now;
        let node = bind::wrap(vm, script.node);
        vm.temps.push(node);
        world.reading = by_parser;
        let text = script.text.and_then(|text| text.whole(world.system.kept));
        if let Some(text) = text {
            // Сам файл уже поместился, но разборщику ещё нужно дерево. Убираем лишнее до разбора, пока в дереве
            // нет значений JavaScript, о которых сборщик мусора не знает.
            if text.len() > 16 << 10 && (world.system.room)() < 2 * js::LAST && vm.save_memory().is_err() {
                world.reading = false;
                return true;
            }
            window::run_script(vm, script.node, text, script.kept, &script.url);
            window::rest(vm);
        } else if let Some(root) = script.module {
            world.site_scripts += 1;
            script.failed = !crate::modules::run(vm, root);
            window::rest(vm);
        }
        put_written(world);
        world.reading = false;
        fire(vm, script.node, if script.failed { "error" } else { "load" });
        return true;
    }
    if crate::modules::wish(vm) {
        return true;
    }
    if !blocked && let Some(parser) = &mut world.parser {
        match parser.run(&mut world.dom) {
            Stop::Script(id) => {
                settle(vm);
                world.reading = true;
                if let Err(thrown) = window::start_script(vm, id, true) {
                    window::report(vm, thrown);
                }
                window::rest(vm);
                put_written(world);
                world.reading = false;
                return true;
            }
            Stop::Rest => {
                settle(vm);
                return true;
            }
            Stop::More => {
                let changed = !world.dom.arrived.is_empty();
                settle(vm);
                if changed {
                    return true;
                }
            }
            Stop::End => {
                world.parser = None;
                if world.scripts_off {
                    world.dom.open_noscripts();
                }
                settle(vm);
                world.ready = "interactive";
                fire(vm, crate::dom::DOCUMENT, "readystatechange");
                return true;
            }
        }
    }
    run_timer(vm)
}
/// То, что скрипт написал через `document.write`, встаёт сразу после него.
fn put_written(world: &mut World) {
    let text = core::mem::take(&mut world.written);
    if !text.is_empty() && let Some(parser) = &mut world.parser {
        parser.write(&text);
    }
}
fn settle(vm: &mut Vm) {
    if let Err(thrown) = bind::node::settle(vm) {
        window::report(vm, thrown);
    }
}
fn run_timer(vm: &mut Vm) -> bool {
    let world = bind::world(vm);
    let now = world.now();
    let next = world.timers.iter().enumerate().filter(|one| one.1.due <= now).min_by(|a, b| a.1.due.total_cmp(&b.1.due).then(a.1.id.cmp(&b.1.id)));
    let Some((at, _)) = next else { return false };
    let timer = &mut world.timers[at];
    let (run, args) = (timer.run, timer.args.clone());
    if timer.every >= 0.0 {
        timer.due = now + timer.every;
    } else {
        world.timers.remove(at);
    }
    let mark = vm.temps.len();
    vm.temps.push(run);
    vm.temps.extend(&args);
    if let Err(thrown) = vm.call(run, vm.global, &args) {
        window::report(vm, thrown);
    }
    vm.temps.truncate(mark);
    true
}
/// Событие, которое не всплывает и не отменяется; узел 0 — окно.
fn fire(vm: &mut Vm, id: Id, name: &str) {
    let node = bind::wrap(vm, id);
    let (run, name, bubbles) = (bind::world(vm).calls.fire, vm.name(name), Value::bool(name == "DOMContentLoaded"));
    window::call(vm, run, &[node, name, bubbles, Value::FALSE]);
}
fn run_task(vm: &mut Vm, task: Task) {
    let world = bind::world(vm);
    match task {
        Task::Call(run) => {
            if let Err(thrown) = vm.call(run, Value::UNDEF, &[]) {
                window::report(vm, thrown);
            }
        }
        Task::Fire(id, name) => fire(vm, id, name),
        Task::Moved { old, fresh, state, back } => {
            let (old, fresh) = (vm.text(&old), vm.text(&fresh));
            let run = world.calls.moved;
            window::call(vm, run, &[old, fresh, state, Value::bool(back)]);
        }
        Task::Answer(request, mut answer, retry) => {
            let Some(at) = world.sent.iter().position(|id| *id == request.id) else { return };
            if retry.is_some() && matches!(request.purpose, Purpose::Picture(_)) {
                // Тот же номер нужен для отмены. Новый запрос в sent добавлять не надо.
                world.requests.push(request);
                return;
            }
            if let Purpose::Program(run) = request.purpose {
                // У сети и JavaScript разные пределы. Ответ у нас уже есть, но отдать его странице надо в ArrayBuffer.
                // Пока задача вне очереди, сохранить её функцию на время сборки мусора.
                vm.temps.push(run);
                let fits = vm.make_room(answer.body.len() + 8);
                vm.temps.pop();
                if !fits {
                    let now = world.now();
                    let until = retry.map_or(now + 15_000.0, |retry| retry.until);
                    if now < until {
                        let due = (now + 500.0).min(until);
                        world.tasks.push_back(Task::Answer(request, answer, Some(Retry { due, until })));
                        return;
                    }
                    world.say("error", format!("No memory for a response of {} bytes", answer.body.len()));
                    answer = Answer::default();
                }
            }
            // Таблица стилей займёт примерно вдвое больше своего текста, остальное — сколько есть.
            let size = answer.body.len() + answer.away;
            let need = if matches!(request.purpose, Purpose::Sheet(_) | Purpose::Import(..)) { size * 2 } else { answer.away } + js::LAST;
            let room = world.system.room;
            if size > 16 << 10 && room() < need {
                let _ = vm.save_memory();
                if room() < need {
                    if !world.scripts_off {
                        // Программы страницы заняли всё. Их остановят, и ответ придёт сюда ещё раз.
                        world.too_big = true;
                        world.tasks.push_front(Task::Answer(request, answer, None));
                        return;
                    }
                    answer = Answer { status: 0, ..Answer::default() };
                }
            }
            if answer.away != 0 {
                answer.body = alloc::vec![0; answer.away];
                if !(world.system.kept)(answer.kept, 0, &mut answer.body) {
                    answer = Answer::default();
                }
                answer.away = 0;
            }
            world.sent.swap_remove(at);
            take_answer(vm, request, answer);
        }
    }
}
/// Текст ответа и номер, под которым точно такой же лежит на диске: если буквы пришлось переводить, такого там нет.
fn text_of(answer: Answer, charset: Option<Charset>) -> (Vec<u8>, u64) {
    match charset {
        None | Some(Charset::Utf8) if core::str::from_utf8(&answer.body).is_ok() => (answer.body, answer.kept),
        charset => (decode(&answer.body, charset.unwrap_or_default()).into_owned().into_bytes(), 0),
    }
}
fn take_answer(vm: &mut Vm, request: Request, answer: Answer) {
    let world = bind::world(vm);
    let good = (200..300).contains(&answer.status);
    let charset = answer.header("content-type").and_then(Charset::from_type);
    // В копию попадают только готовые стили и рисунки. Промежуточный редирект,
    // неудачный запрос, скрипт или ответ счётчика в набор ресурсов не входят.
    let restricted = world.may_record && good && (answer.private() || request.header("authorization").is_some());
    match request.purpose {
        Purpose::Script(id) => {
            if !good {
                world.say("error", format!("Failed to load script {}: {}", request.url.text(), answer.status));
            }
            let Some(script) = world.scripts.iter_mut().find(|script| script.node == id && script.module.is_none() && script.text.is_none() && !script.failed) else { return };
            script.failed = !good;
            script.url = request.url.text();
            if good {
                let (text, kept) = text_of(answer, charset);
                script.kept = kept;
                script.text = Some(js::packed::Store::Whole(text));
            }
        }
        Purpose::Module(number) => crate::modules::arrived(vm, number, &request.url, answer),
        Purpose::Sheet(id) => {
            let kind = answer.header("content-type").unwrap_or("text/css");
            let good = good && (kind.contains("css") || world.dom.quirks);
            if good && restricted { world.may_record = false }
            let (text, kept) = text_of(answer, charset);
            world.sheet_arrived(id, None, &request.url.text(), good.then(|| (String::from_utf8(text).unwrap_or_default(), kept)));
            fire(vm, id, if good { "load" } else { "error" });
        }
        Purpose::Import(id, at) => {
            if restricted { world.may_record = false }
            let (text, kept) = text_of(answer, charset);
            // Не пришла — считаем пустой, иначе её ждали бы вечно.
            let text = if good { (String::from_utf8(text).unwrap_or_default(), kept) } else { (String::new(), 0) };
            world.sheet_arrived(id, Some(at), &request.url.text(), Some(text));
        }
        Purpose::Page => {}
        Purpose::Picture(number) => {
            world.picture_arrived(number, good.then_some(answer.body), answer.kept);
            if restricted && world.pictures.get(number).is_some_and(|p| p.state == crate::pictures::State::Ready) {
                world.may_record = false;
            }
        }
        Purpose::Program(run) => {
            let mark = vm.temps.len();
            vm.temps.push(run);
            let mut answer = answer;
            let buffer = window::new_bytes(vm, &core::mem::take(&mut answer.body)).unwrap_or_else(|_| {
                // Отдать «200» с пустым телом — обмануть программу: она решит, что список пуст. Пусть знает, что ответа нет.
                bind::world(vm).say("error", format!("No memory for the answer of {}", request.url.text()));
                answer = Answer::default();
                Value::NULL
            });
            let mut headers = String::new();
            for (name, value) in &answer.headers {
                // Печенье программам не показывают.
                if !name.eq_ignore_ascii_case("set-cookie") {
                    headers.push_str(&format!("{}: {}\r\n", name.to_ascii_lowercase(), value.trim()));
                }
            }
            vm.temps.push(buffer);
            let (reason, url, headers) = (vm.text(&answer.reason), vm.text(&request.url.text()), vm.text(&headers));
            window::call(vm, run, &[Value::int(answer.status as i32), reason, url, headers, buffer]);
            vm.temps.truncate(mark);
        }
        Purpose::Ask(inner) => {
            let allows = |header: &str, want: &str| answer.header(header).is_some_and(|list| list.split(',').any(|one| one.trim() == "*" || one.trim().eq_ignore_ascii_case(want)));
            let method = matches!(inner.method.as_str(), "GET" | "HEAD" | "POST") || allows("access-control-allow-methods", &inner.method);
            let headers = inner.headers.iter().all(|(name, _)| matches!(name.to_ascii_lowercase().as_str(), "accept" | "accept-language" | "content-language" | "content-type") || allows("access-control-allow-headers", name));
            let inner = *inner;
            if good && method && headers {
                world.send(inner);
            } else {
                world.say("error", format!("{} does not allow this request", inner.url.origin()));
                take_answer(vm, inner, Answer::default());
            }
        }
    }
}
