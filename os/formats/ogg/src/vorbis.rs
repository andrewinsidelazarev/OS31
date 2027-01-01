//! Разбор звука Vorbis (устав Vorbis I): пакет → отсчёты.
//!
//! КАК ЭТО УСТРОЕНО. Кодер делит музыку на блоки, а блок — на две части: общий рисунок громкости по частотам («пол») и то, что от звука
//! осталось, если на этот рисунок поделить («остаток»). Пол — ломаная линия из десятка точек. Остаток записан целыми группами чисел: в
//! книгах кодов на каждое слово — сразу несколько. Умножили одно на другое, превратили частоты в отсчёты, сложили край с краем прошлого
//! блока — звук готов.
//!
//! Книги у каждого файла свои и лежат в его начале. В этом отличие от MP3, где таблицы одни на всех.
//!
//! Пол бывает двух видов. Первый, нулевой, кодеры перестали писать ещё до выхода Vorbis 1.0 (2002): таких файлов не играем.
use crate::waves::Waves;
use core::f32::consts::PI;
use os::{
    Error, Result,
    alloc::{vec, vec::Vec},
    codec::room,
    float::sin,
};

/// Биты по порядку, младший — первым. За концом пакета — нули и отметка.
struct Bits<'a> {
    bytes: &'a [u8],
    at: usize,
}
impl Bits<'_> {
    #[inline(always)]
    fn peek(&self) -> u32 {
        let from = self.at >> 3;
        let mut eight = [0; 8];
        if let Some(bytes) = self.bytes.get(from..from + 8) {
            eight.copy_from_slice(bytes);
        } else {
            let rest = self.bytes.get(from..).unwrap_or(&[]);
            eight[..rest.len()].copy_from_slice(rest);
        }
        (u64::from_le_bytes(eight) >> (self.at & 7)) as u32
    }
    #[inline(always)]
    fn take(&mut self, count: u32) -> u32 {
        if count == 0 {
            return 0;
        }
        let value = self.peek() & (u32::MAX >> (32 - count));
        self.at += count as usize;
        value
    }
    fn flag(&mut self) -> bool {
        self.take(1) != 0
    }
    /// Пакет кончился раньше, чем мы дочитали.
    #[inline(always)]
    fn over(&self) -> bool {
        self.at > self.bytes.len() * 8
    }
}
/// Сколько битов нужно для чисел до этого включительно.
fn width(value: usize) -> u32 {
    usize::BITS - value.leading_zeros()
}

/// Книга кодов: слово → номер, а у многих книг — ещё и группа чисел.
struct Book {
    /// Чисел в группе.
    group: usize,
    /// Ответ по первым восьми битам: номер и длина слова в младшем байте. Ноль — слово длиннее.
    quick: Vec<u32>,
    /// Все слова по порядку: слово, прижатое к старшему биту, номер, длина.
    words: Vec<(u32, u32, u8)>,
    /// Числа всех групп подряд.
    numbers: Vec<f32>,
}
impl Book {
    fn read(bits: &mut Bits) -> Result<Book> {
        if bits.take(24) != 0x56_4342 {
            return Err(Error::BAD_VALUE);
        }
        let (group, count) = (bits.take(16) as usize, bits.take(24) as usize);
        let mut longs: Vec<u8> = room(count)?;
        if bits.flag() {
            // Длины идут по возрастанию: сказано только, сколько слов каждой длины.
            let (mut at, mut long) = (0, bits.take(5) + 1);
            while at < count {
                let same = bits.take(width(count - at)) as usize;
                if same > count - at || long > 32 || bits.over() {
                    return Err(Error::BAD_VALUE);
                }
                longs[at..at + same].fill(long as u8);
                (at, long) = (at + same, long + 1);
            }
        } else {
            let sparse = bits.flag();
            for long in &mut longs {
                // Ноль — такого номера в музыке нет.
                *long = if !sparse || bits.flag() { bits.take(5) as u8 + 1 } else { 0 };
                if bits.over() {
                    return Err(Error::BAD_VALUE);
                }
            }
        }
        let mut book = Book { group, quick: room(256)?, words: Vec::new(), numbers: Vec::new() };
        book.spell(&longs)?;
        book.fill(bits, count)?;
        if bits.over() { Err(Error::BAD_VALUE) } else { Ok(book) }
    }
    /// Сами слова в файле не записаны, только длины: каждый номер по очереди берёт самое левое свободное место на дереве.
    fn spell(&mut self, longs: &[u8]) -> Result {
        let mut free = [None; 33];
        free[0] = Some(0u32);
        self.words.try_reserve_exact(longs.iter().filter(|long| **long > 0).count()).map_err(|_| Error::NO_MEMORY)?;
        for (number, &long) in longs.iter().enumerate().filter(|(_, long)| **long > 0) {
            let from = (0..=usize::from(long)).rev().find(|depth| free[*depth].is_some()).ok_or(Error::BAD_VALUE)?;
            let word = free[from].take().unwrap_or(0);
            // Место было выше, чем нужно: спускаемся по левой ветке, а правые остаются свободны.
            for depth in from + 1..=usize::from(long) {
                free[depth] = Some(word | 1 << (32 - depth));
            }
            self.words.push((word, number as u32, long));
            if long <= 8 {
                // В пакете первый бит слова — младший, поэтому для быстрого ответа слово переворачиваем.
                for tail in 0..1usize << (8 - long) {
                    self.quick[word.reverse_bits() as usize | tail << long] = (number as u32) << 8 | u32::from(long);
                }
            }
        }
        self.words.sort_unstable();
        Ok(())
    }
    /// Группы чисел: либо каждая записана целиком, либо все они — перебор нескольких значений.
    fn fill(&mut self, bits: &mut Bits, count: usize) -> Result {
        let kind = bits.take(4);
        if kind == 0 {
            return Ok(());
        }
        let real = |packed: u32| {
            let size = f64::from(packed & 0x1F_FFFF) * f64::from_bits(u64::from(1023 + (packed >> 21 & 1023) - 788) << 52);
            if packed >> 31 != 0 { -size } else { size }
        };
        let (least, step) = (real(bits.take(32)), real(bits.take(32)));
        let (size, sums) = (bits.take(4) + 1, bits.flag());
        let all = self.group.checked_mul(count).filter(|all| kind <= 2 && self.group > 0 && *all <= 4 << 20).ok_or(Error::BAD_VALUE)?;
        let kinds = if kind == 2 {
            all
        } else {
            // Самое большое число значений, при котором все их сочетания помещаются в книгу.
            let fits = |kinds: usize| (0..self.group).try_fold(1usize, |all, _| all.checked_mul(kinds).filter(|all| *all <= count)).is_some();
            (1..=count).take_while(|kinds| fits(*kinds)).last().unwrap_or(0)
        };
        if kinds == 0 || bits.at + kinds * size as usize > bits.bytes.len() * 8 {
            return Err(Error::BAD_VALUE);
        }
        let mut values: Vec<f64> = room(kinds)?;
        values.fill_with(|| f64::from(bits.take(size)) * step + least);
        self.numbers = room(all)?;
        for (number, group) in self.numbers.chunks_exact_mut(self.group).enumerate() {
            let (mut last, mut rest) = (0.0, number);
            for (at, to) in group.iter_mut().enumerate() {
                let value = last + if kind == 2 { values[number * self.group + at] } else { values[rest % kinds] };
                rest /= kinds;
                *to = value as f32;
                if sums {
                    last = value;
                }
            }
        }
        Ok(())
    }
    /// Следующее слово. `None` — пакет кончился.
    #[inline(always)]
    fn next(&self, bits: &mut Bits) -> Option<usize> {
        let next = bits.peek();
        let quick = self.quick[(next & 255) as usize];
        let (number, long) = if quick != 0 {
            (quick >> 8, quick & 255)
        } else {
            let next = next.reverse_bits();
            let word = self.words[self.words.partition_point(|word| word.0 <= next).checked_sub(1)?];
            (word.1, word.2.into())
        };
        bits.at += long as usize;
        if bits.over() { None } else { Some(number as usize) }
    }
    /// Следующая группа чисел.
    #[inline(always)]
    fn numbers(&self, bits: &mut Bits) -> Option<&[f32]> {
        let number = self.next(bits)?;
        self.numbers.get(number * self.group..(number + 1) * self.group)
    }
}

/// Точки пола одного вида: сколько их, где стоят по частоте, какими книгами записаны высоты.
#[derive(Default)]
struct Class {
    points: usize,
    /// Битов на выбор книги.
    choice: u32,
    main: usize,
    books: Vec<Option<usize>>,
}
struct Floor {
    parts: Vec<usize>,
    classes: Vec<Class>,
    times: usize,
    /// Частоты точек; соседи каждой слева и справа среди тех, что записаны раньше неё.
    places: Vec<usize>,
    near: Vec<(usize, usize)>,
    /// Номера точек по возрастанию частоты.
    order: Vec<usize>,
}
impl Floor {
    fn read(bits: &mut Bits, books: usize) -> Result<Floor> {
        if bits.take(16) != 1 {
            return Err(Error::BAD_VALUE);
        }
        let parts: Vec<usize> = (0..bits.take(5)).map(|_| bits.take(4) as usize).collect();
        let mut classes = Vec::new();
        for _ in 0..parts.iter().max().map_or(0, |most| most + 1) {
            let (points, choice) = (bits.take(3) as usize + 1, bits.take(2));
            let main = if choice > 0 { bits.take(8) as usize } else { 0 };
            let list: Vec<Option<usize>> = (0..1 << choice).map(|_| (bits.take(8) as usize).checked_sub(1)).collect();
            if main >= books || list.iter().flatten().any(|book| *book >= books) {
                return Err(Error::BAD_VALUE);
            }
            classes.push(Class { points, choice, main, books: list });
        }
        let times = bits.take(2) as usize + 1;
        let size = bits.take(4);
        let mut places = vec![0, 1 << size];
        for part in &parts {
            places.extend((0..classes[*part].points).map(|_| bits.take(size) as usize));
        }
        let mut order: Vec<usize> = (0..places.len()).collect();
        order.sort_unstable_by_key(|at| places[*at]);
        if places.len() > 65 || order.windows(2).any(|two| places[two[0]] == places[two[1]]) {
            return Err(Error::BAD_VALUE);
        }
        let near = (0..places.len())
            .map(|at| {
                let before = || (0..at).filter(|_| at >= 2);
                (
                    before().filter(|other| places[*other] < places[at]).max_by_key(|other| places[*other]).unwrap_or(0),
                    before().filter(|other| places[*other] > places[at]).min_by_key(|other| places[*other]).unwrap_or(1),
                )
            })
            .collect();
        Ok(Floor { parts, classes, times, places, near, order })
    }
    /// Высоты точек. `false` — в этом блоке канал молчит.
    fn heights(&self, bits: &mut Bits, books: &[Book], out: &mut Vec<Option<i32>>) -> bool {
        out.clear();
        if !bits.flag() {
            return false;
        }
        let range = [256, 128, 86, 64][self.times - 1];
        let size = width(range as usize - 1);
        let mut raw = [0; 65];
        raw[0] = bits.take(size) as i32;
        raw[1] = bits.take(size) as i32;
        let mut at = 2;
        for part in &self.parts {
            let class = &self.classes[*part];
            let mut choice = 0;
            if class.choice > 0 {
                let Some(number) = books[class.main].next(bits) else { return false };
                choice = number;
            }
            for _ in 0..class.points {
                if let Some(book) = class.books[choice & ((1 << class.choice) - 1)] {
                    let Some(number) = books[book].next(bits) else { return false };
                    raw[at] = number as i32;
                }
                choice >>= class.choice;
                at += 1;
            }
        }
        if bits.over() {
            return false;
        }
        // Записано, насколько точка отстоит от прямой между двумя соседями: чем лучше угадано, тем меньше число.
        let mut heights = [0; 65];
        let mut real = [true; 65];
        heights[..2].copy_from_slice(&raw[..2]);
        for at in 2..self.places.len() {
            let (low, high) = self.near[at];
            let guess = line(self.places[low], heights[low], self.places[high], heights[high], self.places[at]);
            let (above, below) = (range - guess, guess);
            let value = raw[at];
            real[at] = value != 0;
            heights[at] = guess;
            if value != 0 {
                (real[low], real[high]) = (true, true);
                heights[at] = if value >= above.min(below) * 2 {
                    if above > below { value } else { range - 1 - value }
                } else if value & 1 != 0 {
                    guess - (value + 1) / 2
                } else {
                    guess + value / 2
                };
                heights[at] = heights[at].clamp(0, range - 1);
            }
        }
        out.extend((0..self.places.len()).map(|at| Some(heights[at]).filter(|_| real[at])));
        true
    }
    /// Умножить частоты на ломаную через эти точки.
    fn draw(&self, heights: &[Option<i32>], loud: &[f32; 256], lines: &mut [f32]) {
        let times = self.times as i32;
        let (mut from, mut low) = (0, heights[0].unwrap_or(0) * times);
        for at in &self.order[1..] {
            let Some(height) = heights[*at] else { continue };
            let (to, high) = (self.places[*at], height * times);
            stroke(from, low, to, high, loud, lines);
            (from, low) = (to, high);
        }
        if let Some(rest) = lines.get_mut(from..) {
            rest.iter_mut().for_each(|line| *line *= loud[(low & 255) as usize]);
        }
    }
}
/// Высота прямой между двумя точками на частоте `at`.
fn line(x0: usize, y0: i32, x1: usize, y1: i32, at: usize) -> i32 {
    let (rise, run) = (y1 - y0, (x1 - x0) as i32);
    let step = rise.abs() * (at - x0) as i32 / run;
    if rise < 0 { y0 - step } else { y0 + step }
}
/// Отрезок без последней точки, целыми числами: кодер рисовал его так же, и расходиться с ним нельзя.
fn stroke(x0: usize, y0: i32, x1: usize, y1: i32, loud: &[f32; 256], lines: &mut [f32]) {
    let (rise, run) = (y1 - y0, (x1 - x0) as i32);
    let (whole, part) = (rise / run, rise.abs() % run);
    let (mut height, mut rest) = (y0, 0);
    let end = x1.min(lines.len());
    for line in lines.get_mut(x0.min(end)..end).unwrap_or(&mut []) {
        *line *= loud[(height & 255) as usize];
        height += whole;
        rest += part;
        if rest >= run {
            rest -= run;
            height += rise.signum();
        }
    }
}

/// Как записан остаток.
struct Residue {
    kind: u32,
    begin: usize,
    end: usize,
    /// Частот в одной части.
    part: usize,
    kinds: usize,
    main: usize,
    /// Для каждого вида части — книга на каждый из восьми проходов.
    books: Vec<[Option<usize>; 8]>,
}
impl Residue {
    fn read(bits: &mut Bits, books: &[Book]) -> Result<Residue> {
        let kind = bits.take(16);
        let (begin, end, part) = (bits.take(24) as usize, bits.take(24) as usize, bits.take(24) as usize + 1);
        let (kinds, main) = (bits.take(6) as usize + 1, bits.take(8) as usize);
        let passes: Vec<u32> = (0..kinds).map(|_| bits.take(3) | if bits.flag() { bits.take(5) << 3 } else { 0 }).collect();
        let list = passes.iter().map(|passes| core::array::from_fn(|pass| if passes >> pass & 1 != 0 { Some(bits.take(8) as usize) } else { None })).collect();
        let residue = Residue { kind, begin, end, part, kinds, main, books: list };
        // Группа чисел обязана ложиться в часть ровно, иначе она вылезла бы в соседнюю.
        let fits = |book: &usize| books.get(*book).is_some_and(|book| !book.numbers.is_empty() && part % book.group == 0);
        let good = kind <= 2 && begin <= end && books.get(main).is_some_and(|book| book.group > 0) && residue.books.iter().flatten().flatten().all(fits);
        if good { Ok(residue) } else { Err(Error::BAD_VALUE) }
    }
    /// Прибавить остаток к частотам. Списков столько, сколько каналов; у вида 2 — один на всех, каналы в нём вперемежку.
    fn add(&self, bits: &mut Bits, books: &[Book], lists: &mut [&mut [f32]], work: &mut Vec<u8>) {
        let size = lists.first().map_or(0, |list| list.len());
        let (begin, end) = (self.begin.min(size), self.end.min(size));
        let parts = (end - begin) / self.part;
        let main = &books[self.main];
        work.clear();
        work.resize((parts + main.group) * lists.len(), 0);
        let row = parts + main.group;
        for pass in 0..8 {
            let mut at = 0;
            while at < parts {
                if pass == 0 {
                    // Одно слово говорит вид сразу нескольких частей.
                    for list in 0..lists.len() {
                        let Some(mut number) = main.next(bits) else { return };
                        for kind in work[list * row + at..][..main.group].iter_mut().rev() {
                            *kind = (number % self.kinds) as u8;
                            number /= self.kinds;
                        }
                    }
                }
                let next = (at + main.group).min(parts);
                for part in at..next {
                    for (list, lines) in lists.iter_mut().enumerate() {
                        let Some(book) = self.books[usize::from(work[list * row + part])][pass] else { continue };
                        let lines = &mut lines[begin + part * self.part..][..self.part];
                        if books[book].put(bits, lines, self.kind == 0).is_none() {
                            return;
                        }
                    }
                }
                at = next;
            }
        }
    }
}
impl Book {
    /// Заполнить часть частот группами чисел: подряд или через одинаковые промежутки.
    #[inline(always)]
    fn put(&self, bits: &mut Bits, lines: &mut [f32], apart: bool) -> Option<()> {
        if apart {
            let groups = lines.len() / self.group;
            for at in 0..groups {
                for (number, value) in self.numbers(bits)?.iter().enumerate() {
                    lines[at + number * groups] += value;
                }
            }
        } else {
            for lines in lines.chunks_exact_mut(self.group) {
                lines.iter_mut().zip(self.numbers(bits)?).for_each(|(line, value)| *line += value);
            }
        }
        Some(())
    }
}

/// Какой канал каким полом и остатком записан и какие каналы сжаты парами.
struct Mapping {
    pairs: Vec<(usize, usize)>,
    /// Для каждого канала — которая из записей ниже.
    which: Vec<usize>,
    /// Пол и остаток.
    kinds: Vec<(usize, usize)>,
}

/// Окно Vorbis: синус от квадрата синуса.
fn slope(half: usize) -> Result<Vec<f32>> {
    let mut slope: Vec<f32> = room(half)?;
    for (at, one) in slope.iter_mut().enumerate() {
        let part = sin((at as f32 + 0.5) / half as f32 * PI / 2.0);
        *one = sin(PI / 2.0 * part * part);
    }
    Ok(slope)
}

pub struct Decoder {
    pub channels: usize,
    pub rate: u32,
    pub bitrate: u32,
    /// Короткий блок и длинный.
    waves: [Waves; 2],
    /// Половина окна блока каждого размера: так он плавно входит, а задом наперёд — так же выходит.
    slopes: [Vec<f32>; 2],
    books: Vec<Book>,
    floors: Vec<Floor>,
    residues: Vec<Residue>,
    mappings: Vec<Mapping>,
    /// Длинный ли блок и как он записан.
    modes: Vec<(bool, usize)>,
    /// Громкость 256 ступеней: 140 децибелов сверху вниз.
    loud: [f32; 256],
    /// Вторая половина прошлого блока, по каналам, и размер того блока; 0 — его не было.
    tails: Vec<Vec<f32>>,
    before: usize,
    lines: Vec<Vec<f32>>,
    heights: Vec<Vec<Option<i32>>>,
    mixed: Vec<f32>,
    kinds: Vec<u8>,
    work: [Vec<(f32, f32)>; 2],
}

impl Decoder {
    /// Первый пакет: каналы, частота, размеры блоков.
    pub fn new(packet: &[u8]) -> Result<Decoder> {
        let four = |at: usize| packet.get(at..at + 4).map_or(0, |four| u32::from_le_bytes([four[0], four[1], four[2], four[3]]));
        let sizes = packet.get(28).copied().unwrap_or(0);
        let (short, long) = (sizes & 15, sizes >> 4);
        let channels = usize::from(packet.get(11).copied().unwrap_or(0));
        if !packet.starts_with(b"\x01vorbis")
            || four(7) != 0
            || !(1..=8).contains(&channels)
            || !(1000..=192_000).contains(&four(12))
            || short < 6
            || long > 13
            || short > long
        {
            return Err(Error::BAD_VALUE);
        }
        let mut loud = [0.0; 256];
        let mut step: f64 = 1.0;
        for value in loud.iter_mut().rev() {
            *value = step as f32;
            step *= 0.938_979_801_047_696_1;
        }
        Ok(Decoder {
            channels,
            rate: four(12),
            bitrate: four(20).min(10_000_000),
            waves: [Waves::new(1 << short)?, Waves::new(1 << long)?],
            slopes: [slope(1 << short >> 1)?, slope(1 << long >> 1)?],
            books: Vec::new(),
            floors: Vec::new(),
            residues: Vec::new(),
            mappings: Vec::new(),
            modes: Vec::new(),
            loud,
            tails: vec![Vec::new(); channels],
            before: 0,
            lines: vec![Vec::new(); channels],
            heights: vec![Vec::new(); channels],
            mixed: Vec::new(),
            kinds: Vec::new(),
            work: [Vec::new(), Vec::new()],
        })
    }
    /// Третий пакет: книги и всё остальное устройство.
    pub fn setup(&mut self, packet: &[u8]) -> Result {
        let bits = &mut Bits { bytes: packet, at: 56 };
        if !packet.starts_with(b"\x05vorbis") {
            return Err(Error::BAD_VALUE);
        }
        for _ in 0..=bits.take(8) {
            self.books.push(Book::read(bits)?);
        }
        for _ in 0..=bits.take(6) {
            if bits.take(16) != 0 {
                return Err(Error::BAD_VALUE); // здесь устав оставил место про запас
            }
        }
        for _ in 0..=bits.take(6) {
            self.floors.push(Floor::read(bits, self.books.len())?);
        }
        for _ in 0..=bits.take(6) {
            self.residues.push(Residue::read(bits, &self.books)?);
        }
        for _ in 0..=bits.take(6) {
            let mapping = self.mapping(bits)?;
            self.mappings.push(mapping);
        }
        for _ in 0..=bits.take(6) {
            let (long, zeros, mapping) = (bits.flag(), bits.take(32), bits.take(8) as usize);
            if zeros != 0 || mapping >= self.mappings.len() {
                return Err(Error::BAD_VALUE);
            }
            self.modes.push((long, mapping));
        }
        if bits.flag() && !bits.over() { Ok(()) } else { Err(Error::BAD_VALUE) }
    }
    fn mapping(&self, bits: &mut Bits) -> Result<Mapping> {
        if bits.take(16) != 0 {
            return Err(Error::BAD_VALUE);
        }
        let count = if bits.flag() { bits.take(4) as usize + 1 } else { 1 };
        let size = width(self.channels - 1);
        let mut pairs = Vec::new();
        if bits.flag() {
            for _ in 0..=bits.take(8) {
                let pair = (bits.take(size) as usize, bits.take(size) as usize);
                if pair.0 == pair.1 || pair.0.max(pair.1) >= self.channels {
                    return Err(Error::BAD_VALUE);
                }
                pairs.push(pair);
            }
        }
        if bits.take(2) != 0 {
            return Err(Error::BAD_VALUE);
        }
        let which: Vec<usize> = (0..self.channels).map(|_| if count > 1 { bits.take(4) as usize } else { 0 }).collect();
        let kinds: Vec<(usize, usize)> = (0..count).map(|_| (bits.take(16) as usize >> 8, bits.take(8) as usize)).collect();
        let good =
            which.iter().all(|which| *which < count) && kinds.iter().all(|(floor, residue)| *floor < self.floors.len() && *residue < self.residues.len());
        if good { Ok(Mapping { pairs, which, kinds }) } else { Err(Error::BAD_VALUE) }
    }
    /// После перемотки прошлого блока нет.
    pub fn forget(&mut self) {
        self.before = 0;
    }
    /// Длинный ли это блок, как он записан и сколько битов заняло это знание. `None` — пакет не со звуком.
    fn mode(&self, first: u8) -> Option<(bool, usize, usize)> {
        let size = width(self.modes.len() - 1);
        let (long, mapping) = *self.modes.get(usize::from(first >> 1 & ((1 << size) - 1)))?;
        if first & 1 != 0 { None } else { Some((long, mapping, 1 + size as usize)) }
    }
    /// Сколько отсчётов дадут пакеты с такими первыми байтами, если до них ничего не было.
    pub fn count(&self, starts: impl Iterator<Item = u8>) -> i64 {
        let sizes = starts.filter_map(|first| self.mode(first)).map(|(long, ..)| self.waves[usize::from(long)].size);
        let mut before = 0;
        sizes.map(|size| (if before == 0 { 0 } else { (before + size) / 4 }, before = size).0 as i64).sum()
    }

    /// Разобрать пакет. Отсчёты — в `out`, каналы вперемежку. Ответ — сколько их на канал: первый пакет не даёт ни одного, ему не с чем
    /// сложить свой край.
    pub fn packet(&mut self, packet: &[u8], out: &mut Vec<f32>) -> usize {
        out.clear();
        let Some((long, mapping, start)) = packet.first().and_then(|first| self.mode(*first)) else { return 0 };
        let bits = &mut Bits { bytes: packet, at: start };
        // У длинного блока сказано, каковы соседи: край рядом с коротким должен быть крутым.
        let (left, right) = if long { (bits.flag(), bits.flag()) } else { (false, false) };
        let (waves, mapping) = (&self.waves[usize::from(long)], &self.mappings[mapping]);
        let (size, half) = (waves.size, waves.size / 2);

        for channel in 0..self.channels {
            let floor = &self.floors[mapping.kinds[mapping.which[channel]].0];
            if !floor.heights(bits, &self.books, &mut self.heights[channel]) {
                self.heights[channel].clear();
            }
            self.lines[channel].clear();
            self.lines[channel].resize(half, 0.0);
        }
        // Если в паре молчит один канал, остаток всё равно записан для обоих: слышное может прийти от соседа.
        let mut busy: [bool; 8] = core::array::from_fn(|channel| self.heights.get(channel).is_some_and(|heights| !heights.is_empty()));
        for (first, second) in &mapping.pairs {
            if busy[*first] || busy[*second] {
                (busy[*first], busy[*second]) = (true, true);
            }
        }
        for (number, (_, residue)) in mapping.kinds.iter().enumerate() {
            let residue = &self.residues[*residue];
            let ours = |channel: &usize| mapping.which[*channel] == number;
            if residue.kind == 2 {
                // Каналы записаны вперемежку одним списком.
                let list: Vec<usize> = (0..self.channels).filter(ours).collect();
                if !list.iter().any(|channel| busy[*channel]) {
                    continue;
                }
                self.mixed.clear();
                self.mixed.resize(half * list.len(), 0.0);
                residue.add(bits, &self.books, &mut [&mut self.mixed], &mut self.kinds);
                for (at, channel) in list.iter().enumerate() {
                    self.lines[*channel].iter_mut().zip(self.mixed[at..].iter().step_by(list.len())).for_each(|(line, value)| *line = *value);
                }
            } else {
                let mut lists: Vec<&mut [f32]> =
                    self.lines.iter_mut().enumerate().filter(|(channel, _)| ours(channel) && busy[*channel]).map(|(_, lines)| &mut lines[..]).collect();
                if !lists.is_empty() {
                    residue.add(bits, &self.books, &mut lists, &mut self.kinds);
                }
            }
        }
        // Пара записана как «больший из двух и насколько меньше другой».
        for (first, second) in mapping.pairs.iter().rev() {
            let Ok([first, second]) = self.lines.get_disjoint_mut([*first, *second]) else { continue };
            for (first, second) in first.iter_mut().zip(second) {
                let (most, less) = (*first, *second);
                let other = if (most > 0.0) == (less > 0.0) { most - less } else { most + less };
                (*first, *second) = if less > 0.0 { (most, other) } else { (other, most) };
            }
        }
        for channel in 0..self.channels {
            let lines = &mut self.lines[channel];
            if self.heights[channel].is_empty() {
                lines.fill(0.0);
            } else {
                self.floors[mapping.kinds[mapping.which[channel]].0].draw(&self.heights[channel], &self.loud, lines);
                waves.sound(lines, &mut self.work);
            }
        }
        self.join(long, left, right, out);
        let count = if self.before == 0 { 0 } else { (self.before + size) / 4 };
        self.before = size;
        count
    }

    /// Сложить начало этого блока с концом прошлого и запомнить его конец.
    fn join(&mut self, long: bool, left: bool, right: bool, out: &mut Vec<f32>) {
        let waves = &self.waves[usize::from(long)];
        let (size, before) = (waves.size, self.before);
        let count = (before + size) / 4;
        if before > 0 {
            out.resize(count * self.channels, 0.0);
        }
        // Где начинается подъём громкости и какой он длины: у края рядом с коротким блоком — как у короткого.
        let edge = |same: bool| {
            let slope = &self.slopes[usize::from(long && same)];
            (size / 4 - slope.len() / 2, slope)
        };
        let ((rise, up), (fall, down)) = (edge(left), edge(right));
        for (channel, (middle, tail)) in self.lines.iter().zip(&mut self.tails).enumerate() {
            if before > 0 {
                for (at, to) in out[channel..].iter_mut().step_by(self.channels).enumerate() {
                    let mut value = tail.get(at).copied().unwrap_or(0.0);
                    // Середина прошлого блока — в начале куска, середина этого — в конце.
                    let place = (at + size / 4) as isize - (before / 4) as isize - rise as isize;
                    if place >= 0 {
                        let place = place as usize;
                        value += waves.sample(middle, place + rise) * up.get(place).copied().unwrap_or(1.0);
                    }
                    *to = value;
                }
            }
            tail.clear();
            tail.extend((0..fall + down.len()).map(|at| {
                let louder = if at < fall { 1.0 } else { down[down.len() - 1 - (at - fall)] };
                waves.sample(middle, size / 2 + at) * louder
            }));
        }
    }
}
