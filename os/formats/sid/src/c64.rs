//! Commodore 64 — ровно столько, сколько нужно музыке: память, таймеры микросхем CIA, луч экрана VIC и процессор между ними.
//!
//! ДВА РОДА ФАЙЛОВ. PSID — песня из двух подпрограмм: первая готовит её, вторую зовут много раз в секунду, и за один вызов она меняет ноты.
//! Настоящего C64 вокруг неё почти нет. RSID — программа целиком: она сама настраивает таймеры и прерывания, и без них не играет.
use crate::{
    chip::{Chip, Curves},
    cpu::{Cpu, Step},
    digi::Digi,
    file::File,
};
use os::{
    Error, Result,
    alloc::{boxed::Box, sync::Arc, vec::Vec},
    codec::room,
};

/// Тактов процессора в секунде: у европейских C64 и у американских.
const CLOCK: [u32; 2] = [985_248, 1_022_727];
/// Строк на экране и тактов в строке.
const SCREEN: [(u32, u32); 2] = [(312, 63), (263, 65)];
/// Такты считаем с дробью: двоичных знаков после запятой.
const FRACTION: u32 = 12;

/// Место в окне ввода-вывода `$D000–$DFFF`.
const fn window(address: u16) -> usize {
    (address & 0xFFF) as usize
}
/// Регистры VIC.
const VIC_CONTROL: usize = window(0xD011);
const VIC_LINE: usize = window(0xD012);
const VIC_CAUSE: usize = window(0xD019);
const VIC_MASK: usize = window(0xD01A);
/// Регистры каждой из двух CIA: таймеры A и B, причина прерывания, управление таймерами.
const CIA: [usize; 2] = [window(0xDC00), window(0xDD00)];
const TIMER: [usize; 2] = [4, 6];
const CAUSE: usize = 13;
const CONTROL: [usize; 2] = [14, 15];
/// Признак «прерывание просят» в регистрах причин VIC и CIA.
const ASKS: u8 = 0x80;

/// Память и всё, что на неё отзывается.
#[derive(Clone)]
pub struct Bus {
    pub ram: Box<[u8; 0x10000]>,
    /// ПЗУ `$A000–$FFFF`: своих программ Commodore там нет, только возврат из прерываний.
    rom: Box<[u8; 0x6000]>,
    /// Окно ввода-вывода: что процессор в него записал и что в нём прочтёт.
    pub written: Box<[u8; 0x1000]>,
    pub seen: Box<[u8; 0x1000]>,
    pub chips: Vec<Chip>,
    real: bool,
    /// Файл играет записанный звук через особые регистры, которых у настоящего SID нет.
    digi: bool,
    /// Сколько тактов прошло: по ним огибающие догоняют процессор.
    clock: u32,
    /// Кто просит прерывания.
    irq: bool,
    nmi: bool,
    /// Луч: строка экрана, такт в ней, их размеры.
    line: u32,
    beam: u32,
    screen: (u32, u32),
    /// PSID: тактов между вызовами, сколько прошло с последнего и считает ли их таймер, а не экран.
    period: i32,
    passed: i32,
    timed: bool,
    /// Строка экрана, на которой песня просила прервать её в прошлый раз.
    asked_line: Option<u8>,
    /// Песня читает волну третьего голоса: тогда без самих волн не обойтись даже при перемотке.
    pub listens: bool,
}

fn block<const SIZE: usize>() -> Result<Box<[u8; SIZE]>> {
    room::<u8>(SIZE)?.into_boxed_slice().try_into().map_err(|_| Error::TOO_BIG)
}

impl Bus {
    fn new(file: &File) -> Result<Bus> {
        let mut rom = block::<0x6000>()?;
        rom.fill(0x60); // RTS: вызов подпрограммы, которой нет, просто возвращается
        let mut put = |at: usize, code: &[u8]| rom[at - 0xA000..][..code.len()].copy_from_slice(code);
        put(0xEA31, &[0xEA; 0x4D]); // NOP до самого возврата
        put(0xEA7E, &[0xAD, 0x0D, 0xDC, 0x68, 0xA8, 0x68, 0xAA, 0x68, 0x40]); // прочесть причину, вернуть Y, X, A; RTI
        put(0xFE43, &[0x78, 0x6C, 0x18, 0x03]); // SEI, JMP ($0318)
        put(0xFF48, &[0x48, 0x8A, 0x48, 0x98, 0x48, 0xBA, 0xBD, 0x04, 0x01, 0x29, 0x10, 0xEA, 0xEA, 0xEA, 0xEA, 0xEA, 0x6C, 0x14, 0x03]);
        put(0xFFFA, &[0x43, 0xFE]);
        put(0xFFFE, &[0x48, 0xFF]);
        let mut ram = block::<0x10000>()?;
        // Под ПЗУ — то же самое: не все песни верно переключают память.
        ram[0xA000..].copy_from_slice(&rom[..]);
        ram[0xC000..0xD000].fill(0);
        let code = &file.data[..file.data.len().min(0x10000 - usize::from(file.load))];
        ram[usize::from(file.load)..][..code.len()].copy_from_slice(code);
        // Что оставляет после себя включение настоящего C64.
        ram[0x02A6] = (!file.american).into();
        ram[0x0001] = 0x37;
        ram[0x00CB] = 0x40; // ни одна клавиша не нажата
        ram[0x0314..0x0316].copy_from_slice(&[0x31, 0xEA]);
        ram[0x0318..0x031A].copy_from_slice(&[0x81, 0xEA]);
        let mut bus = Bus {
            ram,
            rom,
            written: block()?,
            seen: block()?,
            chips: Vec::new(),
            real: file.real,
            digi: file.digi,
            clock: 0,
            irq: false,
            nmi: false,
            line: 0,
            beam: 0,
            screen: SCREEN[usize::from(file.american)],
            period: 0,
            passed: 0,
            timed: false,
            asked_line: None,
            listens: false,
        };
        let [first, second] = CIA;
        bus.seen[first..first + 2].copy_from_slice(&[0x10, 0xFF]); // клавиатура и джойстики молчат
        let period = if file.american { [0x95, 0x42] } else { [0x24, 0x40] }; // шестидесятая доля секунды
        bus.written[first + TIMER[0]..][..2].copy_from_slice(&period);
        (bus.written[first + CONTROL[0]], bus.written[second], bus.seen[second]) = (1, 3, 3);
        bus.written[second + TIMER[0]..][..2].fill(0xFF);
        if file.real {
            (bus.written[VIC_LINE], bus.written[VIC_CONTROL], bus.written[first + CAUSE]) = (0x37, 0x8B, 0x81);
        }
        Ok(bus)
    }

    /// Что видно процессору кроме ОЗУ: переключают это два младших бита ячейки 1.
    fn bank(&self) -> u8 {
        self.ram[1] & 3
    }
    #[inline(always)]
    pub fn read(&mut self, address: u16) -> u8 {
        if address < 0xA000 { self.ram[usize::from(address)] } else { self.read_high(address) }
    }
    fn read_high(&mut self, address: u16) -> u8 {
        let bank = self.bank();
        let rom = match address >> 12 {
            0xD if bank != 0 => return self.look(address),
            0xA | 0xB => bank == 3,
            0xE | 0xF => bank & 2 != 0,
            _ => false,
        };
        if rom { self.rom[usize::from(address - 0xA000)] } else { self.ram[usize::from(address)] }
    }
    /// Прочесть окно ввода-вывода.
    fn look(&mut self, address: u16) -> u8 {
        let at = window(address);
        match address {
            // Регистры SID только для записи: прочесть можно то, что записали последним.
            0xD400..=0xD418 => return self.written[at],
            0xDC0D | 0xDD0D if self.real => return core::mem::take(&mut self.seen[at]), // прочли причину — прерывание принято
            _ => {}
        }
        if matches!(at & 0x1F, 0x1B | 0x1C)
            && let Some(chip) = self.chips.iter_mut().find(|chip| chip.has(at))
        {
            // Третий голос песня может прочесть: его волну и огибающую.
            self.listens |= at & 0x1F == 0x1B;
            chip.catch_up(&self.written, self.clock);
            return if at & 0x1F == 0x1B { chip.wave() } else { chip.envelope() };
        }
        self.seen[at]
    }
    /// Слово из двух байтов: младший и старший могут лежать не подряд.
    pub fn word(&mut self, low: u16, high: u16) -> u16 {
        u16::from_le_bytes([self.read(low), self.read(high)])
    }
    /// Куда на самом деле перейдёт `JMP`.
    pub fn jump(&self, from: u16, to: u16) -> u16 {
        // Песни с записанным звуком прячут `JMP` прямо в регистрах таймера. Страница, на которую он прыгает, — сам таймер: чем позже пришло
        // прерывание, тем меньше там число, и на каждой странице ждёт свой обработчик, короче соседнего ровно на такт. Так песни убирают дрожание.
        // Наш таймер стоит, пока идёт команда, а настоящий к чтению страницы ушёл ещё на три такта: один — пока прерывание дошло до процессора,
        // и два — пока тот читал саму команду.
        /// Тактов, которые таймер прошёл незаметно для нас.
        const LATE: u16 = 3;
        if self.real && matches!(from, 0xDC02 | 0xDC04) { to.wrapping_sub(LATE << 8) } else { to }
    }

    /// Записать число.
    #[inline(always)]
    pub fn store(&mut self, address: u16, value: u8) {
        if !(0xD000..0xE000).contains(&address) || self.bank() == 0 {
            self.ram[usize::from(address)] = value;
        } else {
            self.tell(address, value);
        }
    }
    /// Записать обратно число, которое только что прочли и поменяли.
    pub fn modify(&mut self, address: u16, value: u8) {
        self.store(address, value);
        // Такие команды сначала пишут прежнее число, и для VIC это уже «прерывание принято».
        if self.real && address == 0xD019 && self.bank() != 0 {
            self.seen[VIC_CAUSE] = 0;
        }
    }
    /// Записать в окно ввода-вывода.
    fn tell(&mut self, address: u16, value: u8) {
        let mut at = window(address);
        let clock = self.clock;
        if (0x400..0x800).contains(&at) || at >= 0xE00 {
            let special = self.digi && (0x418..0x500).contains(&at);
            let own = self.chips.iter().any(|chip| chip.has(at));
            if !special && !own && at < 0x800 {
                at = 0x400 + (at & 0x1F); // SID отзывается на все адреса своей страницы
            }
            if let Some(chip) = self.chips.iter_mut().find(|chip| chip.has(at)) {
                chip.touch(&self.written, at, clock);
            }
        }
        let before = core::mem::replace(&mut self.written[at], value);
        if self.real {
            match address {
                0xDC00..=0xDDFF => self.tell_cia(at, before, value),
                0xD019 if value & 1 != 0 => self.seen[at] = 0,
                _ => {}
            }
            return;
        }
        match address {
            // Песня сама меняет темп.
            0xDC04 | 0xDC05 if self.timed => self.period = self.timer().into(),
            0xDC08 | 0xDC09 => self.seen[at] = value,
            0xD012 => {
                if let Some(before) = self.asked_line.replace(value).filter(|&before| before != value) {
                    let (lines, line) = self.screen;
                    let mut wait = i32::from(value) - i32::from(before);
                    if wait < 0 {
                        wait += lines as i32;
                    }
                    self.passed = self.period - wait * line as i32;
                }
            }
            _ => {}
        }
    }
    /// Период, который записали в таймер A первой CIA.
    fn timer(&self) -> u16 {
        u16::from_le_bytes([self.written[CIA[0] + 4], self.written[CIA[0] + 5]])
    }
    fn tell_cia(&mut self, at: usize, before: u8, value: u8) {
        let base = at & !0xFF;
        match at - base {
            // Старший байт периода у стоящего таймера сразу попадает в счётчик.
            register @ (5 | 7) if self.written[base + CONTROL[register / 2 - 2]] & 1 == 0 => {
                self.seen[at - 1..=at].copy_from_slice(&self.written[at - 1..=at]);
            }
            // Последовательный порт читается: песни прячут в нём команду.
            12 => self.seen[at] = value,
            // Старший бит говорит, разрешить названные причины или запретить.
            CAUSE => {
                self.written[at] = if value & 0x80 != 0 { before | value & 0x1F } else { before & !(value & 0x1F) };
            }
            _ => {}
        }
    }

    /// Пройти столько тактов одному таймеру CIA. Ответ — сколько раз он дошёл до нуля.
    fn count(&mut self, base: usize, timer: usize, ticks: u32) -> u32 {
        let (low, control) = (base + TIMER[timer], base + CONTROL[timer]);
        let state = self.written[control];
        let pair = |bytes: &[u8]| u32::from(u16::from_le_bytes([bytes[low], bytes[low + 1]]));
        let period = pair(&self.written[..]);
        let mut events = 0;
        if state & 0x10 != 0 {
            // Приказ «взять период в счётчик»: он разовый.
            self.seen[low..low + 2].copy_from_slice(&self.written[low..low + 2]);
            self.written[control] = state & !0x10;
        } else if state & 1 != 0 && ticks > 0 {
            let left = pair(&self.seen[..]);
            let new = if ticks <= left {
                left - ticks
            } else {
                let over = ticks - left - 1;
                events = 1;
                if state & 8 != 0 {
                    self.written[control] = state & !1; // «один раз»: таймер останавливается
                    period
                } else if over <= period {
                    period - over
                } else {
                    events += over / (period + 1);
                    period - over % (period + 1)
                }
            };
            self.seen[low..low + 2].copy_from_slice(&(new as u16).to_le_bytes());
            if events > 0 {
                let cause = 1 << timer;
                self.seen[base + CAUSE] |= if self.written[base + CAUSE] & cause != 0 { ASKS | cause } else { cause };
            }
        }
        self.seen[control] = self.written[control];
        events
    }
    /// Сколько тактов ещё ничего не случится: ни один таймер не кончится, и луч не дойдёт до конца строки.
    fn quiet(&self) -> u32 {
        let timers = CIA.into_iter().flat_map(|base| [(base, 0), (base, 1)]).map(|(base, timer)| match self.written[base + CONTROL[timer]] & 0x11 {
            0 => u32::MAX,
            1 => u32::from(u16::from_le_bytes([self.seen[base + TIMER[timer]], self.seen[base + TIMER[timer] + 1]])) + 1,
            _ => 1, // таймер только что завели
        });
        timers.fold(self.screen.1 - self.beam, u32::min)
    }
    /// Прошло столько тактов: ведём таймеры и луч, решаем, кто просит прерывание.
    fn pass(&mut self, ticks: u32) {
        let asks = CIA.map(|base| {
            let [a, b] = CONTROL.map(|control| self.written[base + control]);
            if (a | b) & 0x11 != 0 {
                let events = self.count(base, 0, if a & 0x20 == 0 { ticks } else { 0 });
                // Таймер B считает такты или то, сколько раз кончился таймер A.
                self.count(
                    base,
                    1,
                    match b >> 5 & 3 {
                        0 => ticks,
                        1 => 0,
                        _ => events,
                    },
                );
            } else {
                (self.seen[base + CONTROL[0]], self.seen[base + CONTROL[1]]) = (a, b);
            }
            self.seen[base + CAUSE] & ASKS != 0
        });
        self.beam += ticks;
        let (lines, line) = self.screen;
        if self.beam >= line {
            self.beam -= line;
            self.line = if self.line + 1 < lines { self.line + 1 } else { 0 };
            self.seen[VIC_CONTROL] = (self.line >> 1 & 0x80) as u8;
            self.seen[VIC_LINE] = self.line as u8;
            let wanted = u32::from(self.written[VIC_CONTROL] & 0x80) << 1 | u32::from(self.written[VIC_LINE]);
            if self.written[VIC_MASK] & 1 != 0 && self.line == wanted {
                self.seen[VIC_CAUSE] |= ASKS | 1;
            }
        }
        self.irq = asks[0] || self.seen[VIC_CAUSE] & ASKS != 0;
        self.nmi = asks[1];
    }
}

/// Вся машина. Её копия — это метка: с неё песню можно продолжить.
#[derive(Clone)]
pub struct Machine {
    cpu: Cpu,
    bus: Bus,
    digi: Digi,
    curves: Arc<Curves>,
    real: bool,
    /// Процессор ждёт — следующего вызова или прерывания. Ждёт он шагами по столько тактов; 0 — работает.
    idle: u32,
    /// Просили ли NMI на прошлом шаге: оно срабатывает только в начале просьбы.
    nmi: bool,
    /// Подпрограмма, которую зовут много раз в секунду.
    play: u16,
    rate: u32,
    /// Тактов на отсчёт звука, с дробью, и сколько набежало сверх прошлого отсчёта: процессору и волнам.
    ratio: u32,
    passed: u32,
    waves: u32,
    /// Отсчётов до следующей десятой доли секунды на часах CIA.
    tenth: u32,
    clock: u32,
    /// Сколько стоит единица суммы микросхем.
    scale: f32,
}

/// Шаг, которым ждёт процессор, когда программа вернулась, и сколько тактов занимает `JMP`.
const WAIT: u32 = 7;
const JUMP: u32 = 3;
/// Тактов между точками волны.
pub const STEP: u32 = 4;

impl Machine {
    /// Включить машину и подготовить песню: `song` — с нуля.
    pub fn new(file: &File, song: u32, rate: u32) -> Result<Machine> {
        let mut bus = Bus::new(file)?;
        for about in &file.chips {
            bus.chips.push(Chip::new(about.base, about.old, about.side));
        }
        let clock = CLOCK[usize::from(file.american)];
        // Память под программой: ПЗУ и окно переключаем так, чтобы её было видно.
        let end = usize::from(file.load) + file.data.len();
        if (0xA000..0xC000).contains(&file.start) || file.load < 0xC000 && end >= 0xA000 {
            bus.ram[1] = 0x36;
        } else if file.start >= 0xE000 || end >= 0xE000 {
            bus.ram[1] = 0x35;
        }
        let mut cpu = Cpu::new(file.start);
        cpu.a = song as u8;
        // Чем больше микросхем, тем тише каждая: вместе они не должны перегрузить звук.
        let share = [13.0, 16.0, 30.0, 40.0][bus.chips.len().clamp(1, 4) - 1];
        let mut machine = Machine {
            cpu,
            bus,
            digi: Digi::default(),
            curves: Arc::new(Curves::new(rate)?),
            real: file.real,
            idle: 0,
            nmi: false,
            play: file.play,
            rate,
            ratio: ((u64::from(clock) << FRACTION) / u64::from(rate)) as u32,
            passed: 0,
            waves: 0,
            tenth: 0,
            clock,
            scale: 1.0 / (share * 32768.0),
        };
        if !file.real {
            machine.prepare(file, song);
        }
        Ok(machine)
    }
    /// PSID: выполнить первую подпрограмму и понять, как часто и какую звать дальше.
    fn prepare(&mut self, file: &File, song: u32) {
        /// Дольше не готовится ни одна песня.
        const LONGEST: u32 = 10_000_000;
        for _ in 0..LONGEST {
            if self.command().is_none() {
                break;
            }
        }
        let bus = &mut self.bus;
        let (lines, line) = bus.screen;
        bus.period = (lines * line) as i32;
        // Темп задаёт таймер, если так сказано в файле или если песня сама его завела.
        if file.timers >> song.min(31) & 1 != 0 || bus.timer() != 0x4024 {
            (bus.timed, bus.period) = (true, bus.timer().into());
        }
        if self.play == 0 {
            // Подпрограммы нет: песня поставила свой обработчик прерывания.
            self.play = if bus.bank() < 2 { bus.word(0xFFFE, 0xFFFF) } else { bus.word(0x314, 0x315) };
        } else if bus.ram[1] == 0x37 {
            if (0xA000..0xC000).contains(&self.play) {
                bus.ram[1] = 0x36;
            }
        } else if self.play >= 0xE000 {
            bus.ram[1] = 0x35;
        }
        (self.idle, bus.passed) = (WAIT, 0);
    }

    /// Одна команда. `None` — программа вернулась.
    fn command(&mut self) -> Option<u32> {
        let from = self.cpu.pc;
        let Step::Ran(time) = self.cpu.step(&mut self.bus) else { return None };
        // Обработчик PSID, как и настоящий, может уйти в ПЗУ: там его ждёт только возврат.
        let home = !self.real && matches!(self.cpu.pc, 0xEA31 | 0xEA7E | 0xEA81) && from < 0xE000 && self.bus.bank() > 1;
        (!home).then_some(time)
    }
    /// Процессор и всё, что идёт вместе с ним, — на столько отсчётов звука вперёд.
    fn run(&mut self, samples: u32) {
        let end = self.ratio * samples;
        while self.passed <= end {
            let left = ((end - self.passed) >> FRACTION) + 1;
            let ticks = if self.real { self.step_real(left) } else { self.step_plain(left) };
            self.passed += ticks << FRACTION;
            self.bus.clock = self.bus.clock.wrapping_add(ticks);
        }
        self.passed -= end;
    }
    /// Пока процессор ждёт, ничего не меняется: до ближайшего события можно пройти сразу. Но целым числом его шагов.
    fn wait(&self, ticks: i32) -> u32 {
        (ticks.max(1) as u32).next_multiple_of(self.idle)
    }
    /// Шаг RSID: одна команда, вход в прерывание или ожидание — примерно до `left` тактов.
    fn step_real(&mut self, left: u32) -> u32 {
        let was = core::mem::replace(&mut self.nmi, self.bus.nmi);
        let vector = if self.bus.nmi && !was {
            Some(0xFFFA)
        } else if self.bus.irq && self.cpu.listens() {
            Some(0xFFFE)
        } else {
            None
        };
        let ticks = if let Some(vector) = vector {
            self.idle = 0;
            self.cpu.interrupt(&mut self.bus, vector);
            7
        } else if self.idle != 0 {
            self.wait(left.min(self.bus.quiet()) as i32)
        } else {
            let from = self.cpu.pc;
            let ticks = self.work();
            if self.cpu.pc == from && ticks == JUMP {
                self.idle = JUMP; // `JMP` на себя же: так программы ждут прерывания
            }
            ticks
        };
        self.bus.pass(ticks);
        ticks
    }
    /// Одна команда, а после возврата — ожидание.
    fn work(&mut self) -> u32 {
        self.command().unwrap_or_else(|| {
            self.idle = WAIT;
            6
        })
    }
    /// Шаг PSID.
    fn step_plain(&mut self, left: u32) -> u32 {
        if self.bus.passed >= self.bus.period {
            self.bus.passed -= self.bus.period;
            // Прошлый вызов ещё не вернулся — ждём его.
            if self.idle != 0 {
                self.cpu.call(self.play);
                self.idle = 0;
                if self.bus.timed {
                    self.bus.seen[CIA[0] + CAUSE] = 0x83;
                } else {
                    self.bus.seen[VIC_CAUSE] = 0x81;
                }
            }
        }
        let ticks = if self.idle != 0 { self.wait((self.bus.period - self.bus.passed).min(left as i32)) } else { self.work() };
        self.bus.passed += ticks as i32;
        let timer = &mut self.bus.seen[CIA[0] + TIMER[0]];
        *timer = timer.wrapping_add(ticks as u8);
        ticks
    }
    /// Часы CIA: десятые доли секунды и секунды. Нужны одной-двум песням.
    fn tick(&mut self, samples: u32) {
        if self.tenth > samples {
            self.tenth -= samples;
            return;
        }
        self.tenth = self.rate / 10;
        let [tenths, seconds] = &mut self.bus.seen[CIA[0] + 8..][..2] else { return };
        *tenths += 1;
        if *tenths >= 10 {
            (*tenths, *seconds) = (0, seconds.wrapping_add(1));
        }
    }

    /// Один отсчёт звука: левый и правый. Полная громкость — единица.
    pub fn sample(&mut self) -> [f32; 2] {
        self.run(1);
        if !self.real {
            self.tick(1);
        }
        let digi = if self.bus.digi { self.digi.play(&mut self.bus, self.clock, self.rate) } else { 0 };
        let steps = self.waves();
        let mut sum = [digi; 2];
        let bus = &mut self.bus;
        for chip in &mut bus.chips {
            chip.catch_up(&bus.written, bus.clock);
            let sides = chip.play(&bus.written, &self.curves, steps, self.real);
            (sum[0], sum[1]) = (sum[0] + sides[0], sum[1] + sides[1]);
        }
        sum.map(|side| side as f32 * self.scale)
    }
    /// Точек волны в этом отсчёте.
    fn waves(&mut self) -> usize {
        let mut steps = 0;
        while self.waves <= self.ratio {
            self.waves += STEP << FRACTION;
            steps += 1;
        }
        self.waves -= self.ratio;
        steps
    }
    /// Пройти вперёд молча: столько отсчётов, но не больше сотой доли секунды. Ответ — сколько прошли. Волны стоят: слышно их не будет, а
    /// огибающие догонят сами. Но если песня читает волну третьего голоса, без волн не обойтись.
    pub fn skip(&mut self, samples: u32) -> u32 {
        let samples = if self.bus.listens || self.bus.digi { 1 } else { samples.min(self.rate / 100) };
        if self.bus.listens {
            self.sample();
            return samples;
        }
        self.run(samples);
        if !self.real {
            self.tick(samples);
        }
        if self.bus.digi {
            self.digi.play(&mut self.bus, self.clock, self.rate);
        }
        samples
    }
    /// Какую мощность дают голоса сейчас и каким большим может выйти отсчёт: по регистрам, без самого звука.
    pub fn sketch(&mut self) -> (f32, f32) {
        let bus = &mut self.bus;
        let mut all = (0.0, 0.0);
        for chip in &mut bus.chips {
            chip.catch_up(&bus.written, bus.clock);
            let (power, peak) = chip.sketch(&bus.written, self.clock as f32, self.real);
            all = (all.0 + power * self.scale * self.scale, all.1 + peak * self.scale);
        }
        all
    }
    /// Громкость голосов, 0–255.
    pub fn levels(&self) -> impl Iterator<Item = u8> {
        self.bus.chips.iter().flat_map(Chip::levels)
    }
}
