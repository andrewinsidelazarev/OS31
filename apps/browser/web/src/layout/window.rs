//! Окно чтения для готового HTML. Живой документ с JS сюда не попадает.
//!
//! Координаты коробок, стили и прямоугольники ссылок нужны и вдали от экрана.
//! Для остальных данных абзаца держим либо готовые строки, либо сжатую полосу.
//! Диск хранит HTML и оригиналы изображений. Полосы зависят от шрифта и размера
//! окна, живут только в памяти вкладки и не читаются из недоверенного файла.
use super::{inline::{Do, Frag, Inline, Line, Tail}, *};
use js::packed::Packed;

#[derive(Default)]
pub(super) struct Window {
    bands: Vec<Band>,
    pictures: Vec<Range>,
    last: Option<f32>,
}
struct Range {
    top: f32,
    bottom: f32,
    key: u32,
}
struct Band {
    top: f32,
    bottom: f32,
    ids: Vec<At>,
    size: usize,
    cold: Option<Packed>,
}
// Не создаём второй экземпляр страницы на пике сжатия. Слишком большой
// одиночный абзац остаётся в обычном виде.
const LIMIT: usize = 16 << 10;
const SPACE: usize = js::LAST + (96 << 10);

impl Layout {
    // Отбрасывать по Y можно только то, что неподвижно относительно документа.
    // Сложные случаи остаются у обычного рисовальщика и проверки попаданий.
    fn reading_y(&self, dom: &Dom, at: At) -> Option<f32> {
        let mut y = 0.0;
        let mut id = at;
        while id != 0 {
            let b = &self[id];
            if matches!(b.style.word(p::position), w::fixed | w::sticky) || place::is_turned(&b.style)
                || id != self.root && b.scrolls() && (self.scroll_room(id).1 > 0.0 || place::scroll_of(dom, b.node).1 != 0.0) {
                return None;
            }
            y += b.y + self.shift_of(dom, id).1;
            id = self.base_of(id);
        }
        y.is_finite().then_some(y)
    }

    fn index_page(&self, dom: &Dom) -> Window {
        let mut index = Window::default();
        let mut rows = Vec::new();
        for at in 1..self.boxes.len() as At {
            let bx = &self[at];
            if bx.sort == Sort::Image {
                if let Some(number) = dom[bx.node].extra.as_ref().map(|e| e.image).filter(|n| *n != 0) {
                    let top = self.reading_y(dom, at).unwrap_or(f32::NEG_INFINITY);
                    let bottom = if top.is_finite() { top + bx.h } else { f32::INFINITY };
                    index.pictures.push(Range { top, bottom, key: number });
                }
            }
            let Some(run) = &bx.inline else { continue };
            if run.lines.is_empty() || run.text.is_empty() || run.draw_bytes() > LIMIT { continue }
            let Some(y) = self.reading_y(dom, at) else { continue };
            let (mut top, mut bottom) = (y, y + bx.h);
            for f in &run.frags {
                let edge = y + f.y + self.span_shift(at, f.span).1;
                top = top.min(edge);
                bottom = bottom.max(edge + f.h);
            }
            rows.push(Range { top, bottom, key: at });
        }
        rows.sort_unstable_by(|a, b| a.top.total_cmp(&b.top));
        for row in rows {
            let size = self[row.key].inline.as_ref().unwrap().draw_bytes();
            if index.bands.last().is_none_or(|b| b.size + size > LIMIT || row.bottom.max(b.bottom) - b.top > self.view.height * 0.25) {
                index.bands.push(Band { top: row.top, bottom: row.bottom, ids: Vec::new(), size: 0, cold: None });
            }
            let b = index.bands.last_mut().unwrap();
            b.bottom = b.bottom.max(row.bottom);
            b.ids.push(row.key);
            b.size += size;
        }
        index
    }

    // При новой раскладке необходимо вернуть все строки до первого измерения.
    pub(super) fn thaw(&mut self) {
        if let Some(mut index) = self.window.take() {
            for b in &mut index.bands { b.open(self) }
        }
    }

    /// Вызывается до отрисовки и до проверки мыши, включая резкий переход по якорю.
    pub(crate) fn slide(&mut self, dom: &Dom, room: fn() -> usize) {
        let y = self.scroll.1;
        if !self.reading || self.root == 0 || self.window.as_ref().is_some_and(|w| w.last == Some(y)) { return }
        let mut index = match self.window.take() {
            Some(w) => w,
            None if room() < SPACE || self.boxes.len() > room().saturating_sub(SPACE) / 96 => return,
            None => Box::new(self.index_page(dom)),
        };
        let spare = self.view.height.max(200.0);
        let end = y + self.view.height + spare;
        let near = |b: &Band| b.bottom >= y - spare && b.top <= end;
        // На скачке сначала освободить дальний край, только затем поднять ближний.
        for b in &mut index.bands {
            if !near(b) && b.cold.is_none() && room() >= SPACE { b.close(self) }
        }
        for b in &mut index.bands {
            if near(b) { b.open(self) }
        }
        index.last = Some(y);
        self.window = Some(index);
    }

    pub(crate) fn distant_picture(&self, number: u32) -> bool {
        let Some(index) = &self.window else { return false };
        let y = self.scroll.1;
        let h = self.view.height;
        // У одного адреса бывает несколько мест. Фоны без своей коробки остаются в LRU.
        let mut known = false;
        for r in index.pictures.iter().filter(|r| r.key == number) {
            if r.bottom >= y - h && r.top <= y + 2.0 * h { return false }
            known = true;
        }
        known
    }

    /// Всего абзацев в индексе, свернуто, байтов данных до сжатия и в полосах.
    pub fn window_stats(&self) -> (usize, usize, usize, usize) {
        let mut result = (0, 0, 0, 0);
        if let Some(w) = &self.window {
            for b in &w.bands {
                result.0 += b.ids.len();
                if let Some(pack) = &b.cold {
                    result.1 += b.ids.len();
                    result.2 += b.size;
                    result.3 += pack.bytes();
                }
            }
        }
        result
    }
}

impl Band {
    fn close(&mut self, layout: &mut Layout) {
        let mut data = Vec::with_capacity(self.size);
        for &at in &self.ids { layout[at].inline.as_ref().unwrap().write_draw(&mut data) }
        let pack = Packed::new(&data);
        for &at in &self.ids {
            let run = layout[at].inline.as_mut().unwrap();
            run.text = String::new();
            run.lines = Vec::new();
            // pieces_of() всё ещё возвращает точные рамки ссылок, в том числе многострочных.
            run.frags.retain(|f| f.what == Do::Open);
            run.frags.shrink_to_fit();
        }
        self.cold = Some(pack);
    }
    fn open(&mut self, layout: &mut Layout) {
        let Some(pack) = self.cold.take() else { return };
        let data = pack.whole();
        let mut from = &data[..];
        for &at in &self.ids { layout[at].inline.as_mut().unwrap().read_draw(&mut from) }
        debug_assert!(from.is_empty());
    }
}

// Только собственные данные Packed. Без копирования адресов, паддинга и битов
// перечислений Rust. Координаты f32 сохраняются без округления.
impl Inline {
    fn draw_bytes(&self) -> usize {
        12 + self.text.len() + self.lines.len() * 20 + self.frags.len() * 32
    }
    fn write_draw(&self, data: &mut Vec<u8>) {
        let word = |data: &mut Vec<u8>, n: u32| data.extend_from_slice(&n.to_le_bytes());
        word(data, self.text.len() as u32);
        data.extend_from_slice(self.text.as_bytes());
        word(data, self.lines.len() as u32);
        for line in &self.lines {
            for n in [line.y.to_bits(), line.h.to_bits(), line.base.to_bits(), line.from, line.to] { word(data, n) }
        }
        word(data, self.frags.len() as u32);
        for f in &self.frags {
            debug_assert!(matches!(f.what, Do::Open | Do::Text));
            let tail = match f.tail { Tail::None => 0, Tail::Dots => 1, Tail::Hyphen => 2 };
            let tag = f.span as u32 | ((f.what == Do::Open) as u32) << 16 | tail << 17;
            for n in [tag, f.from, f.to, f.x.to_bits(), f.y.to_bits(), f.w.to_bits(), f.h.to_bits(), f.extra.to_bits()] { word(data, n) }
        }
    }
    fn read_draw(&mut self, data: &mut &[u8]) {
        fn word(data: &mut &[u8]) -> u32 {
            let (four, rest) = data.split_at(4);
            *data = rest;
            u32::from_le_bytes(four.try_into().unwrap())
        }
        fn value(data: &mut &[u8]) -> f32 { f32::from_bits(word(data)) }
        let size = word(data) as usize;
        let (text, rest) = data.split_at(size);
        *data = rest;
        self.text = core::str::from_utf8(text).unwrap().into();
        let count = word(data) as usize;
        self.lines = Vec::with_capacity(count);
        for _ in 0..count {
            self.lines.push(Line { y: value(data), h: value(data), base: value(data), from: word(data), to: word(data) });
        }
        let count = word(data) as usize;
        self.frags.clear();
        self.frags.reserve_exact(count);
        for _ in 0..count {
            let tag = word(data);
            let what = if tag & (1 << 16) != 0 { Do::Open } else { Do::Text };
            let tail = match tag >> 17 { 1 => Tail::Dots, 2 => Tail::Hyphen, _ => Tail::None };
            self.frags.push(Frag { what, span: tag as u16, from: word(data), to: word(data),
                x: value(data), y: value(data), w: value(data), h: value(data), extra: value(data), tail });
        }
    }
}
