//! Общее у служб ftp и smb: кого пускать, что только читать, приём соединений.
//!
//! ПОТОКИ. Главный принимает соединения. Каждому гостю — свой поток: медленный не задерживает остальных. Ещё один поток
//! следит за настройками и отвечает на вопросы консоли (`abi/share.h`).
//!
//! ИМЯ И ПАРОЛЬ — настройки `<служба>.user` и `<служба>.password`. Пароля нет — порт закрыт. Сменились — всех, кто
//! вошёл по прежним, отключаем: на то их и меняли.
use core::{
    sync::atomic::{AtomicBool, AtomicU32, Ordering::SeqCst},
    time::Duration,
};
use os::{
    Error, FOREVER, Message, Mutex, Port, Request, Result,
    abi::*,
    alloc::{boxed::Box, format, string::String, sync::Arc, vec::Vec},
    clock_us,
    files::Files,
    net::{Address, Net, Socket},
    settings::Settings,
    thread::{self, Thread},
};

#[derive(PartialEq, Eq)]
pub struct Account {
    pub user: String,
    pub password: String,
}

/// Кто подключился и всё, что его потоку нужно.
pub struct Guest {
    pub socket: Socket,
    pub from: Address,
    pub account: Arc<Account>,
    pub net: Net,
    pub files: &'static Files,
    pub guard: &'static Guard,
    since: u64,
    inside: AtomicBool,
    /// Ушёл; поток его уберут при следующем госте.
    gone: AtomicBool,
}
impl Guest {
    /// Имя и пароль верны.
    pub fn enter(&self) {
        self.guard.forget(self.from);
        self.inside.store(true, SeqCst);
    }
}

// ---- Кто подбирает пароль ----

/// Помнит, кто ошибался. Первые ошибки бесплатны: Windows сначала сама пробует имя и пароль, с которыми вошли в неё.
/// Дальше каждая попытка стоит двух секунд — перебор теряет смысл. Адресов в домашней сети можно взять сколько угодно, поэтому считаем и всех вместе:
/// ошибок набралось много — ждут и новые адреса.
pub struct Guard(Mutex<Vec<(Address, u32, u64)>>);
impl Guard {
    const FREE: u32 = 5;
    const FORGET: u64 = 600_000_000; // микросекунд: десять минут
    const LIMIT: usize = 32;
    /// Столько ошибок со всех адресов — и ждать приходится каждому, кто ошибся.
    const FREE_ALL: u32 = 20;

    /// Имя или пароль неверны. Возвращает, сколько подождать с ответом.
    pub fn failed(&self, from: Address) -> Duration {
        let (mut list, now) = (self.0.lock(), clock_us());
        list.retain(|seen| now - seen.2 < Guard::FORGET);
        if !list.iter().any(|seen| seen.0.ip == from.ip) {
            // Мест больше нет — уходит тот, кто ошибался меньше других: иначе, меняя адреса, свои ошибки стирали бы.
            if list.len() == Guard::LIMIT
                && let Some(least) = (0..list.len()).min_by_key(|&at| (list[at].1, list[at].2))
            {
                list.remove(least);
            }
            list.push((from, 0, now));
        }
        let all: u32 = list.iter().map(|seen| seen.1).sum();
        let Some(seen) = list.iter_mut().find(|seen| seen.0.ip == from.ip) else { return Duration::ZERO };
        (seen.1, seen.2) = (seen.1 + 1, now);
        if seen.1 == 1 || seen.1.is_multiple_of(Guard::FREE) {
            os::warn!("{from}: wrong name or password, {} in a row", seen.1);
        }
        if seen.1 > Guard::FREE || all >= Guard::FREE_ALL { Duration::from_secs(2) } else { Duration::ZERO }
    }
    fn forget(&self, from: Address) {
        self.0.lock().retain(|seen| seen.0.ip != from.ip);
    }
}

/// Сравнить так, чтобы по времени ответа нельзя было угадать, сколько первых букв совпало.
pub fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |all, (x, y)| all | (x ^ y)) == 0
}

// ---- Тома ----

/// Подходит ли имя под маску с «*» и «?». Большие и малые буквы равны.
pub fn fits(mask: &str, name: &str) -> bool {
    let (mask, name): (Vec<char>, Vec<char>) = (mask.chars().flat_map(char::to_lowercase).collect(), name.chars().flat_map(char::to_lowercase).collect());
    let (mut m, mut n, mut back) = (0, 0, None);
    while n < name.len() {
        match mask.get(m) {
            Some('*') => {
                back = Some((m, n)); // сперва «*» — это ничего; не выйдет — вернёмся и отдадим ей ещё букву
                m += 1;
            }
            Some(&c) if c == '?' || c == name[n] => (m, n) = (m + 1, n + 1),
            _ => match back {
                Some((star, from)) => {
                    (m, n) = (star + 1, from + 1);
                    back = Some((star, from + 1));
                }
                None => return false,
            },
        }
    }
    mask[m..].iter().all(|&c| c == '*')
}

/// Виден ли диск самой ОС в списке дисков. Не виден — его всё равно откроют по имени.
pub fn system_shown() -> bool {
    Settings::open().and_then(|settings| settings.get("explorer.system")).is_ok_and(|value| value == "yes")
}
/// Диск самой ОС по сети только читают: испортить её файлы чужой программе нельзя.
pub fn is_system(volume: &str) -> bool {
    volume == "sys"
}

// ---- Приём соединений ----

struct State {
    phase: u32,
    listener: Option<Arc<Socket>>,
    guests: Vec<Arc<Guest>>,
}
struct Shared {
    state: Mutex<State>,
    /// Растёт, когда меняются настройки: на нём главный поток спит, пока пароля нет.
    changes: AtomicU32,
}

impl Shared {
    /// Разбудить главный поток: пусть прочтёт настройки заново.
    fn changed(&self) {
        self.changes.fetch_add(1, SeqCst);
        let _ = os::wake(&self.changes, 1);
        let mut state = self.state.lock();
        if let Some(listener) = state.listener.take() {
            state.phase = SHARE_WAITS; // «открыто» было про прежние настройки
            listener.close();
        }
    }
}

fn account(settings: &Settings, name: &str) -> Option<Arc<Account>> {
    let get = |what| {
        let key = format!("{name}.{what}");
        let first = settings.get(&key);
        if first == Err(Error::RESTARTED) { settings.get(&key) } else { first }
    };
    if get("open").is_ok_and(|open| open == "no") {
        return None; // закрыли на время: имя и пароль помним
    }
    let (user, password) = (get("user").ok()?, get("password").ok()?);
    (!user.is_empty() && !password.is_empty()).then(|| Arc::new(Account { user, password }))
}

/// Как служба принимает гостей.
pub struct Rules {
    /// Имя службы — оно же начало её настроек.
    pub name: &'static str,
    pub interface: &'static str,
    pub port: u16,
    pub guests: usize,
    pub stack: usize,
    /// Разговор с гостем: кончился — соединение закрывается.
    pub talk: fn(&Arc<Guest>),
    /// Гостей уже слишком много.
    pub crowded: fn(&Socket),
    /// Доступ открыли (`true`) или закрыли. Служба может держать рядом с портом что-то своё: smb, пока доступ
    /// открыт, отвечает на имя NetBIOS.
    pub open: fn(bool),
}

/// Работа службы; возвращается только с ошибкой.
pub fn serve(rules: &'static Rules) -> Result {
    let settings = Settings::open()?;
    let files: &'static Files = Box::leak(Box::new(Files::open()?));
    let guard: &'static Guard = Box::leak(Box::new(Guard(Mutex::new(Vec::new()))));
    let net = Net::open()?;
    let shared: &'static Shared =
        Box::leak(Box::new(Shared { state: Mutex::new(State { phase: SHARE_OFF, listener: None, guests: Vec::new() }), changes: AtomicU32::new(0) }));
    let door = Port::serve(rules.interface)?;
    let news = Port::new()?;
    let watching = settings.watch(&format!("{}.", rules.name), &news).is_ok(); // следить — раньше, чем прочесть в первый раз
    let watcher = thread::spawn(12 * 1024, 4, move || watch(rules, shared, &door, &news, watching))?;
    let mut threads: Vec<(Arc<Guest>, Thread<()>)> = Vec::new();
    let (mut known, mut failures) = (None::<Arc<Account>>, 0);
    while !watcher.finished() {
        let seen = shared.changes.load(SeqCst);
        let fresh = account(&settings, rules.name);
        if fresh != known {
            threads.iter().for_each(|(guest, _)| guest.socket.close());
            threads.clear(); // дождаться, пока потоки кончатся
            leave(shared, &mut threads);
            os::info!("{}", if fresh.is_some() { "open to the local network" } else { "closed: no password is set" });
            known = fresh;
        }
        let Some(account) = &known else {
            shared.state.lock().phase = SHARE_OFF;
            (rules.open)(false);
            let _ = os::wait(&shared.changes, seen, FOREVER);
            continue;
        };
        let listener = match net.listen(rules.port, 8) {
            Ok(socket) => Arc::new(socket),
            Err(why) => {
                failures += 1;
                if failures == 3 {
                    os::warn!("port {} cannot be opened: {why}", rules.port);
                }
                shared.state.lock().phase = SHARE_WAITS;
                let _ = os::wait(&shared.changes, seen, Duration::from_secs(1));
                continue;
            }
        };
        failures = 0;
        {
            // Пока готовились, настройки могли смениться, а закрывать наблюдателю было ещё нечего.
            let mut state = shared.state.lock();
            if shared.changes.load(SeqCst) != seen {
                continue;
            }
            (state.phase, state.listener) = (SHARE_ON, Some(listener.clone()));
        }
        (rules.open)(true);
        while shared.changes.load(SeqCst) == seen {
            let came = listener.accept(Duration::from_secs(30));
            leave(shared, &mut threads);
            match came {
                Ok((socket, _)) if threads.len() >= rules.guests => (rules.crowded)(&socket),
                Ok((socket, from)) => {
                    let _ = socket.no_delay().and_then(|()| socket.keep_alive(60));
                    let guest = Arc::new(Guest {
                        socket,
                        from,
                        account: account.clone(),
                        net: net.clone(),
                        files,
                        guard,
                        since: clock_us(),
                        inside: AtomicBool::new(false),
                        gone: AtomicBool::new(false),
                    });
                    shared.state.lock().guests.push(guest.clone());
                    let mine = guest.clone();
                    let work = move || {
                        (rules.talk)(&mine);
                        mine.socket.close();
                        mine.gone.store(true, SeqCst);
                    };
                    match thread::spawn(rules.stack, 4, work) {
                        Ok(thread) => threads.push((guest, thread)),
                        Err(why) => os::warn!("no thread for a guest: {why}"),
                    }
                }
                Err(Error::TIMEOUT) => {}
                Err(_) => break, // сокет закрыл наблюдатель, или служба net запущена заново
            }
        }
        leave(shared, &mut threads);
        (rules.open)(false);
        let mut state = shared.state.lock();
        (state.phase, state.listener) = (SHARE_WAITS, None);
    }
    Err(Error::STOPPED)
}

/// Убрать тех, чьи потоки закончились.
fn leave(shared: &Shared, threads: &mut Vec<(Arc<Guest>, Thread<()>)>) {
    threads.retain(|(_, thread)| !thread.finished());
    shared.state.lock().guests.retain(|guest| threads.iter().any(|(other, _)| Arc::ptr_eq(guest, other)));
}

/// Поток-наблюдатель: перемены настроек и вопросы консоли.
fn watch(rules: &Rules, shared: &Shared, door: &Port, news: &Port, mut watching: bool) {
    let Ok(settings) = Settings::open() else { return };
    let mine = format!("{}.", rules.name);
    loop {
        if !watching && settings.watch(&mine, news).is_ok() {
            watching = true;
            shared.changed(); // что-то могло смениться раньше, чем мы начали следить
        }
        match os::receive_any(&mut [], if watching { FOREVER } else { Duration::from_millis(200) }) {
            Ok((port, Message::Request(request, _))) if port == door.id() => {
                // Спросивший мог только что сменить пароль. Служба настроек сообщает о переменах раньше, чем отвечает ему,
                // так что весть уже здесь: сперва она, потом ответ.
                while let Ok(message) = news.receive(&mut [], Duration::ZERO) {
                    match message {
                        Message::Gone(_) => watching = false,
                        _ => shared.changed(),
                    }
                }
                answer(request, rules, &shared.state.lock());
            }
            Ok((port, Message::Event(_))) if port == news.id() => shared.changed(),
            Ok((port, Message::Gone(_))) if port == news.id() => watching = false, // служба settings упала: попросить её ещё раз
            _ => {}
        }
    }
}

fn answer(request: Request, rules: &Rules, state: &State) {
    let mut here = state.guests.iter().filter(|guest| !guest.gone.load(SeqCst));
    let _ = match request.code() {
        SHARE_STATE => request.reply(0, [state.phase, rules.port.into(), here.count() as u32, 0], &[]),
        SHARE_GUEST => match here.nth(request.arg()[0] as usize) {
            Some(guest) => {
                let seconds = (clock_us() - guest.since) / 1_000_000;
                request.reply(0, [u32::from_le_bytes(guest.from.ip), seconds as u32, guest.inside.load(SeqCst).into(), 0], &[])
            }
            None => request.refuse(Error::NOT_FOUND),
        },
        _ => request.refuse(Error::NO_OPERATION),
    };
}
