//! Служба audio: звук всех программ (`abi/audio.h`).
//!
//! | файл | что в нём |
//! |---|---|
//! | `stream` | поток программы: запас отсчётов, громкость, начало и конец без щелчков |
//! | `even` | нормализатор: тихие и громкие песни — с одной громкостью |
//! | `resample` | пересчёт частоты |
//! | `desk` | пульт: сложить потоки, выбрать выход |
//! | `limiter` | сумма, которая громче предела |
//! | `pump` | поток, который носит звук в ЦАП |
//! | `door` | вызовы программ, человека и выходов |
//!
//! Звук смешивается, когда его просит выход, и ровно столько, сколько он просит: лишней задержки нет.
#![no_std]

mod desk;
mod door;
mod even;
mod limiter;
mod pump;
mod resample;
mod stream;

use core::{
    sync::atomic::{AtomicU32, Ordering::SeqCst},
    time::Duration,
};
use desk::Desk;
use os::{
    Call, Message, Mutex, Port, Result, Service,
    abi::*,
    alloc::{boxed::Box, vec},
    settings::Settings,
    thread,
};

os::program!(main);

/// Общее у двух потоков службы.
pub struct Shared {
    pub desk: Mutex<Desk>,
    /// Растёт, когда поток `pump` должен оглядеться.
    pub bell: AtomicU32,
}
impl Shared {
    pub fn ring(&self) {
        self.bell.fetch_add(1, SeqCst);
        let _ = os::wake(&self.bell, 1);
    }
}

fn main() -> Result {
    let all: &'static Shared = Box::leak(Box::new(Shared { desk: Mutex::new(Desk::new()), bell: AtomicU32::new(0) }));
    let mut memory = door::Memory::load(all, Settings::open()?)?;
    // ЦАП есть не на каждой плате.
    let dac: Option<&'static Service> = Service::open("pcm.dac").ok().map(|dac| &*Box::leak(Box::new(dac)));
    if let Some(dac) = dac {
        let able = dac.call(Call::new(PCM_INFO))?.ret[0];
        let volume = memory.volume("dac", 100);
        all.desk.lock().attach(AUDIO_DAC, able, false, "dac".into(), "DAC".into(), volume, 0, None)?;
    }
    let _pump = thread::spawn(16 * 1024, 10, move || pump::run(all, dac))?;
    let keys = Port::new()?;
    let mut input = door::listen(&keys);
    let door = Port::serve("audio")?;
    let mut buffer = vec![0; AUDIO_WRITE_LIMIT as usize];
    loop {
        let next = all.desk.lock().turn().min(memory.due());
        let job = all.desk.lock().job();
        if core::mem::replace(&mut memory.job, job) != job {
            all.ring();
        }
        let now = os::clock_us();
        let sleep = if next == u64::MAX { os::FOREVER } else { Duration::from_micros(next.saturating_sub(now)) };
        match os::receive_any(&mut buffer, sleep) {
            Ok((_, Message::Request(request, data))) => match door::answer(all, &mut memory, dac, request, data) {
                Ok(()) | Err(os::Error::BAD_HANDLE) => {} // клиент не дождался и ушёл
                Err(why) => os::warn!("an answer was not sent: {why}"),
            },
            Ok((_, Message::Event(event))) => door::key(all, &mut memory, event),
            Ok((port, Message::Gone(client))) if port == door.id() => {
                let mut desk = all.desk.lock();
                desk.watchers.retain(|watcher| watcher.0 != client);
                desk.close(|stream| stream.client != client);
                desk.detach(|output| output.client == client);
            }
            Ok((_, Message::Gone(_))) => input = door::listen(&keys), // служба input запущена заново
            Err(os::Error::TIMEOUT) => {}
            Err(why) => return Err(why),
        }
        if !input {
            input = door::listen(&keys);
        }
        memory.save();
    }
}
