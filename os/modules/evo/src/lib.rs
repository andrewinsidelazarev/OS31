//! Служба evo: принимает приказы других служб и отдаёт их программе OS.SPG на ZX Evolution.
//!
//! Потоков три:
//!   обмен — ждёт записи Evo в буфер SPI и сразу отвечает; он самый важный в службе;
//!   приказы — исполняет их по одному. Звук и часы — раньше дисков: чтению файла лишние миллисекунды не мешают, а музыка без новых
//!     записей замолкает;
//!   главный — принимает вызовы. Он никогда не ждёт Evo, поэтому на вопрос о состоянии ответ приходит всегда.
#![no_std]
extern crate alloc;
mod agent;
mod channel;
mod inputs;

use agent::{Agent, World};
use alloc::{boxed::Box, collections::VecDeque, vec::Vec};
use channel::{Channel, Event, Exchange, FRAME, Line};
use core::{fmt, sync::atomic, time::Duration};
use inputs::Inputs;
use os::{Bell, Call, Error, FOREVER, Level, Message, Mutex, Owner, Port, Request, Result, Service, Watchers, abi::*, thread};

os::program!(main);

static INPUTS: Mutex<Inputs> = Mutex::new(Inputs::new());
/// Кому сообщать о начале и конце сеанса.
static WATCHERS: Mutex<Watchers> = Mutex::new(Watchers::new());
static ORDERS: Queue = Queue { waiting: Mutex::new([VecDeque::new(), VecDeque::new()]), bell: Bell::new() };

/// Провод — драйвер evospi.
struct Wire(Service);
impl Line for Wire {
    fn put(&self, offset: usize, data: &[u8]) {
        let _ = self.0.call(Call::new(EVO_SPI_PUT).args([offset as u32, 0, 0, 0]).send(data));
    }
    fn send(&self, block: &[u8]) -> bool {
        self.0.call(Call::new(EVO_SPI_SEND).send(block)).is_ok()
    }
    fn listen(&self, size: usize) -> bool {
        self.0.call(Call::new(EVO_SPI_LISTEN).args([size as u32, 0, 0, 0])).is_ok()
    }
    fn take(&self, to: &mut [u8]) {
        let _ = self.0.call(Call::new(EVO_SPI_TAKE).receive(to));
    }
    fn drop_block(&self) -> bool {
        self.0.call(Call::new(EVO_SPI_DROP).args([EVO_SPI_SENDING, 0, 0, 0])).is_ok()
    }
    fn drop_listen(&self) -> bool {
        self.0.call(Call::new(EVO_SPI_DROP).args([EVO_SPI_LISTENING, 0, 0, 0])).is_ok()
    }
}

/// Что вокруг приказов: канал, ввод и подписчики.
struct Around {
    channel: &'static Channel<Wire>,
    bell: Bell,
    /// До какого звонка поток приказов уже дошёл.
    heard: atomic::AtomicU32,
}
impl World for Around {
    fn millis(&self) -> u32 {
        (os::clock_us() / 1000) as u32
    }
    fn send(&self, code: u8, data: &[u8]) -> bool {
        self.channel.send(code, data)
    }
    fn input(&self, data: &[u8]) {
        INPUTS.lock().add(data);
    }
    fn session(&self, number: u32, boot_device: u8) {
        INPUTS.lock().add(&[]);
        WATCHERS.lock().tell(EVO_CHANGED, [number, boot_device.into(), 0, 0]);
    }
    fn ring(&self) {
        self.bell.ring();
    }
    fn wait(&self) {
        self.bell.wait(self.heard.load(atomic::Ordering::Relaxed), Duration::from_millis(100));
        self.heard.store(self.bell.count(), atomic::Ordering::Relaxed);
    }
    fn print(&self, level: Level, text: fmt::Arguments) {
        os::print(level, text);
    }
}

/// Поток обмена.
fn exchange(agent: &Agent<Around>) {
    let channel = agent.world.channel;
    let mut side = Exchange::new();
    channel.begin();
    loop {
        let mut buffer = [0; EVO_SPI_BUFFER as usize];
        let Ok(answer) = channel.line.0.call(Call::new(EVO_SPI_WAIT).receive(&mut buffer)) else {
            os::sleep(Duration::from_millis(100));
            continue;
        };
        let [ended, received, open, _] = answer.ret;
        let event = Event {
            buffer,
            got: ended & EVO_SPI_GOT != 0,
            received: received as usize,
            sending: open & EVO_SPI_SENDING != 0,
            listening: open & EVO_SPI_LISTENING != 0,
        };
        side.turn(channel, &event, &mut |code, data| agent.frame(code, data));
    }
}

// ---- Приказы ----

/// Две очереди к Evo: быстрые приказы и приказы дискам. Первая — раньше.
struct Queue {
    waiting: Mutex<[VecDeque<Request>; 2]>,
    bell: Bell,
}
impl Queue {
    /// Своя доля очереди может быть занята: программа бросала вызовы, не дождавшись. Тогда — отказ.
    fn add(&self, request: Request) {
        let slow = request.code() != EVO_ORDER || matches!(request.arg()[0], EVO_ORDER_SYNC | EVO_ORDER_INFO | EVO_ORDER_FETCH);
        let mut waiting = self.waiting.lock();
        let queue = &mut waiting[usize::from(slow)];
        if !Owner::of(&request).may_take(queue.iter().map(Owner::of), OS_CALL_LIMIT as usize) {
            drop(waiting);
            let _ = request.refuse(Error::FULL);
            return;
        }
        queue.push_back(request);
        drop(waiting);
        self.bell.ring();
    }
    fn next(&self) -> Request {
        loop {
            let heard = self.bell.count();
            if let Some(request) = self.waiting.lock().iter_mut().find_map(VecDeque::pop_front) {
                return request;
            }
            self.bell.wait(heard, FOREVER);
        }
    }
}

/// Поток приказов.
fn work(agent: &Agent<Around>) {
    let (mut data, mut answer) = (Vec::new(), Vec::new());
    let mut on_tang = 0; // сеанс, в котором монитор отдан Tang
    loop {
        let request = ORDERS.next();
        answer.clear();
        let _ = match perform(agent, &request, &mut data, &mut answer, &mut on_tang) {
            Ok(0) => {
                let size = answer.len().min(request.out_size());
                request.reply(0, [0; 4], &answer[..size])
            }
            // Отказ с ответом: что успела прочесть Evo до него.
            Ok(result) => {
                let why = if u32::from(result) == EVO_E_PARAM { Error::BAD_VALUE } else { Error::IO };
                let size = answer.len().min(request.out_size());
                request.refuse_with(why, [result.into(), 0, 0, 0], &answer[..size])
            }
            Err(why) => request.refuse(why),
        };
    }
}

/// Исполнить один приказ. Возвращает итог `EVO_...`.
fn perform(agent: &Agent<Around>, request: &Request, data: &mut Vec<u8>, answer: &mut Vec<u8>, on_tang: &mut u32) -> Result<u8> {
    let [what, first, count, session] = request.arg();
    let bytes = if count <= EVO_SECTORS { (count * EVO_SECTOR) as usize } else { 0 };
    if request.code() == EVO_READ {
        if bytes == 0 || request.out_size() < bytes {
            return Err(Error::BAD_VALUE);
        }
        let result = agent.read(what as u8, first, count, session, answer);
        if u32::from(result) != EVO_OK {
            answer.clear();
        }
        return Ok(result);
    }
    if request.in_size() > (EVO_SECTORS * EVO_SECTOR) as usize {
        return Err(Error::TOO_BIG);
    }
    data.resize(request.in_size(), 0);
    let size = request.fetch(0, data)?;
    data.truncate(size);
    if request.code() == EVO_WRITE {
        if bytes == 0 || data.len() != bytes {
            return Err(Error::BAD_VALUE);
        }
        return Ok(agent.write(what as u8, first, data, session));
    }
    let now = agent.session();
    let refused = match what {
        // Текст вернул бы монитор Evo, а Tang, потеряв его, ушла бы из ядра ОС.
        EVO_ORDER_TEXT => *on_tang != 0 && *on_tang == now.number,
        // Прежняя OS.SPG этих приказов не знает и промолчала бы.
        EVO_ORDER_PUT..=EVO_ORDER_START => now.number != 0 && u32::from(now.version) < EVO_PROGRAMS_SINCE,
        _ => false,
    };
    if refused {
        return Ok(EVO_E_ORDER as u8);
    }
    if what == EVO_ORDER_SCREEN {
        *on_tang = if data.first().is_some_and(|&on| on != 0) { now.number } else { 0 };
    }
    let result = agent.order(what as u8, data, first, answer);
    if what == EVO_ORDER_SCREEN && u32::from(result) != EVO_OK {
        *on_tang = 0;
    }
    Ok(result)
}

/// Можно ли это передать. Чтение и запись — своими операциями: их данные идут отдельно.
fn known(request: &Request) -> bool {
    let what = request.arg()[0];
    if request.code() == EVO_ORDER {
        (EVO_ORDER_SYNC..=EVO_ORDER_START).contains(&what) && request.in_size() < FRAME
    } else {
        what < EVO_DEVICES && what != EVO_SERIAL
    }
}

// ---- Вызовы ----

fn main() -> Result {
    let wire = Wire(Service::open("evo.spi")?);
    let now = os::clock_us();
    let channel = Box::leak(Box::new(Channel::new(wire, (now ^ now >> 8) as u8))); // работают, пока работает служба
    let agent: &'static Agent<Around> = Box::leak(Box::new(Agent::new(Around { channel, bell: Bell::new(), heard: atomic::AtomicU32::new(0) })));
    let port = Port::serve("evo")?;
    let _threads = (thread::spawn(8192, 10, move || exchange(agent))?, thread::spawn(8192, 8, move || work(agent))?);
    loop {
        let mut request = match port.receive(&mut [], FOREVER) {
            Ok(Message::Request(request, _)) => request,
            Ok(Message::Gone(client)) => {
                INPUTS.lock().forget(client);
                WATCHERS.lock().gone(client);
                continue;
            }
            _ => continue,
        };
        let _ = match request.code() {
            EVO_STATE => {
                let now = agent.session();
                request.reply(0, [now.number, now.boot_device.into(), now.version.into(), now.age], &[])
            }
            EVO_WATCH => {
                let added = WATCHERS.lock().add(&mut request);
                match added {
                    Ok(()) => request.reply(0, [0; 4], &[]),
                    Err(why) => request.refuse(why),
                }
            }
            EVO_ORDER | EVO_READ | EVO_WRITE | EVO_INPUT if !request.has_right("evo") => request.refuse(Error::DENIED),
            EVO_INPUT => {
                INPUTS.lock().ask(request);
                Ok(())
            }
            EVO_ORDER | EVO_READ | EVO_WRITE => {
                if known(&request) {
                    ORDERS.add(request);
                    Ok(())
                } else {
                    request.refuse(Error::BAD_VALUE)
                }
            }
            _ => Ok(()), // такой операции нет: ответит drop
        };
    }
}
