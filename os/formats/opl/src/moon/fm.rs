//! Песня MFM: восемнадцать голосов FM и шесть волновых дорожек. Голоса FM можно связывать по два — тогда звук делают не два оператора, а четыре;
//! таких пар бывает до шести, и дорожек от этого становится меньше. Инструменты FM лежат в самой песне: это числа для регистров.
use super::{
    Bend, Kit, Line, Player, Reader, Song, TRACKS, Tape,
    waves::{Sounds, Waves},
};
use os::alloc::vec::Vec;

/// Где что лежит в настройках песни.
const PAIRED: usize = 0x10A; // инструменты на четыре оператора, по 22 байта; перед ними — на два, по 11
const SIDES: usize = 0x212;
const SPEED: usize = 0x22A;
pub const TIMER: usize = 0x22B;
const DRUMS: usize = 0x22C;
const DETUNE: usize = 0x22D;
const PAIRS: usize = 0x245;
const SHAKE: usize = 0x246;
const BEGIN: usize = 0x276;
const VOICES: usize = 18;
const WAVES: Sounds = Sounds { sides: SIDES + VOICES, detune: DETUNE + VOICES, shake: SHAKE, begin: BEGIN + VOICES, numbers: 0x28E, volumes: 0x2AE, count: 32 };

/// Высоты двенадцати нот. Октава — в битах с десятого, над ними — клавиша.
const NOTES: [u16; 12] = [345, 365, 387, 410, 434, 460, 488, 517, 547, 580, 615, 651];
const OCTAVE: u16 = 0x400;
const KEY: u16 = 0x2000;
/// Высота в октаве — от нуля до 1023, и точнее всего она во второй половине.
const HALF: u16 = 0x200;

struct Voice {
    /// Половина микросхемы и голос в ней.
    half: u8,
    number: u8,
    paired: bool,
    note: u8,
    detune: i8,
    /// Высота новой ноты и та, что звучит.
    pitch: u16,
    now: u16,
    bend: Bend,
}
impl Voice {
    fn pitch(&self) -> u16 {
        let octave = u16::from(self.note / 12).min(7) * OCTAVE;
        (octave + NOTES[usize::from(self.note % 12)]).wrapping_add_signed(self.detune.into())
    }
    /// Рассказать микросхеме высоту и клавишу.
    fn tell(&self, tape: &mut Tape) {
        let [low, high] = self.now.to_le_bytes();
        tape.set(self.half, 0xA0 + self.number, low);
        tape.set(self.half, 0xB0 + self.number, high);
    }
    /// Место операторов голоса в группе регистров.
    fn place(&self) -> u8 {
        self.number / 3 * 8 + self.number % 3
    }
    /// Перед скольжением вниз и дрожью: ту же высоту записать октавой ниже, чтобы было куда опускаться.
    fn lower(&mut self) {
        if self.now & HALF == 0 {
            let octave = (self.now & 0xFC00).wrapping_sub(OCTAVE);
            self.now = octave | (self.now & 0x3FF) * 2;
        }
    }
    fn bend(&mut self, song: &Song, tape: &mut Tape) {
        let Some(step) = self.bend.next(song, false) else { return };
        let mut pitch = self.now.wrapping_add_signed(step);
        // Число ноты вышло за край — переходим в соседнюю октаву так, чтобы высота осталась той же.
        if step >= 0 {
            pitch |= self.now & HALF;
        } else if pitch & HALF == 0 {
            pitch = pitch.wrapping_sub(HALF);
        }
        self.now = pitch;
        self.tell(tape);
    }
    /// Инструмент — это числа для регистров обоих операторов по порядку, а последнее — связь операторов. `number` — с единицы.
    fn instrument(&mut self, song: &Song, tape: &mut Tape, number: u8) {
        const OPERATORS: [u8; 10] = [0x20, 0x23, 0x40, 0x43, 0x60, 0x63, 0x80, 0x83, 0xE0, 0xE3];
        self.bend = Bend::None;
        let number = usize::from(number.max(1)) - 1;
        let mut at = if self.paired { PAIRED + 22 * number.min(11) } else { 2 + 11 * number.min(23) };
        let mut byte = || {
            at += 1;
            song.setting(at - 1)
        };
        for place in if self.paired { &[0, 8][..] } else { &[0] } {
            OPERATORS.iter().for_each(|group| tape.set(self.half, group + place + self.place(), byte()));
        }
        // Сторона остаётся прежней — точнее, меняется на другую, если голос был слышен только с одной: так делал проигрыватель Moonsoft.
        let link = 0xC0 + self.number;
        let sides = Some(tape.get(self.half, link) & 0x30 ^ 0x30).filter(|sides| *sides != 0).unwrap_or(0x30);
        tape.set(self.half, link, byte() | sides);
        if self.paired {
            tape.set(self.half, link + 3, byte() | sides);
        }
    }
    fn side(&mut self, tape: &mut Tape, side: u8) {
        self.bend = Bend::None;
        for voice in if self.paired { &[0, 3][..] } else { &[0] } {
            let link = 0xC0 + self.number + voice;
            tape.set(self.half, link, (tape.get(self.half, link) & 15).wrapping_add(side << 4));
        }
    }
    /// Что в строке сказано этой дорожке.
    fn play(&mut self, song: &Song, tape: &mut Tape, number: u8) {
        match number {
            1..=96 => {
                self.now = self.pitch;
                tape.set(self.half, 0xB0 + self.number, (self.now >> 8) as u8); // клавишу отпустить, чтобы нажать заново
                self.now |= KEY;
                self.tell(tape);
            }
            97 => {
                self.bend = Bend::None;
                let register = 0xB0 + self.number;
                tape.set(self.half, register, tape.get(self.half, register) & !0x20);
            }
            98..=121 => self.instrument(song, tape, number - 97),
            // Громкость — затухание второго оператора, яркость — первого. У связанных голосов их не меняют.
            122..=185 if !self.paired => {
                let register = 0x43 + self.place();
                tape.set(self.half, register, tape.get(self.half, register) & 0xC0 | (number - 122));
            }
            186..=188 => self.side(tape, number - 185),
            189..=207 => {
                // Нота перетекает в другую: клавишу не отпускают.
                self.bend = Bend::None;
                self.note = self.note.wrapping_add(number).wrapping_sub(198);
                self.now = self.pitch() | KEY;
                self.tell(tape);
            }
            208..=226 => {
                let step = (i16::from(number) - 217) * 2;
                self.bend = Bend::Slide(step);
                if step < 0 {
                    self.lower();
                }
            }
            227..=239 if !self.paired => {
                let register = 0x40 + self.place();
                tape.set(self.half, register, tape.get(self.half, register).wrapping_add(number).wrapping_sub(233));
            }
            240..=246 => self.detune = (i16::from(number) - 243) as i8 * 2,
            247..=249 => {
                let first = SHAKE + 16 * usize::from(number - 247);
                self.bend = Bend::Wave(first, first);
                self.lower();
            }
            _ => {}
        }
    }
}

pub struct Tune<'a> {
    song: &'a Song<'a>,
    /// Сначала связанные голоса, потом простые: в таком порядке идут дорожки в строке.
    voices: Vec<Voice>,
    pairs: usize,
    waves: Waves<'a>,
    line: Line,
    speed: u8,
    passed: u8,
    shift: u8,
}
impl<'a> Tune<'a> {
    /// `None` — такого числа связанных голосов у микросхемы нет.
    pub fn new(song: &'a Song<'a>, kit: &'a Kit) -> Option<Tune<'a>> {
        let pairs = usize::from(song.setting(PAIRS));
        let voice = |half, number, paired| Voice { half, number, paired, note: 0, detune: 0, pitch: 0, now: 0, bend: Bend::None };
        let paired = (0..6).map(|i| voice(i / 3, i % 3, true)).take(pairs);
        // Простые голоса — в порядке, который выбрали в Moonsoft: последними стоят те, что первыми отдают связанным.
        let single = [1, 0].into_iter().flat_map(|half| [8, 7, 6].map(|number| (half, number)));
        let shared = [1, 0].into_iter().flat_map(|half| [5, 2, 4, 1, 3, 0].map(|number| (half, number)));
        let single = single.chain(shared).map(|(half, number)| voice(half, number, false)).take(VOICES - 2 * pairs.min(6));
        let speed = song.setting(SPEED).max(1);
        (pairs <= 6).then(|| Tune {
            song,
            voices: paired.chain(single).collect(),
            pairs,
            waves: Waves::new(song, kit, WAVES, 6),
            line: [0; TRACKS + 1],
            speed,
            passed: speed.saturating_sub(2),
            shift: 0,
        })
    }
}
impl Player for Tune<'_> {
    fn start(&mut self, tape: &mut Tape) {
        tape.set(1, 5, 3); // новые возможности OPL3 и OPL4
        tape.set(0, 8, 0x40);
        tape.set(1, 4, (1 << self.pairs) - 1); // какие голоса связаны
        tape.set(2, 2, 0x10); // заголовки набора — в начале ОЗУ
        for (i, voice) in self.voices.iter_mut().enumerate() {
            voice.detune = self.song.setting(DETUNE + i) as i8;
            voice.instrument(self.song, tape, self.song.setting(BEGIN + i));
            voice.side(tape, self.song.setting(SIDES + i));
        }
        self.waves.start(tape);
        tape.set(0, 0xBD, self.song.setting(DRUMS));
    }
    /// Строку проигрыватель читает за тик до того, как она зазвучит.
    fn tick(&mut self, reader: &mut Reader, tape: &mut Tape) -> bool {
        self.voices.iter_mut().for_each(|voice| voice.bend(self.song, tape));
        self.waves.bend(tape);
        self.passed += 1;
        let left = self.speed.saturating_sub(self.passed);
        if left == 1 || self.passed == 1 && self.speed < 2 {
            let Some(line) = reader.line() else {
                for voice in &mut self.voices {
                    voice.now = 0;
                    voice.tell(tape);
                }
                self.waves.stop(tape);
                return false;
            };
            self.line = line;
            for (voice, &number) in self.voices.iter_mut().zip(&line).filter(|(_, number)| matches!(number, 1..=96)) {
                voice.bend = Bend::None;
                voice.note = (number - 1).wrapping_add(self.shift);
                voice.pitch = voice.pitch();
            }
            self.waves.prepare(&line[VOICES..], 0..6, self.shift);
        }
        if left == 0 {
            self.passed = 0;
            let line = self.line;
            self.waves.strike(tape, &line[VOICES..]);
            for (voice, &number) in self.voices.iter_mut().zip(&line) {
                voice.play(self.song, tape, number);
            }
            self.waves.play(tape, &line[VOICES..]);
            reader.command(line[TRACKS], &mut self.speed, &mut self.shift);
        }
        true
    }
}
