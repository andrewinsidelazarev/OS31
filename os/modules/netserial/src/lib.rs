//! Служба netserial: консоль и журнал ОС на компьютере, который подключён к той же домашней сети.
//!
//! Плата в Evo стоит без кабеля USB, поэтому для консоли это ещё одна линия, `serial.net` (`abi/serial.h`): что человек
//! набрал на компьютере, приходит сюда, а ответ уходит обратно. Вместе с ним уходит и журнал.
//!
//! Кого пускают, как знакомятся и чем закрыт разговор — в `modules/common/guest.rs`. Порт — `SERIAL_NET_PORT`.
//! Виды кадров: 0 — текст консоли в обе стороны; 1 — от компьютера: откуда читать журнал (ниже), от платы: номер журнала,
//! место после этой порции (по 4 байта, LE) и сам текст; 2 — «я здесь», раз в несколько секунд.
//!
//! ОТКУДА ЧИТАТЬ ЖУРНАЛ: номер журнала и место, по 4 байта. Компьютер, который уже читал, называет, где остановился, и
//! пропущенное за время перезапуска ему досылают. Номер другой — журнал с самого старого. Номер 0 — только новые строки.
#![no_std]
use core::{
    sync::atomic::{AtomicBool, AtomicU32, Ordering::SeqCst},
    time::Duration,
};
use os::{
    Call, Error, FOREVER, Message, Mutex, Port, Request, Result, Service,
    abi::*,
    alloc::{boxed::Box, collections::VecDeque, sync::Arc, vec::Vec},
    clock_us,
    net::{Net, Socket},
    thread,
};

#[path = "../../common/guest.rs"]
mod guest;
use guest::{ALIVE, FRAME, SPEAK, Talk, Way};

os::program!(main);

const TEXT: u8 = 0;
const JOURNAL: u8 = 1;

/// Сколько текста консоли ждёт отправки. Компьютер не успевает — лишнее пропадает, как в кабеле, который никто не слушает.
const WAITING: usize = 64 * 1024;

#[derive(Default)]
struct State {
    /// Набрано на компьютере, консоль ещё не прочла.
    typed: VecDeque<u8>,
    /// Консоль ждёт клавиш.
    reader: Option<Request>,
    /// Напечатано консолью, компьютеру ещё не ушло.
    shown: Vec<u8>,
    /// Чья это линия: номер связи.
    owner: Option<u32>,
    guest: bool,
    /// Компьютер сказал, откуда читать журнал.
    journal: Option<(u32, u32)>,
}
struct Shared {
    state: Mutex<State>,
    /// Растёт, когда есть что отправить: на нём спит отправляющий.
    news: AtomicU32,
}
impl Shared {
    fn wake(&self) {
        self.news.fetch_add(1, SeqCst);
        let _ = os::wake(&self.news, 1);
    }
}

fn main() -> Result {
    let (net, update) = (Net::open()?, Service::open("update")?);
    let shared: &'static Shared = Box::leak(Box::new(Shared { state: Mutex::new(State::default()), news: AtomicU32::new(0) }));
    let door = Port::serve("serial.net")?;
    let console = thread::spawn(12 * 1024, 4, move || serve(shared, &door))?;
    while !console.finished() {
        let open = |socket: Arc<Socket>, from, guest| {
            os::info!("{from}: the console is open");
            talk(&socket, &update, shared, guest);
            os::info!("{from}: the console is closed");
        };
        let _ = guest::welcome(&net, &update, ("console", SERIAL_NET_PORT), || console.finished(), open); // служба net запущена заново — откроем порт ещё раз
        os::sleep(Duration::from_secs(1));
    }
    Err(Error::STOPPED)
}

// ---- Сторона консоли ----

fn serve(shared: &Shared, door: &Port) {
    let mut buffer = os::alloc::vec![0; SERIAL_BLOCK as usize];
    while let Ok(message) = door.receive(&mut buffer, FOREVER) {
        let (request, data) = match message {
            Message::Request(request, data) => (request, data),
            Message::Gone(client) => {
                let mut state = shared.state.lock();
                if state.owner == Some(client) {
                    (state.owner, state.reader) = (None, None);
                }
                continue;
            }
            Message::Event(_) => continue,
        };
        let mut state = shared.state.lock();
        // Программе эта линия ни к чему, а увидеть она смогла бы всё, что человек набирает.
        if request.kind() == OS_KIND_PROGRAM || state.owner.is_some_and(|owner| owner != request.client()) {
            let _ = request.refuse(Error::DENIED);
            continue;
        }
        state.owner = Some(request.client());
        match request.code() {
            SERIAL_READ => {
                state.reader = Some(request); // прежний, если он был, уже не ждёт
                feed(&mut state);
            }
            SERIAL_WRITE if request.in_size() > data.len() => drop(request.refuse(Error::TOO_BIG)),
            SERIAL_WRITE => {
                if state.guest && state.shown.len() + data.len() <= WAITING {
                    state.shown.extend_from_slice(data);
                    shared.wake();
                }
                let _ = request.reply(0, [0; 4], &[]);
            }
            _ => {}
        }
    }
}
/// Отдать консоли набранное, если она его ждёт.
fn feed(state: &mut State) {
    if state.typed.is_empty() {
        return;
    }
    let Some(request) = state.reader.take() else { return };
    let size = state.typed.len().min(request.out_size());
    if request.given_up() || size == 0 {
        return; // срок её ожидания вышел: клавиши подождут следующего вызова
    }
    let part: Vec<u8> = state.typed.drain(..size).collect();
    let _ = request.reply(0, [0; 4], &part);
}

// ---- Сторона сети ----

/// Разговор: этот поток слушает компьютер, второй — говорит.
fn talk(socket: &Arc<Socket>, update: &Service, shared: &'static Shared, guest: Talk) {
    {
        let mut state = shared.state.lock();
        state.typed.clear();
        state.shown.clear();
        (state.guest, state.journal) = (true, None);
    }
    let over = Arc::new(AtomicBool::new(false));
    let code = guest.code();
    let Talk { mut hears, speaks, .. } = guest;
    let (mine, stop) = (socket.clone(), over.clone());
    if let Ok(speaker) = thread::spawn(16 * 1024, 4, move || {
        let _ = speak(&mine, speaks, shared, &stop);
        mine.close(); // и слушающий поток узнает, что разговор окончен
    }) {
        let mut checked = clock_us();
        while hear(socket, &mut hears, shared).is_ok() {
            if clock_us() - checked > 2_000_000 {
                checked = clock_us();
                if !Talk::valid(&code, update) {
                    break;
                }
            }
        }
        over.store(true, SeqCst);
        socket.close();
        shared.wake();
        speaker.join();
    }
    shared.state.lock().guest = false;
}

/// Принять один кадр от компьютера.
fn hear(socket: &Socket, way: &mut Way, shared: &Shared) -> Result {
    let (kind, text) = way.receive(socket)?;
    match (kind, &*text) {
        (TEXT, text) => {
            for part in text.chunks(256) {
                while shared.state.lock().typed.len() >= FRAME {
                    os::sleep(Duration::from_millis(20)); // вставили длинный текст: пусть консоль дочитает
                }
                let mut state = shared.state.lock();
                state.typed.extend(part);
                feed(&mut state);
            }
        }
        (JOURNAL, &[a, b, c, d, e, f, g, h]) => {
            shared.state.lock().journal = Some((u32::from_le_bytes([a, b, c, d]), u32::from_le_bytes([e, f, g, h])));
            shared.wake();
        }
        _ => {}
    }
    Ok(())
}

/// Отправлять компьютеру текст консоли и журнал, пока разговор не кончится.
fn speak(socket: &Socket, mut way: Way, shared: &Shared, over: &AtomicBool) -> Result {
    let journal = Service::open("journal").ok();
    let read = |from: u32, to: &mut [u8]| journal.as_ref().ok_or(Error::ABSENT)?.call(Call::new(JOURNAL_READ).args([from, 0, 0, 0]).receive(to));
    let (mut place, mut said) = (None, clock_us());
    let mut buffer = os::alloc::vec![0; FRAME / 2]; // в кадре перевод строки станет двумя байтами
    while !over.load(SeqCst) {
        let mark = shared.news.load(SeqCst);
        let (shown, asked) = {
            let mut state = shared.state.lock();
            (core::mem::take(&mut state.shown), state.journal.take())
        };
        for part in shown.chunks(FRAME / 2) {
            socket.send(&way.close(TEXT, &lines(part)), SPEAK)?;
            said = clock_us();
        }
        if let (Some((run, from)), Ok(answer)) = (asked, read(0, &mut [])) {
            let [_, now, end, _] = answer.ret;
            place = Some(match run {
                0 => end,
                _ if run == now => from,
                _ => 0,
            });
        }
        while let Some(from) = place {
            let Ok(answer) = read(from, &mut buffer) else { break };
            let [next, run, ..] = answer.ret;
            place = Some(next);
            if answer.size == 0 || over.load(SeqCst) {
                break;
            }
            let text = [&run.to_le_bytes()[..], &next.to_le_bytes(), &lines(&buffer[..answer.size])].concat();
            socket.send(&way.close(JOURNAL, &text), SPEAK)?;
            said = clock_us();
        }
        if clock_us() - said > 5_000_000 {
            socket.send(&way.close(ALIVE, &[]), SPEAK)?;
            said = clock_us();
        }
        let _ = os::wait(&shared.news, mark, Duration::from_millis(200)); // журнал не будит: его смотрим сами
    }
    Ok(())
}
/// Перевод строки в этой линии — два байта, как и в кабеле.
fn lines(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() + 64);
    for &byte in text {
        if byte == b'\n' {
            out.push(b'\r');
        }
        out.push(byte);
    }
    out
}
