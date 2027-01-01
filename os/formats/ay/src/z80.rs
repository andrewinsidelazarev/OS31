//! Z80 — процессор ZX Spectrum и Amstrad CPC. Нужен файлам `.ay`: в них лежит не песня, а кусок самой игры с её проигрывателем,
//! и чтобы услышать музыку, эту программу надо выполнить.
//!
//! Команда Z80 — от одного до четырёх байтов. Первый почти всегда говорит всё сам: старшие два бита — какая это группа, следующие
//! три — какой регистр меняем, последние три — откуда берём. Байты CB, ED, DD и FD — приставки: за ними идут другие наборы команд, а
//! после DD и FD вместо HL работает IX или IY. Время считаем в тактах, как написано в описании процессора: по нему звучит гудок.

use os::alloc::vec::Vec;

/// Куда уходят команды OUT и откуда берут IN.
pub trait Ports {
    /// `clock` — такт внутри кадра.
    fn write(&mut self, clock: u32, port: u16, value: u8);
    fn read(&mut self, port: u16) -> u8;
}

/// Места регистров в `regs`: E, третьего по счёту, здесь нет — по имени его никто не зовёт. Третий бит номера в командах означает «память по адресу HL», а здесь на этом месте — флаги.
const B: usize = 0;
const C: usize = 1;
const D: usize = 2;
const H: usize = 4;
const L: usize = 5;
const F: usize = 6;
const A: usize = 7;

/// Флаги: знак, ноль, перенос из половины байта, чётность или переполнение, «было вычитание», перенос.
const SIGN: u8 = 0x80;
const ZERO: u8 = 0x40;
const HALF: u8 = 0x10;
const EVEN: u8 = 4;
const MINUS: u8 = 2;
const CARRY: u8 = 1;
/// Два бита, о которых описание молчит: в них попадают биты результата.
const COPY: u8 = 0x28;

/// Столько тактов от начала кадра держится просьба прервать программу.
const ASKED: u32 = 32;

/// Что видно со стороны: если за круг программы это не изменилось, она просто ждёт.
#[derive(Clone, Copy, PartialEq)]
struct Look {
    place: u16,
    regs: [u8; 12],
    stack: u16,
    changes: u32,
}
#[derive(Clone)]
pub struct Cpu {
    /// Вся память, 65536 байтов.
    pub memory: Vec<u8>,
    /// B, C, D, E, H, L, флаги, A, IX, IY — по байту, старший первым.
    regs: [u8; 12],
    /// Второй набор: в него уходят командами EX AF и EXX.
    spare: [u8; 8],
    pub place: u16,
    pub stack: u16,
    /// Регистр I: старший байт адреса, по которому лежит адрес обработчика прерываний.
    page: u8,
    refresh: u8,
    mode: u8,
    allowed: bool,
    /// Только что была команда EI: прерывание подождёт ещё одну команду.
    fresh: bool,
    halted: bool,
    /// Просьба прервать ещё не исполнена.
    asked: bool,
    /// Где сейчас в `regs` лежит H: 4 — сам, 8 — IX, 10 — IY.
    pair: usize,
    pub clock: u32,
    /// Сколько раз программа писала в память и работала с портами.
    changes: u32,
    look: Option<Look>,
    /// Программа ходит по кругу и ждёт прерывания.
    idle: bool,
}

fn signs(value: u8) -> u8 {
    value & (SIGN | COPY) | if value == 0 { ZERO } else { 0 }
}
fn even(value: u8) -> u8 {
    if value.count_ones() & 1 == 0 { EVEN } else { 0 }
}

impl Cpu {
    /// Процессор перед началом песни: программа с адреса 0, во всех регистрах — числа из файла.
    pub fn new(memory: Vec<u8>, stack: u16, high: u8, low: u8) -> Cpu {
        let regs = [high, low, high, low, high, low, low, high, high, low, high, low];
        let spare = [high, low, high, low, high, low, low, high];
        Cpu {
            memory,
            regs,
            spare,
            place: 0,
            stack,
            page: 3,
            refresh: 0,
            mode: 0,
            allowed: false,
            fresh: false,
            halted: false,
            asked: false,
            pair: H,
            clock: 0,
            changes: 0,
            look: None,
            idle: false,
        }
    }
    /// Один кадр: программу прервали, и до следующего раза у неё есть `length` тактов.
    pub fn frame(&mut self, length: u32, ports: &mut impl Ports) {
        self.asked = true;
        while self.clock < length {
            self.asked &= self.clock < ASKED;
            if self.asked && self.allowed && !self.fresh {
                self.interrupt();
            } else if (self.halted || core::mem::take(&mut self.idle)) && !self.asked {
                self.clock = length; // до следующего кадра ничего не случится
            } else {
                self.step(ports);
            }
        }
        self.clock -= length;
    }
    fn interrupt(&mut self) {
        (self.asked, self.allowed) = (false, false);
        if core::mem::take(&mut self.halted) {
            self.place = self.place.wrapping_add(1);
        }
        self.push(self.place);
        self.place = 0x38;
        self.clock += 13;
        if self.mode == 2 {
            self.place = self.word(u16::from_be_bytes([self.page, 0xFF]));
            self.clock += 6;
        }
    }

    // ---- Память и регистры ----

    #[inline(always)]
    fn get(&self, at: u16) -> u8 {
        self.memory[usize::from(at)]
    }
    #[inline(always)]
    fn put(&mut self, at: u16, value: u8) {
        self.memory[usize::from(at)] = value;
        self.changes = self.changes.wrapping_add(1);
    }
    fn word(&self, at: u16) -> u16 {
        u16::from_le_bytes([self.get(at), self.get(at.wrapping_add(1))])
    }
    fn put_word(&mut self, at: u16, value: u16) {
        let [low, high] = value.to_le_bytes();
        self.put(at, low);
        self.put(at.wrapping_add(1), high);
    }
    /// Следующий байт программы.
    #[inline(always)]
    fn next(&mut self) -> u8 {
        let byte = self.get(self.place);
        self.place = self.place.wrapping_add(1);
        byte
    }
    fn next_word(&mut self) -> u16 {
        let low = self.next();
        u16::from_le_bytes([low, self.next()])
    }
    fn push(&mut self, value: u16) {
        self.stack = self.stack.wrapping_sub(2);
        self.put_word(self.stack, value);
    }
    fn pop(&mut self) -> u16 {
        let value = self.word(self.stack);
        self.stack = self.stack.wrapping_add(2);
        value
    }
    #[inline(always)]
    fn two(&self, high: usize) -> u16 {
        u16::from_be_bytes([self.regs[high], self.regs[high + 1]])
    }
    #[inline(always)]
    fn set_two(&mut self, high: usize, value: u16) {
        [self.regs[high], self.regs[high + 1]] = value.to_be_bytes();
    }
    /// HL — или IX и IY, если была приставка.
    fn hl(&self) -> u16 {
        self.two(self.pair)
    }
    /// Пара по номеру из команды: BC, DE, HL, SP.
    fn wide(&self, number: u8) -> u16 {
        match number {
            0 => self.two(B),
            1 => self.two(D),
            2 => self.hl(),
            _ => self.stack,
        }
    }
    fn set_wide(&mut self, number: u8, value: u16) {
        match number {
            0 => self.set_two(B, value),
            1 => self.set_two(D, value),
            2 => self.set_two(self.pair, value),
            _ => self.stack = value,
        }
    }
    /// Адрес операнда в памяти: HL — или IX и IY со сдвигом, который стоит в команде.
    fn address(&mut self) -> u16 {
        if self.pair == H {
            return self.two(H);
        }
        self.clock += 8;
        let shift = self.next() as i8;
        self.hl().wrapping_add_signed(shift.into())
    }
    /// Место регистра с этим номером: после приставки H и L — половины IX или IY.
    #[inline(always)]
    fn at(&self, number: u8) -> usize {
        let number = usize::from(number);
        if number == H || number == L { number - H + self.pair } else { number }
    }
    /// Операнд по номеру: регистр или память.
    #[inline(always)]
    fn operand(&mut self, number: u8) -> u8 {
        if usize::from(number) == F {
            self.clock += 3;
            let at = self.address();
            self.get(at)
        } else {
            self.regs[self.at(number)]
        }
    }
    fn flags(&mut self, keep: u8, new: u8) {
        self.regs[F] = self.regs[F] & keep | new;
    }

    // ---- Счёт ----

    fn add(&mut self, value: u8, carry: u8) {
        let a = self.regs[A];
        let sum = u16::from(a) + u16::from(value) + u16::from(carry);
        let result = sum as u8;
        self.regs[A] = result;
        self.regs[F] = signs(result) | (a ^ value ^ result) & HALF | ((a ^ result) & (value ^ result)) >> 5 & EVEN | (sum >> 8) as u8;
    }
    /// Разность и её флаги; A не меняется.
    fn less(&mut self, value: u8, carry: u8) -> u8 {
        let a = self.regs[A];
        let result = a.wrapping_sub(value).wrapping_sub(carry);
        let borrow = u8::from(u16::from(a) < u16::from(value) + u16::from(carry));
        self.regs[F] = signs(result) | (a ^ value ^ result) & HALF | ((a ^ value) & (a ^ result)) >> 5 & EVEN | MINUS | borrow;
        result
    }
    /// Восемь действий над A: их номер стоит в команде.
    fn count(&mut self, action: u8, value: u8) {
        let carry = self.regs[F] & CARRY;
        match action {
            0 => self.add(value, 0),
            1 => self.add(value, carry),
            2 => self.regs[A] = self.less(value, 0),
            3 => self.regs[A] = self.less(value, carry),
            7 => {
                self.less(value, 0);
                self.flags(!COPY, value & COPY);
            }
            _ => {
                let a = self.regs[A];
                let result = [a & value, a ^ value, a | value][usize::from(action - 4)];
                self.regs[A] = result;
                self.regs[F] = signs(result) | even(result) | if action == 4 { HALF } else { 0 };
            }
        }
    }
    /// Прибавить или отнять единицу.
    fn step_by(&mut self, value: u8, down: bool) -> u8 {
        let result = if down { value.wrapping_sub(1) } else { value.wrapping_add(1) };
        let half = result & 15 == if down { 15 } else { 0 };
        let over = result == if down { 0x7F } else { 0x80 };
        self.flags(CARRY, signs(result) | if half { HALF } else { 0 } | if over { EVEN } else { 0 } | if down { MINUS } else { 0 });
        result
    }
    fn add_wide(&mut self, value: u16) {
        let was = self.hl();
        let (result, carry) = was.overflowing_add(value);
        self.set_two(self.pair, result);
        self.flags(SIGN | ZERO | EVEN, (result >> 8) as u8 & COPY | ((was ^ value ^ result) >> 8) as u8 & HALF | u8::from(carry));
    }
    /// ADC HL и SBC HL.
    fn carry_wide(&mut self, value: u16, minus: bool) {
        let (was, carry) = (self.two(H), u16::from(self.regs[F] & CARRY));
        // Вычесть — то же, что прибавить обратное число; переносы при этом перевёрнуты.
        let (value, carry) = if minus { (!value, 1 - carry) } else { (value, carry) };
        let sum = u32::from(was) + u32::from(value) + u32::from(carry);
        let result = sum as u16;
        let turned = if minus { HALF | CARRY | MINUS } else { 0 };
        let high = (result >> 8) as u8;
        let half = ((was ^ value ^ result) >> 8) as u8 & HALF | (sum >> 16) as u8;
        let over = (((was ^ result) & (value ^ result)) >> 13) as u8 & EVEN;
        self.set_two(H, result);
        self.regs[F] = high & (SIGN | COPY) | if result == 0 { ZERO } else { 0 } | (half ^ turned) | over;
    }
    /// Сдвиги: по кругу, через перенос, со знаком, с нулём.
    fn turn(&mut self, action: u8, value: u8) -> u8 {
        let carry = self.regs[F] & CARRY;
        let (result, out) = match action {
            0 => (value.rotate_left(1), value >> 7),
            1 => (value.rotate_right(1), value & 1),
            2 => (value << 1 | carry, value >> 7),
            3 => (value >> 1 | carry << 7, value & 1),
            4 => (value << 1, value >> 7),
            5 => (value >> 1 | value & 0x80, value & 1),
            6 => (value << 1 | 1, value >> 7),
            _ => (value >> 1, value & 1),
        };
        self.regs[F] = signs(result) | even(result) | out;
        result
    }
    /// После сложения десятичных чисел: каждая половина байта — цифра.
    fn decimal(&mut self) {
        let (a, flags) = (self.regs[A], self.regs[F]);
        let mut fix = 0;
        if flags & HALF != 0 || a & 15 > 9 {
            fix = 6;
        }
        let carry = flags & CARRY != 0 || a > 0x99;
        if carry {
            fix |= 0x60;
        }
        let result = if flags & MINUS != 0 { a.wrapping_sub(fix) } else { a.wrapping_add(fix) };
        self.regs[A] = result;
        self.regs[F] = signs(result) | even(result) | (a ^ result) & HALF | flags & MINUS | u8::from(carry);
    }

    // ---- Переходы ----

    /// Условие по номеру из команды: не ноль, ноль, нет переноса, перенос, нечётно, чётно, плюс, минус.
    fn holds(&self, number: u8) -> bool {
        let flag = [ZERO, CARRY, EVEN, SIGN][usize::from(number >> 1)];
        (self.regs[F] & flag != 0) == (number & 1 != 0)
    }
    /// Перейти. Назад — значит, начался новый круг, и если за прошлый не изменилось ничего, программа ждёт прерывания.
    fn jump(&mut self, to: u16) {
        if to < self.place {
            let look = Look { place: to, regs: self.regs, stack: self.stack, changes: self.changes };
            self.idle = self.look == Some(look);
            self.look = Some(look);
        }
        self.place = to;
    }
    fn jump_near(&mut self, take: bool) {
        let shift = self.next() as i8;
        if take {
            self.clock += 5;
            self.jump(self.place.wrapping_add_signed(shift.into()));
        }
    }
    fn call(&mut self, to: u16) {
        self.push(self.place);
        self.place = to;
    }

    // ---- Команды ----

    fn step(&mut self, ports: &mut impl Ports) {
        self.fresh = false;
        self.pair = H;
        self.refresh = self.refresh.wrapping_add(1);
        let mut code = self.next();
        self.clock += 4;
        while code == 0xDD || code == 0xFD {
            self.pair = if code == 0xDD { 8 } else { 10 };
            code = self.next();
            self.clock += 4;
        }
        let (to, from) = (code >> 3 & 7, code & 7);
        match code {
            0x40..=0x7F => self.load(code, to, from),
            0x80..=0xBF => {
                let value = self.operand(from);
                self.count(to, value);
            }
            0x00..=0x3F => self.first(code, to),
            _ => self.last(code, to, ports),
        }
    }
    /// LD: из регистра в регистр, в память или из неё.
    fn load(&mut self, code: u8, to: u8, from: u8) {
        if code == 0x76 {
            self.halted = true;
            self.place = self.place.wrapping_sub(1); // стоит на месте, пока не прервут
        } else if usize::from(to) == F {
            self.clock += 3;
            let at = self.address();
            self.put(at, self.regs[usize::from(from)]);
        } else if usize::from(from) == F {
            self.clock += 3;
            let at = self.address();
            self.regs[usize::from(to)] = self.get(at);
        } else {
            self.regs[self.at(to)] = self.regs[self.at(from)];
        }
    }
    /// Команды 00–3F.
    fn first(&mut self, code: u8, to: u8) {
        let pair = to >> 1;
        match code & 15 {
            0 | 8 => match to {
                0 => {}
                1 => {
                    let (a, spare) = (self.two(F), [self.spare[F], self.spare[A]]);
                    self.set_two(F, u16::from_be_bytes(spare));
                    [self.spare[F], self.spare[A]] = a.to_be_bytes();
                }
                2 => {
                    self.clock += 4;
                    self.regs[B] = self.regs[B].wrapping_sub(1);
                    self.jump_near(self.regs[B] != 0);
                }
                3 => {
                    self.clock += 3;
                    self.jump_near(true);
                }
                _ => {
                    self.clock += 3;
                    self.jump_near(self.holds(to - 4));
                }
            },
            1 => {
                self.clock += 6;
                let value = self.next_word();
                self.set_wide(pair, value);
            }
            9 => {
                self.clock += 7;
                self.add_wide(self.wide(pair));
            }
            2 | 10 => self.far(to),
            3 | 11 => {
                self.clock += 2;
                let step = if code & 8 == 0 { 1 } else { u16::MAX };
                self.set_wide(pair, self.wide(pair).wrapping_add(step));
            }
            4 | 5 | 12 | 13 => {
                let down = code & 1 != 0;
                if usize::from(to) == F {
                    self.clock += 7;
                    let at = self.address();
                    let value = self.step_by(self.get(at), down);
                    self.put(at, value);
                } else {
                    let place = self.at(to);
                    self.regs[place] = self.step_by(self.regs[place], down);
                }
            }
            6 | 14 => {
                self.clock += 3;
                if usize::from(to) == F {
                    self.clock += 3;
                    let was = self.clock;
                    let at = self.address();
                    // Сдвиг и число процессор читает одновременно: на это уходит меньше.
                    self.clock -= if self.clock != was { 3 } else { 0 };
                    let value = self.next();
                    self.put(at, value);
                } else {
                    let place = self.at(to);
                    self.regs[place] = self.next();
                }
            }
            _ => self.quick(to),
        }
    }
    /// LD между A или HL и памятью по адресу из пары или из самой команды.
    fn far(&mut self, to: u8) {
        self.clock += 3;
        let at = match to >> 1 {
            0 => self.two(B),
            1 => self.two(D),
            _ => {
                self.clock += 6;
                self.next_word()
            }
        };
        if to >> 1 == 2 {
            self.clock += 3;
        }
        match to {
            4 => self.put_word(at, self.hl()),
            5 => self.set_two(self.pair, self.word(at)),
            _ if to & 1 == 0 => self.put(at, self.regs[A]),
            _ => self.regs[A] = self.get(at),
        }
    }
    /// Действия над A и флагами в один байт.
    fn quick(&mut self, action: u8) {
        const KEEP: u8 = SIGN | ZERO | EVEN;
        match action {
            0..4 => {
                let keep = self.regs[F] & KEEP;
                self.regs[A] = self.turn(action, self.regs[A]);
                self.flags(COPY | CARRY, keep);
            }
            4 => self.decimal(),
            5 => {
                self.regs[A] = !self.regs[A];
                self.flags(KEEP | CARRY, self.regs[A] & COPY | HALF | MINUS);
            }
            _ => {
                let was = if action == 7 { self.regs[F] & CARRY } else { 0 };
                self.flags(KEEP, self.regs[A] & COPY | was << 4 | (was ^ CARRY));
            }
        }
    }
    /// Команды C0–FF.
    fn last(&mut self, code: u8, to: u8, ports: &mut impl Ports) {
        let pair = to >> 1;
        match (code & 7, to) {
            (0, _) => {
                self.clock += 1;
                if self.holds(to) {
                    self.clock += 6;
                    self.place = self.pop();
                }
            }
            (1, 1) => {
                self.clock += 6;
                self.place = self.pop();
            }
            (1, 3) => {
                for i in B..=L {
                    core::mem::swap(&mut self.regs[i], &mut self.spare[i]);
                }
            }
            (1, 5) => self.place = self.hl(),
            (1, 7) => {
                self.clock += 2;
                self.stack = self.hl();
            }
            (1, _) => {
                self.clock += 6;
                let value = self.pop();
                if pair == 3 { self.set_two(F, value.swap_bytes()) } else { self.set_wide(pair, value) }
            }
            (2, _) => {
                self.clock += 6;
                let at = self.next_word();
                if self.holds(to) {
                    self.jump(at);
                }
            }
            (3, 0) => {
                self.clock += 6;
                let at = self.next_word();
                self.jump(at);
            }
            (3, 1) => self.bits(),
            (3, 2) => {
                self.clock += 7;
                let port = u16::from_be_bytes([self.regs[A], self.next()]);
                self.write_port(ports, port, self.regs[A]);
            }
            (3, 3) => {
                self.clock += 7;
                let port = u16::from_be_bytes([self.regs[A], self.next()]);
                self.regs[A] = self.read_port(ports, port);
            }
            (3, 4) => {
                self.clock += 15;
                let value = self.word(self.stack);
                self.put_word(self.stack, self.hl());
                self.set_two(self.pair, value);
            }
            (3, 5) => {
                let (de, hl) = (self.two(D), self.two(H));
                self.set_two(D, hl);
                self.set_two(H, de);
            }
            (3, _) => (self.allowed, self.fresh) = (to == 7, to == 7),
            (4, _) => {
                self.clock += 6;
                let at = self.next_word();
                if self.holds(to) {
                    self.clock += 7;
                    self.call(at);
                }
            }
            (5, 1) => {
                self.clock += 13;
                let at = self.next_word();
                self.call(at);
            }
            (5, 5) => self.more(ports),
            (5, _) => {
                self.clock += 7;
                let value = if pair == 3 { self.two(F).swap_bytes() } else { self.wide(pair) };
                self.push(value);
            }
            (6, _) => {
                self.clock += 3;
                let value = self.next();
                self.count(to, value);
            }
            _ => {
                self.clock += 7;
                self.call(u16::from(code & 0x38));
            }
        }
    }
    fn write_port(&mut self, ports: &mut impl Ports, port: u16, value: u8) {
        self.changes = self.changes.wrapping_add(1);
        ports.write(self.clock, port, value);
    }
    fn read_port(&mut self, ports: &mut impl Ports, port: u16) -> u8 {
        self.changes = self.changes.wrapping_add(1);
        ports.read(port)
    }
    /// Приставка CB: сдвиги, проверка, сброс и установка бита.
    fn bits(&mut self) {
        let far = self.pair != H;
        let at = if far { Some(self.address()) } else { None };
        let code = self.next();
        self.clock += if far { 0 } else { 4 }; // время этого байта уже посчитано вместе со сдвигом
        let (bit, from) = (code >> 3 & 7, code & 7);
        let at = at.or_else(|| (usize::from(from) == F).then(|| self.two(H)));
        let value = at.map_or(self.regs[usize::from(from)], |at| self.get(at));
        if at.is_some() {
            self.clock += 4;
        }
        if code >> 6 == 1 {
            let set = value & 1 << bit;
            let copy = at.filter(|_| far).map_or(value, |at| (at >> 8) as u8) & COPY;
            self.flags(CARRY, HALF | set & SIGN | copy | if set == 0 { ZERO | EVEN } else { 0 });
            return;
        }
        let result = match code >> 6 {
            0 => self.turn(bit, value),
            2 => value & !(1 << bit),
            _ => value | 1 << bit,
        };
        if let Some(at) = at {
            self.clock += 3;
            self.put(at, result);
        }
        if usize::from(from) != F {
            self.regs[usize::from(from)] = result; // с IX и IY результат уходит и в память, и в регистр
        }
    }
    /// Приставка ED: порты, шестнадцатибитный счёт, пересылка кусков памяти.
    fn more(&mut self, ports: &mut impl Ports) {
        self.pair = H; // IX и IY этому набору не нужны
        let code = self.next();
        self.clock += 4;
        let (to, pair) = (code >> 3 & 7, code >> 4 & 3);
        match (code >> 6, code & 7) {
            (1, 0) => {
                self.clock += 4;
                let value = self.read_port(ports, self.two(B));
                if usize::from(to) != F {
                    self.regs[usize::from(to)] = value;
                }
                self.flags(CARRY, signs(value) | even(value));
            }
            (1, 1) => {
                self.clock += 4;
                let value = if usize::from(to) == F { 0 } else { self.regs[usize::from(to)] };
                self.write_port(ports, self.two(B), value);
            }
            (1, 2) => {
                self.clock += 7;
                self.carry_wide(self.wide(pair), code & 8 == 0);
            }
            (1, 3) => {
                self.clock += 12;
                let at = self.next_word();
                if code & 8 == 0 { self.put_word(at, self.wide(pair)) } else { self.set_wide(pair, self.word(at)) }
            }
            (1, 4) => {
                let value = core::mem::take(&mut self.regs[A]);
                self.regs[A] = self.less(value, 0);
            }
            (1, 5) => {
                self.clock += 6;
                self.place = self.pop();
            }
            (1, 6) => self.mode = [0, 0, 1, 2][usize::from(to & 3)],
            (1, _) => self.rare(to),
            (2, 0..4) if to >= 4 => self.block(code, to, ports),
            _ => {}
        }
    }
    fn rare(&mut self, action: u8) {
        match action {
            0 | 1 => {
                self.clock += 1;
                *(if action == 0 { &mut self.page } else { &mut self.refresh }) = self.regs[A];
            }
            2 | 3 => {
                self.clock += 1;
                let value = if action == 2 { self.page } else { self.refresh };
                self.regs[A] = value;
                self.flags(CARRY, signs(value) | if self.allowed { EVEN } else { 0 });
            }
            4 | 5 => {
                // Повернуть три цифры: две в памяти и младшую в A.
                self.clock += 10;
                let (at, a) = (self.two(H), self.regs[A]);
                let value = self.get(at);
                let (memory, digit) = if action == 4 { (value >> 4 | a << 4, value & 15) } else { (value << 4 | a & 15, value >> 4) };
                self.put(at, memory);
                self.regs[A] = a & 0xF0 | digit;
                self.flags(CARRY, signs(self.regs[A]) | even(self.regs[A]));
            }
            _ => {}
        }
    }
    /// Команды, которые идут по памяти: переслать, сравнить, прочитать из порта, записать в порт. С повтором они выполняются
    /// снова и снова, пока счётчик не дойдёт до нуля.
    fn block(&mut self, code: u8, to: u8, ports: &mut impl Ports) {
        self.clock += 8;
        let step = if to & 1 == 0 { 1 } else { u16::MAX };
        let at = self.two(H);
        let moved = at.wrapping_add(step);
        let again = match code & 3 {
            0 | 1 => {
                let value = self.get(at);
                let left = self.two(B).wrapping_sub(1);
                self.set_two(B, left);
                let more = if left != 0 { EVEN } else { 0 };
                if code & 1 == 0 {
                    let to = self.two(D);
                    self.put(to, value);
                    self.set_two(D, to.wrapping_add(step));
                    let sum = value.wrapping_add(self.regs[A]);
                    self.flags(SIGN | ZERO | CARRY, more | sum & 8 | (sum & 2) << 4);
                    left != 0
                } else {
                    let result = self.regs[A].wrapping_sub(value);
                    let half = (self.regs[A] ^ value ^ result) & HALF;
                    let sum = result.wrapping_sub(half >> 4);
                    self.flags(CARRY, signs(result) & !COPY | half | MINUS | more | sum & 8 | (sum & 2) << 4);
                    left != 0 && result != 0
                }
            }
            kind => {
                let (value, sum);
                if kind == 2 {
                    value = self.read_port(ports, self.two(B));
                    self.put(at, value);
                    self.regs[B] = self.regs[B].wrapping_sub(1);
                    sum = u16::from(value) + u16::from(self.regs[C].wrapping_add(step as u8));
                } else {
                    value = self.get(at);
                    self.regs[B] = self.regs[B].wrapping_sub(1);
                    self.write_port(ports, self.two(B), value);
                    sum = u16::from(value) + (moved & 0xFF);
                }
                let left = self.regs[B];
                self.regs[F] = signs(left) | value >> 6 & MINUS | if sum > 255 { HALF | CARRY } else { 0 } | even(sum as u8 & 7 ^ left);
                left != 0
            }
        };
        self.set_two(H, moved);
        if again && to >= 6 {
            self.clock += 5;
            self.place = self.place.wrapping_sub(2);
        }
    }
}
