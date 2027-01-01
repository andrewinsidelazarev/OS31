//! Сжатие deflate (RFC 1951): им сжаты файлы в ZIP, PNG и gzip.
//!
//! КАК ОНО СЖИМАЕТ. Сначала ищет повторы: вместо строки, которая уже была в последних 32 килобайтах, пишет «столько букв, столько-то назад». Потом
//! коды Хаффмана: чем чаще встречается знак, тем короче его код. Коды у каждого куска свои, их описание стоит перед ним.
//!
//! КУСКАМИ. Файл приходит по 32 килобайта, и каждый такой кусок — отдельный блок: в памяти лежат только он и 32 килобайта перед ним. Что не сжалось
//! — фотография, музыка, другой архив, — кладём как есть: блок станет длиннее всего на пять байтов.
use crate::{Result, codec::room};
use alloc::vec::Vec;

/// Самый большой кусок. Он же — насколько далеко назад может указывать повтор.
pub const PIECE: usize = 32 * 1024;
/// Повтор короче трёх байтов не выгоден, а длиннее 258 формат не знает.
const SHORT: usize = 3;
const LONG: usize = 258;
/// Сколько прежних мест с таким же началом посмотреть, и какой повтор уже так хорош, что лучше не ищем.
const TRIES: usize = 32;
const FINE: usize = 64;
const HASH: u32 = 15;
/// Знак «блок кончился». За ним — знаки длин повтора; двух последних не бывает, но место среди готовых кодов они занимают.
const END: usize = 256;
const LETTERS: usize = 288;
const FARS: usize = 30;
/// Повтор — старший бит, длина и расстояние; иначе в числе просто байт.
const REPEAT: u32 = 1 << 31;

pub struct Deflate {
    /// Прошлый кусок и сразу за ним нынешний.
    data: Vec<u8>,
    /// Где последний раз встретились такие три байта: место плюс один, считая от начала файла.
    heads: Vec<u32>,
    /// Насколько раньше они же встретились до этого. 0 — раньше не было или уже слишком далеко.
    before: Vec<u16>,
    marks: Vec<u32>,
    /// Место первого байта `data` в файле.
    start: u32,
    bits: u64,
    held: u32,
}
impl Deflate {
    pub fn new() -> Result<Deflate> {
        let (data, marks) = (Vec::new(), Vec::new());
        let mut it = Deflate { data, marks, heads: room(1 << HASH)?, before: room(PIECE)?, start: 0, bits: 0, held: 0 };
        it.data = room(2 * PIECE)?;
        it.marks = room(PIECE)?;
        it.restart();
        Ok(it)
    }
    /// Начать другой файл.
    pub fn restart(&mut self) {
        self.data.clear();
        self.marks.clear();
        self.heads.fill(0);
        (self.start, self.bits, self.held) = (0, 0, 0);
    }
    /// Сжать следующий кусок, не больше `PIECE`, и дописать его к `out`. `last` — это конец файла.
    pub fn piece(&mut self, piece: &[u8], last: bool, out: &mut Vec<u8>) {
        let old = self.data.len().min(PIECE);
        let gone = self.data.len() - old;
        self.data.drain(..gone);
        self.start += gone as u32;
        self.data.extend_from_slice(piece);
        self.search(old);
        self.block(old, last, out);
        if last {
            self.align(out);
        }
    }

    // ---- Повторы ----

    /// Такие же три байта, как в этом месте, раньше были там-то; а здесь запомнить их на будущее.
    fn meet(&mut self, at: usize) -> usize {
        let three = u32::from_le_bytes([self.data[at], self.data[at + 1], self.data[at + 2], 0]);
        let head = &mut self.heads[(three.wrapping_mul(0x9E37_79B1) >> (32 - HASH)) as usize];
        let here = self.start + at as u32 + 1;
        let back = if *head == 0 { 0 } else { (here - *head) as usize };
        *head = here;
        let back = if back <= PIECE { back } else { 0 };
        self.before[here as usize % PIECE] = back as u16; // PIECE — это 32768, в шестнадцать битов он входит
        back
    }
    /// Самый длинный повтор для этого места: длина и на сколько он раньше.
    fn best(&self, at: usize, mut back: usize, than: usize) -> (usize, usize) {
        let most = (self.data.len() - at).min(LONG);
        let (mut length, mut far) = (than, 0);
        let new = &self.data[at..at + most];
        for _ in 0..TRIES {
            if back == 0 || back > PIECE || back > at || length >= most {
                break;
            }
            let old = &self.data[at - back..];
            // Сначала последний байт: он отсеивает почти всё, что не лучше найденного.
            if old[length] == new[length] {
                let same = new.iter().zip(old).take_while(|(a, b)| a == b).count();
                if same > length {
                    (length, far) = (same, back);
                    if same >= FINE {
                        break;
                    }
                }
            }
            let step = usize::from(self.before[(self.start as usize + at - back + 1) % PIECE]);
            if step == 0 {
                break;
            }
            back += step;
        }
        (length, far)
    }
    /// Разобрать кусок, который начинается с `at`, на байты и повторы.
    fn search(&mut self, mut at: usize) {
        self.marks.clear();
        let end = self.data.len();
        // Повтор, найденный на шаг раньше: берём его, только если в следующем месте не нашлось длиннее.
        let mut held = (0, 0);
        while at < end {
            let mut found = (0, 0);
            if at + SHORT <= end {
                let back = self.meet(at);
                if back != 0 && held.0 < FINE {
                    found = self.best(at, back, held.0.max(SHORT - 1));
                    // Три байта издалека займут больше места, чем сами.
                    if found.1 == 0 || found.0 == SHORT && found.1 > 4096 {
                        found = (0, 0);
                    }
                }
            }
            if held.0 != 0 && found.0 <= held.0 {
                self.marks.push(REPEAT | (held.0 as u32) << 16 | (held.1 - 1) as u32);
                let next = at - 1 + held.0;
                for place in at + 1..next.min((end + 1).saturating_sub(SHORT)) {
                    self.meet(place);
                }
                (at, held) = (next, (0, 0));
                continue;
            }
            if held.0 != 0 {
                self.marks.push(self.data[at - 1].into());
            }
            held = found;
            if held.0 == 0 {
                self.marks.push(self.data[at].into());
            }
            at += 1;
        }
    }

    // ---- Коды ----

    fn put(&mut self, value: u32, count: u32, out: &mut Vec<u8>) {
        self.bits |= u64::from(value) << self.held;
        self.held += count;
        while self.held >= 8 {
            out.push(self.bits as u8);
            self.bits >>= 8;
            self.held -= 8;
        }
    }
    fn align(&mut self, out: &mut Vec<u8>) {
        if self.held > 0 {
            out.push(self.bits as u8);
        }
        (self.bits, self.held) = (0, 0);
    }
    fn block(&mut self, from: usize, last: bool, out: &mut Vec<u8>) {
        let (mut letters, mut fars) = ([0u32; LETTERS], [0u32; FARS]);
        letters[END] = 1;
        let mut extra = 0;
        for &mark in &self.marks {
            if mark & REPEAT == 0 {
                letters[mark as usize] += 1;
            } else {
                let ([length, bits, _], [far, more, _]) = parts(mark);
                letters[length as usize] += 1;
                fars[far as usize] += 1;
                extra += bits + more;
            }
        }
        let (mut ours, mut theirs) = ([0u8; LETTERS + FARS], [0u8; LETTERS + FARS]);
        lengths(&letters, 15, &mut ours[..LETTERS]);
        lengths(&fars, 15, &mut ours[LETTERS..]);
        // Готовые коды из самого формата: описывать их не надо, и коротким файлам они выгоднее своих.
        for (at, length) in theirs[..LETTERS].iter_mut().enumerate() {
            *length = [8, 9, 7, 8][usize::from(at > 143) + usize::from(at > 255) + usize::from(at > 279)];
        }
        theirs[LETTERS..].fill(5);
        let cost = |by: &[u8]| letters.iter().chain(&fars).zip(by).map(|(count, length)| count * u32::from(*length)).sum::<u32>() + extra;
        let most = |by: &[u8], least: usize| by.iter().rposition(|length| *length != 0).map_or(least, |at| (at + 1).max(least));
        let [some, few] = [most(&ours[..LETTERS], 257), most(&ours[LETTERS..], 1)];
        // Длины своих кодов идут подряд, повторы и нули — короче; и у этого описания тоже свои коды.
        ours.copy_within(LETTERS..LETTERS + few, some);
        let (runs, told) = pack(&ours[..some + few]);
        let mut again = [0; 19];
        runs[..told].iter().for_each(|&[sign, ..]| again[usize::from(sign)] += 1);
        let mut short = [0; 19];
        lengths(&again, 7, &mut short);
        let shown = ORDER.iter().rposition(|&at| short[at] != 0).map_or(4, |at| (at + 1).max(4));
        let head = 14 + 3 * shown as u32 + runs[..told].iter().map(|&[sign, _, bits]| u32::from(short[usize::from(sign)]) + u32::from(bits)).sum::<u32>();
        let mut whole = [0; LETTERS + FARS];
        whole[..LETTERS].copy_from_slice(&ours[..LETTERS]);
        whole[some.min(LETTERS)..LETTERS].fill(0);
        whole[LETTERS..LETTERS + few].copy_from_slice(&ours[some..some + few]);
        let (own, ready) = (head + cost(&whole), cost(&theirs));
        let size = self.data.len() - from;
        self.put(last.into(), 1, out);
        if (size as u32 + 5) * 8 <= own.min(ready) {
            self.put(0, 2, out);
            self.align(out);
            out.extend((size as u16).to_le_bytes());
            out.extend((!(size as u16)).to_le_bytes());
            out.extend_from_slice(&self.data[from..]);
            return;
        }
        if ready <= own {
            self.put(1, 2, out);
            return self.write(&theirs, out);
        }
        self.put(2, 2, out);
        self.put(some as u32 - 257 | (few as u32 - 1) << 5 | (shown as u32 - 4) << 10, 14, out);
        ORDER[..shown].iter().for_each(|&at| self.put(short[at].into(), 3, out));
        let codes = codes::<19>(&short);
        for &[sign, value, bits] in &runs[..told] {
            self.put(codes[usize::from(sign)].into(), short[usize::from(sign)].into(), out);
            self.put(value.into(), bits.into(), out);
        }
        self.write(&whole, out);
    }
    fn write(&mut self, by: &[u8; LETTERS + FARS], out: &mut Vec<u8>) {
        let (letters, fars) = (codes::<LETTERS>(&by[..LETTERS]), codes::<FARS>(&by[LETTERS..]));
        for at in 0..self.marks.len() {
            let mark = self.marks[at];
            if mark & REPEAT == 0 {
                self.put(letters[mark as usize].into(), by[mark as usize].into(), out);
                continue;
            }
            let ([length, bits, rest], [far, more, tail]) = parts(mark);
            self.put(letters[length as usize].into(), by[length as usize].into(), out);
            self.put(rest, bits, out);
            self.put(fars[far as usize].into(), by[LETTERS + far as usize].into(), out);
            self.put(tail, more, out);
        }
        self.put(letters[END].into(), by[END].into(), out);
    }
}

/// В каком порядке стоят длины кодов, которыми описаны остальные коды: редкие — в конце, чтобы их не писать.
const ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];

/// Повтор — двумя знаками: знак длины, сколько за ним битов и какие они; и то же о расстоянии.
fn parts(mark: u32) -> ([u32; 3], [u32; 3]) {
    let (length, far) = ((mark >> 16 & 0x1FF) - 3, mark & 0x7FFF);
    // Знаки идут группами: в группе их четыре (у расстояний — два), а битов за ними на один больше, чем в прошлой.
    let split = |value: u32, two: u32| {
        if value < 2 << two {
            return [value, 0, 0];
        }
        let bits = value.ilog2() - two;
        [(bits << two) + (value >> bits), bits, value & (1 << bits) - 1]
    };
    let [sign, bits, rest] = split(length, 2);
    // Самая большая длина стоит отдельно: у неё свой знак.
    let long = if length == 255 { [285, 0, 0] } else { [257 + sign, bits, rest] };
    (long, split(far, 1))
}

/// Длины кодов Хаффмана по тому, как часто встречаются знаки, но не длиннее `most`.
fn lengths(counts: &[u32], most: usize, to: &mut [u8]) {
    let mut signs = [(0u32, 0u16); LETTERS];
    let mut used = 0;
    for (at, &count) in counts.iter().enumerate().filter(|(_, count)| **count != 0) {
        signs[used] = (count, at as u16);
        used += 1;
    }
    // Один код длиной ноль или один понимают не все распаковщики: пусть кодов будет хотя бы два.
    for at in 0..2 {
        if used < 2 && counts[at] == 0 {
            signs[used] = (1, at as u16);
            used += 1;
        }
    }
    let signs = &mut signs[..used];
    signs.sort_unstable();
    // Дерево: два самых редких соединяем в один узел, и так до конца. Знаки уже стоят по порядку, а новые узлы и сами выходят по возрастанию.
    let mut nodes = [0u32; LETTERS];
    let mut parents = [0u16; 2 * LETTERS];
    let (mut leaf, mut node) = (0, 0);
    for made in 0..used - 1 {
        let mut sum = 0;
        for _ in 0..2 {
            let child = if leaf < used && (node == made || signs[leaf].0 <= nodes[node]) {
                sum += signs[leaf].0;
                leaf += 1;
                leaf - 1
            } else {
                sum += nodes[node];
                node += 1;
                used + node - 1
            };
            parents[child] = (used + made) as u16;
        }
        nodes[made] = sum;
    }
    // Глубина узла — на один больше, чем у того, кто над ним; самый верхний — последний.
    let mut depths = [0u8; 2 * LETTERS];
    let mut many = [0u32; 64];
    for at in (0..2 * used - 2).rev() {
        depths[at] = (depths[usize::from(parents[at])] + 1).min(63);
        if at < used {
            many[usize::from(depths[at])] += 1;
        }
    }
    // Слишком длинные коды укорачиваем до предела, а место для них берём у кодов покороче.
    let over = many[most + 1..].iter().sum::<u32>();
    many[most] += over;
    let mut total = (1..=most).map(|length| many[length] << (most - length)).sum::<u32>();
    while total > 1 << most {
        many[most] -= 1;
        let give = (1..most).rev().find(|&length| many[length] != 0).unwrap_or(1);
        many[give] -= 1;
        many[give + 1] += 2;
        total -= 1;
    }
    let mut rare = signs.iter();
    for length in (1..=most).rev() {
        for (_, sign) in rare.by_ref().take(many[length] as usize) {
            to[usize::from(*sign)] = length as u8;
        }
    }
}
/// Сами коды по их длинам. Биты кода идут со старшего, а пишем мы с младшего, поэтому сразу переворачиваем.
fn codes<const N: usize>(lengths: &[u8]) -> [u16; N] {
    let mut many = [0u16; 16];
    lengths.iter().for_each(|&length| many[usize::from(length)] += 1);
    many[0] = 0;
    let mut next = [0u16; 16];
    for length in 1..16 {
        next[length] = next[length - 1] + many[length - 1] << 1;
    }
    let mut codes = [0; N];
    for (code, &length) in codes.iter_mut().zip(lengths).filter(|(_, length)| **length != 0) {
        let place = &mut next[usize::from(length)];
        *code = place.reverse_bits() >> (16 - length);
        *place = place.wrapping_add(1);
    }
    codes
}
/// Описание длин: знак, число за ним и сколько в числе битов. Знак 16 — «ещё раз такая же, от трёх до шести раз», 17 и 18 — нули подряд.
fn pack(lengths: &[u8]) -> ([[u8; 3]; LETTERS + FARS], usize) {
    let (mut runs, mut told, mut at) = ([[0; 3]; LETTERS + FARS], 0, 0);
    while at < lengths.len() {
        let same = lengths[at..].iter().take_while(|length| **length == lengths[at]).count();
        let (run, count) = match lengths[at] {
            0 if same >= 11 => ([18, same.min(138) as u8 - 11, 7], same.min(138)),
            0 if same >= 3 => ([17, same as u8 - 3, 3], same),
            length if at > 0 && length == lengths[at - 1] && same >= 3 => ([16, same.min(6) as u8 - 3, 2], same.min(6)),
            length => ([length, 0, 0], 1),
        };
        runs[told] = run;
        (told, at) = (told + 1, at + count);
    }
    (runs, told)
}
