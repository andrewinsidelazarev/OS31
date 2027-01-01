//! МЕШАТЕЛЬ: складывает звук всех голосов в одну стереозапись, тик за тиком.
//!
//! Голос играет свою запись быстрее или медленнее, чем она записана, — так из одной записи выходят все ноты. Место в записи поэтому
//! дробное: между двумя соседними отсчётами берём точку на отрезке, который их соединяет. Когда запись доходит до конца повтора, место
//! возвращается к его началу (или поворачивает назад, если повтор — туда и обратно).
//!
//! ЩЕЛЧКИ. Скачок громкости слышен как щелчок. Поэтому новая громкость набирается плавно, за восьмую часть тика, а звук, который оборвали,
//! ещё столько же сводится на нет.
use crate::{
    height::ceil,
    player::{Player, state},
    song::{Data, Sample, Tracker, quirk},
    voices::{SURROUND, Voice, voice},
};

/// Период, при котором запись играет со своей частотой.
const USUAL: f64 = 428.0;
/// Точка записи шестнадцатью битами.
trait Point: Copy + Default {
    fn wide(self) -> i32;
}
impl Point for i8 {
    #[inline(always)]
    fn wide(self) -> i32 {
        i32::from(self) << 8
    }
}
impl Point for i16 {
    #[inline(always)]
    fn wide(self) -> i32 {
        i32::from(self)
    }
}

/// Фильтр второго порядка: новый отсчёт складывается из входного и двух прежних выходных. Считаем с запасом в 15 битов.
#[inline(always)]
fn filter(point: i32, last: &mut [i32; 2], [a0, b0, b1]: [i64; 3]) -> i32 {
    let sum = a0 * i64::from(point << 15) + b0 * i64::from(last[0]) + b1 * i64::from(last[1]) >> 22;
    let now = sum.clamp(-65536 << 15, 65535 << 15) as i32;
    *last = [now, last[0]];
    now >> 15
}

/// Как играть этот кусок: шаг по записи (65536 — один кадр), громкость сторон, сколько кадров она ещё набирается и насколько за кадр.
struct Run {
    step: i32,
    volume: [i32; 2],
    ramp: usize,
    grows: [i32; 2],
}
/// Добавить кусок голоса к общему звуку. `CHANNELS` — запись моно или стерео.
#[inline(never)]
fn mix<P: Point, const CHANNELS: usize, const FILTER: bool>(voice: &mut Voice, data: &[P], out: &mut [i32], run: &Run) {
    let whole = voice.at as i32;
    let (mut at, mut part) = (whole, ((voice.at - f64::from(whole)) * 65536.0) as i32);
    let mut old = voice.old;
    let factors = [i64::from(voice.filter.a0), i64::from(voice.filter.b0), i64::from(voice.filter.b1)];
    let last = &mut voice.filter.last;
    let mut point = |at: i32, part: i32| -> [i32; 2] {
        let at = at as usize * CHANNELS;
        let two = data.get(at..at + CHANNELS * 2).unwrap_or(&[]);
        let mut sides = [0; 2];
        for side in 0..CHANNELS {
            // Два соседних отсчёта одной стороны; место всегда внутри записи, а запас за концом есть (song.rs, SPARE).
            let (Some(from), Some(to)) = (two.get(side), two.get(side + CHANNELS)) else { return [0; 2] };
            let from = from.wide();
            sides[side] = from + ((part >> 1) * (to.wide() - from) >> 15);
            if FILTER {
                sides[side] = filter(sides[side], &mut last[side], factors);
            }
        }
        if CHANNELS == 1 { [sides[0]; 2] } else { sides }
    };
    let (rising, steady) = out.split_at_mut(run.ramp.min(out.len() / 2) * 2);
    for pair in rising.chunks_exact_mut(2) {
        let [left, right] = point(at, part);
        pair[0] += left * (old[0] >> 8);
        pair[1] += right * (old[1] >> 8);
        (old[0], old[1]) = (old[0] + run.grows[0], old[1] + run.grows[1]);
        part += run.step;
        (at, part) = (at + (part >> 16), part & 0xFFFF);
    }
    for pair in steady.chunks_exact_mut(2) {
        let [left, right] = point(at, part);
        pair[0] += left * run.volume[0];
        pair[1] += right * run.volume[1];
        part += run.step;
        (at, part) = (at + (part >> 16), part & 0xFFFF);
    }
    if FILTER && CHANNELS == 1 {
        last[1] = last[0]; // следующая запись этого голоса может быть и стерео
    }
}
fn mix_sample(voice: &mut Voice, sample: &Sample, out: &mut [i32], run: &Run) {
    // Срез на самом верху и без остроты — фильтр ничего не меняет.
    let filter = voice.filter.b0 != 0 && (voice.filter.cutoff < 0xFE || voice.filter.resonance != 0);
    match (&sample.data, sample.stereo, filter) {
        (Data::Nothing, ..) => {}
        (Data::Eight(data), false, false) => mix::<i8, 1, false>(voice, data, out, run),
        (Data::Eight(data), false, true) => mix::<i8, 1, true>(voice, data, out, run),
        (Data::Eight(data), true, false) => mix::<i8, 2, false>(voice, data, out, run),
        (Data::Eight(data), true, true) => mix::<i8, 2, true>(voice, data, out, run),
        (Data::Sixteen(data), false, false) => mix::<i16, 1, false>(voice, data, out, run),
        (Data::Sixteen(data), false, true) => mix::<i16, 1, true>(voice, data, out, run),
        (Data::Sixteen(data), true, false) => mix::<i16, 2, false>(voice, data, out, run),
        (Data::Sixteen(data), true, true) => mix::<i16, 2, true>(voice, data, out, run),
    }
}

/// Точка между последним кадром повтора и следующим за ним: следующий — это снова начало повтора (или, если повтор туда-обратно, опять
/// последний). Мешатель об этом не знает и берёт то, что лежит за концом повтора. Поэтому на время кладём туда нужные отсчёты.
#[derive(Default)]
struct Patch {
    at: usize,
    size: usize,
    saved: [i16; 4],
}
impl Patch {
    fn put(&mut self, sample: &mut Sample, voice: &Voice) {
        fn swap<P: Point>(data: &mut [P], patch: &mut Patch, start: usize, channels: usize, both: bool, narrow: impl Fn(P) -> i16) {
            let end = patch.at;
            for i in 0..patch.size {
                let (frame, side) = (i / channels, i % channels);
                let from = if both { end.checked_sub((frame + 1) * channels) } else { Some(start + frame * channels) };
                let new = from.and_then(|from| data.get(from + side).copied()).unwrap_or_default();
                if let Some(place) = data.get_mut(end + i) {
                    patch.saved[i] = narrow(*place);
                    *place = new;
                }
            }
        }
        self.size = 0;
        if !sample.looped || !sample.there() {
            return;
        }
        let channels = if sample.stereo { 2 } else { 1 };
        (self.at, self.size) = (voice.end as usize * channels, 2 * channels);
        let (start, both) = (voice.start as usize * channels, voice.flags & voice::BOTH_WAYS != 0);
        match &mut sample.data {
            Data::Eight(data) => swap(data, self, start, channels, both, i16::from),
            Data::Sixteen(data) => swap(data, self, start, channels, both, |point| point),
            Data::Nothing => {}
        }
    }
    fn undo(&mut self, sample: &mut Sample) {
        let range = self.at..self.at + self.size;
        match &mut sample.data {
            Data::Eight(data) => data.get_mut(range).into_iter().flatten().zip(self.saved).for_each(|(place, old)| *place = old as i8),
            Data::Sixteen(data) => data.get_mut(range).into_iter().flatten().zip(self.saved).for_each(|(place, old)| *place = old),
            Data::Nothing => {}
        }
        self.size = 0;
    }
}

/// Свести на нет звук, который оборвался: от последнего отсчёта до нуля по параболе.
fn fade_out(voice: &mut Voice, out: &mut [i32], frames: usize) {
    let last = core::mem::take(&mut voice.last);
    let count = frames.min(out.len() / 2) as i32;
    if last == [0, 0] || count <= 0 {
        return;
    }
    let step = (1 << 24) / count;
    let mut left = step * count;
    for pair in out.chunks_exact_mut(2) {
        left -= step;
        if left <= 0 {
            break;
        }
        let part = (left >> 8) as u32;
        let part = i64::from(part.wrapping_mul(part));
        pair[0] += (part * i64::from(last[0]) >> 32) as i32;
        pair[1] += (part * i64::from(last[1]) >> 32) as i32;
    }
}
fn holds(voice: &Voice, sample: &Sample) -> bool {
    sample.held && voice.flags & voice::RELEASED == 0
}
fn loops(voice: &Voice, sample: &Sample) -> bool {
    sample.looped || holds(voice, sample)
}
/// Отсюда досюда играть сейчас: повтор «пока держат клавишу», обычный повтор или вся запись.
fn set_ends(voice: &mut Voice, sample: &Sample) {
    let (start, end, both) = if holds(voice, sample) {
        (sample.held_start, sample.held_end, sample.held_both)
    } else if sample.looped {
        (sample.start, sample.end, sample.both)
    } else {
        (0, sample.length, false)
    };
    (voice.start, voice.end) = (start, end);
    voice.flags = voice.flags & !voice::BOTH_WAYS | if both { voice::BOTH_WAYS } else { 0 };
}
/// Дошли до конца повтора: вернуться к началу или повернуть. Ответ — это первый раз, и края повтора сменились.
fn turn(voice: &mut Voice, sample: &Sample, shorter: i32) -> bool {
    let first = voice.flags & voice::LOOPED == 0;
    voice.flags |= voice::LOOPED;
    if first {
        set_ends(voice, sample);
    }
    let (start, end) = (f64::from(voice.start), f64::from(voice.end));
    if voice.flags & voice::BOTH_WAYS != 0 {
        voice.flags ^= voice::BACKWARDS;
        voice.at = if voice.flags & voice::BACKWARDS != 0 { end * 2.0 - f64::from(shorter) - voice.at } else { start * 2.0 - voice.at };
    } else {
        voice.at += if voice.flags & voice::BACKWARDS != 0 { end - start } else { start - end };
    }
    voice.at = voice.at.min(f64::from(sample.length + 1));
    first
}
/// Насколько громок голос: смотрим несколько точек его записи.
fn loudness(voice: &Voice, sample: &Sample, from: f64) -> u8 {
    fn peak<P: Point>(data: &[P], from: usize, to: usize) -> i32 {
        let (from, to) = (from.min(to).min(data.len()), from.max(to).min(data.len()));
        let step = ((to - from) / 16).max(1);
        data[from..to].iter().step_by(step).map(|point| point.wide().abs()).max().unwrap_or(0)
    }
    let channels = if sample.stereo { 2 } else { 1 };
    let (from, to) = (from.max(0.0) as usize * channels, voice.at.max(0.0) as usize * channels);
    // Ушли за повтор и вернулись — отрезок наоборот; смотрим его же, это всё равно тот же звук.
    let peak = match &sample.data {
        Data::Nothing => 0,
        Data::Eight(data) => peak(data, from, to),
        Data::Sixteen(data) => peak(data, from, to),
    };
    ((peak >> 7) * voice.volume.min(1024) >> 10).min(255) as u8
}

impl Player {
    pub fn set_place(&mut self, index: usize, at: f64, start: bool) {
        let voice = &mut self.voices[index];
        if voice.flags & voice::QUEUED != 0 {
            voice.flags &= !voice::QUEUED;
            match voice.next {
                None => voice.flags |= voice::PAUSED,
                Some(next) if next != voice.sample => self.swap_sample(index, next),
                Some(_) => {}
            }
            self.voices[index].flags |= voice::LOOPED;
        }
        let shorter = self.shorter();
        let voice = &mut self.voices[index];
        let Some(sample) = self.m.samples.get(voice.sample) else { return };
        voice.at = at;
        set_ends(voice, sample);
        let end = f64::from(voice.end);
        if voice.at >= end {
            voice.at = end;
            if voice.flags & voice::BACKWARDS == 0 && loops(voice, sample) {
                turn(voice, sample, shorter);
            }
        } else if voice.flags & voice::BACKWARDS != 0 && voice.at <= 0.1 {
            voice.at = end; // назад играют с конца
        }
        if start {
            voice.no_click();
        }
    }
    /// Impulse Tracker укорачивает повтор «туда и обратно» на один кадр.
    fn shorter(&self) -> i32 {
        i32::from(self.m.tracker == Tracker::ImpulseTracker)
    }
    /// Сменить запись на ходу: громкость и место между колонками остаются.
    fn swap_sample(&mut self, index: usize, sample: usize) {
        let (volume, pan) = (self.voices[index].volume, self.voices[index].pan);
        self.set_sample(index, sample, false);
        let voice = &mut self.voices[index];
        voice.flags |= voice::LOOPED;
        (voice.volume, voice.pan) = (volume, pan);
    }
    /// Запись кончилась.
    fn sample_ended(&mut self, index: usize) {
        if let Some(channel) = self.voices[index].channel {
            self.channels[channel].state |= state::SAMPLE_END;
        }
        self.voices[index].active = false;
        if self.m.has(quirk::END_FREES) {
            self.end_voice(index);
        }
    }

    /// Сыграть один тик: `sum` получает звук всех голосов. При перемотке (`silent`) голоса только идут по своим записям.
    pub fn mix_tick(&mut self, frames: usize) {
        self.sum.clear();
        self.sum.resize(frames * 2, 0);
        for index in 0..self.voices.len() {
            let voice = &mut self.voices[index];
            voice.level = 0;
            if voice.flags & voice::CLICK != 0 {
                fade_out(voice, &mut self.sum, frames / 8);
                voice.flags &= !voice::CLICK;
            }
            if voice.channel.is_some() {
                self.mix_voice(index, frames);
            }
        }
    }
    fn mix_voice(&mut self, index: usize, frames: usize) {
        if self.voices[index].period < 1.0 {
            return self.free_voice(index);
        }
        let shorter = self.shorter();
        self.voices[index].at = self.voices[index].at.max(0.0);
        if self.voices[index].flags & voice::PAUSED != 0 {
            // Играть нечего, пока не ждёт другая запись.
            let voice = &mut self.voices[index];
            let next = voice.next.filter(|_| voice.flags & voice::QUEUED != 0);
            let Some(next) = next else {
                voice.flags &= !voice::QUEUED;
                return;
            };
            self.swap_sample(index, next);
            let voice = &mut self.voices[index];
            set_ends(voice, &self.m.samples[voice.sample]);
            voice.at = f64::from(voice.start);
        }
        let voice = &mut self.voices[index];
        let mut volume = voice.volume;
        if self.m.mix_usual > 0 && self.m.mix != self.m.mix_usual {
            volume = volume * self.m.mix / self.m.mix_usual;
        }
        let mut sides = if voice.pan == SURROUND { [volume * 0x80, -volume * 0x80] } else { [volume * (0x80 - voice.pan), volume * (0x80 + voice.pan)] };
        let from = voice.at;
        let mut patch = Patch::default();
        let mut current = voice.sample;
        let Some(sample) = self.m.samples.get_mut(current) else { return };
        set_ends(voice, sample);
        let step = USUAL * f64::from(self.m.c4) / f64::from(self.rate) / voice.period;
        if !(0.001..=32767.0).contains(&step) {
            return;
        }
        patch.put(sample, voice);
        let mut ramp = frames / 8;
        let grows = [0, 1].map(|side| (sides[side] - voice.old[side]) / ramp.max(1) as i32);
        // Тик играем кусками: от места до конца повтора, снова от начала…
        let (mut done, mut tries) = (0, frames);
        while done < frames {
            let voice = &mut self.voices[index];
            let sample = &mut self.m.samples[current];
            let backwards = voice.flags & voice::BACKWARDS != 0;
            let left = if backwards { voice.at - f64::from(voice.start) } else { f64::from(voice.end) - voice.at };
            let count = if left > 0.0 {
                ceil(left / step).min((frames - done) as f64) as usize
            } else {
                // Крошечный повтор и большой шаг: поворачиваем, пока не попадём внутрь, но не вечно.
                tries -= 1;
                if tries == 0 {
                    break;
                }
                0
            };
            let forward = if backwards { -step } else { step };
            let out = &mut self.sum[done * 2..(done + count) * 2];
            if voice.volume != 0 && count > 0 && sample.there() {
                if !self.silent {
                    let before = [out[count * 2 - 2], out[count * 2 - 1]];
                    let run = Run {
                        step: (forward * 65536.0) as i32,
                        volume: [sides[0] >> 8, sides[1] >> 8],
                        ramp: if grows == [0, 0] { 0 } else { ramp.min(count) },
                        grows,
                    };
                    mix_sample(voice, sample, out, &run);
                    voice.last = [out[count * 2 - 2] - before[0], out[count * 2 - 1] - before[1]];
                }
                ramp = ramp.saturating_sub(count);
                voice.old = [voice.old[0] + count as i32 * grows[0], voice.old[1] + count as i32 * grows[1]];
            }
            voice.at += forward * count as f64;
            done += count;
            let queued = voice.flags & voice::QUEUED != 0;
            if !loops(voice, sample) && !queued {
                if done < frames {
                    fade_out(voice, &mut self.sum[done * 2..], frames / 8);
                    self.sample_ended(index);
                    sides = [0, 0];
                }
                break;
            }
            let past = if backwards { voice.at <= f64::from(voice.start) } else { voice.at >= f64::from(voice.end) };
            if done == frames && !past {
                break;
            }
            if queued {
                // ProTracker: нынешняя запись дошла до конца повтора — вступает та, что ждала.
                fade_out(voice, &mut self.sum[done * 2..], frames / 8);
                let (next, looped) = (voice.next, loops(voice, sample));
                patch.undo(sample);
                let Some(next) = next.filter(|&next| looped || self.m.samples[next].looped) else {
                    voice.flags = voice.flags & !voice::QUEUED | voice::PAUSED;
                    self.sample_ended(index);
                    sides = [0, 0];
                    break;
                };
                self.swap_sample(index, next);
                current = next;
                let voice = &mut self.voices[index];
                let sample = &mut self.m.samples[current];
                set_ends(voice, sample);
                patch.put(sample, voice);
                voice.at = f64::from(voice.start);
                continue;
            }
            if turn(voice, sample, shorter) {
                patch.undo(sample);
                patch.put(sample, voice);
            }
        }
        patch.undo(&mut self.m.samples[current]);
        let voice = &mut self.voices[index];
        voice.old = sides;
        if voice.channel.is_some() {
            voice.level = loudness(voice, &self.m.samples[current], from);
        }
    }
}
