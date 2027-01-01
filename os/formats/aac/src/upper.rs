//! Верхние частоты HE-AAC (в стандарте — SBR).
//!
//! ИДЕЯ. Верх спектра похож на низ: у скрипки и у тарелки обертоны идут тем же рисунком, только выше и тише. Поэтому в файле лежит лишь
//! нижняя половина частот, а верхнюю рисуем сами: копируем нижние полосы наверх и подгоняем громкость. Для подгонки в файле есть подсказки —
//! насколько громкой должна быть каждая группа полос в каждый кусочек времени, сколько в ней шума и нет ли там чистого тона, которого внизу
//! не было. Всё это — пара килобит в секунду вместо тридцати.
//!
//! ПОРЯДОК. Звук нижней половины → 32 полосы (`filters.rs`) → копии наверх → подгонка → 64 полосы → звук вдвое подробнее.
use crate::{
    bits::{Bits, Book},
    filters::{BANDS, Filters, Merge, SLOTS, Slot},
    lines::BLOCK,
    plan::{Plan, Range},
    stereo::Stereo,
    tables::{ENVELOPE, NOISE, STEREO},
    waves::{Point, turn},
};
use os::{
    Error, Result,
    alloc::{boxed::Box, vec, vec::Vec},
    codec::room,
    float::{exp2, fma, sqrt},
};

/// Полосы считаются на несколько столбиков вперёд: копиям нужны соседи по времени, стерео — тем более.
const AHEAD: usize = 8;
const EDGE: usize = 2;
const BLANK: Slot = [(0.0, 0.0); BANDS];

/// Общее для всех каналов.
pub struct Shared {
    books: Vec<Book>,
    stereo: Vec<Book>,
    filters: Filters,
    /// Черновики: копии нижних полос и готовые столбики двух каналов.
    high: Vec<Slot>,
    slots: [Vec<Slot>; 2],
}
impl Shared {
    pub fn new() -> Result<Shared> {
        let books = |codes: &[crate::tables::Code]| codes.iter().map(Book::new).collect::<Result<Vec<Book>>>();
        Ok(Shared {
            books: books(&ENVELOPE)?,
            stereo: books(&STEREO)?,
            filters: Filters::new()?,
            high: vec![BLANK; SLOTS + AHEAD],
            slots: [vec![BLANK; SLOTS], vec![BLANK; SLOTS]],
        })
    }
}

#[derive(Clone, Copy)]
struct Header {
    /// Шаг громкости — 3 дБ, а не полтора.
    rough: bool,
    range: Range,
    /// На сколько групп делить октаву, следя, чтобы усиление не выбивалось из соседей, и насколько ему это позволено.
    limits: u8,
    limit: u8,
    /// Громкость копий меряем в каждой полосе отдельно, а не всей группой.
    each: bool,
    /// Усиление меняется сразу, без сглаживания.
    sharp: bool,
}
impl Header {
    fn read(bits: &mut Bits) -> Header {
        let rough = bits.flag();
        let (start, stop, over) = (bits.take(4) as u8, bits.take(4) as u8, bits.take(3) as u8);
        bits.take(2);
        let (first, second) = (bits.flag(), bits.flag());
        let (scale, wide, noise) = if first { (bits.take(2) as u8, bits.flag(), bits.take(2) as u8) } else { (2, true, 2) };
        let range = Range { start, stop, over, scale, wide, noise };
        let (limits, limit) = if second { (bits.take(2) as u8, bits.take(2) as u8) } else { (2, 2) };
        let (each, sharp) = if second { (bits.flag(), bits.flag()) } else { (true, true) };
        Header { rough, range, limits, limit, each, sharp }
    }
}

/// Как кадр поделён по времени. Времён в кадре 16, у каждого по два столбика. Громкость задают на отрезок; резкий звук делит их неровно.
#[derive(Clone, Default)]
struct Grid {
    count: usize,
    times: [usize; 6],
    /// Мелкие группы полос у отрезка или крупные.
    fine: [bool; 5],
    noises: usize,
    noise_times: [usize; 3],
    /// Отрезок, с которого начинается удар.
    hit: Option<usize>,
    rough: bool,
}
impl Grid {
    fn read(bits: &mut Bits, rough: bool) -> Result<Grid> {
        let mut grid = Grid { rough, ..Grid::default() };
        let class = bits.take(2);
        let mut pointer = 0;
        if class == 0 {
            // Отрезки поровну.
            let power = bits.take(2);
            grid.count = 1 << power;
            if grid.count > 4 {
                return Err(Error::BAD_VALUE);
            }
            grid.rough &= grid.count > 1;
            grid.fine = [bits.flag(); 5];
            for at in 0..=grid.count {
                grid.times[at] = at * 16 >> power;
            }
        } else {
            // 1 — неровный конец, 2 — неровное начало, 3 — и то и другое. Границы отсчитываются от неровного края.
            let (late, tail) = (class & 2 != 0, class & 1 != 0);
            let from = if late { bits.take(2) as usize } else { 0 };
            let to = 16 + if tail { bits.take(2) as usize } else { 0 };
            let heads = if late { bits.take(2) as usize } else { 0 };
            let tails = if tail { bits.take(2) as usize } else { 0 };
            grid.count = heads + tails + 1;
            if grid.count > 5 {
                return Err(Error::BAD_VALUE);
            }
            (grid.times[0], grid.times[grid.count]) = (from, to);
            for at in 0..heads {
                grid.times[at + 1] = grid.times[at] + 2 * bits.take(2) as usize + 2;
            }
            for at in 0..tails {
                let place = grid.count - at;
                grid.times[place - 1] = grid.times[place].checked_sub(2 * bits.take(2) as usize + 2).ok_or(Error::BAD_VALUE)?;
            }
            pointer = bits.take((grid.count + 1).next_power_of_two().ilog2()) as usize;
            for at in 0..grid.count {
                grid.fine[if class == 1 { grid.count - 1 - at } else { at }] = bits.flag();
            }
            if pointer > grid.count + 1 {
                return Err(Error::BAD_VALUE);
            }
            grid.hit = match class {
                2 if pointer > 1 => Some(pointer - 1),
                1 | 3 if pointer > 0 => Some(grid.count + 1 - pointer),
                _ => None,
            };
        }
        if grid.times[..=grid.count].windows(2).any(|pair| pair[0] >= pair[1]) {
            return Err(Error::BAD_VALUE);
        }
        // Шум задан реже: один раз на кадр или два.
        grid.noises = grid.count.min(2);
        grid.noise_times[grid.noises] = grid.times[grid.count];
        grid.noise_times[0] = grid.times[0];
        if grid.noises == 2 {
            let middle = match (class, pointer) {
                (0, _) => grid.count / 2,
                (2, 0) => 1,
                (2, 1) => grid.count - 1,
                (2, _) => pointer - 1,
                _ => grid.count - pointer.saturating_sub(1).max(1),
            };
            grid.noise_times[1] = grid.times[middle];
        }
        Ok(grid)
    }
}

/// Один канал: что сказано о его верхних частотах и что помнится с прошлого кадра.
struct Side {
    grid: Grid,
    /// Числа громкости и шума: нулевая строка — последняя из прошлого кадра.
    loud: Box<[[i16; BANDS]; 6]>,
    loud_fine: bool,
    hiss: [[i16; 5]; 3],
    /// Насколько приглушать чистые тона в копиях: наверху их обычно меньше, чем внизу.
    soften: [u8; 5],
    soften_before: [u8; 5],
    blur: [f32; 5],
    /// В каких мелких группах стоит чистый тон, и в каких полосах он уже звучал.
    tones: [bool; BANDS],
    ringing: [bool; BANDS],
    /// Прошлый кадр кончился самым ударом.
    struck: bool,
    /// До какого времени дошёл прошлый кадр: 16 и чуть дальше.
    end: usize,
    /// Нижние полосы; первые восемь столбиков — из прошлого кадра. И верхние, которые прошлый кадр успел посчитать наперёд.
    low: Vec<[Point; 32]>,
    rest: [Slot; 6],
    /// Усиление и шум четырёх последних столбиков — для сглаживания.
    past: Vec<([f32; BANDS], [f32; BANDS])>,
    /// Который из них самый свежий: они лежат по кругу.
    newest: usize,
    noise: usize,
    phase: usize,
    sound: Vec<f32>,
    merge: Merge,
}
impl Side {
    fn new() -> Result<Side> {
        Ok(Side {
            grid: Grid::default(),
            loud: Box::new([[0; BANDS]; 6]),
            loud_fine: false,
            hiss: [[0; 5]; 3],
            soften: [0; 5],
            soften_before: [0; 5],
            blur: [0.0; 5],
            tones: [false; BANDS],
            ringing: [false; BANDS],
            struck: false,
            end: 16,
            low: room(SLOTS + AHEAD)?,
            rest: [BLANK; 6],
            past: Vec::new(),
            newest: 0,
            noise: 0,
            phase: 0,
            sound: room(288 + BLOCK)?,
            merge: Merge::new(),
        })
    }
    /// Начался новый кадр: последнее из прежнего становится «прошлым».
    fn next(&mut self) {
        let grid = &self.grid;
        if grid.count > 0 {
            self.loud[0] = self.loud[grid.count];
            self.loud_fine = grid.fine[grid.count - 1];
            self.hiss[0] = self.hiss[grid.noises];
            self.struck = grid.hit == Some(grid.count);
        }
        self.soften_before = self.soften;
    }
    /// Числа громкости: каждое — разностью с соседней группой или с этой же группой раньше.
    fn louds(&mut self, bits: &mut Bits, books: &[Book], plan: &Plan, ways: &[bool], second: bool) -> Result {
        let (rough, twice) = (self.grid.rough, 1 + i16::from(second));
        let kind = 4 * usize::from(rough) + 2 * usize::from(second);
        let middle = |book: usize| (ENVELOPE[book].signs.len() / 2) as i16;
        let odd = (plan.fine.len() - 1) % 2;
        for (at, &by_time) in ways.iter().enumerate() {
            let fine = self.grid.fine[at];
            let before = if at == 0 { self.loud_fine } else { self.grid.fine[at - 1] };
            let count = if fine { plan.fine.len() } else { plan.rough.len() } - 1;
            let mut value = 0;
            for band in 0..count {
                let step = |bits: &mut Bits, book: usize| (books[book].take(bits) as i16 - middle(book)) * twice;
                value = if by_time {
                    let from = match (before, fine) {
                        (true, false) => {
                            if band == 0 {
                                0
                            } else {
                                2 * band - odd
                            }
                        }
                        (false, true) => (band + odd) / 2,
                        _ => band,
                    };
                    self.loud[at][from] + step(bits, kind)
                } else if band == 0 {
                    bits.take(7 - u32::from(rough) - u32::from(second)) as i16 * twice
                } else {
                    value + step(bits, kind + 1)
                };
                if !(0..128).contains(&value) {
                    return Err(Error::BAD_VALUE);
                }
                self.loud[at + 1][band] = value;
            }
        }
        Ok(())
    }
    fn hisses(&mut self, bits: &mut Bits, books: &[Book], plan: &Plan, ways: &[bool], second: bool) -> Result {
        let twice = 1 + i16::from(second);
        let (by_time_book, book) = (8 + usize::from(second), 5 + 2 * usize::from(second));
        let middle = |book: usize| (ENVELOPE[book].signs.len() / 2) as i16;
        for (at, &by_time) in ways.iter().enumerate() {
            let mut value = 0;
            for band in 0..plan.noise.len() - 1 {
                let step = |bits: &mut Bits, book: usize| (books[book].take(bits) as i16 - middle(book)) * twice;
                value = if by_time {
                    self.hiss[at][band] + step(bits, by_time_book)
                } else if band == 0 {
                    bits.take(5) as i16 * twice
                } else {
                    value + step(bits, book)
                };
                if !(0..=30).contains(&value) {
                    return Err(Error::BAD_VALUE);
                }
                self.hiss[at + 1][band] = value;
            }
        }
        Ok(())
    }
}

pub struct Upper {
    header: Option<Header>,
    plan: Plan,
    /// Полосы размечены заново: сглаживать усиление не с чем.
    fresh: bool,
    /// В этом кадре подсказки были.
    ready: bool,
    /// Два канала записаны как «общая громкость» и «насколько левее».
    coupled: bool,
    sides: Vec<Side>,
    /// Первая верхняя полоса и сколько их было в прошлом кадре.
    before: (usize, usize),
    stereo: Option<Box<Stereo>>,
    /// Второй канал уже звучит по-своему.
    spread: bool,
}
impl Upper {
    pub fn new(channels: usize) -> Result<Upper> {
        let mut sides = Vec::new();
        for _ in 0..channels {
            sides.push(Side::new()?);
        }
        Ok(Upper { header: None, plan: Plan::default(), fresh: false, ready: false, coupled: false, sides, before: (32, 0), stereo: None, spread: false })
    }
    /// Прочитать подсказки. `rate` — номер частоты готового звука, `end` — где в кадре они кончаются.
    pub fn read(&mut self, bits: &mut Bits, shared: &Shared, rate: usize, end: usize) {
        self.ready = self.take(bits, shared, rate, end).is_ok() && bits.at <= end;
        if !self.ready {
            self.header = None; // дальше — без верхних частот, пока не придёт новый заголовок
        }
    }
    fn take(&mut self, bits: &mut Bits, shared: &Shared, rate: usize, end: usize) -> Result {
        if bits.take(4) == 14 {
            bits.take(10); // контрольная сумма
        }
        self.fresh = false;
        if bits.flag() {
            let header = Header::read(bits);
            if self.header.is_none_or(|old| old.range != header.range) {
                self.plan = Plan::new(rate, header.range, header.limits)?;
                self.fresh = true;
            } else if self.header.is_none_or(|old| old.limits != header.limits) {
                self.plan.limit(header.limits);
            }
            self.header = Some(header);
        }
        let header = self.header.ok_or(Error::NOT_FOUND)?;
        let (books, plan) = (&shared.books[..], &self.plan);
        self.sides.iter_mut().for_each(Side::next);
        let two = self.sides.len() == 2;
        if bits.flag() {
            bits.take(if two { 8 } else { 4 });
        }
        self.coupled = two && bits.flag();
        let mut ways = [[false; 7]; 2];
        for (number, side) in self.sides.iter_mut().enumerate() {
            if number == 0 || !self.coupled {
                side.grid = Grid::read(bits, header.rough)?;
            }
        }
        if self.coupled {
            self.sides[1].grid = self.sides[0].grid.clone();
        }
        for (side, ways) in self.sides.iter().zip(&mut ways) {
            ways[..side.grid.count + side.grid.noises].fill_with(|| bits.flag());
        }
        for (number, side) in self.sides.iter_mut().enumerate() {
            if number == 0 || !self.coupled {
                side.soften[..plan.noise.len() - 1].fill_with(|| bits.take(2) as u8);
            }
        }
        if self.coupled {
            self.sides[1].soften = self.sides[0].soften;
        }
        let split = |side: &Side, ways: [bool; 7]| {
            let (mut loud, mut hiss) = ([false; 5], [false; 2]);
            loud[..side.grid.count].copy_from_slice(&ways[..side.grid.count]);
            hiss[..side.grid.noises].copy_from_slice(&ways[side.grid.count..side.grid.count + side.grid.noises]);
            (loud, hiss)
        };
        // У пары с общей громкостью сначала идёт всё о первом канале, потом всё о втором; у обычной — сначала громкости обоих.
        for (number, side) in self.sides.iter_mut().enumerate() {
            let (loud, hiss) = split(side, ways[number]);
            side.louds(bits, books, plan, &loud[..side.grid.count], number == 1 && self.coupled)?;
            if self.coupled {
                side.hisses(bits, books, plan, &hiss[..side.grid.noises], number == 1)?;
            }
        }
        for (number, side) in self.sides.iter_mut().enumerate() {
            if !self.coupled {
                let (_, hiss) = split(side, ways[number]);
                side.hisses(bits, books, plan, &hiss[..side.grid.noises], false)?;
            }
        }
        for side in &mut self.sides {
            side.tones.fill(false);
            if bits.flag() {
                side.tones[..plan.fine.len() - 1].fill_with(|| bits.flag());
            }
        }
        if bits.flag() {
            let mut size = bits.take(4) as usize;
            size += if size == 15 { bits.take(8) as usize } else { 0 };
            let last = (bits.at + size * 8).min(end);
            // Добавка к добавке: как из одного канала сделать два.
            if !two && bits.at + 2 <= last && bits.take(2) == 2 {
                if self.stereo.is_none() {
                    self.stereo = Some(Box::new(Stereo::new()?));
                }
                if let Some(stereo) = &mut self.stereo {
                    stereo.read(bits, &shared.stereo, last);
                }
            }
            bits.at = last;
        }
        if bits.at > end { Err(Error::BAD_VALUE) } else { Ok(()) }
    }
    /// Сделать звук вдвое подробнее. `sound` — каналы по [`BLOCK`] отсчётов, `out` — по `2 × BLOCK`; места в `out` может быть на два канала и
    /// при одном в `sound`: второй сделает стерео или просто повторит первый.
    pub fn raise(&mut self, shared: &mut Shared, sound: &[f32], out: &mut [f32]) {
        let ready = core::mem::take(&mut self.ready);
        if !ready {
            self.header = None;
            self.stereo.iter_mut().for_each(|stereo| stereo.quiet());
        }
        let wide = self.sides.len() == 1 && out.len() == 4 * BLOCK;
        let area = if ready { (self.plan.first, self.plan.count) } else { (32, 0) };
        for number in 0..self.sides.len() {
            let levels = ready.then(|| Levels::new(&self.sides, number, self.coupled, &self.plan));
            let side = &mut self.sides[number];
            side.split(shared, &sound[number * BLOCK..][..BLOCK], self.before.0, area.0);
            shared.high.iter_mut().for_each(|slot| slot[area.0..area.0 + area.1].fill((0.0, 0.0)));
            if let (Some(levels), Some(header)) = (&levels, &self.header) {
                side.copy(&self.plan, &mut shared.high);
                side.adjust(&self.plan, header, levels, self.fresh, &mut shared.high);
            }
            side.gather(&shared.high, self.before, area, &mut shared.slots[0]);
            if let Some(stereo) = self.stereo.as_mut().filter(|stereo| stereo.started() && wide) {
                if !core::mem::replace(&mut self.spread, true) {
                    stereo.merge = self.sides[0].merge.clone(); // до сих пор второй канал повторял первый
                }
                let [left, right] = &mut shared.slots;
                stereo.spread(&self.sides[0].low, left, right, area.0 + area.1);
                let side = &mut self.sides[0];
                let (first, second) = out.split_at_mut(2 * BLOCK);
                shared.filters.merge_all(left, &mut side.merge, first);
                shared.filters.merge_all(right, &mut stereo.merge, second);
                break;
            }
            shared.filters.merge_all(&shared.slots[0], &mut self.sides[number].merge, &mut out[number * 2 * BLOCK..][..2 * BLOCK]);
        }
        if wide && !self.spread {
            out.copy_within(..2 * BLOCK, 2 * BLOCK);
        }
        self.before = area;
    }
    pub fn forget(&mut self) {
        if let Ok(fresh) = Upper::new(self.sides.len()) {
            *self = fresh;
        }
    }
}

/// Какой громкости должны быть полосы: по отрезкам времени и группам полос. И сколько в них шума.
struct Levels {
    loud: [[f32; BANDS]; 5],
    hiss: [[f32; 5]; 2],
}
impl Levels {
    fn new(sides: &[Side], number: usize, coupled: bool, plan: &Plan) -> Levels {
        let mut levels = Levels { loud: [[0.0; BANDS]; 5], hiss: [[0.0; 5]; 2] };
        let (main, grid) = (&sides[if coupled { 0 } else { number }], &sides[number].grid);
        let step = if grid.rough { 1.0 } else { 0.5 };
        // Второе число пары — баланс: на сколько ступеней один канал громче другого.
        let share = |balance: f32| 2.0 / (1.0 + exp2(if number == 0 { balance } else { -balance }));
        for at in 0..grid.count {
            let bands = if grid.fine[at] { plan.fine.len() } else { plan.rough.len() } - 1;
            for band in 0..bands {
                let mut one = 64.0 * exp2(f32::from(main.loud[at + 1][band]) * step);
                if coupled {
                    let middle = if grid.rough { 12.0 } else { 24.0 };
                    one *= share((middle - f32::from(sides[1].loud[at + 1][band])) * step);
                }
                levels.loud[at][band] = one;
            }
        }
        for at in 0..grid.noises {
            for band in 0..plan.noise.len() - 1 {
                let mut one = exp2(6.0 - f32::from(main.hiss[at + 1][band]));
                if coupled {
                    one *= share(12.0 - f32::from(sides[1].hiss[at + 1][band]));
                }
                levels.hiss[at][band] = one;
            }
        }
        levels
    }
}

/// Произведение, где второе число отражено: так мерят, насколько два ряда похожи.
#[inline(always)]
fn alike(a: Point, b: Point) -> Point {
    (fma(a.0, b.0, a.1 * b.1), fma(a.1, b.0, -a.0 * b.1))
}
#[inline(always)]
fn power(a: Point) -> f32 {
    fma(a.0, a.0, a.1 * a.1)
}

impl Side {
    /// Звук нижней половины → полосы. `old` и `new` — сколько нижних полос нужно от прошлого кадра и от этого.
    fn split(&mut self, shared: &mut Shared, sound: &[f32], old: usize, new: usize) {
        self.sound.copy_within(BLOCK.., 0);
        self.sound[288..].copy_from_slice(sound);
        self.low.copy_within(SLOTS.., 0);
        self.low[..AHEAD].iter_mut().for_each(|slot| slot[old..].fill((0.0, 0.0)));
        for (at, slot) in self.low[AHEAD..].iter_mut().enumerate() {
            shared.filters.split(&self.sound, at, slot);
            slot[new..].fill((0.0, 0.0));
        }
    }
    /// Скопировать нижние полосы наверх. Чистый тон внизу наверху обычно звучал бы фальшиво, поэтому копии «размываются»: из каждого отсчёта
    /// вычитается то, что можно было предсказать по двум прежним. Насколько — говорит файл.
    fn copy(&mut self, plan: &Plan, high: &mut [Slot]) {
        const NEW: [[f32; 4]; 4] = [[0.0, 0.6, 0.9, 0.98], [0.6, 0.75, 0.9, 0.98], [0.0, 0.75, 0.9, 0.98], [0.0, 0.75, 0.9, 0.98]];
        for band in 0..plan.noise.len() - 1 {
            let (new, old) = (NEW[usize::from(self.soften_before[band])][usize::from(self.soften[band])], self.blur[band]);
            let one = if new < old { fma(new, 0.75, old * 0.25) } else { fma(new, 0.90625, old * 0.09375) };
            self.blur[band] = if one < 0.015_625 { 0.0 } else { one };
        }
        let (from, to) = (2 * self.grid.times[0] + EDGE, 2 * self.grid.times[self.grid.count] + EDGE);
        let mut target = plan.first;
        for &(source, count) in &plan.patches {
            for band in source..source + count {
                let blur = plan.noise[1..].iter().position(|edge| target < *edge).map_or(0.0, |at| self.blur[at]);
                let (high, low) = (&mut high[from..to], &self.low[from - 2..to]);
                if blur > 0.0 {
                    let by = self.guess(band);
                    let (one, two) = ((by[0].0 * blur, by[0].1 * blur), (by[1].0 * blur * blur, by[1].1 * blur * blur));
                    let (mut first, mut second) = (low[0][band], low[1][band]);
                    for (slot, near) in high.iter_mut().zip(&low[2..]) {
                        let now = near[band];
                        let (a, b) = (turn(second, one), turn(first, two));
                        slot[target] = (now.0 + a.0 + b.0, now.1 + a.1 + b.1);
                        (first, second) = (second, now);
                    }
                } else {
                    high.iter_mut().zip(&low[2..]).for_each(|(slot, near)| slot[target] = near[band]);
                }
                target += 1;
            }
        }
    }
    /// На что умножить два прежних отсчёта полосы, чтобы угадать следующий (со знаком минус).
    fn guess(&self, band: usize) -> [Point; 2] {
        let at = |slot: usize| self.low[slot][band];
        let (mut near, mut far, mut wide) = ((0.0, 0.0), (0.0, 0.0), 0.0);
        let add = |sum: &mut Point, a: Point, b: Point| *sum = (fma(a.0, b.0, fma(a.1, b.1, sum.0)), fma(a.1, b.0, fma(-a.0, b.1, sum.1)));
        // Три соседних столбика идут по кадру вместе: каждый читаем один раз.
        let (mut one, mut two) = (at(0), at(1));
        for (slot, low) in self.low[2..40].iter().enumerate() {
            let three = low[band];
            add(&mut far, three, one);
            if slot > 0 {
                add(&mut near, two, one);
                wide = fma(one.0, one.0, fma(one.1, one.1, wide));
            }
            (one, two) = (two, three);
        }
        let (first, last) = (alike(at(1), at(0)), alike(at(39), at(38)));
        // Одни и те же суммы, сдвинутые на столбик: различаются только края.
        let (now, before) = ((near.0 + last.0, near.1 + last.1), (near.0 + first.0, near.1 + first.1));
        let (one, two) = (wide + power(at(38)), wide + power(at(0)));
        let whole = two * one - power(before) / (1.0 + 1e-6);
        let mut second = (0.0, 0.0);
        if whole != 0.0 {
            let (a, b) = (turn(now, before), (far.0 * one, far.1 * one));
            second = ((a.0 - b.0) / whole, (a.1 - b.1) / whole);
        }
        let mut first = (0.0, 0.0);
        if one != 0.0 {
            let more = alike(second, before);
            first = (-(now.0 + more.0) / one, -(now.1 + more.1) / one);
        }
        if power(first) >= 16.0 || power(second) >= 16.0 { [(0.0, 0.0); 2] } else { [first, second] }
    }
    /// Подогнать копии под подсказки файла: громкость, шум и чистые тона.
    fn adjust(&mut self, plan: &Plan, header: &Header, levels: &Levels, fresh: bool, high: &mut [Slot]) {
        let (first, count) = (plan.first, plan.count);
        let grid = self.grid.clone();
        if fresh {
            self.past.clear();
            self.noise = 0;
        }
        let mut ringing = [false; BANDS];
        for at in 0..grid.count {
            let hit = grid.hit == Some(at) || (at == 0 && self.struck);
            let (from, to) = (2 * grid.times[at] + EDGE, 2 * grid.times[at + 1] + EDGE);
            let edges = if grid.fine[at] { &plan.fine } else { &plan.rough };
            let hiss = &levels.hiss[usize::from(grid.noises == 2 && grid.times[at] >= grid.noise_times[1])];
            // Чистые тона стоят посередине мелкой группы. Новый начинается с ударом, старый звучит сразу.
            ringing = [false; BANDS];
            for (pair, _) in plan.fine.windows(2).zip(&self.tones).filter(|(_, tone)| **tone) {
                let band = pair[0].midpoint(pair[1]);
                ringing[band - first] = grid.hit.is_none_or(|hit| at >= hit) || self.ringing[band];
            }
            // Что должно быть и что есть — для каждой полосы.
            let (mut want, mut have, mut noise, mut toned) = ([0.0f32; BANDS], [0.0f32; BANDS], [0.0f32; BANDS], [false; BANDS]);
            for (group, pair) in edges.windows(2).enumerate() {
                let range = pair[0] - first..pair[1] - first;
                want[range.clone()].fill(levels.loud[at][group]);
                let any = ringing[range.clone()].contains(&true);
                toned[range.clone()].fill(any);
                for band in range.clone() {
                    have[band] = high[from..to].iter().fold(0.0, |sum, slot| sum + power(slot[first + band])) / (to - from) as f32;
                }
                if !header.each {
                    let middle = have[range.clone()].iter().sum::<f32>() / range.len() as f32;
                    have[range].fill(middle);
                }
            }
            for (group, pair) in plan.noise.windows(2).enumerate() {
                noise[pair[0] - first..pair[1] - first].fill(hiss[group]);
            }
            let (mut gains, mut hisses, mut tones) = ([0.0f32; BANDS], [0.0f32; BANDS], [0.0f32; BANDS]);
            for band in 0..count {
                let (want, have, noise) = (want[band], have[band] + 1.0, noise[band]);
                let part = want / (1.0 + noise);
                hisses[band] = sqrt(part * noise);
                tones[band] = if ringing[band] { sqrt(part) } else { 0.0 };
                gains[band] = sqrt(
                    if toned[band] {
                        part * noise
                    } else if hit {
                        want
                    } else {
                        part
                    } / have,
                );
            }
            // Усиление не должно сильно выбиваться из соседей: иначе тихий призвук внизу наверху загремит. Отобранное возвращаем всем поровну.
            const LIMITS: [f32; 4] = [0.70795, 1.0, 1.41254, 1e10];
            for pair in plan.limits.windows(2) {
                let range = pair[0] - first..pair[1] - first;
                let sum = |list: &[f32]| list[range.clone()].iter().sum::<f32>() + 1e-12;
                let goal = sum(&want);
                let most = (sqrt(goal / sum(&have)) * LIMITS[usize::from(header.limit)]).min(1e5);
                let mut got = 1e-12;
                for band in range.clone() {
                    if gains[band] > most {
                        hisses[band] *= most / gains[band];
                        gains[band] = most;
                    }
                    got += have[band] * gains[band] * gains[band] + tones[band] * tones[band];
                    if !hit && tones[band] == 0.0 {
                        got += hisses[band] * hisses[band];
                    }
                }
                let more = sqrt(goal / got).min(1.584_893_2);
                for list in [&mut gains, &mut hisses, &mut tones] {
                    list[range.clone()].iter_mut().for_each(|one| *one *= more);
                }
            }
            if self.past.is_empty() {
                self.past.resize(4, (gains, hisses));
            }
            let last = 2 * grid.times[grid.count] + EDGE - 4;
            let smooth = !header.sharp && !hit;
            let (mut gain, mut hiss) = (gains, hisses);
            for (number, slot) in high[from..to].iter_mut().enumerate() {
                // Сглаживание — это среднее с четырьмя прежними столбиками. Усиления внутри куска одни и те же, поэтому с пятого столбика
                // среднее — это они сами, и считать его, как и запоминать их снова, незачем.
                if smooth && number < 4 {
                    const SMOOTH: [f32; 5] = [0.333_333_33, 0.301_502_83, 0.218_169_5, 0.115_163_83, 0.031_830_5];
                    let [one, two, three, four] = [0, 1, 2, 3].map(|back| &self.past[(self.newest + back) % 4]);
                    let mean = |now: f32, past: [f32; 4]| {
                        let sum = fma(past[1], SMOOTH[2], fma(past[0], SMOOTH[1], now * SMOOTH[0]));
                        fma(past[3], SMOOTH[4], fma(past[2], SMOOTH[3], sum))
                    };
                    for band in 0..count.min(BANDS) {
                        gain[band] = mean(gains[band], [one.0[band], two.0[band], three.0[band], four.0[band]]);
                        hiss[band] = mean(hisses[band], [one.1[band], two.1[band], three.1[band], four.1[band]]);
                    }
                } else if smooth && number == 4 {
                    (gain, hiss) = (gains, hisses);
                }
                // Без сглаживания помнить нужно только последние столбики: вдруг его включит следующий кадр.
                if if header.sharp { from + number >= last } else { number < 4 } {
                    self.newest = (self.newest + 3) % 4;
                    self.past[self.newest] = (gains, hisses);
                }
                // Чистый тон делает четверть оборота за столбик; в нечётных полосах — в другую сторону.
                let spin = [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)][self.phase];
                let bands = slot[first..first + count].iter_mut().zip(&gain).zip(tones.iter().zip(&hiss));
                for (band, ((one, gain), (tone, hiss))) in bands.enumerate() {
                    let now = (one.0 * gain, one.1 * gain);
                    *one = if *tone != 0.0 {
                        let side = if (first + band) % 2 == 0 { spin.1 } else { -spin.1 };
                        (fma(*tone, spin.0, now.0), fma(*tone, side, now.1))
                    } else if !hit {
                        let grain = NOISE[(self.noise + band + 1) % 512];
                        (fma(*hiss, grain[0], now.0), fma(*hiss, grain[1], now.1))
                    } else {
                        now
                    };
                }
                self.noise = (self.noise + count) % 512;
                self.phase = (self.phase + 1) % 4;
            }
        }
        self.ringing = [false; BANDS];
        self.ringing[first..].copy_from_slice(&ringing[..BANDS - first]);
    }
    /// Сложить столбики кадра: низ — как был, верх — дорисованный. Начало кадра верхние полосы получили ещё от прошлого.
    fn gather(&mut self, high: &[Slot], old: (usize, usize), new: (usize, usize), out: &mut [Slot]) {
        let late = 2 * (self.end - 16);
        for (at, out) in out.iter_mut().enumerate() {
            let ((first, count), upper) = if at < late { (old, &self.rest[at]) } else { (new, &high[at + EDGE]) };
            out[..first].copy_from_slice(&self.low[at + EDGE][..first]);
            out[first..first + count].copy_from_slice(&upper[first..first + count]);
            out[first + count..].fill((0.0, 0.0));
        }
        self.rest.copy_from_slice(&high[SLOTS + EDGE..]);
        self.end = if new.1 > 0 { self.grid.times[self.grid.count] } else { 16 };
    }
}
