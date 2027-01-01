//! Распаковка LH5 — способа, которым сжимал архиватор LHA. Им же сжаты записи VTX.
//!
//! Данные идут блоками, у каждого свои таблицы. Частое пишется коротким кодом, редкое — длинным (коды Хаффмана). Код — это либо
//! сам байт, либо «повтори столько-то байтов, которые были вот там».
use os::alloc::{vec, vec::Vec};

/// Кодов у первой таблицы: 256 байтов и длины повтора от 3 до 256.
const CODES: usize = 510;
/// Длиннее кодов не бывает.
const LONGEST: usize = 16;

/// Биты по порядку, начиная со старшего. За концом данных — нули.
struct Bits<'a> {
    bytes: &'a [u8],
    at: usize,
    /// Прочли заметно дальше конца: файл обрезан.
    over: bool,
}
impl Bits<'_> {
    fn one(&mut self) -> usize {
        let byte = self.bytes.get(self.at / 8).copied().unwrap_or(0);
        self.over |= self.at / 8 > self.bytes.len() + 4;
        let bit = byte >> (7 - self.at % 8) & 1;
        self.at += 1;
        bit.into()
    }
    fn take(&mut self, count: usize) -> usize {
        (0..count).fold(0, |value, _| value << 1 | self.one())
    }
}
/// Таблица кодов. Хранить сами коды незачем: они идут подряд — сначала все короткие, потом длиннее.
struct Table {
    /// Сколько кодов каждой длины.
    counts: [u16; LONGEST + 1],
    /// Что они значат, по порядку.
    symbols: Vec<u16>,
    /// Код один на всё: он не занимает ни одного бита.
    only: Option<usize>,
}
impl Table {
    fn only(symbol: usize) -> Table {
        Table { counts: [0; LONGEST + 1], symbols: Vec::new(), only: Some(symbol) }
    }
    fn new(lengths: &[u8]) -> Table {
        let mut counts = [0; LONGEST + 1];
        let mut symbols = Vec::with_capacity(lengths.len());
        for length in 1..=LONGEST {
            let from = symbols.len();
            symbols.extend((0..lengths.len()).filter(|&i| usize::from(lengths[i]) == length).map(|i| i as u16));
            counts[length] = (symbols.len() - from) as u16;
        }
        Table { counts, symbols, only: None }
    }
    fn read(&self, bits: &mut Bits) -> Option<usize> {
        if self.only.is_some() {
            return self.only;
        }
        let (mut code, mut first, mut place) = (0, 0, 0);
        for &count in &self.counts[1..] {
            let count = usize::from(count);
            code = code << 1 | bits.one();
            if code < first + count {
                return self.symbols.get(place + code - first).map(|&symbol| symbol.into());
            }
            (first, place) = ((first + count) << 1, place + count);
        }
        None
    }
}
/// Таблица из небольшого числа кодов. `width` — сколько битов занимает их число; `pause` — после этого кода стоит ещё и длина пропуска.
fn small(bits: &mut Bits, width: usize, pause: usize) -> Option<Table> {
    let count = bits.take(width);
    if count == 0 {
        return Some(Table::only(bits.take(width)));
    }
    let mut lengths = Vec::new();
    while lengths.len() < count {
        let mut length = bits.take(3);
        if length == 7 {
            while bits.one() == 1 {
                length += 1;
                if length > LONGEST {
                    return None;
                }
            }
        }
        lengths.push(length as u8);
        if lengths.len() == pause {
            lengths.resize(pause + bits.take(2), 0);
        }
    }
    Some(Table::new(&lengths))
}
/// Главная таблица: её длины сами сжаты, таблицей `by`.
fn big(bits: &mut Bits, by: &Table) -> Option<Table> {
    let count = bits.take(9);
    if count == 0 {
        return Some(Table::only(bits.take(9)));
    }
    let mut lengths = Vec::new();
    while lengths.len() < count {
        let skip = match by.read(bits)? {
            0 => 1,
            1 => bits.take(4) + 3,
            2 => bits.take(9) + 20,
            length => {
                lengths.push((length - 2) as u8);
                continue;
            }
        };
        lengths.resize(lengths.len() + skip, 0);
    }
    (lengths.len() <= CODES).then(|| Table::new(&lengths))
}
/// Распаковать `size` байтов.
pub fn unpack(bytes: &[u8], size: usize) -> Option<Vec<u8>> {
    let mut bits = Bits { bytes, at: 0, over: false };
    let mut out = vec![0; size];
    let mut done = 0;
    while done < size {
        let codes = bits.take(16);
        let by = small(&mut bits, 5, 3)?;
        let main = big(&mut bits, &by)?;
        let far = small(&mut bits, 4, usize::MAX)?;
        for _ in 0..codes {
            if bits.over {
                return None;
            }
            let code = main.read(&mut bits)?;
            if code < 256 {
                *out.get_mut(done)? = code as u8;
                done += 1;
            } else {
                let back = match far.read(&mut bits)? {
                    0 => 1,
                    width => (1 << (width - 1)) + bits.take(width - 1) + 1,
                };
                for _ in 0..code - 253 {
                    if done == size {
                        break;
                    }
                    // Раньше начала данных — пробелы: так договорились авторы архиватора.
                    out[done] = done.checked_sub(back).map_or(b' ', |at| out[at]);
                    done += 1;
                }
            }
            if done == size {
                break;
            }
        }
        if codes == 0 {
            return None;
        }
    }
    Some(out)
}
