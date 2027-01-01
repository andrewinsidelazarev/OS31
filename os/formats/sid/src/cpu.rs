//! Процессор 6510: тот же 6502, что в Apple II и NES. Песня для Commodore 64 — программа для него.
//!
//! УСТРОЙСТВО КОДА КОМАНДЫ. Почти у всех команд биты кода значат одно и то же: `aaabbbcc`. `cc` — род команд, `bbb` — откуда брать число,
//! `aaa` — что с ним делать. Поэтому двести пятьдесят шесть команд уместились в четыре небольшие таблицы ниже. Комбинации, про которые Commodore
//! молчала (`cc` = 3 — «сделать сразу обе команды»), процессор тоже выполняет, и песни этим пользуются: такие команды здесь тоже есть.
//!
//! ТАКТЫ. От них зависит темп песни и высота записанного звука, поэтому каждая команда возвращает, сколько тактов она заняла.
use crate::c64::Bus;

/// Флаги состояния.
const N: u8 = 0x80; // минус
const V: u8 = 0x40; // переполнение знака
const ALWAYS: u8 = 0x20;
const B: u8 = 0x10; // в стеке: флаги записала команда, а не прерывание
const D: u8 = 0x08; // двоично-десятичный счёт
const I: u8 = 0x04; // прерывания запрещены
const Z: u8 = 0x02; // ноль
const C: u8 = 0x01; // перенос

/// Чем кончилась команда.
pub enum Step {
    /// Заняла столько тактов.
    Ran(u32),
    /// Программа вернулась туда, откуда её позвали: возвращаться больше некуда.
    Over,
}

#[derive(Clone)]
pub struct Cpu {
    pub pc: u16,
    pub a: u8,
    x: u8,
    y: u8,
    sp: u8,
    flags: u8,
    /// Основная программа уже вернулась: дальше работают одни прерывания.
    returned: bool,
}

impl Cpu {
    pub fn new(start: u16) -> Cpu {
        Cpu { pc: start, a: 0, x: 0, y: 0, sp: 0xFF, flags: I, returned: false }
    }
    /// Позвать подпрограмму заново, с пустым стеком.
    pub fn call(&mut self, start: u16) {
        *self = Cpu { returned: self.returned, ..Cpu::new(start) };
    }
    pub fn listens(&self) -> bool {
        self.flags & I == 0
    }
    /// Прерывание: запомнить, где были, и перейти к обработчику, адрес которого лежит по `vector`.
    pub fn interrupt(&mut self, bus: &mut Bus, vector: u16) {
        self.enter(bus, vector, self.pc, 0);
    }
    fn enter(&mut self, bus: &mut Bus, vector: u16, back: u16, mark: u8) {
        let [low, high] = back.to_le_bytes();
        for byte in [high, low, self.flags | ALWAYS | mark] {
            self.push(bus, byte);
        }
        self.flags |= I;
        self.pc = bus.word(vector, vector + 1);
    }

    fn push(&mut self, bus: &mut Bus, value: u8) {
        bus.ram[0x100 + usize::from(self.sp)] = value;
        self.sp = self.sp.wrapping_sub(1);
    }
    fn pop(&mut self, bus: &Bus) -> u8 {
        self.sp = self.sp.wrapping_add(1);
        bus.ram[0x100 + usize::from(self.sp)]
    }
    fn pop_word(&mut self, bus: &Bus) -> u16 {
        u16::from_le_bytes([self.pop(bus), self.pop(bus)])
    }

    fn flag(&mut self, flag: u8, on: bool) {
        self.flags = if on { self.flags | flag } else { self.flags & !flag };
    }
    fn carry(&self) -> u8 {
        self.flags & C
    }
    /// Флаги N и Z — по числу; само число возвращаем.
    fn sign(&mut self, value: u8) -> u8 {
        self.flags = self.flags & !(N | Z) | value & N | if value == 0 { Z } else { 0 };
        value
    }

    /// Следующий байт программы.
    fn byte(&mut self, bus: &mut Bus) -> u8 {
        let value = bus.read(self.pc);
        self.pc = self.pc.wrapping_add(1);
        value
    }
    /// Откуда берётся число: `mode` — биты `bbb`. `y` — индекс здесь Y, а не X. Ответ — адрес, такты для чтения и перешёл ли адрес на
    /// соседнюю страницу памяти: тогда процессор тратит лишний такт.
    #[inline(always)]
    fn address(&mut self, bus: &mut Bus, mode: u8, y: bool) -> (u16, u32, bool) {
        let index = if y { self.y } else { self.x };
        let far = |low: u8, high: u8, index: u8| {
            let (low, crossed) = low.overflowing_add(index);
            (u16::from_le_bytes([low, high.wrapping_add(crossed.into())]), 4 + u32::from(crossed), crossed)
        };
        match mode {
            // Само число стоит в программе.
            2 => {
                let at = self.pc;
                self.pc = at.wrapping_add(1);
                (at, 2, false)
            }
            // Нулевая страница: первые 256 байтов памяти, адрес — один байт.
            1 => (self.byte(bus).into(), 3, false),
            5 => (self.byte(bus).wrapping_add(index).into(), 4, false),
            3 => {
                let low = self.byte(bus);
                (u16::from_le_bytes([low, self.byte(bus)]), 4, false)
            }
            6 | 7 => {
                let low = self.byte(bus);
                far(low, self.byte(bus), index)
            }
            // Адрес сам лежит в нулевой странице.
            0 => {
                let at = self.byte(bus).wrapping_add(self.x);
                (bus.word(at.into(), at.wrapping_add(1).into()), 6, false)
            }
            _ => {
                let at = self.byte(bus);
                let [low, high] = bus.word(at.into(), at.wrapping_add(1).into()).to_le_bytes();
                let (at, time, crossed) = far(low, high, self.y);
                (at, time + 1, crossed)
            }
        }
    }

    /// Сложение с переносом.
    fn add(&mut self, value: u8) {
        let (a, m, carry) = (u32::from(self.a), u32::from(value), u32::from(self.carry()));
        let sum = a + m + carry;
        self.sign(sum as u8);
        if self.flags & D == 0 {
            self.flag(V, !(a ^ m) & (a ^ sum) & 0x80 != 0);
            self.flag(C, sum > 0xFF);
            self.a = sum as u8;
        } else {
            // Каждые четыре бита — десятичная цифра. Флаги N и V процессор берёт с полпути.
            let mut low = (a & 15) + (m & 15) + carry;
            if low > 9 {
                low = ((low + 6) & 15) + 16;
            }
            let mut sum = (a & 0xF0) + (m & 0xF0) + low;
            self.flag(N, sum & 0x80 != 0);
            self.flag(V, !(a ^ m) & (a ^ sum) & 0x80 != 0);
            if sum >= 0xA0 {
                sum += 0x60;
            }
            self.flag(C, sum > 0xFF);
            self.a = sum as u8;
        }
    }
    /// Вычитание с заёмом.
    fn subtract(&mut self, value: u8) {
        let (a, borrow) = (self.a, 1 - self.carry());
        if self.flags & D == 0 {
            return self.add(!value); // вычесть — то же, что прибавить обратное число
        }
        self.flags &= !D;
        self.add(!value); // флаги — как в двоичном счёте
        self.flags |= D;
        let mut low = i32::from(a & 15) - i32::from(value & 15) - i32::from(borrow);
        if low < 0 {
            low = ((low - 6) & 15) - 16;
        }
        let sum = i32::from(a & 0xF0) - i32::from(value & 0xF0) + low;
        self.a = if sum < 0 { sum - 0x60 } else { sum } as u8;
    }
    fn compare(&mut self, with: u8, value: u8) {
        self.flag(C, with >= value);
        self.sign(with.wrapping_sub(value));
    }
    /// Сдвиги и счёт на единицу: действия `aaa` рода 2.
    fn change(&mut self, what: u8, value: u8) -> u8 {
        let (carry, out) = (self.carry(), if what < 2 { value >> 7 } else { value & 1 });
        let new = match what {
            0 => value << 1,
            1 => value << 1 | carry,
            2 => value >> 1,
            3 => value >> 1 | carry << 7,
            6 => value.wrapping_sub(1),
            _ => value.wrapping_add(1),
        };
        if what < 4 {
            self.flag(C, out != 0);
        }
        self.sign(new)
    }
    /// Действия `aaa` рода 1, кроме записи: в них участвует A.
    fn count(&mut self, what: u8, value: u8) {
        match what {
            0 => self.a = self.sign(self.a | value),
            1 => self.a = self.sign(self.a & value),
            2 => self.a = self.sign(self.a ^ value),
            3 => self.add(value),
            5 => self.a = self.sign(value),
            6 => self.compare(self.a, value),
            _ => self.subtract(value),
        }
    }

    /// Выполнить одну команду.
    pub fn step(&mut self, bus: &mut Bus) -> Step {
        let start = self.pc;
        let op = self.byte(bus);
        let (what, mode) = (op >> 5, op >> 2 & 7);
        Step::Ran(match op & 3 {
            0 => match self.control(bus, start, op) {
                Some(time) => time,
                None => return Step::Over,
            },
            1 => {
                let (at, time, crossed) = self.address(bus, mode, mode == 6);
                if what == 4 {
                    if mode != 2 {
                        bus.store(at, self.a);
                    }
                    // Запись с индексом всегда идёт дольше: процессор не угадывает страницу.
                    time + u32::from(matches!(mode, 4 | 6 | 7) && !crossed)
                } else {
                    let value = bus.read(at);
                    self.count(what, value);
                    time
                }
            }
            2 => match mode {
                // Команды, на которых процессор зависает до сброса.
                4 => return self.stuck(start),
                0 if what < 4 => return self.stuck(start),
                2 => {
                    match what {
                        4 => self.a = self.sign(self.x),
                        5 => self.x = self.sign(self.a),
                        6 => self.x = self.change(6, self.x),
                        7 => {}
                        _ => self.a = self.change(what, self.a),
                    }
                    2
                }
                6 => {
                    match what {
                        4 => self.sp = self.x,
                        5 => self.x = self.sign(self.sp),
                        _ => {}
                    }
                    2
                }
                _ => {
                    // У этого рода число в программе — при нулевом `bbb`.
                    let (at, time, crossed) = self.address(bus, if mode == 0 { 2 } else { mode }, matches!(what, 4 | 5));
                    match (what, mode) {
                        (5, _) => {
                            let value = bus.read(at);
                            self.x = self.sign(value);
                            time
                        }
                        (_, 0) => time, // число прочли и забыли
                        (4, 7) => {
                            self.store_odd(bus, at, crossed, self.x);
                            5
                        }
                        (4, _) => {
                            bus.store(at, self.x);
                            time
                        }
                        _ => {
                            let value = bus.read(at);
                            let new = self.change(what, value);
                            bus.modify(at, new);
                            // Прочитать, посчитать и записать обратно — ещё два такта.
                            time + 2 + u32::from(mode == 7 && !crossed)
                        }
                    }
                }
            },
            _ => self.pair(bus, what, mode),
        })
    }
    /// Процессор завис: песня дальше не пойдёт.
    fn stuck(&mut self, start: u16) -> Step {
        self.pc = start;
        Step::Over
    }

    /// Род 0: переходы, стек, флаги и команды с Y.
    fn control(&mut self, bus: &mut Bus, start: u16, op: u8) -> Option<u32> {
        let (what, mode) = (op >> 5, op >> 2 & 7);
        Some(match (mode, what) {
            (0, 0) => {
                self.enter(bus, 0xFFFE, start.wrapping_add(2), B);
                7
            }
            (0, 1) => {
                let low = self.byte(bus);
                let [back_low, back_high] = self.pc.to_le_bytes();
                self.push(bus, back_high);
                self.push(bus, back_low);
                self.pc = u16::from_le_bytes([low, bus.read(self.pc)]);
                6
            }
            (0, 2) => {
                bus.read(self.pc); // байт за командой процессор читает всегда: песни ставят RTI перед регистром, который надо прочесть
                self.flags = self.pop(bus) & !(B | ALWAYS);
                self.pc = self.pop_word(bus);
                if self.returned && self.sp == 0xFF {
                    return None;
                }
                6
            }
            (0, 3) => {
                if self.sp == 0xFF {
                    self.returned = true;
                    self.pc = start;
                    return None;
                }
                self.pc = self.pop_word(bus).wrapping_add(1);
                6
            }
            (2, _) => {
                match what {
                    0 => self.push(bus, self.flags | B | ALWAYS),
                    1 => self.flags = self.pop(bus) & !(B | ALWAYS),
                    2 => self.push(bus, self.a),
                    3 => {
                        let value = self.pop(bus);
                        self.a = self.sign(value);
                    }
                    4 => self.y = self.change(6, self.y),
                    5 => self.y = self.sign(self.a),
                    6 => self.y = self.change(7, self.y),
                    _ => self.x = self.change(7, self.x),
                }
                [3, 4, 3, 4, 2, 2, 2, 2][usize::from(what)]
            }
            (4, _) => {
                // Переход по условию: какой флаг смотреть — в старших битах, какой он должен быть — в следующем.
                let far = self.byte(bus) as i8;
                if (self.flags & [N, V, C, Z][usize::from(op >> 6)] != 0) != (op & 0x20 != 0) {
                    return Some(2);
                }
                let from = self.pc;
                self.pc = from.wrapping_add_signed(far.into());
                3 + u32::from(from >> 8 != self.pc >> 8)
            }
            (6, _) => {
                match what {
                    0 | 1 => self.flag(C, what == 1),
                    2 | 3 => self.flag(I, what == 3),
                    4 => self.a = self.sign(self.y),
                    5 => self.flag(V, false),
                    _ => self.flag(D, what == 7),
                }
                2
            }
            (3, 2) => {
                let low = self.byte(bus);
                let high = bus.read(self.pc);
                self.pc = bus.jump(start, u16::from_le_bytes([low, high]));
                3
            }
            (3, 3) => {
                let low = self.byte(bus);
                let high = self.byte(bus);
                // Старший байт процессор берёт с той же страницы, даже если она кончилась.
                self.pc = bus.word(u16::from_le_bytes([low, high]), u16::from_le_bytes([low.wrapping_add(1), high]));
                5
            }
            _ => {
                let (at, time, crossed) = self.address(bus, if mode == 0 { 2 } else { mode }, false);
                match what {
                    4 => match mode {
                        0 => {}
                        7 => {
                            self.store_odd(bus, at, crossed, self.y);
                            return Some(5);
                        }
                        _ => bus.store(at, self.y),
                    },
                    5 => {
                        let value = bus.read(at);
                        self.y = self.sign(value);
                    }
                    1 if matches!(mode, 1 | 3) => {
                        let value = bus.read(at);
                        self.flags = self.flags & !(N | V | Z) | value & (N | V);
                        self.flag(Z, self.a & value == 0);
                    }
                    6 | 7 if matches!(mode, 0 | 1 | 3) => {
                        let value = bus.read(at);
                        self.compare(if what == 6 { self.y } else { self.x }, value);
                    }
                    _ => {} // прочитать и забыть
                }
                time
            }
        })
    }

    /// Род 3: команды родов 1 и 2 сразу. В описании процессора их нет.
    fn pair(&mut self, bus: &mut Bus, what: u8, mode: u8) -> u32 {
        let (at, time, crossed) = self.address(bus, mode, matches!(mode, 6) || matches!(what, 4 | 5));
        match (what, mode) {
            (4, 4 | 7) => {
                self.store_odd(bus, at, crossed, self.a & self.x);
                return if mode == 4 { 6 } else { 5 };
            }
            (4, 6) => {
                self.sp = self.a & self.x;
                self.store_odd(bus, at, crossed, self.sp);
                return 5;
            }
            (4, 0 | 1 | 3 | 5) => {
                bus.store(at, self.a & self.x);
                return time;
            }
            _ => {}
        }
        let value = bus.read(at);
        match (what, mode) {
            (0 | 1, 2) => {
                self.count(1, value);
                self.flag(C, self.a & N != 0);
            }
            (2, 2) => self.a = self.change(2, self.a & value),
            (3, 2) => {
                let both = self.a & value;
                self.a = self.change(3, both);
                self.flag(C, both & 0x80 != 0);
                self.flag(V, (self.a ^ both) & 0x40 != 0);
            }
            (4, _) => self.a = self.sign(self.x & value),
            (5, 6) => {
                self.sp &= value;
                (self.a, self.x) = (self.sp, self.sp);
                self.sign(self.sp);
            }
            (5, _) => {
                self.count(5, value);
                self.x = value;
            }
            (6, 2) => {
                let both = self.a & self.x;
                self.compare(both, value);
                self.x = both.wrapping_sub(value);
            }
            (7, 2) => self.subtract(value),
            _ => {
                let new = self.change(what, value);
                bus.modify(at, new);
                self.count(what, new);
                return time + 2 + u32::from(matches!(mode, 4 | 6 | 7) && !crossed);
            }
        }
        time
    }
    /// Записи, на которых процессор ошибается: в число подмешан старший байт адреса.
    fn store_odd(&mut self, bus: &mut Bus, at: u16, crossed: bool, value: u8) {
        let high = (at >> 8) as u8;
        bus.store(at, value & if crossed { high } else { high.wrapping_add(1) });
    }
}
