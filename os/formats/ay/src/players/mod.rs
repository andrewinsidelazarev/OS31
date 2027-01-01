//! Проигрыватели музыки для AY-3-8910 — трёхголосой микросхемы ZX Spectrum 128.
//!
//! Музыку писали в полутора десятках редакторов, и каждый сохранял песню по-своему, вместе с программой на Z80, которая умела её играть.
//! Здесь эти программы переписаны. Устройство у всех похожее:
//!   ПОРЯДОК говорит, какие УЗОРЫ и в какой очереди играть; в узоре у каждого из трёх голосов своя лента команд;
//!   ОБРАЗЕЦ — как звучит нота: для каждого тика громкость, сдвиг тона, шум. Это не запись звука: у AY есть только гудок, шум и огибающая;
//!   ОРНАМЕНТ — на сколько полутонов отходить от ноты на каждом тике: так из одного голоса делают аккорд.
//! Пятьдесят раз в секунду проигрыватель записывает четырнадцать регистров микросхемы: это один ТИК, а строка узора длится несколько тиков.
pub mod asc;
pub mod fls;
pub mod ftc;
pub mod fxm;
pub mod gtr;
pub mod psc;
pub mod psm;
pub mod pt1;
pub mod pt2;
pub mod pt3;
pub mod sqt;
pub mod st3;
pub mod stc;
pub mod stp;
mod tables;

use crate::{memory::Memory, tracks::Length};
use os::alloc::{boxed::Box, string::String};
use tables::*;

/// Регистры одной микросхемы.
#[derive(Clone, Default)]
pub struct Chip {
    pub regs: [u8; 14],
    /// На этом тике записана форма огибающей: запись начинает её сначала, даже если число прежнее.
    pub shape: bool,
}
pub const NOISE: usize = 6;
pub const MIXER: usize = 7;
pub const VOLUME: usize = 8;
pub const ENVELOPE: usize = 11;
pub const SHAPE: usize = 13;
impl Chip {
    /// Всё молчит: шум и тон выключены.
    pub fn new() -> Chip {
        let mut chip = Chip::default();
        chip.regs[MIXER] = 0x3F;
        chip
    }
    /// В регистрах не все биты настоящие: лишние микросхема не хранит.
    pub fn set(&mut self, register: usize, value: i32) {
        const BITS: [u8; 14] = [0xFF, 15, 0xFF, 15, 0xFF, 15, 31, 63, 31, 31, 31, 0xFF, 0xFF, 15];
        self.regs[register] = value as u8 & BITS[register];
        self.shape |= register == SHAPE;
    }
    /// Период гудка голоса: чем он больше, тем ниже нота.
    pub fn tone(&mut self, voice: usize, period: i32) {
        self.set(voice * 2, period);
        self.set(voice * 2 + 1, period >> 8);
    }
    /// Громкость голоса, 0–15. Бит 16 — громкостью правит огибающая.
    pub fn volume(&mut self, voice: usize, volume: i32) {
        self.set(VOLUME + voice, volume);
    }
    pub fn envelope(&mut self, period: i32) {
        self.set(ENVELOPE, period);
        self.set(ENVELOPE + 1, period >> 8);
    }
    pub fn envelope_period(&self) -> i32 {
        i32::from(u16::from_le_bytes([self.regs[ENVELOPE], self.regs[ENVELOPE + 1]]))
    }
}

pub trait Player {
    /// Сколько микросхем занимает песня.
    fn chips(&self) -> usize {
        1
    }
    /// Один тик: записать регистры микросхем. Ответ `true` — на нём песня дошла до конца и пошла с места повтора.
    fn tick(&mut self, m: &Memory, chips: &mut [Chip]) -> bool;
    /// Какое место порядка играет сейчас: по нему узнаём, на каком тике оно началось.
    fn place(&self) -> i32;
    fn copy(&self) -> Box<dyn Player>;
    /// У песни нет порядка, и по нему её длину не узнать: проигрыватель находит её сам, но дальше тика `limit` не ищет. `None` — порядок
    /// есть.
    fn own_length(&self, _m: &Memory, _limit: u32) -> Option<Option<Length>> {
        None
    }
}

/// Место в порядке.
#[derive(Clone, Copy)]
struct Order {
    place: i32,
    count: i32,
    again: i32,
}
impl Order {
    fn new(count: i32, again: i32) -> Order {
        Order { place: 0, count, again }
    }
    /// Следующее место. Ответ `true` — места кончились, и песня пошла с повтора.
    fn next(&mut self) -> bool {
        self.place += 1;
        let over = self.place >= self.count;
        if over {
            self.place = self.again;
        }
        over
    }
}
/// Темп: новая строка узора — раз в `delay` тиков.
#[derive(Clone, Copy)]
struct Tempo {
    delay: u8,
    left: u8,
}
impl Tempo {
    /// Первый же тик начинает строку.
    fn new(delay: i32) -> Tempo {
        Tempo { delay: delay as u8, left: 1 }
    }
    /// Прошёл тик. Начинается ли новая строка?
    fn row(&mut self) -> bool {
        self.left = self.left.wrapping_sub(1);
        self.left == 0
    }
    /// Отсчитать время до следующей строки.
    fn start(&mut self) {
        self.left = self.delay;
    }
}
/// Общее у большинства редакторов: три голоса, у каждого своя лента команд и свой счётчик, через сколько строк читать следующую.
trait Rows: Clone + 'static {
    fn tempo(&mut self) -> &mut Tempo;
    fn order(&self) -> &Order;
    /// Прошла строка. Пора ли голосу читать команды?
    fn due(&mut self, voice: usize) -> bool;
    /// Лента первого голоса кончилась — значит, узор сыгран.
    fn over(&self, m: &Memory) -> bool;
    /// Взять узор со следующего места. Ответ `true` — песня пошла с повтора.
    fn next(&mut self, m: &Memory) -> bool;
    /// Прочитать команды голоса до ноты или паузы.
    fn commands(&mut self, m: &Memory, chip: &mut Chip, voice: usize);
    /// Один тик голоса: записать его тон и громкость. Ответ — что у него выключить: бит 0 — тон, бит 3 — шум.
    fn sound(&mut self, m: &Memory, chip: &mut Chip, voice: usize) -> i32;
}
impl<T: Rows> Player for T {
    fn tick(&mut self, m: &Memory, chips: &mut [Chip]) -> bool {
        let chip = &mut chips[0];
        let mut again = false;
        if self.tempo().row() {
            for voice in 0..3 {
                if self.due(voice) {
                    again |= voice == 0 && self.over(m) && self.next(m);
                    self.commands(m, chip, voice);
                }
            }
            self.tempo().start();
        }
        let off = (0..3).fold(0, |off, voice| off | m.forgive(|| self.sound(m, chip, voice)) << voice);
        chip.set(MIXER, off);
        again
    }
    fn place(&self) -> i32 {
        self.order().place
    }
    fn copy(&self) -> Box<dyn Player> {
        Box::new(self.clone())
    }
}

/// Что получилось из файла.
pub struct Opened {
    pub player: Box<dyn Player>,
    pub title: String,
    pub author: String,
}
impl Opened {
    fn new(player: impl Player + 'static) -> Opened {
        Opened { player: Box::new(player), title: String::new(), author: String::new() }
    }
}

/// Редактор: его короткое имя (оно же расширение файла), как открыть и по чему его узнать.
pub struct Kind {
    pub id: &'static str,
    pub open: fn(&mut Memory) -> Option<Opened>,
    /// Файл проверяется строго: можно пробовать, не зная имени. Без этого за песню сошёл бы любой мусор.
    pub strict: bool,
}
pub const KINDS: [Kind; 15] = [
    Kind { id: "pt3", open: pt3::open, strict: true },
    Kind { id: "pt2", open: pt2::open, strict: true },
    Kind { id: "pt1", open: pt1::open, strict: true },
    Kind { id: "stc", open: stc::open, strict: true },
    Kind { id: "stp", open: stp::open, strict: true },
    Kind { id: "asc", open: asc::open, strict: true },
    Kind { id: "psc", open: psc::open, strict: true },
    Kind { id: "sqt", open: sqt::open, strict: true },
    Kind { id: "gtr", open: gtr::open, strict: true },
    Kind { id: "fxm", open: fxm::open, strict: true },
    Kind { id: "as0", open: asc::open_old, strict: false },
    Kind { id: "fls", open: fls::open, strict: false },
    Kind { id: "ftc", open: ftc::open, strict: false },
    Kind { id: "psm", open: psm::open, strict: false },
    Kind { id: "st3", open: st3::open, strict: false },
];

/// Столько команд подряд в одной строке узора не бывает: лента испорчена и водит по кругу.
const COMMANDS: usize = 1000;

/// Громкость ноты и громкость образца вместе: обе 0–15, и пятнадцать на пятнадцать — снова пятнадцать.
fn loudness(volume: i32, level: i32, round: i32) -> i32 {
    ((volume * 17 + i32::from(volume > 7)) * level + round) / 256
}
