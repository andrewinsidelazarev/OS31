//! Отдельная область JS для строк, таблиц и массивов, которым тесно в мелкой ячейке.
//! Куски по три страницы растут по мере надобности. Адрес живой ячейки никогда не меняется.
//! Внутри куска не больше шести ячеек. Промежутки видны по их границам, отдельная карта не нужна.
use super::{HEAD, PAGE, SIZES, SMALL, sys};
use alloc::vec::Vec;

const SLAB: u32 = 3 * PAGE;
const MAX: u32 = SLAB / 2;
const SLOTS: usize = (SLAB / (SMALL + 1)) as usize;
const STEP: u32 = 32;
// Для быстрой пометки нельзя искать адрес в списке. Начинать крупную ячейку разрешено
// только там, где ни одна мелкая ячейка ни одного класса начинаться не может.
// Таблица строится из фактической геометрии страниц. На страницу приходится 128 бит.
const START: [u32; 4] = {
    let mut bits = [u32::MAX; 4];
    let mut i = 0;
    while i < SIZES.len() {
        let size = SIZES[i] as u32;
        let mut at = HEAD;
        while at + size <= PAGE {
            if at % STEP == 0 {
                bits[(at / STEP / 32) as usize] &= !(1 << (at / STEP % 32));
            }
            at += size;
        }
        i += 1;
    }
    bits
};
#[inline(always)]
pub(super) fn large(cell: u32) -> bool {
    let slot = (cell & (PAGE - 1)) / STEP;
    cell & (STEP - 1) == 0 && START[(slot / 32) as usize] & (1 << (slot % 32)) != 0
}

#[derive(Default)]
struct Slab {
    base: u32,
    // Границы относительно base. Пустая запись завершает список.
    cells: [(u16, u16); SLOTS],
    len: usize,
}
impl Slab {
    fn place(&self, bytes: u32) -> Option<(usize, u32)> {
        if self.len == SLOTS { return None }
        let mut start = 0;
        for i in 0..=self.len {
            let end = if i == self.len { SLAB } else { self.cells[i].0 as u32 };
            while start + bytes <= end {
                if large(start) { return Some((i, start)) }
                start += STEP;
            }
            if i < self.len { start = (self.cells[i].1 as u32).next_multiple_of(STEP); }
        }
        None
    }
    fn put(&mut self, i: usize, start: u32, bytes: u32) -> u32 {
        self.cells.copy_within(i..self.len, i+1);
        self.cells[i] = (start as u16, (start + bytes) as u16);
        self.len += 1;
        self.base + start
    }
    fn remove(&mut self, addr: u32) {
        let offset = (addr - self.base) as u16;
        let i = self.cells[..self.len].iter().position(|c| c.0 == offset).unwrap();
        self.cells.copy_within(i+1..self.len, i);
        self.len -= 1;
    }
}

#[derive(Default)]
pub(super) struct Arena {
    slabs: Vec<Slab>,
    // Только страницы ОС. Не суммировать с размером логических ячеек ещё раз.
    pub mapped: usize,
    pub peak: usize,
    pub packed: u32,
}
impl Arena {
    pub fn note(&mut self, small: usize) {
        self.peak = self.peak.max(self.mapped + small * PAGE as usize);
    }
    fn gap(&self, bytes: u32) -> Option<(usize, usize, u32)> {
        if bytes > MAX { return None }
        self.slabs.iter().enumerate().find_map(|(n,s)| s.place(bytes).map(|(i,start)| (n,i,start)))
    }
    pub fn fits(&self, bytes: u32, room: usize, reserve: usize) -> bool {
        self.gap(bytes).is_some() || room > bytes as usize + reserve && sys::fits(bytes)
    }
    pub fn take(&mut self, bytes: u32) -> u32 {
        if let Some((n,i,start)) = self.gap(bytes) {
            self.packed += 1;
            return self.slabs[n].put(i, start, bytes);
        }
        // При нехватке смежных страниц достаточно куска ровно под одну ячейку.
        if bytes <= MAX && crate::room() > SLAB as usize + crate::LAST {
            let base = sys::take(SLAB);
            if base != 0 {
                self.mapped += SLAB as usize;
                let mut s = Slab { base, ..Slab::default() };
                s.put(0, 0, bytes);
                self.slabs.push(s);
                return base;
            }
        }
        let addr = sys::take(bytes);
        if addr != 0 { self.mapped += bytes.next_multiple_of(PAGE) as usize }
        addr
    }
    pub fn give(&mut self, addr: u32, bytes: u32) {
        if bytes <= MAX && let Some(n) = self.slabs.iter().position(|s| addr.wrapping_sub(s.base) < SLAB) {
            self.slabs[n].remove(addr);
            if self.slabs[n].len == 0 {
                let slab = self.slabs.swap_remove(n);
                sys::give(slab.base, SLAB);
                self.mapped -= SLAB as usize;
            }
            return;
        }
        sys::give(addr, bytes);
        self.mapped -= bytes.next_multiple_of(PAGE) as usize;
    }
}
