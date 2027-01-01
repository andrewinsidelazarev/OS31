//! Прямоугольники экрана и то, что на экране устарело.
use os::alloc::vec::Vec;

/// `x1`, `y1` — уже за краем.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub struct Rect {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}
impl Rect {
    pub const fn new(x0: i32, y0: i32, x1: i32, y1: i32) -> Rect {
        Rect { x0, y0, x1, y1 }
    }
    pub const fn sized(x: i32, y: i32, width: i32, height: i32) -> Rect {
        Rect::new(x, y, x + width, y + height)
    }
    pub fn empty(&self) -> bool {
        self.x0 >= self.x1 || self.y0 >= self.y1
    }
    pub fn has(&self, x: i32, y: i32) -> bool {
        x >= self.x0 && x < self.x1 && y >= self.y0 && y < self.y1
    }
    pub fn width(&self) -> i32 {
        self.x1 - self.x0
    }
    pub fn height(&self) -> i32 {
        self.y1 - self.y0
    }
    /// Общая часть.
    pub fn cut(&self, by: &Rect) -> Rect {
        Rect::new(self.x0.max(by.x0), self.y0.max(by.y0), self.x1.min(by.x1), self.y1.min(by.y1))
    }
    /// Больше на столько: слева, сверху, справа, снизу.
    pub fn wider(&self, left: i32, top: i32, right: i32, bottom: i32) -> Rect {
        Rect::new(self.x0 - left, self.y0 - top, self.x1 + right, self.y1 + bottom)
    }
    pub fn moved(&self, dx: i32, dy: i32) -> Rect {
        Rect::new(self.x0 + dx, self.y0 + dy, self.x1 + dx, self.y1 + dy)
    }
    /// Всё, кроме `hole`, которое лежит внутри: выше него, ниже, слева и справа. Бывают и пустые.
    pub fn around(&self, hole: &Rect) -> [Rect; 4] {
        let row = Rect { y0: hole.y0, y1: hole.y1, ..*self };
        [Rect { y1: hole.y0, ..*self }, Rect { y0: hole.y1, ..*self }, Rect { x1: hole.x0, ..row }, Rect { x0: hole.x1, ..row }]
    }
    pub fn area(&self) -> i32 {
        self.width() * self.height()
    }
    /// Наименьший, где поместятся оба.
    pub fn with(&self, other: &Rect) -> Rect {
        Rect::new(self.x0.min(other.x0), self.y0.min(other.y0), self.x1.max(other.x1), self.y1.max(other.y1))
    }
}

/// Что перерисовать. Два далёких места держим отдельно: часы в одном углу и буква в другом — не повод рисовать весь экран. Близкие
/// соединяются, если лишнего при этом выходит мало; кончились места — соединяются те, что ближе всего. Части не бывают больше экрана.
pub struct Stale(Vec<Rect>);
impl Stale {
    const MOST: usize = 8;

    pub const fn new() -> Stale {
        Stale(Vec::new())
    }
    pub fn add(&mut self, fresh: Rect) {
        if fresh.empty() {
            return;
        }
        let mut fresh = fresh;
        while let Some(near) = self.0.iter().position(|part| part.with(&fresh).area() <= (part.area() + fresh.area()) * 5 / 4) {
            fresh = fresh.with(&self.0.swap_remove(near)); // выросший мог достать до остальных: проверить их снова
        }
        if self.0.len() < Self::MOST {
            self.0.push(fresh);
        } else if let Some(near) = self.0.iter_mut().min_by_key(|part| part.with(&fresh).area() - part.area()) {
            *near = near.with(&fresh);
        }
    }
    /// Забрать всё, что накопилось.
    pub fn take(&mut self) -> Vec<Rect> {
        core::mem::take(&mut self.0)
    }
}
