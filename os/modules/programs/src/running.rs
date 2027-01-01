//! Приложения, которые сейчас работают, и те, кто ждёт их конца.
use crate::{Crowd, app::App, bytes, put};
use os::{
    Error, FOREVER, Launch, Mutex, Process, Request, Result,
    abi::*,
    alloc::{collections::VecDeque, string::String, vec::Vec},
};

struct Running {
    number: u32,
    process: Process,
    name: String,
    version: u32,
    bundle: String,
    /// Пока приложение работает, его копию из кэша не удаляют.
    copy: Option<Hold>,
}
struct Waiting {
    request: Request,
    number: u32,
    stop: bool,
}
struct State {
    running: Vec<Running>, // по возрастанию номеров: новый номер всегда больше прежних
    ended: VecDeque<(u32, os_exit)>,
    waiting: Vec<Waiting>,
}
static STATE: Mutex<State> = Mutex::new(State { running: Vec::new(), ended: VecDeque::new(), waiting: Vec::new() });
/// Сколько законченных помнить: спросить о конце могут и чуть позже его.
const ENDED: usize = 16;

// ---- Копии, которые сейчас нужны ----

static HELD: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// «Эта копия нужна»: пока такой объект жив, кэш её не тронет.
pub struct Hold(String);
impl Hold {
    pub fn new(path: &str) -> Hold {
        HELD.lock().push(path.into());
        Hold(path.into())
    }
    pub fn path(&self) -> &str {
        &self.0
    }
    /// Сделать что-то с копией, если она никому не нужна. Пока это делается, новых желающих не будет.
    pub fn if_free(path: &str, work: impl FnOnce()) -> bool {
        let held = HELD.lock();
        let free = !held.iter().any(|other| other == path);
        if free {
            work();
        }
        free
    }
}
impl Drop for Hold {
    fn drop(&mut self) {
        let mut held = HELD.lock();
        if let Some(at) = held.iter().position(|other| *other == self.0) {
            held.swap_remove(at);
        }
    }
}

// ---- Запуск ----

/// После своего сбоя служба находит приложения, запущенные раньше.
pub fn adopt() {
    let (mut state, mut after) = (STATE.lock(), 0);
    while let Some(program) = os::next_program(after) {
        after = program.info.process;
        let mut parts = program.place.split('\0');
        let (Some(bundle), Some(copy)) = (parts.next().filter(|path| !path.is_empty()), parts.next()) else { continue };
        let Ok(process) = Process::take(after) else { continue }; // кончилось как раз сейчас
        let copy = copy.strip_suffix("/app").map(Hold::new);
        state.running.push(Running { number: after, process, name: program.name().into(), version: program.info.version, bundle: bundle.into(), copy });
    }
    if !state.running.is_empty() {
        os::info!("found {} running application(s)", state.running.len());
    }
}

/// При повторном запуске «Видео» сообщаем оболочке номер действующего плеера.
pub fn start(app: App, arguments: &[u8]) -> core::result::Result<u32, (Error, u32, String)> {
    let (rights, place) = (app.about.rights(), app.place());
    // Замок держим и во время запуска: программа может кончиться сразу, а поток watch должен найти её в списке.
    let mut state = STATE.lock();
    // У Video.app одна видеоплоскость. Проверка и запуск под одним замком,
    // включая запуск из консоли и копии приложения с другого диска.
    if app.about.name == "video" && let Some(player) = state.running.iter().find(|p| p.name == "video") {
        return Err((Error::EXISTS, player.number, String::new()));
    }
    let (process, number) = Process::launch(&app.image, &Launch { arguments, rights: &rights, place: &place, ..Launch::default() })
        .map_err(|(why, word)| (why, 0, word))?;
    state.running.push(Running { number, process, name: app.about.name, version: app.about.version, bundle: app.bundle, copy: app.copy });
    Ok(number)
}

/// Поток: кто кончился, тех вычеркнуть и сказать об этом ожидающим.
pub fn watch() {
    loop {
        let (id, exit) = match os::wait_any(FOREVER) {
            Ok(done) => done,
            Err(Error::STOPPED) => return,
            Err(why) => {
                os::error!("waiting for applications: {why}");
                return;
            }
        };
        let mut state = STATE.lock();
        let Some(at) = state.running.iter().position(|one| one.process.id() == id) else { continue };
        let gone = state.running.remove(at);
        if state.ended.len() == ENDED {
            state.ended.pop_front();
        }
        state.ended.push_back((gone.number, exit));
        let (told, waiting) = core::mem::take(&mut state.waiting).into_iter().partition(|one| one.number == gone.number);
        state.waiting = waiting;
        drop(state);
        for one in told {
            let _ = answer(one.request, &exit, one.stop);
        }
        drop(gone); // закрывает ручку процесса: память кончившейся программы ядро отдаёт только теперь
    }
}

fn answer(request: Request, exit: &os_exit, stop: bool) -> Result {
    let ret = if stop { [0; 4] } else { [exit.reason, exit.code as u32, exit.address, exit.pc] };
    request.reply(0, ret, &[])
}

// ---- Вопросы ----

/// Дождаться конца; `stop` — самим его и устроить.
pub fn wait(request: Request, number: u32, stop: bool) -> Result {
    let mut state = STATE.lock();
    let Some(at) = state.running.iter().position(|one| one.number == number) else {
        let ended = state.ended.iter().find(|one| one.0 == number).map(|one| one.1);
        drop(state);
        return match ended {
            Some(exit) => answer(request, &exit, stop),
            None => request.refuse(Error::NOT_FOUND),
        };
    };
    if !Crowd::room(&mut state.waiting, request.process(), |one| &one.request) {
        return request.refuse(Error::FULL);
    }
    if stop && let Err(why) = state.running[at].process.kill() {
        return request.refuse(why);
    }
    state.waiting.push(Waiting { request, number, stop });
    Ok(())
}

/// Рассказать о следующем после этого номера.
pub fn next(request: Request, after: u32) -> Result {
    let state = STATE.lock();
    for one in state.running.iter().filter(|one| one.number > after) {
        // Ядро знает, сколько оно занимает сейчас. Не знает — значит, как раз кончилось.
        let Some(program) = os::next_program(one.number - 1).filter(|program| program.info.process == one.number) else { continue };
        let mut view = programs_running {
            number: one.number,
            version: one.version,
            kbytes: program.info.pages * 4,
            threads: program.info.threads,
            seconds: program.info.seconds,
            cached: one.copy.is_some().into(),
            ..Default::default()
        };
        put(&mut view.name, &one.name);
        put(&mut view.app, &one.bundle);
        return request.reply(0, [0; 4], bytes(&view));
    }
    request.refuse(Error::NOT_FOUND)
}

pub fn forget_client(client: u32) {
    let gone: Vec<Waiting> = STATE.lock().waiting.extract_if(.., |one| one.request.client() == client).collect();
    drop(gone); // отвечать уже некому
}
