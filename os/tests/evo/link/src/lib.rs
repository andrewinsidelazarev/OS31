//! Канал и приказы службы evo как библиотека для ПК.
//!
//! Это не копия и не модель: те же `channel.rs` и `agent.rs`, что идут в службу. Подменено только то, что вокруг них: время, ожидание и
//! контроллер SPI — функции стенда (bench.py), а на том конце провода — настоящая программа OS.SPG в эмуляторе Z80.
//!
//! Поток на стенде один: пока приказ ждёт ответа Evo, стенд двигает время Evo.
extern crate alloc;
#[path = "../../../../modules/evo/src/agent.rs"]
mod agent;
#[path = "../../../../modules/evo/src/ram_map.rs"]
pub mod ram_map;
#[path = "../../../../modules/evo/src/channel.rs"]
mod channel;

use agent::{Agent, World};
use channel::{Channel, Event, Exchange, Line};
use os::{Level, may_wait};
use std::cell::Cell;
use std::ffi::CString;
use std::fmt;

/// Функции стенда. Порядок тот же, что у `Callbacks` в bench.py.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Calls {
    millis: extern "C" fn() -> u32,
    /// Ждать; `signal` — вернуться раньше, если позвали `raised`.
    wait: extern "C" fn(ms: u32, signal: i32),
    raised: extern "C" fn(),
    log: extern "C" fn(level: i32, text: *const std::ffi::c_char),
    /// Кадр Evo: отдать его службе — `bench_deliver`. Кадр для Evo: отдать его каналу — `bench_send`.
    frame_in: extern "C" fn(code: u8, data: *const u8, size: u32),
    frame_out: extern "C" fn(code: u8, data: *const u8, size: u32),
    put: extern "C" fn(offset: u32, data: *const u8, size: u32),
    send: extern "C" fn(block: *const u8, size: u32) -> i32,
    listen: extern "C" fn(size: u32) -> i32,
    take: extern "C" fn(to: *mut u8, size: u32),
    drop: extern "C" fn(listening: i32) -> i32,
    /// Служба evoinput говорит службе input. Здесь не нужна.
    item: usize,
    /// Ввод и сеанс: их слушает evoinput, она в bench.cpp.
    input: extern "C" fn(data: *const u8, size: u32),
    session: extern "C" fn(),
}

struct Wire(Calls);
impl Line for Wire {
    fn put(&self, offset: usize, data: &[u8]) {
        (self.0.put)(offset as u32, data.as_ptr(), data.len() as u32);
    }
    fn send(&self, block: &[u8]) -> bool {
        (self.0.send)(block.as_ptr(), block.len() as u32) != 0
    }
    fn listen(&self, size: usize) -> bool {
        (self.0.listen)(size as u32) != 0
    }
    fn take(&self, to: &mut [u8]) -> bool {
        (self.0.take)(to.as_mut_ptr(), to.len() as u32);
        true
    }
    fn drop_block(&self) -> bool {
        (self.0.drop)(0) != 0
    }
    fn drop_listen(&self) -> bool {
        (self.0.drop)(1) != 0
    }
}

struct Around {
    calls: Calls,
    rung: Cell<u32>,
    heard: Cell<u32>,
}
impl World for Around {
    fn millis(&self) -> u32 {
        (self.calls.millis)()
    }
    fn send(&self, code: u8, data: &[u8]) -> bool {
        (self.calls.frame_out)(code, data.as_ptr(), data.len() as u32);
        true
    }
    fn input(&self, data: &[u8]) {
        (self.calls.input)(data.as_ptr(), data.len() as u32);
    }
    fn session(&self, _number: u32, _boot_device: u8) {
        (self.calls.session)();
    }
    fn ring(&self) {
        self.rung.set(self.rung.get() + 1);
        (self.calls.raised)();
    }
    fn wait(&self) {
        may_wait();
        if self.rung == self.heard {
            (self.calls.wait)(100, 1);
        }
        self.heard.set(self.rung.get());
    }
    fn print(&self, level: Level, text: fmt::Arguments) {
        let text = CString::new(text.to_string()).unwrap_or_default();
        (self.calls.log)(level as i32, text.as_ptr());
    }
}

/// Обе стороны одной службы.
pub struct Link {
    channel: Channel<Wire>,
    side: Exchange,
    agent: Agent<Around>,
}

/// # Safety
/// Указатели приходят от стенда: `calls` и все `data` живы, пока идёт вызов.
unsafe fn bytes<'a>(data: *const u8, size: u32) -> &'a [u8] {
    if size == 0 { &[] } else { unsafe { std::slice::from_raw_parts(data, size as usize) } }
}
unsafe fn give(from: &[u8], to: *mut u8, capacity: usize) -> usize {
    let size = from.len().min(capacity);
    if size > 0 {
        unsafe { to.copy_from_nonoverlapping(from.as_ptr(), size) };
    }
    size
}

// Стенд однопоточный, но входит сюда повторно: приказ ждёт, а стенд тем временем отдаёт каналу и службе кадры. Поэтому — указатели на
// отдельные части, а не одна ссылка на всё.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn link_new(calls: *const Calls, boot: i32) -> *mut Link {
    let calls = unsafe { *calls };
    let world = Around { calls, rung: Cell::new(0), heard: Cell::new(0) };
    Box::into_raw(Box::new(Link { channel: Channel::new(Wire(calls), boot as u8), side: Exchange::new(), agent: Agent::new(world) }))
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn link_free(link: *mut Link) {
    drop(unsafe { Box::from_raw(link) });
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bench_deliver(link: *const Link, code: u8, data: *const u8, size: u32) {
    unsafe { &(*link).agent }.frame(code, unsafe { bytes(data, size) });
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bench_send(link: *const Link, code: u8, data: *const u8, size: u32) -> i32 {
    unsafe { &(*link).channel }.send(code, unsafe { bytes(data, size) }).into()
}

// ---- канал ----
#[unsafe(no_mangle)]
pub unsafe extern "C" fn channel_begin(link: *const Link) {
    unsafe { &(*link).channel }.begin();
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn channel_turn(link: *mut Link, buffer: *const u8, got: i32, received: u32, sending: i32, listening: i32) {
    let mut event = Event { buffer: [0; 64], got: got != 0, received: received as usize, sending: sending != 0, listening: listening != 0 };
    event.buffer.copy_from_slice(unsafe { bytes(buffer, 64) });
    let (channel, side) = unsafe { (&(*link).channel, &mut (*link).side) };
    let frame_in = channel.line.0.frame_in;
    let agent = unsafe { &(*link).agent };
    side.turn(channel, &event, &mut |code, data| frame_in(code, data.as_ptr(), data.len() as u32), &mut |ask, block| agent.give(ask, block));
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn channel_stats(link: *const Link, out: *mut u32) {
    let (s, lost) = unsafe { ((*link).side.stats, (&(*link).channel).lost_frames()) };
    let all = [s.turns, s.repeats, s.bad, s.blocks, s.bad_blocks, s.gave_up, s.portions, s.bad_portions, s.lost_ends, lost];
    unsafe { out.copy_from_nonoverlapping(all.as_ptr(), all.len()) };
}

// ---- приказы ----
#[unsafe(no_mangle)]
pub unsafe extern "C" fn agent_state(link: *const Link, out: *mut u32) {
    let s = unsafe { &(*link).agent }.session();
    let all = [s.number, s.boot_device.into(), s.version.into(), s.age];
    unsafe { out.copy_from_nonoverlapping(all.as_ptr(), all.len()) };
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn agent_order(
    link: *const Link,
    code: u8,
    data: *const u8,
    size: u32,
    answer: *mut u8,
    capacity: u32,
    got: *mut u32,
    session: u32,
) -> i32 {
    let mut full = Vec::new();
    let result = unsafe { &(*link).agent }.order(code, unsafe { bytes(data, size) }, session, &mut full);
    unsafe { *got = give(&full, answer, capacity as usize) as u32 };
    result.into()
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn agent_read(link: *const Link, device: u8, sector: u32, count: u32, data: *mut u8, session: u32) -> i32 {
    if !agent::disk_device(os::abi::EVO_READ, device.into()) { return os::abi::EVO_E_PARAM as i32; }
    let mut full = Vec::new();
    let result = unsafe { &(*link).agent }.read(device, sector, count, session, &mut full);
    if result == 0 {
        unsafe { give(&full, data, count as usize * 512) };
    }
    result.into()
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn agent_write(link: *const Link, device: u8, sector: u32, count: u32, data: *const u8, session: u32) -> i32 {
    if !agent::disk_device(os::abi::EVO_WRITE, device.into()) { return os::abi::EVO_E_PARAM as i32; }
    let mut full = unsafe { bytes(data, count * 512) }.to_vec();
    unsafe { &(*link).agent }.write(device, sector, &mut full, session).into()
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn agent_store(link: *const Link, device: u8, sector: u32, count: u32, data: *const u8, session: u32) -> i32 {
    let agent = unsafe { &(*link).agent };
    if !agent::disk_device(os::abi::EVO_STORE, device.into()) || count > agent::store_limit(device.into(), agent.session().version.into()) {
        return os::abi::EVO_E_PARAM as i32;
    }
    let mut full = unsafe { bytes(data, count * 512) }.to_vec();
    agent.store(device, sector, &mut full, session).into()
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn agent_stats(link: *const Link, out: *mut u32) {
    let s = unsafe { &(*link).agent }.stats();
    let all = [s.orders, s.repeats, s.timeouts, s.bad_sums, s.stale];
    unsafe { out.copy_from_nonoverlapping(all.as_ptr(), all.len()) };
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn agent_ram_ready(link: *const Link) -> i32 {
    unsafe { &(*link).agent }.ram_ready().into()
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn agent_ram_read(link: *const Link, page: u8, session: u32, data: *mut u8, got: *mut u32) -> i32 {
    let mut full = vec![0xAA; 27]; // следы предыдущей выдачи должны пропасть даже при ошибке
    let result = unsafe { &(*link).agent }.ram_read(page, session, &mut full);
    unsafe { *got = give(&full, data, ram_map::PAGE) as u32 };
    result.into()
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn agent_ram_write(link: *const Link, page: u8, session: u32, data: *const u8, size: u32) -> i32 {
    let mut full = unsafe { bytes(data, size) }.to_vec();
    unsafe { &(*link).agent }.ram_write(page, session, &mut full).into()
}
