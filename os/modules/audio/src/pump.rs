//! Поток, который носит звук в ЦАП. Темп задаёт сам ЦАП: пока у него нет места, запись ждёт.
//!
//! Выходов нет вовсе — звук идёт в никуда, но с той же скоростью: иначе программа, которая играет, встала бы навсегда.
use crate::{
    Shared,
    desk::{Job, Out},
};
use core::{sync::atomic::Ordering::SeqCst, time::Duration};
use os::{Call, Error, Service, abi::*, alloc::vec};

/// Кадры как байты: так их принимают вызовы.
pub fn bytes(frames: &[Out]) -> &[u8] {
    // Массив целых чисел — это и есть байты подряд, младший первым, как у этого процессора.
    unsafe { core::slice::from_raw_parts(frames.as_ptr().cast(), size_of_val(frames)) }
}

pub fn run(all: &'static Shared, dac: Option<&'static Service>) {
    let mut playing = None; // частота, с которой ЦАП включён
    let mut part = 240;
    let mut due = 0; // когда продолжить тишину
    let mut sound = vec![[0; 2]; part];
    loop {
        let mark = all.bell.load(SeqCst);
        let job = all.desk.lock().job();
        let wanted = if let Job::Dac(_, rate) = job { Some(rate) } else { None };
        if playing != wanted
            && let Some(dac) = dac
        {
            let done = match wanted {
                Some(rate) => dac.call(Call::new(PCM_START).args([rate, 0, 0, 0])),
                None => dac.call(Call::new(PCM_STOP)),
            };
            playing = wanted;
            match done {
                Ok(done) if wanted.is_some() => {
                    part = done.ret[0].clamp(1, 1920) as usize;
                    sound.resize(part, [0; 2]);
                }
                Ok(_) => {}
                Err(why) => broken(all, why),
            }
            continue;
        }
        match job {
            Job::Rest => {
                due = 0;
                let _ = os::wait(&all.bell, mark, os::FOREVER);
            }
            Job::Dac(place, rate) => {
                all.desk.lock().mix(place, &mut sound, None);
                match dac.map(|dac| dac.call(Call::new(PCM_WRITE).send(bytes(&sound)))) {
                    Some(Ok(done)) => all.desk.lock().told(place, os::clock_us() + u64::from(done.ret[0]) * 1_000_000 / u64::from(rate)),
                    Some(Err(why)) => broken(all, why),
                    None => broken(all, Error::ABSENT),
                }
            }
            Job::Nowhere(rate) => {
                sound.resize(240, [0; 2]);
                all.desk.lock().mix(0, &mut sound, None);
                let now = os::clock_us();
                due = if due + 100_000 < now { now } else { due } + 240 * 1_000_000 / u64::from(rate);
                if due > now {
                    let _ = os::wait(&all.bell, mark, Duration::from_micros(due - now));
                }
            }
        }
    }
}

/// ЦАП отказал: убрать его из выходов, а не пробовать без конца.
fn broken(all: &'static Shared, why: Error) {
    os::error!("the DAC does not play: {why}");
    all.desk.lock().detach(|output| output.client == 0);
}
