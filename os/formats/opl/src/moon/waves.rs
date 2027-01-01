//! Волновые дорожки: у MWM их двадцать четыре, у MFM — шесть. Каждая играет записанные звуки из ПЗУ или из набора песни.
//!
//! Как инструмент становится звуком. Инструмент поделён на части по высоте: у рояля низкие и высокие ноты записаны отдельно. Часть говорит,
//! какой звук играть и какой ноте он соответствует, а таблица из двенадцати чисел — какая высота у каждой ноты октавы. Всё это лежит в
//! `instruments.bin`. Места в нём — от начала файла:
//!   с нуля — 176 мест инструментов и 51 ударный по пять байтов: звук, высота, место добавок;
//!   инструмент — сдвигать ли его ноты вместе со всеми, место добавок и части: граница, звук, его девятый бит и нота, место таблицы высот;
//!   добавки — число для регистра дрожи и пары «регистр, число» до 255: чем инструмент отличается от заголовка звука;
//!   таблица высот — двенадцать чисел.
use super::{Bend, HEADER, Kit, Line, Player, Reader, Song, TRACKS, Tape};
use crate::score::half;
use os::alloc::{vec, vec::Vec};

static INSTRUMENTS: &[u8] = include_bytes!("instruments.bin");
const DRUMS: usize = 2 * 176;
/// Этот инструмент — ударные: у каждой ноты свой звук.
const DRUM_KIT: u8 = 175;
/// С этого номера — инструменты набора.
const OWN: u8 = 176;
/// Бит высоты, который микросхема понимает по-своему: туда попадает перенос при сложении.
const CARRY: u16 = 0x800;

/// Высоты нижней октавы у звуков набора: их записывали с тремя частотами.
const SCALES: [[u16; 12]; 3] = [
    [0xB422, 0xB4DA, 0xB5A2, 0xB66E, 0xB752, 0xC01C, 0xC098, 0xC11C, 0xC1A6, 0xC238, 0xC2D2, 0xC37E],
    [0xC000, 0xC07A, 0xC0FA, 0xC184, 0xC214, 0xC2AE, 0xC350, 0xC3FC, 0xC4B2, 0xC574, 0xC642, 0xC71A],
    [0xB36E, 0xB41C, 0xB4D4, 0xB598, 0xB666, 0xB742, 0xC014, 0xC090, 0xC112, 0xC19C, 0xC22E, 0xC2CA],
];

/// Где в настройках песни лежит то, что касается волн.
pub struct Sounds {
    pub sides: usize,
    pub detune: usize,
    /// Прибавки дрожи: три таблицы по шестнадцать.
    pub shake: usize,
    /// С каким инструментом дорожка начинает.
    pub begin: usize,
    /// Список инструментов песни и их громкости.
    pub numbers: usize,
    pub volumes: usize,
    pub count: usize,
}
impl Sounds {
    pub const MWM: Sounds = Sounds { sides: 2, detune: 28, shake: 52, begin: 100, numbers: 124, volumes: 172, count: 48 };
    /// Есть ли среди инструментов песни сделанные из набора.
    pub fn own(&self, song: &Song) -> bool {
        song.settings[self.numbers..][..self.count].iter().any(|&number| number >= OWN)
    }
}

/// По какой таблице у ноты считают высоту.
#[derive(Clone, Copy, Default)]
enum Scale {
    /// Ноты ещё не было.
    #[default]
    None,
    /// Место таблицы в `INSTRUMENTS`.
    Rom(usize),
    Own(usize),
}
impl Scale {
    fn pitch(self, note: u8) -> u16 {
        let (octave, place) = (u16::from(note / 12), usize::from(note % 12));
        match self {
            Scale::None => 0xB000u16.wrapping_add(octave << 12),
            Scale::Rom(table) => (half(INSTRUMENTS, table + 2 * place) as u16 * 2).wrapping_add(0xB000).wrapping_add(octave << 12),
            Scale::Own(kind) => SCALES[kind][place].wrapping_add(octave << 12),
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Voice {
    instrument: u8,
    /// Громкость, какой она уходит в регистр.
    level: u8,
    side: u8,
    detune: i8,
    note: u8,
    scale: Scale,
    /// Звук новой ноты: младшие восемь бит номера и девятый.
    sound: u8,
    high: u8,
    /// Добавки инструмента: место в `INSTRUMENTS`; ноль — их нет.
    extra: usize,
    /// Высота новой ноты и та, что звучит: она может скользить.
    pitch: u16,
    now: u16,
    bend: Bend,
}

/// Волновые дорожки песни.
pub struct Waves<'a> {
    song: &'a Song<'a>,
    kit: &'a Kit,
    places: Sounds,
    voices: Vec<Voice>,
    /// Песня MFM: у её проигрывателя мелкие отличия.
    mfm: bool,
}
impl<'a> Waves<'a> {
    pub fn new(song: &'a Song<'a>, kit: &'a Kit, places: Sounds, voices: usize) -> Waves<'a> {
        Waves { song, kit, places, voices: vec![Voice::default(); voices], mfm: voices != TRACKS }
    }
    /// Голос микросхемы, который играет эту дорожку: первой достаётся последний.
    fn chip(&self, track: usize) -> u8 {
        (self.voices.len() - 1 - track) as u8
    }
    pub fn start(&mut self, tape: &mut Tape) {
        for track in 0..self.voices.len() {
            self.voices[track].detune = self.song.setting(self.places.detune + track).wrapping_mul(2) as i8;
            let number = self.song.setting(self.places.begin + track);
            self.instrument(track, number);
            let volume = self.song.setting(self.places.volumes + usize::from(number) - usize::from(number != 0));
            self.voices[track].level = volume; // нижний его бит так и останется: с ним громкость меняется сразу, а не плавно
            self.volume(tape, track, volume);
            self.side(tape, track, self.song.setting(self.places.sides + track));
        }
    }
    /// Сместить высоту тех нот, что скользят.
    pub fn bend(&mut self, tape: &mut Tape) {
        for track in 0..self.voices.len() {
            let (chip, voice) = (self.chip(track), &mut self.voices[track]);
            let Some(step) = voice.bend.next(self.song, true) else { continue };
            let mut pitch = voice.now.wrapping_add_signed(step);
            if pitch & CARRY != 0 {
                pitch = if step >= 0 { pitch.wrapping_add(CARRY) } else { pitch & !CARRY };
            }
            voice.now = pitch;
            let [low, high] = pitch.to_le_bytes();
            tape.set(2, 0x20 + chip, low | voice.high);
            tape.set(2, 0x38 + chip, high);
        }
    }
    /// Приготовить новые ноты: звук и высоту. `line` — дорожки с этой строки, `shift` — сдвиг всех нот песни.
    pub fn prepare(&mut self, line: &[u8], tracks: core::ops::Range<usize>, shift: u8) {
        for track in tracks {
            if let 1..=96 = line[track] {
                self.choose(track, line[track] - 1, shift);
            }
        }
    }
    fn choose(&mut self, track: usize, note: u8, shift: u8) {
        let voice = &mut self.voices[track];
        if self.mfm {
            voice.bend = Bend::None;
        }
        let pitch = if voice.instrument >= OWN {
            // Инструмент набора. Части — по три байта: граница, звук и какой ноте он соответствует. Такого инструмента в наборе нет — берём
            // звук, которого в нём тоже нет: он молчит.
            let own = self.kit.instruments.chunks_exact(25).nth((voice.instrument - OWN).into());
            let silent = self.kit.kinds.iter().position(|kind| kind & 1 == 0).unwrap_or(0) as u8;
            let byte = |at: usize| own.map_or([0, 0xFF, silent][at.min(2)], |own| own[at]);
            let note = if byte(0) & 1 != 0 { note.wrapping_add(shift) } else { note };
            let part = (0..7).take_while(|part| own.is_some() && note >= byte(1 + 3 * part)).count();
            let bound = if part == 0 { 0 } else { byte(3 * part - 2) };
            let sound = byte(2 + 3 * part);
            (voice.sound, voice.high, voice.extra) = (sound.wrapping_add(0x80), 1, 0);
            voice.note = byte(3 + 3 * part).wrapping_add(note).wrapping_sub(bound);
            let kind = self.kit.kinds.get(usize::from(sound)).copied().unwrap_or(0);
            voice.scale = Scale::Own(usize::from(kind >> 1 & 3).min(2));
            voice.scale.pitch(voice.note)
        } else if voice.instrument == DRUM_KIT && note >= 36 {
            let at = DRUMS + 5 * usize::from(note - 36).min(50);
            (voice.sound, voice.high, voice.extra) = (INSTRUMENTS[at], 0, half(INSTRUMENTS, at + 3));
            half(INSTRUMENTS, at + 1) as u16
        } else {
            let at = half(INSTRUMENTS, 2 * usize::from(voice.instrument));
            let note = if INSTRUMENTS[at] & 1 != 0 { note.wrapping_add(shift) } else { note };
            voice.extra = half(INSTRUMENTS, at + 1);
            let (mut part, mut bound) = (at + 3, 0);
            while note >= INSTRUMENTS[part] && INSTRUMENTS[part] < 96 {
                (bound, part) = (INSTRUMENTS[part], part + 5);
            }
            (voice.sound, voice.high) = (INSTRUMENTS[part + 1], INSTRUMENTS[part + 2] & 1);
            voice.note = (INSTRUMENTS[part + 2] >> 1).wrapping_add(note).wrapping_sub(bound);
            voice.scale = Scale::Rom(half(INSTRUMENTS, part + 3));
            voice.scale.pitch(voice.note)
        };
        // Бит переноса ставим сами, чтобы сложение дошло через него до октавы.
        let carry = if voice.detune < 0 { 0 } else { CARRY };
        voice.pitch = pitch.wrapping_add_signed(2 * i16::from(voice.detune)).wrapping_add(carry) & !CARRY;
    }
    /// Новые ноты: старую отпустить, назвать микросхеме звук и высоту. Клавиши нажмёт [`Waves::play`] — когда заголовки прочитаны.
    pub fn strike(&mut self, tape: &mut Tape, line: &[u8]) {
        for track in 0..self.voices.len() {
            let (chip, voice) = (self.chip(track), &mut self.voices[track]);
            let 1..=96 = line[track] else { continue };
            tape.set(2, 0x68 + chip, 0);
            if self.mfm {
                tape.set(2, 0x50 + chip, 0xFF);
            } else {
                voice.bend = Bend::None;
            }
            voice.now = voice.pitch;
            let [low, high] = voice.pitch.to_le_bytes();
            tape.set(2, 0x20 + chip, low | voice.high);
            tape.set(2, 0x08 + chip, voice.sound);
            tape.set(2, 0x38 + chip, high);
        }
    }
    /// Всё, что в строке сказано дорожкам.
    pub fn play(&mut self, tape: &mut Tape, line: &[u8]) {
        tape.wait(HEADER);
        for track in 0..self.voices.len() {
            let (number, chip) = (line[track], self.chip(track));
            let voice = &mut self.voices[track];
            match number {
                1..=96 => {
                    if let Some((&first, rest)) = INSTRUMENTS.get(voice.extra..).filter(|_| voice.extra != 0).and_then(|extra| extra.split_first()) {
                        tape.set(2, 0x80 + chip, first);
                        rest.chunks_exact(2).take_while(|pair| pair[0] != 0xFF).for_each(|pair| tape.set(2, pair[0] + chip, pair[1]));
                    }
                    tape.set(2, 0x50 + chip, voice.level | 1);
                    tape.set(2, 0x68 + chip, 0x80 | voice.side);
                }
                97 => self.release(tape, track),
                98..=145 => self.instrument(track, number - 97),
                146..=177 => self.volume(tape, track, (177 - number) * 2),
                178..=192 => self.side(tape, track, number.wrapping_sub(185)),
                193..=211 => {
                    // Нота перетекает в другую: клавишу не отпускают.
                    voice.bend = Bend::None;
                    voice.note = voice.note.wrapping_add(number).wrapping_sub(202);
                    voice.now = voice.scale.pitch(voice.note).wrapping_add_signed(2 * i16::from(voice.detune));
                    let [low, high] = voice.now.to_le_bytes();
                    tape.set(2, 0x20 + chip, low | voice.high);
                    tape.set(2, 0x38 + chip, high);
                }
                212..=230 => voice.bend = Bend::Slide((i16::from(number) - 221) * 4),
                231..=237 => voice.detune = (number as i8).wrapping_sub(234u8 as i8) * 4,
                238..=240 => {
                    let first = self.places.shake + 16 * usize::from(number - 238);
                    voice.bend = Bend::Wave(first, first);
                }
                241 | 242 => self.damp(tape, track),
                _ => {}
            }
        }
    }
    pub fn stop(&mut self, tape: &mut Tape) {
        for track in 0..self.voices.len() {
            self.release(tape, track);
            self.damp(tape, track);
        }
    }
    fn instrument(&mut self, track: usize, number: u8) {
        let place = usize::from(number) - usize::from(number != 0);
        let voice = &mut self.voices[track];
        voice.bend = Bend::None;
        voice.instrument = self.song.setting(self.places.numbers + place);
        voice.level = self.song.setting(self.places.volumes + place).wrapping_mul(4) | voice.level & 1;
    }
    fn volume(&mut self, tape: &mut Tape, track: usize, value: u8) {
        let (chip, voice) = (self.chip(track), &mut self.voices[track]);
        if self.mfm {
            voice.bend = Bend::None;
        }
        voice.level = value.wrapping_mul(4) | voice.level & 1;
        tape.set(2, 0x50 + chip, voice.level);
    }
    fn side(&mut self, tape: &mut Tape, track: usize, side: u8) {
        self.voices[track].side = side & 15;
        self.key(tape, track, |keys| keys & 0xF0 | side & 15);
    }
    fn release(&mut self, tape: &mut Tape, track: usize) {
        self.key(tape, track, |keys| keys & 0x7F);
    }
    /// Заглушить: нота стихает быстро, как струна под рукой.
    fn damp(&mut self, tape: &mut Tape, track: usize) {
        self.key(tape, track, |keys| keys | 0x40);
    }
    /// Сменить что-то в регистре клавиши. Скольжение на этом кончается.
    fn key(&mut self, tape: &mut Tape, track: usize, change: impl Fn(u8) -> u8) {
        self.voices[track].bend = Bend::None;
        let register = 0x68 + self.chip(track);
        tape.set(2, register, change(tape.get(2, register)));
    }
}

/// Песня MWM: только волны.
pub struct Tune<'a> {
    waves: Waves<'a>,
    line: Line,
    speed: u8,
    /// Сколько тиков прошло с последней строки.
    passed: u8,
    shift: u8,
}
impl<'a> Tune<'a> {
    pub fn new(song: &'a Song<'a>, kit: &'a Kit) -> Tune<'a> {
        let speed = song.setting(26).max(1);
        Tune { waves: Waves::new(song, kit, Sounds::MWM, TRACKS), line: [0; TRACKS + 1], speed, passed: speed.saturating_sub(3), shift: 0 }
    }
}
impl Player for Tune<'_> {
    fn start(&mut self, tape: &mut Tape) {
        tape.set(1, 5, 3); // новые возможности OPL3 и OPL4
        tape.set(2, 2, 0x10); // заголовки набора — в начале ОЗУ
        self.waves.start(tape);
    }
    /// Работу над строкой проигрыватель делит на три тика, чтобы успевал процессор MSX: за два тика до неё читает строку и готовит первые
    /// восемь дорожек, за один — следующие восемь, а вовремя — последние, и тогда же всё звучит.
    fn tick(&mut self, reader: &mut Reader, tape: &mut Tape) -> bool {
        self.waves.bend(tape);
        self.passed += 1;
        // Песня быстрее трёх тиков на строку делает то же самое разом.
        let left = self.speed.saturating_sub(self.passed);
        if left == 2 || self.passed == 1 && self.speed < 3 {
            let Some(line) = reader.line() else {
                self.waves.stop(tape);
                return false;
            };
            self.line = line;
            self.waves.prepare(&self.line, 0..8, self.shift);
        }
        if left == 1 || self.passed == 1 && self.speed < 2 {
            self.waves.quiet(&self.line);
            self.waves.prepare(&self.line, 8..16, self.shift);
        }
        if left == 0 {
            self.passed = 0;
            self.waves.prepare(&self.line, 16..TRACKS, self.shift);
            self.waves.strike(tape, &self.line);
            self.waves.play(tape, &self.line);
            reader.command(self.line[TRACKS], &mut self.speed, &mut self.shift);
        }
        true
    }
}
impl Waves<'_> {
    /// Перед новой нотой старая перестаёт скользить.
    fn quiet(&mut self, line: &[u8]) {
        for (voice, _) in self.voices.iter_mut().zip(line).filter(|(_, number)| matches!(number, 1..=96)) {
            voice.bend = Bend::None;
        }
    }
}
