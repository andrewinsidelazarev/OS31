//! Запас готовых букв.
//!
//! Нарисовать букву из контура — сотни действий на каждую, а на странице их тысячи, и большинство повторяется. Поэтому нарисованная
//! буква остаётся в запасе. Все рисунки лежат подряд в одном куске памяти; когда он кончается, запас начинается заново: то, что нужно
//! сейчас, нарисуется снова за доли секунды.
use super::list::Glyph;
use crate::font::{Fonts, Look, raster::{Shape, draw}};
use alloc::{collections::BTreeMap, vec::Vec};

/// Место рисунка в общем куске и относительно пера.
#[derive(Clone, Copy, Default)]
pub struct Spot {
    pub left: i16,
    pub top: i16,
    pub width: u16,
    pub height: u16,
    at: u32,
}
#[derive(Default)]
pub struct Glyphs {
    list: BTreeMap<u64, Spot>,
    dots: Vec<u8>,
    now: Option<Spot>,
}
const LIMIT: usize = 192 << 10;
const STEP: usize = 32 << 10;
fn key(glyph: &Glyph, look: Look, size: f32, shift: u8) -> u64 {
    let size = (size * 16.0) as u64 & 0xFFFF;
    (glyph.face as u64) << 48 | (glyph.glyph as u64) << 32 | size << 16 | (look.slant as u64) << 9 | (look.thick as u64) << 8 | shift as u64
}
impl Glyphs {
    /// Найти готовую: она станет последней.
    pub fn find(&mut self, glyph: &Glyph, look: Look, size: f32, shift: u8) -> Option<Spot> {
        self.now = self.list.get(&key(glyph, look, size, shift)).copied();
        self.now
    }
    /// Последняя найденная или нарисованная.
    pub fn last(&self) -> Option<(Spot, &[u8])> {
        let spot = self.now?;
        let from = spot.at as usize;
        Some((spot, &self.dots[from..from + spot.width as usize * spot.height as usize]))
    }
    fn put(&mut self, key: u64, mut spot: Spot, dots: &[u8]) {
        if self.dots.len() + dots.len() > LIMIT {
            self.list.clear();
            self.dots.clear();
        }
        if self.dots.len() + dots.len() > self.dots.capacity() {
            self.dots.reserve_exact(dots.len().max(STEP));
        }
        spot.at = self.dots.len() as u32;
        self.dots.extend_from_slice(dots);
        self.list.insert(key, spot);
        self.now = Some(spot);
    }
    pub fn clear(&mut self) {
        *self = Glyphs::default();
    }
}
impl Fonts {
    /// Нарисовать букву и положить в запас.
    pub fn draw(&mut self, glyph: &Glyph, look: Look, size: f32, shift: u8) {
        let shape = Shape { size, shift: shift as f32 * 0.25, slant: look.slant, bold: if look.thick { size / 24.0 } else { 0.0 } };
        let (spot, dots) = match draw(self.face(glyph.face), glyph.glyph, shape) {
            Some(bitmap) => (Spot { left: bitmap.left as i16, top: bitmap.top as i16, width: bitmap.width as u16, height: bitmap.height as u16, at: 0 }, bitmap.alpha),
            None => (Spot::default(), Vec::new()),
        };
        self.glyphs.put(key(glyph, look, size, shift), spot, &dots);
    }
}
