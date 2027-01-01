//! Состояние открытой страницы — всё, кроме самого движка JavaScript.
use crate::{
    css::{
        select::{Live, Selector},
        sheet::{Reader, Sheet, View, media},
        style::{Style, Styles},
    },
    dom::{DOCUMENT, Dom, Id, flag},
    html::Parser,
    layout::Layout,
    names::{Name, n},
    net::{Answer, Purpose, Request},
    pictures::Pictures,
    shared::{Shared, Store},
    url::Url,
};
use alloc::{
    boxed::Box,
    collections::{BTreeMap, BTreeSet, VecDeque},
    rc::{Rc, Weak},
    sync::Arc,
    string::String,
    vec::Vec,
};
use core::cell::RefCell;
use js::{packed::{self, Packed}, value::Value};

/// Прототипы объектов браузера, которые не узлы.
pub struct Protos {
    pub node_list: Value,
    pub collection: Value,
    pub attrs: Value,
    pub classes: Value,
    pub attr: Value,
    pub storage: Value,
    pub style: Value,
}
macro_rules! calls {
    ($($name:ident)*) => {
        /// Функции из prelude.js, которые зовёт сам браузер.
        pub struct Calls { $(pub $name: Value,)* }
        pub const CALLS: &[&str] = &[$(stringify!($name),)*];
        impl Calls {
            pub fn new() -> Calls { Calls { $($name: Value::UNDEF,)* } }
            pub fn each(&mut self, run: &mut dyn FnMut(&str, &mut Value)) { $(run(stringify!($name), &mut self.$name);)* }
        }
    };
}
calls! { error rect records attribute arrive leave moved mouse wheel key choose report fire rejection look resize focus filling }

pub struct Timer {
    pub id: u32,
    pub due: f64,
    /// Через сколько повторить; отрицательное — не повторять.
    pub every: f64,
    pub run: Value,
    pub args: Vec<Value>,
}
/// Отложенная передача ответа в JavaScript или повтор запроса картинки. Время в мс от начала страницы.
pub struct Retry {
    pub due: f64,
    pub until: f64,
}
/// Дело, которое ждёт своей очереди.
pub enum Task {
    Call(Value),
    Fire(Id, &'static str),
    Answer(Request, Answer, Option<Retry>),
    Moved { old: String, fresh: String, state: Value, back: bool },
}
/// Скрипт, который ещё не исполнен.
pub struct Loading {
    pub node: Id,
    /// Это модуль: номер его файла. Собран — значит, пришёл и он, и все, кого он просит.
    pub module: Option<u32>,
    pub gathered: bool,
    pub order: Order,
    pub url: String,
    pub text: Option<packed::Store>,
    /// Номер, под которым такой же текст лежит на диске; 0 — его там нет.
    pub kept: u64,
    pub failed: bool,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Order {
    /// Разбор страницы стоит и ждёт его.
    Now,
    /// После разбора страницы, по порядку.
    After,
    /// Как только придёт.
    Any,
    /// По порядку вставки.
    Queue,
}
/// Таблица стилей: элемент `<style>` или `<link>`.
#[derive(Default)]
pub struct Slot {
    pub url: String,
    text: u64,
    /// Готовые таблицы: сначала вставленные через `@import`, потом своя.
    pub imports: Vec<(String, Option<Rc<Sheet>>)>,
    pub sheet: Option<Rc<Sheet>>,
    pub waiting: bool,
}
/// Координаты в истории относятся к готовой странице. Длина первой раскладки может быть временной.
#[derive(Clone, Copy)]
pub struct ScrollTarget {
    pub position: (f32, f32),
    pub until: f64,
    /// Для загружаемого документа ждём окончания запросов и перестройки страницы.
    pub document: bool,
    pub quiet_since: Option<f64>,
}
/// Место в истории внутри одной страницы.
pub struct Visit {
    pub url: String,
    pub state: Value,
    pub scroll: (f32, f32),
}
/// Страница просит браузер уйти с неё.
pub enum Leave {
    Open { url: Url, replace: bool, post: Option<(Vec<u8>, String)>, reload: bool, download: bool },
    /// На столько шагов по истории.
    Travel(i32),
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Measure {
    ClientWidth,
    ClientHeight,
    ClientLeft,
    ClientTop,
    ScrollWidth,
    ScrollHeight,
    OffsetWidth,
    OffsetHeight,
    OffsetLeft,
    OffsetTop,
}
/// Настоящие размеры коробки: ими отвечает `getComputedStyle` вместо `auto` и процентов.
#[derive(Clone, Copy, Default)]
pub struct Sizes {
    pub width: f32,
    pub height: f32,
    pub margin: [f32; 4],
    pub padding: [f32; 4],
}
/// То, что страница берёт у системы.
#[derive(Clone, Copy)]
pub struct System {
    /// Миллисекунды с 1970 года.
    pub now: fn() -> f64,
    pub zone: fn(f64) -> i32,
    pub random: fn(&mut [u8]),
    /// Зовётся время от времени, пока работает скрипт. `false` — остановить его.
    pub poll: fn() -> bool,
    /// Просит ли кто-нибудь памяти: другая программа или файл рядом со страницей. Спрашивают и посреди скрипта — он может идти долго.
    /// Ответив «да», сама просьба забывается.
    pub wanted: fn() -> bool,
    /// Сколько ещё байтов система даст программе.
    pub room: fn() -> usize,
    /// Прочитать с диска кусок ответа, у которого есть номер `Answer::kept`. `false` — не вышло.
    pub kept: js::packed::Kept,
}
pub struct World {
    pub dom: Dom,
    pub url: Url,
    pub shared: Rc<RefCell<Shared>>,
    pub system: System,
    pub view: View,

    pub faces: Vec<Value>,
    pub fields: Vec<crate::bind::Field>,
    pub protos: Protos,
    pub calls: Calls,
    pub last_list: (u32, u64, Vec<Id>),
    pub selectors: Vec<(Box<str>, Rc<Vec<Selector>>)>,
    pub custom: Vec<(Name, Value)>,
    pub upgrading: Vec<Id>,
    pub records_wait: bool,
    pub slots_wait: bool,
    /// Прочитана ли таблица стилей для старых страниц.
    pub old_sheet: bool,
    /// Сколько раз программы меняли дерево.
    pub settled: u32,
    /// Обещания, отказ которых никто не слушает.
    pub lost: Vec<Value>,

    pub parser: Option<Parser>,
    pub ready: &'static str,
    pub referrer: String,
    pub reading: bool,
    pub written: String,
    pub current_script: Id,
    pub scripts: Vec<Loading>,
    pub modules: crate::modules::Modules,

    /// Когда страницу открыли.
    pub origin: f64,
    pub next_id: u32,
    pub timers: Vec<Timer>,
    pub frames: Vec<(u32, Value)>,
    pub tasks: VecDeque<Task>,
    /// Запросы, которые пора послать, и номера тех, что больше не нужны.
    pub requests: Vec<Request>,
    pub dropped: Vec<u32>,
    /// Отправленные запросы: программа знает их по номеру.
    pub waiting: BTreeMap<u32, Request>,
    /// Посланные запросы, которых ждут.
    pub sent: Vec<u32>,
    pub heard: BTreeSet<Box<str>>,
    pub blobs: BTreeMap<String, (Vec<u8>, String)>,

    pub live: Live,
    pub styles: Styles,
    pub slots: BTreeMap<Id, Slot>,
    pub sheet_texts: BTreeMap<Id, String>,
    /// Таблицы, которые собрали программы страницы (`new CSSStyleSheet()`), и какие из них какому дереву отданы.
    pub made: Vec<Rc<Sheet>>,
    pub adopted: BTreeMap<Id, Vec<u32>>,
    /// Прочитанные `<style>` внутренних деревьев: у сотни одинаковых элементов он один и тот же.
    texts: BTreeMap<u64, Weak<Sheet>>,
    pub sheets_changed: bool,
    pub layout: Layout,
    pub pictures: Pictures,
    /// Незавершённые img.decode() владеют узлом и обеими функциями Promise.
    pub(crate) decoding: Vec<crate::pictures::Decode>,
    /// Распакованные картинки и то, что помнит рисование.
    pub stock: crate::paint::image::Stock,
    pub brush: crate::paint::Brush,
    /// Палочка курсора мигает: видна ли она сейчас.
    pub caret_seen: bool,
    pub caret_due: f64,
    /// Полоса прокрутки страницы: видна ли сейчас и до какого времени ей быть видной.
    pub bar_seen: bool,
    pub bar_until: f64,
    pub mouse: crate::input::Mouse,
    /// Куда прокрутить страницу, когда она станет достаточно длинной, и до какого времени этого ждать.
    pub want_scroll: Option<ScrollTarget>,
    /// Картинку на экране пора рисовать заново.
    pub redraw: bool,
    /// Окно само переносит готовые строки при вертикальном сдвиге.
    pub scroll_surface: bool,
    pub rail_changed: bool,
    /// Страницу уже показывали.
    pub shown: bool,
    /// Сколько узлов было в дереве при последней раскладке.
    pub laid: usize,
    /// Программы страницы остановлены: они не поместились в память.
    pub scripts_off: bool,
    pub(crate) snapshot: bool,
    /// Разрешено сохранить этот документ на время переключения окон.
    pub may_record: bool,
    /// Версии документа из link rel=alternate. Разделяем с окном без копирования строк на каждом кадре.
    pub languages: Option<Arc<Vec<(String, String)>>>,
    pub(crate) languages_from: Option<String>,
    pub(crate) languages_removed: bool,
    pub site_scripts: u32,
    /// Новые элементы не помещаются в память.
    pub too_big: bool,
    pub visits: Vec<Visit>,
    pub visit: usize,
    /// Сколько страниц в истории браузера до этой и после.
    pub around: (u32, u32),
    pub keep_scroll: bool,
    /// Наблюдателям пора посмотреть на страницу.
    pub look: bool,
    pub leave: Option<Leave>,
    pub popup: Id,
    pub notices: Vec<String>,
    pub log: Vec<(&'static str, String)>,
}
const USUAL: &str = include_str!("usual.css");
/// Дополнение к ней для старых страниц: таблица не берёт вид букв у того, в чём стоит.
const OLD: &str = "table { font-weight: normal; font-size: medium; font-style: normal; font-variant: normal; line-height: normal; white-space: normal; text-align: start }
input:not([type=image i]), textarea { box-sizing: border-box } form { margin-bottom: 1em } li { list-style-position: inside } :is(dir, menu, ol, ul) li { list-style-position: outside }
:is(body, td, th) > :is(p, h1, h2, h3, h4, h5, h6, blockquote, dir, dl, listing, menu, ol, pre, ul, xmp):-own-lead { margin-top: 0 }
:is(td, th) > :is(p, h1, h2, h3, h4, h5, h6, blockquote, dir, dl, listing, menu, ol, pre, ul, xmp):-own-trail { margin-bottom: 0 }
img[align=left i] { margin-right: 3px } img[align=right i] { margin-left: 3px }";

impl World {
    pub fn new(url: Url, shared: Rc<RefCell<Shared>>, system: System, view: View) -> Box<World> {
        let null = Value::NULL;
        let mut styles = Styles::new(view);
        styles.room = system.room;
        styles.shelf.kept = Some(system.kept);
        let mut parser = Parser::new(true);
        parser.rests = true;
        let mut layout = Layout::new(view, &styles.first);
        layout.fonts = core::mem::take(&mut shared.borrow_mut().fonts);
        let mut world = Box::new(World {
            dom: Dom::default(),
            shared,
            system,
            view,
            faces: Vec::new(),
            fields: Vec::new(),
            protos: Protos { node_list: null, collection: null, attrs: null, classes: null, attr: null, storage: null, style: null },
            calls: Calls::new(),
            last_list: (0, 0, Vec::new()),
            selectors: Vec::new(),
            custom: Vec::new(),
            upgrading: Vec::new(),
            records_wait: false,
            slots_wait: false,
            settled: 0,
            old_sheet: false,
            lost: Vec::new(),
            parser: Some(parser),
            ready: "loading",
            referrer: String::new(),
            reading: true,
            written: String::new(),
            current_script: 0,
            scripts: Vec::new(),
            modules: Default::default(),
            origin: (system.now)(),
            next_id: 1,
            timers: Vec::new(),
            frames: Vec::new(),
            tasks: VecDeque::new(),
            requests: Vec::new(),
            dropped: Vec::new(),
            waiting: BTreeMap::new(),
            sent: Vec::new(),
            heard: BTreeSet::new(),
            blobs: BTreeMap::new(),
            live: Live::default(),
            styles,
            slots: BTreeMap::new(),
            sheet_texts: BTreeMap::new(),
            made: Vec::new(),
            adopted: BTreeMap::new(),
            texts: BTreeMap::new(),
            sheets_changed: true,
            layout,
            pictures: Pictures::default(),
            decoding: Vec::new(),
            stock: Default::default(),
            brush: Default::default(),
            caret_seen: true,
            caret_due: 0.0,
            bar_seen: false,
            bar_until: 0.0,
            mouse: Default::default(),
            want_scroll: None,
            redraw: true,
            scroll_surface: false,
            rail_changed: false,
            shown: false,
            laid: 0,
            scripts_off: false,
            snapshot: false,
            may_record: false,
            languages: None,
            languages_from: None,
            languages_removed: false,
            site_scripts: 0,
            too_big: false,
            visits: alloc::vec![Visit { url: url.text(), state: null, scroll: (0.0, 0.0) }],
            visit: 0,
            around: (0, 0),
            keep_scroll: true,
            look: false,
            leave: None,
            popup: 0,
            notices: Vec::new(),
            log: Vec::new(),
            url,
        });
        let usual = world.read_sheet(USUAL.into(), 0, "");
        world.styles.sheets.push(Rc::new(usual));
        world.styles.rebuild();
        world
    }
    pub fn now(&self) -> f64 {
        (self.system.now)() - self.origin
    }
    /// Если страницу снова выгрузили во время загрузки, не записать вместо цели начало пустого документа.
    pub fn saved_scroll(&self) -> (f32, f32) {
        self.want_scroll.map_or(self.layout.scroll, |target| target.position)
    }
    pub fn new_id(&mut self) -> u32 {
        self.next_id += 1;
        self.next_id
    }
    pub fn say(&mut self, level: &'static str, text: String) {
        if self.log.len() < 500 {
            self.log.push((level, text));
        }
    }
    /// Узлы, которые держит сам браузер: их нельзя убрать, даже если программа про них забыла.
    pub fn each_root(&self, run: &mut dyn FnMut(Id)) {
        for id in [self.live.hover, self.live.active, self.live.focus, self.live.target, self.live.scope, self.current_script, self.popup] {
            run(id);
        }
        self.scripts.iter().for_each(|script| run(script.node));
        self.decoding.iter().for_each(|pending| run(pending.id));
        self.upgrading.iter().for_each(|id| run(*id));
        self.dom.arrived.iter().chain(&self.dom.left).for_each(|id| run(*id));
        for record in &self.dom.records {
            [record.target, record.prev, record.next].into_iter().chain(record.added.iter().copied()).chain(record.removed.iter().copied()).for_each(&mut *run);
        }
        for task in &self.tasks {
            if let Task::Fire(id, _) = task {
                run(*id);
            }
        }
        if let Some(parser) = &self.parser {
            parser.each_root(run);
        }
    }
    /// То же для значений JavaScript.
    pub fn each_value(&mut self, run: &mut dyn FnMut(Value)) {
        self.faces.iter().chain(&self.lost).for_each(|value| run(*value));
        let protos = &self.protos;
        for value in [protos.node_list, protos.collection, protos.attrs, protos.classes, protos.attr, protos.storage, protos.style] {
            run(value);
        }
        self.calls.each(&mut |_, value| run(*value));
        self.modules.each_value(run);
        for pending in &self.decoding {
            run(pending.good);
            run(pending.bad);
        }
        self.custom.iter().for_each(|one| run(one.1));
        for timer in &self.timers {
            run(timer.run);
            timer.args.iter().for_each(|value| run(*value));
        }
        self.frames.iter().for_each(|frame| run(frame.1));
        self.visits.iter().for_each(|visit| run(visit.state));
        self.requests.iter().chain(self.waiting.values()).filter_map(Request::program).for_each(&mut *run);
        for task in &self.tasks {
            match task {
                Task::Answer(one, _, _) => one.program().into_iter().for_each(&mut *run),
                Task::Call(value) => run(*value),
                Task::Moved { state, .. } => run(*state),
                Task::Fire(..) => {}
            }
        }
    }

    // ───────── Адреса, печенье, записки ─────────

    /// Адрес, от которого считаются короткие ссылки: его может поменять `<base href>`.
    pub fn base(&self) -> Url {
        let base = self.dom.below(DOCUMENT).take(200).find(|id| self.dom[*id].is(n::base) && self.dom[*id].has_attr(n::href));
        base.and_then(|id| Url::parse(self.dom[id].attr(n::href)?, Some(&self.url))).unwrap_or_else(|| self.url.clone())
    }
    pub fn full_url(&self, text: &str) -> Option<Url> {
        Url::parse(text, Some(&self.base()))
    }
    pub fn store<T>(&mut self, session: bool, run: impl FnOnce(&mut Store) -> T) -> T {
        let mut shared = self.shared.borrow_mut();
        let all = if session { &mut shared.session } else { &mut shared.local };
        run(all.entry(self.url.origin()).or_default())
    }
    pub fn cookies_text(&self) -> String {
        self.shared.borrow().cookies_for(&self.url, true, (self.system.now)())
    }
    pub fn set_cookie(&mut self, text: &str) {
        self.shared.borrow_mut().take_cookie(&self.url, text, true, (self.system.now)(), &js::std::date::parse_http);
    }

    // ───────── Запросы ─────────

    pub fn send(&mut self, mut request: Request) -> u32 {
        if request.id == 0 {
            request.id = self.new_id();
        }
        let id = request.id;
        // Адреса `data:` и `blob:` — сами себе ответ.
        let own = match request.url.scheme.as_str() {
            "data" => Some(data_url(&request.url)),
            "blob" => Some(match self.blobs.get(&request.url.text()) {
                Some((body, kind)) => Answer { status: 200, reason: "OK".into(), headers: alloc::vec![("Content-Type".into(), kind.clone())], body: body.clone(), ..Answer::default() },
                None => Answer::default(),
            }),
            "http" | "https" => None,
            _ => Some(Answer::default()),
        };
        self.sent.push(id);
        match own {
            Some(answer) => self.tasks.push_back(Task::Answer(request, answer, None)),
            None => {
                self.shared.borrow().prepare(&mut request, Some(&self.url), (self.system.now)());
                self.requests.push(request);
            }
        }
        id
    }
    pub fn abort(&mut self, id: u32) {
        self.sent.retain(|one| *one != id);
        self.tasks.retain(|task| !matches!(task, Task::Answer(request, _, _) if request.id == id));
        self.requests.retain(|one| one.id != id);
        self.dropped.push(id);
    }

    // ───────── Стили ─────────

    pub fn read_sheet(&mut self, text: String, kept: u64, base: &str) -> Sheet {
        let base = Url::parse(base, None).unwrap_or_else(|| self.base());
        Reader { names: &mut self.dom.names, sheet: Sheet::at(base), layers: &mut self.styles.layers, start: 0, size: 0 }.read(text, kept)
    }
    /// Таблица пришла по сети.
    pub fn sheet_arrived(&mut self, id: Id, import: Option<usize>, url: &str, text: Option<(String, u64)>) {
        let sheet = text.map(|(text, kept)| self.read_sheet(text, kept, url));
        let Some(slot) = self.slots.get_mut(&id) else { return };
        let imports = sheet.as_ref().map_or(Vec::new(), |sheet| sheet.imports.clone());
        let sheet = sheet.map(Rc::new);
        match import {
            Some(at) => {
                if let Some(place) = slot.imports.get_mut(at) {
                    place.1 = sheet;
                }
            }
            None => (slot.sheet, slot.waiting) = (sheet, false),
        }
        self.ask_imports(id, imports);
        self.sheets_changed = true;
    }
    /// Забыть всё, что принадлежало программам страницы: их движок сейчас исчезнет, и ни одного его значения остаться не должно.
    pub fn forget_scripts(&mut self) {
        let null = Value::NULL;
        self.scripts_off = true;
        (self.too_big, self.styles.short) = (false, false);
        self.faces.clear();
        self.fields.clear();
        self.protos = Protos { node_list: null, collection: null, attrs: null, classes: null, attr: null, storage: null, style: null };
        self.calls = Calls::new();
        self.last_list = (0, 0, Vec::new());
        self.custom.clear();
        self.upgrading.clear();
        self.lost.clear();
        (self.records_wait, self.slots_wait, self.reading, self.look) = (false, false, false, false);
        // Только таблицы adoptedStyleSheets принадлежат удаляемой VM.
        // Уже поставленный запрос от DOM или сети сохраняется.
        self.sheets_changed |= !self.adopted.is_empty();
        (self.made, self.adopted) = (Vec::new(), BTreeMap::new());
        self.written.clear();
        self.current_script = 0;
        self.scripts.clear();
        self.decoding.clear();
        self.modules = Default::default();
        self.timers.clear();
        self.frames.clear();
        self.heard.clear();
        self.blobs.clear();
        self.visits.iter_mut().for_each(|visit| visit.state = Value::UNDEF);
        // Ответы, которых ждали только программы, больше не нужны.
        let ours = |one: &Request| matches!(one.purpose, Purpose::Sheet(_) | Purpose::Import(..) | Purpose::Picture(_) | Purpose::Page);
        self.tasks.retain(|task| match task {
            Task::Fire(..) => true,
            Task::Answer(request, _, _) => ours(request),
            Task::Call(_) | Task::Moved { .. } => false,
        });
        self.requests.retain(ours);
        // До запуска новой VM убрать и корни старых fetch, даже если сеть
        // ещё не забрала список отмен. Опоздавшие ответы не получат обработчик.
        self.waiting.retain(|id, request| {
            if ours(request) { return true }
            self.dropped.push(*id);
            false
        });
        self.sent.retain(|id| self.waiting.contains_key(id)
            || self.requests.iter().any(|r| r.id == *id)
            || self.tasks.iter().any(|t| matches!(t, Task::Answer(r, _, _) if r.id == *id)));
        self.dom.records.clear();
        self.dom.watched = false;
        for node in self.dom.nodes.iter_mut() {
            node.wrapper = 0;
            node.flags &= !crate::dom::flag::UPGRADED;
        }
        self.save_memory();
    }
    /// Памяти мало: отдать то, что страница при нужде сделает заново, — готовые картинки, опись экрана, разобранные объявления стилей.
    pub fn save_memory(&mut self) {
        // Сначала убрать всё за экраном и черновики разбора. Иначе на кратком
        // пике GC освобождал видимую обложку раньше, чем узнавал о свободном месте.
        self.stock.sweep(true);
        self.styles.save_memory();
        if let Some(parser) = &mut self.parser {
            parser.save_memory();
        }
        // Файлы, до которых не дошла очередь.
        for task in &mut self.tasks {
            if let Task::Answer(_, answer, _) = task && answer.kept != 0 && answer.body.len() >= packed::BLOCK {
                answer.away = answer.body.len();
                answer.body = Vec::new();
            }
        }
        // Скрипты, до которых не дошла очередь: их текст есть на диске, а нет — хотя бы сожмём.
        for script in &mut self.scripts {
            if let Some(packed::Store::Whole(text)) = &script.text {
                script.text = Some(if script.kept != 0 { packed::Store::Away(script.kept, text.len()) } else { packed::Store::Packed(Packed::new(text)) });
            }
        }
        // Черновик кадра и растры букв восстанавливаются при следующей отрисовке.
        if (self.system.room)() < 2 * js::LAST {
            self.brush.relieve();
            self.layout.fonts.glyphs.clear();
        }
        // Видимое отдаём только при пересечении порога остановки VM.
        // Когда это неизбежно, оставляем ещё 64 КиБ на следующий шаг.
        let room = (self.system.room)();
        if room < js::LAST { self.stock.relieve(room, js::LAST + (64 << 10)) }
    }
    /// Только при нехватке памяти у движка, вне fresh: скрипт может строить
    /// целое поддерево, ещё не вставленное в документ. Дадим ему закончить.
    pub(crate) fn save_for_scripts(&mut self) {
        self.save_memory();
        // Во время чтения это единственная геометрия для принятых клавиш
        // и колеса. При нехватке места вернём память VM через Tab, оставив
        // рабочий scroll_root до пересчёта с освобождённой кучей.
        if self.layout.scroll == (0.0, 0.0)
            && !self.reading && !self.scripts_off && !self.layout.reading && self.layout.root != 0
            && self.dom.nodes.len().saturating_sub(self.laid) > 256 && (self.system.room)() < 2 * js::LAST
        {
            self.layout.discard_boxes(&mut self.dom);
            // Правила и исходный CSS остаются. Рассчитанный вид узлов можно получить снова.
            for node in self.dom.nodes.iter_mut() {
                if node.style.take().is_some() { node.flags |= flag::RESTYLE; }
            }
            self.dom[DOCUMENT].flags |= flag::RESTYLE;
            self.styles.discard();
            self.selectors = Vec::new();
            self.last_list = (0, 0, Vec::new());
            self.laid = 0;
            self.redraw = true;
        }
    }
    fn ask_imports(&mut self, id: Id, imports: Vec<(String, String)>) {
        for (address, condition) in imports {
            let Some(slot) = self.slots.get_mut(&id) else { return };
            if slot.imports.len() >= 16 || slot.imports.iter().any(|one| one.0 == address) || !condition.is_empty() && !media(&condition, &self.view) {
                continue;
            }
            slot.imports.push((address.clone(), None));
            let at = slot.imports.len() - 1;
            if let Some(url) = Url::parse(&address, None) {
                self.send(Request::new(url, Purpose::Import(id, at)));
            }
        }
    }
    /// Версии той же страницы, объявленные сайтом. Не гадаем по тексту кнопок или по пути в URL.
    fn page_languages(&self, found: &[(Id, Id)]) -> Option<Arc<Vec<(String, String)>>> {
        let lang = self.dom.names.find("hreflang")?;
        let mut entries: Vec<(String, String)> = Vec::new();
        let mut base = None;
        for &(tree, id) in found {
            let node = &self.dom[id];
            if tree != DOCUMENT || !node.is(n::link) { continue }
            let Some(code) = node.attr(lang).map(str::trim) else { continue };
            if code.is_empty() || code.len() > 35 || code.eq_ignore_ascii_case("x-default")
                || !code.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
                || !node.attr(n::rel).unwrap_or("").split_ascii_whitespace().any(|r| r.eq_ignore_ascii_case("alternate"))
            { continue }
            let Some(href) = node.attr(n::href).map(str::trim).filter(|s| !s.is_empty() && s.len() <= 2048) else { continue };
            let Some(url) = Url::parse(href, Some(base.get_or_insert_with(|| self.base()))) else { continue };
            if !matches!(url.scheme.as_str(), "http" | "https") || url.host.is_empty() || !url.user.is_empty() || !url.password.is_empty() { continue }
            let address = url.text();
            if entries.iter().any(|(key, value)| key.eq_ignore_ascii_case(code) || value == &address) { continue }
            entries.push((code.to_ascii_lowercase(), address));
            if entries.len() == 24 { break }
        }
        (!entries.is_empty()).then(|| Arc::new(entries))
    }

    /// Обойти `<style>` и `<link>`: прочитать новые, забыть ушедшие, собрать список действующих.
    pub fn gather_sheets(&mut self) {
        self.sheets_changed = false;
        // Деревья страницы: сам документ и внутренние деревья элементов, у каждого свои таблицы.
        let (dom, mut found) = (&self.dom, Vec::new());
        let places: Vec<Id> = core::iter::once(DOCUMENT).chain(dom.shadows.iter().copied().filter(|id| dom[*id].connected())).collect();
        for tree in &places {
            found.extend(dom.below(*tree).filter(|id| dom[*id].is(n::style) || dom[*id].is(n::link)).map(|id| (*tree, id)));
        }
        // Приложение может после запуска удалить из head исходные ссылки на переводы.
        // Сохраняем их лишь до смены адреса документа.
        if let Some(links) = self.page_languages(&found) {
            self.languages = Some(links);
            self.languages_from = Some(self.url.without_hash());
            self.languages_removed = false;
        } else if self.languages_from.as_ref().is_some_and(|url| *url == self.url.without_hash()) {
            self.languages_removed = true;
        } else {
            self.languages = None;
            self.languages_from = None;
            self.languages_removed = false;
        }
        let here: BTreeSet<Id> = found.iter().map(|one| one.1).collect();
        self.slots.retain(|id, _| here.contains(id));
        self.sheet_texts.retain(|id, _| *id == 0 || here.contains(id));
        self.adopted.retain(|id, _| *id == DOCUMENT || dom.shadows.contains(id));
        // У старых страниц и своя таблица стилей чуть другая.
        let first = if dom.quirks && !self.old_sheet {
            self.old_sheet = true;
            Rc::new(self.read_sheet([USUAL, OLD].concat(), 0, ""))
        } else {
            self.styles.sheets[0].clone()
        };
        let mut list = alloc::vec![first];
        let mut trees: BTreeMap<Id, Vec<u16>> = places.iter().map(|tree| (*tree, Vec::new())).collect();
        // Общая таблица нескольких деревьев стоит в списке один раз, если порядок таблиц в дереве от этого не нарушится.
        let mut put = |tree: Id, sheet: Rc<Sheet>| {
            let Some(own) = trees.get_mut(&tree) else { return };
            let from = own.last().map_or(1, |last| *last as usize + 1);
            let at = (from..list.len()).find(|at| tree != DOCUMENT && Rc::ptr_eq(&list[*at], &sheet)).unwrap_or(list.len());
            if at == list.len() {
                list.push(sheet);
            }
            own.push(at as u16);
        };
        let give = |adopted: &BTreeMap<Id, Vec<u32>>, made: &[Rc<Sheet>], tree: Id, put: &mut dyn FnMut(Id, Rc<Sheet>)| {
            adopted.get(&tree).into_iter().flatten().filter_map(|number| made.get(*number as usize)).for_each(|sheet| put(tree, sheet.clone()));
        };
        let mut before = DOCUMENT;
        for (tree, id) in found {
            // Таблицы, отданные дереву программами, стоят после его собственных `<style>`.
            if tree != before {
                for one in places.iter().skip_while(|one| **one != before).take_while(|one| **one != tree) {
                    give(&self.adopted, &self.made, *one, &mut put);
                }
                before = tree;
            }
            if self.dom[id].is(n::link) {
                self.link_sheet(id);
            } else {
                let kind = self.dom[id].attr(n::r#type).unwrap_or("");
                if !(kind.is_empty() || kind.eq_ignore_ascii_case("text/css")) {
                    continue;
                }
                let text = self.sheet_texts.get(&id).cloned().unwrap_or_else(|| self.dom.text_of(id));
                let mark = mark_of(&text);
                if self.slots.get(&id).is_none_or(|slot| slot.text != mark) {
                    let known = self.texts.get(&mark).and_then(|one| one.upgrade()).filter(|_| tree != DOCUMENT);
                    let sheet = known.unwrap_or_else(|| Rc::new(self.read_sheet(text, 0, "")));
                    if tree != DOCUMENT {
                        self.texts.insert(mark, Rc::downgrade(&sheet));
                    }
                    let imports = sheet.imports.clone();
                    self.slots.insert(id, Slot { text: mark, sheet: Some(sheet), ..Slot::default() });
                    self.ask_imports(id, imports);
                }
            }
            let Some(slot) = self.slots.get(&id) else { continue };
            if !self.dom[id].attr(n::media).is_none_or(|text| media(text, &self.view)) {
                continue;
            }
            slot.imports.iter().filter_map(|one| one.1.clone()).chain(slot.sheet.clone()).for_each(|sheet| put(tree, sheet));
        }
        for one in places.iter().skip_while(|one| **one != before) {
            give(&self.adopted, &self.made, *one, &mut put);
        }
        if places.len() == 1 {
            trees.clear();
        }
        let old = &self.styles.sheets;
        let same = list.len() == old.len() && list.iter().zip(old).all(|(a, b)| Rc::ptr_eq(a, b));
        if same && trees == self.styles.trees && self.styles.view == self.view {
            return;
        }
        // Стили считаем заново только там, где набор таблиц стал другим.
        let known = |tree: Id| -> Vec<&Rc<Sheet>> {
            let all = || old.iter().skip(1).collect();
            if self.styles.trees.is_empty() && tree == DOCUMENT { all() } else { self.styles.trees.get(&tree).into_iter().flatten().filter_map(|at| old.get(*at as usize)).collect() }
        };
        let fresh = |tree: Id| -> Vec<&Rc<Sheet>> { if trees.is_empty() { list.iter().skip(1).collect() } else { trees.get(&tree).into_iter().flatten().map(|at| &list[*at as usize]).collect() } };
        let changed: Vec<Id> = places.iter().copied().filter(|tree| {
            let (known, fresh) = (known(*tree), fresh(*tree));
            self.styles.view != self.view || known.len() != fresh.len() || known.iter().zip(&fresh).any(|(a, b)| !Rc::ptr_eq(a, b))
        }).collect();
        self.styles.trees = trees;
        if !same || self.styles.view != self.view {
            self.styles.sheets = list;
            self.styles.view = self.view;
            self.styles.rebuild();
        }
        for tree in changed {
            let top = if tree == DOCUMENT { self.dom.html() } else { self.dom.host(tree) };
            self.dom.restyle(top);
        }
    }
    /// `<link rel="stylesheet">`: попросить таблицу, если её ещё нет.
    fn link_sheet(&mut self, id: Id) {
        let node = &self.dom[id];
        let rel = node.attr(n::rel).unwrap_or("").to_ascii_lowercase();
        let mut words = rel.split_ascii_whitespace();
        let good = words.clone().any(|word| word == "stylesheet") && !words.any(|word| word == "alternate") && !node.has_attr(n::disabled);
        let url = node.attr(n::href).filter(|href| good && !href.trim().is_empty()).and_then(|href| self.full_url(href));
        let Some(url) = url else {
            self.slots.remove(&id);
            return;
        };
        let text = url.text();
        if self.slots.get(&id).is_some_and(|slot| slot.url == text) {
            return;
        }
        self.slots.insert(id, Slot { url: text, waiting: true, ..Slot::default() });
        self.send(Request::new(url, Purpose::Sheet(id)));
    }
    /// Ждёт ли страница таблиц, без которых её рано показывать.
    pub fn sheets_wait(&self) -> bool {
        self.slots.iter().any(|(id, slot)| (slot.waiting || slot.imports.iter().any(|one| one.1.is_none() && slot.sheet.is_none())) && self.dom[*id].attr(n::media).is_none_or(|text| media(text, &self.view)))
    }
    /// Привести стили в порядок. Ответ: поменялась раскладка, поменялся вид.
    pub fn refresh_styles(&mut self) -> (bool, bool) {
        if self.sheets_changed || self.dom.quirks && !self.old_sheet {
            self.gather_sheets();
        }
        if self.dom[DOCUMENT].flags & (flag::RESTYLE | flag::RESTYLE_BELOW) == 0 && self.dom[self.dom.html()].style.is_some() {
            return (false, false);
        }
        self.styles.live = self.live;
        let base = self.base();
        let full = move |url: &str| Url::parse(url, Some(&base)).map_or_else(|| url.into(), |url| url.text());
        self.styles.refresh(&mut self.dom, &full)
    }
    pub fn style_of(&mut self, id: Id, part: u32) -> Option<Rc<Style>> {
        if !self.dom[id].connected() || !self.dom[id].is_element() {
            return None;
        }
        self.refresh_styles();
        let base = self.base();
        let full = move |url: &str| Url::parse(url, Some(&base)).map_or_else(|| url.into(), |url| url.text());
        let style = self.styles.of(&self.dom, id, &full);
        match part {
            0 => Some(style),
            _ => Some(self.styles.part(&self.dom, id, &style, part == 1)),
        }
    }
    /// Может ли элемент получить фокус.
    pub fn focusable(&self, id: Id) -> bool {
        let node = &self.dom[id];
        if !node.is_element() || crate::css::select::is_disabled(&self.dom, id) {
            return false;
        }
        node.has_attr(n::tabindex)
            || match node.tag {
                n::a | n::area => node.has_attr(n::href),
                n::input => !node.attr(n::r#type).is_some_and(|kind| kind.eq_ignore_ascii_case("hidden")),
                n::button | n::select | n::textarea | n::iframe | n::summary => true,
                _ => matches!(node.attr(n::contenteditable), Some("" | "true")),
            }
    }
    /// Следующий элемент для клавиши Tab.
    pub fn next_focus(&mut self, back: bool) -> Id {
        self.fresh();
        let mut list: Vec<(i32, usize, Id)> = Vec::new();
        for (at, id) in self.dom.below(DOCUMENT).enumerate() {
            if self.dom[id].is_element() && self.focusable(id) {
                let order = self.dom[id].attr(n::tabindex).and_then(crate::bind::leading_int).unwrap_or(0);
                if order >= 0 && self.rect_now(id).is_some_and(|rect| rect[2] > 0.0 && rect[3] > 0.0) {
                    list.push((if order == 0 { i32::MAX } else { order }, at, id));
                }
            }
        }
        js::order::sort_by(&mut list, |one, other| one < other);
        if list.is_empty() {
            return 0;
        }
        let now = list.iter().position(|one| one.2 == self.live.focus);
        let next = match (now, back) {
            (None, false) => 0,
            (None, true) => list.len() - 1,
            (Some(at), false) => (at + 1) % list.len(),
            (Some(at), true) => (at + list.len() - 1) % list.len(),
        };
        list[next].2
    }
}
/// Шрифты у всех страниц одни: уходя, страница возвращает их.
impl Drop for World {
    fn drop(&mut self) {
        self.layout.fonts.list.clear();
        self.shared.borrow_mut().fonts = core::mem::take(&mut self.layout.fonts);
    }
}
/// Сумма букв: по ней видно, менялся ли текст таблицы.
fn mark_of(text: &str) -> u64 {
    text.bytes().fold(0xCBF2_9CE4_8422_2325u64 ^ text.len() as u64, |sum, byte| (sum ^ byte as u64).wrapping_mul(0x0000_0100_0000_01B3))
}
/// `data:text/plain;base64,SGVsbG8=` — содержимое прямо в адресе.
fn data_url(url: &Url) -> Answer {
    let text = match &url.query {
        Some(query) => alloc::format!("{}?{query}", url.path),
        None => url.path.clone(),
    };
    let Some((about, data)) = text.split_once(',') else { return Answer::default() };
    let data = crate::url::decode_bytes(data);
    let (kind, body) = match about.trim_end().strip_suffix(";base64") {
        Some(kind) => match crate::url::from_base64(&data) {
            Some(body) => (kind, body),
            None => return Answer::default(),
        },
        None => (about, data),
    };
    let kind = if kind.is_empty() { "text/plain;charset=US-ASCII" } else { kind };
    Answer { status: 200, reason: "OK".into(), headers: alloc::vec![("Content-Type".into(), kind.into())], body, ..Answer::default() }
}
