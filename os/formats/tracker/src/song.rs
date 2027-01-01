//! Песня трекера в памяти. Все форматы (MOD, S3M, XM, IT) разборщики приводят к одному виду, и проигрывателю всё равно, откуда она.
//!
//! УСТРОЙСТВО ПЕСНИ. Музыка записана УЗОРАМИ — таблицами, где столбец — дорожка, а строка — очередной миг. В клетке стоит СОБЫТИЕ:
//! нота, номер инструмента, громкость и эффекты («скользи вверх», «дрожи»). ПОРЯДОК говорит, какой узор за каким играть. ИНСТРУМЕНТ
//! описывает, каким звуком играть ноту и как этот звук затухает, а сам звук — ЗАПИСЬ, обычная запись отсчётов.
use os::{
    Error, Result,
    alloc::{boxed::Box, string::String, vec::Vec},
    codec::{add, room},
};

/// Номера нот больше клавиатуры — не ноты, а приказы: отпустить клавишу, оборвать, приглушить.
pub const KEY_OFF: u8 = 0x81;
pub const KEY_CUT: u8 = 0x82;
pub const KEY_FADE: u8 = 0x83;
/// Клавиш на клавиатуре инструмента.
pub const KEYS: usize = 121;
/// Дорожек в узоре — не больше.
pub const TRACKS: usize = 64;
/// Узоров в порядке — не больше.
pub const ORDERS: usize = 256;
/// В порядке S3M и IT: «здесь ничего, иди дальше» (0xFE) и «конец песни» (0xFF).
pub const ORDER_END: u8 = 0xFF;
/// Частота записи, которую играют нотой «до» четвёртой октавы: у Amiga она европейская, у остальных — американская.
pub const C4_PAL: i32 = 8287;
pub const C4_NTSC: i32 = 8363;

/// Клетка узора. Эффектов два: у XM и IT есть ещё столбец громкости, и в нём тоже бывают эффекты — это второй.
#[derive(Clone, Copy, Default, PartialEq)]
pub struct Event {
    /// Нота, начиная с единицы; 0 — ноты нет; больше `KEY_OFF` — приказ.
    pub note: u8,
    /// Инструмент, начиная с единицы; 0 — прежний.
    pub instrument: u8,
    /// Громкость плюс один; 0 — не сказана.
    pub volume: u8,
    /// Эффекты (`effect.rs`) и их параметры.
    pub effect: [u8; 2],
    pub value: [u8; 2],
}

#[derive(Clone, Copy)]
pub struct Cell {
    pub track: u8,
    pub event: Event,
}
/// Узор. Большинство клеток пустые, поэтому храним только заполненные, строка за строкой.
#[derive(Clone)]
pub struct Pattern {
    /// Где в `cells` кончается каждая строка; самое первое число — 0.
    ends: Vec<u32>,
    cells: Vec<Cell>,
}
impl Pattern {
    pub fn new() -> Pattern {
        Pattern { ends: [0].into(), cells: Vec::new() }
    }
    /// Узор, в котором ничего не написано.
    pub fn silent(rows: usize) -> Result<Pattern> {
        Ok(Pattern { ends: room(rows + 1)?, cells: Vec::new() })
    }
    /// Дописать строку.
    pub fn push(&mut self, row: &[Event]) -> Result {
        for (track, &event) in row.iter().enumerate() {
            if event != Event::default() {
                add(&mut self.cells, Cell { track: track as u8, event })?;
            }
        }
        add(&mut self.ends, self.cells.len() as u32)
    }
    pub fn rows(&self) -> usize {
        self.ends.len() - 1
    }
    /// Заполненные клетки строки, слева направо.
    pub fn row(&self, row: usize) -> &[Cell] {
        match self.ends.get(row..row + 2) {
            Some(&[from, to]) => &self.cells[from as usize..to as usize],
            _ => &[],
        }
    }
}

/// Отсчёты записи: по 8 или по 16 битов. В стерео — левый, правый, левый…
pub enum Data {
    Nothing,
    Eight(Vec<i8>),
    Sixteen(Vec<i16>),
}
/// Запись. Длина и места — в кадрах. За концом лежат ещё `SPARE` кадров: мешатель (`mixer.rs`) заглядывает на кадр вперёд.
pub struct Sample {
    pub data: Data,
    pub stereo: bool,
    pub length: i32,
    /// Повтор: отсюда досюда по кругу, пока звучит нота; `both` — туда и обратно.
    pub looped: bool,
    pub both: bool,
    pub start: i32,
    pub end: i32,
    /// Повтор, пока клавишу не отпустили (IT); дальше — обычный.
    pub held: bool,
    pub held_both: bool,
    pub held_start: i32,
    pub held_end: i32,
}
pub const SPARE: usize = 4;
impl Default for Sample {
    fn default() -> Sample {
        Sample {
            data: Data::Nothing,
            stereo: false,
            length: 0,
            looped: false,
            both: false,
            start: 0,
            end: 0,
            held: false,
            held_both: false,
            held_start: 0,
            held_end: 0,
        }
    }
}
impl Sample {
    pub fn there(&self) -> bool {
        !matches!(self.data, Data::Nothing)
    }
    /// Числа из файла бывают нелепыми: повтор за концом записи или задом наперёд.
    pub fn tidy(&mut self) {
        (self.start, self.end) = (self.start.max(0), self.end.min(self.length));
        if self.start >= self.length || self.start >= self.end {
            (self.start, self.end, self.looped) = (0, 0, false);
        }
        self.both &= self.looped;
        (self.held_start, self.held_end) = (self.held_start.max(0), self.held_end.min(self.length));
        if self.held_start >= self.length || self.held_start >= self.held_end {
            (self.held_start, self.held_end, self.held) = (0, 0, false);
        }
        self.held_both &= self.held;
    }
}

/// Огибающая: как со временем меняется громкость (или место между колонками, или высота) звучащей ноты. Это ломаная линия.
#[derive(Clone)]
pub struct Envelope {
    pub on: bool,
    /// Держаться на точке `hold` (или ходить между `hold` и `hold_end`), пока клавишу не отпустили.
    pub holds: bool,
    pub looped: bool,
    /// Огибающая высоты управляет не высотой, а фильтром.
    pub filter: bool,
    /// Новая нота продолжает с того места, где была прежняя.
    pub carry: bool,
    pub count: usize,
    pub hold: usize,
    pub hold_end: usize,
    pub start: usize,
    pub end: usize,
    /// Точки: когда и сколько.
    pub points: [(i16, i16); 32],
}
impl Default for Envelope {
    fn default() -> Envelope {
        Envelope { on: false, holds: false, looped: false, filter: false, carry: false, count: 0, hold: 0, hold_end: 0, start: 0, end: 0, points: [(0, 0); 32] }
    }
}
impl Envelope {
    pub fn tidy(&mut self) {
        self.on &= (1..=32).contains(&self.count);
        self.looped &= self.start < self.count && self.end < self.count;
        self.holds &= self.hold < self.count && self.hold_end < self.count;
    }
    /// Когда наступает эта точка.
    pub fn at(&self, point: usize) -> i32 {
        i32::from(self.points.get(point).unwrap_or(&(0, 0)).0)
    }
}

/// Что делать с прежней нотой дорожки, когда на ней начинается новая (IT): оборвать, оставить, отпустить, приглушить.
pub const NEW_NOTE_CUT: i32 = 0;
pub const NEW_NOTE_GOES_ON: i32 = 1;
pub const NEW_NOTE_OFF: i32 = 2;
pub const NEW_NOTE_FADE: i32 = 3;
/// Какую ноту считать повторной (IT): ту же клавишу, ту же запись, тот же инструмент.
pub const SAME_NOTE: i32 = 1;
pub const SAME_SAMPLE: i32 = 2;
pub const SAME_INSTRUMENT: i32 = 3;

/// Звук инструмента: запись и всё, что к ней прилагается.
#[derive(Clone, Copy, Default)]
pub struct Voicing {
    pub sample: usize,
    pub volume: i32,
    pub global: i32,
    /// Место между колонками, 0–255; `None` — как у дорожки.
    pub pan: Option<i32>,
    /// Насколько сдвинуть ноту: полутоны и их 128-е доли.
    pub shift: i32,
    pub fine: i32,
    /// Своё дрожание инструмента: форма, глубина, скорость, как долго набирает силу.
    pub wave: i32,
    pub depth: i32,
    pub speed: i32,
    pub sweep: i32,
    /// Случайный разброс громкости и места.
    pub swing_volume: i32,
    pub swing_pan: i32,
    /// Что делать с прежней нотой; какую считать повторной; что делать с повторной.
    pub new_note: i32,
    pub same: i32,
    pub same_does: i32,
    /// Фильтр: срез и острота; старший бит — «задано».
    pub cutoff: i32,
    pub resonance: i32,
}
#[derive(Clone)]
pub struct Instrument {
    pub volume: i32,
    /// Насколько тише за тик становится отпущенная нота.
    pub fade: i32,
    pub loudness: Envelope,
    pub place: Envelope,
    pub pitch: Envelope,
    /// Каким звуком играть клавишу (0xFF — никаким) и на сколько полутонов её сдвинуть.
    pub keys: Box<[(u8, i8); KEYS]>,
    pub voicings: Vec<Voicing>,
}
impl Default for Instrument {
    fn default() -> Instrument {
        Instrument {
            volume: 64,
            fade: 0,
            loudness: Envelope::default(),
            place: Envelope::default(),
            pitch: Envelope::default(),
            keys: Box::new([(0, 0); KEYS]),
            voicings: Vec::new(),
        }
    }
}

#[derive(Clone, Copy, Default)]
pub struct Track {
    pub pan: i32,
    pub volume: i32,
    pub mute: bool,
    pub surround: bool,
}

/// Чей это проигрыватель: каждый читал клетку по-своему.
#[derive(Clone, Copy, PartialEq)]
pub enum Tracker {
    ProTracker,
    FastTracker,
    ScreamTracker,
    ImpulseTracker,
}
/// Чем измеряют высоту: делителем частоты Amiga (он же в пределах трёх октав ProTracker) или ровными долями полутона.
#[derive(Clone, Copy, PartialEq)]
pub enum Pitch {
    Amiga,
    AmigaThreeOctaves,
    Even,
}

/// Приказы MIDI, которыми песни IT крутят фильтр: 16 настраиваемых и 128 готовых.
pub struct Macros {
    pub active: Vec<[u8; 32]>,
    pub fixed: Vec<[u8; 32]>,
}

pub struct Module {
    pub title: String,
    pub format: &'static str,
    pub tracks: Vec<Track>,
    pub orders: Vec<u8>,
    /// С какого места порядка повторять песню.
    pub restart: usize,
    /// Тиков в строке и ударов в минуту.
    pub speed: i32,
    pub tempo: i32,
    pub patterns: Vec<Pattern>,
    pub instruments: Vec<Instrument>,
    pub samples: Vec<Sample>,
    pub tracker: Tracker,
    pub pitch: Pitch,
    /// Повадки проигрывателя (`quirk::…`) и как он понимает переходы (`flow::…`).
    pub quirks: u32,
    pub flow: u32,
    pub c4: i32,
    /// Общая громкость песни и предел, до которого её считают.
    pub volume: i32,
    pub volume_top: i32,
    /// Громкость смешивания: у S3M и IT она записана в песне.
    pub mix: i32,
    pub mix_usual: i32,
    pub macros: Option<Macros>,
}
impl Module {
    pub fn new(format: &'static str, tracker: Tracker) -> Module {
        let track = |i: usize| Track { pan: if i.div_ceil(2) % 2 == 1 { 0xFF } else { 0 }, volume: 64, mute: false, surround: false };
        Module {
            title: String::new(),
            format,
            tracks: (0..TRACKS).map(track).collect(),
            orders: Vec::new(),
            restart: 0,
            speed: 6,
            tempo: 125,
            patterns: Vec::new(),
            instruments: Vec::new(),
            samples: Vec::new(),
            tracker,
            pitch: Pitch::Amiga,
            quirks: 0,
            flow: 0,
            c4: C4_NTSC,
            volume: 64,
            volume_top: 64,
            mix: 0,
            mix_usual: 0,
            macros: None,
        }
    }
    pub fn has(&self, quirk: u32) -> bool {
        self.quirks & quirk != 0
    }
    pub fn flows(&self, how: u32) -> bool {
        self.flow & how != 0
    }
    /// Узор этого места порядка, если место настоящее.
    pub fn pattern(&self, order: usize) -> Option<&Pattern> {
        self.patterns.get(usize::from(*self.orders.get(order)?))
    }
    /// Последняя проверка после разбора: проигрыватель верит, что числа в песне разумны.
    pub fn check(&mut self) -> Result {
        self.orders.truncate(ORDERS);
        if self.tracks.len() > TRACKS || self.patterns.is_empty() || !(0..self.orders.len()).any(|order| self.pattern(order).is_some()) {
            return Err(Error::BAD_VALUE);
        }
        if self.restart >= self.orders.len() {
            self.restart = 0;
        }
        if !(1..=255).contains(&self.speed) {
            self.speed = 6;
        }
        self.tempo = self.tempo.clamp(crate::player::TEMPO_LEAST, 1000);
        let own = self.has(quirk::INSTRUMENT_VOLUME);
        for instrument in &mut self.instruments {
            if !own {
                instrument.volume = 64;
                instrument.voicings.iter_mut().for_each(|voicing| voicing.global = 64);
            }
            for envelope in [&mut instrument.loudness, &mut instrument.place, &mut instrument.pitch] {
                envelope.tidy();
            }
            let loudness = &mut instrument.loudness;
            if loudness.on {
                loudness.points[..loudness.count].iter_mut().for_each(|point| point.1 = point.1.clamp(0, 64));
            }
        }
        self.samples.iter_mut().for_each(Sample::tidy);
        Ok(())
    }
}

/// Повадки проигрывателей. Песни писали на слух, под конкретную программу со всеми её ошибками, — их и повторяем.
pub mod quirk {
    /// Дойдя до конца огибающей громкости, нота начинает затухать.
    pub const ENVELOPE_FADE: u32 = 1 << 1;
    pub const PROTRACKER: u32 = 1 << 2;
    /// Ошибки Scream Tracker 3.
    pub const SCREAM_BUGS: u32 = 1 << 4;
    /// Параметр эффекта с цифрой F — «чуть-чуть, один раз за строку».
    pub const FINE: u32 = 1 << 5;
    /// Громкость скользит на каждом тике, а не на всех, кроме первого.
    pub const SLIDE_ALWAYS: u32 = 1 << 6;
    /// Когда сказано и «громче», и «тише» — верим «тише».
    pub const DOWN_WINS: u32 = 1 << 9;
    /// Скольжение и скольжение к ноте помнят общий параметр.
    pub const ONE_SLIDE_MEMORY: u32 = 1 << 10;
    /// В столбце громкости IT точного скольжения нет.
    pub const NO_FINE_IN_VOLUME: u32 = 1 << 11;
    /// У инструмента есть своя общая громкость.
    pub const INSTRUMENT_VOLUME: u32 = 1 << 14;
    /// Прежние ноты дорожки доигрывают рядом с новой.
    pub const MANY_VOICES: u32 = 1 << 15;
    pub const FILTER: u32 = 1 << 16;
    /// Скольжение к ноте без ноты и без начатого скольжения — не эффект.
    pub const STRAY_PORTA: u32 = 1 << 17;
    /// Отпущенная клавиша не обрывает затухание.
    pub const KEYOFF_FADES: u32 = 1 << 18;
    pub const VIBRATO_HALF: u32 = 1 << 19;
    pub const VIBRATO_ALWAYS: u32 = 1 << 20;
    pub const VIBRATO_UPSIDE: u32 = 1 << 21;
    /// Скольжение к ноте начинает огибающие заново.
    pub const PORTA_RESETS: u32 = 1 << 22;
    pub const OLD_EFFECTS: u32 = 1 << 23;
    /// Повтор ноты начинается, когда счётчик дошёл до нуля или ниже.
    pub const RETRIG_LATE: u32 = 1 << 24;
    /// Ошибки Fasttracker 2.
    pub const FAST_BUGS: u32 = 1 << 26;
    /// Узоры 0xFE и 0xFF — не узоры, а отметки.
    pub const MARKS: u32 = 1 << 27;
    pub const ARPEGGIO_MEMORY: u32 = 1 << 29;
    /// Кончилась запись — дорожка свободна.
    pub const END_FREES: u32 = 1 << 30;

    pub const SCREAM: u32 = DOWN_WINS | FINE | RETRIG_LATE | MARKS | END_FREES;
    pub const IMPULSE: u32 =
        FINE | VIBRATO_ALWAYS | ENVELOPE_FADE | NO_FINE_IN_VOLUME | KEYOFF_FADES | MANY_VOICES | FILTER | END_FREES | STRAY_PORTA | RETRIG_LATE | MARKS;
}
/// Как проигрыватель понимает повтор строк и переходы, когда их в одной строке несколько.
pub mod flow {
    /// Место повтора и счётчик — одни на все дорожки.
    pub const ONE_TARGET: u32 = 1 << 0;
    pub const ONE_COUNT: u32 = 1 << 1;
    /// Кончившийся повтор переносит своё начало дальше.
    pub const END_ADVANCES: u32 = 1 << 2;
    /// Новый узор забывает повтор.
    pub const PATTERN_RESETS: u32 = 1 << 4;
    /// Повтор не даёт сработать переходу правее в той же строке…
    pub const LOOP_STOPS_BREAK: u32 = 1 << 9;
    pub const LOOP_STOPS_JUMP: u32 = 1 << 10;
    /// …и отменяет тот, что левее.
    pub const LOOP_UNDOES_BREAK: u32 = 1 << 11;
    pub const LOOP_UNDOES_JUMP: u32 = 1 << 12;
    /// Переход не сбрасывает строку, на которую велено прийти.
    pub const JUMP_KEEPS_ROW: u32 = 1 << 30;

    pub const SCREAM: u32 =
        ONE_TARGET | ONE_COUNT | PATTERN_RESETS | END_ADVANCES | LOOP_STOPS_BREAK | LOOP_STOPS_JUMP | LOOP_UNDOES_BREAK | LOOP_UNDOES_JUMP | JUMP_KEEPS_ROW;
    pub const IMPULSE: u32 = LOOP_UNDOES_BREAK | LOOP_UNDOES_JUMP | JUMP_KEEPS_ROW | LOOP_STOPS_BREAK | END_ADVANCES;
}
