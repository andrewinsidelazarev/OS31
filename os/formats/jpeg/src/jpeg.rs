//! JPEG: обычный и прогрессивный, серый, цветной и CMYK, любое прореживание цвета.
//!
//! УМЕНЬШЕНИЕ. JPEG хранит квадраты 8×8 не точками, а волнами: от самой плавной до самой частой. Нужна картинка вдвое меньше — берём из
//! квадрата только четверть волн, самых плавных, и сразу получаем 4×4 точки. Так же цвет, записанный реже яркости, растягивается до её
//! размера: из тех же 8×8 волн — 16×16 точек. Поэтому у каждой составляющей свой размер квадрата, `nx`×`ny`, а преобразование одно.
//!
//! ОБЫЧНЫЙ файл разбирается полосами и памяти почти не просит. У ПРОГРЕССИВНОГО каждый проход уточняет все квадраты сразу, поэтому волны
//! приходится держать до конца, но только нужные: по остальным помнится один разряд — ноль там или нет. Без него следующий проход не
//! прочесть.
use os::codec::{Fit, Source, add, room};
use os::{Error, Result, alloc::vec::Vec};

/// Порядок волн в файле: от плавных к частым. Хвост — на случай, если испорченный файл выйдет за конец.
const ZIGZAG: [u8; 80] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43,
    36, //
    29, 22, 15, 23, 30, 37, 44, 51, 58, 59, 52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63,
    63,
];
/// Место волны в квадрате: номер в строке и строка.
fn place(k: usize) -> (usize, usize) {
    let at = usize::from(ZIGZAG[k]);
    (at & 7, at >> 3)
}

struct Huffman {
    /// Длина << 8 | знак; 0 — код длиннее девяти разрядов.
    fast: [u16; 512],
    limit: [i32; 18],
    shift: [i32; 17],
    sign: [u8; 256],
}
impl Huffman {
    fn new(count: &[u8], signs: &[u8]) -> Result<Huffman> {
        let mut h = Huffman { fast: [0; 512], limit: [0; 18], shift: [0; 17], sign: [0; 256] };
        h.sign[..signs.len()].copy_from_slice(signs);
        let (mut code, mut k) = (0usize, 0usize);
        for n in 1..=16 {
            h.shift[n] = k as i32 - code as i32;
            for _ in 0..count[n - 1] {
                if n <= 9 {
                    let from = code << (9 - n);
                    h.fast.get_mut(from..from + (1 << (9 - n))).ok_or(Error::BAD_VALUE)?.fill((n << 8) as u16 | u16::from(h.sign[k]));
                }
                (code, k) = (code + 1, k + 1);
            }
            if code > 1 << n {
                return Err(Error::BAD_VALUE);
            }
            h.limit[n] = (code << (16 - n)) as i32;
            code <<= 1;
        }
        h.limit[17] = i32::MAX;
        Ok(h)
    }
}

/// Разряды старшим вперёд. Метка (0xFF и не ноль) кончает кусок: дальше в нём одни нули.
struct Stream<'s, 'f> {
    source: &'s mut Source<'f>,
    hold: u32,
    have: u32,
    marker: u8,
    /// Столько байтов взято уже за концом куска.
    empty: u32,
}
impl Stream<'_, '_> {
    /// Байт после 0xFF: повторённые 0xFF — просто заполнение.
    fn after(&mut self) -> u8 {
        loop {
            match self.source.get() {
                Some(0xFF) => {}
                Some(b) => return b,
                None => return 0xD9,
            }
        }
    }
    fn fill(&mut self) {
        while self.have <= 24 {
            let mut byte = 0;
            if self.marker != 0 {
                self.empty += 1;
            } else {
                match self.source.get() {
                    Some(0xFF) => {
                        self.marker = self.after();
                        byte = if self.marker == 0 { 0xFF } else { 0 };
                    }
                    Some(b) => byte = b,
                    None => self.marker = 0xD9,
                }
            }
            self.hold |= u32::from(byte) << (24 - self.have);
            self.have += 8;
        }
    }
    fn drop(&mut self, n: u32) {
        self.hold <<= n;
        self.have -= n;
    }
    fn bits(&mut self, n: u32) -> i32 {
        if n == 0 {
            return 0;
        }
        if self.have < n {
            self.fill();
        }
        let value = self.hold >> (32 - n);
        self.drop(n);
        value as i32
    }
    /// Число со знаком из `n` разрядов.
    fn number(&mut self, n: u32) -> i32 {
        let value = self.bits(n);
        if n != 0 && value < 1 << (n - 1) { value - (1 << n) + 1 } else { value }
    }
    fn sign(&mut self, h: &Huffman) -> u8 {
        if self.have < 16 {
            self.fill();
        }
        let fast = h.fast[(self.hold >> 23) as usize];
        if fast != 0 {
            self.drop(u32::from(fast >> 8));
            return fast as u8;
        }
        let code = (self.hold >> 16) as i32;
        let n = (10..17).find(|&n| code < h.limit[n]);
        self.drop(n.unwrap_or(16) as u32);
        n.map_or(0, |n| h.sign[((code >> (16 - n)) + h.shift[n]) as usize & 255]) // испорчено: идём дальше, разметка ещё встретится
    }
    fn clean(&mut self) {
        (self.hold, self.have, self.empty) = (0, 0, 0);
    }
    /// Метка RST обычно уже прочитана. Нет — ищем её: так теряется только испорченный кусок.
    fn restart(&mut self) {
        self.clean();
        while self.marker == 0 {
            match self.source.get() {
                None => self.marker = 0xD9,
                Some(0xFF) => self.marker = self.after(),
                Some(_) => {}
            }
        }
        if (0xD0..=0xD7).contains(&self.marker) {
            self.marker = 0;
        }
    }
    /// Следующая метка — байт после 0xFF; лишнее между ними пропускаем.
    fn next_marker(&mut self) -> u8 {
        let mut marker = core::mem::take(&mut self.marker);
        while matches!(marker, 0 | 1 | 0xD0..=0xD8) {
            marker = match self.source.get() {
                None => 0xD9,
                Some(0xFF) => self.after(),
                Some(_) => 0,
            };
        }
        marker
    }
}

/// Во что превращается квадрат составляющей: столько точек и столько волн, сколько для них хватает.
#[derive(Default)]
struct Form {
    nx: usize,
    ny: usize,
    kx: usize,
    ky: usize,
    wave_x: Vec<f32>,
    wave_y: Vec<f32>,
    stride: usize,
}
fn waves(points: usize, waves: usize) -> Result<Vec<f32>> {
    let mut table = room(points * waves)?;
    for (x, line) in table.chunks_exact_mut(waves).enumerate() {
        for (u, to) in line.iter_mut().enumerate() {
            *to = if u == 0 { 0.353_553_39 } else { 0.5 * os::cos(((2 * x + 1) * u) as f32 * core::f32::consts::PI / (2 * points) as f32) };
        }
    }
    Ok(table)
}
impl Form {
    /// Волны одного квадрата — в точки: сначала сложить их вширь, потом вниз.
    fn paint(&self, quant: &[u16; 64], waves: &[i16], keep: usize, to: &mut [u8]) {
        let mut half = [[0f32; 32]; 8];
        let (mut rows, mut flat) = (0u32, true);
        for v in 0..self.ky {
            let line = &waves[v * keep..][..self.kx];
            let Some(last) = line.iter().rposition(|&w| w != 0) else { continue };
            flat &= v == 0 && last == 0;
            rows |= 1 << v;
            let mut real = [0f32; 8];
            for u in 0..=last {
                real[u] = (i32::from(line[u]) * i32::from(quant[v * 8 + u])) as f32;
            }
            for (to, wave) in half[v].iter_mut().zip(self.wave_x.chunks_exact(self.kx)) {
                *to = real[..=last].iter().zip(wave).map(|(r, w)| r * w).sum();
            }
        }
        // Дробное в целое Rust переводит с ограничением: меньше нуля станет нулём, больше 255 — 255.
        if flat {
            let same = if rows == 0 { 128 } else { (half[0][0] * 0.353_553_39 + 128.5) as u8 }; // весь квадрат одного цвета: так чаще всего
            to.chunks_mut(self.stride).take(self.ny).for_each(|line| line[..self.nx].fill(same));
            return;
        }
        for (line, wave) in to.chunks_mut(self.stride).zip(self.wave_y.chunks_exact(self.ky)) {
            let mut sum = [128.5f32; 32];
            for v in (0..self.ky).filter(|v| rows >> v & 1 != 0) {
                sum[..self.nx].iter_mut().zip(&half[v]).for_each(|(sum, half)| *sum += half * wave[v]);
            }
            line[..self.nx].iter_mut().zip(&sum).for_each(|(to, &sum)| *to = sum as u8);
        }
    }
}

/// Составляющая: яркость или один из цветов.
#[derive(Default)]
struct Part {
    id: u8,
    /// Сколько её квадратов в ячейке вширь и ввысь.
    h: usize,
    v: usize,
    /// Таблица квантования и таблицы Хаффмана.
    table: usize,
    dc: usize,
    ac: usize,
    /// Прошлое среднее.
    last: i16,
    /// Квадратов во всей картинке: с дополнением до ячейки и без него — так они идут, когда проход о ней одной.
    across: usize,
    down: usize,
    own_across: usize,
    own_down: usize,
    form: Form,
    /// Точки одного ряда ячеек.
    points: Vec<u8>,
    /// Прогрессивный: сколько волн хранить по каждой стороне, сами волны и какие из них не ноль.
    keep: usize,
    waves: Vec<i16>,
    seen: Vec<u64>,
}

/// Что делать с квадратами прохода.
#[derive(Clone, Copy, PartialEq)]
enum Work {
    /// Сразу в точки.
    Paint,
    /// Запомнить: составляющие идут по отдельности.
    Store,
    First,
    Refine,
}

struct Jpeg<'s, 'f, 't, 'h> {
    stream: Stream<'s, 'f>,
    fit: &'t mut Fit<'h>,
    quant: [[u16; 64]; 4],
    dc: [Option<Huffman>; 4],
    ac: [Option<Huffman>; 4],
    parts: Vec<Part>,
    width: usize,
    height: usize,
    most: (usize, usize),
    cells: (usize, usize),
    progressive: bool,
    /// Волны держатся до конца файла.
    stored: bool,
    begun: bool,
    /// Точек яркости из квадрата; размер, в котором картинка выходит.
    points: usize,
    out: (usize, usize),
    line: Vec<u8>,
    every: usize,
    adobe: Option<u8>,
    /// Проход: какие составляющие, какие волны, какие их разряды.
    now: Vec<usize>,
    work: Work,
    from: usize,
    to: usize,
    low: u32,
    skip: i32,
}

/// Квадрат обычного файла: среднее и волны.
fn block(stream: &mut Stream, dc: &Huffman, ac: &Huffman, last: &mut i16, waves: &mut [i16; 64]) {
    *waves = [0; 64];
    let n = stream.sign(dc) & 15;
    *last = last.wrapping_add(stream.number(n.into()) as i16);
    waves[0] = *last;
    let mut k = 1;
    while k < 64 {
        let s = stream.sign(ac);
        k += usize::from(s >> 4);
        if s & 15 != 0 {
            waves[usize::from(ZIGZAG[k])] = stream.number((s & 15).into()) as i16;
        } else if s != 0xF0 {
            break;
        }
        k += 1;
    }
}

/// Волны одного квадрата прогрессивного файла.
struct Kept<'a> {
    waves: &'a mut [i16],
    seen: Option<&'a mut u64>,
    keep: usize,
}
impl Kept<'_> {
    fn wave(&mut self, k: usize) -> Option<&mut i16> {
        let (u, v) = place(k);
        if u < self.keep && v < self.keep { Some(&mut self.waves[v * self.keep + u]) } else { None }
    }
    fn set(&mut self, k: usize, value: i32) {
        if let Some(wave) = self.wave(k) {
            *wave = value as i16;
        }
        if let Some(seen) = &mut self.seen {
            **seen |= 1 << k;
        }
    }
    fn known(&mut self, k: usize) -> bool {
        match &self.seen {
            Some(seen) => **seen >> k & 1 != 0,
            None => self.wave(k).is_some_and(|w| *w != 0),
        }
    }
    /// Первый проход по волнам `from…to`: значения без `low` младших разрядов.
    fn first(&mut self, stream: &mut Stream, ac: &Huffman, (from, to): (usize, usize), low: u32, skip: &mut i32) {
        if *skip > 0 {
            *skip -= 1;
            return;
        }
        let mut k = from;
        while k <= to {
            let s = stream.sign(ac);
            let (run, n) = (u32::from(s >> 4), u32::from(s & 15));
            if n == 0 && run < 15 {
                *skip = (1 << run) - 1 + stream.bits(run);
                return;
            }
            k += run as usize;
            if k > 63 {
                return;
            }
            if n != 0 {
                let value = stream.number(n) << low;
                self.set(k, value);
            }
            k += 1;
        }
    }
    /// Волна уже не нулевая: следующий разряд говорит, стала ли она больше.
    fn sharpen(&mut self, stream: &mut Stream, k: usize, bit: i16) {
        let more = stream.bits(1) != 0;
        if let Some(wave) = self.wave(k).filter(|wave| more && **wave & bit == 0) {
            *wave = if *wave >= 0 { wave.wrapping_add(bit) } else { wave.wrapping_sub(bit) };
        }
    }
    fn refine(&mut self, stream: &mut Stream, ac: &Huffman, (from, to): (usize, usize), low: u32, skip: &mut i32) {
        let bit = 1i16 << low;
        let mut k = from;
        while *skip == 0 && k <= to {
            let s = stream.sign(ac);
            let (mut run, mut value) = (u32::from(s >> 4), 0);
            if s & 15 != 0 {
                value = if stream.bits(1) != 0 { i32::from(bit) } else { -i32::from(bit) };
            } else if run < 15 {
                *skip = (1 << run) + stream.bits(run);
                break;
            }
            while k <= to {
                // run нулевых волн пропустить, встреченные ненулевые — уточнить
                if self.known(k) {
                    self.sharpen(stream, k, bit);
                } else if run == 0 {
                    break;
                } else {
                    run -= 1;
                }
                k += 1;
            }
            if value != 0 && k <= to {
                self.set(k, value);
            }
            k += 1;
        }
        if *skip > 0 {
            for k in k..=to {
                if self.known(k) {
                    self.sharpen(stream, k, bit);
                }
            }
            *skip -= 1;
        }
    }
}

impl Jpeg<'_, '_, '_, '_> {
    // ---- Размеры ----

    fn frame(&mut self, p: &[u8]) -> Result {
        let &[8, h1, h0, w1, w0, count @ (1 | 3 | 4), ref parts @ ..] = p else { return Err(Error::BAD_VALUE) };
        (self.width, self.height) = (u16::from_be_bytes([w1, w0]).into(), u16::from_be_bytes([h1, h0]).into());
        if self.width == 0 || self.height == 0 || parts.len() < usize::from(count) * 3 {
            return Err(Error::BAD_VALUE);
        }
        for p in parts.chunks_exact(3).take(count.into()) {
            let (h, v) = if count == 1 { (1, 1) } else { (usize::from(p[1] >> 4), usize::from(p[1] & 15)) }; // одной прореживать не относительно чего
            if !(1..=4).contains(&h) || !(1..=4).contains(&v) || p[2] > 3 {
                return Err(Error::BAD_VALUE);
            }
            self.most = (self.most.0.max(h), self.most.1.max(v));
            self.parts.push(Part { id: p[0], h, v, table: p[2].into(), ..Part::default() });
        }
        let most = self.most;
        self.cells = (self.width.div_ceil(most.0 * 8), self.height.div_ceil(most.1 * 8));
        for c in &mut self.parts {
            (c.across, c.down) = (self.cells.0 * c.h, self.cells.1 * c.v);
            c.own_across = (self.width * c.h).div_ceil(most.0).div_ceil(8);
            c.own_down = (self.height * c.v).div_ceil(most.1).div_ceil(8);
        }
        self.fit.size(self.width, self.height, false)
    }
    /// Можно ли брать из квадрата яркости `points` точек: у каждой составляющей квадрат должен выйти целым.
    fn suits(&self, points: usize) -> bool {
        self.parts.iter().all(|c| points * self.most.0 % c.h == 0 && points * self.most.1 % c.v == 0)
    }
    /// Память под такой размер.
    fn plan(&mut self, points: usize) -> Result {
        self.points = points;
        self.out = ((self.width * points).div_ceil(8), (self.height * points).div_ceil(8));
        for c in &mut self.parts {
            (c.waves, c.seen, c.points) = Default::default();
        }
        for c in &mut self.parts {
            let (nx, ny) = (points * self.most.0 / c.h, points * self.most.1 / c.v);
            let (kx, ky) = (nx.min(8), ny.min(8));
            c.keep = kx.max(ky).next_power_of_two();
            if self.stored {
                c.waves = room((c.across * c.down).checked_mul(c.keep * c.keep).ok_or(Error::TOO_BIG)?)?;
                if c.keep < 8 {
                    c.seen = room(c.across * c.down)?;
                }
            }
            c.form = Form { nx, ny, kx, ky, wave_x: waves(nx, kx)?, wave_y: waves(ny, ky)?, stride: c.across * nx };
            c.points = room(c.form.stride * c.v * ny)?;
        }
        self.line = room(self.out.0 * 3)?;
        self.fit.begin(self.out.0, self.out.1)
    }

    // ---- Проход ----

    fn cell(&mut self, part: usize, x: usize, y: usize) -> Result {
        let c = &mut self.parts[part];
        let at = y * c.across + x;
        if matches!(self.work, Work::Paint | Work::Store) {
            let (Some(dc), Some(ac)) = (&self.dc[c.dc], &self.ac[c.ac]) else { return Err(Error::BAD_VALUE) };
            let mut waves = [0; 64];
            block(&mut self.stream, dc, ac, &mut c.last, &mut waves);
            if self.work == Work::Paint {
                let from = y % c.v * c.form.ny * c.form.stride + x * c.form.nx;
                c.form.paint(&self.quant[c.table], &waves, 8, &mut c.points[from..]);
            } else {
                let to = &mut c.waves[at * c.keep * c.keep..][..c.keep * c.keep];
                to.chunks_exact_mut(c.keep).zip(waves.chunks_exact(8)).for_each(|(to, from)| to.copy_from_slice(&from[..c.keep]));
            }
            return Ok(());
        }
        let mut kept = Kept { waves: &mut c.waves[at * c.keep * c.keep..][..c.keep * c.keep], seen: c.seen.get_mut(at), keep: c.keep };
        if self.from == 0 {
            if self.work == Work::Refine {
                kept.waves[0] |= (self.stream.bits(1) << self.low) as i16;
                return Ok(());
            }
            let Some(dc) = &self.dc[c.dc] else { return Err(Error::BAD_VALUE) };
            let n = self.stream.sign(dc) & 15;
            c.last = c.last.wrapping_add(self.stream.number(n.into()) as i16);
            kept.waves[0] = c.last << self.low;
            return Ok(());
        }
        let Some(ac) = &self.ac[c.ac] else { return Err(Error::BAD_VALUE) };
        let range = (self.from, self.to);
        if self.work == Work::First {
            kept.first(&mut self.stream, ac, range, self.low, &mut self.skip)
        } else {
            kept.refine(&mut self.stream, ac, range, self.low, &mut self.skip)
        }
        Ok(())
    }
    /// Пора ли начинать новый кусок. `false` — файл оборвался: дальше только выдумывать.
    fn ready(&mut self, left: &mut usize) -> bool {
        if self.every != 0 {
            if *left == 0 {
                *left = self.every;
                self.stream.restart();
                self.skip = 0;
                self.parts.iter_mut().for_each(|c| c.last = 0);
            }
            *left -= 1;
        }
        self.stream.empty <= 8 || (0xD0..=0xD7).contains(&self.stream.marker)
    }
    /// Обойти квадраты в том порядке, в каком они записаны.
    fn walk(&mut self) -> Result {
        let mut left = self.every;
        if let (&[part], true) = (&self.now[..], self.parts.len() > 1) {
            let (across, down) = (self.parts[part].own_across, self.parts[part].own_down);
            for at in 0..across * down {
                if !self.ready(&mut left) {
                    self.fit.torn();
                    break;
                }
                self.cell(part, at % across, at / across)?;
            }
            return Ok(());
        }
        for row in 0..self.cells.1 {
            for cell in 0..self.cells.0 {
                if !self.ready(&mut left) {
                    self.fit.torn();
                    return Ok(());
                }
                for i in 0..self.now.len() {
                    let part = self.now[i];
                    let (h, v) = (self.parts[part].h, self.parts[part].v);
                    for k in 0..h * v {
                        self.cell(part, cell * h + k % h, row * v + k / h)?;
                    }
                }
            }
            if self.work == Work::Paint {
                self.strip(row);
                if self.fit.full() {
                    break;
                }
            }
        }
        Ok(())
    }
    fn scan(&mut self, p: &[u8]) -> Result {
        let count = usize::from(*p.first().ok_or(Error::BAD_VALUE)?);
        if count < 1 || count > self.parts.len() || p.len() < 4 + count * 2 {
            return Err(Error::BAD_VALUE);
        }
        self.now.clear();
        for p in p[1..].chunks_exact(2).take(count) {
            let part = self.parts.iter().rposition(|c| c.id == p[0]).ok_or(Error::BAD_VALUE)?;
            (self.parts[part].dc, self.parts[part].ac) = (usize::from(p[1] >> 4), usize::from(p[1] & 15));
            if p[1] >> 4 > 3 || p[1] & 15 > 3 {
                return Err(Error::BAD_VALUE);
            }
            self.now.push(part);
        }
        let p = &p[1 + count * 2..];
        let high = p[2] >> 4;
        (self.from, self.to, self.low) = if self.progressive { (p[0].into(), p[1].into(), (p[2] & 15).into()) } else { (0, 63, 0) };
        if self.from > self.to || self.to > 63 || self.low > 13 || (self.from != 0 && count > 1) {
            return Err(Error::BAD_VALUE);
        }
        if !self.begun {
            // Первый проход: теперь ясно, сколько памяти нужно.
            self.stored = self.progressive || count < self.parts.len();
            let fit = [1, 2, 4].into_iter().find(|&points| points as f64 >= 8.0 * self.fit.scale() && self.suits(points)).unwrap_or(8);
            let sizes = [8, 4, 2, 1].into_iter().filter(|&points| points <= fit);
            let mut done = Err(Error::TOO_BIG);
            for points in sizes {
                if self.suits(points) {
                    done = self.plan(points); // не хватило памяти — картинка выйдет не такой чёткой
                }
                if done.is_ok() {
                    break;
                }
            }
            done?;
            self.begun = true;
        }
        self.work = match (self.progressive, self.stored) {
            (true, _) if high != 0 => Work::Refine,
            (true, _) => Work::First,
            (false, true) => Work::Store,
            (false, false) => Work::Paint,
        };
        self.stream.marker = 0;
        self.stream.clean();
        self.skip = 0;
        self.parts.iter_mut().for_each(|c| c.last = 0);
        self.walk()
    }

    /// Ряд ячеек готов: сложить составляющие в цвет.
    fn strip(&mut self, row: usize) {
        let rows = self.most.1 * self.points;
        let ids = [0, 1, 2].map(|i| self.parts.get(i).map_or(0, |c| c.id));
        // Цвета записаны как яркость и две разницы, если файл не говорит иного.
        let plain = match self.parts.len() {
            4 => self.adobe != Some(2),
            _ => self.adobe == Some(0) || (self.adobe.is_none() && ids == *b"RGB"),
        };
        for y in 0..rows.min(self.out.1.saturating_sub(row * rows)) {
            let line = |i: usize| self.parts.get(i).map_or(&[][..], |c: &Part| &c.points[y * c.form.stride..][..self.out.0]);
            let p: [&[u8]; 4] = core::array::from_fn(line);
            for (x, to) in self.line.chunks_exact_mut(3).enumerate() {
                if p[1].is_empty() {
                    to.fill(p[0][x]);
                    continue;
                }
                let color = [p[0][x], p[1][x], p[2][x]];
                to.copy_from_slice(&if plain { color } else { mixed(color) });
                if let Some(&black) = p[3].get(x) {
                    // CMYK из Photoshop записан наоборот: 255 — краски нет
                    let ink = |value: u8| u32::from(if self.adobe.is_some() { value } else { 255 - value });
                    to.iter_mut().for_each(|to| *to = ((ink(*to) * ink(black) + 127) / 255) as u8);
                }
            }
            self.fit.row(&self.line);
        }
    }

    // ---- Файл ----

    fn read(&mut self) -> Result {
        let mut turned = false;
        let mut buffer = room::<u8>(65536)?;
        let mut scans = 0;
        loop {
            let marker = self.stream.next_marker();
            if marker == 0xD9 {
                break;
            }
            let mut size = [0; 2];
            if self.stream.source.read(&mut size) < 2 {
                break;
            }
            let Some(size) = usize::from(u16::from_be_bytes(size)).checked_sub(2) else { break };
            let p = &mut buffer[..size];
            if self.stream.source.read(p) < size {
                self.fit.torn(); // оборвался между проходами
                break;
            }
            match marker {
                0xDB => {
                    let mut p = &p[..];
                    while let Some((&how, rest)) = p.split_first() {
                        let wide = if how >> 4 == 0 { 1 } else { 2 };
                        let Some((values, rest)) = rest.split_at_checked(64 * wide) else { break };
                        for (value, &at) in values.chunks_exact(wide).zip(&ZIGZAG) {
                            self.quant[usize::from(how & 3)][usize::from(at)] = value.iter().fold(0, |sum, &b| sum << 8 | u16::from(b));
                        }
                        p = rest;
                    }
                }
                0xC4 => {
                    let mut p = &p[..];
                    while let Some((head, rest)) = p.split_at_checked(17) {
                        let total = head[1..].iter().map(|&n| usize::from(n)).sum();
                        let (signs, rest) = rest.split_at_checked(total).filter(|_| total <= 256).ok_or(Error::BAD_VALUE)?;
                        let tables = if head[0] >> 4 == 0 { &mut self.dc } else { &mut self.ac };
                        tables[usize::from(head[0] & 3)] = Some(Huffman::new(&head[1..], signs)?);
                        p = rest;
                    }
                }
                0xC0..=0xC2 => {
                    if !self.parts.is_empty() {
                        return Err(Error::BAD_VALUE);
                    }
                    self.progressive = marker == 0xC2;
                    self.frame(p)?;
                }
                0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF => return Err(Error::BAD_VALUE), // без потерь или с арифметическим кодом: таких почти нет
                0xDD if size >= 2 => self.every = u16::from_be_bytes([p[0], p[1]]).into(),
                0xE1 if !turned && self.parts.is_empty() => {
                    if let Some(turn) = turn_from(p) {
                        self.fit.turn(turn);
                        turned = turn > 1;
                    }
                }
                0xEE if size >= 12 && p.starts_with(b"Adobe") => self.adobe = Some(p[11]),
                0xDA => {
                    if self.parts.is_empty() {
                        return Err(Error::BAD_VALUE);
                    }
                    if let Err(why) = self.scan(p) {
                        if self.begun {
                            break;
                        }
                        return Err(why);
                    }
                    scans += 1;
                    if !self.stored || scans > 200 {
                        break;
                    }
                }
                _ => {}
            }
        }
        if !self.begun {
            return Err(Error::BAD_VALUE);
        }
        for row in 0..if self.stored { self.cells.1 } else { 0 } {
            if self.fit.full() {
                break;
            }
            for Part { v, table, across, form, points, keep, waves, .. } in &mut self.parts {
                let blocks = waves[row * *v * *across * *keep * *keep..].chunks_exact(*keep * *keep).take(*v * *across);
                for (i, waves) in blocks.enumerate() {
                    form.paint(&self.quant[*table], waves, *keep, &mut points[i / *across * form.ny * form.stride + i % *across * form.nx..]);
                }
            }
            self.strip(row);
        }
        Ok(())
    }
}

/// Яркость и две разницы — в красный, зелёный, синий.
#[inline]
fn mixed([light, cb, cr]: [u8; 3]) -> [u8; 3] {
    let (light, cb, cr) = (i32::from(light), i32::from(cb) - 128, i32::from(cr) - 128);
    let level = |value: i32| value.clamp(0, 255) as u8;
    [level(light + ((91881 * cr + 32768) >> 16)), level(light + ((-22554 * cb - 46802 * cr + 32768) >> 16)), level(light + ((116_130 * cb + 32768) >> 16))]
}

/// Exif: как телефон держали, когда снимали.
fn turn_from(p: &[u8]) -> Option<u8> {
    let p = p.strip_prefix(b"Exif\0\0")?;
    let big = p.first()? == &b'M';
    let two = |at: usize| Some(usize::from(p.get(at..at + 2).map(|b| if big { u16::from_be_bytes([b[0], b[1]]) } else { u16::from_le_bytes([b[0], b[1]]) })?));
    let list = two(if big { 6 } else { 4 })?; // смещение списка — четыре байта, но больше 64 К здесь не бывает
    let entry = (0..two(list)?).map(|i| list + 2 + i * 12).find(|&at| two(at) == Some(0x0112))?;
    two(entry + 8).filter(|turn| (1..=8).contains(turn)).map(|turn| turn as u8)
}

pub fn read(source: &mut Source, fit: &mut Fit) -> Result {
    let mut parts = Vec::new();
    parts.try_reserve(4).map_err(|_| Error::NO_MEMORY)?;
    let mut now = Vec::new();
    add(&mut now, 0)?;
    let mut jpeg = Jpeg {
        stream: Stream { source, hold: 0, have: 0, marker: 0, empty: 0 },
        fit,
        quant: [[0; 64]; 4],
        dc: Default::default(),
        ac: Default::default(),
        parts,
        width: 0,
        height: 0,
        most: (1, 1),
        cells: (0, 0),
        progressive: false,
        stored: false,
        begun: false,
        points: 8,
        out: (0, 0),
        line: Vec::new(),
        every: 0,
        adobe: None,
        now,
        work: Work::Paint,
        from: 0,
        to: 63,
        low: 0,
        skip: 0,
    };
    jpeg.read()
}
