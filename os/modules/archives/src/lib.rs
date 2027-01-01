//! Служба archives: архив открывается как папка.
//!
//! Программа открывает `/evo/GAMES.ZIP/ELITE/readme.txt`. Диск такого не знает: `GAMES.ZIP` — файл. Тогда служба `files` спрашивает нас
//! (`abi/inside.h`), а мы — службу `formats`, которая умеет распаковывать (`abi/archive.h`):
//!
//! ```text
//!   программа ──▶ files ──inside.h──▶ archives ──archive.h──▶ formats ──codec.h──▶ модуль ZIP, RAR, LHA…
//!                   ▲                                              │
//!                   └────────────── сам файл архива ───────────────┘
//! ```
//! Круга здесь нет: о файле архива служба `files` спрашивает его диск, а у нас и у дисков потоки разные.
//!
//! ОТВЕЧАЕМ СРАЗУ. Готового нет — ждём не дольше `INSIDE_PATIENCE` и говорим «спросите позже». Долгое делают потоки архивов (`pack.rs`), дерево папок —
//! `os::archive::Tree`, распакованные байты — в `flow.rs`.
#![no_std]
mod flow;
mod pack;

use core::time::Duration;
use flow::{Flow, SMALL};
use os::{
    Bell, Error, Message, Port, Request, Result,
    abi::*,
    alloc::{sync::Arc, vec, vec::Vec},
    archive::{Node, Tree},
    files::Files,
    thread::{self, Thread},
};
use pack::{About, Contents, Pack};

os::program!(main);

/// Столько архивов помним сразу. Открытыми служба форматов держит меньше (`ARCHIVE_LIMIT`), но прочитанному архив уже не нужен, и они сменяют друг друга.
const PACKS: usize = 2 * ARCHIVE_LIMIT as usize;
/// Столько помним оглавление, если в архив больше не ходят.
const MEMORY: u64 = 120_000_000;
/// А если диск не знает, когда файл менялся, — столько: его могли заменить другим того же размера.
const SHORT: u64 = 3_000_000;
/// Больше открытых файлов не нужно и самой службе files.
const FLOWS: usize = 256;

/// Столько закрытых файлов оставляем в памяти: программа часто открывает файл, узнаёт, что это, закрывает и открывает снова.
const KEPT: usize = 8;

/// Потоки архивов звонят, когда у них есть новое.
static NEWS: Bell = Bell::new();

struct Known {
    pack: Arc<Pack>,
    thread: Thread<()>,
    used: u64,
}
struct Archives {
    packs: Vec<Known>,
    /// Потоки, которые доделывают последнее.
    leaving: Vec<Thread<()>>,
    /// Последний номер открытого файла.
    last: u32,
}

fn main() -> Result {
    let files = Files::open()?;
    let port = Port::new()?;
    attach(&files, &port)?;
    let mut it = Archives { packs: Vec::new(), leaving: Vec::new(), last: os::clock_us() as u32 };
    let mut buffer = vec![0; 2 * 1024 + 2];
    loop {
        let idle = it.packs.is_empty() && it.leaving.is_empty();
        match port.receive(&mut buffer, if idle { os::FOREVER } else { Duration::from_secs(1) }) {
            Ok(Message::Request(request, data)) => it.answer(request, data),
            // Служба files перезапустилась: номера открытых у нас файлов она забыла.
            Ok(Message::Gone(_)) => {
                for known in &it.packs {
                    known.pack.state.lock().flows.clear();
                    known.pack.wish.ring(); // поток мог спать с открытым архивом, пока его читают: теперь держать его незачем
                }
                attach(&files, &port)?;
            }
            Ok(Message::Event(_)) | Err(_) => {}
        }
        it.tidy();
    }
}
/// Назваться службе files.
fn attach(files: &Files, port: &Port) -> Result {
    let mut tries = 0;
    loop {
        match files.inside(port) {
            Err(Error::RESTARTED) if tries < 50 => {} // это весть о прошлом разе: теперь служба новая
            // Прежнюю нашу связь она ещё не забыла или сама ещё не поднялась.
            Err(Error::EXISTS | Error::ABSENT | Error::STOPPED) if tries < 50 => os::sleep(Duration::from_millis(200)),
            done => return done.map(drop),
        }
        tries += 1;
    }
}

/// Чем ответить; `None` — ещё нечем.
type Reply = Result<Option<[u32; 4]>>;

impl Archives {
    fn answer(&mut self, request: Request, data: &[u8]) {
        let until = os::clock_us() + u64::from(INSIDE_PATIENCE) * 1000;
        loop {
            let heard = NEWS.count();
            let now = os::clock_us();
            let _ = match self.attempt(&request, data) {
                Ok(Some(ret)) => request.reply(0, ret, &[]),
                Err(why) => request.refuse(why),
                Ok(None) if now >= until => request.reply(INSIDE_LATER, [0; 4], &[]),
                Ok(None) => {
                    NEWS.wait(heard, Duration::from_micros(until - now));
                    continue;
                }
            };
            return;
        }
    }
    fn attempt(&mut self, request: &Request, data: &[u8]) -> Reply {
        let [first, low, high, time] = request.arg();
        match request.code() {
            INSIDE_READ => return self.read(request, first, u64::from(high) << 32 | u64::from(low)),
            INSIDE_CLOSE => return self.close(first),
            INSIDE_LIST | INSIDE_LOOK | INSIDE_OPEN => {}
            _ => return Err(Error::NO_OPERATION),
        }
        if request.in_size() > data.len() {
            return Err(Error::BAD_VALUE);
        }
        let text = core::str::from_utf8(data).map_err(|_| Error::BAD_VALUE)?;
        let (path, inside) = text.split_once('\0').ok_or(Error::BAD_VALUE)?;
        let Some((at, tree)) = self.tree(path, [low, high, time])? else { return Ok(None) };
        match request.code() {
            INSIDE_LIST => {
                let (out, next) = tree.list(inside, first, request.out_size())?;
                request.store(0, &out)?;
                Ok(Some([next, 0, 0, 0]))
            }
            INSIDE_LOOK => {
                let node = tree.look(inside).ok_or(Error::NOT_FOUND)?;
                Ok(Some([if node.folder { FILES_IS_FOLDER } else { FILES_IS_FILE }, node.size as u32, (node.size >> 32) as u32, node.modified]))
            }
            _ => self.open(at, tree.look(inside).ok_or(Error::NOT_FOUND)?).map(Some),
        }
    }
    /// Оглавление архива и который он у нас. `None` — ещё читается.
    fn tree(&mut self, path: &str, about: About) -> Result<Option<(usize, Arc<Tree>)>> {
        // Файл с этим именем уже другой: прежний архив забываем вместе с тем, что в нём открыто.
        while let Some(old) = self.packs.iter().position(|known| known.pack.path == path && known.pack.about != about) {
            self.forget(old);
        }
        let now = os::clock_us();
        if let Some(at) = self.packs.iter().position(|known| known.pack.path == path) {
            self.packs[at].used = now;
            let contents = self.packs[at].pack.state.lock().contents.clone();
            return match contents {
                Contents::Opening => Ok(None),
                Contents::Ready(tree) => Ok(Some((at, tree))),
                Contents::Failed(why) => {
                    // «Не архив» запоминаем, а диск или память могли отказать и на миг.
                    if !matches!(why, Error::ABSENT | Error::DENIED) {
                        self.forget(at);
                    }
                    Err(why)
                }
            };
        }
        if self.packs.len() >= PACKS {
            // Место — у того, куда дольше всех не ходили и где ничего не открыто.
            let free = |known: &&Known| known.pack.state.lock().flows.iter().all(|flow| flow.numbers.is_empty());
            let old = self.packs.iter().filter(free).map(|known| known.used).min().ok_or(Error::FULL)?;
            self.packs.iter().position(|known| known.used == old).into_iter().for_each(|old| self.forget(old));
        }
        let pack = Pack::new(path, about);
        let worker = pack.clone();
        let thread = thread::spawn(24 * 1024, 5, move || worker.work(&NEWS))?;
        self.packs.push(Known { pack, thread, used: now });
        Ok(None)
    }
    fn forget(&mut self, at: usize) {
        let Known { pack, thread, .. } = self.packs.remove(at);
        pack.stop();
        self.leaving.push(thread);
    }
    fn open(&mut self, at: usize, node: &Node) -> Result<[u32; 4]> {
        if node.folder {
            return Err(Error::BAD_VALUE);
        }
        if u32::from(node.marks) & ARCHIVE_LOCKED != 0 {
            return Err(Error::DENIED);
        }
        if u32::from(node.marks) & ARCHIVE_UNKNOWN != 0 {
            return Err(Error::NO_OPERATION);
        }
        let mut state = self.packs[at].pack.state.lock();
        if state.flows.len() >= FLOWS {
            return Err(Error::FULL);
        }
        self.last = self.last.wrapping_add(1).max(1);
        let same = state.flows.iter_mut().find(|flow| flow.entry == node.entry && flow.whole);
        match same {
            Some(flow) => flow.numbers.push(self.last),
            None => {
                loop {
                    let closed = || state.flows.iter().filter(|flow| flow.numbers.is_empty());
                    if closed().count() < KEPT && closed().map(|flow| flow.size).sum::<u64>() + node.size <= SMALL {
                        break;
                    }
                    let Some(old) = state.flows.iter().position(|flow| flow.numbers.is_empty()) else { break };
                    state.flows.remove(old);
                }
                let flow = Flow::new(node.entry, node.size).or_else(|_| {
                    // Память держат файлы, которые уже закрыты: они лежат лишь на случай, если понадобятся снова.
                    state.flows.retain(|flow| !flow.numbers.is_empty());
                    Flow::new(node.entry, node.size)
                });
                let mut flow = flow?;
                flow.numbers.push(self.last);
                state.flows.push(flow);
            }
        }
        Ok([self.last, node.size as u32, (node.size >> 32) as u32, 0])
    }
    fn read(&mut self, request: &Request, number: u32, at: u64) -> Reply {
        for known in &mut self.packs {
            let mut state = known.pack.state.lock();
            let Some(flow) = state.flows.iter_mut().find(|flow| flow.numbers.contains(&number)) else { continue };
            known.used = os::clock_us();
            let before = flow.wish();
            let ready = match flow.take(at, request.out_size())? {
                Some(part) => Some([request.store(0, part)? as u32, 0, 0, 0]),
                None => None,
            };
            let more = flow.wish() != before || ready.is_none();
            drop(state);
            if more {
                known.pack.wish.ring();
            }
            return Ok(ready);
        }
        Err(Error::BAD_HANDLE)
    }
    fn close(&mut self, number: u32) -> Reply {
        for known in &mut self.packs {
            let mut state = known.pack.state.lock();
            let Some(flow) = state.flows.iter_mut().find(|flow| flow.numbers.contains(&number)) else { continue };
            flow.numbers.retain(|&one| one != number);
            known.used = os::clock_us();
            drop(state);
            known.pack.wish.ring();
            return Ok(Some([0; 4]));
        }
        Err(Error::BAD_HANDLE)
    }
    /// Забыть архивы, в которые давно не ходят, и проводить потоки, которые закончили.
    fn tidy(&mut self) {
        let now = os::clock_us();
        while let Some(old) = self.packs.iter().position(|known| {
            let memory = if known.pack.about[2] == 0 { SHORT } else { MEMORY };
            now.saturating_sub(known.used) > memory && known.pack.state.lock().flows.iter().all(|flow| flow.numbers.is_empty())
        }) {
            self.forget(old);
        }
        self.leaving.retain(|thread| !thread.finished());
    }
}
