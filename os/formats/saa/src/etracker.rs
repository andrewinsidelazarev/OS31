//! Песни редактора E-Tracker: им писали музыку для SAM Coupé.
//!
//! Файл песни — кусок памяти, в котором одни таблицы указывают на другие двухбайтовыми адресами. Песня — это порядок узоров. Узор — до 64 строк по
//! шесть голосов: какая нота, какой образец и орнамент. Образец — ход громкости и высоты ноты по тикам, орнамент — прыжки на полутона.
//! Тик — пятидесятая доля секунды; строка длится столько тиков, сколько велит темп.
//!
//! Устройство файла выяснил проект ZXTune, оттуда взят и этот разбор (поэтому модуль — под GPL, см. lib.rs). Файл может быть испорчен: всякое
//! чтение мимо него даёт `None`, и песня просто не открывается.
use os::alloc::{vec, vec::Vec};

/// Длиннее образцы и орнаменты не бывают.
const MOST: usize = 4096;
/// Нота «ничего»: гудок стоит на самой низкой высоте.
const SILENT: u8 = 0x5F;

/// Что строка узора меняет в голосе. `None` — оставить как было.
#[derive(Clone, Copy, Default)]
struct Event {
    note: Option<u8>,
    sample: Option<u8>,
    ornament: Option<u8>,
    fade: Option<u8>,
    envelope: Option<u8>,
    noise: Option<u8>,
    swap: Option<bool>,
    rest: bool,
}
#[derive(Clone, Copy, Default)]
struct Row {
    tempo: Option<u8>,
    voices: [Event; 6],
}
#[derive(Clone, Copy, Default)]
struct Line {
    /// Прибавка к высоте.
    bend: u16,
    /// Громкость слева и справа, как в регистре микросхемы.
    loud: u8,
    /// Разряды 4 и 5 — гудок и шум, 6 и 7 — откуда шум берёт шаги.
    flags: u8,
}
/// Строчки, которые проходят по одной за тик. Дойдя до конца, возвращаемся на `again`; если это и есть конец — остаёмся там, и строчек больше нет.
struct Track<T> {
    lines: Vec<T>,
    again: usize,
}
impl<T: Copy> Track<T> {
    fn new(lines: Vec<T>, again: Option<usize>) -> Track<T> {
        let again = again.unwrap_or(lines.len());
        Track { lines, again }
    }
    fn next(&self, place: &mut usize) -> Option<T> {
        let line = *self.lines.get(*place)?;
        *place += 1;
        if *place == self.lines.len() {
            *place = self.again;
        }
        Some(line)
    }
}
struct Position {
    pattern: usize,
    /// На сколько полутонов выше играть узор.
    up: u8,
}
pub struct Tune {
    patterns: Vec<Vec<Row>>,
    samples: Vec<Track<Line>>,
    ornaments: Vec<Track<u8>>,
    positions: Vec<Position>,
    /// Сколько тиков длится песня и с какого тика она повторяется.
    pub ticks: u32,
    pub again: u32,
    pub instruments: u16,
}

struct View<'a>(&'a [u8]);
impl View<'_> {
    fn byte(&self, at: usize) -> Option<u8> {
        self.0.get(at).copied()
    }
    /// Адрес из таблицы. Первые тридцать байтов файла — заголовок, туда ничто не указывает.
    fn place(&self, at: usize) -> Option<usize> {
        let place = usize::from(u16::from_le_bytes([self.byte(at)?, self.byte(at + 1)?]));
        (30..self.0.len()).contains(&place).then_some(place)
    }
    /// Байт, после которого место сдвигается дальше.
    fn take(&self, at: &mut usize) -> Option<u8> {
        *at += 1;
        self.byte(*at - 1)
    }
}

/// Громкость в образцах сжата: байт `marker` — «дальше счётчик и число», а некоторые байты сами значат «следующее число — столько раз».
struct Packing {
    marker: u8,
    times: [u8; 256],
}
impl Packing {
    fn read(view: &View, mut at: usize) -> Option<Packing> {
        let mut packing = Packing { marker: view.take(&mut at)?, times: [0; 256] };
        for _ in 0..=128 {
            let code = view.take(&mut at)?;
            if code == 0 {
                return Some(packing);
            }
            let times = view.take(&mut at).filter(|times| *times > 0)?;
            if packing.times[usize::from(code)] == 0 {
                packing.times[usize::from(code)] = times;
            }
        }
        None
    }
}

fn sample(view: &View, mut at: usize, packing: &Packing) -> Option<Track<Line>> {
    let (mut lines, mut again) = (Vec::new(), None);
    let mut line = Line::default();
    // Высота и громкость сжаты каждая по-своему: сколько ещё строчек действует нынешняя.
    let (mut bends, mut louds) = (0, 0);
    loop {
        if bends == 0 {
            bends = 1;
            loop {
                let value = view.take(&mut at)?;
                if value & 1 != 0 {
                    line.flags = value & 0xF0;
                    line.bend = u16::from(value & 14) << 7 | u16::from(view.take(&mut at)?);
                    break;
                }
                match value {
                    0xFE => again = Some(lines.len()),
                    0xFC => return Some(Track::new(lines, again)),
                    _ => bends = 2 + usize::from(value >> 1),
                }
            }
        }
        if louds == 0 {
            let value = view.take(&mut at)?;
            let times = packing.times[usize::from(value)];
            (louds, line.loud) = if value == packing.marker {
                (view.take(&mut at)?.into(), view.take(&mut at)?)
            } else if times > 0 {
                (times.into(), view.take(&mut at)?)
            } else {
                (1, value)
            };
        }
        let count = bends.min(louds);
        if count == 0 || lines.len() + count > MOST {
            return None;
        }
        lines.resize(lines.len() + count, line);
        (bends, louds) = (bends - count, louds - count);
    }
}

fn ornament(view: &View, mut at: usize) -> Option<Track<u8>> {
    let (mut lines, mut again, mut times) = (Vec::new(), None, 1);
    loop {
        match view.take(&mut at)? {
            0xFF => return Some(Track::new(lines, again)),
            0xFE => again = Some(lines.len()),
            value @ 0x60.. => times = usize::from(value) + 2 - 0x60,
            value => {
                if lines.len() + times > MOST {
                    return None;
                }
                lines.resize(lines.len() + times, value);
                times = 1;
            }
        }
    }
}

fn pattern(view: &View, table: usize) -> Option<Vec<Row>> {
    let mut at = [0; 6];
    for (voice, at) in at.iter_mut().enumerate() {
        *at = view.place(table + 2 * voice)?;
    }
    // Сколько строк голос ещё ждёт.
    let mut waits = [0; 6];
    let mut rows = Vec::new();
    while rows.len() < 64 {
        let mut row = Row::default();
        // Узор кончается у всех голосов разом: довольно одного.
        for (at, wait) in at.iter().zip(&waits) {
            if *wait == 0 && view.byte(*at)? == 0x51 {
                if rows.is_empty() {
                    rows.push(row);
                }
                return Some(rows);
            }
        }
        for ((at, wait), event) in at.iter_mut().zip(&mut waits).zip(&mut row.voices) {
            if *wait > 0 {
                *wait -= 1;
                continue;
            }
            loop {
                let command = view.take(at)?;
                match command {
                    0xD2.. => {
                        *wait = command - 0xD2;
                        break;
                    }
                    0x72.. => event.note = Some(command - 0x72),
                    0x52.. => event.sample = Some(command - 0x52),
                    0x51 => break,
                    0x50 => event.rest = true,
                    0x30.. => event.ornament = Some(command - 0x30),
                    0x2E.. => event.swap = Some(command == 0x2F),
                    0x21.. => event.envelope = Some(command - 0x21),
                    0x11.. => event.fade = Some(command - 0x11),
                    0x0F.. => event.noise = Some(if command == 0x0F { 0 } else { 3 }),
                    _ => row.tempo = Some(command + 1),
                }
            }
        }
        rows.push(row);
    }
    Some(rows)
}

/// Какие номера из тридцати двух понадобились.
fn mark(used: &mut u32, number: Option<u8>) {
    if let Some(number) = number {
        *used |= 1 << number;
    }
}

impl Tune {
    pub fn read(bytes: &[u8]) -> Option<Tune> {
        let view = View(bytes);
        if bytes.len() > 32768 || bytes.get(10..18)? != b"ETracker" {
            return None;
        }
        let (order, patterns_at, samples_at, ornaments_at) = (view.place(0)?, view.place(2)?, view.place(4)?, view.place(6)?);
        let packing = Packing::read(&view, view.place(8)?)?;

        let (mut positions, mut again, mut up) = (Vec::new(), 0, 0);
        for at in order.. {
            match view.byte(at)? {
                0xFF => break,
                0xFE => again = positions.len(),
                value @ 0x60.. => up = value - 0x60,
                value if value % 3 == 0 && positions.len() < 255 => positions.push(Position { pattern: usize::from(value / 3), up }),
                _ => return None,
            }
        }
        if again >= positions.len() {
            return None;
        }
        let mut patterns: Vec<Vec<Row>> = vec![Vec::new(); 32];
        let (mut samples_used, mut ornaments_used) = (0, 0);
        for position in &positions {
            let to = &mut patterns[position.pattern];
            if to.is_empty() {
                *to = pattern(&view, patterns_at + 12 * position.pattern)?;
                for event in to.iter().flat_map(|row| &row.voices) {
                    mark(&mut samples_used, event.sample);
                    mark(&mut ornaments_used, event.ornament);
                }
            }
        }
        if samples_used == 0 {
            return None;
        }
        let (mut samples, mut ornaments) = (Vec::new(), Vec::new());
        for number in 0..32 {
            samples.push(if samples_used >> number & 1 != 0 {
                sample(&view, view.place(samples_at + 2 * number)?, &packing)?
            } else {
                Track::new(Vec::new(), None)
            });
            ornaments.push(if ornaments_used >> number & 1 != 0 {
                ornament(&view, view.place(ornaments_at + 2 * number)?)?
            } else {
                Track::new(Vec::new(), None)
            });
        }
        let instruments = samples.iter().filter(|sample| !sample.lines.is_empty()).count() as u16;

        let (mut ticks, mut tempo, mut start) = (0, FIRST_TEMPO, 0);
        for (number, position) in positions.iter().enumerate() {
            if number == again {
                start = ticks;
            }
            for row in &patterns[position.pattern] {
                tempo = row.tempo.unwrap_or(tempo);
                ticks += u32::from(tempo);
            }
        }
        Some(Tune { patterns, samples, ornaments, positions, ticks, again: start, instruments })
    }
}
/// С такого темпа песня начинается, пока не скажет другого.
const FIRST_TEMPO: u8 = 6;

#[derive(Clone, Copy, Default)]
struct Voice {
    note: u8,
    sample: Option<u8>,
    sample_at: usize,
    ornament: Option<u8>,
    ornament_at: usize,
    fade: u8,
    swap: bool,
}
/// Место в песне и состояние голосов.
#[derive(Clone, Default)]
pub struct Player {
    voices: [Voice; 6],
    noise: [u8; 2],
    position: usize,
    row: usize,
    tempo: u8,
    /// Тиков до следующей строки.
    left: u8,
}
/// Что записать в микросхему в этом тике. Первые регистры пишут каждый раз, огибающие — только когда их назвала строка узора: запись начинает
/// огибающую заново.
pub struct Tick {
    pub registers: [u8; 23],
    pub envelopes: [Option<u8>; 2],
}

impl Player {
    pub fn new() -> Player {
        Player { tempo: FIRST_TEMPO, ..Player::default() }
    }
    /// Следующий тик. `None` — песня кончилась.
    pub fn tick(&mut self, tune: &Tune) -> Option<Tick> {
        /// Команды микросхеме для двенадцати огибающих редактора; нулевая — выключить.
        const ENVELOPES: [u8; 13] = [0, 0x96, 0x9E, 0x9A, 0x86, 0x8E, 0x8A, 0x97, 0x9F, 0x9B, 0x87, 0x8F, 0x8B];
        /// Место двенадцати нот внутри октавы.
        const TONES: [u16; 12] = [5, 0x21, 0x3C, 0x55, 0x6D, 0x84, 0x99, 0xAD, 0xC0, 0xD2, 0xE3, 0xF3];

        let mut tick = Tick { registers: [0; 23], envelopes: [None; 2] };
        if self.left == 0 {
            if self.row >= tune.patterns[tune.positions.get(self.position)?.pattern].len() {
                (self.position, self.row) = (self.position + 1, 0);
            }
            let row = &tune.patterns[tune.positions.get(self.position)?.pattern][self.row];
            self.tempo = row.tempo.unwrap_or(self.tempo);
            self.left = self.tempo;
            for (number, (event, voice)) in row.voices.iter().zip(&mut self.voices).enumerate() {
                let group = number / 3;
                if event.rest {
                    voice.sample_at = MOST; // за концом образца: тишина
                    voice.ornament_at = 0;
                }
                if event.note.is_some() || event.sample.is_some() {
                    (voice.sample_at, voice.ornament_at) = (0, 0);
                }
                voice.note = event.note.unwrap_or(voice.note);
                voice.sample = event.sample.or(voice.sample);
                if event.ornament.is_some() {
                    (voice.ornament, voice.ornament_at) = (event.ornament, 0);
                }
                voice.fade = event.fade.unwrap_or(voice.fade);
                voice.swap = event.swap.unwrap_or(voice.swap);
                self.noise[group] = event.noise.unwrap_or(self.noise[group]);
                tick.envelopes[group] = event.envelope.map(|number| ENVELOPES[usize::from(number)]).or(tick.envelopes[group]);
            }
        }
        let up = tune.positions[self.position].up;
        let regs = &mut tick.registers;
        for (number, voice) in self.voices.iter_mut().enumerate() {
            let line = voice.sample.and_then(|sample| tune.samples[usize::from(sample)].next(&mut voice.sample_at)).unwrap_or_default();
            let jump = voice.ornament.and_then(|ornament| tune.ornaments[usize::from(ornament)].next(&mut voice.ornament_at)).unwrap_or(0);
            let note = u16::from(voice.note) + u16::from(jump);
            let tone = if note == u16::from(SILENT) {
                0x7FF
            } else {
                let note = note + u16::from(up);
                let note = usize::from(if note >= 0x100 { note - 0x60 } else { note });
                ((note / 12) as u16) << 8 | TONES[note % 12]
            };
            let [low, high] = tone.wrapping_add(line.bend).to_le_bytes();
            regs[8 + number] = low;
            regs[16 + number / 2] |= (high & 7) << (number % 2 * 4);

            let (left, right) = if voice.swap { (line.loud >> 4, line.loud & 15) } else { (line.loud & 15, line.loud >> 4) };
            regs[number] = left.saturating_sub(voice.fade) | right.saturating_sub(voice.fade) << 4;
            regs[20] |= (line.flags >> 4 & 1) << number;
            regs[21] |= (line.flags >> 5 & 1) << number;
            // Откуда шум берёт шаги, говорит образец, в котором шум есть.
            let (group, shift) = (number / 3, number / 3 * 4);
            if line.flags & 0x20 != 0 || number == 0 {
                regs[22] = regs[22] & !(7 << shift) | line.flags >> 6 << shift;
            }
            regs[22] |= self.noise[group] << shift;
        }
        self.left -= 1;
        if self.left == 0 {
            self.row += 1;
        }
        Some(tick)
    }
}
