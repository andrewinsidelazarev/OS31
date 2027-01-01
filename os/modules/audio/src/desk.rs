//! Пульт: все потоки, все выходы и громкости. Здесь потоки складываются в один звук — для каждого выхода свой.
//!
//! Обычно всё идёт на один выход, его выбрал человек. Но программа может попросить свой: музыка играет в наушниках, а звуки системы — в
//! колонках. Тогда играют два выхода сразу, у каждого своя частота и своё время. Всё это лежит в `Lane`.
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

/// Смешивание для одного выхода.
struct Lane {
    /// Выход включён, и вот частота.
    rate: Option<u32>,
    /// Когда здесь последний раз кто-то играл и когда выход последний раз забирал звук.
    played: u64,
    pulled: u64,
    /// Когда прозвучит кадр, который смешают следующим.
    heard: u64,
    gain: f32,
    tail: [Frame; FADE],
    limiter: Limiter,
}
impl Lane {
    fn new() -> Lane {
        Lane { rate: None, played: 0, pulled: 0, heard: 0, gain: 1.0, tail: [[0.0; 2]; FADE], limiter: Limiter::new() }
    }
}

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
    lane: Lane,
}
impl Output {
    pub fn rate(&self) -> u32 {
        self.lane.rate.unwrap_or(0)
    }
}

/// Что сейчас носить потоку `pump`. Остальные выходы забирают звук сами.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Job {
    /// Нечего.
    Rest,
    /// В ЦАП: номер выхода и частота.
    Dac(u32, u32),
    /// Никуда: выходов нет. Время для программ всё равно идёт.
    Nowhere(u32),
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
const BYTES_OF_ONE: usize = 1024 * 1024;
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
    /// Куда идёт звук ОС; 0 — выходов нет.
    pub current: u32,
    pub programs: Vec<(String, u32)>,
    pub watchers: Vec<(u32, u32, Sender)>,
    count: u32,
    /// Вместо выхода, когда их нет.
    nowhere: Lane,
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
            count: 0,
            nowhere: Lane::new(),
            sum: Vec::new(),
            spare: Vec::new(),
            filters: Vec::new(),
        }
    }
    fn next(&mut self) -> u32 {
        self.count += 1;
        self.count
    }
    /// Смешивание выхода с этим номером. Просит только поля, а не весь пульт: потоки в это время нужны тоже.
    fn lane<'a>(outputs: &'a mut [Output], nowhere: &'a mut Lane, place: u32) -> Option<&'a mut Lane> {
        if place == 0 { Some(nowhere) } else { outputs.iter_mut().find(|output| output.number == place).map(|output| &mut output.lane) }
    }
    fn lane_at(&mut self, place: u32) -> Option<&mut Lane> {
        Desk::lane(&mut self.outputs, &mut self.nowhere, place)
    }

    // ---- Потоки ----

    pub fn open(&mut self, mut stream: Stream) -> Result<(u32, u32)> {
        let own = self.streams.iter().filter(|other| other.process == stream.process);
        if self.streams.len() >= STREAMS || own.clone().count() >= STREAMS_OF_ONE || own.map(Stream::size).sum::<usize>() + stream.size() > BYTES_OF_ONE {
            return Err(Error::FULL);
        }
        stream.number = self.next();
        stream.program = self.programs.iter().find(|known| known.0 == stream.from).map_or(100, |known| known.1);
        stream.place = self.current;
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
        let lane = Desk::lane(&mut self.outputs, &mut self.nowhere, stream.place).ok_or(Error::NOT_FOUND)?;
        Ok((stream, &mut lane.tail))
    }
    /// Через сколько мкс прозвучит кадр, который сейчас уйдёт выходу этого потока.
    pub fn wait(&mut self, client: u32, number: u32, now: u64) -> u64 {
        let place = self.stream(client, number).map_or(0, |stream| stream.place);
        self.lane_at(place).map_or(0, |lane| lane.heard.saturating_sub(now))
    }
    /// ЦАП сказал, когда на самом деле прозвучит следующий кадр.
    pub fn told(&mut self, place: u32, heard: u64) {
        if let Some(lane) = self.lane_at(place) {
            lane.heard = heard;
        }
    }
    pub fn close(&mut self, mut keep: impl FnMut(&Stream) -> bool) {
        let mut at = 0;
        while at < self.streams.len() {
            if keep(&self.streams[at]) {
                at += 1;
                continue;
            }
            let mut stream = self.streams.remove(at);
            if let Some(lane) = Desk::lane(&mut self.outputs, &mut self.nowhere, stream.place) {
                stream.cut(&mut lane.tail);
            }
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
    /// Программа выбрала выход для своего потока; 0 — пусть идёт туда же, куда весь звук ОС. Помним постоянное имя, а не номер: наушники
    /// выключились и включились снова — поток вернётся на них сам.
    pub fn direct(&mut self, client: u32, number: u32, output: u32) -> Result {
        let wish = if output == 0 { String::new() } else { self.outputs.iter().find(|known| known.number == output).ok_or(Error::NOT_FOUND)?.id.clone() };
        let stream = self.stream(client, number)?;
        if stream.wish != wish {
            stream.wish = wish;
            self.settle();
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
        self.outputs.push(Output { number, kind, id, name, rates, own_volume, volume, muted: false, client, port, missed: 0, stuck: false, lane: Lane::new() });
        self.tell_volume(number);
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
    /// Какой выход человек сейчас слушает. Играет что-нибудь — тот, где оно звучит; стоит на паузе — где зазвучит снова; тихо — тот, куда
    /// идёт весь звук ОС. Музыка в наушниках и звуки программ в ЦАПе бывают сразу: главнее та музыка, которую туда отправили нарочно, а
    /// из двух одинаковых — та, что начата позже.
    pub fn heard(&self) -> u32 {
        let apart = |stream: &Stream| stream.place != self.current;
        let last = self.streams.iter().filter(|stream| stream.place != 0).max_by_key(|stream| (stream.state != AUDIO_PAUSED, apart(stream), stream.number));
        last.map_or(self.current, |stream| stream.place)
    }
    /// 0 — тот, который сейчас слушают.
    pub fn output(&mut self, number: u32) -> Option<&mut Output> {
        let number = if number == 0 { self.heard() } else { number };
        self.outputs.iter_mut().find(|output| output.number == number)
    }
    fn known(&self, place: u32) -> Option<&Output> {
        self.outputs.iter().find(|output| output.number == place)
    }
    /// Решить, куда идёт звук каждого потока.
    pub fn settle(&mut self) {
        let good = || self.outputs.iter().filter(|output| !output.stuck);
        let current = good().find(|output| output.id == self.chosen).or_else(|| good().next_back()).map_or(0, |output| output.number);
        let place = |wish: &str| if wish.is_empty() { current } else { good().find(|output| output.id == wish).map_or(current, |output| output.number) };
        let places: Vec<u32> = self.streams.iter().map(|stream| place(&stream.wish)).collect();
        self.current = current;
        let mut left = Vec::new();
        for (stream, next) in self.streams.iter_mut().zip(places) {
            let old = core::mem::replace(&mut stream.place, next);
            if old == next {
                continue;
            }
            let lane = Desk::lane(&mut self.outputs, &mut self.nowhere, old);
            let lost = lane.is_none(); // прежнего выхода больше нет
            if let Some(lane) = lane {
                stream.cut(&mut lane.tail); // другим потокам на том выходе он не должен щёлкнуть
            }
            if let Some(port) = &stream.events {
                let _ = port.post(AUDIO_EV_MOVED, [stream.number, u32::from(lost), 0, 0]);
            }
            left.push(old);
        }
        for old in left {
            if !self.busy(old) {
                self.stop(old);
            }
        }
        let silent: Vec<u32> = self.streams.iter().filter(|stream| stream.state == AUDIO_PLAYS).map(|stream| stream.place).collect();
        for place in silent {
            if self.lane_at(place).is_some_and(|lane| lane.rate.is_none()) {
                self.start(place);
            }
        }
    }
    /// На этом выходе сейчас кто-то играет.
    fn busy(&self, place: u32) -> bool {
        self.streams.iter().any(|stream| stream.place == place && stream.state == AUDIO_PLAYS)
    }
    /// Сообщить громкость выходу, который меняет её сам; 0 — тому, который сейчас слушают.
    pub fn tell_volume(&self, number: u32) {
        let number = if number == 0 { self.heard() } else { number };
        if let Some(output) = self.known(number).filter(|output| output.own_volume)
            && let Some(port) = &output.port
        {
            let _ = port.post(AUDIO_EV_VOLUME, [output.number, if output.muted { 0 } else { output.volume }, 0, 0]);
        }
    }

    // ---- Включить и выключить ----

    /// Частота для потоков этого выхода: родная для самого быстрого, если выход её умеет. Тогда пересчитывать нечего.
    fn best_rate(&self, place: u32) -> u32 {
        let able = self.known(place).map_or(PCM_RATE_44100 | PCM_RATE_48000, |output| output.rates);
        let playing = self.streams.iter().filter(|stream| stream.place == place && stream.state == AUDIO_PLAYS);
        let wanted = playing.map(|stream| stream.rate).max().unwrap_or(48000);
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
    fn start(&mut self, place: u32) {
        let (rate, now) = (self.best_rate(place), os::clock_us());
        let Some(lane) = self.lane_at(place) else { return };
        lane.rate = Some(rate);
        (lane.played, lane.pulled, lane.heard) = (now, now, now);
        lane.limiter = Limiter::new();
        if let Some(port) = self.known(place).and_then(|output| output.port.as_ref()) {
            let _ = port.post(AUDIO_EV_START, [place, rate, 0, 0]);
        }
    }
    fn stop(&mut self, place: u32) {
        let Some(lane) = self.lane_at(place) else { return };
        lane.tail = [[0.0; 2]; FADE];
        if lane.rate.take().is_none() {
            return;
        }
        if let Some(port) = self.known(place).and_then(|output| output.port.as_ref()) {
            let _ = port.post(AUDIO_EV_STOP, [place, 0, 0, 0]);
        }
    }
    pub fn job(&self) -> Job {
        let dac = self.outputs.iter().find(|output| output.client == 0);
        match (dac.and_then(|dac| dac.lane.rate.map(|rate| (dac.number, rate))), self.nowhere.rate) {
            (Some((number, rate)), _) => Job::Dac(number, rate),
            (None, Some(rate)) => Job::Nowhere(rate),
            (None, None) => Job::Rest,
        }
    }
    /// Начать потоки, которым пора, и посмотреть, жив ли выход. Возвращает, когда посмотреть снова.
    pub fn turn(&mut self) -> u64 {
        let now = os::clock_us();
        let mut next = u64::MAX;
        let mut begun = Vec::new();
        for stream in &mut self.streams {
            if stream.ready(now) {
                stream.state = AUDIO_PLAYS;
                begun.push(stream.place);
            } else if let (AUDIO_WAITS, Some(since), false) = (stream.state, stream.since, stream.live()) {
                next = next.min(since + Stream::PATIENCE);
            }
            stream.finish(now);
            if !stream.drains.is_empty() && stream.state == AUDIO_WAITS {
                next = next.min(stream.heard.max(now + 1000));
            }
        }
        for &place in &begun {
            // Играть начинает один, а выход остался включён после других, с их частотой: переключить. Наушникам частоту на ходу не меняем.
            let alone = self.streams.iter().filter(|stream| stream.place == place && stream.state == AUDIO_PLAYS).all(Stream::fresh);
            let ours = self.known(place).is_none_or(|output| output.client == 0);
            let (best, rate) = (self.best_rate(place), self.lane_at(place).and_then(|lane| lane.rate));
            if rate.is_none() || alone && ours && rate != Some(best) {
                self.start(place);
            }
        }
        if !begun.is_empty() {
            self.changed();
        }
        let mut stuck = false;
        for output in self.outputs.iter_mut().filter(|output| output.client != 0 && output.lane.rate.is_some()) {
            let limit = output.lane.pulled + STUCK;
            if now >= limit {
                os::warn!("{} does not take the sound", output.name);
                (output.stuck, stuck) = (true, true);
            } else {
                next = next.min(limit);
            }
        }
        if stuck {
            self.settle();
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
    /// Следующий кусок звука для выхода `place`. Прозвучит он через `wait` мкс от этого мига — или сразу за прежним, если `None`.
    pub fn mix(&mut self, place: u32, out: &mut [Out], wait: Option<u64>) {
        let now = os::clock_us();
        self.turn();
        let new = self.goal(place);
        let lane = Desk::lane(&mut self.outputs, &mut self.nowhere, place);
        let Some((lane, rate)) = lane.and_then(|lane| lane.rate.map(|rate| (lane, rate))) else { return out.fill([0; 2]) };
        let begin = wait.map_or(lane.heard.max(now), |wait| now + wait);
        let end = begin + out.len() as u64 * 1_000_000 / u64::from(rate);
        lane.heard = end;
        self.sum.clear();
        self.sum.resize(out.len(), [0.0; 2]);
        for stream in self.streams.iter_mut().filter(|stream| stream.place == place && stream.state == AUDIO_PLAYS) {
            stream.tune(rate, |step, edge| Desk::filter(&mut self.filters, step, edge));
            let more = stream.play(&mut self.sum, &mut self.spare);
            stream.heard = end;
            stream.refill(now, end - now);
            if !more {
                stream.dry(now);
            }
            lane.played = now;
        }
        for (sum, last) in self.sum.iter_mut().zip(&mut lane.tail) {
            *sum = [sum[0] + last[0], sum[1] + last[1]];
            *last = [0.0; 2];
        }
        // Громкость выхода. К новой — плавно.
        let old = core::mem::replace(&mut lane.gain, new);
        if old != 1.0 || new != 1.0 {
            let slope = (new - old) / self.sum.len().max(1) as f32;
            for (i, frame) in self.sum.iter_mut().enumerate() {
                let gain = old + slope * i as f32;
                *frame = [frame[0] * gain, frame[1] * gain];
            }
        }
        lane.limiter.pass(&mut self.sum, rate);
        for (out, sum) in out.iter_mut().zip(&self.sum) {
            *out = [(sum[0] * 2_147_483_648.0) as i32, (sum[1] * 2_147_483_648.0) as i32]; // что не помещается, `as` прижимает к краю
        }
        if now > lane.played + HOLD {
            self.stop(place);
        }
    }
    /// Во сколько раз менять отсчёты этого выхода.
    fn goal(&self, place: u32) -> f32 {
        self.known(place).map_or(1.0, |output| {
            if output.own_volume {
                1.0
            } else if output.muted {
                0.0
            } else {
                gain(output.volume)
            }
        })
    }
    /// Выход пришёл за звуком.
    pub fn pull(&mut self, number: u32, out: &mut [Out], wait: u64) -> Result {
        if let Some(output) = self.outputs.iter_mut().find(|output| output.number == number && output.stuck) {
            output.stuck = false; // ожил
            self.settle();
        }
        let lane = self.lane_at(number).filter(|lane| lane.rate.is_some()).ok_or(Error::STOPPED)?;
        lane.pulled = os::clock_us();
        self.mix(number, out, Some(wait));
        Ok(())
    }

    // ---- Кто следит ----

    pub fn changed(&self) {
        for (_, _, port) in &self.watchers {
            let _ = port.post(AUDIO_EV_CHANGED, [0; 4]);
        }
    }
}
