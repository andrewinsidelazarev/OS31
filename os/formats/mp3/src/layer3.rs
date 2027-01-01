//! Разбор одного кадра MP3 (ISO 11172-3 и 13818-3, слой III): байты → 1152 или 576 отсчётов на канал.
//!
//! КАК УСТРОЕН MP3. Ухо не слышит тихого рядом с громким, поэтому кодер хранит не сам звук, а его частоты, и те, что всё равно не
//! слышны, — грубо. Кадр — это одна или две гранулы, в каждой 576 частот на канал. Обратный путь — по шагам:
//!
//! ```text
//!  биты ─ коды Хаффмана ─▶ целые числа ─ шаг своей полосы ─▶ частоты ─ стерео ─▶ частоты каждого канала
//!       ─ переплетение краёв полос ─ обратное преобразование ─▶ 32 полосы по 18 отсчётов ─ окно ─▶ звук
//! ```
//! ЗАПАС БИТОВ. Трудному месту песни битов нужно больше, чем вмещает кадр. Поэтому лёгкие кадры оставляют место, и начало данных
//! следующего лежит в них: в каждом кадре сказано, на сколько байтов назад начинаются его данные. После перемотки этих байтов ещё нет,
//! и первые кадры молчат.
use crate::tables::{LONG, PAIRS, QUADS, SHORT, WINDOW};
use core::f32::consts::PI;
use os::{
    alloc::{boxed::Box, vec, vec::Vec},
    float,
};

/// Частот в грануле.
const LINES: usize = 576;
/// Больше этого назад данные кадра не начинаются.
const BACK: usize = 511;
/// Гранула — это столько моментов, и в каждом по одному отсчёту на полосу.
const SLOTS: usize = 18;
const BANDS: usize = 32;
/// Окну нужны и прошлые моменты: столько.
const PAST: usize = 15;

/// Заголовок кадра: четыре байта в его начале.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Header {
    /// 0 — MPEG-1, 1 — MPEG-2, 2 — MPEG-2.5.
    version: usize,
    /// Которая из трёх частот своей версии.
    rate_at: usize,
    /// Килобитов в секунду.
    pub bitrate: u32,
    padding: bool,
    crc: bool,
    /// Каналы: 0 — два, 1 — два со сжатием вместе, 2 — два независимых, 3 — один.
    mode: u8,
    /// Как каналы сжаты вместе: 1 — общие высокие частоты, 2 — сумма и разность.
    joint: u8,
}
impl Header {
    pub fn read(bytes: &[u8]) -> Option<Header> {
        const FAST: [u32; 16] = [0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 0];
        const SLOW: [u32; 16] = [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160, 0];
        let &[first, second, third, fourth, ..] = bytes else { return None };
        // Одиннадцать единиц подряд, известная версия, слой III.
        if first != 0xFF || second & 0xE0 != 0xE0 || second & 0x18 == 0x08 || second & 0x06 != 0x02 {
            return None;
        }
        let version = match second & 0x18 {
            0x18 => 0,
            0x10 => 1,
            _ => 2,
        };
        let bitrate = (if version == 0 { FAST } else { SLOW })[usize::from(third >> 4)];
        let rate_at = usize::from(third >> 2 & 3);
        // Нулевая скорость значит «размер кадра не сказан»: таких файлов почти нет, и кадра без размера не найти.
        if bitrate == 0 || rate_at == 3 {
            return None;
        }
        Some(Header {
            version,
            rate_at,
            bitrate,
            padding: third & 2 != 0,
            crc: second & 1 == 0,
            mode: fourth >> 6,
            joint: if fourth >> 6 == 1 { fourth >> 4 & 3 } else { 0 },
        })
    }
    pub fn rate(&self) -> u32 {
        [44100, 48000, 32000][self.rate_at] >> self.version
    }
    pub fn channels(&self) -> usize {
        if self.mode == 3 { 1 } else { 2 }
    }
    /// Гранул в кадре.
    fn granules(&self) -> usize {
        if self.version == 0 { 2 } else { 1 }
    }
    /// Отсчётов на канал в кадре.
    pub fn frames(&self) -> usize {
        self.granules() * LINES
    }
    /// Байтов в кадре вместе с заголовком.
    pub fn size(&self) -> usize {
        self.frames() / 8 * self.bitrate as usize * 1000 / self.rate() as usize + usize::from(self.padding)
    }
    /// Сколько байтов занимает описание гранул.
    pub fn side(&self) -> usize {
        match (self.version, self.channels()) {
            (0, 1) => 17,
            (0, _) => 32,
            (_, 1) => 9,
            _ => 17,
        }
    }
    /// Кадр той же песни: версия, частота и число каналов посреди файла не меняются.
    pub fn same(&self, other: &Header) -> bool {
        self.version == other.version && self.rate_at == other.rate_at && self.channels() == other.channels()
    }
}

/// Биты по порядку, старший — первым. За концом данных — нули. Байты заранее сложены по четыре ([`pack`]): тогда любые 32 бита подряд
/// лежат в двух соседних числах, и достать их — десяток команд без единого условия.
struct Bits<'a> {
    words: &'a [u32],
    /// Который бит следующий.
    at: usize,
}
impl Bits<'_> {
    /// Следующие 32 бита, не забирая их.
    #[inline(always)]
    fn peek(&self) -> u32 {
        let Some(&[now, next]) = self.words.get(self.at >> 5..).and_then(|rest| rest.first_chunk()) else { return 0 };
        let shift = self.at as u32 & 31;
        now << shift | next >> 1 >> (31 - shift)
    }
    #[inline(always)]
    fn take(&mut self, count: u32) -> u32 {
        if count == 0 {
            return 0;
        }
        let value = self.peek() >> (32 - count);
        self.at += count as usize;
        value
    }
    fn flag(&mut self) -> bool {
        self.take(1) != 0
    }
}
/// Сложить байты по четыре, старший — первым. В конце — запас нулей: читают всегда по два числа.
fn pack(bytes: &[u8], words: &mut Vec<u32>) {
    words.clear();
    let (whole, rest) = bytes.as_chunks();
    words.extend(whole.iter().map(|four| u32::from_be_bytes(*four)));
    let mut last = [0; 4];
    last[..rest.len()].copy_from_slice(rest);
    words.extend([u32::from_be_bytes(last), 0, 0]);
}

/// Одна таблица кодов Хаффмана.
struct Codes {
    /// Ответ сразу по восьми битам: символ и длина. Нулевая длина — слово длиннее.
    quick: Box<[(u8, u8); 256]>,
    /// Все слова по порядку: слово, прижатое к старшему биту, символ, длина.
    words: Vec<(u32, u8, u8)>,
}
impl Codes {
    /// `pair` — в записи два числа, а не одно.
    fn new(text: &[u8], pair: bool) -> Codes {
        let digit = |sign: u8| if sign.is_ascii_digit() { sign - b'0' } else { sign - b'a' + 10 };
        let mut codes = Codes { quick: Box::new([(0, 0); 256]), words: Vec::new() };
        let mut word: u32 = 0;
        for one in text.chunks_exact(if pair { 3 } else { 2 }) {
            let symbol = if pair { digit(one[0]) << 4 | digit(one[1]) } else { digit(one[0]) };
            let long = one[one.len() - 1] - b'a' + 1;
            codes.words.push((word, symbol, long));
            if long <= 8 {
                let from = (word >> 24) as usize;
                codes.quick[from..from + (1 << (8 - long))].fill((symbol, long));
            }
            word = word.wrapping_add(1 << (32 - long)); // после последнего слова — ровно ноль: код полный
        }
        codes
    }
    /// Символ, с которого начинаются эти биты, и его длина.
    #[inline(always)]
    fn read(&self, next: u32) -> (u8, u8) {
        let quick = self.quick[(next >> 24) as usize];
        if quick.1 == 0 { self.long(next) } else { quick }
    }
    /// Длинные слова редки. Нужное — последнее из тех, что не больше прочитанного.
    #[cold]
    fn long(&self, next: u32) -> (u8, u8) {
        let at = self.words.partition_point(|word| word.0 <= next) - 1;
        (self.words[at].1, self.words[at].2)
    }
}

/// Что сказано о грануле одного канала.
#[derive(Clone, Copy, Default)]
struct Granule {
    /// Сколько битов занимают множители полос и сами частоты.
    size: usize,
    /// Пар больших чисел.
    big: usize,
    gain: i32,
    compress: u32,
    /// 0 — обычный блок, 1 — перед коротким, 2 — три коротких, 3 — после короткого.
    block: u8,
    /// Нижние полосы — длинные, остальные — короткие.
    mixed: bool,
    tables: [u8; 3],
    quieter: [i32; 3],
    /// Где кончаются первая и вторая области: у каждой своя таблица.
    ends: [usize; 2],
    high: bool,
    scale: u32,
    quads: bool,
}

/// Полосы гранулы подряд: ширина и которое из трёх коротких окон (у длинных — всегда нулевое).
struct Bands {
    widths: [u8; 39],
    count: usize,
    /// Сколько первых полос — длинные.
    long: usize,
}
impl Bands {
    fn new(header: &Header, granule: &Granule) -> Bands {
        let at = header.version * 3 + header.rate_at;
        let mut bands = Bands { widths: [0; 39], count: 22, long: 22 };
        if granule.block != 2 {
            bands.widths[..22].copy_from_slice(&LONG[at]);
            return bands;
        }
        let first = if granule.mixed { 3 } else { 0 };
        bands.long = if !granule.mixed {
            0
        } else if header.version == 0 {
            8
        } else {
            6
        };
        bands.widths[..bands.long].copy_from_slice(&LONG[at][..bands.long]);
        bands.count = bands.long;
        for width in &SHORT[at][first..] {
            bands.widths[bands.count..bands.count + 3].fill(*width);
            bands.count += 3;
        }
        bands
    }
}

/// То, что переходит от гранулы к грануле у одного канала.
struct Channel {
    /// Множители полос: вторая гранула может взять их у первой.
    factors: [u8; 40],
    /// Вторая половина каждого блока складывается с первой половиной следующего.
    tail: [[f32; SLOTS]; BANDS],
    /// Полосы после косинусного преобразования: сперва прошлые моменты, за ними — моменты этой гранулы.
    waves: [[f32; BANDS]; PAST + SLOTS],
}
impl Channel {
    const NEW: Channel = Channel { factors: [0; 40], tail: [[0.0; SLOTS]; BANDS], waves: [[0.0; BANDS]; PAST + SLOTS] };
}

pub struct Decoder {
    pairs: Vec<(u8, Codes)>,
    quads: Codes,
    /// Число в степени 4/3: так кодер записал громкие частоты грубее тихих.
    powers: Vec<f32>,
    /// Косинусы обратного преобразования для 6 частот. Для 18 есть быстрый способ ([`eighteen`]), и ему нужны только эти повороты.
    short: [[f32; 6]; 6],
    turns: [(f32, f32); 9],
    /// Окна четырёх видов блока; у короткого — двенадцать чисел. Вторые четыре — для нечётных полос: в них частоты идут задом наперёд, и
    /// выправляет это перемена знака через раз.
    windows: [[[f32; 36]; 4]; 2],
    /// Переплетение краёв соседних полос.
    twist: [(f32, f32); 8],
    /// Делители быстрого косинусного преобразования: для 32, 16, 8, 4 и 2 чисел подряд.
    halves: [f32; 31],
    /// Окно, разложенное в том порядке, в каком его читает [`listen`].
    window: Box<[[f32; 16]; 17]>,
    channels: Box<[Channel; 2]>,
    /// Данные прошлых кадров, а за ними — этого. И они же числами.
    store: Vec<u8>,
    words: Vec<u32>,
    values: Box<[i32; LINES]>,
    lines: Box<[[f32; LINES]; 2]>,
}

impl Decoder {
    pub fn new() -> Decoder {
        let mut powers = vec![0.0; 8207];
        let mut root: f32 = 1.0;
        for (number, power) in powers.iter_mut().enumerate().skip(1) {
            // Кубический корень по Ньютону, начиная с корня предыдущего числа: он почти тот же.
            for _ in 0..if number < 32 { 5 } else { 2 } {
                root -= (root - number as f32 / (root * root)) / 3.0;
            }
            *power = number as f32 * root;
        }
        let table = |size: usize, row: usize, column: usize| float::cos(PI / (4 * size) as f32 * ((2 * row + 1) * (2 * column + 1) % (8 * size)) as f32);
        let mut windows = [[[0.0; 36]; 4]; 2];
        for at in 0..36 {
            let wave = float::sin(PI / 36.0 * (at as f32 + 0.5));
            let steep = |from: usize| float::sin(PI / 12.0 * (at as f32 - from as f32 + 0.5));
            let shapes =
                [wave, [wave, wave, wave, 1.0, steep(18), 0.0][at / 6], if at < 12 { steep(0) } else { 0.0 }, [0.0, steep(6), 1.0, wave, wave, wave][at / 6]];
            for (kind, shape) in shapes.into_iter().enumerate() {
                windows[0][kind][at] = shape;
                windows[1][kind][at] = if at & 1 == 1 && kind != 2 { -shape } else { shape }; // у коротких знак меняет тот, кто их складывает
            }
        }
        let mut halves = [0.0; 31];
        let mut from = 0;
        for size in [32, 16, 8, 4, 2] {
            for at in 0..size / 2 {
                halves[from + at] = 0.5 / float::cos(PI / size as f32 * (at as f32 + 0.5));
            }
            from += size / 2;
        }
        let mut whole = [0.0; 512];
        for (at, value) in WINDOW.iter().enumerate() {
            let value = *value as f32 / 65536.0;
            if at > 0 {
                whole[512 - at] = if at % 64 == 0 { value } else { -value };
            }
            whole[at] = value;
        }
        let window = Box::new(core::array::from_fn(|row| core::array::from_fn(|at| whole[row + 32 * at])));
        Decoder {
            pairs: PAIRS.iter().map(|(number, text)| (*number, Codes::new(text, true))).collect(),
            quads: Codes::new(QUADS, false),
            powers,
            turns: core::array::from_fn(|at| (table(18, at, 0), float::sin(PI / 72.0 * (2 * at + 1) as f32))),
            short: core::array::from_fn(|row| core::array::from_fn(|column| table(6, row, column))),
            windows,
            twist: [-0.6, -0.535, -0.33, -0.185, -0.095, -0.041, -0.0142, -0.0037].map(|c: f32| (1.0 / float::sqrt(1.0 + c * c), c / float::sqrt(1.0 + c * c))),
            halves,
            window,
            channels: Box::new([Channel::NEW; 2]),
            store: Vec::with_capacity(BACK + 2048),
            words: Vec::with_capacity((BACK + 2048) / 4 + 3),
            values: Box::new([0; LINES]),
            lines: Box::new([[0.0; LINES]; 2]),
        }
    }
    /// После перемотки прошлые кадры ни при чём.
    pub fn forget(&mut self) {
        self.store.clear();
        *self.channels = [Channel::NEW; 2];
    }

    /// Разобрать кадр целиком, с заголовком. Отсчёты — в конец `out`, каналы вперемежку. `false` — данных прошлых кадров ещё нет или кадр
    /// испорчен: вместо звука — тишина той же длины.
    pub fn frame(&mut self, header: &Header, frame: &[u8], out: &mut Vec<f32>) -> bool {
        let channels = header.channels();
        let from = out.len();
        out.resize(from + header.frames() * channels, 0.0);
        let start = 4 + if header.crc { 2 } else { 0 };
        let Some((side, data)) = frame.get(start..).and_then(|rest| rest.split_at_checked(header.side())) else { return false };
        pack(side, &mut self.words);
        let mut bits = Bits { words: &self.words, at: 0 };
        let back = bits.take(if header.version == 0 { 9 } else { 8 }) as usize;
        bits.at += match (header.version, channels) {
            (0, 1) => 5,
            (0, _) => 3,
            (_, 1) => 1,
            _ => 2,
        };
        // Какие из четырёх групп множителей вторая гранула берёт у первой.
        let mut shared = [0; 2];
        if header.version == 0 {
            shared[..channels].fill_with(|| bits.take(4));
        }
        let mut granules = [[Granule::default(); 2]; 2];
        let mut good = true;
        for granule in &mut granules[..header.granules()] {
            for one in &mut granule[..channels] {
                good &= one.read(header, &mut bits);
            }
        }
        // Данные этого кадра начинаются на `back` байтов раньше его собственных.
        let had = self.store.len();
        self.store.extend_from_slice(data);
        let good = good && back <= had;
        if good {
            pack(&self.store, &mut self.words);
            let words = core::mem::take(&mut self.words);
            let mut at = (had - back) * 8;
            for (number, granule) in granules[..header.granules()].iter().enumerate() {
                let sound = &mut out[from + number * LINES * channels..][..LINES * channels];
                at = self.granule(header, granule, number, &shared, &words, at, sound);
            }
            self.words = words;
        }
        let extra = self.store.len().saturating_sub(BACK);
        self.store.drain(..extra);
        good
    }

    /// Одна гранула: из битов — звук всех каналов. Ответ — с какого бита начинается следующая.
    #[allow(clippy::too_many_arguments)]
    fn granule(&mut self, header: &Header, granule: &[Granule; 2], number: usize, shared: &[u32; 2], words: &[u32], mut at: usize, sound: &mut [f32]) -> usize {
        let channels = header.channels();
        let both = header.joint & 2 != 0;
        let mut used = [0; 2]; // до какой частоты есть ненулевые
        let mut limits = [0; 40]; // у MPEG-2: какое положение между колонками значит «не задано»
        for channel in 0..channels {
            let one = &granule[channel];
            let mut bits = Bits { words, at };
            let end = at + one.size;
            let right = channel == 1 && header.joint & 1 != 0;
            if header.version == 0 {
                self.channels[channel].factors(&mut bits, one, if number == 1 { shared[channel] } else { 0 });
            } else {
                self.channels[channel].factors_low(&mut bits, one, right, &mut limits);
            }
            used[channel] = self.numbers(&mut bits, end, one);
            self.loudness(header, channel, one, used[channel], both);
            at = end;
        }
        if header.joint != 0 && channels == 2 {
            self.stereo(header, &granule[1], used[1], limits);
            used = [used[0].max(used[1]); 2];
        }
        for (channel, one) in granule[..channels].iter().enumerate() {
            self.order(header, one, channel, used[channel]);
            self.sound(header, one, channel, channels, &mut sound[channel..]);
        }
        at
    }

    /// Прочитать 576 чисел. Ответ — сколько первых могут быть не нулями.
    fn numbers(&mut self, bits: &mut Bits, end: usize, granule: &Granule) -> usize {
        let big = (granule.big * 2).min(LINES);
        let mut at = 0;
        for (area, table) in granule.tables.iter().enumerate() {
            let stop = if area < 2 { granule.ends[area].min(big) } else { big };
            // Таблицы с 16-й — это две, у которых к числу 15 добавляется столько-то битов.
            const EXTRA: [u32; 16] = [1, 2, 3, 4, 6, 8, 10, 13, 4, 5, 6, 7, 8, 9, 11, 13];
            let (known, extra) = match table {
                0..=15 => (*table, 0),
                _ => (if *table < 24 { 16 } else { 24 }, EXTRA[usize::from(*table) - 16]),
            };
            let Some((_, codes)) = self.pairs.iter().find(|(number, _)| *number == known) else {
                // Нулевая таблица: вся область — нули.
                self.values[at.min(stop)..stop].fill(0);
                at = at.max(stop);
                continue;
            };
            let (pairs, _) = self.values[at.min(stop)..stop].as_chunks_mut();
            for [first, second] in pairs {
                if bits.at >= end {
                    self.values[at..].fill(0); // биты гранулы кончились раньше: дальше тишина
                    return at;
                }
                let mut next = bits.peek();
                let (symbol, long) = codes.read(next);
                next <<= long;
                bits.at += usize::from(long);
                for (to, value) in [(first, symbol >> 4), (second, symbol & 15)] {
                    // Знак — следующий бит, и он уже прочитан: слово не длиннее 19 битов. У больших чисел перед знаком — добавка.
                    let mut size = i32::from(value);
                    if size == 15 && extra > 0 {
                        size += bits.take(extra) as i32;
                        next = bits.peek();
                    }
                    let some = u32::from(size != 0);
                    let minus = next.cast_signed() >> 31 & -(some as i32);
                    *to = (size ^ minus) - minus;
                    next <<= some;
                    bits.at += some as usize;
                }
                at += 2;
            }
        }
        // Дальше — только нули и единицы, по четыре сразу.
        while at + 4 <= LINES && bits.at < end {
            let mut next = bits.peek();
            let (four, long) = if granule.quads { (15 - (next >> 28) as u8, 4) } else { self.quads.read(next) };
            next <<= long;
            bits.at += usize::from(long);
            for place in 0..4 {
                let one = u32::from(four >> (3 - place) & 1);
                self.values[at + place] = one as i32 - (one << 1 & next >> 30) as i32;
                next <<= one;
                bits.at += one as usize;
            }
            if bits.at > end {
                break; // это уже чужие биты
            }
            at += 4;
        }
        self.values[at..].fill(0);
        at
    }

    /// Целые числа → частоты: степень 4/3 и шаг своей полосы.
    fn loudness(&mut self, header: &Header, channel: usize, granule: &Granule, used: usize, both: bool) {
        /// Прибавка к множителям верхних полос.
        const HIGHER: [i32; 22] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 3, 3, 3, 2, 0];
        const QUARTERS: [f32; 4] = [1.0, 1.189_207_1, core::f32::consts::SQRT_2, 1.681_792_8];
        let bands = Bands::new(header, granule);
        let lines = &mut self.lines[channel];
        let mut from = 0;
        for band in 0..bands.count {
            let to = from + usize::from(bands.widths[band]);
            if from < used {
                let factor = i32::from(self.channels[channel].factors[band]);
                let long = band < bands.long;
                let factor = if long && granule.high { factor + HIGHER[band] } else { factor };
                let quieter = if long { 0 } else { granule.quieter[(band - bands.long) % 3] * 8 };
                // Показатель степени двойки в четвертях. Сумму и разность каналов кодер записал в √2 раз громче: это ещё две четверти.
                let power = granule.gain - 210 - quieter - ((factor * 2) << granule.scale) - if both { 2 } else { 0 };
                let step = f32::from_bits(((power >> 2) + 127).clamp(1, 254).cast_unsigned() << 23) * QUARTERS[(power & 3) as usize];
                for (line, value) in lines[from..to].iter_mut().zip(&self.values[from..to]) {
                    let size = self.powers.get(value.unsigned_abs() as usize).map_or(0.0, |power| power * step);
                    *line = f32::from_bits(size.to_bits() | value.cast_unsigned() & 1 << 31); // знак — тот же старший бит
                }
            } else {
                lines[from..to].fill(0.0);
            }
            from = to;
        }
    }

    /// Два канала, сжатые вместе.
    fn stereo(&mut self, header: &Header, right: &Granule, used: usize, mut limits: [u8; 40]) {
        let bands = Bands::new(header, right);
        let both = header.joint & 2 != 0;
        let shared = header.joint & 1 != 0;
        // Общие высокие частоты начинаются там, где у правого канала кончились свои; у коротких блоков — в каждом окне отдельно.
        let mut last = [-1i32; 3];
        let mut positions = [0u8; 40];
        if shared {
            let mut from = 0;
            for band in 0..bands.count {
                let to = from + usize::from(bands.widths[band]);
                if from < used && self.lines[1][from..to].iter().any(|line| *line != 0.0) {
                    if band < bands.long { last = [band as i32; 3] } else { last[(band - bands.long) % 3] = band as i32 }
                }
                from = to;
            }
            positions = self.channels[1].factors;
            // Для последней полосы положение не записано: оно то же, что у предыдущей такой же.
            let step = if right.block == 2 { 3 } else { 1 };
            for band in bands.count - step..bands.count {
                (positions[band], limits[band]) = (positions[band - step], limits[band - step]);
            }
        }
        let [lefts, rights] = &mut *self.lines;
        let mut from = 0;
        for band in 0..bands.count {
            let to = from + usize::from(bands.widths[band]);
            let window = if band < bands.long { 0 } else { (band - bands.long) % 3 };
            let place = positions[band];
            let given = if header.version == 0 { place < 7 } else { limits[band] == 0 || place != limits[band] };
            let pairs = lefts[from..to].iter_mut().zip(&mut rights[from..to]);
            if shared && band as i32 > last[window] && given {
                let (left, right) = if header.version == 0 {
                    // Угол между колонками: от 0 — целиком справа — до 6 — целиком слева.
                    let angle = PI / 12.0 * f32::from(place);
                    let (sin, cos) = (float::sin(angle), float::cos(angle));
                    (sin / (sin + cos), cos / (sin + cos))
                } else {
                    let quieter =
                        (0..place.div_ceil(2)).fold(1.0, |sum, _| sum * if right.compress & 1 == 0 { 0.840_896_4 } else { core::f32::consts::FRAC_1_SQRT_2 });
                    if place & 1 == 1 { (quieter, 1.0) } else { (1.0, quieter) }
                };
                let louder = if both { core::f32::consts::SQRT_2 } else { 1.0 }; // вернуть то, что убавили ради суммы и разности
                pairs.for_each(|(l, r)| (*l, *r) = (*l * left * louder, *l * right * louder));
            } else if both {
                pairs.for_each(|(l, r)| (*l, *r) = (*l + *r, *l - *r));
            }
            from = to;
        }
    }

    /// Короткие блоки записаны окно за окном, а дальше нужны частота за частотой. И переплетение краёв полос.
    fn order(&mut self, header: &Header, granule: &Granule, channel: usize, used: usize) {
        let bands = Bands::new(header, granule);
        let lines = &mut self.lines[channel];
        let low: usize = bands.widths[..bands.long].iter().map(|width| usize::from(*width)).sum();
        if granule.block == 2 {
            let mut from = low;
            let mut part = [0.0; 3 * 66];
            for band in (bands.long..bands.count).step_by(3) {
                let width = usize::from(bands.widths[band]);
                for at in 0..width {
                    for window in 0..3 {
                        part[at * 3 + window] = lines[from + window * width + at];
                    }
                }
                lines[from..from + 3 * width].copy_from_slice(&part[..3 * width]);
                from += 3 * width;
            }
        }
        // У соседних полос края перекрываются: кодер это учёл, и вернуть нужно тем же поворотом. У коротких блоков его нет. Выше последней
        // ненулевой частоты поворачивать нечего.
        let edges = (if granule.block == 2 { low } else { LINES.min(used + 26) } / SLOTS).saturating_sub(1);
        let (strips, _) = lines.as_chunks_mut::<SLOTS>();
        for edge in 0..edges {
            let [below, above] = &mut strips[edge..edge + 2] else { return };
            for (at, &(cos, sin)) in self.twist.iter().enumerate() {
                let (low, high) = (below[SLOTS - 1 - at], above[at]);
                below[SLOTS - 1 - at] = float::fma(low, cos, -(high * sin));
                above[at] = float::fma(high, cos, low * sin);
            }
        }
    }

    /// Частоты → звук одного канала. `sound` — начиная со своего канала, через `step`.
    fn sound(&mut self, header: &Header, granule: &Granule, channel: usize, step: usize, sound: &mut [f32]) {
        let low = if granule.block != 2 || !granule.mixed {
            0
        } else if header.version == 2 && header.rate_at == 2 {
            4
        } else {
            2
        };
        let Channel { tail, waves, .. } = &mut self.channels[channel];
        let mut slots = [[0.0; BANDS]; SLOTS]; // 18 моментов по 32 полосы
        for (strip, (lines, tail)) in self.lines[channel].as_chunks().0.iter().zip(tail).enumerate() {
            let block = if strip < low { 0 } else { granule.block };
            let windows = &self.windows[strip & 1];
            if lines.iter().all(|line| *line == 0.0) {
                // Полоса молчит: остался только хвост прошлого блока.
                for (slot, tail) in slots.iter_mut().zip(tail) {
                    slot[strip] = core::mem::take(tail);
                }
            } else if block == 2 {
                let mut wave = [0.0; 36];
                for window in 0..3 {
                    let sums: [f32; 6] = core::array::from_fn(|row| (0..6).fold(0.0, |sum, at| float::fma(self.short[row][at], lines[at * 3 + window], sum)));
                    for at in 0..12 {
                        let value = if at < 3 {
                            sums[at + 3]
                        } else if at < 9 {
                            -sums[8 - at]
                        } else {
                            -sums[at - 9]
                        };
                        wave[6 + 6 * window + at] += value * windows[2][at];
                    }
                }
                for (at, (slot, tail)) in slots.iter_mut().zip(tail).enumerate() {
                    let sign = if strip & at & 1 == 1 { -1.0 } else { 1.0 };
                    slot[strip] = wave[at] * sign + core::mem::replace(tail, wave[SLOTS + at] * sign);
                }
            } else {
                eighteen(lines, &windows[usize::from(block)], &self.turns, tail, &mut slots, strip);
            }
        }
        waves.copy_within(SLOTS.., 0);
        for (at, slot) in slots.iter().enumerate() {
            cosines(slot, &self.halves, &mut waves[PAST + at]);
            if let (Some(waves), Some(sound)) = (waves[at..].first_chunk(), sound.get_mut(at * BANDS * step..)) {
                listen(waves, &self.window, sound, step);
            }
        }
    }
}

/// Обратное преобразование длинного блока: 18 частот → 36 отсчётов, первая половина складывается с хвостом прошлого блока, вторая
/// становится новым хвостом.
///
/// В лоб это 18 сумм по 18 произведений. Но соседние частоты можно сложить и вычесть попарно, и тогда вместо одного преобразования для
/// восемнадцати хватает двух для девяти ([`nine`]) и поворота. А отсчётов разных там всего 18: каждый встречается дважды, со своей стороны
/// окна.
#[inline(never)]
fn eighteen(lines: &[f32; 18], window: &[f32; 36], turns: &[(f32, f32); 9], tail: &mut [f32; SLOTS], slots: &mut [[f32; BANDS]; SLOTS], strip: usize) {
    let sums = nine(core::array::from_fn(|at| if at == 0 { lines[0] } else { lines[2 * at - 1] + lines[2 * at] }));
    let rests = nine(core::array::from_fn(|at| if at == 0 { lines[17] } else { lines[17 - 2 * at] - lines[18 - 2 * at] }));
    for at in 0..9 {
        let (cos, sin) = turns[at];
        let (sum, rest) = (sums[at], if at & 1 == 1 { -rests[at] } else { rests[at] });
        let near = float::fma(sum, sin, -(rest * cos));
        let far = -float::fma(sum, cos, rest * sin);
        let (up, down) = (8 - at, 9 + at);
        slots[up][strip & 31] = float::fma(near, window[up], tail[up]);
        slots[down][strip & 31] = float::fma(-near, window[down], tail[down]);
        tail[up] = far * window[SLOTS + up];
        tail[down] = far * window[SLOTS + down];
    }
}
/// Преобразование девяти чисел: сумма `x[k] · cos(π/18 · (2n + 1) · k)` для каждого n. Чётные k дают для n и для 8 − n одно и то же, а нечётные —
/// одно и то же с разным знаком: считаем половину, потом складываем и вычитаем.
#[inline(always)]
fn nine(x: [f32; 9]) -> [f32; 9] {
    // Косинусы 10°, 20° и так далее до 80°.
    const C10: f32 = 0.984_807_75;
    const C20: f32 = 0.939_692_6;
    const C30: f32 = 0.866_025_4;
    const C40: f32 = 0.766_044_4;
    const C50: f32 = 0.642_787_6;
    const C70: f32 = 0.342_020_14;
    const C80: f32 = 0.173_648_18;
    use float::fma;
    let (base, flat, turn) = (fma(x[6], 0.5, x[0]), x[0] - x[6], x[2] - x[4] - x[8]);
    let even = [
        fma(x[2], C20, fma(x[4], C40, fma(x[8], C80, base))),
        fma(turn, 0.5, flat),
        fma(x[2], -C80, fma(x[4], -C20, fma(x[8], C40, base))),
        fma(x[2], -C40, fma(x[4], C80, fma(x[8], -C20, base))),
    ];
    let third = x[3] * C30;
    let odd = [
        fma(x[1], C10, fma(x[5], C50, fma(x[7], C70, third))),
        (x[1] - x[5] - x[7]) * C30,
        fma(x[1], C50, fma(x[5], -C70, fma(x[7], C10, -third))),
        fma(x[1], C70, fma(x[5], C10, fma(x[7], -C50, -third))),
    ];
    [
        even[0] + odd[0],
        even[1] + odd[1],
        even[2] + odd[2],
        even[3] + odd[3],
        flat - turn,
        even[3] - odd[3],
        even[2] - odd[2],
        even[1] - odd[1],
        even[0] - odd[0],
    ]
}

/// Окно: последние 16 моментов по 32 числа → 32 отсчёта звука.
///
/// По описанию формата здесь 512 произведений. Но отсчёты `row` и `32 − row` берут одни и те же числа, и половинки окна зеркальны:
/// множители у них тоже одни, только в обратном порядке. Поэтому считаем их парой и читаем всё вдвое реже.
#[inline(never)]
fn listen(waves: &[[f32; BANDS]; 16], window: &[[f32; 16]; 17], sound: &mut [f32], step: usize) {
    use float::fma;
    let Some(sound) = sound.get_mut(..31 * step + 1) else { return };
    // Последний момент лежит в конце. Чётные — считая от него — и нечётные входят в сумму по-разному.
    let (first, middle) = (&window[0], &window[16]);
    let (mut edge, mut half) = (0.0, 0.0);
    for at in 0..8 {
        let (even, odd) = (&waves[15 - 2 * at], &waves[14 - 2 * at]);
        edge = fma(even[16], first[2 * at], fma(-odd[16], first[2 * at + 1], edge));
        half = fma(-odd[0], middle[2 * at + 1], half);
    }
    sound[0] = edge;
    sound[16 * step] = half;
    for row in 1..16 {
        let window = &window[row];
        let (mut near, mut far) = (0.0, 0.0);
        for at in 0..8 {
            let (even, odd) = (waves[15 - 2 * at][16 + row], waves[14 - 2 * at][16 - row]);
            near = fma(even, window[2 * at], fma(-odd, window[2 * at + 1], near));
            far = fma(even, window[15 - 2 * at], fma(odd, window[14 - 2 * at], far));
        }
        sound[row * step] = near;
        sound[(32 - row) * step] = far;
    }
}

/// Косинусное преобразование 32 чисел: сумма `x[k] · cos(π/32 · (k + ½) · n)` для каждого n. Быстрый способ Ли: преобразование делится на два
/// вдвое меньших — для суммы и для разности первой половины с перевёрнутой второй, — а те снова на два.
#[inline(never)]
fn cosines(x: &[f32; 32], halves: &[f32; 31], out: &mut [f32; 32]) {
    let (outer, rest) = halves.split_at(16);
    let (inner, rest) = rest.split_at(8);
    let mut parts = [[0.0; 8]; 4];
    let [aa, ab, ba, bb] = &mut parts;
    // Первые два деления за один проход.
    for at in 0..8 {
        let (first, last, near, far) = (x[at], x[31 - at], x[15 - at], x[16 + at]);
        let (a, d) = (first + last, near + far);
        let (b, e) = ((first - last) * outer[at], (near - far) * outer[15 - at]);
        aa[at] = a + d;
        ab[at] = (a - d) * inner[at];
        ba[at] = b + e;
        bb[at] = (b - e) * inner[at];
    }
    let [aa, ab, ba, bb] = parts.map(|part| eight(&part, rest));
    // А обратно — тоже за один.
    for at in 0..8 {
        let next = |part: &[f32; 8]| if at < 7 { part[at + 1] } else { 0.0 };
        let odd = bb[at] + next(&bb);
        out[4 * at] = aa[at];
        out[4 * at + 1] = ba[at] + odd;
        out[4 * at + 2] = ab[at] + next(&ab);
        out[4 * at + 3] = odd + next(&ba);
    }
}
/// То же для восьми чисел. `halves` — делители для 8, 4 и 2.
#[inline(always)]
fn eight(x: &[f32; 8], halves: &[f32]) -> [f32; 8] {
    let Some(&[h0, h1, h2, h3, q0, q1, r]) = halves.first_chunk() else { return [0.0; 8] };
    let four = |a: f32, b: f32, c: f32, d: f32| {
        let (p, q, s, t) = (a + d, b + c, (a - d) * q0, (b - c) * q1);
        let last = (s - t) * r;
        [p + q, s + t + last, (p - q) * r, last]
    };
    let a = four(x[0] + x[7], x[1] + x[6], x[2] + x[5], x[3] + x[4]);
    let b = four((x[0] - x[7]) * h0, (x[1] - x[6]) * h1, (x[2] - x[5]) * h2, (x[3] - x[4]) * h3);
    [a[0], b[0] + b[1], a[1], b[1] + b[2], a[2], b[2] + b[3], a[3], b[3]]
}

impl Granule {
    /// Описание гранулы одного канала. `false` — такого не бывает: кадр испорчен.
    fn read(&mut self, header: &Header, bits: &mut Bits) -> bool {
        self.size = bits.take(12) as usize;
        self.big = bits.take(9) as usize;
        self.gain = bits.take(8) as i32;
        self.compress = bits.take(if header.version == 0 { 4 } else { 9 });
        let at = header.version * 3 + header.rate_at;
        let edge = |bands: usize| LONG[at][..bands.min(22)].iter().map(|width| usize::from(*width)).sum();
        if bits.flag() {
            self.block = bits.take(2) as u8;
            self.mixed = bits.flag();
            self.tables[..2].fill_with(|| bits.take(5) as u8);
            self.quieter.fill_with(|| bits.take(3) as i32);
            // Области здесь не записаны: первая — всегда восемь длинных полос или 36 коротких частот, третьей нет.
            self.ends = [if self.block == 2 { if at == 8 { 72 } else { 36 } } else { edge(8) }, LINES];
            if self.block == 0 {
                return false;
            }
        } else {
            self.tables.fill_with(|| bits.take(5) as u8);
            let first = bits.take(4) as usize + 1;
            self.ends = [edge(first), edge(first + bits.take(3) as usize + 1)];
        }
        // У MPEG-2 прибавка для верхних полос спрятана в способе записи множителей.
        self.high = if header.version == 0 { bits.flag() } else { self.compress >= 500 };
        self.scale = bits.take(1);
        self.quads = bits.flag();
        self.big <= LINES / 2
    }
}

impl Channel {
    /// Множители полос MPEG-1. `shared` — какие группы взять у первой гранулы.
    fn factors(&mut self, bits: &mut Bits, granule: &Granule, shared: u32) {
        const LOW: [u8; 16] = [0, 0, 0, 0, 3, 1, 1, 1, 2, 2, 2, 3, 3, 3, 4, 4];
        const HIGH: [u8; 16] = [0, 1, 2, 3, 0, 1, 2, 3, 1, 2, 3, 1, 2, 3, 2, 3];
        let (low, high) = (LOW[granule.compress as usize], HIGH[granule.compress as usize]);
        let groups: &[(usize, u8)] = match (granule.block, granule.mixed) {
            (2, false) => &[(18, low), (18, high)],
            (2, true) => &[(17, low), (18, high)],
            _ => &[(6, low), (5, low), (5, high), (5, high)],
        };
        let mut at = 0;
        for (number, &(count, size)) in groups.iter().enumerate() {
            if granule.block == 2 || shared & (8 >> number) == 0 {
                self.factors[at..at + count].fill_with(|| bits.take(size.into()) as u8);
            }
            at += count;
        }
        self.factors[at..].fill(0);
    }
    /// Множители полос MPEG-2: групп четыре, а сколько в них полос и битов, зависит от одного числа. `right` — правый канал с общими
    /// высокими частотами: у него вместо множителей — положение между колонками, и самое большое значит «не задано».
    fn factors_low(&mut self, bits: &mut Bits, granule: &Granule, right: bool, limits: &mut [u8; 40]) {
        /// Сколько полос в группах: у длинного блока, у коротких, у смешанного.
        const COUNTS: [[[u8; 4]; 3]; 6] = [
            [[6, 5, 5, 5], [9, 9, 9, 9], [6, 9, 9, 9]],
            [[6, 5, 7, 3], [9, 9, 12, 6], [6, 9, 12, 6]],
            [[11, 10, 0, 0], [18, 18, 0, 0], [15, 18, 0, 0]],
            [[7, 7, 7, 0], [12, 12, 12, 0], [6, 15, 12, 0]],
            [[6, 6, 6, 3], [12, 9, 9, 6], [6, 12, 9, 6]],
            [[8, 8, 5, 0], [15, 12, 9, 0], [6, 18, 9, 0]],
        ];
        let code = granule.compress;
        let (row, sizes) = if right {
            match code >> 1 {
                code @ 0..=179 => (3, [code / 36, code % 36 / 6, code % 6, 0]),
                code @ 180..=243 => (4, [(code - 180) >> 4, (code - 180) >> 2 & 3, (code - 180) & 3, 0]),
                code => (5, [(code - 244) / 3, (code - 244) % 3, 0, 0]),
            }
        } else {
            match code {
                0..=399 => (0, [(code >> 4) / 5, (code >> 4) % 5, code >> 2 & 3, code & 3]),
                400..=499 => (1, [((code - 400) >> 2) / 5, ((code - 400) >> 2) % 5, code & 3, 0]),
                _ => (2, [(code - 500) / 3, (code - 500) % 3, 0, 0]),
            }
        };
        let counts = COUNTS[row][if granule.block != 2 {
            0
        } else if granule.mixed {
            2
        } else {
            1
        }];
        let mut at = 0;
        for (count, size) in counts.into_iter().zip(sizes) {
            let to = at + usize::from(count);
            self.factors[at..to].fill_with(|| bits.take(size) as u8);
            if right {
                limits[at..to].fill((1u32 << size) as u8 - 1);
            }
            at = to;
        }
        self.factors[at..].fill(0);
    }
}
