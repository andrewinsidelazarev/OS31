//! ЭФФЕКТЫ: что, кроме ноты, написано в клетке узора. Здесь эффект только запоминают — на первом тике строки; действует он дальше, в
//! `player.rs`. Ноль в параметре обычно значит «как в прошлый раз», поэтому у каждого эффекта есть память.
use crate::{
    player::{Channel, Player, TEMPO_LEAST, now, paused, state},
    song::{Event, Tracker, quirk},
    voices::voice,
};

/// Номера эффектов. До 0x21 — как в файлах MOD и XM, дальше — свои: к ним разборщики приводят эффекты S3M и IT.
pub const ARPEGGIO: u8 = 0x00;
pub const PORTA_UP: u8 = 0x01;
pub const PORTA_DOWN: u8 = 0x02;
pub const TONE_PORTA: u8 = 0x03;
pub const VIBRATO: u8 = 0x04;
pub const TONE_AND_VOLUME: u8 = 0x05;
pub const VIBRATO_AND_VOLUME: u8 = 0x06;
pub const TREMOLO: u8 = 0x07;
pub const SET_PAN: u8 = 0x08;
pub const OFFSET: u8 = 0x09;
pub const VOLUME_SLIDE: u8 = 0x0A;
pub const JUMP: u8 = 0x0B;
pub const SET_VOLUME: u8 = 0x0C;
pub const BREAK: u8 = 0x0D;
pub const EXTENDED: u8 = 0x0E;
pub const SPEED: u8 = 0x0F;
pub const SONG_VOLUME: u8 = 0x10;
pub const SONG_SLIDE: u8 = 0x11;
pub const KEY_OFF: u8 = 0x14;
pub const ENVELOPE_AT: u8 = 0x15;
pub const PAN_SLIDE: u8 = 0x19;
pub const MULTI_RETRIG: u8 = 0x1B;
pub const TREMOR: u8 = 0x1D;
pub const EXTRA_FINE: u8 = 0x21;

pub const TRACK_VOLUME: u8 = 0x80;
pub const TRACK_SLIDE: u8 = 0x81;
pub const OLD_NOTES: u8 = 0x83;
pub const TEMPO_IT: u8 = 0x87;
pub const ROW_DELAY: u8 = 0x88;
pub const PAN_SLIDE_IT: u8 = 0x89;
pub const PANBRELLO: u8 = 0x8A;
pub const PANBRELLO_WAVE: u8 = 0x8B;
pub const HIGH_OFFSET: u8 = 0x8C;
pub const SURROUND: u8 = 0x8D;
pub const BREAK_HEX: u8 = 0x8E;
pub const REVERSE: u8 = 0x8F;
pub const SCREAM_SPEED: u8 = 0xA3;
pub const VOLUME_SLIDE_2: u8 = 0xA4;
pub const TEMPO: u8 = 0xAB;
pub const FINE_VIBRATO: u8 = 0xAC;
pub const SCREAM_ARPEGGIO: u8 = 0xB4;
pub const PAN_SLIDE_ONCE: u8 = 0xB5;
pub const MACRO_SET: u8 = 0xBD;
pub const MACRO: u8 = 0xBE;
pub const MACRO_SMOOTH: u8 = 0xBF;
pub const VOLUME_UP: u8 = 0xC0;
pub const VOLUME_DOWN: u8 = 0xC1;
pub const FINE_VOLUME_UP: u8 = 0xC2;
pub const FINE_VOLUME_DOWN: u8 = 0xC3;

/// Дополнительные эффекты: старшая цифра параметра у `EXTENDED`.
pub const FINE_UP: u8 = 0x1;
pub const FINE_DOWN: u8 = 0x2;
pub const STEPS: u8 = 0x3;
pub const VIBRATO_WAVE: u8 = 0x4;
pub const FINE_TUNE: u8 = 0x5;
pub const LOOP: u8 = 0x6;
pub const TREMOLO_WAVE: u8 = 0x7;
pub const PAN_16: u8 = 0x8;
pub const RETRIG: u8 = 0x9;
pub const LOUDER: u8 = 0xA;
pub const QUIETER: u8 = 0xB;
pub const CUT: u8 = 0xC;
pub const DELAY: u8 = 0xD;
pub const PATTERN_DELAY: u8 = 0xE;

pub fn is_tone_porta(effect: u8) -> bool {
    effect == TONE_PORTA || effect == TONE_AND_VOLUME
}
/// Две цифры параметра: «вверх» и «вниз».
fn digits(value: i32) -> (i32, i32) {
    (value >> 4, value & 15)
}
/// Ноль — как в прошлый раз.
fn recall(value: i32, memory: &mut i32) -> i32 {
    if value != 0 {
        *memory = value;
    }
    *memory
}
/// На сколько менять громкость, если сказано и «громче», и «тише»: одни верят первому, другие — второму.
fn volume_step(value: i32, down_wins: bool) -> i32 {
    let (up, down) = digits(value);
    if down != 0 && (down_wins || up == 0) { -down } else { up }
}
/// Скольжение громкости: у него есть и точный вид — один раз за строку.
fn volume_slide(channel: &mut Channel, value: i32, quirks: u32) {
    let value = recall(value, &mut channel.volume_slide.memory);
    if value == 0 {
        return;
    }
    let ((up, down), fine) = (digits(value), quirks & quirk::FINE != 0);
    if fine && down == 15 && up != 0 {
        return fine_volume(channel, up);
    }
    if fine && up == 15 && down != 0 {
        return fine_volume(channel, -down);
    }
    channel.now |= now::VOLUME_SLIDE;
    channel.volume_slide.step = volume_step(value, quirks & quirk::DOWN_WINS != 0);
    if fine && (up == 15 || down == 15) {
        fine_volume(channel, channel.volume_slide.step);
    }
}
fn fine_volume(channel: &mut Channel, step: i32) {
    channel.now |= now::FINE_VOLUME;
    channel.volume_slide.once = step;
}
fn fine_pitch(channel: &mut Channel, step: f64) {
    channel.now |= now::FINE_PITCH;
    channel.pitch_once = step;
}

impl Player {
    pub fn effect(&mut self, index: usize, event: &Event, column: usize) {
        let quirks = self.m.quirks;
        let has = |quirk: u32| quirks & quirk != 0;
        let scream = has(quirk::SCREAM_BUGS);
        let kind = event.effect[column];
        let value = i32::from(event.value[column]);
        let c = &mut self.channels[index];
        if self.m.tracker != Tracker::ImpulseTracker {
            c.porta_key = c.key;
        }
        // У Scream Tracker 3 память одна на все эффекты.
        macro_rules! recall {
            ($($memory:tt)+) => { if scream { recall(value, &mut c.volume_slide.memory) } else { recall(value, &mut c.$($memory)+) } };
        }
        // Эти запоминают и у себя, и в общей памяти.
        macro_rules! recall_both {
            ($($memory:tt)+) => {{
                let value = recall(value, &mut c.$($memory)+);
                if scream && value != 0 {
                    c.volume_slide.memory = value;
                }
                value
            }};
        }
        let once_in_scream = |c: &mut Channel| if scream { recall(value, &mut c.volume_slide.memory) } else { value };
        match kind {
            ARPEGGIO | SCREAM_ARPEGGIO => {
                let value = if kind == SCREAM_ARPEGGIO { recall!(chord_memory) } else { value };
                if value != 0 || !has(quirk::ARPEGGIO_MEMORY) {
                    (c.chord, c.chord_size) = ([0, value >> 4, value & 15], 3);
                }
            }
            PORTA_UP | PORTA_DOWN => {
                let (up, apart) = (kind == PORTA_UP, has(quirk::FAST_BUGS));
                let value = if !up && apart { recall!(pitch_down_memory) } else { recall!(pitch_memory) };
                let sign = if up { -1 } else { 1 };
                match value >> 4 {
                    15 if has(quirk::FINE) && (column == 0 || !has(quirk::NO_FINE_IN_VOLUME)) => {
                        if value & 15 != 0 {
                            fine_pitch(c, f64::from(sign * (value & 15)));
                        }
                    }
                    14 if has(quirk::FINE) && (column == 0 || !has(quirk::NO_FINE_IN_VOLUME)) => fine_pitch(c, f64::from(sign * (value & 15)) * 0.25),
                    _ if value != 0 => {
                        c.now |= now::PITCH_SLIDE;
                        c.pitch_slide = sign * value;
                        if has(quirk::ONE_SLIDE_MEMORY) {
                            c.porta_memory = value;
                        }
                    }
                    _ => {}
                }
            }
            TONE_PORTA => {
                let value = recall_both!(porta_memory);
                if value != 0 {
                    if has(quirk::ONE_SLIDE_MEMORY) {
                        c.pitch_memory = value;
                    }
                    c.porta_step += value;
                }
                if !(has(quirk::STRAY_PORTA) && event.note == 0 && c.porta_way == 0) {
                    self.tone_porta(index, event.note);
                }
            }
            VIBRATO | FINE_VIBRATO => {
                let (speed, depth) = digits(recall_both!(vibrato_memory));
                c.now |= now::VIBRATO;
                c.vibrato.set(if kind == VIBRATO { depth << 2 } else { depth }, speed);
            }
            TONE_AND_VOLUME => {
                c.porta_step += if scream { c.volume_slide.memory } else { c.porta_memory };
                if self.tone_porta(index, event.note) {
                    volume_slide(&mut self.channels[index], value, quirks);
                }
            }
            VIBRATO_AND_VOLUME => {
                c.now |= now::VIBRATO;
                volume_slide(c, value, quirks);
            }
            TREMOLO => {
                let (speed, depth) = digits(recall!(tremolo_memory));
                c.now |= now::TREMOLO;
                c.tremolo.set(depth, speed);
            }
            SET_PAN if has(quirk::PROTRACKER) => {}
            SET_PAN => (c.pan, c.surround, c.swing_pan) = (value, false, 0),
            OFFSET => {
                // Fasttracker 2 запоминает сдвиг, только когда он сработал: это делает events.rs.
                let value = if !has(quirk::FAST_BUGS) {
                    recall!(offset_memory)
                } else if value != 0 {
                    value
                } else {
                    c.offset_memory
                };
                c.now |= now::OFFSET;
                if event.note != 0 {
                    c.offset = c.offset & !0xFFFF | value << 8;
                }
                if event.note != 0 || event.instrument != 0 {
                    c.offset_more = value << 8;
                }
            }
            VOLUME_SLIDE => volume_slide(c, value, quirks),
            VOLUME_SLIDE_2 if value != 0 => {
                c.now |= now::VOLUME_SLIDE_2;
                c.volume_slide_2.step = volume_step(value, false);
            }
            JUMP => self.flow.jump_to(&self.m, value as usize),
            SET_VOLUME => {
                c.now |= now::NEW_VOLUME;
                c.volume = value;
            }
            BREAK => self.flow.leave(&self.m, (value >> 4) as usize * 10 + (value & 15) as usize),
            BREAK_HEX => self.flow.leave(&self.m, value as usize),
            EXTENDED => {
                let value = once_in_scream(c);
                self.extended(index, event, (value >> 4) as u8, value & 15);
            }
            SPEED if value >= 0x20 => self.tempo = value,
            SPEED if value != 0 => self.speed = value,
            SCREAM_SPEED => {
                let value = once_in_scream(c);
                if value != 0 {
                    self.speed = value;
                }
            }
            TEMPO => self.tempo = value.max(TEMPO_LEAST),
            TEMPO_IT => match digits(value) {
                (0, down) => {
                    c.now |= now::TEMPO_SLIDE;
                    if down != 0 {
                        c.tempo_slide = -down;
                    }
                }
                (1, up) => {
                    c.now |= now::TEMPO_SLIDE;
                    c.tempo_slide = up;
                }
                _ => self.tempo = value.max(TEMPO_LEAST),
            },
            ROW_DELAY if !self.flow.again_set => (self.flow.again, self.flow.again_set, self.flow.again_first) = (value, true, true),
            VOLUME_UP | VOLUME_DOWN | FINE_VOLUME_UP | FINE_VOLUME_DOWN => {
                let value = recall!(volume_slide_2.memory);
                let step = if matches!(kind, VOLUME_UP | FINE_VOLUME_UP) { value } else { -value };
                if matches!(kind, VOLUME_UP | VOLUME_DOWN) {
                    c.now |= now::VOLUME_SLIDE_2;
                    c.volume_slide_2.step = step;
                } else {
                    c.now |= now::FINE_VOLUME_2;
                    c.volume_slide_2.once = step;
                }
            }
            SONG_VOLUME => self.volume = value.min(self.m.volume_top),
            SONG_SLIDE => {
                let value = recall(value, &mut c.song_slide.memory);
                if value != 0 {
                    c.now |= now::SONG_SLIDE;
                    let (up, down) = digits(value);
                    (c.song_slide.step, c.song_slide.once) = match has(quirk::FINE) {
                        true if down == 15 && up != 0 => (0, up),
                        true if up == 15 && down != 0 => (0, -down),
                        _ => (volume_step(value, false), 0),
                    };
                }
            }
            KEY_OFF => c.key_off = value + 1,
            ENVELOPE_AT => {
                // Ошибка Fasttracker 2: место между колонками сдвигается, только если держится огибающая громкости.
                if !has(quirk::FAST_BUGS) || self.m.instruments.get(c.instrument()).is_some_and(|instrument| instrument.loudness.holds) {
                    c.place_at = value;
                }
                (c.loudness_at, c.pitch_at) = (value, value);
            }
            PAN_SLIDE | PAN_SLIDE_ONCE => {
                let (left, right) = digits(if kind == PAN_SLIDE { recall!(pan_slide.memory) } else { value });
                c.now |= now::PAN_SLIDE;
                c.pan_slide.step = right - left;
            }
            PAN_SLIDE_IT => {
                c.now |= now::PAN_SLIDE;
                (c.pan_slide.step, c.pan_slide.once) = match digits(value) {
                    (0, 0) => (c.pan_slide.step, c.pan_slide.once),
                    (15, right) => (0, right),
                    (left, 15) => (0, -left),
                    (left, right) => (right - left, 0),
                };
            }
            MULTI_RETRIG => {
                let value = once_in_scream(c);
                if value != 0 {
                    (c.retrig_kind, c.retrig) = ((value >> 4) as usize, value & 15);
                }
                if event.note != 0 {
                    c.retrig_left = c.retrig + 1;
                }
                c.now |= now::RETRIG;
            }
            TREMOR => {
                let least = i32::from(self.m.tracker != Tracker::FastTracker);
                // По старым правилам Impulse Tracker и звук, и тишина длятся на тик дольше записанного.
                let more = i32::from(self.m.has(quirk::OLD_EFFECTS));
                let (up, down) = digits(recall!(tremor_memory));
                (c.tremor_up, c.tremor_down) = ((up + more).max(least), (down + more).max(least));
                c.now |= now::TREMOR;
            }
            EXTRA_FINE => {
                let down = match value >> 4 {
                    1 => false,
                    2 => true,
                    _ => return,
                };
                let value = value & 15;
                let memory = if scream { &mut c.volume_slide.memory } else { &mut c.fine_pitch_memory[2 + usize::from(down)] };
                let value = f64::from(recall(value, memory)) * 0.25;
                fine_pitch(c, if down { value } else { -value });
            }
            SURROUND => c.surround = value != 0,
            REVERSE => self.play_backwards(index, value != 0),
            TRACK_VOLUME if value <= 64 => c.track_volume = value,
            TRACK_SLIDE => {
                let value = recall(value, &mut c.track_slide.memory);
                let (up, down) = digits(value);
                if value == 0 {
                } else if has(quirk::FINE) && (up == 15 && down != 0 || down == 15 && up != 0) {
                    c.now |= now::FINE_TRACK;
                    c.track_slide.once = if up == 15 && down != 0 { -down } else { up };
                } else {
                    c.now |= now::TRACK_SLIDE;
                    c.track_slide.step = volume_step(value, has(quirk::DOWN_WINS));
                }
            }
            OLD_NOTES => match value {
                0..=2 => self.past_notes(index, [crate::song::NEW_NOTE_CUT, crate::song::NEW_NOTE_OFF, crate::song::NEW_NOTE_FADE][value as usize]),
                3..=6 => self.set_action(index, value - 3),
                7..=12 => {
                    let which = [paused::LOUDNESS, paused::PLACE, paused::PITCH][(value as usize - 7) / 2];
                    c.paused = if value % 2 == 1 { c.paused | which } else { c.paused & !which };
                }
                _ => {}
            },
            MACRO_SET => c.order_kind = (value & 15) as usize,
            MACRO => {
                c.now |= now::MACRO;
                (c.order, c.order_step) = (value as f32, 0.0);
            }
            MACRO_SMOOTH if self.speed != 0 && c.order < 128.0 => {
                c.now |= now::MACRO;
                c.order_to = value as f32;
                c.order_step = (c.order_to - c.order) / self.speed as f32;
            }
            PANBRELLO => {
                c.now |= now::PANBRELLO;
                c.panbrello.set((value & 15) << 4, value >> 4);
            }
            PANBRELLO_WAVE => c.panbrello.kind = value & 3,
            HIGH_OFFSET => c.offset = c.offset & 0xFFFF | value << 16,
            _ => {}
        }
    }

    fn extended(&mut self, index: usize, event: &Event, kind: u8, value: i32) {
        let scream = self.m.has(quirk::SCREAM_BUGS);
        let c = &mut self.channels[index];
        match kind {
            FINE_UP | FINE_DOWN => {
                let memory = if scream { &mut c.volume_slide.memory } else { &mut c.fine_pitch_memory[usize::from(kind == FINE_DOWN)] };
                let value = recall(value, memory);
                if value != 0 {
                    fine_pitch(c, f64::from(if kind == FINE_UP { -value } else { value }));
                }
            }
            STEPS if value != 0 => c.state |= state::STEPS,
            STEPS => c.state &= !state::STEPS,
            VIBRATO_WAVE => c.vibrato.kind = value & 3,
            TREMOLO_WAVE => c.tremolo.kind = value & 3,
            FINE_TUNE if event.note > 0 || !self.m.has(quirk::FAST_BUGS) => c.fine = i32::from((value << 4) as i8),
            LOOP => self.flow.repeat(&self.m, index, self.row, value),
            PAN_16 => (c.pan, c.surround, c.swing_pan) = (value << 4, false, 0),
            RETRIG => {
                c.now |= now::RETRIG;
                (c.retrig, c.retrig_left, c.retrig_kind) = (value, value + 1, 0);
            }
            LOUDER | QUIETER => {
                let memory = match (scream, kind) {
                    (true, _) => &mut c.volume_slide.memory,
                    (_, LOUDER) => &mut c.fine_up_memory,
                    _ => &mut c.fine_down_memory,
                };
                let value = recall(value, memory);
                fine_volume(c, if kind == LOUDER { value } else { -value });
            }
            CUT => {
                c.now |= now::RETRIG;
                c.state |= state::CUT;
                (c.retrig, c.retrig_left, c.retrig_kind) = (value + 1, value + 1, 16);
            }
            PATTERN_DELAY if self.m.tracker != Tracker::ScreamTracker || self.flow.delay == 0 => self.flow.delay = value,
            _ => {}
        }
    }
    /// Скользить к ноте; ноты нет — к прежней. `false` — инструмента у дорожки нет.
    fn tone_porta(&mut self, index: usize, note: u8) -> bool {
        let c = &self.channels[index];
        let Some(instrument) = self.m.instruments.get(c.instrument()).filter(|instrument| !instrument.voicings.is_empty()) else { return false };
        let key = |key: i32| usize::try_from(key).ok().and_then(|key| instrument.keys.get(key)).copied();
        let which = key(c.key).map_or(0, |(which, _)| usize::from(which));
        let voicing = instrument.voicings.get(which).unwrap_or(&instrument.voicings[0]);
        let to = (1..=crate::song::KEYS as u8).contains(&note).then(|| {
            let shift = voicing.shift + key(c.porta_key).map_or(0, |(_, shift)| i32::from(shift));
            self.period(i32::from(note) - 1 + shift, c.fine)
        });
        let c = &mut self.channels[index];
        if let Some(to) = to {
            c.porta_to = to;
        }
        c.porta_way = if c.period < c.porta_to { 1 } else { -1 };
        c.now |= now::PORTA;
        true
    }

    // ---- Приказы MIDI ----

    /// Фильтром в IT управляют приказами MIDI: песня хранит их текстом и подставляет в них параметр эффекта. Выполнять надо раньше
    /// громкости и высоты: от приказа зависит фильтр.
    pub fn midi_order(&mut self, index: usize) {
        let c = &mut self.channels[index];
        if !c.is(now::MACRO) || self.m.quirks & quirk::FILTER == 0 {
            return;
        }
        if c.order_step != 0.0 {
            c.order += c.order_step;
            if (c.order_step > 0.0) == (c.order > c.order_to) && c.order != c.order_to {
                (c.order, c.order_step) = (c.order_to, 0.0);
            }
        } else if self.tick != 0 {
            return;
        }
        let value = c.order as i32;
        let kind = c.order_kind;
        let text = self.m.macros.as_ref().map(|macros| if value >= 0x80 { macros.fixed.get(value as usize - 0x80) } else { macros.active.get(kind) });
        match text {
            Some(Some(&text)) => self.obey(index, &text, value),
            Some(None) => {}
            None if (0x80..0x90).contains(&value) => self.channels[index].resonance = (value - 0x80) << 4,
            None if value < 0x80 && kind == 0 => self.channels[index].cutoff = value << 1,
            None => {}
        }
    }
    fn obey(&mut self, index: usize, text: &[u8], value: i32) {
        let mut text = text.split(|&letter| letter == 0).next().unwrap_or(&[]);
        let mut low = None;
        while !text.is_empty() {
            let mut kind = None;
            let mut byte = self.midi_byte(index, &mut text, &mut low, value);
            if byte == Some(0xF0) {
                byte = self.midi_byte(index, &mut text, &mut low, value);
                kind = byte.filter(|byte| matches!(byte, 0xF0 | 0xF1));
            }
            let Some(kind) = kind else {
                if matches!(byte, Some(0xFA | 0xFC | 0xFF)) {
                    (self.channels[index].cutoff, self.channels[index].resonance) = (254, 0); // «начать», «остановить», «сброс» открывают фильтр
                }
                continue;
            };
            let what = self.midi_byte(index, &mut text, &mut low, value);
            let how = self.midi_byte(index, &mut text, &mut low, value);
            if let (0xF0, Some(what), Some(how @ 0..0x80)) = (kind, what, how) {
                match what {
                    0 => self.channels[index].cutoff = how << 1,
                    1 => self.channels[index].resonance = how << 1,
                    _ => {}
                }
            }
        }
    }
    fn midi_byte(&self, index: usize, text: &mut &[u8], low: &mut Option<i32>, value: i32) -> Option<i32> {
        let high = self.midi_digit(index, text, low, value);
        let lower = self.midi_digit(index, text, low, value);
        Some(high? << 4 | lower?)
    }
    /// Очередная цифра: написанная прямо или подставленная вместо буквы; подставленных сразу две, вторая ждёт в `low`.
    fn midi_digit(&self, index: usize, text: &mut &[u8], low: &mut Option<i32>, value: i32) -> Option<i32> {
        if let Some(digit) = low.take() {
            return Some(digit);
        }
        let c = &self.channels[index];
        while let Some((&letter, rest)) = text.split_first() {
            *text = rest;
            let byte = match letter {
                b'0'..=b'9' => return Some(i32::from(letter - b'0')),
                b'A'..=b'F' => return Some(i32::from(letter - b'A') + 10),
                b'c' => return Some(0),
                b'z' => value,
                b'n' => c.key & 0x7F,
                b'h' => index as i32,
                b'o' => c.offset_memory,
                b'm' => i32::from(self.voice_of(index).is_some_and(|one| self.voices[one].flags & voice::BACKWARDS != 0)),
                b'v' => {
                    let own = self.m.instruments.get(c.instrument()).map_or(64, |instrument| instrument.volume);
                    let all = [self.volume, c.volume, c.track_volume, c.voicing_volume, own].iter().fold(1u32, |all, &one| all.wrapping_mul(one as u32));
                    ((all >> 24) as i32).clamp(1, 127)
                }
                b'u' => (c.loud >> 3).clamp(1, 127),
                b'x' => (c.place >> 1).clamp(0, 127),
                b'y' => (c.final_place >> 1).clamp(0, 127),
                b'a' | b'b' | b'p' | b's' => 0,
                _ => continue,
            };
            *low = Some(byte & 15);
            return Some(byte >> 4 & 15);
        }
        None
    }
}
