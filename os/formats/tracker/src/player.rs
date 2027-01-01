//! ПРОИГРЫВАТЕЛЬ: идёт по строкам песни и решает, как звучит каждый голос.
//!
//! Время идёт ТИКАМИ — обычно пятьдесят в секунду. На первом тике строки читаются события (`events.rs`, `effects.rs`), на остальных
//! работают эффекты: громкость и высота скользят, дрожат, перебирают аккорд. Потом по огибающим инструмента, громкости дорожки и всей
//! песни получается громкость, высота и место каждого голоса, и мешатель (`mixer.rs`) играет один тик.
use crate::{
    height::period_for_mixer,
    scan::{Part, Place},
    song::{Envelope, Event, Instrument, Module, NEW_NOTE_CUT, NEW_NOTE_FADE, NEW_NOTE_OFF, ORDER_END, Pitch, Tracker, flow, quirk},
    voices::{ALIVE, SURROUND, VOICES, Voice},
    wave::Wave,
};
use os::{Result, alloc::vec::Vec, codec::room};

/// Ударов в минуту — не меньше.
pub const TEMPO_LEAST: i32 = 20;
/// Самая высокая и самая низкая нота ProTracker.
const HIGHEST: i32 = 83;
const LOWEST: i32 = 48;

/// Что делает строка с дорожкой: эти флаги живут до следующей строки.
pub mod now {
    pub const VOLUME_SLIDE: u32 = 1 << 0;
    pub const PAN_SLIDE: u32 = 1 << 1;
    pub const PORTA: u32 = 1 << 2;
    pub const PITCH_SLIDE: u32 = 1 << 3;
    pub const VIBRATO: u32 = 1 << 4;
    pub const TREMOLO: u32 = 1 << 5;
    pub const FINE_VOLUME: u32 = 1 << 6;
    pub const FINE_PITCH: u32 = 1 << 7;
    pub const OFFSET: u32 = 1 << 8;
    pub const TRACK_SLIDE: u32 = 1 << 9;
    pub const FINE_TRACK: u32 = 1 << 10;
    pub const NEW_VOLUME: u32 = 1 << 12;
    pub const VOLUME_SLIDE_2: u32 = 1 << 13;
    pub const RETRIG: u32 = 1 << 18;
    pub const PANBRELLO: u32 = 1 << 19;
    pub const SONG_SLIDE: u32 = 1 << 20;
    pub const TEMPO_SLIDE: u32 = 1 << 21;
    pub const FINE_VOLUME_2: u32 = 1 << 25;
    pub const KEY_OFF: u32 = 1 << 26;
    pub const TREMOR: u32 = 1 << 27;
    pub const MACRO: u32 = 1 << 28;
}
/// Что стало с нотой: живёт, пока не начнётся новая.
pub mod state {
    pub const FADES: u32 = 1 << 0;
    /// Огибающую отпустили.
    pub const LET_GO: u32 = 1 << 1;
    pub const END: u32 = 1 << 2;
    pub const CUT: u32 = 1 << 3;
    pub const ENVELOPE_END: u32 = 1 << 4;
    pub const SAMPLE_END: u32 = 1 << 5;
    pub const SET: u32 = 1 << 6;
    /// Огибающую отпустят на следующем тике.
    pub const LET_GO_SOON: u32 = 1 << 7;
    pub const KEY_CUT: u32 = 1 << 8;
    /// Скольжение ступеньками, по полутонам.
    pub const STEPS: u32 = 1 << 9;
    /// Отпустили и запись: повтор «пока держат клавишу» кончился.
    pub const SAMPLE_LET_GO: u32 = 1 << 10;
    pub const RELEASED: u32 = LET_GO | SAMPLE_LET_GO;
}
/// Какие огибающие стоят на месте (IT, эффект S7).
pub mod paused {
    pub const LOUDNESS: u32 = 1;
    pub const PLACE: u32 = 2;
    pub const PITCH: u32 = 4;
}
/// Эффект «звук — тишина» (tremor): счётчик звучит, когда стоит `TREMOR_ON`; `TREMOR_WAITS` — до следующего тика не слушаем его.
pub const TREMOR_WAITS: i32 = 0x40;
pub const TREMOR_ON: i32 = 0x80;

/// Скольжение: на сколько за тик, на сколько один раз за строку, и прежний параметр — нулевой значит «как прежде».
#[derive(Clone, Copy, Default)]
pub struct Slide {
    pub step: i32,
    pub once: i32,
    pub memory: i32,
}
#[derive(Clone, Default)]
pub struct Channel {
    pub now: u32,
    pub state: u32,
    pub paused: u32,
    pub note: i32,
    pub key: i32,
    pub period: f64,
    pub fine: i32,
    /// Инструмент, начиная с нуля; −1 — нет.
    pub instrument: i32,
    /// Последний названный в узоре, начиная с единицы; 0 — ни одного.
    pub last_instrument: i32,
    pub sample: Option<usize>,
    /// Громкость: ноты, дорожки, звука инструмента.
    pub volume: i32,
    pub track_volume: i32,
    pub voicing_volume: i32,
    /// Через сколько тиков прочесть отложенное событие и отпустить клавишу.
    pub delay: i32,
    pub key_off: i32,
    pub delayed: Event,
    pub delayed_instrument: i32,
    /// Затухание: 0x10000 — полная громкость.
    pub fade: i32,
    pub fades_by: i32,
    pub swing_volume: i32,
    pub swing_pan: i32,
    /// Где мы на огибающих: громкости, места, высоты.
    pub loudness_at: i32,
    pub place_at: i32,
    pub pitch_at: i32,
    pub porta_key: i32,
    pub key_memory: i32,

    pub vibrato: Wave,
    pub vibrato_memory: i32,
    pub tremolo: Wave,
    pub tremolo_memory: i32,
    pub panbrello: Wave,
    /// Дрожание самого инструмента и сколько ему ещё набирать силу.
    pub own_vibrato: Wave,
    pub own_sweep: i32,
    /// Аккорд перебором: полутоны, сколько их, который сейчас.
    pub chord: [i32; 3],
    pub chord_size: i32,
    pub chord_at: i32,
    pub chord_memory: i32,

    pub offset: i32,
    pub offset_more: i32,
    pub offset_memory: i32,
    pub retrig: i32,
    pub retrig_left: i32,
    pub retrig_kind: usize,
    pub tremor_up: i32,
    pub tremor_down: i32,
    pub tremor: i32,
    pub tremor_memory: i32,

    pub volume_slide: Slide,
    pub volume_slide_2: Slide,
    pub fine_up_memory: i32,
    pub fine_down_memory: i32,
    pub song_slide: Slide,
    pub track_slide: Slide,
    /// Скольжение высоты; `pitch_once` — точное: бывает и в четвертях.
    pub pitch_slide: i32,
    pub pitch_once: f64,
    pub pitch_memory: i32,
    pub pitch_down_memory: i32,
    pub fine_pitch_memory: [i32; 4],
    /// Скольжение к ноте: куда, в какую сторону, на сколько за тик.
    pub porta_to: f64,
    pub porta_way: i32,
    pub porta_step: i32,
    pub porta_memory: i32,

    pub pan: i32,
    pub pan_slide: Slide,
    pub surround: bool,
    pub tempo_slide: i32,

    pub cutoff: i32,
    pub resonance: i32,
    pub filter_envelope: i32,
    pub filter_may_stop: bool,
    /// Приказ MIDI (IT): значение, цель и шаг, какой из шестнадцати; громкость и место, которые он может спросить.
    pub order: f32,
    pub order_to: f32,
    pub order_step: f32,
    pub order_kind: usize,
    pub loud: i32,
    pub place: i32,
    pub final_place: i32,
}
impl Channel {
    pub fn is(&self, flag: u32) -> bool {
        self.now & flag != 0
    }
    pub fn was(&self, flag: u32) -> bool {
        self.state & flag != 0
    }
    /// Номер инструмента, если он настоящий.
    pub fn instrument(&self) -> usize {
        usize::try_from(self.instrument).unwrap_or(usize::MAX)
    }
}

/// Переходы: их готовят эффекты, а случаются они после строки.
#[derive(Clone, Default)]
pub struct Flow {
    pub break_row: bool,
    pub jump: Option<usize>,
    /// С какой строки начать следующий узор.
    pub to_row: usize,
    pub loop_to: Option<usize>,
    /// Начало повтора и сколько раз ещё: общие и у каждой дорожки свои.
    pub start: Option<usize>,
    pub count: i32,
    pub loops: Vec<(Option<usize>, i32)>,
    /// Сколько повторов идёт сейчас (для обхода песни).
    pub running: i32,
    /// Строка звучит ещё столько раз; IT: столько раз повторить её целиком.
    pub delay: i32,
    pub again: i32,
    pub again_set: bool,
    pub again_first: bool,
}
impl Flow {
    pub fn new(tracks: usize) -> Result<Flow> {
        let mut flow = Flow { loops: room(tracks)?, ..Flow::default() };
        flow.forget_loops();
        Ok(flow)
    }
    pub fn forget_loops(&mut self) {
        (self.start, self.count) = (None, 0);
        self.loops.fill((Some(0), 0));
    }
}

pub struct Player {
    pub m: Module,
    pub rate: u32,
    pub channels: Vec<Channel>,
    pub voices: Vec<Voice>,
    /// Голос каждого канала.
    pub map: Vec<Option<usize>>,
    pub seed: u32,
    /// Где мы: место порядка, строка, тик.
    pub order: usize,
    pub row: usize,
    pub tick: i32,
    pub speed: i32,
    pub tempo: i32,
    pub volume: i32,
    pub flow: Flow,
    /// Что известно о местах порядка и о песнях файла (`scan.rs`).
    pub places: Vec<Place>,
    pub parts: Vec<Part>,
    pub part: usize,
    /// Сколько раз ещё пройти конец песни, прежде чем она кончится, и сколько раз она кончилась.
    pub end_in: i32,
    pub loops: u32,
    /// Только что перешли на другое место: тик уже подготовлен.
    moved: bool,
    /// Время песни, мс.
    pub time: f64,
    pub silent: bool,
    pub sum: Vec<i32>,
}

/// Повтор ноты с переменой громкости: прибавить, умножить, разделить.
static RETRIGS: [(i32, i32, i32); 17] = [
    (0, 1, 1),
    (-1, 1, 1),
    (-2, 1, 1),
    (-4, 1, 1),
    (-8, 1, 1),
    (-16, 1, 1),
    (0, 2, 3),
    (0, 1, 2),
    (0, 1, 1),
    (1, 1, 1),
    (2, 1, 1),
    (4, 1, 1),
    (8, 1, 1),
    (16, 1, 1),
    (0, 3, 2),
    (0, 2, 1),
    (0, 0, 1),
];

/// Высота ломаной линии в этот миг.
fn height(envelope: &Envelope, at: i32, usual: i32) -> i32 {
    if at < 0 || !envelope.on || envelope.count == 0 {
        return usual;
    }
    let points = &envelope.points[..envelope.count];
    let point = |i: usize| (i32::from(points[i].0), i32::from(points[i].1));
    let mut i = points.len() - 1;
    if at >= point(i).0 || i == 0 {
        return point(i).1;
    }
    while i > 0 {
        i -= 1;
        if point(i).0 <= at {
            break;
        }
    }
    let ((from, low), (to, high)) = (point(i), point(i + 1));
    if at < from || to < from {
        low
    } else if to == from {
        high
    } else {
        (high - low) * (at - from) / (to - from) + low
    }
}
/// Следующий миг огибающей: по кругу, на месте или дальше.
fn advance(envelope: &Envelope, at: i32, released: bool, key_off: bool, impulse: bool) -> i32 {
    let at = if at < 0xFFFF { at + 1 } else { at };
    if at < 0 {
        return -1;
    }
    if !envelope.on || envelope.count == 0 {
        return at;
    }
    let (hold, hold_end, start, end) = (envelope.at(envelope.hold), envelope.at(envelope.hold_end), envelope.at(envelope.start), envelope.at(envelope.end));
    if impulse {
        return if envelope.holds && (key_off || !released) {
            if at == hold_end + 1 { hold } else { at_loop(envelope, key_off, at, start, end) }
        } else if envelope.looped && at > end {
            start
        } else {
            at
        };
    }
    // Точка уже за местом, где держатся, — значит, клавишу будто отпустили.
    let released = released || envelope.holds && at > hold + 1;
    let at = if envelope.holds && !released { at.min(hold) } else { at };
    // Fasttracker 2 выходит из круга, если держались как раз на его конце и клавишу отпустили.
    if envelope.looped && at == end && !(released && envelope.holds && envelope.hold == envelope.end) { start } else { at }
}
/// IT: клавишу отпустили в этом самом тике, но до конца удержания ещё не дошли — работает обычный круг.
fn at_loop(envelope: &Envelope, key_off: bool, at: i32, start: i32, end: i32) -> i32 {
    if key_off && envelope.looped && at > end { start } else { at }
}

impl Player {
    pub fn new(module: Module, rate: u32) -> Result<Player> {
        let tracks = module.tracks.len();
        let channels = tracks + if module.has(quirk::MANY_VOICES) { VOICES } else { 0 };
        let voices = if module.has(quirk::MANY_VOICES) { VOICES } else { tracks };
        let mut player = Player {
            channels: room(channels)?,
            voices: room(voices)?,
            map: room(channels)?,
            seed: 0x47EC_23E0,
            order: 0,
            row: 0,
            tick: -1,
            speed: module.speed,
            tempo: module.tempo,
            volume: module.volume,
            flow: Flow::new(tracks)?,
            places: Vec::new(),
            parts: Vec::new(),
            part: 0,
            end_in: 0,
            loops: 0,
            moved: false,
            time: 0.0,
            silent: false,
            sum: Vec::new(),
            rate,
            m: module,
        };
        player.scan()?;
        Ok(player)
    }
    fn reset_channels(&mut self) {
        for (i, channel) in self.channels.iter_mut().enumerate() {
            *channel = Channel { instrument: -1, key: -1, volume: 64, chord_size: 1, ..Channel::default() };
            if let Some(track) = self.m.tracks.get(i) {
                (channel.track_volume, channel.pan, channel.surround, channel.cutoff) = (track.volume, track.pan, track.surround, 0xFF);
            }
        }
    }
    /// Встать на место порядка. `false` — играть там нечего.
    pub fn go(&mut self, order: usize) -> bool {
        let part = &self.parts[self.part];
        self.end_in = if order > part.order { 0 } else { part.times };
        self.flow = Flow { loops: core::mem::take(&mut self.flow.loops), ..Flow::default() };
        self.flow.forget_loops();
        self.flow.to_row = self.places.get(order).map_or(0, |place| place.row);
        if !self.enter(order, None) {
            return false;
        }
        let place = &self.places[self.order];
        (self.speed, self.tempo, self.volume, self.time) = (if place.speed > 0 { place.speed } else { self.speed }, place.tempo, place.volume, place.time);
        self.free_voices();
        self.reset_channels();
        self.moved = true;
        true
    }
    /// Пойти к этому месту порядка, а если там отметка — дальше. `from` — откуда пришли.
    fn enter(&mut self, order: usize, from: Option<usize>) -> bool {
        let (mut order, mut from) = (self.next_real(order), from);
        if order.is_none() {
            // Порядок кончился: песня повторяется с начала или с места, которое в ней записано.
            let entry = self.parts[self.part].entry;
            let restart = self.m.restart;
            let there = self.m.pattern(restart).is_some() && self.order >= entry && self.places[restart].part == Some(self.part);
            order = self.next_real(if there { restart } else { entry });
            from = None;
            if let Some(order) = order {
                self.volume = self.places[order].volume;
            }
        }
        let Some(order) = order else { return false };
        if from != Some(order) {
            self.time = self.places[order].time;
        }
        self.order = order;
        let rows = self.m.pattern(order).map_or(0, |pattern| pattern.rows());
        self.row = if self.flow.to_row >= rows { 0 } else { self.flow.to_row };
        self.flow.to_row = 0;
        self.tick = 0;
        if self.m.flows(flow::PATTERN_RESETS) {
            self.flow.forget_loops();
        }
        true
    }
    /// Первое место порядка, начиная с этого, где есть узор.
    fn next_real(&self, order: usize) -> Option<usize> {
        for i in order..self.m.orders.len() {
            if self.m.has(quirk::MARKS) && self.m.orders[i] == ORDER_END {
                return None;
            }
            if self.m.pattern(i).is_some() {
                return Some(i);
            }
        }
        None
    }
    fn next_row(&mut self) -> bool {
        self.tick = 0;
        self.flow.delay = 0;
        let here = self.order;
        if core::mem::take(&mut self.flow.break_row) {
            self.flow.loop_to = None;
            let to = self.flow.jump.take().unwrap_or(here + 1);
            return self.enter(to, Some(here));
        }
        if self.flow.again == 0 {
            self.row += 1;
            self.flow.again_set = false;
        } else {
            self.flow.again -= 1;
        }
        if let Some(row) = self.flow.loop_to.take() {
            self.row = row;
        }
        let rows = self.m.pattern(here).map_or(0, |pattern| pattern.rows());
        self.row < rows || self.enter(here + 1, Some(here))
    }
    /// Не конец ли это песни.
    fn check_end(&mut self) {
        let part = &self.parts[self.part];
        if (self.order, self.row) == (part.order, part.row) {
            if self.end_in == 0 {
                self.loops += 1;
                self.end_in = part.times;
            }
            self.end_in -= 1;
        }
    }
    /// Сыграть тик: его звук окажется в `sum`. `false` — играть больше нечего.
    pub fn play(&mut self) -> bool {
        if !core::mem::take(&mut self.moved) {
            self.tick += 1;
            if self.tick >= self.speed * (1 + self.flow.delay) {
                // Переход во время задержки строки пропускает ещё одну: так вышло у ProTracker.
                if self.m.has(quirk::PROTRACKER) && self.flow.delay != 0 && self.flow.break_row {
                    if !self.next_row() {
                        return false;
                    }
                    self.check_end();
                }
                if !self.next_row() {
                    return false;
                }
            }
        }
        let tracks = self.m.tracks.len();
        self.channels[..tracks].iter_mut().for_each(|channel| channel.now &= !now::KEY_OFF);
        if self.tick == 0 {
            self.check_end();
            self.read_row();
        }
        for channel in 0..self.channels.len() {
            if channel < tracks || self.map[channel].is_some() {
                self.play_channel(channel);
            }
        }
        self.flow.again_first = false;
        self.time += 2500.0 / f64::from(self.tempo);
        // Тик — это 2,5 секунды, делённые на темп: при обычных 125 — одна пятидесятая.
        let frames = (f64::from(self.rate) * 2500.0 / f64::from(self.tempo) / 1000.0) as usize;
        self.mix_tick(frames.max(8));
        true
    }

    fn read_row(&mut self) {
        let (mut cells, fast) = ([Event::default(); crate::song::TRACKS], self.m.tracker == Tracker::FastTracker);
        for cell in self.m.pattern(self.order).map_or(&[][..], |pattern| pattern.row(self.row)) {
            cells[usize::from(cell.track) % crate::song::TRACKS] = cell.event;
        }
        for (channel, event) in cells.iter().enumerate().take(self.m.tracks.len()) {
            if fast {
                let channel = &mut self.channels[channel];
                channel.key_off = 0;
                channel.now &= !now::TREMOR;
            }
            if self.delays(event, channel) {
                if self.m.tracker == Tracker::ImpulseTracker {
                    self.channels[channel].now = 0;
                }
            } else if !self.flow.again_set || self.flow.again_first && self.flow.again > 0 {
                self.read_event(event, channel);
            }
        }
    }
    /// Нота с задержкой: запомнить событие и прочесть его позже. Скорость при этом меняется сразу.
    fn delays(&mut self, event: &Event, channel: usize) -> bool {
        use crate::effects::{DELAY, EXTENDED, SCREAM_SPEED, SPEED};
        for i in 0..2 {
            let (effect, value) = (event.effect[i], event.value[i]);
            if (effect == SPEED && value < 0x20 || effect == SCREAM_SPEED) && value != 0 {
                self.speed = i32::from(value);
            }
        }
        for i in 0..2 {
            let (effect, value) = (event.effect[i], event.value[i]);
            if effect == EXTENDED && value >> 4 == DELAY && value & 15 != 0 {
                let channel = &mut self.channels[channel];
                (channel.delay, channel.delayed) = (i32::from(value & 15) + 1, *event);
                if event.instrument != 0 {
                    channel.delayed_instrument = i32::from(event.instrument);
                }
                return true;
            }
        }
        false
    }
    /// Первый ли это тик строки. S3M и IT считают первыми и те, с которых начинается каждый повтор задержанной строки.
    fn first(&self) -> bool {
        match self.m.tracker {
            Tracker::ScreamTracker | Tracker::ImpulseTracker => self.tick % self.speed == 0,
            _ => self.tick == 0,
        }
    }

    fn play_channel(&mut self, index: usize) {
        let first = self.first();
        let channel = &mut self.channels[index];
        if !first && channel.is(now::TEMPO_SLIDE) {
            self.tempo = (self.tempo + channel.tempo_slide).clamp(0x20, 0xFF);
        }
        if channel.delay > 0 {
            channel.delay -= 1;
            if channel.delay == 0 {
                let event = channel.delayed;
                self.read_event(&event, index);
            }
        }
        self.midi_order(index);
        let Some(action) = self.action_of(index) else {
            return self.slide_volume(index); // общая громкость песни скользит и на молчащей дорожке
        };
        let there = self.m.instruments.get(self.channels[index].instrument()).is_some_and(|instrument| !instrument.voicings.is_empty());
        if self.tick == 0 && action != ALIVE && (!there || action == NEW_NOTE_CUT) {
            return self.free_channel(index);
        }
        if !there {
            return;
        }
        if self.channels[index].is(now::RETRIG) {
            self.retrig(index);
        }
        let channel = &mut self.channels[index];
        if channel.key_off > 0 {
            channel.key_off -= 1;
            if channel.key_off == 0 {
                self.late_key_off(index);
            }
        }
        self.release(index, self.channels[index].was(state::SAMPLE_LET_GO));
        self.slide_volume(index);
        self.slide_pitch(index);
        self.slide_pan(index);
        self.set_loudness(index, action);
        self.set_pitch(index, action);
        self.set_pan(index, action);
        let channel = &mut self.channels[index];
        if channel.was(state::LET_GO_SOON) {
            channel.state |= state::LET_GO;
        }
    }
    fn retrig(&mut self, index: usize) {
        let late = self.m.has(quirk::RETRIG_LATE);
        let channel = &mut self.channels[index];
        channel.retrig_left -= 1;
        if channel.retrig_left == 0 || late && channel.retrig_left < 0 {
            let (add, times, by) = RETRIGS[channel.retrig_kind.min(16)];
            channel.volume = (channel.volume + add) * times / by;
            channel.retrig_left = channel.retrig;
            if channel.retrig_kind < 16 {
                self.place(index, 0);
            } else {
                channel.state |= state::END;
            }
        }
    }
    /// Эффект K в XM: клавишу отпускают посреди строки.
    fn late_key_off(&mut self, index: usize) {
        let channel = &mut self.channels[index];
        if self.m.tracker != Tracker::FastTracker {
            channel.state |= state::RELEASED;
        } else if self.tick < self.speed {
            if self.m.instruments[channel.instrument()].loudness.on {
                channel.state |= state::RELEASED;
            } else {
                channel.volume = 0;
            }
            channel.state |= state::FADES;
        }
    }

    fn slide_volume(&mut self, index: usize) {
        let first = self.tick % self.speed == 0;
        let channel = &mut self.channels[index];
        if !first || self.m.has(quirk::SLIDE_ALWAYS) {
            if channel.is(now::SONG_SLIDE) {
                self.volume += channel.song_slide.step;
            }
            if channel.is(now::VOLUME_SLIDE) {
                channel.volume += channel.volume_slide.step;
            }
            if channel.is(now::VOLUME_SLIDE_2) {
                channel.volume += channel.volume_slide_2.step;
            }
            if channel.is(now::TRACK_SLIDE) {
                channel.track_volume += channel.track_slide.step;
            }
        }
        if first {
            if channel.is(now::FINE_VOLUME) {
                channel.volume += channel.volume_slide.once;
            }
            if channel.is(now::FINE_VOLUME_2) && (!self.flow.again_set || self.flow.again_first) {
                channel.volume += channel.volume_slide_2.once;
            }
            if channel.is(now::FINE_TRACK) {
                channel.track_volume += channel.track_slide.once;
            }
            if channel.is(now::SONG_SLIDE) {
                self.volume += channel.song_slide.once;
            }
        }
        channel.volume = channel.volume.clamp(0, 64);
        channel.track_volume = channel.track_volume.clamp(0, 64);
        self.volume = self.volume.clamp(0, self.m.volume_top);
    }
    fn slide_pitch(&mut self, index: usize) {
        let first = self.first();
        let protracker = self.m.has(quirk::PROTRACKER);
        let limits = (self.m.pitch == Pitch::AmigaThreeOctaves).then(|| {
            let fine = self.channels[index].fine;
            (self.period(HIGHEST, fine), self.period(LOWEST, fine))
        });
        let channel = &mut self.channels[index];
        if !first {
            if channel.is(now::PITCH_SLIDE) {
                channel.period += f64::from(channel.pitch_slide);
                if protracker {
                    channel.porta_to = channel.period;
                }
            }
            if channel.is(now::PORTA) && channel.porta_to > 0.0 {
                let step = f64::from(channel.porta_step);
                let end = if channel.porta_way > 0 {
                    channel.period += step;
                    channel.period >= channel.porta_to
                } else {
                    channel.period -= step;
                    channel.period <= channel.porta_to
                };
                if end {
                    (channel.period, channel.porta_way) = (channel.porta_to, 0);
                    channel.now &= !now::PORTA;
                    if protracker {
                        channel.porta_to = -1.0;
                    }
                }
            }
        } else if channel.is(now::FINE_PITCH) {
            channel.period += channel.pitch_once;
        }
        match (self.m.pitch, limits) {
            (Pitch::Even, _) => channel.period = channel.period.clamp(0.0, 7680.0),
            (_, Some((high, low))) => channel.period = channel.period.clamp(high, low),
            _ => {}
        }
        if channel.period < 0.25 {
            self.set_volume(index, 0);
        }
    }
    fn slide_pan(&mut self, index: usize) {
        let first = self.first();
        let channel = &mut self.channels[index];
        if channel.is(now::PAN_SLIDE) {
            let slide = channel.pan_slide;
            channel.pan = (channel.pan + if first { slide.once } else { slide.step }).clamp(0, 0xFF);
        }
    }
    /// Звук то есть, то нет.
    fn tremor(&mut self, index: usize, volume: i32) -> i32 {
        let channel = &mut self.channels[index];
        let turn = |channel: &mut Channel| {
            channel.tremor = match channel.tremor {
                0 => channel.tremor_up | TREMOR_ON,
                TREMOR_ON => channel.tremor_down,
                _ => return false,
            };
            true
        };
        if self.m.tracker == Tracker::FastTracker {
            if channel.is(now::TREMOR) && self.tick != 0 {
                channel.tremor &= !TREMOR_WAITS;
                if !turn(channel) {
                    channel.tremor -= 1;
                }
            }
            return if channel.tremor & (TREMOR_ON | TREMOR_WAITS) == 0 { 0 } else { volume };
        }
        if !channel.is(now::TREMOR) {
            return volume;
        }
        turn(channel);
        channel.tremor = channel.tremor - 1 & 0xFF;
        if channel.tremor & TREMOR_ON == 0 { 0 } else { volume }
    }

    fn set_loudness(&mut self, index: usize, action: i32) {
        let first = self.first();
        let impulse = self.m.tracker == Tracker::ImpulseTracker;
        let channel = &mut self.channels[index];
        let instrument: &Instrument = &self.m.instruments[channel.instrument()];
        let envelope = &instrument.loudness;
        let released = channel.was(state::LET_GO) || action == NEW_NOTE_OFF;
        let mut fades = false;
        if self.m.quirks & quirk::KEYOFF_FADES != 0 {
            fades = released && (!envelope.on || envelope.looped);
        } else if self.m.tracker != Tracker::FastTracker {
            if !envelope.on && channel.was(state::LET_GO) {
                channel.fade = 0;
            }
            fades = released;
        }
        if channel.paused & paused::LOUDNESS == 0 {
            channel.loudness_at = advance(envelope, channel.loudness_at, released, channel.is(now::KEY_OFF), impulse);
        }
        let level = height(envelope, channel.loudness_at, 64);
        if envelope.on && envelope.count > 0 {
            let last = envelope.at(envelope.count - 1);
            if (channel.loudness_at >= last || envelope.count == 1) && !envelope.looped {
                channel.state |= state::ENVELOPE_END | if level == 0 { state::END } else { 0 };
            }
            if channel.loudness_at > last {
                if envelope.points[envelope.count - 1].1 == 0 {
                    channel.state |= state::END;
                } else if self.m.quirks & quirk::ENVELOPE_FADE != 0 {
                    channel.state |= state::FADES;
                }
            }
        }
        fades |= channel.was(state::FADES) || action == NEW_NOTE_FADE;
        if fades {
            if channel.fade > channel.fades_by {
                channel.fade -= channel.fades_by;
            } else {
                channel.fade = 0;
                channel.state |= state::END;
            }
        }
        if channel.was(state::END) && index >= self.m.tracks.len() {
            return self.free_channel(index);
        }
        let (own, by) = (instrument.volume, channel.voicing_volume);
        let mut volume = if impulse { channel.volume * (100 - channel.swing_volume) / 100 } else { channel.volume };
        if channel.is(now::TREMOLO) {
            let wave = channel.tremolo;
            if !first || !self.m.has(quirk::PROTRACKER) {
                volume += self.wave(wave, false) / 64;
            }
            if !first || self.m.has(quirk::VIBRATO_ALWAYS) {
                self.channels[index].tremolo.step();
            }
        }
        let channel = &self.channels[index];
        // Всё перемножаем: нота, затухание, огибающая, дорожка, песня, инструмент. Полная громкость — 1024.
        let volume = volume.clamp(0, 64) * channel.fade >> 6;
        let mut volume = ((level * self.volume * channel.track_volume / self.m.volume_top) as u32).wrapping_mul(volume as u32) >> 18;
        if self.m.has(quirk::INSTRUMENT_VOLUME) {
            volume = volume * (own * by) as u32 >> 12;
        }
        let volume = self.tremor(index, volume as i32);
        self.channels[index].loud = volume;
        self.set_volume(index, volume);
    }

    /// Аккорд перебором: какой полутон сейчас.
    fn chord(&mut self, index: usize) -> i32 {
        let channel = &mut self.channels[index];
        let at = channel.chord_at;
        channel.chord_at = (channel.chord_at + 1) % channel.chord_size.max(1);
        if !self.m.has(quirk::FAST_BUGS) {
            return channel.chord[at as usize % 3];
        }
        // Fasttracker 2 считает тики назад и берёт полутон из таблицы в 16 чисел; тиков больше — читает то, что лежит в памяти за ней.
        if channel.chord[1] == 0 && channel.chord[2] == 0 || self.tick == 0 {
            return 0;
        }
        match self.speed - self.tick % self.speed {
            16 => 0,
            i if i > 16 => channel.chord[2],
            i => channel.chord[(i % 3) as usize],
        }
    }
    fn set_pitch(&mut self, index: usize, action: i32) {
        let first = self.first();
        let impulse = self.m.tracker == Tracker::ImpulseTracker;
        let channel = &mut self.channels[index];
        let envelope = &self.m.instruments[channel.instrument()].pitch;
        if channel.paused & paused::PITCH == 0 {
            let released = channel.was(state::LET_GO) || action == NEW_NOTE_OFF;
            channel.pitch_at = advance(envelope, channel.pitch_at, released, channel.is(now::KEY_OFF), impulse);
        }
        let (level, filters) = (height(envelope, channel.pitch_at, 0), envelope.filter);
        let (own, sweep) = (channel.own_vibrato, channel.own_sweep);
        channel.own_vibrato.step();
        channel.own_sweep = if sweep > 1 { sweep - 2 } else { 0 };
        let mut shake = if own.speed == 0 { 0.0 } else { f64::from(self.wave(own, true)) / f64::from(4096 * (1 + sweep)) };
        if self.channels[index].is(now::VIBRATO) {
            if !first || !self.m.has(quirk::PROTRACKER) {
                let part = self.wave(self.channels[index].vibrato, true) / if self.m.has(quirk::VIBRATO_HALF) { 1024 } else { 512 };
                shake += f64::from(if self.m.has(quirk::VIBRATO_UPSIDE) { -part } else { part });
            }
            if !first || self.m.has(quirk::VIBRATO_ALWAYS) {
                self.channels[index].vibrato.step();
            }
        }
        let period = self.channels[index].period;
        if self.m.has(quirk::SCREAM_BUGS) && period < 0.25 {
            self.free_channel(index);
        }
        let mut chord = self.chord(index);
        let channel = &self.channels[index];
        let mut bend = self.bend(period.max(0.1) + shake, channel.note);
        if channel.was(state::STEPS) && channel.is(now::PORTA) {
            bend = (bend + 6400 * bend.signum()) / 12800 * 12800;
        }
        if chord != 0 && self.m.has(quirk::FAST_BUGS) {
            bend = bend / 12800 * 12800 + channel.fine * 100;
            if channel.note + chord > 107 && self.speed - self.tick % self.speed > 0 {
                chord = 108 - channel.note;
            }
        }
        if channel.pitch_at >= 0 && !filters {
            bend += level * 128; // двадцать пятая доля полутона
        }
        let mut hush = false;
        if chord != 0 {
            bend += 12800 * chord;
            if self.m.has(quirk::PROTRACKER) {
                // Выше третьей октавы ProTracker начинает снова снизу.
                if channel.note + chord > HIGHEST + 1 {
                    bend -= 12800 * 36;
                } else {
                    hush = channel.note + chord > HIGHEST;
                }
            }
        }
        let mut period = period_for_mixer(channel.note, bend);
        if self.m.has(quirk::SCREAM_BUGS) {
            period = period.max(16.239_270);
        }
        if hush {
            self.set_volume(index, 0);
        }
        if let Some(voice) = self.voice_of(index) {
            self.voices[voice].period = period;
        }
        if self.m.has(quirk::FILTER) {
            self.set_filter(index, filters.then_some(level));
        }
    }
    fn set_filter(&mut self, index: usize, envelope: Option<i32>) {
        let channel = &mut self.channels[index];
        let mut cutoff = channel.cutoff;
        if channel.pitch_at >= 0
            && let Some(level) = envelope
        {
            if level < 0xFE {
                channel.filter_envelope = level;
            }
            cutoff = cutoff * channel.filter_envelope >> 8;
        }
        let (cutoff, resonance) = (cutoff.min(0xFF), channel.resonance);
        if cutoff < 0xFE || resonance > 0 || channel.filter_may_stop {
            channel.filter_may_stop = false;
            if let Some(voice) = self.voice_of(index) {
                self.voices[voice].filter.set(self.rate, cutoff, resonance);
            }
        }
    }
    fn set_pan(&mut self, index: usize, action: i32) {
        let first = self.first();
        let impulse = self.m.tracker == Tracker::ImpulseTracker;
        let channel = &mut self.channels[index];
        let envelope = &self.m.instruments[channel.instrument()].place;
        if channel.paused & paused::PLACE == 0 {
            let released = channel.was(state::LET_GO) || action == NEW_NOTE_OFF;
            channel.place_at = advance(envelope, channel.place_at, released, channel.is(now::KEY_OFF), impulse);
        }
        let level = height(envelope, channel.place_at, 32);
        let mut shake = 0;
        if channel.is(now::PANBRELLO) {
            let wave = channel.panbrello;
            shake = self.wave(wave, false) / 512;
            if first {
                self.channels[index].panbrello.step();
            }
        }
        let channel = &mut self.channels[index];
        channel.place = channel.pan + shake + 0x80;
        let mut place = channel.pan + shake + (level - 32) * (128 - (channel.pan - 128).abs()) / 32;
        if impulse {
            place += channel.swing_pan * 4;
        }
        let place = if channel.surround { 0 } else { place.clamp(0, 255) - 0x80 };
        channel.final_place = place + 0x80;
        let place = if channel.surround { SURROUND } else { place };
        if let Some(voice) = self.voice_of(index) {
            self.voices[voice].pan = place;
        }
    }
}
