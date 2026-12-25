//! Служба netserial: консоль и журнал ОС на компьютере, который подключён к той же домашней сети.
//!
//! Плата в Evo стоит без кабеля USB, поэтому для консоли это ещё одна линия, `serial.net` (`abi/serial.h`): что человек
//! набрал на компьютере, приходит сюда, а ответ уходит обратно. Вместе с ним уходит и журнал.
//!
//! КОГО ПУСКАЮТ. Того, кто знает код платы, — тот же, что для обновлений (`update lan on`). Своего кода здесь нет нарочно:
//! кто может поставить на плату любую ОС, тому и консоль открыта, второй код ничего бы не защитил. Приём обновлений
//! выключен — закрыта и консоль; код сменили — разговор обрывается.
//!
//! РАЗГОВОР по TCP, порт `SERIAL_NET_PORT`. Сначала строками:
//!   плата:      vdac4-console 1 / nonce 64 цифры / (пустая строка)      или  error слова
//!   компьютер:  open его-nonce подпись
//!   плата:      welcome подпись — компьютер видит, что и плата знает код;  или  error слова
//! Код по сети не ходит: обе подписи — HMAC от чисел, которые каждый раз новые. Дальше — кадры под шифром (`seal.rs`):
//!   вид (1 байт), длина (2 байта, LE), текст, печать (16 байтов)
//! Виды: 0 — текст консоли в обе стороны; 1 — от компьютера: откуда читать журнал (ниже), от платы: номер журнала,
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
    alloc::{boxed::Box, collections::VecDeque, format, string::String, sync::Arc, vec::Vec},
    clock_us,
    net::{Net, Socket},
    thread,
};
use seal::Way;

mod seal;

os::program!(main);

const TEXT: u8 = 0;
const JOURNAL: u8 = 1;
const ALIVE: u8 = 2;

const FRAME: usize = 4096;
/// Сколько текста консоли ждёт отправки. Компьютер не успевает — лишнее пропадает, как в кабеле, который никто не слушает.
const WAITING: usize = 64 * 1024;
const GREETING: Duration = Duration::from_secs(10);
const SPEAK: Duration = Duration::from_secs(10);
/// Столько тишины — и разговор окончен: компьютер выключили или он ушёл из сети.
const SILENCE: Duration = Duration::from_secs(15);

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
        let _ = welcome(&net, &update, shared, || console.finished()); // служба net запущена заново — откроем порт ещё раз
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

/// Код платы; `None` — приём с компьютеров выключен.
fn code(update: &Service) -> Option<String> {
    let mut text = [0; 64];
    let ask = |text: &mut [u8]| update.call(Call::new(UPDATE_LAN).args([UPDATE_LAN_SHOW, 0, 0, 0]).receive(text));
    let answer = match ask(&mut text) {
        Err(Error::RESTARTED) => ask(&mut text),
        other => other,
    };
    let answer = answer.ok().filter(|answer| answer.ret[0] == 1)?;
    let code = core::str::from_utf8(&text[..answer.size]).ok()?.trim_end_matches('\0');
    (!code.is_empty()).then(|| code.into())
}

/// Принимать компьютеры, по одному. Возвращается, только если с сетью что-то не так.
fn welcome(net: &Net, update: &Service, shared: &'static Shared, stopped: impl Fn() -> bool) -> Result {
    let listener = net.listen(SERIAL_NET_PORT as u16, 2)?;
    while !stopped() {
        match listener.accept(Duration::from_secs(5)) {
            Ok((socket, from)) => {
                let _ = socket.no_delay();
                let socket = Arc::new(socket);
                match greet(&socket, update) {
                    Ok(Some((code, ours, theirs))) => {
                        os::info!("{from}: the console is open");
                        talk(&socket, update, shared, &code, &ours, &theirs);
                        os::info!("{from}: the console is closed");
                    }
                    Ok(None) => os::warn!("{from}: a wrong code"),
                    Err(_) => {}
                }
            }
            Err(Error::TIMEOUT) => {}
            Err(why) => return Err(why),
        }
    }
    Ok(())
}

fn say(socket: &Socket, text: &str) -> Result {
    socket.send(text.as_bytes(), SPEAK)
}
fn line(socket: &Socket) -> Result<String> {
    let (mut text, start) = (Vec::new(), clock_us());
    while text.len() < 200 && clock_us() - start < GREETING.as_micros() as u64 {
        let mut byte = [0]; // по байту: дальше в потоке идут уже кадры
        socket.receive_all(&mut byte, GREETING)?;
        if byte[0] == b'\n' {
            return String::from_utf8(text).map_err(|_| Error::BAD_VALUE);
        }
        text.push(byte[0]);
    }
    Err(Error::TOO_BIG)
}

/// Познакомиться. Возвращает код и оба числа; `None` — компьютер кода не знает.
fn greet(socket: &Socket, update: &Service) -> Result<Option<(String, String, String)>> {
    let Some(code) = code(update) else {
        say(socket, "error the console over the network is closed; on the board run: update lan on\n")?;
        return Err(Error::STOPPED);
    };
    let ours = seal::nonce()?;
    say(socket, &format!("vdac4-console 1\nnonce {ours}\n\n"))?;
    let answer = line(socket)?;
    let mut words = answer.split(' ');
    let (word, theirs, sign) = (words.next(), words.next().unwrap_or(""), words.next().unwrap_or(""));
    let right = seal::hex(&seal::sign(&code, "open", &ours, theirs));
    if word != Some("open") || theirs.len() != 64 || !seal::same(sign.as_bytes(), right.as_bytes()) {
        os::sleep(Duration::from_secs(1)); // перебирать коды будет незачем
        say(socket, "error the code is wrong\n")?;
        return Ok(None);
    }
    say(socket, &format!("welcome {}\n", seal::hex(&seal::sign(&code, "welcome", &ours, theirs))))?;
    Ok(Some((code, ours, theirs.into())))
}

/// Разговор: этот поток слушает компьютер, второй — говорит.
fn talk(socket: &Arc<Socket>, update: &Service, shared: &'static Shared, code: &str, ours: &str, theirs: &str) {
    {
        let mut state = shared.state.lock();
        state.typed.clear();
        state.shown.clear();
        (state.guest, state.journal) = (true, None);
    }
    let over = Arc::new(AtomicBool::new(false));
    let (mut way, out) = (Way::new(code, "to board", ours, theirs), Way::new(code, "from board", ours, theirs));
    let (mine, stop) = (socket.clone(), over.clone());
    if let Ok(speaker) = thread::spawn(16 * 1024, 4, move || {
        let _ = speak(&mine, out, shared, &stop);
        mine.close(); // и слушающий поток узнает, что разговор окончен
    }) {
        let mut checked = clock_us();
        while hear(socket, &mut way, shared).is_ok() {
            if clock_us() - checked > 2_000_000 {
                checked = clock_us();
                if self::code(update).as_deref() != Some(code) {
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
    let mut head = [0; 3];
    socket.receive_all(&mut head, SILENCE)?;
    let size = usize::from(u16::from_le_bytes([head[1], head[2]]));
    if size > FRAME {
        return Err(Error::TOO_BIG);
    }
    let mut body = os::alloc::vec![0; size + seal::SEAL];
    socket.receive_all(&mut body, SILENCE)?;
    let (text, stamp) = body.split_at_mut(size);
    if !way.open(&head, text, stamp) {
        return Err(Error::DENIED);
    }
    match (head[0], &*text) {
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
