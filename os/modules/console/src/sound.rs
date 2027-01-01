//! Команда `sound`: куда идёт звук, как громко и кто играет.
use crate::{common::*, line::Console, say};
use os::{
    Call, Result, Service,
    abi::*,
    alloc::{vec, vec::Vec},
    bytes_of, bytes_of_mut,
};

/// Структуры подряд: служба отдаёт сразу все.
fn list<T: os::Plain + Default>(audio: &Service, code: u32, most: usize) -> Result<Vec<T>> {
    let mut list = vec![T::default(); most];
    let size = audio.call(Call::new(code).receive(bytes_of_mut(&mut list)))?.size;
    list.truncate(size / size_of::<T>());
    Ok(list)
}
fn outputs(audio: &Service) -> Result<Vec<audio_output>> {
    list(audio, AUDIO_OUTPUTS, 8)
}

fn show(c: &mut Console, audio: &Service) -> Result {
    let outputs = outputs(audio)?;
    if outputs.is_empty() {
        say!(c, "This board has nothing to play sound: no DAC, no headphones.\n");
    }
    for (i, output) in outputs.iter().enumerate() {
        let is = |flag| u32::from(output.flags) & flag != 0;
        say!(c, "{:3}  {:<28} volume {}{}", i + 1, name(&output.name), output.volume, if is(AUDIO_MUTED) { ", muted" } else { "" });
        if is(AUDIO_CURRENT) && outputs.len() > 1 {
            say!(c, ", sound goes here");
        }
        if is(AUDIO_HEARD) && !is(AUDIO_CURRENT) {
            say!(c, ", music is here"); // проигрыватель отправил её на другой выход сам
        }
        if output.rate != 0 {
            say!(c, ", playing at {} Hz", output.rate);
        }
        if output.missed != 0 {
            say!(c, ", gaps: {}", output.missed);
        }
        say!(c, "\n");
    }
    for stream in list::<audio_stream>(audio, AUDIO_STREAMS, 32).unwrap_or_default() {
        let state = ["waits for data", "plays", "paused"].get(usize::from(stream.state)).unwrap_or(&"?");
        say!(c, "{:<12} {state}, {} Hz, volume {}", name(&stream.from), stream.rate, stream.program);
        if stream.even != 0 {
            say!(c, ", normalizer {:+} dB", stream.even);
        }
        if stream.missed != 0 {
            say!(c, ", gaps: {}", stream.missed);
        }
        let title = name(&stream.title);
        say!(c, "{}{title}\n", if title.is_empty() { "" } else { ": " });
    }
    Ok(())
}

/// `sound volume 70` — всему звуку, `sound volume player 70` — одной программе.
fn volume(c: &mut Console, audio: &Service, rest: &str) -> Result {
    let (program, level) = rest.rsplit_once(' ').map_or((None, rest), |(program, level)| (Some(program), level));
    let Some(level) = level.parse().ok().filter(|level| *level <= 100) else {
        return Ok(say!(c, "Usage: sound volume 0…100, sound volume PROGRAM 0…100\n"));
    };
    audio.call(match program {
        Some(program) => Call::new(AUDIO_PROGRAM).args([level, 0, 0, 0]).send(program.as_bytes()),
        None => Call::new(AUDIO_VOLUME).args([0, level, 0, 0]),
    })?;
    Ok(())
}
fn choose(c: &mut Console, audio: &Service, which: &str) -> Result {
    let mut number = 0; // auto — последний появившийся
    if which != "auto" {
        let outputs = outputs(audio)?;
        let Some(output) = which.parse::<usize>().ok().and_then(|number| outputs.get(number.checked_sub(1)?)) else {
            return Ok(say!(c, "No such output. List: sound\n"));
        };
        number = output.number;
    }
    audio.call(Call::new(AUDIO_CHOOSE).args([number, 0, 0, 0])).map(drop)
}

/// Гудок слева, потом справа: видно, что звук доходит и что стороны не перепутаны.
fn test(c: &mut Console, audio: &Service) -> Result {
    const RATE: usize = 48_000;
    const LENGTH: usize = RATE / 2;
    const FADE: usize = RATE / 100;
    let stream = audio.call(Call::new(AUDIO_OPEN).args([RATE as u32, AUDIO_S16, 0, 0]).send(b"sound test"))?.ret[0];
    // Поток закроется сам вместе со связью, если что-то не выйдет.
    for (side, text) in ["Left…\n", "Right…\n"].into_iter().enumerate() {
        c.print(text);
        let sound: Vec<i16> = (0..LENGTH)
            .flat_map(|at| {
                let turn = (at * 440 % RATE) as f32 / RATE as f32; // доля оборота: 440 Гц
                let edge = at.min(LENGTH - at).min(FADE) as f32 / FADE as f32; // края плавные, чтобы не щёлкало
                let mut pair = [0; 2];
                pair[side] = (os::sin(turn * core::f32::consts::TAU) * 6000.0 * edge) as i16;
                pair
            })
            .collect();
        for part in sound.chunks(512) {
            audio.call(Call::new(AUDIO_WRITE).args([stream, 0, 0, 0]).send(bytes_of(part)))?;
        }
        audio.call(Call::new(AUDIO_DRAIN).args([stream, 0, 0, 0]))?;
    }
    audio.call(Call::new(AUDIO_CLOSE).args([stream, 0, 0, 0])).map(drop)
}

pub fn sound(c: &mut Console, rest: &str) -> Result {
    let (order, value) = word(rest);
    let audio = Service::open("audio")?;
    match (order, value) {
        ("", _) => show(c, &audio),
        ("volume", _) => volume(c, &audio, value),
        ("mute" | "unmute", _) => audio.call(Call::new(AUDIO_VOLUME).args([0, AUDIO_SAME as u32, u32::from(order == "mute"), 0])).map(drop),
        ("use", which) if !which.is_empty() => choose(c, &audio, which),
        ("test", _) => test(c, &audio),
        _ => Ok(say!(c, "Usage: sound, sound volume 70, sound mute, sound unmute, sound use NUMBER, sound test\n")),
    }
}
