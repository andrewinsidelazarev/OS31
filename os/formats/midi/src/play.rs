//! Ход песни: события по одному меняют каналы, каналы нажимают клавиши, клавиши рождают голоса ([`crate::voice`]).
use crate::{
    bank::Bank,
    channel::{Channel, MIDDLE, Then, ruler},
    effects::Orders,
    smf::{Score, UNITS, What},
    voice::{BLOCK, Mix, Voice},
};
use os::{
    Result,
    alloc::{vec, vec::Vec},
};

/// Голосов одновременно. Нужно больше — самый тихий гаснет, и пока он гаснет, голосов бывает на [`SPARE`] больше.
const VOICES: usize = 48;
const SPARE: usize = 8;
/// Место ноты — с точностью до стольких кадров: трети миллисекунды не слышно, а голосам легче считать длинными кусками.
const GRID: u64 = 16;
/// Полная громкость 16-битного отсчёта: голоса считают в таких, как записаны в банке.
pub const FULL: f32 = 32768.0;
/// Канал ударных в General MIDI: десятый, а считаем мы с нуля.
const DRUMS: u8 = 9;

/// Для чьего синтезатора написана песня: она говорит это особым сообщением. От этого зависит, где у неё ударные.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    Any,
    General,
    General2,
    Roland,
    Yamaha,
}

/// Всё, что меняется по ходу песни. Копия — это место, с которого можно продолжить: из таких копий сделана перемотка.
#[derive(Clone)]
pub struct State {
    /// Все шестнадцать. В куче: у потока всего 32 КБ стека, а при открытии песни таких записей сразу несколько.
    pub channels: Vec<Channel>,
    pub voices: Vec<Voice>,
    pub mode: Mode,
    pub orders: Orders,
    /// Эффектам пришли новые настройки.
    pub ordered: bool,
    /// Общая громкость: какая сейчас и к какой идём.
    pub volume: [f32; 2],
    /// Кадров от начала песни.
    pub frame: u64,
    next: usize,
    note: u32,
    /// Каналы, которые песня назначила ударными.
    rhythm: u16,
    /// Сдвиг всех мелодических нот, полутоны, и общая настройка, сотые полутона: грубая и точная.
    lift: i8,
    tune: [f32; 2],
    over: bool,
}

pub struct Player {
    pub score: Score,
    pub bank: Bank,
    pub rate: f32,
    pub state: State,
    /// Только отмечаем, какие записи понадобятся: голоса не рождаются.
    survey: bool,
    /// Каналы и наборы, у которых есть ноты.
    pub heard: u16,
    pub sets: Vec<u32>,
}

impl Player {
    pub fn new(score: Score, bank: Bank, rate: u32) -> Result<Player> {
        let state = State {
            channels: vec![Channel::default(); 16],
            voices: Vec::with_capacity(VOICES + SPARE),
            mode: Mode::Any,
            orders: Orders::new(Mode::Any),
            ordered: true,
            volume: [1.0; 2],
            frame: 0,
            next: 0,
            note: 0,
            rhythm: 1 << DRUMS,
            lift: 0,
            tune: [0.0; 2],
            over: false,
        };
        let mut player = Player { score, bank, rate: rate as f32, state, survey: true, heard: 0, sets: Vec::new() };
        player.reset(Mode::Any)?;
        let start = player.state.clone();
        for event in 0..player.score.events.len() {
            player.apply(player.score.events[event].what)?;
        }
        player.state = start;
        player.survey = false;
        Ok(player)
    }
    /// Песня кончилась, и последний голос отзвучал.
    pub fn over(&self) -> bool {
        self.state.over && self.state.voices.is_empty()
    }
    /// Применить всё, что случилось к этому кадру. Ответ — сколько кадров можно играть до следующей ноты, но не больше `most`. Ручку,
    /// которую повернут чуть позже, поворачиваем сразу: полторы миллисекунды не слышны.
    fn events(&mut self, mut most: u32) -> Result<u32> {
        while let Some(&event) = self.score.events.get(self.state.next) {
            let at = u64::from(event.at) * self.rate as u64 / u64::from(UNITS) / GRID * GRID;
            let wait = at.saturating_sub(self.state.frame);
            if wait >= most.into() {
                return Ok(most);
            }
            if wait > 0 && matches!(event.what, What::On { .. } | What::Off { .. }) {
                most = wait as u32;
                return Ok(most);
            }
            self.state.next += 1;
            self.apply(event.what)?;
        }
        if !self.state.over && u64::from(self.score.end) * self.rate as u64 / u64::from(UNITS) <= self.state.frame {
            // Нот больше не будет: отпускаем всё, что забыли отпустить.
            self.state.over = true;
            for channel in 0..16 {
                self.pedals_off(channel);
                self.release_all(channel);
            }
        }
        Ok(most)
    }
    /// Сыграть кусок. Ответ — сколько в нём кадров.
    pub fn play(&mut self, mix: &mut Mix) -> Result<usize> {
        let count = self.events(BLOCK as u32)? as usize;
        mix.begin(count);
        let State { voices, channels, .. } = &mut self.state;
        voices.retain_mut(|voice| {
            let echo = f32::from(channels[usize::from(voice.channel)].ruler(ruler::ECHO)) / 127.0;
            voice.play(&self.bank, mix, count, echo, self.rate)
        });
        mix.pour(count);
        self.state.frame += count as u64;
        Ok(count)
    }
    /// С какой мощностью звучат сейчас каналы. Полная громкость — 1.
    pub fn powers(&self) -> [f32; 16] {
        let volume = self.state.volume[1] / FULL;
        let mut powers = [0.0; 16];
        for voice in &self.state.voices {
            powers[usize::from(voice.channel)] += voice.power(&self.bank) * volume * volume;
        }
        powers
    }
    /// Прожить кусок молча, не дольше `most` кадров. Ответ — сколько прошло и с какой мощностью это звучало бы.
    pub fn skip(&mut self, most: u32) -> Result<(u32, f32)> {
        let time = self.events(most)?;
        let mut power = 0.0;
        self.state.voices.retain_mut(|voice| {
            let (one, alive) = voice.skip(&self.bank, time, self.rate);
            power += one;
            alive
        });
        self.state.frame += u64::from(time);
        let volume = self.state.volume[1] / FULL;
        Ok((time, power * volume * volume))
    }

    fn apply(&mut self, what: What) -> Result {
        match what {
            What::On { channel, key, speed } => self.press(channel, key, speed),
            What::Off { channel, key } => {
                // Одну клавишу могли нажать дважды: отпускаем ту ноту, что старше.
                let mine = |voice: &&Voice| voice.channel == channel && voice.pressed == key && voice.down && !voice.released();
                if let Some(note) = self.state.voices.iter().filter(mine).map(|voice| voice.note).min() {
                    self.lift(channel, |voice| voice.note == note);
                }
            }
            What::Touch { channel, key, value } => {
                let state = &mut self.state;
                for voice in state.voices.iter_mut().filter(|voice| voice.channel == channel && voice.pressed == key) {
                    voice.touch = value;
                    voice.turn(&self.bank, &state.channels[usize::from(channel)], self.rate);
                }
            }
            What::Press { channel, value } => {
                self.state.channels[usize::from(channel)].pressure = value;
                self.turn_voices(channel);
            }
            What::Bend { channel, value } => {
                self.state.channels[usize::from(channel)].bend = value;
                self.turn_voices(channel);
            }
            What::Program { channel, number } => {
                self.state.channels[usize::from(channel)].program = number;
                self.choose(channel)?;
            }
            What::Control { channel, number, value } => self.control(channel, number, value),
            What::Special(number) => {
                let data = self.score.specials.get(number).to_vec();
                self.special(&data)?;
            }
        }
        Ok(())
    }
    /// Взять из банка набор для программы канала.
    fn choose(&mut self, channel: u8) -> Result {
        let state = &mut self.state;
        let one = &mut state.channels[usize::from(channel)];
        let (bank, own) = (one.bank(), state.rhythm >> channel & 1 != 0);
        one.drums = match state.mode {
            Mode::Any | Mode::General => channel == DRUMS,
            Mode::General2 => one.ruler(ruler::BANK) == 120 || channel == DRUMS && one.ruler(ruler::BANK) != 121,
            Mode::Roland => own,
            Mode::Yamaha => matches!(one.ruler(ruler::BANK), 126 | 127) || own && one.ruler(ruler::BANK) == 0,
        };
        // Ударные лежат в банке 128. Нет нужного банка — берём такой же инструмент из главного; у ударных есть ещё обычный набор.
        let places = match one.drums {
            true => [(128 | u16::from(bank), one.program), (128, one.program), (128, 0)],
            false => [(bank.into(), one.program), (0, one.program), (0, one.program)],
        };
        one.common = if one.drums { 0.0 } else { state.tune[0] + state.tune[1] };
        one.set = None;
        for (bank, program) in places {
            one.set = self.bank.find(bank, program)?;
            if one.set.is_some() {
                break;
            }
        }
        Ok(())
    }
    /// На канале что-то повернули: пересчитать его голоса.
    fn turn_voices(&mut self, channel: u8) {
        let state = &mut self.state;
        for voice in state.voices.iter_mut().filter(|voice| voice.channel == channel) {
            voice.turn(&self.bank, &state.channels[usize::from(channel)], self.rate);
        }
    }

    fn press(&mut self, channel: u8, pressed: u8, force: u8) {
        let state = &mut self.state;
        let one = &mut state.channels[usize::from(channel)];
        let Some(set) = one.set else { return };
        let key = if one.drums { pressed.into() } else { i32::from(pressed) + i32::from(state.lift) };
        let Some(key) = u8::try_from(key).ok().filter(|key| *key < 128) else { return };
        let zones = self.bank.zones_of(set);
        if self.survey {
            for zone in zones {
                if self.bank.zones[zone].fits(key, force) {
                    let sound = self.bank.zones[zone].sound as usize;
                    self.bank.sounds[sound].used = true;
                    self.heard |= 1 << channel;
                    if !self.sets.contains(&set) {
                        self.sets.push(set);
                    }
                }
            }
            return;
        }
        if one.single {
            state.voices.iter_mut().filter(|voice| voice.channel == channel && !voice.released()).for_each(|voice| voice.leave(self.rate));
        }
        let from = one.last_key.replace(key);
        state.note += 1;
        for zone in zones {
            if !self.bank.zones[zone].fits(key, force) {
                continue;
            }
            let mut voice = Voice::new(&self.bank, zone as u32, one, channel, pressed, key, force, state.note, self.rate);
            if voice.class != 0 {
                // Открытая и закрытая тарелки не звучат вместе: новая глушит старую.
                let rival = |other: &&mut Voice| other.channel == channel && other.class == voice.class && other.note != state.note;
                state.voices.iter_mut().filter(rival).for_each(|other| other.leave(self.rate));
            }
            if let (true, Some(from), time @ 1..) = (one.on(ruler::GLIDE), from.filter(|from| *from != key), one.ruler(ruler::GLIDE_TIME)) {
                // Октава — от сотой доли секунды до двух с половиной секунд.
                let octave = 0.01 * os::float::exp2(f32::from(time) / 16.0) * self.rate;
                (voice.glide, voice.glide_step) = ((f32::from(from) - f32::from(key)) * 100.0, 1200.0 / octave);
            }
            if state.voices.iter().filter(|voice| !voice.leaving).count() >= VOICES {
                let Some(note) = weakest(&state.voices) else { continue };
                state.voices.iter_mut().filter(|voice| voice.note == note && !voice.leaving).for_each(|voice| voice.leave(self.rate));
            }
            if state.voices.len() >= VOICES + SPARE {
                // Места нет даже для гаснущих: убираем самый тихий из них.
                let quiet = |at: &usize| (!state.voices[*at].leaving, state.voices[*at].loudness());
                let Some(last) = (0..state.voices.len()).min_by(|a, b| quiet(a).partial_cmp(&quiet(b)).unwrap_or(core::cmp::Ordering::Equal)) else {
                    continue;
                };
                state.voices.swap_remove(last);
            }
            state.voices.push(voice);
        }
    }
    /// Клавиши отпустили. Голос гаснет, если его не держит педаль: правая держит все ноты, средняя — те, что звучали, когда её нажали.
    fn lift(&mut self, channel: u8, which: impl Fn(&Voice) -> bool) {
        let state = &mut self.state;
        let one = &state.channels[usize::from(channel)];
        let (pedal, middle) = (one.on(ruler::PEDAL), one.on(ruler::MIDDLE_PEDAL));
        for voice in state.voices.iter_mut().filter(|voice| voice.channel == channel && !voice.released() && which(voice)) {
            voice.down = false;
            if !(pedal || middle && voice.caught) {
                voice.release(&self.bank, self.rate);
            }
        }
    }
    fn pedals_off(&mut self, channel: u8) {
        let one = &mut self.state.channels[usize::from(channel)];
        one.rulers[usize::from(ruler::PEDAL)] = 0;
        one.rulers[usize::from(ruler::MIDDLE_PEDAL)] = 0;
        self.lift(channel, |voice| !voice.down);
    }
    fn release_all(&mut self, channel: u8) {
        self.lift(channel, |voice| voice.down);
    }
    fn control(&mut self, channel: u8, number: u8, value: u8) {
        let before = self.state.channels[usize::from(channel)].on(ruler::MIDDLE_PEDAL);
        match number {
            ruler::SILENCE => self.state.voices.iter_mut().filter(|voice| voice.channel == channel && !voice.leaving).for_each(|voice| voice.leave(self.rate)),
            ruler::RELEASE.. => {
                self.release_all(channel);
                if number >= ruler::ONE_NOTE {
                    self.state.channels[usize::from(channel)].single = number == ruler::ONE_NOTE;
                }
            }
            ruler::RESET => {
                self.pedals_off(channel);
                self.state.channels[usize::from(channel)].reset();
                self.state.voices.iter_mut().filter(|voice| voice.channel == channel).for_each(|voice| voice.touch = 0);
                self.turn_voices(channel);
            }
            _ => {
                match self.state.channels[usize::from(channel)].turn(number, value) {
                    Then::Nothing => return,
                    Then::Other(number, value) => return self.control(channel, number, value),
                    Then::Turn => {}
                }
                if number == ruler::MIDDLE_PEDAL && (value >= 64) != before {
                    let held = |voice: &&mut Voice| voice.channel == channel && !voice.released();
                    self.state.voices.iter_mut().filter(held).for_each(|voice| voice.caught = value >= 64 && voice.down);
                }
                if matches!(number, ruler::PEDAL | ruler::MIDDLE_PEDAL) {
                    self.lift(channel, |voice| !voice.down);
                }
                self.turn_voices(channel);
            }
        }
    }

    /// Всё с начала: так песня подстраивает синтезатор под себя.
    fn reset(&mut self, mode: Mode) -> Result {
        let state = &mut self.state;
        state.voices.iter_mut().filter(|voice| !voice.leaving).for_each(|voice| voice.leave(self.rate));
        state.channels.fill(Channel::default());
        (state.mode, state.orders, state.ordered) = (mode, Orders::new(mode), true);
        (state.volume[1], state.rhythm, state.lift, state.tune) = (1.0, 1 << DRUMS, 0, [0.0; 2]);
        (0..16).try_for_each(|channel| self.choose(channel))
    }
    fn retune(&mut self) {
        let common = self.state.tune[0] + self.state.tune[1];
        for channel in 0..16u8 {
            let one = &mut self.state.channels[usize::from(channel)];
            one.common = if one.drums { 0.0 } else { common };
            self.turn_voices(channel);
        }
    }
    /// Назначить партию ударной или обычной.
    fn assign(&mut self, channel: u8, drums: bool) -> Result {
        self.state.rhythm = self.state.rhythm & !(1 << channel) | u16::from(drums) << channel;
        self.choose(channel)
    }
    /// Особое сообщение: байты после `F0`. Первый — чьё оно: общее, Roland или Yamaha.
    fn special(&mut self, data: &[u8]) -> Result {
        let part = |value: u8| f32::from(value) / 127.0;
        let wide = |low: u8, high: u8| u16::from(high & 0x7F) << 7 | u16::from(low & 0x7F);
        match *data {
            [0x7E, _, 9, kind @ (1 | 3)] => self.reset(if kind == 1 { Mode::General } else { Mode::General2 }),
            [0x7F, _, 4, 1, low, high] => self.master(f32::from(wide(low, high)) / 16383.0),
            [0x7F, _, 4, 3, low, high] => {
                self.state.tune[1] = (f32::from(wide(low, high)) - f32::from(MIDDLE)) / f32::from(MIDDLE) * 100.0;
                self.retune();
                Ok(())
            }
            [0x7F, _, 4, 4, _, high] => {
                self.state.tune[0] = (f32::from(high) - 64.0) * 100.0;
                self.retune();
                Ok(())
            }
            // Roland GS: «запиши эти байты по этому адресу». Последний байт — проверочная сумма; бывает, что её забыли.
            [0x41, _, 0x42, 0x12, 0x40, page, at, first, ref values @ ..] => {
                let values = core::iter::once(&first).chain(values.split_last().map_or(values, |(_, values)| values));
                for (at, &value) in (at..0x80).zip(values) {
                    match (page, at) {
                        (0, 0x7F) => self.reset(Mode::Roland)?,
                        (0, 4) => self.master(part(value))?,
                        (0, 5) => self.state.lift = (i32::from(value) - 64).clamp(-24, 24) as i8,
                        (1, 0x30..=0x3F) => {
                            self.state.orders.roland(at - 0x30, value);
                            self.state.ordered = true;
                        }
                        // Партии считают странно: нулевая — это десятый канал, а первые девять идут по порядку.
                        (0x10..=0x1F, 0x15) => {
                            self.state.mode = Mode::Roland;
                            let channel = match page & 15 {
                                0 => DRUMS,
                                part @ 1..=9 => part - 1,
                                part => part,
                            };
                            self.assign(channel, value != 0)?;
                            self.state.ordered = true;
                        }
                        _ => {}
                    }
                }
                Ok(())
            }
            // Yamaha XG: одно число или пачка; у пачки спереди её размер, а сзади — сумма.
            [0x43, 0x10..=0x1F, 0x4C, high, middle, low, ref values @ ..] => self.yamaha([high, middle], low, values),
            [0x43, 0..=0x0F, 0x4C, _, _, high, middle, low, ref values @ .., _] => self.yamaha([high, middle], low, values),
            _ => Ok(()),
        }
    }
    fn master(&mut self, volume: f32) -> Result {
        self.state.volume[1] = volume;
        Ok(())
    }
    fn yamaha(&mut self, page: [u8; 2], low: u8, values: &[u8]) -> Result {
        for (at, &value) in (low..0x80).zip(values) {
            match (page, at) {
                ([0, 0], 0x7E) => self.reset(Mode::Yamaha)?,
                ([0, 0], 4) => self.master(f32::from(value) / 127.0)?,
                ([2, 1], 0..0x60) => {
                    self.state.orders.yamaha(at, value);
                    self.state.ordered = true;
                }
                ([8, channel @ 0..=15], 7) => self.assign(channel, value != 0)?,
                _ => {}
            }
        }
        Ok(())
    }
}
/// Какой ноте уступить место: самой тихой из отпущенных, потом из тех, что держит педаль, потом из прошедших атаку.
fn weakest(voices: &[Voice]) -> Option<u32> {
    let turn = |voice: &Voice| match voice {
        voice if voice.leaving => None,
        voice if voice.released() => Some(0),
        voice if !voice.down => Some(1),
        voice if voice.settled() => Some(2),
        _ => None,
    };
    let quieter = |a: &(u8, f32, u32), b: &(u8, f32, u32)| a.partial_cmp(b).unwrap_or(core::cmp::Ordering::Equal);
    voices.iter().filter_map(|voice| Some((turn(voice)?, voice.loudness(), voice.note))).min_by(quieter).map(|(_, _, note)| note)
}
