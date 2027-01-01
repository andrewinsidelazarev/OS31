//! Преобразования, которые ничего не сжимают, но готовят данные к сжатию. Здесь — обратные.
use crate::{
    flow::Flow,
    lzma::{HALF, Input, Range},
};
use os::{
    Result,
    alloc::vec::Vec,
    codec::{Source, room},
};

/// Каждый байт записан разницей с тем, что стоял на `distance` раньше.
pub struct Delta {
    from: Flow,
    last: [u8; 256],
    at: usize,
    distance: usize,
}
impl Delta {
    pub fn new(from: Flow, distance: usize) -> Delta {
        Delta { from, last: [0; 256], at: 0, distance }
    }
    pub fn read(&mut self, source: &mut Source, to: &mut [u8]) -> Result<usize> {
        let got = self.from.read(source, to)?;
        for byte in &mut to[..got] {
            *byte = byte.wrapping_add(self.last[self.at.wrapping_sub(self.distance) & 255]);
            self.last[self.at & 255] = *byte;
            self.at = self.at.wrapping_add(1);
        }
        Ok(got)
    }
}

/// Адреса в командах CALL и JMP программ для процессоров Intel.
///
/// В самой программе записано, на сколько прыгнуть. Одну и ту же функцию зовут из разных мест, и числа каждый раз разные. Архиватор заменил их
/// адресом, куда прыгают, — теперь они одинаковы и сжимаются. Возвращаем как было.
pub struct X86 {
    from: Flow,
    data: Vec<u8>,
    /// Отдано, готово к отдаче, прочитано.
    at: usize,
    ready: usize,
    have: usize,
    over: bool,
    /// Который байт программы стоит в `data[0]`.
    place: u32,
    /// Были ли в трёх прошлых байтах похожие на команду: по ним архиватор решал, трогать ли число.
    mask: u32,
}
impl X86 {
    pub fn new(from: Flow) -> Result<X86> {
        Ok(X86 { from, data: room(8192)?, at: 0, ready: 0, have: 0, over: false, place: 0, mask: 0 })
    }
    pub fn read(&mut self, source: &mut Source, to: &mut [u8]) -> Result<usize> {
        if self.at == self.ready {
            // Команда из пяти байтов могла попасть на край: её начало ждёт продолжения.
            self.data.copy_within(self.ready..self.have, 0);
            self.place = self.place.wrapping_add(self.ready as u32);
            (self.have, self.at, self.ready) = (self.have - self.ready, 0, 0);
            while self.have < self.data.len() && !self.over {
                let got = self.from.read(source, &mut self.data[self.have..])?;
                self.have += got;
                self.over = got == 0;
            }
            self.ready = turn(&mut self.data[..self.have], self.place, &mut self.mask);
            if self.over {
                self.ready = self.have; // продолжения не будет, и менять там нечего
            }
        }
        let got = to.len().min(self.ready - self.at);
        to[..got].copy_from_slice(&self.data[self.at..][..got]);
        self.at += got;
        Ok(got)
    }
}
/// Вернуть адреса в куске программы; `place` — где он в ней стоит. Ответ — сколько байтов готово: последние четыре могут ждать следующих.
fn turn(data: &mut [u8], place: u32, mask: &mut u32) -> usize {
    // Старший байт числа у настоящих переходов — 0 или 255: программы не бывают больше шестнадцати мегабайт.
    let short = |byte: u8| byte == 0 || byte == 255;
    if data.len() < 5 {
        return 0;
    }
    let limit = data.len() - 4;
    let (mut at, mut last, mut before) = (0usize, usize::MAX, *mask & 7);
    loop {
        // Прошлое число могло зайти и за предел: тогда готово всё вместе с ним.
        at = (at..limit).find(|&at| data[at] & 0xFE == 0xE8).unwrap_or(limit.max(at));
        if at >= limit {
            break;
        }
        let away = at.wrapping_sub(last);
        last = at;
        before = if away > 3 { 0 } else { before << (away - 1) & 7 };
        // Число уже могло попасть внутрь другого, соседнего. Где это неоднозначно, архиватор его не трогал.
        if before != 0 {
            let near = data[at + 4 - [0, 1, 2, 2, 3, 3, 3, 3][before as usize]];
            if !matches!(before, 1 | 2 | 4) || short(near) {
                before = before << 1 & 7 | 1;
                at += 1;
                continue;
            }
        }
        if !short(data[at + 4]) {
            before = before << 1 & 7 | 1;
            at += 1;
            continue;
        }
        let mut target = u32::from_le_bytes([data[at + 1], data[at + 2], data[at + 3], data[at + 4]]);
        let here = place.wrapping_add(at as u32 + 5);
        let away = loop {
            let away = target.wrapping_sub(here);
            if before == 0 {
                break away;
            }
            let index = [0, 1, 2, 2, 3, 3, 3, 3][before as usize] * 8;
            if !short((away >> (24 - index)) as u8) {
                break away;
            }
            target = away ^ ((1 << (32 - index)) - 1);
        };
        // Старший байт — снова 0 или 255, по знаку числа.
        let away = away & 0x01FF_FFFF;
        let away = if away >> 24 != 0 { away | 0xFF00_0000 } else { away };
        data[at + 1..at + 5].copy_from_slice(&away.to_le_bytes());
        at += 5;
    }
    let away = at.wrapping_sub(last);
    *mask = if away > 3 { 0 } else { before << (away - 1) & 7 };
    at
}

/// То же для больших программ, но числа из CALL и JMP лежат отдельно: сама программа, числа CALL, числа JMP и ответы, где число вынуто, а где нет.
pub struct Joined {
    inputs: [Input; 4],
    shares: [u16; 258],
    range: u32,
    code: u32,
    begun: bool,
    /// Который это байт программы и каким был прошлый.
    place: u32,
    last: u8,
    /// Число, которое ещё не отдано, и сколько его байтов осталось.
    number: u32,
    left: u32,
}
impl Joined {
    pub fn new(inputs: [Flow; 4]) -> Result<Joined> {
        let [a, b, c, d] = inputs;
        let inputs = [Input::new(a)?, Input::new(b)?, Input::new(c)?, Input::new(d)?];
        Ok(Joined { inputs, shares: [HALF; 258], range: u32::MAX, code: 0, begun: false, place: 0, last: 0, number: 0, left: 0 })
    }
    pub fn read(&mut self, source: &mut Source, to: &mut [u8]) -> Result<usize> {
        if !self.begun {
            for _ in 0..5 {
                self.code = self.code << 8 | u32::from(self.inputs[3].byte(source)?);
            }
            self.begun = true;
        }
        for (got, to) in to.iter_mut().enumerate() {
            if self.left > 0 {
                *to = self.number as u8;
                (self.number, self.left, self.last) = (self.number >> 8, self.left - 1, *to);
                continue;
            }
            let Some(byte) = self.inputs[0].next(source)? else { return Ok(got) };
            *to = byte;
            self.place = self.place.wrapping_add(1);
            let last = core::mem::replace(&mut self.last, byte);
            // CALL, JMP или один из условных переходов: у тех команда из двух байтов.
            let which = match byte {
                0xE8 => usize::from(last),
                0xE9 => 256,
                0x80..=0x8F if last == 0x0F => 257,
                _ => continue,
            };
            if self.taken(source, which)? {
                let from = &mut self.inputs[if byte == 0xE8 { 1 } else { 2 }];
                let mut target = 0u32;
                for _ in 0..4 {
                    target = target << 8 | u32::from(from.byte(source)?);
                }
                self.place = self.place.wrapping_add(4);
                (self.number, self.left) = (target.wrapping_sub(self.place), 4);
            }
        }
        Ok(to.len())
    }
    /// Вынуто ли число у этого перехода.
    fn taken(&mut self, source: &mut Source, which: usize) -> Result<bool> {
        // За один ответ понадобится самое большее один байт.
        let next = if self.range < 1 << 24 { [self.inputs[3].byte(source)?] } else { [0] };
        let mut range = Range { range: self.range, code: self.code, data: &next, at: 0 };
        let bit = range.bit(&mut self.shares[which]);
        (self.range, self.code) = (range.range, range.code);
        Ok(bit == 1)
    }
}
