//! ГОЛОСА. Голос — это одна звучащая запись. У MOD, S3M и XM голосов столько же, сколько дорожек. У IT прежняя нота дорожки может
//! доигрывать рядом с новой, поэтому голоса раздают: дорожка уступает свой голос КАНАЛУ-ЗАПАСНОМУ, а сама берёт свободный. Каналы с
//! номерами меньше числа дорожек — сами дорожки, дальше — запасные.
use crate::{
    height::period_for_mixer,
    player::{Player, state},
    song::{NEW_NOTE_CUT, NEW_NOTE_FADE, NEW_NOTE_OFF, SAME_INSTRUMENT, SAME_NOTE, SAME_SAMPLE, quirk},
};

/// Флаги голоса.
pub mod voice {
    /// Клавишу отпустили.
    pub const RELEASED: u32 = 1 << 0;
    /// Громкость скачком упала до нуля: чтобы не щёлкнуло, остаток звука плавно сводим на нет.
    pub const CLICK: u32 = 1 << 1;
    /// Запись уже прошла свой повтор хотя бы раз.
    pub const LOOPED: u32 = 1 << 2;
    /// Идём по записи назад.
    pub const BACKWARDS: u32 = 1 << 3;
    /// Повтор — туда и обратно.
    pub const BOTH_WAYS: u32 = 1 << 4;
    /// Ждёт другая запись (ProTracker): она вступит, когда нынешняя дойдёт до конца повтора.
    pub const QUEUED: u32 = 1 << 5;
    pub const PAUSED: u32 = 1 << 6;
}
/// Голосов — не больше.
pub const VOICES: usize = 128;
/// Место между колонками, которого нет: левая и правая играют навстречу друг другу, и звук кажется идущим отовсюду.
pub const SURROUND: i32 = 0x8000;
/// Что стало с нотой запасного канала: то же, что `NEW_NOTE_…`; у дорожки — всегда «живая».
pub const ALIVE: i32 = 0x100;

/// Фильтр: пропускает низкие звуки и придерживает высокие. Два последних отсчёта каждой стороны и множители.
#[derive(Clone, Copy, Default)]
pub struct Filter {
    pub last: [[i32; 2]; 2],
    pub a0: i32,
    pub b0: i32,
    pub b1: i32,
    pub cutoff: i32,
    pub resonance: i32,
}
#[derive(Clone, Default)]
pub struct Voice {
    /// Кому отдан голос и на какой дорожке нота началась; `None` — свободен.
    pub channel: Option<usize>,
    pub root: usize,
    pub volume: i32,
    /// −128 — левая колонка, 127 — правая, `SURROUND` — отовсюду.
    pub pan: i32,
    pub period: f64,
    /// Место в записи, кадры.
    pub at: f64,
    /// Отсюда досюда играем сейчас.
    pub start: i32,
    pub end: i32,
    pub sample: usize,
    pub instrument: i32,
    pub key: i32,
    pub action: i32,
    pub flags: u32,
    pub active: bool,
    /// Запись, которая ждёт своей очереди; `None` — ждёт тишина.
    pub next: Option<usize>,
    /// Громкость сторон в прошлый раз и последний отсчёт, который голос добавил в общий звук.
    pub old: [i32; 2],
    pub last: [i32; 2],
    pub filter: Filter,
    /// Насколько громко голос звучал в этом тике, 0–255: для столбиков на экране.
    pub level: u8,
}
impl Voice {
    /// Освободить голос. Незаконченное сведение на нет — доиграть.
    pub fn free(&mut self) {
        *self = Voice { last: self.last, flags: self.flags & voice::CLICK, ..Voice::default() };
    }
    pub fn no_click(&mut self) {
        self.flags |= voice::CLICK;
        self.old = [0, 0];
    }
    pub fn set_volume(&mut self, volume: i32) {
        if volume == 0 {
            self.no_click();
        }
        self.volume = volume;
    }
    pub fn set_note(&mut self, note: i32) {
        self.period = period_for_mixer(note.min(149), 0);
        self.no_click();
    }
}

impl Player {
    pub fn voice_of(&self, channel: usize) -> Option<usize> {
        *self.map.get(channel)?
    }
    /// Замолчать совсем: песня начнётся с другого места.
    pub fn free_voices(&mut self) {
        self.voices.fill(Voice::default());
        self.map.fill(None);
    }
    pub fn free_voice(&mut self, voice: usize) {
        let Some(voice) = self.voices.get_mut(voice) else { return };
        voice.set_volume(0);
        let channel = voice.channel;
        self.leave_voice(channel);
    }
    /// То же, но звук уже сведён на нет.
    pub fn end_voice(&mut self, voice: usize) {
        let channel = self.voices[voice].channel;
        self.leave_voice(channel);
    }
    fn leave_voice(&mut self, channel: Option<usize>) {
        if let Some(channel) = channel
            && let Some(voice) = self.map[channel].take()
        {
            self.voices[voice].free();
        }
    }
    pub fn free_channel(&mut self, channel: usize) {
        if let Some(voice) = self.voice_of(channel) {
            self.free_voice(voice);
        }
    }
    /// Свободный голос; нет свободных — самый тихий из запасных каналов.
    fn take_voice(&mut self, channel: usize) -> Option<usize> {
        let voice = match self.voices.iter().position(|voice| voice.channel.is_none()) {
            Some(voice) => voice,
            None => {
                let tracks = self.m.tracks.len();
                let spare = self.voices.iter().enumerate().filter(|(_, voice)| voice.channel.is_some_and(|channel| channel >= tracks));
                let (quiet, voice) = spare.min_by_key(|(_, voice)| voice.volume)?;
                self.map[voice.channel?] = None;
                quiet
            }
        };
        (self.voices[voice].channel, self.voices[voice].root) = (Some(channel), channel);
        self.map[channel] = Some(voice);
        Some(voice)
    }

    pub fn set_volume(&mut self, channel: usize, volume: i32) {
        let Some(voice) = self.voice_of(channel) else { return };
        let mute = self.m.tracks.get(self.voices[voice].root).is_some_and(|track| track.mute);
        let volume = if mute { 0 } else { volume };
        self.voices[voice].set_volume(volume);
        if volume == 0 && channel >= self.m.tracks.len() {
            self.free_voice(voice);
        }
    }
    pub fn release(&mut self, channel: usize, released: bool) {
        let Some(voice) = self.voice_of(channel) else { return };
        let voice = &mut self.voices[voice];
        if !released {
            voice.flags &= !voice::RELEASED;
            return;
        }
        // Повтор «пока держат клавишу» кончается: дальше идём вперёд, если только и обычный повтор не туда-обратно.
        if let Some(sample) = self.m.samples.get(voice.sample)
            && sample.held
            && voice.flags & voice::RELEASED == 0
            && !sample.both
        {
            voice.flags &= !voice::BACKWARDS;
        }
        voice.flags |= voice::RELEASED;
    }
    pub fn play_backwards(&mut self, channel: usize, backwards: bool) {
        if let Some(voice) = self.voice_of(channel)
            && self.voices[voice].active
        {
            let flags = &mut self.voices[voice].flags;
            *flags = if backwards { *flags | voice::BACKWARDS } else { *flags & !voice::BACKWARDS };
        }
    }
    pub fn set_action(&mut self, channel: usize, action: i32) {
        if self.m.has(quirk::MANY_VOICES)
            && let Some(voice) = self.voice_of(channel)
        {
            self.voices[voice].action = action;
        }
    }
    /// На дорожке новая нота. Не повторяет ли этот голос её же? Тогда с ним надо поступить, как велит инструмент.
    fn check_same(&mut self, index: usize, channel: usize, new: &NewNote) {
        let mine = self.map[channel];
        let voice = &mut self.voices[index];
        if voice.channel.is_none() || voice.root != channel || voice.instrument != new.instrument {
            return;
        }
        if new.new_note == NEW_NOTE_CUT {
            return self.free_voice(index);
        }
        voice.action = new.new_note;
        let same = match new.same {
            SAME_INSTRUMENT => true,
            SAME_SAMPLE => Some(voice.sample) == new.sample,
            SAME_NOTE => voice.key == new.key,
            _ => false,
        };
        if !same {
            return;
        }
        if new.new_note == NEW_NOTE_OFF && new.same_does == NEW_NOTE_FADE {
            voice.action = NEW_NOTE_OFF;
        } else if new.same_does != NEW_NOTE_CUT {
            if Some(index) != mine || voice.action != 0 {
                voice.action = new.same_does;
            }
        } else {
            self.free_voice(index);
        }
    }
    /// Начать ноту на канале. Ответ — на какой канал ушла прежняя нота (тот же — никуда не ушла); `None` — голоса не нашлось.
    pub fn start_note(&mut self, channel: usize, new: &NewNote) -> Option<usize> {
        if new.same != 0 {
            for voice in 0..self.voices.len() {
                self.check_same(voice, channel, new);
            }
        }
        let (mut voice, mut moved) = (self.map[channel], channel);
        match voice {
            Some(old) if self.voices[old].action != 0 => {
                voice = Some(self.take_voice(channel)?);
                // Прежней ноте — первый свободный запасной канал; нет такого — последний.
                let tracks = self.m.tracks.len();
                moved = (tracks..self.map.len()).find(|&spare| self.map[spare].is_none()).unwrap_or(self.map.len() - 1);
                self.voices[old].channel = Some(moved);
                self.map[moved] = Some(old);
            }
            Some(_) => {}
            None => voice = Some(self.take_voice(channel)?),
        }
        let voice = voice?;
        let Some(sample) = new.sample else {
            self.free_voice(voice);
            return Some(moved);
        };
        self.set_sample(voice, sample, true);
        let one = &mut self.voices[voice];
        one.set_note(new.note);
        (one.instrument, one.action, one.key) = (new.instrument, new.new_note, new.key);
        Some(moved)
    }
    /// ProTracker меняет запись, не начиная ноты: громкость и подстройка — сразу, а сама запись — когда нынешняя дойдёт до конца повтора.
    pub fn queue_sample(&mut self, channel: usize, instrument: i32, sample: Option<usize>, note: i32) {
        if let Some(voice) = self.voice_of(channel) {
            let voice = &mut self.voices[voice];
            if sample != Some(voice.sample) || voice.flags & voice::PAUSED != 0 {
                voice.next = sample;
                voice.flags |= voice::QUEUED;
            }
            if instrument >= 0 {
                voice.instrument = instrument;
            }
        } else if sample.is_some() {
            self.start_note(channel, &NewNote { instrument, sample, note, ..NewNote::default() });
        }
    }
    pub fn set_sample(&mut self, index: usize, sample: usize, start: bool) {
        let voice = &mut self.voices[index];
        (voice.sample, voice.volume, voice.pan, voice.active) = (sample, 0, 0, true);
        voice.flags &= !(voice::LOOPED | voice::QUEUED | voice::PAUSED | voice::BACKWARDS | voice::BOTH_WAYS);
        if let Some(channel) = voice.channel {
            self.channels[channel].state &= !state::SAMPLE_END;
        }
        self.set_place(index, 0.0, start);
    }
    /// Перейти к этому месту записи.
    pub fn place(&mut self, channel: usize, at: i32) {
        if let Some(voice) = self.voice_of(channel) {
            self.set_place(voice, f64::from(at), true);
        }
    }
    /// Клавишу отпустили, приглушили или оборвали у всех прежних нот дорожки.
    pub fn past_notes(&mut self, track: usize, action: i32) {
        for channel in self.m.tracks.len()..self.map.len() {
            let Some(voice) = self.map[channel] else { continue };
            if self.voices[voice].root == track {
                match action {
                    NEW_NOTE_CUT => self.free_voice(voice),
                    NEW_NOTE_OFF => self.channels[channel].state |= state::RELEASED,
                    _ => self.channels[channel].state |= state::FADES,
                }
            }
        }
    }
    /// Что с нотой канала; `None` — канал молчит.
    pub fn action_of(&self, channel: usize) -> Option<i32> {
        let voice = self.voice_of(channel)?;
        Some(if channel < self.m.tracks.len() { ALIVE } else { self.voices[voice].action })
    }
}

/// Новая нота: каким звуком и что делать с прежней.
#[derive(Default)]
pub struct NewNote {
    pub instrument: i32,
    pub sample: Option<usize>,
    pub note: i32,
    pub key: i32,
    pub new_note: i32,
    pub same: i32,
    pub same_does: i32,
}
