//! LZMA и LZMA2.
//!
//! LZMA пишет файл знаками двух видов: «вот новый байт» и «повтори столько-то байтов, которые были на столько-то раньше». Каждый знак разложен на
//! вопросы «да или нет», и на каждый заведён счётчик: как часто здесь отвечали «нет». Чем увереннее счётчик, тем меньше места занимает ответ —
//! гораздо меньше одного разряда. Всю цепочку ответов хранит одно длинное число; его читает `Range`.
//!
//! LZMA2 — тот же LZMA, нарезанный на части. У каждой короткий заголовок: сколько в ней байтов, начинать ли счётчики заново. Части, которые не
//! сжались, лежат как есть.
use crate::flow::Flow;
use os::{
    Error, Result,
    alloc::vec::Vec,
    codec::{Source, room},
};

const CHUNK: usize = 16384;
/// Столько сжатых байтов держим в запасе перед каждым знаком. Самому длинному нужно двадцать.
const LOW: usize = 64;

/// Сжатые байты другого потока, которые уже в памяти.
pub struct Input {
    from: Flow,
    /// За последним байтом всегда стоят нули, `LOW` штук: чтение чуть дальше конца безвредно, а что оно было, видно по `at`.
    data: Vec<u8>,
    at: usize,
    have: usize,
    /// Сколько байтов уже прочитано и выброшено из `data`.
    passed: u64,
    over: bool,
}
impl Input {
    pub fn new(from: Flow) -> Result<Input> {
        Ok(Input { from, data: room(CHUNK + LOW)?, at: 0, have: 0, passed: 0, over: false })
    }
    /// Чтобы впереди было не меньше `LOW` байтов — или все, что остались.
    pub fn fill(&mut self, source: &mut Source) -> Result {
        if self.over || self.have.saturating_sub(self.at) >= LOW {
            return Ok(());
        }
        self.data.copy_within(self.at..self.have, 0);
        self.passed += self.at as u64;
        (self.have, self.at) = (self.have - self.at, 0);
        while self.have < LOW && !self.over {
            let got = self.from.read(source, &mut self.data[self.have..CHUNK])?;
            self.have += got;
            self.over = got == 0;
        }
        self.data[self.have..].fill(0);
        Ok(())
    }
    /// Следующий байт, если он есть.
    pub fn next(&mut self, source: &mut Source) -> Result<Option<u8>> {
        if self.at == self.have {
            self.fill(source)?;
        }
        if self.at == self.have {
            return Ok(None);
        }
        self.at += 1;
        Ok(Some(self.data[self.at - 1]))
    }
    /// Байт, без которого нельзя.
    pub fn byte(&mut self, source: &mut Source) -> Result<u8> {
        self.next(source)?.ok_or(Error::BAD_VALUE)
    }
    fn place(&self) -> u64 {
        self.passed + self.at as u64
    }
}

/// Счётчик: какая доля ответов — «нет», из 2048. Поначалу поровну.
pub const HALF: u16 = 1024;

/// Длинное число, в котором записаны ответы.
pub struct Range<'d> {
    pub range: u32,
    pub code: u32,
    pub data: &'d [u8],
    pub at: usize,
}
impl Range<'_> {
    #[inline(always)]
    fn more(&mut self) {
        if self.range < 1 << 24 {
            self.range <<= 8;
            self.code = self.code << 8 | u32::from(self.data.get(self.at).copied().unwrap_or(0));
            self.at += 1;
        }
    }
    /// Один ответ. Счётчик сдвигается к нему на 1/32.
    #[inline(always)]
    pub fn bit(&mut self, share: &mut u16) -> usize {
        self.more();
        let border = (self.range >> 11) * u32::from(*share);
        if self.code < border {
            self.range = border;
            *share += (2048 - *share) >> 5;
            0
        } else {
            self.range -= border;
            self.code -= border;
            *share -= *share >> 5;
            1
        }
    }
    /// Число из `bits` ответов, старший — первый. Свой счётчик у каждого начала числа.
    #[inline(always)]
    fn tree(&mut self, shares: &mut [u16], bits: u32) -> usize {
        let mut value = 1;
        for _ in 0..bits {
            value = value << 1 | self.bit(&mut shares[value]);
        }
        value - (1 << bits)
    }
    /// То же, но младший — первый.
    #[inline(always)]
    fn back(&mut self, shares: &mut [u16], bits: u32) -> u32 {
        let (mut value, mut place) = (0, 1);
        for i in 0..bits {
            let bit = self.bit(&mut shares[place]);
            place = place << 1 | bit;
            value |= (bit as u32) << i;
        }
        value
    }
    /// Разряды, о которых счётчики ничего не знают: «да» и «нет» поровну.
    #[inline(always)]
    fn plain(&mut self, bits: u32) -> u32 {
        let mut value = 0;
        for _ in 0..bits {
            self.more();
            self.range >>= 1;
            let yes = self.code >= self.range;
            if yes {
                self.code -= self.range;
            }
            value = value << 1 | u32::from(yes);
        }
        value
    }
    /// Длина повтора без двух: короче двух его не пишут.
    #[inline(always)]
    fn length(&mut self, shares: &mut [u16], place: usize) -> usize {
        if self.bit(&mut shares[0]) == 0 {
            self.tree(&mut shares[2 + (place << 3)..][..8], 3)
        } else if self.bit(&mut shares[1]) == 0 {
            8 + self.tree(&mut shares[130 + (place << 3)..][..8], 3)
        } else {
            16 + self.tree(&mut shares[258..][..256], 8)
        }
    }
}

/// Где в общем списке счётчики каждого вопроса.
const MATCH: usize = 0; // повтор или новый байт
const REP: usize = 192; // повтор на одно из четырёх последних расстояний
const REP_0: usize = 204; // … не на самое последнее
const REP_1: usize = 216;
const REP_2: usize = 228;
const LONG: usize = 240; // … на последнее, но не один байт
const SLOT: usize = 432; // насколько далеко, примерно
const NEAR: usize = 688; // младшие разряды небольших расстояний
const ALIGN: usize = 816; // четыре младших разряда больших
const LENGTH: usize = 832;
const LENGTH_REP: usize = 1346;
const LETTER: usize = 1860; // новый байт: по 768 на каждый набор

pub struct Lzma {
    input: Input,
    /// Последние распакованные байты по кругу: на них ссылаются повторы.
    window: Vec<u8>,
    at: usize,
    /// На сколько байтов назад уже можно ссылаться.
    filled: usize,
    /// Который это байт: от его номера зависит выбор счётчиков.
    count: usize,
    shares: Vec<u16>,
    /// Сколько старших разрядов прошлого байта и младших разрядов номера выбирают набор для нового байта; маска номера — для остального.
    letter: (u32, usize),
    place: usize,
    range: u32,
    code: u32,
    /// Какими были последние знаки: от нуля до одиннадцати.
    state: usize,
    /// Четыре последних расстояния, без единицы.
    reps: [u32; 4],
    /// Сколько ещё повторить: повтор не поместился в прошлую порцию.
    again: usize,
    how: How,
    /// Число `code` ещё не начато.
    fresh: bool,
    ended: bool,
}
/// Чем поток нарезан.
#[derive(Clone, Copy)]
enum How {
    /// LZMA — одним куском.
    One,
    /// LZMA2: сколько байтов осталось в части, лежит ли она как есть, где в сжатых байтах её конец. Названы ли уже настройки.
    Two { left: usize, plain: bool, end: u64, ready: bool },
}

impl Lzma {
    fn new(input: Flow, dictionary: u64, size: u64, sets: u32, how: How) -> Result<Lzma> {
        // Дальше словаря не ссылаются, но и дальше начала — тоже: небольшой связке хватит окна с неё саму.
        let window = usize::try_from(dictionary.max(4096).min(size.max(1))).map_err(|_| Error::TOO_BIG)?;
        let mut shares = room::<u16>(LETTER + (0x300 << sets))?;
        shares.fill(HALF);
        Ok(Lzma {
            input: Input::new(input)?,
            window: room(window)?,
            at: 0,
            filled: 0,
            count: 0,
            shares,
            letter: (0, 0),
            place: 0,
            range: 0,
            code: 0,
            state: 0,
            reps: [0; 4],
            again: 0,
            how,
            fresh: true,
            ended: false,
        })
    }
    pub fn one(input: Flow, about: &[u8; 5], size: u64) -> Result<Lzma> {
        let &[how, a, b, c, d] = about;
        let (letter, place) = modes(how)?;
        let sets = letter.0 + letter.1.count_ones();
        let dictionary = u32::from_le_bytes([a, b, c, d]).into();
        Ok(Lzma { letter, place, ..Lzma::new(input, dictionary, size, sets, How::One)? })
    }
    pub fn two(input: Flow, dictionary: u8, size: u64) -> Result<Lzma> {
        let dictionary = match u32::from(dictionary) {
            40 => u64::from(u32::MAX),
            step @ 0..40 => u64::from(2 | step & 1) << (step / 2 + 11),
            _ => return Err(Error::BAD_VALUE),
        };
        Lzma::new(input, dictionary, size, 4, How::Two { left: 0, plain: false, end: 0, ready: false })
    }
    fn reset(&mut self) {
        self.shares.fill(HALF);
        (self.state, self.reps) = (0, [0; 4]);
    }
    /// Первые пять байтов сжатого: ноль и начало числа.
    fn begin(&mut self, source: &mut Source) -> Result {
        if self.input.byte(source)? != 0 {
            return Err(Error::BAD_VALUE);
        }
        self.code = 0;
        for _ in 0..4 {
            self.code = self.code << 8 | u32::from(self.input.byte(source)?);
        }
        (self.range, self.fresh) = (u32::MAX, false);
        Ok(())
    }
    /// Заголовок следующей части LZMA2.
    fn part(&mut self, source: &mut Source) -> Result {
        let mark = self.input.byte(source)?;
        let mut two = || -> Result<usize> { Ok(usize::from(self.input.byte(source)?) << 8 | usize::from(self.input.byte(source)?)) };
        let How::Two { ready, .. } = self.how else { return Err(Error::BAD_VALUE) };
        match mark {
            0 => self.ended = true,
            1 | 2 => {
                let left = two()? + 1;
                if mark == 1 {
                    (self.filled, self.count) = (0, 0);
                }
                // Счётчики после неё начинают заново, а настройки остаются.
                self.how = How::Two { left, plain: true, end: 0, ready };
            }
            0x80.. => {
                let left = (usize::from(mark & 0x1F) << 16 | two()?) + 1;
                let packed = two()? + 1;
                let level = mark >> 5 & 3;
                if level >= 2 {
                    (self.letter, self.place) = modes(self.input.byte(source)?)?;
                    if self.letter.0 + self.letter.1.count_ones() > 4 {
                        return Err(Error::BAD_VALUE);
                    }
                } else if !ready {
                    return Err(Error::BAD_VALUE);
                }
                if level == 3 {
                    (self.filled, self.count) = (0, 0);
                }
                if level >= 1 {
                    self.reset();
                }
                let end = self.input.place() + packed as u64;
                self.begin(source)?;
                self.how = How::Two { left, plain: false, end, ready: true };
            }
            _ => return Err(Error::BAD_VALUE),
        }
        Ok(())
    }
    pub fn read(&mut self, source: &mut Source, to: &mut [u8]) -> Result<usize> {
        while !self.ended {
            let (mut most, plain) = match self.how {
                How::Two { left: 0, .. } => {
                    self.part(source)?;
                    continue;
                }
                How::Two { left, plain, .. } => (left, plain),
                How::One => (usize::MAX, false),
            };
            if self.fresh && !plain {
                self.begin(source)?;
            }
            // Пишем сначала в окно, до его края, а оттуда отдаём.
            most = most.min(to.len()).min(self.window.len() - self.at);
            let from = self.at;
            if self.again > 0 {
                let count = self.again.min(most);
                self.again -= count;
                self.copy(count);
            } else {
                self.input.fill(source)?;
                if plain {
                    let count = most.min(self.input.have - self.input.at);
                    if count == 0 {
                        return Err(Error::BAD_VALUE);
                    }
                    self.window[from..from + count].copy_from_slice(&self.input.data[self.input.at..][..count]);
                    self.input.at += count;
                    self.moved(count);
                } else {
                    self.signs(from + most)?;
                }
            }
            let got = self.at - from;
            to[..got].copy_from_slice(&self.window[from..self.at]);
            if self.at == self.window.len() {
                self.at = 0;
            }
            if let How::Two { left, plain, end, .. } = &mut self.how {
                *left -= got;
                if *left == 0 && !*plain {
                    // Последний байт числа бывает прочитан раньше, чем понадобился, а бывает и нет. Часть кончается там, где сказано в её заголовке.
                    let rest = end.checked_sub(self.input.place()).filter(|&rest| rest <= 4 && self.again == 0).ok_or(Error::BAD_VALUE)?;
                    for _ in 0..rest {
                        self.input.byte(source)?;
                    }
                }
            }
            if got > 0 {
                return Ok(got);
            }
        }
        Ok(0)
    }
    /// В окне прибавилось столько байтов.
    #[inline(always)]
    fn moved(&mut self, count: usize) {
        self.at += count;
        self.count = self.count.wrapping_add(count);
        self.filled = (self.filled + count).min(self.window.len());
    }
    /// Повторить `count` байтов, до края окна они помещаются.
    #[inline(always)]
    fn copy(&mut self, count: usize) {
        let (at, back) = (self.at, self.reps[0] as usize + 1);
        let from = if at >= back { at - back } else { at + self.window.len() - back };
        if back >= count && from + count <= self.window.len() {
            self.window.copy_within(from..from + count, at);
        } else {
            // Повтор заходит сам на себя — «абабаб» — или за край окна: по байту.
            let mut from = from;
            for to in at..at + count {
                self.window[to] = self.window[from];
                from += 1;
                if from == self.window.len() {
                    from = 0;
                }
            }
        }
        self.moved(count);
    }
    /// Читать знаки, пока в окне не дойдём до `end` или не кончится запас сжатых байтов.
    fn signs(&mut self, end: usize) -> Result {
        let safe = if self.input.over { self.input.have } else { self.input.have - LOW };
        let data = core::mem::take(&mut self.input.data);
        let mut shares = core::mem::take(&mut self.shares);
        let mut range = Range { range: self.range, code: self.code, data: &data, at: self.input.at };
        let mut how = Ok(());
        while self.at < end && range.at <= safe {
            how = self.sign(&mut range, &mut shares, end);
            if how.is_err() || self.ended {
                break;
            }
        }
        // Данные кончились, а знаки — нет. Без этой проверки нули за концом читались бы без конца.
        if how.is_ok() && self.input.over && range.at > self.input.have {
            how = Err(Error::BAD_VALUE);
        }
        (self.range, self.code, self.input.at) = (range.range, range.code, range.at);
        (self.input.data, self.shares) = (data, shares);
        how
    }
    #[inline(always)]
    fn sign(&mut self, range: &mut Range, shares: &mut [u16], end: usize) -> Result {
        let (state, place) = (self.state, self.count & self.place);
        if range.bit(&mut shares[MATCH + (state << 4) + place]) == 0 {
            let (high, low) = self.letter;
            let last = if self.filled == 0 { 0 } else { usize::from(self.window[if self.at == 0 { self.window.len() } else { self.at } - 1]) };
            let set = LETTER + 0x300 * (((self.count & low) << high) + (last >> (8 - high)));
            let shares = &mut shares[set..][..0x300];
            let mut letter = 1;
            if state >= 7 {
                // Сразу после повтора новый байт редко равен тому, на котором повтор прервался: сверяемся с ним.
                let back = self.reps[0] as usize + 1;
                let mut other = usize::from(self.window[if self.at >= back { self.at - back } else { self.at + self.window.len() - back }]);
                let mut same = 0x100;
                while letter < 0x100 {
                    other <<= 1;
                    let expected = other & same;
                    let bit = range.bit(&mut shares[same + expected + letter]);
                    letter = letter << 1 | bit;
                    same &= if bit == 0 { !expected } else { expected };
                }
            } else {
                while letter < 0x100 {
                    letter = letter << 1 | range.bit(&mut shares[letter]);
                }
            }
            self.window[self.at] = letter as u8;
            self.moved(1);
            self.state = [0, 0, 0, 0, 1, 2, 3, 4, 5, 6, 4, 5][state];
            return Ok(());
        }
        let length = if range.bit(&mut shares[REP + state]) == 0 {
            let length = range.length(&mut shares[LENGTH..][..514], place);
            let slot = range.tree(&mut shares[SLOT + (length.min(3) << 6)..][..64], 6) as u32;
            let mut back = slot;
            if slot >= 4 {
                let bits = (slot >> 1) - 1;
                back = (2 | slot & 1) << bits;
                if slot < 14 {
                    back += range.back(&mut shares[NEAR + (back - slot) as usize..], bits);
                } else {
                    back = back.wrapping_add(range.plain(bits - 4) << 4).wrapping_add(range.back(&mut shares[ALIGN..], 4));
                    if back == u32::MAX {
                        self.ended = true; // такого расстояния не бывает: это знак «конец»
                        return Ok(());
                    }
                }
            }
            self.reps = [back, self.reps[0], self.reps[1], self.reps[2]];
            self.state = if state < 7 { 7 } else { 10 };
            length + 2
        } else {
            let mut one = false;
            if range.bit(&mut shares[REP_0 + state]) == 0 {
                one = range.bit(&mut shares[LONG + (state << 4) + place]) == 0;
            } else {
                let which = if range.bit(&mut shares[REP_1 + state]) == 0 { 1 } else { 2 + range.bit(&mut shares[REP_2 + state]) };
                self.reps[..=which].rotate_right(1);
            }
            if one {
                self.state = if state < 7 { 9 } else { 11 };
                1
            } else {
                self.state = if state < 7 { 8 } else { 11 };
                range.length(&mut shares[LENGTH_REP..][..514], place) + 2
            }
        };
        if self.reps[0] as usize >= self.filled {
            return Err(Error::BAD_VALUE); // раньше начала ничего не было
        }
        let count = length.min(end - self.at);
        self.again = length - count;
        self.copy(count);
        Ok(())
    }
}

/// Настройки в одном байте: старшие разряды прошлого байта, маска номера для нового байта и маска номера для остального.
fn modes(how: u8) -> Result<((u32, usize), usize)> {
    if how >= 225 {
        return Err(Error::BAD_VALUE);
    }
    let how = u32::from(how);
    Ok(((how % 9, (1 << (how / 9 % 5)) - 1), (1 << (how / 45)) - 1))
}
