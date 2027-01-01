//! Вкладка: страница, её история и переход с одной страницы на другую.
//!
//! Страница живёт, пока с неё не ушли. Переход устроен так: старая страница остаётся на экране, пока не пришёл ответ на новый адрес,
//! и исчезает прежде, чем появится новая, — двух страниц сразу в памяти не бывает. История — это список адресов; часть из них —
//! места одной и той же страницы, которые она записала сама (`history.pushState`): по ним страница ходит без загрузки.
use crate::{
    charset::{Charset, decode},
    css::sheet::View,
    net::{Answer, Kind, Next, Purpose, Request},
    page::{Page, Start},
    shared::Shared,
    url::Url,
    world::{Leave, System},
};
use alloc::{borrow::Cow, boxed::Box, format, rc::Rc, string::String, vec::Vec};
use core::cell::RefCell;

/// Место в истории.
#[derive(Clone, Default)]
pub struct Entry {
    pub url: String,
    pub title: String,
    /// То, что страница записала для себя, — текст JSON.
    pub state: String,
    pub scroll: (f32, f32),
}
/// Куда встанет новая страница в истории.
#[derive(Clone, Copy)]
enum Goal {
    /// После нынешней; всё, что было впереди, забудется.
    Next,
    /// На место нынешней.
    Same,
    /// На это место.
    At(usize),
}
struct Opening {
    request: Request,
    goal: Goal,
    /// У каждого отправления, в том числе после редиректа, свой номер.
    sent: Option<u32>,
    download: bool,
}
/// Запрос, который пора отправить.
pub struct Outgoing {
    pub id: u32,
    pub url: Url,
    pub method: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub kind: Kind,
    /// Ответ — новая страница. Он может оказаться и файлом (`is_file`): такой программа сразу пишет на диск и говорит об этом `kept`.
    pub page: bool,
    /// Человек просил именно сохранить.
    pub save: bool,
}
/// Файл, который страница предложила сохранить.
pub struct Download {
    pub name: String,
    pub url: String,
    pub body: Vec<u8>,
}
/// Вместо страницы придётся показать объяснение.
pub struct Excuse<'e> {
    pub address: &'e str,
    /// Почему сайт не ответил — словом программы (`Answer::reason`). `None` — ответил, но страница не поместилась в память.
    pub why: Option<&'e str>,
    /// Есть куда вернуться.
    pub back: bool,
}
/// Простое объяснение, если программа не дала своего.
fn excuse(excuse: &Excuse) -> String {
    let what = excuse.why.map_or("This page is too big", |_| "The site does not answer");
    format!("<!doctype html><title>{what}</title><h2>{what}</h2><p>{0}</p><p>{1}</p><a href=\"{0}\">Try again</a>", escaped(excuse.address), escaped(excuse.why.unwrap_or("")))
}
pub struct Tab {
    pub shared: Rc<RefCell<Shared>>,
    pub system: System,
    pub view: View,
    /// Сколько памяти отдать данным скриптов и сколько стека процессора — самим скриптам.
    pub memory: usize,
    pub stack: usize,
    /// Как выглядит страница с объяснением: её рисует программа, на языке системы.
    pub excuse: Box<dyn Fn(&Excuse) -> String>,
    pub page: Option<Box<Page>>,
    pub entries: Vec<Entry>,
    pub at: usize,
    pub downloads: Vec<Download>,
    opening: Option<Opening>,
    /// Адрес, который пришлось открыть заново, потому что странице не хватило памяти, и когда это было.
    reborn: (String, f64),
    /// Номер страницы: по нему видно, что ответ пришёл уже не к той.
    number: u32,
    navigation: u32,
    base: u32,
    cancelled: Vec<u32>,
    /// Страница закрыта, чтобы отдать её память другой программе. Понадобится — откроется снова (`wake`).
    resting: bool,
    /// Сколько освободили, оставив для чтения готовую страницу без программ.
    /// Ноль — скрипты остановлены окончательно до явного обновления (снимок или нехватка памяти).
    reading: Option<usize>,
    snapshot: bool,
}
/// Переходы и подресурсы живут одновременно. Старший бит отделяет попытки
/// перехода от номеров ресурсов, которые выдаёт сам документ.
const NAV: u32 = 1 << 31;
const MASK: u32 = NAV - 1;

impl Tab {
    pub fn new(shared: Rc<RefCell<Shared>>, system: System, view: View, memory: usize, stack: usize) -> Tab {
        Tab { shared, system, view, memory, stack, excuse: Box::new(excuse), page: None, entries: Vec::new(), at: 0, downloads: Vec::new(), opening: None, reborn: (String::new(), 0.0), number: 0, navigation: 0, base: 0, cancelled: Vec::new(), resting: false, reading: None, snapshot: false }
    }
    /// Открыть адрес, который набрал человек.
    pub fn open(&mut self, text: &str) -> bool {
        match typed(text) {
            Some(url) => {
                self.go(url, if self.entries.is_empty() { Goal::At(0) } else { Goal::Next }, None, false);
                true
            }
            None => false,
        }
    }
    fn go(&mut self, url: Url, goal: Goal, post: Option<(Vec<u8>, String)>, download: bool) {
        let again = matches!(goal, Goal::Same) && self.entries.get(self.at).is_some_and(|entry| entry.url == url.text());
        let mut request = Request::new(url, Purpose::Page);
        if again {
            request.headers.push(("Cache-Control".into(), "max-age=0".into())); // «обновить»: копия из кэша не годится, нужно спросить сайт
        }
        request.headers.push(("Accept".into(), "text/html,application/xhtml+xml,image/webp,image/png,*/*;q=0.8".into()));
        if let Some((body, kind)) = post {
            request.method = "POST".into();
            request.body = body;
            request.headers.push(("Content-Type".into(), kind));
        }
        let from = self.page.as_mut().map(|page| page.world().url.clone());
        self.shared.borrow().prepare(&mut request, from.as_ref(), (self.system.now)());
        self.stop();
        self.opening = Some(Opening { request, goal, sent: None, download });
    }
    pub fn reload(&mut self) {
        self.store();
        if let Some(url) = self.entries.get(self.at).and_then(|entry| Url::parse(&entry.url, None)) {
            self.go(url, Goal::Same, None, false);
        }
    }
    /// Прокрученную страницу лучше оставить для чтения, если соседу хватит памяти её скриптов.
    /// При возврате с открытым соседним окном на повторную загрузку может не хватить места.
    pub fn keep_for_reading(&mut self, need: usize) -> bool {
        self.prepare_reading(need, false)
    }
    pub fn prepare_reading(&mut self, need: usize, disk: bool) -> bool {
        if self.resting || self.opening.is_some() || self.reading.is_some() {
            return false;
        }
        let Some(page) = &mut self.page else { return false };
        if !page.is_loaded() || page.scripts_off() || page.is_filling() {
            return false;
        }
        let world = page.world();
        if (!disk || !world.may_record) && world.layout.scroll == (0.0, 0.0) || world.saved_scroll() != world.layout.scroll {
            return false;
        }
        if !world.adopted.is_empty() { world.may_record = false }
        self.store();
        let before = (self.system.room)();
        let page = self.page.as_mut().unwrap();
        page.world().want_scroll = None;
        page.release_scripts();
        let free = (self.system.room)();
        self.reading = Some(free.saturating_sub(before).max(2 * js::LAST));
        free >= need
    }
    /// Отдать память страницы: с браузером сейчас не работают, а она нужна другой программе. Место в истории и прокрутка остаются, на экране —
    /// последняя картина. `false` — нельзя: человек что-то писал и вернётся к этому или уже отправляет.
    pub fn rest(&mut self) -> bool {
        let sends = self.opening.as_ref().is_some_and(|opening| opening.sent.is_some() && opening.request.method != "GET");
        if self.resting || sends || self.page.as_mut().is_some_and(|page| page.is_filling()) {
            return false;
        }
        self.store();
        self.turn();
        // Запрос страницы, которая ещё не пришла, повторим при пробуждении.
        self.cancel_opening();
        self.snapshot = false;
        self.reading = None;
        self.resting = true;
        true
    }
    pub fn is_reading(&self) -> bool {
        self.reading.is_some()
    }
    pub fn is_resting(&self) -> bool {
        self.resting
    }
    /// К браузеру вернулись: открыть страницу, на которой остановились.
    pub fn is_snapshot(&self) -> bool {
        self.snapshot
    }
    /// Копия возвращается только в то же место истории. До первого шага парсера запрещаем код сайта.
    pub fn restore_html(&mut self, address: &str, body: &[u8]) -> bool {
        if !self.resting || self.opening.is_some() || self.entries.get(self.at).is_none_or(|entry| entry.url != address)
            || body.is_empty() || core::str::from_utf8(body).is_err() { return false }
        let Some(url) = Url::parse(address, None) else { return false };
        self.show(url, Goal::At(self.at), "text/html; charset=utf-8", body);
        let world = self.page.as_mut().unwrap().world();
        world.scripts_off = true;
        world.snapshot = true;
        if let Some(parser) = &mut world.parser {
            parser.from_dom = true;
        }
        self.reading = Some(0);
        self.snapshot = true;
        true
    }
    pub fn wake(&mut self) {
        if self.reading == Some(0) { return }
        if let Some(need) = self.reading {
            // Пока другое окно занимает память, прокрутка и обычные ссылки работают без перезагрузки.
            if self.opening.is_some() || (self.system.room)() < need || !self.rest() {
                return;
            }
        }
        if !core::mem::take(&mut self.resting) || self.opening.is_some() {
            return;
        }
        if let Some(url) = self.entries.get(self.at).and_then(|entry| Url::parse(&entry.url, None)) {
            self.go(url, Goal::At(self.at), None, false);
        }
    }
    /// Дальше — уже другая страница.
    fn turn(&mut self) {
        if let Some(mut page) = self.page.take() {
            page.bye();
            let world = page.world();
            let base = self.base;
            self.cancelled.extend(world.waiting.keys().map(|id| base.wrapping_add(*id) & MASK));
            // Бронируем ровно занятый диапазон. Повтор картинки в этом же документе
            // сохраняет номер. Новая страница не получит его при первом запросе.
            self.base = base.wrapping_add(world.next_id) & MASK;
        }
        self.number = self.number.wrapping_add(1);
    }
    fn cancel_opening(&mut self) {
        if let Some(id) = self.opening.as_mut().and_then(|opening| opening.sent.take()) {
            self.cancelled.push(id);
        }
    }
    /// Перестать ждать новую страницу.
    pub fn stop(&mut self) {
        self.cancel_opening();
        self.opening = None;
    }
    pub fn can_travel(&mut self, steps: i32) -> bool {
        self.store();
        let to = self.at as i32 + steps;
        to >= 0 && to < self.entries.len() as i32
    }
    /// Шаг по истории: страница, если это её места, ходит по ним сама.
    pub fn travel(&mut self, steps: i32) {
        if !self.can_travel(steps) {
            return;
        }
        match &mut self.page {
            Some(page) => page.travel(steps),
            None => self.jump(steps),
        }
    }
    fn jump(&mut self, steps: i32) {
        if !self.can_travel(steps) {
            return;
        }
        let to = (self.at as i32 + steps) as usize;
        if let Some(url) = Url::parse(&self.entries[to].url, None) {
            self.go(url, Goal::At(to), None, false);
        }
    }
    /// Записать места, которые страница добавила сама.
    fn store(&mut self) {
        let Some(page) = &mut self.page else { return };
        let title = page.title();
        let mut fresh = page.places();
        let world = page.world();
        let (base, now) = (world.around.0 as usize, world.visit);
        if self.reading.is_some() {
            // JSON состояния остался в истории, в новой куче его уже нет.
            for (i, entry) in fresh.iter_mut().enumerate() {
                if let Some(old) = self.entries.get_mut(base + i).filter(|old| old.url == entry.url) {
                    entry.state = core::mem::take(&mut old.state);
                }
            }
        }
        let ahead = if world.around.1 == 0 { Vec::new() } else { self.entries.split_off(self.entries.len() - (world.around.1 as usize).min(self.entries.len())) };
        self.entries.truncate(base);
        self.entries.extend(fresh);
        self.at = (base + now).min(self.entries.len().saturating_sub(1));
        self.entries.extend(ahead);
        if let Some(entry) = self.entries.get_mut(self.at) {
            entry.title = title;
        }
    }
    pub fn is_loading(&self) -> bool {
        self.opening.is_some() || self.page.as_ref().is_some_and(|page| !page.is_loaded())
    }
    /// Адрес для показа: куда идём, а если стоим — где стоим.
    pub fn address(&mut self) -> String {
        match (&self.opening, &mut self.page) {
            (Some(opening), _) if !opening.download => opening.request.url.text(),
            (_, Some(page)) => page.world().url.text(),
            _ => self.entries.get(self.at).map_or(String::new(), |entry| entry.url.clone()),
        }
    }
    /// Название страницы; пока она отдыхает — какое было.
    pub fn title(&mut self) -> String {
        match &mut self.page {
            Some(page) => page.title(),
            None => self.entries.get(self.at).map_or(String::new(), |entry| entry.title.clone()),
        }
    }

    // ───────── Сеть ─────────

    pub fn requests(&mut self) -> Vec<Outgoing> {
        let mut list = Vec::new();
        if let Some(opening) = &mut self.opening
            && opening.sent.is_none()
            && !self.resting
        {
            self.navigation = self.navigation.wrapping_add(1) & MASK;
            let id = NAV | self.navigation;
            opening.sent = Some(id);
            let request = &opening.request;
            list.push(Outgoing { id, url: request.url.clone(), method: request.method.clone(), headers: request.headers.clone(), body: request.body.clone(), kind: Kind::Other, page: true, save: opening.download });
        }
        if let Some(page) = &mut self.page {
            let base = self.base;
            list.extend(page.requests().into_iter().map(|one| Outgoing { id: base.wrapping_add(one.id) & MASK, ..one }));
        }
        list
    }
    /// Номера запросов, ответы на которые больше не нужны.
    pub fn dropped(&mut self) -> Vec<u32> {
        let mut dropped = core::mem::take(&mut self.cancelled);
        if let Some(page) = &mut self.page {
            let base = self.base;
            dropped.extend(page.dropped().into_iter().map(|id| base.wrapping_add(id) & MASK));
        }
        dropped
    }
    /// Ответ оказался файлом, и программа его забрала: страница остаётся прежней.
    pub fn kept(&mut self, id: u32) {
        if self.opening.as_ref().is_some_and(|opening| opening.sent == Some(id)) {
            self.opening = None;
        }
    }
    /// Которая это по счёту страница: у новой номера картинок начинаются заново.
    pub fn round(&self) -> u32 {
        self.number
    }
    /// Скачать по этому адресу файл.
    pub fn save(&mut self, address: &str) {
        if let Some(url) = Url::parse(address, None) {
            self.go(url, Goal::Same, None, true);
        }
    }
    pub fn answer(&mut self, id: u32, answer: Answer) {
        if id & NAV == 0 {
            // Page::answer принимает только номера, оставшиеся в world.waiting.
            if let Some(page) = &mut self.page {
                page.answer(id.wrapping_sub(self.base) & MASK, answer);
            }
            return;
        }
        // Проверяем до take: устаревший ответ не должен снять новый переход.
        if self.opening.as_ref().is_none_or(|opening| opening.sent != Some(id)) { return }
        let mut opening = self.opening.take().unwrap();
        let now = (self.system.now)();
        let next = self.shared.borrow_mut().check(&mut opening.request, &answer, now);
        match next {
            Next::Again => {
                let from = self.page.as_mut().map(|page| page.world().url.clone());
                self.shared.borrow().prepare(&mut opening.request, from.as_ref(), now);
                opening.sent = None;
                self.opening = Some(opening);
            }
            Next::Give => self.arrived(opening, answer),
            Next::Fail => self.arrived(opening, Answer::default()),
        }
    }
    fn arrived(&mut self, opening: Opening, answer: Answer) {
        let url = opening.request.url.clone();
        if matches!(answer.status, 204 | 205) {
            return;
        }
        let kind = answer.header("content-type").unwrap_or("").to_ascii_lowercase();
        let short = kind.split(';').next().unwrap_or("").trim();
        let (html, _, picture) = sort_of(short);
        if answer.status != 0 && (opening.download || is_file(&answer)) {
            self.downloads.push(Download { name: file_name(&url, &answer), url: url.text(), body: answer.body });
            return;
        }
        let may_record = html && answer.status == 200 && opening.request.method == "GET"
            && matches!(url.scheme.as_str(), "http" | "https") && url.user.is_empty() && url.password.is_empty()
            && opening.request.header("authorization").is_none() && !answer.private();
        let back = self.can_travel(-1) || matches!(opening.goal, Goal::Next) && !self.entries.is_empty();
        let (kind, body): (String, Cow<[u8]>) = if answer.status == 0 {
            ("text/html; charset=utf-8".into(), Cow::Owned((self.excuse)(&Excuse { address: &url.text(), why: Some(&answer.reason), back }).into_bytes()))
        } else if html {
            (kind, Cow::Owned(answer.body))
        } else if picture && short != "image/svg+xml" || picture {
            let page = format!("<!doctype html><title>{0}</title><body style=\"margin:0;min-height:100vh;display:grid;place-items:center;background:#0e0e0e\"><img src=\"{1}\" style=\"max-width:100%\">", escaped(&file_name(&url, &answer)), escaped(&url.text()));
            ("text/html; charset=utf-8".into(), Cow::Owned(page.into_bytes()))
        } else {
            let text = decode(&answer.body, Charset::from_type(&kind).unwrap_or_default());
            (String::from("text/html; charset=utf-8"), Cow::Owned(format!("<!doctype html><title>{}</title><pre style=\"white-space:pre-wrap;overflow-wrap:anywhere\">{}</pre>", escaped(&file_name(&url, &Answer::default())), escaped(&text)).into_bytes()))
        };
        self.show(url, opening.goal, &kind, &body);
        self.page.as_mut().unwrap().world().may_record = may_record;
    }
    /// Показать страницу, у которой нет адреса в сети: её текст даёт программа.
    pub fn show_own(&mut self, address: &str, text: &str) {
        if let Some(url) = Url::parse(address, None) {
            self.show(url, if self.entries.is_empty() { Goal::At(0) } else { Goal::Next }, "text/html; charset=utf-8", text.as_bytes());
        }
    }
    fn show(&mut self, url: Url, goal: Goal, kind: &str, body: &[u8]) {
        self.store();
        let referrer = self.page.as_mut().map_or(String::new(), |page| page.world().url.without_hash());
        // Сначала исчезает старая страница и только потом появляется новая: обеим сразу в памяти не поместиться.
        self.stop();
        self.turn();
        self.snapshot = false;
        self.reading = None;
        self.resting = false;
        self.at = match goal {
            Goal::Next => {
                self.entries.truncate(self.at + 1);
                self.entries.push(Entry::default());
                self.entries.len() - 1
            }
            Goal::Same => self.at,
            Goal::At(at) => at,
        };
        if self.entries.len() <= self.at {
            self.entries.resize(self.at + 1, Entry::default());
        }
        let old = matches!(goal, Goal::At(_) | Goal::Same) && self.entries[self.at].url == url.text();
        let entry = &mut self.entries[self.at];
        if !old {
            *entry = Entry::default();
        }
        entry.url = url.text();
        let start = Start {
            url,
            referrer,
            view: self.view,
            memory: self.memory,
            stack: self.stack,
            around: (self.at as u32, (self.entries.len() - self.at - 1) as u32),
            state: self.entries[self.at].state.clone(),
            scroll: self.entries[self.at].scroll,
        };
        let mut page = Page::new(self.shared.clone(), self.system, start);
        page.begin(kind);
        page.feed(body);
        page.close();
        self.page = Some(page);
    }

    // ───────── Очередь дел ─────────

    /// Исполнить одно дело страницы. Ответ — через сколько миллисекунд звать снова.
    pub fn step(&mut self) -> Option<f64> { self.step_observed(|_| {}) }
    pub fn step_observed(&mut self, shortage: impl FnOnce(&Page)) -> Option<f64> {
        let wait = self.page.as_mut().and_then(|page| page.step());
        if let Some(page) = self.page.as_mut() && page.is_short() {
            shortage(page);
            // У длинного списка очередная порция DOM уже в памяти. Сохраняем
            // сам документ и его прокрутку. GC мог убрать коробки, но не scroll.
            // Не вызываем store/is_filling в исчерпанной VM и не раскрываем noscript.
            if self.opening.is_none() && self.reading.is_none() && page.is_loaded() && !page.scripts_off() {
                let w = page.world();
                if w.layout.scroll != (0.0, 0.0) && w.saved_scroll() == w.layout.scroll
                    && w.parser.is_none() && w.leave.is_none() && w.adopted.is_empty()
                {
                    w.want_scroll = None;
                    w.redraw = true;
                    if page.release_scripts() {
                        self.reading = Some(0);
                        return Some(0.0);
                    }
                }
            }
            if self.reopen() {
                return Some(0.0);
            }
            if self.page.as_mut().is_some_and(|page| page.stop_scripts()) {
                return Some(0.0);
            }
            return self.too_big();
        }
        // Мало текста после неудачной загрузки. К уже прочитанной странице эта эвристика
        // неприменима: в галерее могут быть только короткие подписи под картинками.
        if !self.is_reading() && self.page.as_ref().is_some_and(|page| page.scripts_off() && page.is_loaded() && page.is_empty()) {
            return self.too_big();
        }
        let leave = self.page.as_mut().and_then(|page| page.world().leave.take());
        match leave {
            Some(Leave::Open { url, replace, post, reload, download }) => {
                self.store();
                self.go(url, if replace || reload { Goal::Same } else { Goal::Next }, post, download);
                Some(0.0)
            }
            Some(Leave::Travel(steps)) => {
                self.jump(steps);
                Some(0.0)
            }
            None => wait,
        }
    }
    /// Страница не поместилась в память. Вместо неё — объяснение; вся её память при этом возвращается.
    fn too_big(&mut self) -> Option<f64> {
        if let Some(url) = self.entries.get(self.at).and_then(|entry| Url::parse(&entry.url, None)) {
            let back = self.can_travel(-1);
            let text = (self.excuse)(&Excuse { address: &url.text(), why: None, back });
            self.show(url, Goal::Same, "text/html; charset=utf-8", text.as_bytes());
        }
        Some(0.0)
    }
    /// Страница работала, но переросла память: например, сайт сам, без новой загрузки, перешёл в другой раздел, а прежний ещё не убрал.
    /// Тогда открываем тот же адрес с пустой памятью. На экране до этого остаётся прежняя картина. `false` — так уже пробовали недавно
    /// или страница не поместилась ещё при загрузке: заново будет то же самое.
    fn reopen(&mut self) -> bool {
        if self.reading == Some(0) { return false }
        let Some(page) = self.page.as_mut().filter(|page| page.is_loaded()) else { return false };
        let (url, now) = (page.world().url.clone(), (self.system.now)());
        let text = url.text();
        if self.reborn.0 == text && now - self.reborn.1 < REBORN {
            return false;
        }
        self.store();
        self.turn();
        self.reborn = (text, now);
        // Если тем временем уже открывается другая страница, прежняя и не нужна.
        if self.opening.is_none() {
            self.go(url, Goal::Same, None, false);
        }
        true
    }
    pub fn frame(&mut self) -> bool {
        self.page.as_mut().is_some_and(|page| page.frame())
    }
    pub fn resize(&mut self, view: View) {
        self.view = view;
        if let Some(page) = &mut self.page {
            page.resize(view);
        }
    }
}
/// Раньше, чем через столько миллисекунд, одну и ту же страницу заново не открываем: ей не хватает памяти и на это.
const REBORN: f64 = 120_000.0;
/// Что человек набрал в строке адреса. Точка или двоеточие без пробелов — это адрес, остальное решает программа.
pub fn typed(text: &str) -> Option<Url> {
    let text = text.trim();
    if text.is_empty() || text.contains(char::is_whitespace) {
        return None;
    }
    if text.contains("://") || text.starts_with("about:") || text.starts_with("data:") {
        return Url::parse(text, None);
    }
    let host = text.split(['/', '?', '#']).next().unwrap_or("");
    (host.contains('.') || host.contains(':') || host.eq_ignore_ascii_case("localhost")).then(|| Url::parse(&format!("https://{text}"), None))?
}
/// Что в ответе: страница, простой текст, картинка.
fn sort_of(kind: &str) -> (bool, bool, bool) {
    let html = matches!(kind, "" | "text/html" | "application/xhtml+xml");
    let text = kind.starts_with("text/") || kind.ends_with("json") || kind.ends_with("xml") || kind.ends_with("javascript");
    (html, text, kind.starts_with("image/"))
}
/// Показать такой ответ нельзя, его можно только сохранить. Достаточно заголовков.
pub fn is_file(answer: &Answer) -> bool {
    let kind = answer.header("content-type").unwrap_or("").to_ascii_lowercase();
    let attached = answer.header("content-disposition").is_some_and(|text| text.trim_start().to_ascii_lowercase().starts_with("attachment"));
    attached || sort_of(kind.split(';').next().unwrap_or("").trim()) == (false, false, false)
}
/// Как назвать сохранённый файл.
pub fn file_name(url: &Url, answer: &Answer) -> String {
    let named = answer.header("content-disposition").and_then(|text| {
        let (_, name) = text.split_once("filename=")?;
        let name = name.trim_start();
        let name = if let Some(quoted) = name.strip_prefix('"') { quoted.split('"').next()? } else { name.split(';').next()?.trim() };
        Some(String::from(name))
    });
    let name = named.unwrap_or_else(|| crate::url::decode(url.path.rsplit('/').next().unwrap_or(""), false));
    // Имя файла не должно уводить в чужую папку.
    let name: String = name.chars().map(|letter| if letter.is_control() || "\\/:*?\"<>|".contains(letter) { '_' } else { letter }).collect();
    let name = name.trim_matches(['.', ' ']);
    if name.is_empty() { url.get("host") } else { name.into() }
}
pub fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for letter in text.chars() {
        match letter {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            letter => out.push(letter),
        }
    }
    out
}
