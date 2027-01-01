//! AY: музыка, вырезанная из игр для ZX Spectrum и Amstrad CPC вместе с её проигрывателем.
//!
//! В файле — куски памяти, адрес программы, которая готовит песню, и адрес программы, которую надо звать пятьдесят раз в секунду.
//! Поэтому мы собираем маленький компьютер: память, процессор (`z80`) и порты, за которыми стоит микросхема. Всё, что программа
//! пишет в порты, и есть музыка. Песен в файле часто несколько: все, что были в игре.
//!
//! Числа в заголовке записаны старшим байтом вперёд, а вместо адресов — расстояния от того места, где они сами записаны.
use super::{Beeper, Chips, HOUR, Later, Length, Put, SPECTRUM, Score, Step, Track, editor};
use crate::{
    memory::Memory,
    players::fxm,
    tags,
    z80::{Cpu, Ports},
};
use os::alloc::{boxed::Box, rc::Rc, string::String, vec, vec::Vec};

/// Прерываний в секунду.
const RATE: u32 = 50;
/// Тиков в песне, о длине которой ничего не сказано: три минуты, и последнюю секунду она стихает.
const USUAL: u32 = 180 * RATE;
const FADE: u32 = RATE;
/// Тактов процессора в пятидесятой доле секунды у ZX Spectrum 128 и у Amstrad CPC.
const TICK: u32 = SPECTRUM.clock * 2 / RATE;
const AMSTRAD: u32 = 4_000_000 / RATE;
/// Музыку для одного гудка писали под Spectrum 48, а у него процессор чуть медленнее: 3,5 МГц.
const OLD: u32 = 3_500_000 / RATE;
/// У Amstrad и сама микросхема медленнее.
const AMSTRAD_AY: u32 = 1_000_000;
/// Столько раз за тик громкость голоса меняют, только когда играют речь или барабаны.
const CROWD: usize = 6;

/// Файл как набор чисел и ссылок.
struct File<'a>(&'a [u8]);
impl File<'_> {
    fn byte(&self, at: usize) -> Option<u8> {
        self.0.get(at).copied()
    }
    fn word(&self, at: usize) -> Option<u16> {
        Some(u16::from_be_bytes(*self.0.get(at..)?.first_chunk()?))
    }
    /// Куда ведёт ссылка, записанная в этом месте. Ноль — никуда.
    fn link(&self, at: usize) -> Option<usize> {
        let far = self.word(at)? as i16;
        if far == 0 { None } else { at.checked_add_signed(far.into()).filter(|&to| to < self.0.len()) }
    }
    fn text(&self, at: usize) -> String {
        let text = self.link(at).map_or(&[][..], |to| &self.0[to..]);
        tags::unknown(text.split(|&letter| letter == 0).next().unwrap_or(&[]))
    }
}

pub struct Found {
    pub track: Track,
    pub songs: u16,
    pub song: u16,
}
/// Открыть песню с этим номером; `None` — ту, которую файл считает главной.
pub fn open(bytes: &[u8], number: Option<u32>) -> Option<Found> {
    let file = File(bytes);
    let (songs, first) = (u16::from(file.byte(16)?) + 1, u16::from(file.byte(17)?));
    let song = number.map_or(if first < songs { first } else { 0 }, |number| number as u16);
    if song >= songs {
        return None;
    }
    let list = file.link(18)? + 4 * usize::from(song);
    let (title, author, body) = (file.text(list), file.text(12), file.link(list + 2)?);
    let track = if bytes.starts_with(b"ZXAYAMAD") {
        // Внутри — песня на языке Fuxoft (`fxm`).
        let memory = Rc::new(Memory::new(bytes.to_vec()));
        let opened = fxm::open_at(&memory, body as i32 + 14, file.word(body)?.into(), file.byte(body + 2)?)?;
        let mut track = editor::track(&memory, opened)?;
        (track.title, track.author) = (title, author);
        track
    } else {
        program(&file, body, title, author)?
    };
    Some(Found { track, songs, song })
}

fn program(file: &File, body: usize, title: String, author: String) -> Option<Track> {
    let (length, fade) = (u32::from(file.word(body + 4)?), u32::from(file.word(body + 6)?));
    let (high, low) = (file.byte(body + 8)?, file.byte(body + 9)?);
    let (points, mut blocks) = (file.link(body + 10)?, file.link(body + 12)?);
    let (stack, begin, play) = (file.word(points)?, file.word(points + 2)?, file.word(points + 4)?);

    // Память, какой её ждут программы: в начале — «вернись», дальше «пусто», а оперативная — с нулями.
    let mut memory: Vec<u8> = vec![0; 0x10000];
    memory[..0x100].fill(0xC9);
    memory[0x100..0x4000].fill(0xFF);
    memory[0x38] = 0xFB;
    let begin = if begin == 0 { file.word(blocks)? } else { begin };
    while let Some(to @ 1..) = file.word(blocks).map(usize::from) {
        let (size, from) = (usize::from(file.word(blocks + 2)?), file.link(blocks + 4));
        // Кусок бывает записан длиннее, чем осталось места в памяти или в файле: берём сколько есть.
        let data = from.map_or(&[][..], |from| &file.0[from..]);
        let size = size.min(data.len()).min(memory.len() - to);
        memory[to..to + size].copy_from_slice(&data[..size]);
        blocks += 6;
    }
    // Наша собственная программа: приготовить песню, а потом на каждом прерывании звать проигрыватель. Если его адреса нет, у
    // песни свой обработчик прерываний, и нам остаётся ждать.
    let [begin_low, begin_high] = begin.to_le_bytes();
    let [play_low, play_high] = play.to_le_bytes();
    if play == 0 {
        memory[..10].copy_from_slice(&[0xF3, 0xCD, begin_low, begin_high, 0xED, 0x5E, 0xFB, 0x76, 0x18, 0xFA]);
    } else {
        memory[..13].copy_from_slice(&[0xF3, 0xCD, begin_low, begin_high, 0xED, 0x56, 0xFB, 0x76, 0xCD, play_low, play_high, 0x18, 0xF7]);
    }

    let mut machine = Machine { cpu: Cpu::new(memory, stack, high, low), board: Board::default(), later: Later::default() };
    let sound = machine.sketch();
    machine.board.amstrad = Some(sound.amstrad);
    machine.board.old = matches!(sound.beeper, Some(Beeper::Alone));
    let guess = length == 0;
    let (ticks, fade) = if guess { (USUAL, FADE) } else { (length + fade, fade) };
    let mut track = Track::new(machine, Chips::Ay(1), RATE, Length { ticks: ticks.min(HOUR * RATE), again: 0, ends: true }, title, author)?;
    if sound.amstrad {
        track.tuning.clock = AMSTRAD_AY;
    }
    (track.beeper, track.fade, track.guess, track.slow) = (sound.beeper, fade, guess, true);
    track.alone = sound.beeper.is_some() || sound.crowded;
    Some(track)
}

/// То, что стоит за портами.
#[derive(Clone, Default)]
struct Board {
    /// Amstrad это или ZX Spectrum: микросхема подключена по-разному. `None` — ещё не знаем.
    amstrad: Option<bool>,
    /// Это Spectrum 48: микросхемы нет, только гудок.
    old: bool,
    /// Выбранный регистр и что в них записано.
    chosen: u8,
    regs: [u8; 16],
    /// У Amstrad число для микросхемы сначала кладут сюда, а потом говорят, что с ним делать.
    held: u8,
    wire: bool,
    writes: Vec<(u32, u8, u8)>,
    beeps: Vec<(u32, bool)>,
}
impl Board {
    fn crowded(&self) -> bool {
        (8..11).any(|voice| self.writes.iter().filter(|(_, register, _)| *register == voice).count() > CROWD)
    }
    fn write(&mut self, clock: u32, value: u8) {
        if let Some(place) = self.regs.get_mut(usize::from(self.chosen)) {
            *place = value;
            if self.chosen < 14 {
                self.writes.push((clock, self.chosen, value));
            }
        }
    }
}
impl Ports for Board {
    fn write(&mut self, clock: u32, port: u16, value: u8) {
        let [high, low] = port.to_be_bytes();
        if self.amstrad != Some(true) {
            if low == 0xFE {
                // Гудок: провод подключён к биту 4 порта 254.
                let wire = value & 16 != 0;
                if wire != self.wire {
                    self.wire = wire;
                    self.beeps.push((clock, wire));
                }
                return;
            }
            // ZX Spectrum: порт 65533 выбирает регистр, порт 49149 пишет в него.
            if self.amstrad.is_some() || low & 3 == 1 {
                match port & 0xC002 {
                    0xC000 => (self.chosen, self.amstrad) = (value & 31, Some(false)),
                    0x8000 => self.write(clock, value),
                    _ => {}
                }
                return;
            }
        }
        match (high, value >> 6) {
            (0xF4, _) => self.held = value,
            (0xF6, 3) => (self.chosen, self.amstrad) = (self.held & 31, Some(true)),
            (0xF6, 2) => self.write(clock, self.held),
            _ => {}
        }
    }
    fn read(&mut self, port: u16) -> u8 {
        let chip = if self.amstrad == Some(true) { port >> 8 == 0xF4 } else { port & 0xC002 == 0xC000 };
        if chip { self.regs.get(usize::from(self.chosen)).copied().unwrap_or(255) } else { 255 }
    }
}

#[derive(Clone)]
struct Machine {
    cpu: Cpu,
    board: Board,
    later: Later,
}
/// Что мы узнали, послушав начало.
struct Sketch {
    amstrad: bool,
    beeper: Option<Beeper>,
    /// Громкость голосов меняют чаще, чем пятьдесят раз в секунду: это речь или барабаны.
    crowded: bool,
}
impl Machine {
    fn frame(&mut self) -> u32 {
        self.board.writes.clear();
        self.board.beeps.clear();
        let length = match self.board {
            Board { amstrad: Some(true), .. } => AMSTRAD,
            Board { old: true, .. } => OLD,
            _ => TICK,
        };
        self.cpu.frame(length, &mut self.board);
        length
    }
    /// Послушать начало песни и понять, чей это компьютер и чем она звучит. Сама песня остаётся в начале.
    fn sketch(&self) -> Sketch {
        /// Слушаем не дольше десяти секунд, а если микросхема уже играет — две.
        const LONG: u32 = 10 * RATE;
        const SHORT: u32 = 2 * RATE;
        /// Столько щелчков в секунду — уже не случайность.
        const CLICKS: usize = 40;
        let mut run = self.clone();
        let (mut writes, mut beeps, mut ticks, mut crowded) = (0, 0, 0, false);
        while ticks < if writes + beeps > 0 { SHORT } else { LONG } {
            run.frame();
            writes += run.board.writes.iter().filter(|(_, register, value)| (8..11).contains(register) && *value != 0).count();
            beeps += run.board.beeps.len();
            crowded |= run.board.crowded();
            ticks += 1;
        }
        let clicks = beeps * RATE as usize / ticks as usize >= CLICKS;
        let beeper = clicks.then_some(if writes == 0 { Beeper::Alone } else { Beeper::WithAy });
        Sketch { amstrad: run.board.amstrad == Some(true), beeper, crowded }
    }
}
impl Score for Machine {
    fn tick(&mut self, put: Put) -> Step {
        let length = self.frame() as f32;
        let part = |clock: u32| (clock as f32 / length).min(1.0);
        let crowd = self.board.crowded();
        self.later.puts.clear();
        for &(clock, register, value) in &self.board.writes {
            if crowd {
                self.later.puts.push((part(clock), register, value));
            } else {
                put(0, register, value);
            }
        }
        self.later.beeps.clear();
        self.later.beeps.extend(self.board.beeps.iter().map(|&(clock, wire)| (part(clock), wire)));
        Step::Go
    }
    fn copy(&self) -> Box<dyn Score> {
        Box::new(self.clone())
    }
    fn later(&self) -> Option<&Later> {
        Some(&self.later)
    }
}
