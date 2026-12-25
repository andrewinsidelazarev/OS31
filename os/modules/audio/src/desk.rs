//! Пульт: все потоки, все выходы и громкости. Здесь потоки складываются в один звук.
//!
//! Один замок на всё: потоков у службы два (главный и `pump`), и держат его недолго — пока смешивается кусок в 5 мс.
use crate::{
    limiter::Limiter,
    resample::{Filter, Frame},
    stream::{FADE, Stream, gain},
};
use os::{
    Error, Result, Sender,
    abi::*,
    alloc::{
        string::String,
        sync::{Arc, Weak},
        vec::Vec,
    },
};

/// Кадр выхода.
pub type Out = [i32; 2];

pub struct Output {
    pub number: u32,
    pub kind: u32,
    /// Постоянное имя: по нему помнится громкость.
    pub id: String,
    pub name: String,
    rates: u32,
    own_volume: bool,
    pub volume: u32,
    pub muted: bool,
    /// Служба, которой он принадлежит. У ЦАП — 0: ему звук носим мы сами.
    pub client: u32,
    pub port: Option<Sender>,
    pub missed: u32,
    /// Просили начать, а он звука не забирает.
    stuck: bool,
}

/// Кому отдавать звук прямо сейчас.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Job {
    /// Играть нечего.
    Rest,
    /// В ЦАП, с этой частотой.
    Dac(u32),
    /// Никуда: выходов нет. Время для программ всё равно идёт.
    Nowhere(u32),
    /// Выход заберёт сам.
    Pulled,
}

const RATES: [(u32, u32); 7] = [
    (32000, PCM_RATE_32000),
    (44100, PCM_RATE_44100),
    (48000, PCM_RATE_48000),
    (88200, PCM_RATE_88200),
    (96000, PCM_RATE_96000),
    (176_400, PCM_RATE_176400),
    (192_000, PCM_RATE_192000),
];
const STREAMS: usize = 32;
const STREAMS_OF_ONE: usize = 8;
const BYTES_OF_ONE: usize = 512 * 1024;
const OUTPUTS: usize = 8;
/// Столько тишины выход ещё держим включённым: между песнями он не должен щёлкать.
const HOLD: u64 = 2_000_000;
/// Столько ждём выход, который не забирает звук.
const STUCK: u64 = 6_000_000;

pub struct Desk {
    pub streams: Vec<Stream>,
    pub outputs: Vec<Output>,
    /// Который выбрал человек: постоянное имя. Пусто — последний появившийся.
    pub chosen: String,
    /// Куда идёт звук; 0 — выходов нет.
    pub current: u32,
    pub programs: Vec<(String, u32)>,
    pub watchers: Vec<(u32, u32, Sender)>,
    /// Выход включён, и вот частота.
    pub rate: Option<u32>,
    count: u32,
    /// Когда последний раз кто-то играл и когда выход последний раз забирал звук.
    played: u64,
    pulled: u64,
    /// Когда прозвучит кадр, который смешают следующим.
    pub heard: u64,
    gain: f32,
    tail: [Frame; FADE],
    limiter: Limiter,
    sum: Vec<Frame>,
    spare: Vec<Frame>,
    filters: Vec<(u32, Weak<Filter>)>,
}

impl Desk {
    pub fn new() -> Desk {
        Desk {
            streams: Vec::new(),
            outputs: Vec::new(),
            chosen: String::new(),
            current: 0,
            programs: Vec::new(),
            watchers: Vec::new(),
            rate: None,
            count: 0,
            played: 0,
            pulled: 0,
            heard: 0,
            gain: 1.0,
            tail: [[0.0; 2]; FADE],
            limiter: Limiter::new(),
            sum: Vec::new(),
            spare: Vec::new(),
            filters: Vec::new(),
        }
    }
    fn next(&mut self) -> u32 {
        self.count += 1;
        self.count
    }

    // ---- Потоки ----

    pub fn open(&mut self, mut stream: Stream) -> Result<(u32, u32)> {
        let own = self.streams.iter().filter(|other| other.process == stream.process);
        if self.streams.len() >= STREAMS || own.clone().count() >= STREAMS_OF_ONE || own.map(Stream::size).sum::<usize>() + stream.size() > BYTES_OF_ONE {
            return Err(Error::FULL);
        }
        stream.number = self.next();
        stream.program = self.programs.iter().find(|known| known.0 == stream.from).map_or(100, |known| known.1);
        let out = (stream.number, stream.frames());
        self.streams.push(stream);
        self.changed();
        Ok(out)
    }
    pub fn stream(&mut self, client: u32, number: u32) -> Result<&mut Stream> {
        self.stream_and_tail(client, number).map(|(stream, _)| stream)
    }
    /// Поток и место для хвостов тех, кого обрывают.
    pub fn stream_and_tail(&mut self, client: u32, number: u32) -> Result<(&mut Stream, &mut [Frame; FADE])> {
        let stream = self.streams.iter_mut().find(|stream| stream.number == number && stream.client == client).ok_or(Error::NOT_FOUND)?;
        Ok((stream, &mut self.tail))
    }
    pub fn close(&mut self, mut keep: impl FnMut(&Stream) -> bool) {
        let mut at = 0;
        while at < self.streams.len() {
            if keep(&self.streams[at]) {
                at += 1;
                continue;
            }
            let mut stream = self.streams.remove(at);
            stream.cut(&mut self.tail);
            stream.refuse();
            self.changed();
        }
    }
    pub fn flush(&mut self, client: u32, number: u32) -> Result {
        let (stream, tail) = self.stream_and_tail(client, number)?;
        stream.cut(tail);
        stream.refuse();
        stream.forget();
        Ok(())
    }
    pub fn pause(&mut self, client: u32, number: u32, stop: bool) -> Result {
        let (stream, tail) = self.stream_and_tail(client, number)?;
        let paused = stream.state == AUDIO_PAUSED;
        if stop && !paused {
            stream.cut(tail);
            stream.state = AUDIO_PAUSED;
        } else if !stop && paused {
            stream.state = AUDIO_WAITS;
        }
        if stop != paused {
            self.changed();
        }
        Ok(())
    }

    // ---- Выходы ----

    pub fn attach(&mut self, kind: u32, rates: u32, own_volume: bool, id: String, name: String, volume: u32, client: u32, port: Option<Sender>) -> Result<u32> {
        if self.outputs.len() >= OUTPUTS {
            return Err(Error::FULL);
        }
        if !RATES.iter().any(|known| known.1 & rates != 0) {
            return Err(Error::BAD_VALUE);
        }
        let number = self.next();
        self.outputs.push(Output { number, kind, id, name, rates, own_volume, volume, muted: false, client, port, missed: 0, stuck: false });
        self.settle();
        self.changed();
        Ok(number)
    }
    pub fn detach(&mut self, mut gone: impl FnMut(&Output) -> bool) -> bool {
        let before = self.outputs.len();
        self.outputs.retain(|output| !gone(output));
        let found = self.outputs.len() != before;
        if found {
            self.settle();
            self.changed();
        }
        found
    }
    pub fn output(&mut self, number: u32) -> Option<&mut Output> {
        let number = if number == 0 { self.current } else { number };
        self.outputs.iter_mut().find(|output| output.number == number)
    }
    fn now_playing(&self) -> Option<&Output> {
        self.outputs.iter().find(|output| output.number == self.current)
    }
    /// Решить, куда идёт звук.
    pub fn settle(&mut self) {
        let good = || self.outputs.iter().filter(|output| !output.stuck);
        let next = good().find(|output| output.id == self.chosen).or_else(|| good().next_back()).map_or(0, |output| output.number);
        if next == self.current {
            return;
        }
        let lost = self.current != 0 && !self.outputs.iter().any(|output| output.number == self.current);
        if self.rate.is_some() {
            self.stop();
        }
        self.current = next;
        for stream in &self.streams {
            if let Some(port) = &stream.events {
                let _ = port.post(AUDIO_EV_MOVED, [stream.number, u32::from(lost), 0, 0]);
            }
        }
        if self.streams.iter().any(|stream| stream.state == AUDIO_PLAYS) {
            self.start();
        }
        self.tell_volume();
    }
    /// Сообщить громкость выходу, который меняет её сам.
    pub fn tell_volume(&self) {
        if let Some(output) = self.now_playing().filter(|output| output.own_volume)
            && let Some(port) = &output.port
        {
            let _ = port.post(AUDIO_EV_VOLUME, [output.number, if output.muted { 0 } else { output.volume }, 0, 0]);
        }
    }

    // ---- Включить и выключить ----

    /// Частота для этих потоков: родная для самого быстрого, если выход её умеет. Тогда пересчитывать нечего.
    fn best_rate(&self) -> u32 {
        let able = self.now_playing().map_or(PCM_RATE_44100 | PCM_RATE_48000, |output| output.rates);
        let wanted = self.streams.iter().filter(|stream| stream.state == AUDIO_PLAYS).map(|stream| stream.rate).max().unwrap_or(48000);
        let list = || RATES.iter().filter(|known| known.1 & able != 0).map(|known| known.0);
        // Нет родной — ближайшая сверху, которая делится на неё без остатка; нет и такой — 48000 или что есть.
        list()
            .find(|&rate| rate == wanted)
            .or_else(|| list().find(|&rate| rate > wanted && rate.is_multiple_of(wanted)))
            .or_else(|| list().find(|&rate| rate == 48000))
            .or_else(|| list().find(|&rate| rate >= wanted))
            .or_else(|| list().next_back())
            .unwrap_or(48000)
    }
    fn start(&mut self) {
        let (rate, now) = (self.best_rate(), os::clock_us());
        self.rate = Some(rate);
        (self.played, self.pulled, self.heard) = (now, now, now);
        self.limiter = Limiter::new();
        if let Some(output) = self.now_playing()
            && let Some(port) = &output.port
        {
            let _ = port.post(AUDIO_EV_START, [output.number, rate, 0, 0]);
        }
    }
    fn stop(&mut self) {
        self.rate = None;
        self.tail = [[0.0; 2]; FADE];
        if let Some(output) = self.now_playing()
            && let Some(port) = &output.port
        {
            let _ = port.post(AUDIO_EV_STOP, [output.number, 0, 0, 0]);
        }
    }
    pub fn job(&self) -> Job {
        match (self.rate, self.now_playing()) {
            (None, _) => Job::Rest,
            (Some(rate), None) => Job::Nowhere(rate),
            (Some(rate), Some(output)) if output.client == 0 => Job::Dac(rate),
            _ => Job::Pulled,
        }
    }
    /// Начать потоки, которым пора, и посмотреть, жив ли выход. Возвращает, когда посмотреть снова.
    pub fn turn(&mut self) -> u64 {
        let now = os::clock_us();
        let mut next = u64::MAX;
        let mut begun = false;
        for stream in &mut self.streams {
            if stream.ready(now) {
                stream.state = AUDIO_PLAYS;
                begun = true;
            } else if let (AUDIO_WAITS, Some(since)) = (stream.state, stream.since) {
                next = next.min(since + Stream::PATIENCE);
            }
            stream.finish(now);
            if !stream.drains.is_empty() && stream.state == AUDIO_WAITS {
                next = next.min(stream.heard.max(now + 1000));
            }
        }
        if begun {
            // Играть начинает один, а выход остался включён после других, с их частотой: переключить.
            let alone = self.streams.iter().filter(|stream| stream.state == AUDIO_PLAYS).all(Stream::fresh);
            if self.rate.is_none() || alone && self.rate != Some(self.best_rate()) && matches!(self.job(), Job::Dac(_) | Job::Nowhere(_)) {
                self.start();
            }
            self.changed();
        }
        if self.job() == Job::Pulled {
            let limit = self.pulled + STUCK;
            if now >= limit {
                let current = self.current;
                if let Some(output) = self.outputs.iter_mut().find(|output| output.number == current) {
                    os::warn!("{} does not take the sound", output.name);
                    output.stuck = true;
                }
                self.settle();
            } else {
                next = next.min(limit);
            }
        }
        next
    }

    // ---- Смешать ----

    fn filter(filters: &mut Vec<(u32, Weak<Filter>)>, step: f32, edge: f32) -> Arc<Filter> {
        let key = step.to_bits();
        if let Some(known) = filters.iter().find(|known| known.0 == key).and_then(|known| known.1.upgrade()) {
            return known;
        }
        filters.retain(|known| known.1.strong_count() > 0);
        let made = Arc::new(Filter::new(step, edge));
        filters.push((key, Arc::downgrade(&made)));
        made
    }
    /// Следующий кусок звука. Прозвучит он через `wait` мкс от этого мига — или сразу за прежним, если `None`.
    pub fn mix(&mut self, out: &mut [Out], wait: Option<u64>) {
        let now = os::clock_us();
        self.turn();
        let Some(rate) = self.rate else { return out.fill([0; 2]) };
        let begin = wait.map_or(self.heard.max(now), |wait| now + wait);
        let end = begin + out.len() as u64 * 1_000_000 / u64::from(rate);
        self.heard = end;
        self.sum.clear();
        self.sum.resize(out.len(), [0.0; 2]);
        for stream in self.streams.iter_mut().filter(|stream| stream.state == AUDIO_PLAYS) {
            stream.tune(rate, |step, edge| Desk::filter(&mut self.filters, step, edge));
            let more = stream.play(&mut self.sum, &mut self.spare);
            stream.heard = end;
            stream.refill(now, end - now);
            if !more {
                stream.dry(now);
            }
            self.played = now;
        }
        for (sum, last) in self.sum.iter_mut().zip(&mut self.tail) {
            *sum = [sum[0] + last[0], sum[1] + last[1]];
            *last = [0.0; 2];
        }
        self.volume();
        self.limiter.pass(&mut self.sum, rate);
        for (out, sum) in out.iter_mut().zip(&self.sum) {
            *out = [(sum[0] * 2_147_483_648.0) as i32, (sum[1] * 2_147_483_648.0) as i32]; // что не помещается, `as` прижимает к краю
        }
        if now > self.played + HOLD {
            self.stop();
        }
    }
    /// Громкость выхода. К новой — плавно.
    fn volume(&mut self) {
        let new = self.now_playing().map_or(1.0, |output| {
            if output.own_volume {
                1.0
            } else if output.muted {
                0.0
            } else {
                gain(output.volume)
            }
        });
        let old = core::mem::replace(&mut self.gain, new);
        if old == 1.0 && new == 1.0 {
            return;
        }
        let slope = (new - old) / self.sum.len().max(1) as f32;
        for (i, frame) in self.sum.iter_mut().enumerate() {
            let gain = old + slope * i as f32;
            *frame = [frame[0] * gain, frame[1] * gain];
        }
    }
    /// Выход пришёл за звуком.
    pub fn pull(&mut self, number: u32, out: &mut [Out], wait: u64) -> Result {
        if let Some(output) = self.outputs.iter_mut().find(|output| output.number == number && output.stuck) {
            output.stuck = false; // ожил
            self.settle();
        }
        if number != self.current || self.rate.is_none() {
            return Err(Error::STOPPED);
        }
        self.pulled = os::clock_us();
        self.mix(out, Some(wait));
        Ok(())
    }

    // ---- Кто следит ----

    pub fn changed(&self) {
        for (_, _, port) in &self.watchers {
            let _ = port.post(AUDIO_EV_CHANGED, [0; 4]);
        }
    }
}
