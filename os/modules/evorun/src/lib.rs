//! Служба evorun: запускает программы ZX Evolution — SPG, hobeta, дискеты TRD и SCL (`abi/evorun.h`).
//!
//! КАК ОНА УСТРОЕНА. Разбор файла превращает его в план — список простых шагов «положить байты», «положить кусок файла», «вызвать
//! распаковщик» (`plan`, `spg`, `hobeta`, `disk`). План исполняет `load` приказами программе OS.SPG. Поэтому новый вид файла — это ещё один
//! разбор, и больше ничего.
//!
//! Код Z80, который едет вместе с программой, лежит в `blobs`. Собирает его evo/z80/build.py из исходников рядом с ним.
//!
//! Потоков два: рабочий читает диски и грузит, главный всегда готов ответить, как идут дела, и остановить загрузку.
#![no_std]
extern crate alloc;

mod disk;
mod hobeta;
mod load;
mod plan;
#[path = "../../common/sha256.rs"]
#[allow(dead_code)] // нарезка на блоки нужна другим хешам службы smb
mod sha256;
mod spg;
mod text;

use alloc::{boxed::Box, collections::VecDeque, string::String, vec};
use core::sync::atomic::Ordering;
use load::{DONE, GOING, STOP, TOTAL};
use os::{Bell, Error, FOREVER, Message, Mutex, Owner, Port, Request, Result, abi::*, bytes_of, evo::Evo, files::Files, thread};

os::program!(main);

const PATH: usize = 1024;
/// Просьбы, до которых рабочий поток ещё не дошёл, и путь каждой.
static WAITING: Mutex<VecDeque<(Request, String)>> = Mutex::new(VecDeque::new());
static BELL: Bell = Bell::new();

fn main() -> Result {
    let (files, evo): (&Files, &Evo) = (Box::leak(Box::new(Files::open()?)), Box::leak(Box::new(Evo::open()?)));
    let port = Port::serve("evorun")?;
    let worker = thread::spawn(24 * 1024, 4, move || work(files, evo))?;
    let mut buffer = vec![0; PATH];
    while !worker.finished() {
        if let Message::Request(request, data) = port.receive(&mut buffer, FOREVER)? {
            let path = core::str::from_utf8(data).ok().filter(|_| request.in_size() == data.len()).map(String::from);
            // Клиент не дождался и ушёл — это его дело, а не ошибка службы.
            let _ = serve(request, path);
        }
    }
    Err(Error::STOPPED)
}

fn serve(request: Request, path: Option<String>) -> Result {
    if !request.has_right("evorun") {
        return request.refuse(Error::DENIED);
    }
    match request.code() {
        EVORUN_LOOK | EVORUN_START => {
            let Some(path) = path.filter(|path| path.starts_with('/')) else { return request.refuse(Error::BAD_VALUE) };
            if request.code() == EVORUN_START {
                let [way, clock, cache, memory] = request.arg()[0].to_le_bytes().map(u32::from);
                if way > EVORUN_BASIC || clock > EVORUN_14_PLUS || cache > 1 || memory > EVORUN_1024K {
                    return request.refuse(Error::BAD_VALUE);
                }
            }
            let mut waiting = WAITING.lock();
            if !Owner::of(&request).may_take(waiting.iter().map(|(request, _)| Owner::of(request)), OS_CALL_LIMIT as usize) {
                drop(waiting);
                return request.refuse(Error::FULL);
            }
            if request.code() == EVORUN_START && GOING.swap(true, Ordering::AcqRel) {
                drop(waiting);
                return request.refuse(Error::BUSY);
            }
            if request.code() == EVORUN_START {
                DONE.store(0, Ordering::Relaxed);
                TOTAL.store(0, Ordering::Relaxed);
                STOP.store(false, Ordering::Relaxed);
            }
            waiting.push_back((request, path));
            drop(waiting);
            BELL.ring();
            Ok(())
        }
        EVORUN_STATE => {
            let [done, total] = [&DONE, &TOTAL].map(|count| count.load(Ordering::Relaxed).div_ceil(1024));
            request.reply(0, [GOING.load(Ordering::Acquire).into(), done, total, 0], &[])
        }
        EVORUN_STOP => {
            STOP.store(true, Ordering::Relaxed);
            request.reply(0, [0; 4], &[])
        }
        _ => request.refuse(Error::NO_OPERATION),
    }
}

/// Рабочий поток: просьбы — по одной.
fn work(files: &Files, evo: &Evo) {
    loop {
        let heard = BELL.count();
        let Some((request, path)) = WAITING.lock().pop_front() else {
            BELL.wait(heard, FOREVER);
            continue;
        };
        let _ = if request.code() == EVORUN_LOOK {
            match load::look(files, evo, &path) {
                Ok(about) => request.reply(0, [0; 4], bytes_of(&[about])),
                Err(error) => request.refuse_with(error, [EVORUN_E_FILE, 0, 0, 0], &[]),
            }
        } else {
            let done = load::start(files, evo, &request, &path);
            GOING.store(false, Ordering::Release);
            match done {
                Ok(()) => request.reply(0, [0; 4], &[]),
                Err(why) => {
                    os::warn!("{path} not started: {}", why.text());
                    request.refuse_with(why.error, [why.why, why.detail, 0, 0], &[])
                }
            }
        };
    }
}
