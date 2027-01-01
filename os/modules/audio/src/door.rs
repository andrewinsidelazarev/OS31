//! Вызовы (`abi/audio.h`) и то, что служба помнит между включениями: громкости и выбранный выход.
use crate::{Shared, desk::Job, pump::bytes, stream::Stream};
use os::{
    Call, Error, Event, Port, Request, Result, Service,
    abi::*,
    alloc::{format, string::String, vec, vec::Vec},
    settings::Settings,
};

/// Настройки `audio.volume.<выход>`, `audio.program.<программа>`, `audio.output`.
pub struct Memory {
    settings: Settings,
    volumes: Vec<(String, u32)>,
    /// Ещё не записано. Пишется, когда человек перестал крутить громкость: flash не вечная.
    fresh: Vec<(String, String)>,
    at: u64,
    pub job: Job,
}
impl Memory {
    pub fn load(all: &Shared, settings: Settings) -> Result<Memory> {
        let mut me = Memory { settings, volumes: Vec::new(), fresh: Vec::new(), at: u64::MAX, job: Job::Rest };
        let mut desk = all.desk.lock();
        for one in me.settings.list("audio.")? {
            let level = one.value.parse().ok().filter(|&level| level <= 100);
            if one.key == "audio.output" {
                desk.chosen = one.value;
            } else if let (Some(id), Some(level)) = (one.key.strip_prefix("audio.volume."), level) {
                me.volumes.push((id.into(), level));
            } else if let (Some(name), Some(level)) = (one.key.strip_prefix("audio.program."), level) {
                desk.programs.push((name.into(), level));
            }
        }
        drop(desk);
        Ok(me)
    }
    pub fn volume(&self, id: &str, usual: u32) -> u32 {
        self.volumes.iter().find(|known| known.0 == id).map_or(usual, |known| known.1)
    }
    fn set(&mut self, key: String, value: String) {
        self.fresh.retain(|other| other.0 != key);
        self.fresh.push((key, value));
        self.at = os::clock_us() + 2_000_000;
    }
    fn set_volume(&mut self, id: &str, volume: u32) {
        self.volumes.retain(|known| known.0 != id);
        self.volumes.push((id.into(), volume));
        self.set(format!("audio.volume.{id}"), format!("{volume}"));
    }
    pub fn due(&self) -> u64 {
        self.at
    }
    pub fn save(&mut self) {
        if os::clock_us() < self.at {
            return;
        }
        self.at = u64::MAX;
        for (key, value) in core::mem::take(&mut self.fresh) {
            let write = || if value.is_empty() { self.settings.remove(&key) } else { self.settings.set(&key, &value) };
            let done = write();
            if let Err(why) = if done == Err(Error::RESTARTED) { write() } else { done }
                && why != Error::NOT_FOUND
            {
                os::warn!("{key} was not saved: {why}");
            }
        }
    }
}

/// Слушать клавиши громкости: они есть на многих клавиатурах, а у наушников — на них самих.
pub fn listen(keys: &Port) -> bool {
    Service::open("input").is_ok_and(|input| {
        let done = input.call(Call::new(INPUT_LISTEN).events_to(keys)).is_ok();
        core::mem::forget(input); // пока связь открыта, события идут
        done
    })
}
pub fn key(all: &Shared, memory: &mut Memory, event: Event) {
    let [_, key, ..] = event.arg;
    if event.code != INPUT_EV_KEY || key & INPUT_PRESSED == 0 {
        return;
    }
    let step = |volume: u32| match key & INPUT_KEY_CODE {
        INPUT_KEY_LOUDER => (volume + 5).min(100),
        _ => volume.saturating_sub(5),
    };
    match key & INPUT_KEY_CODE {
        INPUT_KEY_LOUDER | INPUT_KEY_QUIETER => {
            let _ = turn_volume(all, memory, 0, Some(step), Some(false)); // выходов нет — и крутить нечего
        }
        INPUT_KEY_MUTE if key & INPUT_REPEATED == 0 => {
            let muted = all.desk.lock().output(0).is_some_and(|output| output.muted);
            let _ = turn_volume(all, memory, 0, None::<fn(u32) -> u32>, Some(!muted));
        }
        _ => {}
    }
}
/// Сменить громкость выхода.
fn turn_volume(all: &Shared, memory: &mut Memory, number: u32, volume: Option<impl Fn(u32) -> u32>, muted: Option<bool>) -> Result {
    let mut desk = all.desk.lock();
    let output = desk.output(number).ok_or(Error::NOT_FOUND)?;
    output.muted = muted.unwrap_or(output.muted);
    if let Some(volume) = volume {
        output.volume = volume(output.volume).min(100);
        memory.set_volume(&output.id, output.volume);
    }
    desk.tell_volume(number);
    desk.changed();
    Ok(())
}

fn right(code: u32) -> Option<&'static str> {
    match code {
        AUDIO_CHOOSE..=AUDIO_PROGRAM => Some("audio"),
        AUDIO_ATTACH..=AUDIO_TURNED => Some("audio.device"),
        _ => None,
    }
}

pub fn answer(all: &Shared, memory: &mut Memory, dac: Option<&Service>, mut request: Request, data: &[u8]) -> Result {
    let ([number, second, third, _], code, client) = (request.arg(), request.code(), request.client());
    if right(code).is_some_and(|right| !request.has_right(right)) {
        return request.refuse(Error::DENIED);
    }
    if request.in_size() != data.len() {
        return request.refuse(Error::TOO_BIG);
    }
    let mut out = Vec::new();
    let done = match code {
        AUDIO_OPEN => open(all, &mut request, data),
        AUDIO_WRITE => return write(all, request, data),
        AUDIO_PAUSE => all.desk.lock().pause(client, number, second != 0).map(|()| [0; 4]),
        AUDIO_FLUSH => all.desk.lock().flush(client, number).map(|()| [0; 4]),
        AUDIO_DRAIN => return drain(all, request),
        AUDIO_STATE => state(all, client, number),
        AUDIO_LEVEL if second > 100 => Err(Error::BAD_VALUE),
        AUDIO_LEVEL => all.desk.lock().stream(client, number).map(|stream| {
            stream.level = second;
            [0; 4]
        }),
        AUDIO_EVEN if second > 1 || third & !(AUDIO_EVEN_SONG | AUDIO_EVEN_READY) != 0 => Err(Error::BAD_VALUE),
        AUDIO_EVEN => all.desk.lock().stream(client, number).map(|stream| {
            stream.level_out(second == 1, third);
            [0; 4]
        }),
        AUDIO_CLOSE => {
            let mut desk = all.desk.lock();
            let known = desk.stream(client, number).is_ok();
            desk.close(|stream| stream.number != number || stream.client != client);
            if known { Ok([0; 4]) } else { Err(Error::NOT_FOUND) }
        }

        AUDIO_OUTPUTS => {
            let lost = dac.and_then(|dac| dac.call(Call::new(PCM_INFO)).ok()).map_or(0, |info| info.ret[2]);
            out = outputs(all, lost);
            Ok([(out.len() / size_of::<audio_output>()) as u32, 0, 0, 0])
        }
        AUDIO_STREAMS => {
            out = streams(all);
            Ok([(out.len() / size_of::<audio_stream>()) as u32, 0, 0, 0])
        }
        AUDIO_CHOOSE => choose(all, memory, number),
        AUDIO_VOLUME if second != AUDIO_SAME && second > 100 || third != AUDIO_SAME && third > 1 => Err(Error::BAD_VALUE),
        AUDIO_VOLUME => {
            turn_volume(all, memory, number, (second != AUDIO_SAME).then_some(|_| second), (third != AUDIO_SAME).then_some(third == 1)).map(|()| [0; 4])
        }
        AUDIO_PROGRAM => program(all, memory, number, data),
        AUDIO_DIRECT => all.desk.lock().direct(client, number, second).map(|()| [0; 4]),
        AUDIO_WATCH => match request.take_sender() {
            None => Err(Error::BAD_VALUE),
            Some(port) => {
                let (process, mut desk) = (request.process(), all.desk.lock());
                if desk.watchers.len() >= 32 || desk.watchers.iter().filter(|other| other.1 == process).count() >= 4 {
                    Err(Error::FULL)
                } else {
                    desk.watchers.push((client, process, port));
                    Ok([0; 4])
                }
            }
        },

        AUDIO_ATTACH => attach(all, memory, &mut request, data),
        AUDIO_DETACH => {
            let found = all.desk.lock().detach(|output| output.number == number && output.client == client && client != 0);
            if found { Ok([0; 4]) } else { Err(Error::NOT_FOUND) }
        }
        AUDIO_PULL => return pull(all, request),
        AUDIO_TURNED => {
            let mut desk = all.desk.lock();
            match desk.output(number).filter(|output| output.client == client && number != 0) {
                None => Err(Error::NOT_FOUND),
                Some(_) if second > 100 => Err(Error::BAD_VALUE),
                Some(output) => {
                    (output.volume, output.muted) = (second, false);
                    memory.set_volume(&output.id, second);
                    desk.changed();
                    Ok([0; 4])
                }
            }
        }
        _ => Err(Error::NO_OPERATION),
    };
    match done {
        Ok(ret) => {
            let size = out.len().min(request.out_size());
            request.reply(0, ret, &out[..size])
        }
        Err(why) => request.refuse(why),
    }
}

/// Текст от клиента: UTF-8, без управляющих знаков, не длиннее, чем помещается в структуру.
fn text(bytes: &[u8]) -> Result<String> {
    let text: String = core::str::from_utf8(bytes).map_err(|_| Error::BAD_VALUE)?.chars().filter(|sign| !sign.is_control()).collect();
    let size = text.floor_char_boundary(AUDIO_TITLE_SIZE as usize - 1);
    Ok(text[..size].into())
}

// ---- Программе ----

fn open(all: &Shared, request: &mut Request, data: &[u8]) -> Result<[u32; 4]> {
    let [rate, format, ms, _] = request.arg();
    let mut stream = Stream::new(rate, format, ms)?;
    stream.title = text(data)?;
    stream.from = request.from().to_ascii_lowercase();
    (stream.client, stream.process) = (request.client(), request.process());
    stream.events = request.take_sender();
    all.desk.lock().open(stream).map(|(number, frames)| [number, frames, 0, 0])
}

fn write(all: &Shared, request: Request, data: &[u8]) -> Result {
    let [number, flags, ..] = request.arg();
    let mut desk = all.desk.lock();
    let now = os::clock_us();
    let wait = desk.wait(request.client(), number, now);
    let (stream, tail) = match desk.stream_and_tail(request.client(), number) {
        Ok(found) => found,
        Err(why) => return request.refuse(why),
    };
    if !stream.whole(data.len()) {
        return request.refuse(Error::BAD_VALUE);
    }
    if stream.waiting.as_ref().is_some_and(|(old, _)| !old.given_up()) {
        return request.refuse(Error::FULL); // пишут из двух потоков сразу
    }
    stream.waiting = None; // прежний не дождался и ушёл
    if stream.live() && flags & AUDIO_NOW != 0 {
        stream.leap(data.len(), tail);
    }
    let done = stream.put(data, now);
    if done == data.len() || flags & AUDIO_NOW != 0 {
        let ret = [stream.count(done), stream.ahead(wait), 0, 0];
        return request.reply(0, ret, &[]);
    }
    stream.waiting = Some((request, done));
    Ok(())
}

fn drain(all: &Shared, request: Request) -> Result {
    let mut desk = all.desk.lock();
    match desk.stream(request.client(), request.arg()[0]) {
        Err(why) => request.refuse(why),
        Ok(stream) if stream.drains.len() >= 4 => request.refuse(Error::FULL),
        Ok(stream) => {
            stream.drains.push(request);
            Ok(())
        }
    }
}

fn state(all: &Shared, client: u32, number: u32) -> Result<[u32; 4]> {
    let mut desk = all.desk.lock();
    let now = os::clock_us();
    let wait = desk.wait(client, number, now);
    let stream = desk.stream(client, number)?;
    let late = stream.heard.saturating_sub(now) * u64::from(stream.rate) / 1_000_000;
    let heard = stream.passed.saturating_sub(late);
    Ok([heard as u32, (heard >> 32) as u32, stream.ahead(wait), stream.missed])
}

// ---- Человеку ----

fn put(row: &mut [u8], at: usize, bytes: &[u8]) {
    row[at..at + bytes.len()].copy_from_slice(bytes);
}
fn outputs(all: &Shared, lost: u32) -> Vec<u8> {
    use core::mem::offset_of;
    let desk = all.desk.lock();
    let (mut out, heard) = (Vec::new(), desk.heard());
    for output in &desk.outputs {
        let marks = [
            (output.number == desk.current, AUDIO_CURRENT),
            (output.id == desk.chosen, AUDIO_CHOSEN),
            (output.muted, AUDIO_MUTED),
            (output.number == heard, AUDIO_HEARD),
        ];
        let flags: u32 = marks.iter().filter(|(is, _)| *is).map(|(_, mark)| mark).sum();
        let mut row = [0; size_of::<audio_output>()];
        put(&mut row, 0, &output.number.to_le_bytes());
        put(&mut row, offset_of!(audio_output, kind), &[output.kind as u8, flags as u8, output.volume as u8]);
        put(&mut row, offset_of!(audio_output, rate), &output.rate().to_le_bytes());
        put(&mut row, offset_of!(audio_output, missed), &if output.client == 0 { lost } else { output.missed }.to_le_bytes());
        put(&mut row, offset_of!(audio_output, name), output.name.as_bytes());
        out.extend_from_slice(&row);
    }
    out
}
fn streams(all: &Shared) -> Vec<u8> {
    use core::mem::offset_of;
    let desk = all.desk.lock();
    let mut out = Vec::new();
    for stream in &desk.streams {
        let mut row = [0; size_of::<audio_stream>()];
        for (i, value) in [stream.number, stream.process, stream.rate, stream.missed].iter().enumerate() {
            put(&mut row, i * 4, &value.to_le_bytes());
        }
        put(&mut row, offset_of!(audio_stream, format), &(stream.format as u16).to_le_bytes());
        put(&mut row, offset_of!(audio_stream, state), &[stream.state as u8, stream.level as u8, stream.program as u8]);
        let even = stream.evened();
        put(&mut row, offset_of!(audio_stream, even), &((even + if even < 0.0 { -0.5 } else { 0.5 }) as i8).to_le_bytes());
        put(&mut row, offset_of!(audio_stream, from), stream.from.as_bytes());
        put(&mut row, offset_of!(audio_stream, title), stream.title.as_bytes());
        out.extend_from_slice(&row);
    }
    out
}
fn choose(all: &Shared, memory: &mut Memory, number: u32) -> Result<[u32; 4]> {
    let mut desk = all.desk.lock();
    let id = if number == 0 { String::new() } else { desk.output(number).ok_or(Error::NOT_FOUND)?.id.clone() };
    desk.chosen = id.clone();
    desk.settle();
    desk.changed();
    memory.set("audio.output".into(), id);
    Ok([0; 4])
}
fn program(all: &Shared, memory: &mut Memory, level: u32, data: &[u8]) -> Result<[u32; 4]> {
    let name = text(data)?.to_ascii_lowercase();
    if level > 100 || name.is_empty() || name.len() >= OS_NAME_SIZE as usize || !name.bytes().all(|sign| sign.is_ascii_alphanumeric() || b"-_".contains(&sign))
    {
        return Err(Error::BAD_VALUE);
    }
    let mut desk = all.desk.lock();
    desk.streams.iter_mut().filter(|stream| stream.from == name).for_each(|stream| stream.program = level);
    desk.programs.retain(|known| known.0 != name);
    // Обычную громкость помнить незачем.
    memory.set(format!("audio.program.{name}"), if level == 100 { String::new() } else { format!("{level}") });
    if level != 100 {
        desk.programs.push((name, level));
    }
    desk.changed();
    Ok([0; 4])
}

// ---- Выходу ----

fn attach(all: &Shared, memory: &Memory, request: &mut Request, data: &[u8]) -> Result<[u32; 4]> {
    let [kind, rates, flags, _] = request.arg();
    let split = data.iter().position(|&byte| byte == 0).ok_or(Error::BAD_VALUE)?;
    let id = core::str::from_utf8(&data[..split]).map_err(|_| Error::BAD_VALUE)?;
    if !(AUDIO_DAC..=AUDIO_SPEAKER).contains(&kind)
        || id.is_empty()
        || id.len() > 40
        || !id.bytes().all(|sign| matches!(sign, b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_'))
    {
        return Err(Error::BAD_VALUE);
    }
    let port = request.take_sender().ok_or(Error::BAD_VALUE)?;
    let name = text(data[split + 1..].trim_ascii_end())?;
    // В наушниках полная громкость бьёт по ушам: незнакомые начинают с половины.
    let volume = memory.volume(id, 50);
    let number = all.desk.lock().attach(kind, rates, flags & AUDIO_OWN_VOLUME != 0, id.into(), name, volume, request.client(), Some(port))?;
    Ok([number, volume, 0, 0])
}
fn pull(all: &Shared, request: Request) -> Result {
    let [number, ms, ..] = request.arg();
    let size = request.out_size();
    if size == 0 || size % 8 != 0 {
        return request.refuse(Error::BAD_VALUE);
    }
    if size > AUDIO_PULL_LIMIT as usize {
        return request.refuse(Error::TOO_BIG);
    }
    let mut sound = vec![[0; 2]; size / 8];
    let done = {
        let mut desk = all.desk.lock();
        if desk.outputs.iter().any(|output| output.number == number && output.client == request.client()) {
            desk.pull(number, &mut sound, u64::from(ms.min(5000)) * 1000)
        } else {
            Err(Error::NOT_FOUND)
        }
    };
    match done {
        Ok(()) => request.reply(0, [0; 4], bytes(&sound)),
        Err(why) => request.refuse(why),
    }
}
