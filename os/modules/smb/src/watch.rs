//! Слежка за папками: Проводник просит сказать, когда в открытой папке что-то изменится, и сам обновляет окно.
//!
//! Видны перемены, которые сделали клиенты SMB. О переменах, сделанных самой ОС или по FTP, Проводник узнает по F5.
use crate::{
    outbox::Later,
    share::Guest,
    tree::{Node, key_of},
    wire::*,
};
use os::{
    Mutex,
    alloc::{string::String, sync::Arc, vec::Vec},
};

pub const ADDED: u32 = 1;
pub const REMOVED: u32 = 2;
pub const MODIFIED: u32 = 3;
pub const OLD_NAME: u32 = 4;
pub const NEW_NAME: u32 = 5;

/// Столько событий помним между двумя вопросами клиента. Больше — пусть перечитает папку целиком.
const LIMIT: usize = 200;

/// Слежка живёт от первого вопроса до закрытия папки: событие между двумя вопросами не потеряется.
pub struct Watch {
    node: Arc<Node>,
    /// И за всем, что внутри вложенных папок.
    deep: bool,
    filter: u32,
    state: Mutex<State>,
}
struct State {
    question: Option<(Later, usize)>,
    events: Vec<(u32, String)>,
    lost: bool,
}

static WATCHES: Mutex<Vec<Arc<Watch>>> = Mutex::new(Vec::new());

impl Watch {
    pub fn new(node: Arc<Node>, deep: bool, filter: u32) -> Arc<Watch> {
        let watch = Arc::new(Watch { node, deep, filter, state: Mutex::new(State { question: None, events: Vec::new(), lost: false }) });
        WATCHES.lock().push(watch.clone());
        watch
    }
    /// Клиент спросил: что нового? `room` — сколько байтов он готов принять.
    pub fn ask(&self, later: Later, room: usize) {
        let mut state = self.state.lock();
        if let Some((older, _)) = state.question.replace((later, room)) {
            older.answer(CANCELLED, &[]);
        }
        state.answer();
    }
    /// Папку закрыли.
    pub fn end(self: &Arc<Self>) {
        WATCHES.lock().retain(|other| !Arc::ptr_eq(other, self));
        self.finish(NOTIFY_CLEANUP);
    }
    fn finish(&self, status: u32) {
        if let Some((later, _)) = self.state.lock().question.take() {
            later.answer(status, &[]);
        }
    }
    /// Клиент передумал ждать.
    pub fn cancel(&self, which: impl Fn(&Later) -> bool) {
        if self.state.lock().question.as_ref().is_some_and(|(later, _)| which(later)) {
            self.finish(CANCELLED);
        }
    }
}
impl State {
    fn answer(&mut self) {
        if self.events.is_empty() && !self.lost {
            return;
        }
        let Some((later, room)) = self.question.take() else { return };
        let mut body = Vec::from([9, 0, 72, 0, 0, 0, 0, 0]);
        let mut last = 0;
        for (action, name) in core::mem::take(&mut self.events) {
            body.align(8, 4);
            if last > 0 {
                let step = (body.len() - last) as u32;
                body.set32(last, step);
            }
            last = body.len();
            body.p32(0);
            body.p32(action);
            body.p32(name.encode_utf16().count() as u32 * 2);
            body.text(&name);
        }
        let size = body.len() - 8;
        if core::mem::take(&mut self.lost) || size > room {
            later.answer(NOTIFY_ENUM_DIR, &[9, 0, 0, 0, 0, 0, 0, 0, 0]);
        } else {
            body.set32(4, size as u32);
            later.answer(SUCCESS, &body);
        }
    }
}

/// Случилось вот что: вид, полный путь, папка ли это. Зовут, держа таблицу открытых файлов, а узлы папок не держа.
pub fn tell(events: &[(u32, &str, bool)]) {
    for watch in WATCHES.lock().iter() {
        let top = key_of(&watch.node.path());
        let depth = top.matches('/').count();
        let mut state = watch.state.lock();
        for &(action, path, folder) in events {
            let Some((above, inside)) = path.match_indices('/').nth(depth).map(|(at, _)| (&path[..at], &path[at + 1..])) else { continue };
            if key_of(above) != top {
                continue;
            }
            // Фильтр: 1 — имена файлов, 2 — имена папок, 0x1C — признаки, размер, время.
            let wanted = if action == MODIFIED {
                0x1C
            } else if folder {
                2
            } else {
                1
            };
            if watch.filter & wanted == 0 || !watch.deep && inside.contains('/') {
                continue;
            }
            if state.events.len() < LIMIT { state.events.push((action, inside.replace('/', "\\"))) } else { state.lost = true }
        }
        state.answer();
    }
}
/// Папку удаляют: кто за ней следит, должен её закрыть — иначе она так и останется.
pub fn doomed(node: &Arc<Node>) {
    WATCHES.lock().iter().filter(|watch| Arc::ptr_eq(&watch.node, node)).for_each(|watch| watch.finish(DELETE_PENDING));
}
/// Клиент пропал: отвечать некому.
pub fn forget(guest: &Arc<Guest>) {
    for watch in WATCHES.lock().iter() {
        let mut state = watch.state.lock();
        if state.question.as_ref().is_some_and(|(later, _)| Arc::ptr_eq(&later.guest, guest)) {
            state.question = None;
        }
    }
}
