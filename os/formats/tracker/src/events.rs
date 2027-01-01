//! СОБЫТИЯ: что делать с дорожкой, когда в клетке узора что-то написано. У каждой программы свои правила: что сбрасывает нота без
//! инструмента, что — инструмент без ноты, какую запись играть, если номер неверный. Поэтому читателей четыре.
use crate::{
    effects::{self, is_tone_porta},
    player::{Channel, Player, TREMOR_WAITS, now, state},
    song::{Envelope, Event, KEY_CUT, KEY_FADE, KEY_OFF, KEYS, NEW_NOTE_CUT, NEW_NOTE_GOES_ON, Tracker, Voicing, quirk},
    voices::NewNote,
};

/// Нота ли это: у ноты номер, начиная с единицы, у приказов — больше клавиатуры.
fn key_of(note: i32) -> Option<i32> {
    (1..=KEYS as i32).contains(&note).then_some(note - 1)
}
/// Огибающая стоит ровно на точке, где держится нота.
fn holds_here(envelope: &Envelope, at: i32) -> bool {
    envelope.on && envelope.holds && !envelope.looped && at == envelope.at(envelope.hold)
}
impl Channel {
    fn loud(&mut self, volume: i32) {
        if volume >= 0 {
            self.volume = volume;
            self.now |= now::NEW_VOLUME;
        }
    }
    fn place(&mut self, pan: Option<i32>) {
        if let Some(pan) = pan {
            (self.pan, self.surround) = (pan, false);
        }
    }
}

impl Player {
    pub fn read_event(&mut self, event: &Event, index: usize) {
        let channel = &mut self.channels[index];
        if event.instrument != 0 {
            channel.last_instrument = i32::from(event.instrument);
        }
        if channel.was(state::SAMPLE_END) {
            channel.state |= state::END;
        }
        match self.m.tracker {
            Tracker::ProTracker => self.read_protracker(event, index),
            Tracker::FastTracker => self.read_fast(event, index),
            Tracker::ScreamTracker => self.read_scream(event, index),
            Tracker::ImpulseTracker => self.read_impulse(*event, index),
        }
    }
    /// Настоящий ли это инструмент (номер — с нуля).
    fn is_instrument(&self, instrument: i32) -> bool {
        usize::try_from(instrument).ok().and_then(|i| self.m.instruments.get(i)).is_some_and(|instrument| !instrument.voicings.is_empty())
    }
    fn is_sample(&self, sample: usize) -> bool {
        self.m.samples.get(sample).is_some_and(|sample| sample.there())
    }
    /// Каким звуком инструмент играет эту клавишу. Клавиши нет — первым.
    fn voicing(&self, instrument: i32, key: i32) -> Option<Voicing> {
        let instrument = self.m.instruments.get(usize::try_from(instrument).ok()?)?;
        let which = usize::try_from(key).ok().and_then(|key| instrument.keys.get(key)).map_or(0, |&(which, _)| usize::from(which));
        instrument.voicings.get(which).copied()
    }
    /// На сколько полутонов инструмент сдвигает эту клавишу.
    fn key_shift(&self, instrument: i32, key: i32) -> i32 {
        let instrument = usize::try_from(instrument).ok().and_then(|i| self.m.instruments.get(i));
        instrument.zip(usize::try_from(key).ok()).and_then(|(instrument, key)| instrument.keys.get(key)).map_or(0, |&(_, shift)| i32::from(shift))
    }

    /// Начать огибающие заново.
    fn restart_envelopes(&mut self, index: usize) {
        if self.is_instrument(self.channels[index].instrument) {
            let c = &mut self.channels[index];
            c.state &= !state::ENVELOPE_END;
            (c.loudness_at, c.place_at, c.pitch_at) = (-1, -1, -1);
        }
    }
    /// То же, но огибающие, которые новая нота продолжает, не трогать.
    fn restart_uncarried(&mut self, index: usize) {
        if self.is_instrument(self.channels[index].instrument) {
            let c = &mut self.channels[index];
            c.state &= !state::ENVELOPE_END;
            let instrument = &self.m.instruments[c.instrument()];
            for (envelope, at) in [(&instrument.loudness, &mut c.loudness_at), (&instrument.place, &mut c.place_at), (&instrument.pitch, &mut c.pitch_at)] {
                if !envelope.carry {
                    *at = -1;
                }
            }
        }
    }
    /// Что нота приносит с собой от инструмента и какие эффекты кончились.
    fn defaults(&mut self, index: usize, note: Option<i32>, voicing: Option<&Voicing>, porta: bool) {
        let keeps_fine = self.m.has(quirk::PROTRACKER);
        let c = &mut self.channels[index];
        if let (Some(voicing), Some(_)) = (voicing, note) {
            if !keeps_fine {
                c.fine = voicing.fine;
            }
            c.voicing_volume = voicing.global;
            if voicing.cutoff & 0x80 != 0 {
                c.cutoff = (voicing.cutoff - 0x80) * 2;
            }
            c.filter_envelope = 0x100;
            if voicing.resonance & 0x80 != 0 {
                c.resonance = (voicing.resonance - 0x80) * 2;
            }
            c.filter_may_stop = !porta; // новая нота может и вовсе снять фильтр
            (c.own_vibrato.depth, c.own_vibrato.speed, c.own_vibrato.kind, c.own_sweep) = (voicing.depth, voicing.speed + 2 >> 2, voicing.wave, voicing.sweep);
            (c.vibrato.phase, c.tremolo.phase) = (0, 0);
        }
        (c.delay, c.tremor_up, c.tremor_down) = (0, 0, 0);
        (c.chord[0], c.chord_at, c.chord_size) = (0, 0, 1);
        if porta {
            c.porta_step = 0; // два столбца эффектов прибавляют к скорости каждый своё
        }
    }
    /// Высота новой ноты. Скольжение к ноте её не меняет, а только запоминает цель.
    fn set_period(&mut self, index: usize, note: Option<i32>, voicing: Option<&Voicing>, porta: bool) {
        let protracker = self.m.has(quirk::PROTRACKER);
        if voicing.is_none() && !protracker {
            return;
        }
        let Some(note) = note else { return };
        let period = self.period(note, self.channels[index].fine);
        let c = &mut self.channels[index];
        if !protracker || note > 0 && porta {
            c.porta_to = period;
        }
        if c.period < 1.0 || !porta {
            c.period = period;
        }
    }

    // ---- ProTracker ----

    fn read_protracker(&mut self, e: &Event, index: usize) {
        let protracker = self.m.has(quirk::PROTRACKER);
        let porta = e.effect.iter().any(|&effect| is_tone_porta(effect));
        let retrig = (0..2).any(|i| e.effect[i] == effects::EXTENDED && e.value[i] >> 4 == effects::RETRIG && e.value[i] & 15 != 0);
        let key = key_of(i32::from(e.note));
        let (mut note, mut wrong, mut swap) = (None, false, None);
        let c = &mut self.channels[index];
        c.now = 0;
        if let Some(key) = key
            && !porta
        {
            c.key = key;
        }
        if e.instrument != 0 {
            let instrument = i32::from(e.instrument) - 1;
            (c.fade, c.paused, c.offset) = (0x10000, 0, 0);
            c.state &= !(state::RELEASED | state::FADES);
            let key = c.key;
            if self.is_instrument(instrument) {
                let voicing = self.voicing(instrument, key);
                let c = &mut self.channels[index];
                if let Some(voicing) = voicing {
                    swap = Some(voicing);
                    if protracker {
                        // Подстройку берут сразу, а слышна она станет со следующей нотой.
                        (c.fine, c.instrument) = (voicing.fine, instrument);
                    }
                    if e.note != KEY_OFF {
                        c.loud(voicing.volume);
                        c.place(voicing.pan);
                    }
                }
                if !porta {
                    (c.instrument, c.fades_by) = (instrument, self.m.instruments[instrument as usize].fade);
                }
            } else {
                // ProTracker берёт несуществующую запись, как любую другую: нынешняя доиграет до конца повтора и умолкнет.
                wrong = true;
                if !protracker || retrig {
                    self.free_channel(index);
                } else {
                    self.queue_sample(index, -1, None, 0);
                }
            }
        }
        if e.note != 0 {
            let c = &mut self.channels[index];
            let (instrument, key_now) = (c.instrument, c.key);
            if e.note == KEY_OFF {
                c.state |= state::RELEASED;
            } else if !porta && key.is_some() {
                c.state &= !state::END;
                if let Some(voicing) = self.voicing(instrument, key_now) {
                    let pitch = key_now + voicing.shift + self.key_shift(instrument, key_now);
                    note = Some(pitch);
                    if !wrong && self.is_sample(voicing.sample) {
                        self.start_note(index, &NewNote { instrument, sample: Some(voicing.sample), note: pitch, ..NewNote::default() });
                        self.channels[index].sample = Some(voicing.sample);
                        swap = None;
                    }
                } else {
                    self.channels[index].now = 0;
                    note = Some(key_now);
                }
            }
            if let Some(note) = note.filter(|&note| note >= 0) {
                self.channels[index].note = note;
                self.channels[index].state |= state::SET;
            }
        }
        // Номер инструмента без ноты: ProTracker сменит запись, когда нынешняя дойдёт до конца повтора.
        if let Some(voicing) = swap
            && protracker
            && self.channels[index].was(state::SET)
        {
            let sample = self.is_sample(voicing.sample).then_some(voicing.sample);
            self.queue_sample(index, i32::from(e.instrument) - 1, sample, self.channels[index].note);
            self.channels[index].sample = Some(voicing.sample);
        }
        let c = &self.channels[index];
        let voicing = self.voicing(c.instrument, c.key);
        self.defaults(index, note, voicing.as_ref(), porta);
        if e.instrument != 0 && voicing.is_some() {
            self.restart_envelopes(index);
        }
        self.channels[index].loud(i32::from(e.volume) - 1);
        self.effect(index, e, 1);
        self.effect(index, e, 0);
        self.set_period(index, note, voicing.as_ref(), porta);
        if voicing.is_none() {
            return;
        }
        if note.is_some() && !wrong {
            self.place(index, self.channels[index].offset);
        } else if swap.is_some() && retrig && protracker {
            self.place(index, 0);
        }
        let c = &mut self.channels[index];
        if c.is(now::OFFSET) {
            if protracker {
                c.offset += c.offset_more; // ошибка ProTracker: сдвиг накапливается
            }
            c.now &= !now::OFFSET;
        }
    }

    // ---- Fasttracker 2 ----

    fn read_fast(&mut self, e: &Event, index: usize) {
        if self.tick >= self.speed {
            return; // задержка больше длины строки — ноты нет
        }
        let bugs = self.m.has(quirk::FAST_BUGS);
        let mut e = *e;
        let c = &mut self.channels[index];
        c.now = 0;
        let (mut note, mut key, mut delayed) = (None, i32::from(e.note), false);
        if e.effect[0] == effects::EXTENDED && e.value[0] >> 4 == effects::DELAY && e.value[0] & 15 != 0 {
            // Задержка без ноты повторяет прежнюю.
            if key == 0 {
                key = if c.key_memory != 0 { c.key_memory } else { c.key + 1 };
            }
            if bugs && key == i32::from(KEY_OFF) && e.instrument == 0 && e.effect[1] == effects::SET_PAN {
                (e.effect[1], e.value[1]) = (0, 0);
            }
            delayed = true;
        }
        let porta = e.effect.iter().any(|&effect| is_tone_porta(effect));
        if porta && bugs && e.effect[0] == effects::TONE_PORTA && is_tone_porta(e.effect[1]) {
            e.value[0] = 0;
        }
        if e.effect[0] == effects::KEY_OFF && e.value[0] == 0 {
            e.effect[0] = 0;
            if !porta {
                key = i32::from(KEY_OFF);
            }
        }
        if e.instrument != 0 {
            c.paused = 0;
        }
        if let Some(pressed) = key_of(key).filter(|_| !porta) {
            // Нота без инструмента берёт последний названный.
            let instrument = if e.instrument != 0 { i32::from(e.instrument) } else { c.last_instrument } - 1;
            c.key_memory = key;
            let (mut pitch, mut sample) = (pressed, None);
            let real = self.is_instrument(instrument);
            if real && let Some(voicing) = self.voicing(instrument, pressed) {
                pitch += self.key_shift(instrument, pressed) + voicing.shift;
                sample = Some(voicing.sample).filter(|&sample| self.is_sample(sample));
            }
            let c = &mut self.channels[index];
            if e.instrument != 0 {
                c.fades_by = if real { self.m.instruments[instrument as usize].fade } else { 0x100 };
            }
            if (11..=130).contains(&pitch) {
                if pitch >= 12 {
                    c.note = pitch;
                }
                (c.key, c.instrument, c.sample) = (pressed, if real { instrument } else { -1 }, sample);
            } else {
                key = 0;
            }
        }
        let c = &self.channels[index];
        let voicing = self.voicing(c.instrument, c.key);
        if key_of(key).is_some() && !porta {
            // Запись может быть и неверной: тогда дорожка умолкнет.
            let new = NewNote { instrument: c.instrument, sample: c.sample, note: c.note, ..NewNote::default() };
            note = Some(c.note);
            self.channels[index].state &= !state::END;
            self.start_note(index, &new);
        }
        let c = &mut self.channels[index];
        if key == i32::from(KEY_OFF) {
            match self.m.instruments.get(c.instrument()).map(|instrument| &instrument.loudness).filter(|envelope| envelope.on) {
                Some(envelope) if holds_here(envelope, c.loudness_at) => c.state |= state::LET_GO_SOON,
                Some(_) => c.state |= state::RELEASED,
                None => c.loud(0), // огибающей нет — сразу тишина
            }
            c.state |= state::FADES;
        }
        if e.instrument != 0 && key != i32::from(KEY_OFF) || delayed {
            c.fade = 0x10000;
            c.state &= !(state::FADES | state::RELEASED | state::LET_GO_SOON);
            c.tremor = TREMOR_WAITS;
            if voicing.is_some() {
                self.restart_envelopes(index);
            }
        }
        self.defaults(index, note, voicing.as_ref(), porta);
        let c = &mut self.channels[index];
        if e.instrument != 0 {
            c.loud(voicing.map_or(0, |voicing| voicing.volume));
            c.place(voicing.map_or(Some(0x80), |voicing| voicing.pan));
        }
        c.loud(i32::from(e.volume) - 1);
        c.offset = 0;
        self.effect(index, &e, 1);
        self.effect(index, &e, 0);
        // Высота: цель скольжения меняется, даже если инструмент неверный.
        let c = &self.channels[index];
        if let Some(pressed) = key_of(key).filter(|_| porta) {
            let shift = voicing.map_or(0, |voicing| self.key_shift(c.instrument, pressed) + voicing.shift);
            self.channels[index].porta_to = self.period(pressed + shift, c.fine);
        }
        let c = &self.channels[index];
        if let Some(note) = note
            && voicing.is_some()
            && (c.period < 1.0 || !porta)
        {
            self.channels[index].period = self.period(note, c.fine);
        }
        let c = &mut self.channels[index];
        if c.is(now::NEW_VOLUME) {
            c.tremor |= TREMOR_WAITS;
        }
        if note.is_some() {
            if bugs && c.is(now::OFFSET) {
                c.offset_memory = c.offset >> 8 & 0xFF;
                // Сдвиг за конец записи — тишина.
                if c.sample.and_then(|sample| self.m.samples.get(sample)).is_none_or(|sample| !sample.there() || c.offset >= sample.length) {
                    self.free_channel(index);
                }
            }
            self.place(index, self.channels[index].offset);
        }
    }

    // ---- Scream Tracker 3 ----

    fn read_scream(&mut self, e: &Event, index: usize) {
        let instrument = i32::from(e.instrument) - 1;
        let quiet = self.voice_of(index).is_none();
        let c = &mut self.channels[index];
        c.now = 0;
        let porta = e.effect.iter().any(|&effect| is_tone_porta(effect)) && !(quiet && c.instrument != instrument);
        let key = key_of(i32::from(e.note));
        let (mut note, mut other) = (None, false);
        if let Some(key) = key
            && !porta
        {
            c.key = key;
        }
        if e.instrument != 0 {
            (c.fade, c.paused, c.offset) = (0x10000, 0, 0);
            c.state &= !(state::RELEASED | state::FADES);
            if self.is_instrument(instrument) {
                let c = &mut self.channels[index];
                if c.instrument != instrument {
                    other = true;
                    if !porta {
                        (c.instrument, c.fades_by) = (instrument, self.m.instruments[instrument as usize].fade);
                    }
                }
                let key = c.key;
                if e.note != KEY_OFF
                    && let Some(voicing) = self.voicing(instrument, key)
                {
                    let c = &mut self.channels[index];
                    c.loud(voicing.volume);
                    c.place(voicing.pan);
                }
            }
        }
        if e.note != 0 {
            let c = &mut self.channels[index];
            let (instrument, key_now) = (c.instrument, c.key);
            if e.note == KEY_OFF {
                c.state |= state::RELEASED;
            } else if porta {
                if other {
                    c.offset = 0;
                }
            } else if key.is_some() {
                c.state &= !state::END;
                if let Some(voicing) = self.voicing(instrument, key_now) {
                    let pitch = key_now + voicing.shift + self.key_shift(instrument, key_now);
                    note = Some(pitch);
                    if self.is_sample(voicing.sample) {
                        self.start_note(index, &NewNote { instrument, sample: Some(voicing.sample), note: pitch, ..NewNote::default() });
                        self.channels[index].sample = Some(voicing.sample);
                    }
                } else {
                    self.channels[index].now = 0;
                }
            }
        }
        let c = &self.channels[index];
        let voicing = self.voicing(c.instrument, c.key);
        self.defaults(index, note, voicing.as_ref(), porta);
        if e.instrument != 0 && voicing.is_some() {
            self.restart_envelopes(index);
        }
        self.channels[index].loud(i32::from(e.volume) - 1);
        self.effect(index, e, 1);
        self.effect(index, e, 0);
        self.set_period(index, note, voicing.as_ref(), porta);
        if voicing.is_none() {
            return;
        }
        if let Some(note) = note {
            self.channels[index].note = note;
            self.place(index, self.channels[index].offset);
        }
        let c = &mut self.channels[index];
        if self.m.has(quirk::SCREAM_BUGS) && c.is(now::NEW_VOLUME) {
            c.volume = c.volume * self.volume / 64; // общая громкость действует только на новые ноты
        }
    }

    // ---- Impulse Tracker ----

    fn same_sample(&self, index: usize, instrument: i32, key: i32) -> bool {
        let c = &self.channels[index];
        self.voicing(instrument, key).zip(self.voicing(c.instrument, c.key)).is_some_and(|(one, other)| one.sample == other.sample)
    }
    /// Клавиша инструмента, на которую не положено звука.
    fn no_sound(&self, instrument: i32, key: i32) -> bool {
        let instrument = usize::try_from(instrument).ok().and_then(|i| self.m.instruments.get(i));
        instrument.zip(usize::try_from(key).ok()).and_then(|(instrument, key)| instrument.keys.get(key)).is_some_and(|&(which, _)| which == 0xFF)
    }
    fn read_impulse(&mut self, e: Event, index: usize) {
        let mut e = e;
        let c = &mut self.channels[index];
        // Инструмент отложенной ноты достаётся и следующей, если своего у той нет.
        if e.instrument != 0 {
            c.delayed_instrument = 0;
        } else if e.note != 0 && c.delayed_instrument != 0 {
            e.instrument = core::mem::take(&mut c.delayed_instrument) as u8;
        }
        c.now = 0;
        let (old, last) = (c.instrument, c.last_instrument);
        let samples_only = !self.m.has(quirk::MANY_VOICES);
        let (resets, old_effects) = (self.m.has(quirk::PORTA_RESETS), self.m.has(quirk::OLD_EFFECTS));
        let mut key = i32::from(e.note);
        let (mut note, mut candidate) = (None, old);
        let (mut other_instrument, mut other_sample, mut wrong) = (false, false, false);
        let (mut new_envelopes, mut new_hold, mut own_volume) = (false, false, false);
        let again = old_effects && e.note == KEY_OFF && self.is_instrument(i32::from(e.instrument) - 1);
        // Клавиша без звука — будто ничего не написано.
        if let Some(pressed) = key_of(key) {
            if e.instrument != 0 {
                let instrument = i32::from(e.instrument) - 1;
                if (instrument as usize) < self.m.instruments.len() && self.no_sound(instrument, pressed) {
                    candidate = instrument;
                    e = Event::default();
                }
            } else if !self.is_instrument(last - 1) {
                wrong = true;
            } else if self.no_sound(last - 1, pressed) {
                e = Event::default();
            }
        }
        let c = &mut self.channels[index];
        let mut porta = e.effect.iter().any(|&effect| is_tone_porta(effect));
        let released = c.was(state::LET_GO | state::FADES);
        if c.period <= 0.0 || c.was(state::END) {
            porta = false;
        }
        let porta_offset = porta && e.effect[0] == effects::OFFSET;
        if porta_offset && !resets {
            c.state &= !state::ENVELOPE_END;
        }

        if e.instrument != 0 {
            let instrument = i32::from(e.instrument) - 1;
            let mut fresh = true;
            if released && key == 0 {
                if !porta {
                    self.restart_uncarried(index);
                } else if resets || c.was(state::SET) {
                    porta = false;
                    self.restart_uncarried(index);
                }
            }
            if porta && old == instrument && !resets {
                if self.same_sample(index, instrument, key - 1) {
                    fresh = !released;
                } else {
                    (other_instrument, other_sample) = (true, true);
                }
            }
            new_envelopes |= fresh;
            own_volume = true;
            self.channels[index].paused = 0;
            if self.is_instrument(instrument) {
                if key == 0 && !self.channels[index].was(state::KEY_CUT) {
                    if samples_only && self.channels[index].was(state::END) {
                        self.place(index, 0);
                    }
                    let c = &mut self.channels[index];
                    if old != instrument {
                        key = c.key + 1; // другой инструмент без ноты играет её заново
                    }
                    c.state &= !state::SET;
                }
                if old != instrument && (!porta || !resets) {
                    candidate = instrument;
                    if !self.same_sample(index, instrument, key - 1) {
                        other_instrument = true;
                        if porta && let Some(voicing) = self.voicing(instrument, key) {
                            self.channels[index].volume = voicing.volume;
                            own_volume = false;
                        }
                    }
                }
            } else {
                if samples_only {
                    self.channels[index].volume = 0;
                }
                (wrong, own_volume) = (true, false);
                self.channels[index].now = 0;
            }
        }

        if key != 0 {
            let c = &mut self.channels[index];
            c.state |= state::SET;
            if key == i32::from(KEY_FADE) {
                c.state |= state::FADES;
                (new_envelopes, own_volume) = (false, false);
            } else if key == i32::from(KEY_CUT) {
                c.state |= state::END | state::CUT | state::KEY_CUT;
                c.period = 0.0;
                self.free_channel(index);
            } else if key == i32::from(KEY_OFF) {
                let holds = self.m.instruments.get(c.instrument()).is_some_and(|instrument| holds_here(&instrument.loudness, c.loudness_at));
                c.state |= if holds { state::LET_GO_SOON } else { state::RELEASED };
                c.now |= now::KEY_OFF;
                new_envelopes = false;
                own_volume &= e.instrument != 0;
            } else if !wrong {
                if !porta {
                    (new_envelopes, new_hold) = (true, true);
                } else if other_instrument || c.was(state::END) {
                    c.state &= !(state::LET_GO | state::LET_GO_SOON | state::FADES);
                } else {
                    if let Some(pressed) = key_of(key) {
                        c.porta_key = pressed;
                    }
                    key = 0;
                }
            }
        }
        if let Some(pressed) = key_of(key).filter(|_| !wrong) {
            let c = &mut self.channels[index];
            own_volume |= c.was(state::CUT);
            c.key = pressed;
            c.state &= !state::END;
            if let Some(voicing) = self.voicing(candidate, pressed) {
                self.channels[index].delay = 0; // раньше, чем дорожка раздвоится
                let pitch = pressed + voicing.shift + self.key_shift(candidate, pressed);
                note = Some(pitch);
                let sample = Some(voicing.sample).filter(|&sample| self.is_sample(sample));
                let mut same = voicing.same;
                if other_sample {
                    if voicing.new_note == NEW_NOTE_GOES_ON {
                        let c = &self.channels[index];
                        let to = self.period(pressed + voicing.shift + self.key_shift(c.instrument, c.porta_key), c.fine);
                        self.channels[index].period = to;
                    }
                    self.set_action(index, NEW_NOTE_CUT);
                    same = 0;
                }
                let new = NewNote { instrument: candidate, sample, note: pitch, key: pressed, new_note: voicing.new_note, same, same_does: voicing.same_does };
                let moved = self.start_note(index, &new);
                let volume = if voicing.swing_volume != 0 { self.random(voicing.swing_volume.clamp(0, 100) as u32 + 1) } else { 0 };
                let swing = voicing.swing_pan.clamp(0, 64);
                let pan = if swing != 0 { self.random(swing as u32 + 1) - swing / 2 } else { 0 };
                (self.channels[index].swing_volume, self.channels[index].swing_pan) = (volume, pan);
                let Some(moved) = moved else { return };
                if moved != index {
                    self.channels[moved] = self.channels[index].clone();
                    self.channels[moved].now = 0;
                }
                if sample.is_some() {
                    self.channels[index].sample = sample;
                }
            } else {
                self.channels[index].now = 0;
                own_volume = false;
            }
        }
        // Дальше — уже после того, как прежняя нота ушла на запасной канал.
        if (porta || again) && resets && e.instrument != 0 {
            self.restart_uncarried(index);
        }
        if self.is_instrument(candidate) {
            if self.channels[index].instrument != candidate {
                self.restart_envelopes(index);
            }
            (self.channels[index].instrument, self.channels[index].fades_by) = (candidate, self.m.instruments[candidate as usize].fade);
        }
        let c = &mut self.channels[index];
        if e.instrument != 0 && c.was(state::ENVELOPE_END) {
            let done = usize::try_from(candidate).ok().and_then(|i| self.m.instruments.get(i)).is_none_or(|instrument| {
                let envelope = &instrument.loudness;
                !envelope.on || !envelope.carry || c.fades_by == 0 || c.fade <= c.fades_by
            });
            if !done {
                new_envelopes = false;
            } else if self.is_instrument(self.channels[index].instrument) {
                let c = &mut self.channels[index];
                c.state &= !state::ENVELOPE_END;
                c.loudness_at = -1;
            }
        }
        let c = &mut self.channels[index];
        if new_envelopes {
            if e.note != 0 {
                c.state &= !(state::LET_GO | state::LET_GO_SOON | state::FADES);
            }
            c.fade = 0x10000;
        }
        if new_hold && e.note != 0 {
            c.state &= !state::SAMPLE_LET_GO;
        }
        if again && other_instrument {
            self.place(index, 0);
            let c = &mut self.channels[index];
            c.fade = 0x10000;
            c.state &= !(state::RELEASED | state::LET_GO_SOON | state::FADES);
        }
        let c = &self.channels[index];
        let voicing = self.voicing(c.instrument, c.key);
        self.defaults(index, note, voicing.as_ref(), porta);
        if let Some(voicing) = voicing
            && note.is_some()
        {
            self.channels[index].place(voicing.pan);
            if self.channels[index].was(state::CUT) {
                self.restart_envelopes(index);
            } else if !porta_offset || resets {
                self.restart_uncarried(index);
            }
            self.channels[index].state &= !state::CUT;
        }
        let c = &mut self.channels[index];
        if e.volume != 0 && (!c.was(state::CUT) || e.instrument != 0) {
            c.loud(i32::from(e.volume) - 1);
        }
        c.offset &= !0xFFFF;
        self.effect(index, &e, 0);
        self.effect(index, &e, 1);
        self.set_period(index, note, voicing.as_ref(), porta);
        let Some(voicing) = voicing else { return };
        let c = &mut self.channels[index];
        if let Some(note) = note {
            c.note = note;
        }
        if note.is_some() || porta_offset {
            // Сдвиг за конец записи: играем с начала, а по старым правилам — с конца.
            let inside = c.sample.and_then(|sample| self.m.samples.get(sample)).is_some_and(|sample| sample.there() && c.offset < sample.length);
            let from = if c.is(now::OFFSET) && (old_effects || inside) { c.offset } else { 0 };
            self.place(index, from);
        }
        let c = &mut self.channels[index];
        if own_volume && !c.is(now::NEW_VOLUME) {
            c.volume = voicing.volume;
        }
    }
}
