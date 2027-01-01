//! Банк инструментов SoundFont 2: записи настоящих инструментов и правила, какую из них и как играть для какой ноты.
//!
//! УСТРОЙСТВО. Программа канала («скрипка», «рояль») — это набор. Набор состоит из зон, и каждая называет инструмент банка; у инструмента
//! свои зоны, а они уже называют запись. У зоны сказано, от какой до какой клавиши и от какой до какой силы удара она звучит: рояль — это
//! десяток записей, и каждой достался свой кусок клавиатуры. Рядом с границами стоят настройки — громкость, панорама, огибающие, фильтр:
//! у набора они прибавляются к настройкам инструмента. Первая зона без записи — общая: её настройки относятся ко всем остальным.
//!
//! МОДУЛЯТОРЫ — правила вида «ручка 74 двигает срез фильтра». Десяток правил есть у каждой ноты, банк может их заменить и добавить свои.
//!
//! С ДИСКА — ТОЛЬКО НУЖНОЕ. Банки бывают больше ста мегабайтов, а песне нужен десяток инструментов. Поэтому сначала читаем одни описания,
//! потом проходим песню и отмечаем записи, которые в ней прозвучат, и лишь их берём с диска.
use os::{
    Error, Result,
    alloc::{rc::Rc, string::String, vec::Vec},
    bytes_of_mut,
    codec::{Source, add, room},
};

/// Настройки зоны: номера, под которыми они стоят в файле.
pub mod set {
    pub const START: usize = 0;
    pub const END: usize = 1;
    pub const LOOP_START: usize = 2;
    pub const LOOP_END: usize = 3;
    pub const WOBBLE_PITCH: usize = 5;
    pub const VIBRATO_PITCH: usize = 6;
    pub const SWEEP_PITCH: usize = 7;
    pub const CUT: usize = 8;
    pub const RESONANCE: usize = 9;
    pub const WOBBLE_CUT: usize = 10;
    pub const SWEEP_CUT: usize = 11;
    pub const WOBBLE_GAIN: usize = 13;
    pub const CHORUS: usize = 15;
    pub const REVERB: usize = 16;
    pub const PAN: usize = 17;
    /// Ожидание и высота качания; следом — то же у вибрато.
    pub const WOBBLE: usize = 21;
    pub const VIBRATO: usize = 23;
    /// Огибающая, которой управляют высотой и фильтром; следом — огибающая громкости. У каждой восемь чисел, порядок один.
    pub const SWEEP: usize = 25;
    pub const VOLUME: usize = 33;
    pub const INSTRUMENT: usize = 41;
    pub const KEYS: usize = 43;
    pub const FORCES: usize = 44;
    pub const FIXED_KEY: usize = 46;
    pub const FIXED_FORCE: usize = 47;
    pub const QUIETER: usize = 48;
    pub const SEMITONES: usize = 51;
    pub const CENTS: usize = 52;
    pub const RECORD: usize = 53;
    pub const LOOPS: usize = 54;
    /// На сколько сотых полутона отличаются соседние клавиши.
    pub const SCALE: usize = 56;
    pub const CLASS: usize = 57;
    pub const ROOT: usize = 58;
    pub const COUNT: usize = 60;
}
use set::COUNT;
pub type Set = [i16; COUNT];

/// С чего начинает зона инструмента, в которой ничего не сказано.
const USUAL: Set = {
    let mut usual = [0; COUNT];
    usual[set::CUT] = 13500;
    let mut at = set::WOBBLE;
    while at < 39 {
        // Время здесь — степень двойки: −12000 — это одна тысячная секунды, всё равно что ничего. А высота качания и уровень — не время.
        if !matches!(at, 22 | 24 | 29 | 31 | 32 | 37) {
            usual[at] = -12000;
        }
        at += 1;
    }
    usual[set::KEYS] = 0x7F00;
    usual[set::FORCES] = 0x7F00;
    usual[set::FIXED_KEY] = -1;
    usual[set::FIXED_FORCE] = -1;
    usual[set::SCALE] = 100;
    usual[set::ROOT] = -1;
    usual
};
/// Зона набора ничего не прибавляет, пока не скажет.
const NOTHING: Set = {
    let mut nothing = [0; COUNT];
    nothing[set::KEYS] = 0x7F00;
    nothing[set::FORCES] = 0x7F00;
    nothing
};
/// В каких пределах бывает сумма настроек набора и инструмента.
fn limits(what: usize) -> (i32, i32) {
    match what {
        5..=7 | 10 | 11 => (-12000, 12000),
        8 => (1500, 13500),
        9 => (0, 960),
        13 => (-960, 960),
        15 | 16 | 29 => (0, 1000),
        17 => (-500, 500),
        22 | 24 => (-16000, 4500),
        21 | 23 | 25 | 27 | 33 | 35 => (-12000, 5000),
        26 | 28 | 30 | 34 | 36 | 38 => (-12000, 8000),
        31 | 32 | 39 | 40 => (-1200, 1200),
        37 | 48 => (0, 1440),
        _ => (-32768, 32767),
    }
}

/// Правило «источник двигает настройку».
#[derive(Clone, Copy, PartialEq)]
pub struct Modulator {
    /// Источник: ручка или свойство ноты и форма кривой.
    pub from: u16,
    pub to: u16,
    /// На сколько двигает источник, выкрученный до конца.
    pub most: i16,
    /// Второй источник: на него умножается первый.
    pub by: u16,
    pub positive: bool,
}
const fn rule(from: u16, to: usize, most: i16) -> Modulator {
    Modulator { from, to: to as u16, most, by: 0, positive: false }
}
/// Правила, которые есть у каждой ноты. Девять первых — из описания формата, но без «сила удара двигает фильтр»: так делают и другие
/// проигрыватели, потому что банки настроены без него. Посылы в реверберацию и хорус впятеро сильнее, чем в описании: иначе эффектов не
/// слышно. Остальные — ручки, которые появились в General MIDI 2.
const RULES: [Modulator; 14] = [
    rule(0x0502, set::QUIETER, 960),      // сила удара
    rule(0x0081, set::VIBRATO_PITCH, 50), // колесо модуляции
    rule(0x0587, set::QUIETER, 960),      // ручка 7, громкость
    rule(0x000D, set::VIBRATO_PITCH, 50), // давление на клавиши
    rule(0x028A, set::PAN, 500),          // ручка 10, панорама
    rule(0x058B, set::QUIETER, 960),      // ручка 11, выразительность
    rule(0x00DB, set::REVERB, 1000),      // ручка 91
    rule(0x00DD, set::CHORUS, 1000),      // ручка 93
    rule(0x0AC9, set::VOLUME + 1, 6000),  // ручка 73, атака
    rule(0x02C8, set::VOLUME + 5, 3600),  // ручка 72, затухание
    rule(0x02CB, set::VOLUME + 3, 3600),  // ручка 75, спад
    rule(0x02CA, set::CUT, 9600),         // ручка 74, яркость
    rule(0x02C7, set::RESONANCE, 250),    // ручка 71, резонанс
    rule(0x0CC3, set::CUT, -1200),        // левая педаль: мягче
];
impl Modulator {
    fn same(&self, other: &Modulator) -> bool {
        (self.from, self.to, self.by) == (other.from, other.to, other.by)
    }
    /// Умеем ли мы такое правило. Правил, которые управляют другими правилами, не бывает и у других.
    fn known(&self) -> bool {
        let source = |from: u16| {
            let number = from & 0x7F;
            let good = if from & 0x80 != 0 { !matches!(number, 0 | 6 | 32..=63 | 98..=101 | 120..) } else { matches!(number, 0 | 2 | 3 | 10 | 13 | 14 | 16) };
            good && from >> 10 < 4
        };
        usize::from(self.to) < COUNT && source(self.from) && source(self.by)
    }
}
/// Правило зоны заменяет такое же правило по умолчанию и общей зоны.
fn replace(rules: &mut Vec<Modulator>, new: Modulator) {
    match rules.iter_mut().find(|rule| rule.same(&new)) {
        Some(rule) => *rule = new,
        None => rules.push(new),
    }
}

/// Зона, готовая играть.
pub struct Zone {
    pub set: Set,
    pub rules: Rc<[Modulator]>,
    /// Номер записи в [`Bank::sounds`].
    pub sound: u32,
}
impl Zone {
    pub fn fits(&self, key: u8, force: u8) -> bool {
        let inside = |what: usize, value: u8| {
            let [low, high] = self.set[what].to_le_bytes();
            (low..=high).contains(&value)
        };
        inside(set::KEYS, key) && inside(set::FORCES, force)
    }
}

/// Запись инструмента.
///
/// Отсчёт между отсчётами мы вычисляем по четырём соседям. Чтобы у краёв не пришлось каждый раз думать, есть ли сосед, вокруг записи стоят
/// запасные отсчёты: один перед началом и три после конца. У записи с петлёй после конца стоят отсчёты её начала — те, что и прозвучат.
#[derive(Default)]
pub struct Sound {
    pub data: Vec<i16>,
    /// Дошли до этого места — запись кончилась или начинает петлю сначала.
    pub edge: u32,
    /// Длина петли; 0 — петли нет.
    pub length: u32,
    /// Какой она была в файле, пока её не повторили.
    pub turn: u32,
    /// Частота записи: какой она была в файле и какой стала, если отсчёты пришлось прорежать.
    own_rate: f32,
    pub rate: f32,
    pub root: u8,
    /// Поправка высоты, сотые полутона.
    pub cents: i8,
    /// Та же запись без петли: на неё переходят, когда клавишу отпустили.
    pub open: Option<u32>,
    pub used: bool,
    /// Мощность звука в каждом куске по [`PART`] отсчётов: по ней прикидываем громкость песни.
    pub power: Vec<f32>,
    /// Где лежит в файле: первый отсчёт, петля, конец.
    place: [u32; 4],
}
pub const PART: usize = 512;
/// Петлю короче этого повторяем несколько раз: высокая нота шагает по записи десятками отсчётов и иначе перескочила бы её всю.
const SHORT: u32 = 64;

/// Списки описаний в файле и размер записи в каждом.
const LISTS: [(&[u8; 4], usize); 9] =
    [(b"phdr", 38), (b"pbag", 4), (b"pmod", 10), (b"pgen", 4), (b"inst", 22), (b"ibag", 4), (b"imod", 10), (b"igen", 4), (b"shdr", 46)];
/// Наборы и инструменты описаны одинаково: сам список, где в нём номер первой зоны, и какая настройка называет следующую ступень.
struct Step {
    list: usize,
    zones: usize,
    next: usize,
}
const PRESETS: Step = Step { list: 0, zones: 24, next: set::INSTRUMENT };
const INSTRUMENTS: Step = Step { list: 4, zones: 20, next: set::RECORD };
const RECORDS: usize = 8;

/// Больше зон, настроек и правил в одном месте бывает только в испорченном файле.
const ZONES: usize = 2048;
const LINES: usize = 256;

pub struct Bank {
    lists: [Vec<u8>; 9],
    /// Где в файле начинаются отсчёты и сколько их.
    data: (u64, u32),
    pub name: String,
    pub zones: Vec<Zone>,
    pub sounds: Vec<Sound>,
    /// Наборы, которые уже спрашивали: номер в файле и где их зоны.
    known: Vec<(u32, u32, u32)>,
}

impl Bank {
    pub fn open(file: &mut Source) -> Result<Bank> {
        let bad = Error::BAD_VALUE;
        let mut head = [0; 12];
        file.exact(&mut head)?;
        if !head.starts_with(b"RIFF") || &head[8..] != b"sfbk" {
            return Err(bad);
        }
        let mut bank = Bank { lists: Default::default(), data: (0, 0), name: String::new(), zones: Vec::new(), sounds: Vec::new(), known: Vec::new() };
        let mut at = 12;
        while at + 8 <= file.size() {
            file.seek(at);
            let mut head = [0; 8];
            file.exact(&mut head)?;
            let (name, size) = (&head[..4], u32::from_le_bytes([head[4], head[5], head[6], head[7]]));
            at += 8;
            if name == b"LIST" {
                at += 4; // это коробка с кусками: идём внутрь
                continue;
            }
            let fits = u64::from(size) <= file.size() - at;
            if let Some(list) = LISTS.iter().position(|(own, _)| *own == name) {
                if !fits || size > 16 << 20 {
                    return Err(bad);
                }
                bank.lists[list] = room(size as usize)?;
                file.exact(&mut bank.lists[list])?;
            } else if name == b"smpl" {
                bank.data = (at, u64::from(size).min(file.size() - at) as u32 / 2);
            } else if name == b"INAM" && fits && size < 256 {
                let mut text = [0; 256];
                file.exact(&mut text[..size as usize])?;
                bank.name = crate::tags::unknown(&text[..size as usize]);
            }
            at += u64::from(size) + u64::from(size & 1);
        }
        if bank.data.1 == 0 || bank.lists.iter().any(|list| list.is_empty()) { Err(bad) } else { Ok(bank) }
    }
    fn count(&self, list: usize) -> usize {
        self.lists[list].len() / LISTS[list].1
    }
    /// Кусок записи номер `line`. Нет такой — нули: испорченный файл не должен ничего уронить.
    fn part<const SIZE: usize>(&self, list: usize, line: usize, at: usize) -> [u8; SIZE] {
        let from = line * LISTS[list].1 + at;
        self.lists[list].get(from..from + SIZE).and_then(|part| part.try_into().ok()).unwrap_or([0; SIZE])
    }
    fn half(&self, list: usize, line: usize, at: usize) -> u16 {
        u16::from_le_bytes(self.part(list, line, at))
    }

    /// Набор с этим номером. Ответ — номер, с которым его зоны даёт [`Bank::zones_of`].
    pub fn find(&mut self, bank: u16, program: u8) -> Result<Option<u32>> {
        // Последняя запись каждого списка — конец, а не набор.
        let last = self.count(PRESETS.list).saturating_sub(1);
        let Some(line) = (0..last).find(|&line| self.part::<4>(PRESETS.list, line, 20) == [program, 0, bank as u8, (bank >> 8) as u8]) else {
            return Ok(None);
        };
        if let Some(known) = self.known.iter().position(|known| known.0 == line as u32) {
            return Ok(Some(known as u32));
        }
        let first = self.zones.len() as u32;
        self.build(line)?;
        add(&mut self.known, (line as u32, first, self.zones.len() as u32))?;
        Ok(Some(self.known.len() as u32 - 1))
    }
    pub fn zones_of(&self, set: u32) -> core::ops::Range<usize> {
        let (_, first, last) = self.known[set as usize];
        first as usize..last as usize
    }
    /// Сложить зоны набора с зонами его инструментов.
    fn build(&mut self, line: usize) -> Result {
        let mut upper = Vec::new();
        self.walk(&PRESETS, line, &NOTHING, &[], |set, rules, next| upper.push((*set, rules.to_vec(), next)));
        for (preset, more, instrument) in upper {
            let mut lower = Vec::new();
            self.walk(&INSTRUMENTS, instrument, &USUAL, &RULES, |set, rules, next| lower.push((*set, rules.to_vec(), next)));
            for (mut set, mut rules, record) in lower {
                if self.zones.len() >= ZONES * 4 {
                    return Ok(());
                }
                for what in 0..COUNT {
                    let (own, plus) = (i32::from(set[what]), i32::from(preset[what]));
                    set[what] = match what {
                        // Границы пересекаются…
                        set::KEYS | set::FORCES => {
                            let ([low, high], [from, to]) = (set[what].to_le_bytes(), preset[what].to_le_bytes());
                            i16::from_le_bytes([low.max(from), high.min(to)])
                        }
                        // …о записи говорит только инструмент…
                        0..=4 | 12 | 45..=47 | 50 | 54 | 57 | 58 => set[what],
                        // …а остальное складывается.
                        _ => {
                            let (least, most) = limits(what);
                            (own + plus).clamp(least, most) as i16
                        }
                    };
                }
                let empty = |what: usize| set[what].to_le_bytes()[0] > set[what].to_le_bytes()[1];
                if empty(set::KEYS) || empty(set::FORCES) {
                    continue;
                }
                for rule in &more {
                    match rules.iter_mut().find(|own| own.same(rule)) {
                        Some(own) => own.most = own.most.saturating_add(rule.most),
                        None => rules.push(*rule),
                    }
                }
                let Some(sound) = self.sound(&set, record)? else { continue };
                // Правила у соседних зон почти всегда одни и те же: держим их один раз.
                let rules = match self.zones.last() {
                    Some(zone) if *zone.rules == *rules => zone.rules.clone(),
                    _ => rules.into(),
                };
                add(&mut self.zones, Zone { set, rules, sound })?;
            }
        }
        Ok(())
    }
    /// Пройти зоны одного набора или инструмента: их настройки, правила и номер того, что они называют.
    fn walk(&self, step: &Step, line: usize, set: &Set, rules: &[Modulator], mut each: impl FnMut(&Set, &[Modulator], usize)) {
        if line + 1 >= self.count(step.list) {
            return;
        }
        let (zones, modulators, settings) = (step.list + 1, step.list + 2, step.list + 3);
        let lines = |list: usize, line: usize, at: usize, most: usize| {
            let (from, to) = (usize::from(self.half(list, line, at)), usize::from(self.half(list, line + 1, at)));
            from..to.min(from + most)
        };
        let (mut common, mut common_rules) = (*set, rules.to_vec());
        for (order, zone) in lines(step.list, line, step.zones, ZONES).enumerate() {
            let (mut set, mut rules, mut next) = (common, common_rules.clone(), None);
            for line in lines(zones, zone, 0, LINES) {
                let (what, value) = (usize::from(self.half(settings, line, 0)), self.half(settings, line, 2));
                if what == step.next {
                    next = Some(usize::from(value));
                    break;
                }
                if what < COUNT {
                    set[what] = value as i16;
                }
            }
            for line in lines(zones, zone, 2, LINES) {
                let half = |at: usize| self.half(modulators, line, at);
                let rule = Modulator { from: half(0), to: half(2), most: half(4) as i16, by: half(6), positive: half(8) == 2 };
                if rule.known() {
                    replace(&mut rules, rule);
                }
            }
            match next {
                Some(next) => each(&set, &rules, next),
                None if order == 0 => (common, common_rules) = (set, rules),
                None => {}
            }
        }
    }
    /// Номер записи, которую играет зона с такими настройками.
    fn sound(&mut self, set: &Set, record: usize) -> Result<Option<u32>> {
        // Записей из ПЗУ старой звуковой карты и сжатых в файле нет.
        if record + 1 >= self.count(RECORDS) || self.half(RECORDS, record, 44) & 0x8010 != 0 {
            return Ok(None);
        }
        // Зона может сдвинуть любое из четырёх мест: на столько-то отсчётов и столько-то раз по 32768.
        let place = |at: usize, fine: usize, coarse: usize| {
            let shift = i64::from(set[fine]) + (i64::from(set[coarse]) << 15);
            (i64::from(u32::from_le_bytes(self.part(RECORDS, record, at))) + shift).clamp(0, self.data.1.into()) as u32
        };
        let (start, end) = (place(20, set::START, 4), place(24, set::END, 12));
        let (first, last) = (place(28, set::LOOP_START, 45), place(32, set::LOOP_END, 50));
        let loops = set[set::LOOPS] & 3;
        let looped = loops & 1 != 0 && first < last && last > start;
        if !looped && start >= end {
            return Ok(None);
        }
        let rate = u32::from_le_bytes(self.part(RECORDS, record, 36));
        let [root, cents] = self.part(RECORDS, record, 40);
        let own = |root: i16| u8::try_from(root).ok().filter(|root| *root < 128);
        let mut sound = Sound {
            own_rate: if rate == 0 { 44100.0 } else { rate as f32 },
            root: own(set[set::ROOT]).or(own(root.into())).unwrap_or(60),
            cents: cents as i8,
            place: if looped { [start, first.max(start), last, last] } else { [start, 0, 0, end] },
            ..Sound::default()
        };
        if looped && loops == 3 && end > last {
            let open = Sound { place: [start, 0, 0, end], own_rate: sound.own_rate, root: sound.root, cents: sound.cents, ..Sound::default() };
            sound.open = Some(self.keep(open)?);
        }
        self.keep(sound).map(Some)
    }
    /// Такая запись уже есть — второй раз её не держим.
    fn keep(&mut self, sound: Sound) -> Result<u32> {
        let same = |other: &Sound| (other.place, other.root, other.cents, other.open) == (sound.place, sound.root, sound.cents, sound.open);
        if let Some(known) = self.sounds.iter().position(same) {
            return Ok(known as u32);
        }
        add(&mut self.sounds, sound)?;
        Ok(self.sounds.len() as u32 - 1)
    }

    /// Прочесть с диска записи, которые отмечены как нужные. Не хватает памяти — у самых длинных оставляем каждый второй отсчёт.
    pub fn load(&mut self, file: &mut Source, most: usize) -> Result {
        for sound in 0..self.sounds.len() {
            if let Sound { used: true, open: Some(open), .. } = self.sounds[sound] {
                self.sounds[open as usize].used = true;
            }
        }
        let mut order: Vec<usize> = (0..self.sounds.len()).filter(|&sound| self.sounds[sound].used).collect();
        let size = |sound: &Sound, halves: u32| ((sound.place[3] - sound.place[0]) as usize) >> halves;
        let mut halves: Vec<u32> = room(self.sounds.len())?;
        self.sounds.iter_mut().for_each(|sound| sound.data = Vec::new()); // прошлый раз могло не хватить памяти
        while order.iter().map(|&sound| size(&self.sounds[sound], halves[sound])).sum::<usize>() > most {
            let Some(&longest) = order.iter().max_by_key(|&&sound| size(&self.sounds[sound], halves[sound])) else { break };
            halves[longest] += 1;
        }
        for (number, sound) in self.sounds.iter().enumerate() {
            if let Some(open) = sound.open {
                halves[number] = halves[number].max(halves[open as usize]); // с одной переходят на другую: места у них должны совпадать
                halves[open as usize] = halves[number];
            }
        }
        order.sort_by_key(|&sound| self.sounds[sound].place[0]); // по порядку в файле диск читает быстрее
        for number in order {
            let sound = &mut self.sounds[number];
            let [start, first, last, end] = sound.place;
            let mut data: Vec<i16> = Vec::new();
            data.try_reserve_exact((end - start + 2 * SHORT + 8) as usize).map_err(|_| Error::NO_MEMORY)?;
            os::spare(2 * data.capacity())?; // на мелочи тоже должно остаться
            data.resize((end - start) as usize, 0);
            file.seek(self.data.0 + u64::from(start) * 2);
            file.exact(bytes_of_mut(&mut data))?;
            // Дальше места — от начала записи. Петля всегда идёт до её конца.
            let (mut again, mut length) = (first.saturating_sub(start) as usize, last - first);
            sound.rate = sound.own_rate;
            for _ in 0..halves[number] {
                if length & 1 != 0 {
                    data.extend_from_within(again..); // у петли должно быть чётное число отсчётов
                    length *= 2;
                }
                data = halve(&data)?;
                (again, length, sound.rate) = (again / 2, length / 2, sound.rate / 2.0);
            }
            sound.turn = length;
            while length > 0 && length < SHORT {
                data.extend_from_within(again..again + length as usize);
                length *= 2;
            }
            let edge = data.len() as u32;
            for guard in 0..3 {
                data.push(if length > 0 { data[again + guard] } else { 0 });
            }
            data.insert(0, data[0]);
            // Петля начинается сначала на отсчёт позже своего конца: там ещё стоят запасные, и у каждого соседа — настоящее значение.
            (sound.edge, sound.length) = (if length > 0 { edge + 2 } else { edge + 1 }, length);
            sound.power = data.chunks(PART).map(|part| part.iter().map(|&one| f32::from(one) * f32::from(one)).sum::<f32>() / part.len() as f32).collect();
            sound.data = data;
        }
        Ok(())
    }
}
/// Каждый второй отсчёт. Соседи немного подмешиваются: иначе высокие призвуки превратились бы в низкие.
fn halve(data: &[i16]) -> Result<Vec<i16>> {
    let mut half: Vec<i16> = room(data.len() / 2)?;
    for (at, to) in half.iter_mut().enumerate() {
        let one = |at: usize| i32::from(*data.get(at).unwrap_or(&0));
        *to = ((one((at * 2).saturating_sub(1)) + 2 * one(at * 2) + one(at * 2 + 1)) / 4) as i16;
    }
    Ok(half)
}
