//! Куча: откуда берутся ячейки и как убирается мусор.
//!
//! Память берётся у системы страницами по 4 КБ: опустевшую можно вернуть сразу. В одной странице все ячейки одного размера, поэтому
//! ячейка не хранит свой размер, а свободные связаны в список. В начале страницы — её размер ячеек и пометки сборщика, по биту
//! на 16 байтов. Для больших ячеек есть отдельная область arena.
//!
//! Уборка идёт в два шага. Сначала помечается всё, до чего можно дойти от живых значений (`gc.rs`). Потом непомеченное
//! возвращается в списки, но не сразу: страница убирается, когда из неё понадобилась ячейка. Так пауза короче.
use crate::value::*;
mod arena;
use arena::large as is_large;
use alloc::vec::Vec;

const PAGE: u32 = 4096;
/// Первые два слова — размер ячейки и число ячеек. За ними пометки. Начала соседних ячеек отстоят хотя бы на 16 байтов,
/// поэтому им достанутся разные биты, даже если размер ячейки (например, 24) не делится на 16.
const BITS: u32 = 8;
const WORDS: u32 = PAGE / 16 / 32;
const HEAD: u32 = BITS + WORDS * 4;
/// Больше этого — отдельная ячейка.
const SMALL: u32 = 2008;
const CLASSES: usize = 25;
const SIZES: [u16; CLASSES] =
    [16, 24, 32, 40, 48, 56, 64, 72, 80, 96, 112, 128, 160, 192, 224, 256, 320, 400, 496, 568, 664, 800, 1000, 1336, 2008];
const _: () = assert!(SIZES[0] >= 16);
/// Номер размера по числу восьмибайтных кусков.
const CLASS: [u8; 252] = {
    let mut table = [0u8; 252];
    let (mut units, mut class) = (0, 0);
    while units < 252 {
        while (SIZES[class] as usize) < units * 8 {
            class += 1;
        }
        table[units] = class as u8;
        units += 1;
    }
    table
};
/// Страниц про чёрный день: ими движок живёт, пока останавливает программу, которой не хватило памяти.
const RESERVE: usize = 8;

pub struct Heap {
    arena: arena::Arena,
    /// Все взятые страницы, по возрастанию адреса: по этому списку `owner` узнаёт свои.
    all: Vec<u32>,
    empty: Vec<u32>,
    free: [u32; CLASSES],
    pages: [Vec<u32>; CLASSES],
    /// Сколько страниц этого размера уже убрано после последней пометки.
    swept: [usize; CLASSES],
    /// Большие ячейки, адрес и размер. Тоже по возрастанию адреса.
    large: Vec<(u32, u32)>,
    pub stack: Vec<u32>,
    /// Байтов в живых ячейках после последней пометки и взято с тех пор.
    pub live: usize,
    pub taken: usize,
    /// Больше этого движку брать нельзя.
    pub limit: usize,
    /// Память кончилась: программу страницы пора остановить.
    pub full: bool,
    pub collections: u32,
}

/// Сколько в странице помеченных ячеек.
fn living(page: u32) -> u32 {
    (0..WORDS).map(|word| rd(page + BITS + word * 4).count_ones()).sum()
}
impl Heap {
    pub fn new(limit: usize) -> Heap {
        let mut heap = Heap {
            arena: arena::Arena::default(),
            all: Vec::new(),
            empty: Vec::new(),
            free: [0; CLASSES],
            pages: [const { Vec::new() }; CLASSES],
            swept: [0; CLASSES],
            large: Vec::new(),
            stack: Vec::new(),
            live: 0,
            taken: 0,
            limit,
            full: false,
            collections: 0,
        };
        while heap.empty.len() <= RESERVE && heap.more() {}
        heap
    }
    /// Пополнить запас после уборки. `false` — его не хватит даже на то, чтобы спокойно остановиться: пустых страниц почти нет и взять их
    /// негде. Работать дальше на остатках запаса нельзя: каждая уборка находила бы понемногу, а он тем временем кончился бы.
    pub fn refill(&mut self) -> bool {
        while self.empty.len() <= RESERVE && self.all.len() * (PAGE as usize) < self.limit && self.more() {}
        self.empty.len() > RESERVE / 2
    }
    /// Ещё одна страница.
    fn more(&mut self) -> bool {
        let page = sys::take(PAGE);
        if page == 0 {
            return false;
        }
        wr(page, 0);
        wr(page + 4, 0);
        let at = self.all.partition_point(|other| *other < page);
        self.all.insert(at, page);
        self.arena.note(self.all.len());
        self.empty.push(page);
        true
    }
    /// Ёмкость ячейки уже хранится у распределителя. Для малых ячеек она
    /// одинакова на всей странице, для больших записана вместе с адресом.
    #[inline]
    pub(crate) fn cell_bytes(&self, cell: u32) -> u32 {
        if is_large(cell) {
            let at = self.large.partition_point(|entry| entry.0 < cell);
            debug_assert_eq!(self.large[at].0, cell);
            self.large[at].1
        } else {
            rd(cell & !(PAGE - 1))
        }
    }
    pub fn used(&self) -> usize {
        self.live + self.taken
    }
    /// Взять ячейку. Что в ней — не определено: хозяин обязан заполнить её всю до следующего `take`.
    #[inline(always)]
    pub fn take(&mut self, bytes: u32) -> u32 {
        if bytes > SMALL {
            return self.take_large(bytes);
        }
        let class = CLASS[(bytes as usize + 7) >> 3] as usize;
        let cell = self.free[class];
        if cell != 0 {
            self.free[class] = rd(cell + 4);
            self.taken += SIZES[class] as usize;
            return cell;
        }
        self.take_slowly(class)
    }
    #[inline(never)]
    fn take_slowly(&mut self, class: usize) -> u32 {
        while self.free[class] == 0 {
            if self.swept[class] < self.pages[class].len() {
                let page = self.pages[class][self.swept[class]];
                if self.sweep(page, class) {
                    self.swept[class] += 1;
                } else {
                    // Страница опустела целиком: она годится под любой размер.
                    self.pages[class].swap_remove(self.swept[class]);
                    wr(page + 4, 0);
                    self.empty.push(page);
                }
                continue;
            }
            // Сверх предела память ещё дают, но просят скорее убрать мусор: не поможет — страницу остановят.
            if self.empty.len() <= RESERVE {
                let fits = self.all.len() * (PAGE as usize) < self.limit;
                if !fits || !self.more() {
                    self.full = true;
                }
            }
            let Some(page) = self.empty.pop() else { panic!("the JavaScript heap is exhausted") };
            self.open(page, class);
            self.pages[class].push(page);
            self.swept[class] = self.pages[class].len();
        }
        let cell = self.free[class];
        self.free[class] = rd(cell + 4);
        self.taken += SIZES[class] as usize;
        cell
    }
    /// Разбить пустую страницу на ячейки.
    fn open(&mut self, page: u32, class: usize) {
        let size = SIZES[class] as u32;
        let count = (PAGE - HEAD) / size;
        wr(page, size);
        wr(page + 4, count);
        for word in 0..WORDS {
            wr(page + BITS + word * 4, 0);
        }
        let mut next = self.free[class];
        for index in (0..count).rev() {
            let cell = page + HEAD + index * size;
            wr(cell, 0);
            wr(cell + 4, next);
            next = cell;
        }
        self.free[class] = next;
    }
    /// Вернуть в список всё непомеченное. `false` — в странице не осталось ничего живого.
    fn sweep(&mut self, page: u32, class: usize) -> bool {
        let size = SIZES[class] as u32;
        let count = rd(page + 4);
        let (mut next, mut alive) = (self.free[class], false);
        for index in (0..count).rev() {
            let cell = page + HEAD + index * size;
            let (word, bit) = Self::bit(cell);
            if rd(word) & bit != 0 {
                alive = true;
                continue;
            }
            wr(cell, 0);
            wr(cell + 4, next);
            next = cell;
        }
        if alive {
            self.free[class] = next;
        }
        alive
    }
    #[inline(never)]
    fn take_large(&mut self, bytes: u32) -> u32 {
        let cell = self.arena.take(bytes);
        self.arena.note(self.all.len());
        if cell == 0 {
            self.full = true;
            panic!("no memory for a large piece"); // сюда не доходят: размер проверяет room()
        }
        let at = self.large.partition_point(|other| other.0 < cell);
        self.large.insert(at, (cell, bytes));
        self.taken += bytes as usize;
        cell
    }
    /// Поместится ли большая ячейка. Спросить до `take`, если размер выбирает программа страницы.
    pub fn room(&self, bytes: usize) -> bool {
        bytes <= SMALL as usize || (self.used() + bytes < self.limit && bytes < 1 << 28 && self.arena.fits(bytes as u32, crate::room(), crate::LAST))
    }

    /// Поместится ли она хотя бы впритык, если считать всё взятое после последней уборки мусором.
    pub fn squeeze(&self, bytes: usize) -> bool {
        self.live + bytes < self.limit && bytes < 1 << 28 && self.arena.fits(bytes as u32, crate::room(), crate::LAST / 4)
    }

    // ───────── Пометка ─────────

    /// Подготовиться к пометке: убрать то, что осталось от прошлой, и стереть старые пометки.
    pub fn begin(&mut self) {
        for class in 0..CLASSES {
            while self.swept[class] < self.pages[class].len() {
                let page = self.pages[class][self.swept[class]];
                self.sweep(page, class);
                self.swept[class] += 1;
            }
            for page in &self.pages[class] {
                for word in 0..WORDS {
                    wr(page + BITS + word * 4, 0);
                }
            }
        }
        self.live = 0;
    }
    /// Пометить ячейку. `true` — раньше она помечена не была.
    #[inline(always)]
    pub fn mark(&mut self, cell: u32) -> bool {
        if is_large(cell) {
            let head = rd(cell);
            if head & MARK != 0 {
                return false;
            }
            wr(cell, head | MARK);
        } else {
            let (word, bit) = Self::bit(cell);
            let bits = rd(word);
            // На RV32 Zbs компилятор объединяет сдвиг и OR в один bset.
            // Проверяем результат, чтобы не строить отдельную маску для bits & bit.
            let marked = bits | bit;
            if marked == bits {
                return false;
            }
            wr(word, marked);
            self.live += rd(cell & !(PAGE - 1)) as usize;
        }
        self.stack.push(cell);
        true
    }
    #[inline(always)]
    fn bit(cell: u32) -> (u32, u32) {
        let bit = (cell & (PAGE - 1)) / 16;
        ((cell & !(PAGE - 1)) + BITS + bit / 32 * 4, 1 << (bit % 32))
    }
    pub fn marked(&self, cell: u32) -> bool {
        if is_large(cell) {
            return rd(cell) & MARK != 0;
        }
        let (word, bit) = Self::bit(cell);
        rd(word) & bit != 0
    }
    /// Ячейка, внутрь которой показывает это число, если такая есть. Спрашивают в любое время, не только при уборке. Так просматривается стек процессора: что там лежит — значения,
    /// адреса середины строки или просто числа, — никто не записывал. Ошибиться можно в одну сторону: лишняя ячейка поживёт до
    /// следующей уборки.
    pub fn owner(&self, word: u32) -> Option<u32> {
        let page = word & !(PAGE - 1);
        if self.all.binary_search(&page).is_ok() {
            let (size, count, offset) = (rd(page), rd(page + 4), word & (PAGE - 1));
            if count == 0 || offset < HEAD || (offset - HEAD) / size >= count {
                return None;
            }
            let cell = page + HEAD + (offset - HEAD) / size * size;
            return (kind_of(cell) != kind::FREE).then_some(cell);
        }
        let at = self.large.partition_point(|entry| entry.0 <= word);
        (at > 0 && word - self.large[at - 1].0 < self.large[at - 1].1).then(|| self.large[at - 1].0)
    }
    /// Обойти всё живое: ячейка и сколько места она занимает. Верно только сразу после уборки.
    pub fn each_live(&self, run: &mut dyn FnMut(u32, u32)) {
        for class in 0..CLASSES {
            for page in &self.pages[class] {
                for index in 0..rd(page + 4) {
                    let cell = page + HEAD + index * SIZES[class] as u32;
                    let (word, bit) = Self::bit(cell);
                    if rd(word) & bit != 0 {
                        run(cell, SIZES[class] as u32);
                    }
                }
            }
        }
        self.large.iter().for_each(|(cell, size)| run(*cell, *size));
    }
    /// Свободные страницы целиком и свободное место в начатых — в байтах.
    pub fn spare(&self) -> (usize, usize) {
        let mut inside = 0;
        for class in 0..CLASSES {
            for page in &self.pages[class] {
                inside += (rd(page + 4) - living(*page)) as usize * SIZES[class] as usize;
            }
        }
        (self.empty.len() * PAGE as usize, inside)
    }
    /// Реальные страницы данных JS сейчас, пик за время жизни VM, повторные размещения.
    pub fn arena_stats(&self) -> (usize, usize, u32) {
        (self.all.len() * PAGE as usize + self.arena.mapped, self.arena.peak, self.arena.packed)
    }
    /// Вместимость для расчёта квоты GC. Хвост отдельной большой ячейки повторно использовать нельзя.
    pub fn held(&self) -> usize {
        self.all.len() * PAGE as usize + self.large.iter().map(|one| one.1 as usize).sum::<usize>()
    }
    /// Пометка закончена: непомеченное — мусор. `tight` — памяти мало: страницы, где не осталось ничего живого, вернуть системе.
    pub fn finish(&mut self, tight: bool) {
        self.free = [0; CLASSES];
        self.swept = [0; CLASSES];
        // Страницы без единой пометки свободны целиком. Это видно по их началам, сами ячейки читать не нужно.
        for pages in &mut self.pages {
            let empty = &mut self.empty;
            pages.retain(|page| {
                let alive = (0..WORDS).any(|word| rd(page + BITS + word * 4) != 0);
                if !alive {
                    wr(page + 4, 0);
                    empty.push(*page);
                }
                alive
            });
        }
        if tight {
            self.give_back();
            // Новое пойдёт сначала в самые полные страницы. Тогда почти пустые скоро опустеют совсем, и их можно будет вернуть; а если
            // класть куда попало, каждую страницу держала бы пара ячеек.
            let mut order: Vec<(u32, u32)> = Vec::new();
            for (class, pages) in self.pages.iter_mut().enumerate() {
                order.clear();
                order.extend(pages.iter().map(|page| (living(*page), *page)));
                crate::order::sort_by_key(&mut order, |one| core::cmp::Reverse(one.0));
                // Полные страницы стоят в начале. В них нечего освобождать, даже заглядывать в ячейки не надо.
                let count = (PAGE - HEAD) / SIZES[class] as u32;
                self.swept[class] = order.partition_point(|one| one.0 == count);
                pages.clear();
                pages.extend(order.iter().map(|one| one.1));
            }
        }
        let mut live = 0;
        self.large.retain(|(cell, size)| {
            let head = rd(*cell);
            if head & MARK != 0 {
                wr(*cell, head & !MARK);
                live += *size as usize;
                return true;
            }
            self.arena.give(*cell, *size);
            false
        });
        self.live += live;
        self.taken = 0;
        self.collections += 1;
        self.full = false;
    }
}
impl Heap {
    /// Вернуть системе пустые страницы, кроме запаса.
    fn give_back(&mut self) {
        if self.empty.len() <= 2 * RESERVE {
            return;
        }
        let mut gone = self.empty.split_off(2 * RESERVE);
        crate::order::sort_by(&mut gone, |one, other| one < other);
        self.all.retain(|page| gone.binary_search(page).is_err());
        gone.into_iter().for_each(|page| sys::give(page, PAGE));
    }
}
impl Drop for Heap {
    /// Страница закрыта: вся её память возвращается разом, без пометок.
    fn drop(&mut self) {
        self.all.iter().for_each(|page| sys::give(*page, PAGE));
        self.large.iter().for_each(|(cell, size)| self.arena.give(*cell, *size));
    }
}

/// Откуда берётся память.
#[cfg(not(windows))]
mod sys {
    use alloc::alloc::{Layout, alloc, dealloc};
    fn layout(bytes: u32) -> Layout {
        Layout::from_size_align(bytes as usize, super::PAGE as usize).unwrap()
    }
    pub fn take(bytes: u32) -> u32 {
        unsafe { alloc(layout(bytes)) as usize as u32 }
    }
    pub fn give(address: u32, bytes: u32) {
        unsafe { dealloc(address as usize as *mut u8, layout(bytes)) }
    }
    pub fn fits(bytes: u32) -> bool {
        let piece = take(bytes);
        if piece != 0 {
            give(piece, bytes);
        }
        piece != 0
    }
}

#[test]
fn separate_arena_reuses_holes_without_moving_roots() {
    let mut heap = Heap::new(4 << 20);
    let baseline = heap.arena_stats().0;
    let mut cells = Vec::new();
    for _ in 0..5 {
        let c = heap.take(2168);
        wr(c, kind::RAW as u32);
        assert!(is_large(c));
        assert_eq!(heap.owner(c + 2167), Some(c));
        assert_eq!(heap.owner(c + 2168), None);
        cells.push(c);
    }
    assert_eq!(heap.arena_stats().0 - baseline, 3 * PAGE as usize);
    heap.begin();
    for i in [0, 2, 4] {
        assert!(heap.mark(cells[i]));
        assert!(!heap.mark(cells[i]));
    }
    heap.stack.clear();
    heap.finish(true);
    assert_eq!(heap.live, 3 * 2168);
    assert_eq!(heap.owner(cells[1]), None);
    assert_eq!(heap.take(2168), cells[1]);
    wr(cells[1], kind::RAW as u32);
    let big = heap.take(40000);
    wr(big, kind::RAW as u32);
    assert_eq!(heap.owner(big + 39999), Some(big));
    heap.begin();
    heap.finish(true);
    assert_eq!(heap.arena_stats().0, baseline);
    assert_eq!(heap.arena_stats().1, baseline + 13 * PAGE as usize);
}
#[test]
fn arena_across_pages_and_collections() {
    // Малые страницы, начало/середина/конец участка, отдельные большие выделения.
    // Держим корни по несколько сборок. Контрольные слова обнаружат наложение.
    let mut heap = Heap::new(4 << 20);
    let mut roots = Vec::new();
    for round in 0..15u32 {
        for i in 0..36u32 {
            let tag = round * 36 + i;
            let bytes = match i {
                0 => 2008,
                1 => 2016,
                2 => 4096,
                3 => 6144,
                4 => 6152,
                5 => 16384,
                _ => 2016 + 8 * ((tag * 379) % 512),
            };
            let address = heap.take(bytes);
            assert_eq!(is_large(address), bytes > SMALL);
            wr(address, kind::RAW as u32);
            wr(address+4, tag);
            wr(address+bytes-4, !tag);
            roots.push((address,bytes,tag));
        }
        heap.begin();
        roots.retain(|&(address,bytes,tag)| {
            assert_eq!(rd(address+4),tag);
            assert_eq!(rd(address+bytes-4),!tag);
            assert_eq!(heap.owner(address+bytes-1),Some(address));
            let keep = (tag + round) % 3 != 1;
            if keep { assert!(heap.mark(address)) }
            keep
        });
        heap.stack.clear();
        heap.finish(true);
        assert_eq!(heap.live,roots.iter().map(|r| r.1 as usize).sum::<usize>());
    }
    heap.begin();
    heap.finish(true);
    assert_eq!(heap.arena.mapped,0);
    assert!(heap.large.is_empty());
}
#[test]
fn marks_and_holes() {
    // У каждого размера проверяем целую страницу, в том числе ячейки на стыках слов таблицы пометок.
    for (class, size) in SIZES.into_iter().enumerate() {
        let size = size as u32;
        let mut heap = Heap::new(1 << 20);
        let count = (PAGE - HEAD) / size;
        let mut cells = Vec::new();
        for _ in 0..count {
            let cell = heap.take(size);
            wr(cell, kind::RAW as u32);
            cells.push(cell);
            assert_eq!(heap.owner(cell + size - 1), Some(cell));
        }
        heap.begin();
        for &cell in &cells {
            assert!(heap.mark(cell));
            assert!(!heap.mark(cell));
        }
        heap.stack.clear(); // В ячейках нет ссылок на другие ячейки.
        heap.finish(true);
        assert_eq!(heap.swept[class], 1);
        assert_eq!(heap.live, (count * size) as usize);

        // Теперь оставляем живой каждую вторую. Взять заново можно только те, которые мы пропустили.
        heap.begin();
        for &cell in cells.iter().step_by(2) {
            assert!(heap.mark(cell));
        }
        heap.stack.clear();
        heap.finish(true);
        for &hole in cells.iter().skip(1).step_by(2) {
            assert!(!heap.marked(hole));
            assert_eq!(heap.take(size), hole);
            wr(hole, kind::RAW as u32);
        }
    }
}
/// Для проб на ПК: сколько байтов держит куча JavaScript.
#[cfg(windows)]
pub fn held() -> usize {
    sys::HELD.load(core::sync::atomic::Ordering::Relaxed) as usize
}
/// На ПК адреса 64-битные, а значение вмещает 32. Поэтому память берётся ниже четырёх гигабайтов: Windows отдаёт её по адресу,
/// который назвали, если место там свободно. Адреса называем вразброс: на плате они тоже идут как попало, и ошибка, которой нужен
/// беспорядок, должна найтись ещё на ПК.
#[cfg(windows)]
mod sys {
    use core::{
        ffi::c_void,
        ptr::null_mut,
        sync::atomic::{AtomicU32, Ordering::Relaxed},
    };
    unsafe extern "system" {
        fn VirtualAlloc(address: *mut c_void, size: usize, kind: u32, protect: u32) -> *mut c_void;
        fn VirtualFree(address: *mut c_void, size: usize, kind: u32) -> i32;
    }
    const STEP: u32 = 0x1_0000;
    /// Страницы и большие куски живут врозь: иначе разбросанные страницы не оставили бы большому куску места подряд.
    const PAGES: (u32, u32) = (0x1000_0000, 0x8000_0000);
    const PIECES: (u32, u32) = (0x8000_0000, 0xF000_0000);
    static NEXT: AtomicU32 = AtomicU32::new(0);
    /// Сколько байтов сейчас взято: обычный счётчик памяти этих страниц не видит.
    pub static HELD: AtomicU32 = AtomicU32::new(0);
    pub fn take(bytes: u32) -> u32 {
        let room = bytes.div_ceil(STEP) * STEP;
        let (first, last) = if bytes <= super::PAGE { PAGES } else { PIECES };
        let places = (last - first) / STEP;
        for _ in 0..places {
            // Шаг не имеет общих делителей с числом мест, поэтому обойдёт их все.
            let at = first + NEXT.fetch_add(40503, Relaxed) % places * STEP;
            if at > last - room {
                continue;
            }
            // 0x3000 — занять адреса и сразу дать память, 4 — чтение и запись.
            let got = unsafe { VirtualAlloc(at as usize as *mut c_void, bytes as usize, 0x3000, 4) };
            if got != null_mut() {
                HELD.fetch_add(bytes, Relaxed);
                return got as usize as u32;
            }
        }
        0
    }
    pub fn give(address: u32, bytes: u32) {
        HELD.fetch_sub(bytes, Relaxed);
        unsafe { VirtualFree(address as usize as *mut c_void, 0, 0x8000) };
    }
    pub fn fits(bytes: u32) -> bool {
        let piece = take(bytes);
        if piece != 0 {
            give(piece, bytes);
        }
        piece != 0
    }
}
