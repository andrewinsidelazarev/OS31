//! Изменённые области до подтверждения кадра. Первый DRAW отнимает ключ
//! PAN. Пока ключ доступен окну, можно отменить весь кадр без записи в Tang.
use super::{Area, Brush, scroll::Scroll};
use alloc::vec::Vec;

pub struct Draft {
    // Только отпечатки последнего показанного кадра, без шрифтов и растров.
    marks: Vec<u32>,
    scroll: Scroll,
    size: (i32,i32),
    fixed: bool,
    sticky: bool,
    covers: Vec<Area>,
    column: Option<Area>,
    rail: bool,
    areas: Vec<(Area, usize, Vec<u16>)>,
    scratch: Vec<u16>,
    pixels: usize,
}

// Один бит на восемь пикселей. Одноцветная группа занимает одно слово.
// Сохраняем исходную полосу, если упакованная оказалась не короче.
fn pack(line: &[u16], buf: &mut Vec<u16>) {
    buf.clear();
    for span in line.chunks(128) {
        let header = buf.len();
        buf.push(0);
        for (i,run) in span.chunks(8).enumerate() {
            if run.iter().all(|&p| p == run[0]) {
                buf[header] |= 1 << i;
                buf.push(run[0]);
            } else {
                buf.extend_from_slice(run);
            }
        }
    }
}

fn unpack(mut src: &[u16], n: usize, buf: &mut Vec<u16>) {
    buf.clear();
    while buf.len() < n {
        let mask = src[0];
        src = &src[1..];
        for i in 0..16 {
            let count = (n - buf.len()).min(8);
            if count == 0 { break }
            if mask & (1 << i) != 0 {
                buf.resize(buf.len()+count,src[0]);
                src = &src[1..];
            } else {
                buf.extend_from_slice(&src[..count]);
                src = &src[count..];
            }
        }
    }
}

impl Draft {
    pub fn new(brush: &Brush) -> Self {
        Self {
            marks: brush.marks.clone(), scroll: brush.scroll.clone(),
            size: brush.size, fixed: brush.fixed, sticky: brush.sticky,
            covers: brush.covers.clone(), column: brush.column, rail: brush.rail,
            areas: Vec::new(), scratch: Vec::new(), pixels: 0,
        }
    }
    pub fn cancel(self, brush: &mut Brush) {
        brush.marks = self.marks;
        brush.scroll = self.scroll;
        brush.size = self.size;
        brush.fixed = self.fixed;
        brush.sticky = self.sticky;
        brush.covers = self.covers;
        brush.column = self.column;
        brush.rail = self.rail;
    }
    pub fn push(&mut self, area: Area, dots: &[u16]) -> bool {
        self.scratch.clear();
        let wanted = dots.len() + dots.len().div_ceil(128);
        if self.pixels + dots.len() > 1280*720 || self.areas.try_reserve(1).is_err()
            || self.scratch.try_reserve_exact(wanted).is_err() { return false }
        pack(dots,&mut self.scratch);
        let src = if self.scratch.len() < dots.len() { &self.scratch[..] } else { dots };
        let mut data = Vec::new();
        if data.try_reserve_exact(src.len()).is_err() { return false }
        data.extend_from_slice(src);
        self.areas.push((area,dots.len(),data));
        self.pixels += dots.len();
        true
    }
    pub fn commit(mut self, mut send: impl FnMut(Area,&[u16])) -> (usize,usize) {
        // Все выделения завершены до первого DRAW, включая место для распаковки.
        let mut bytes = 0;
        for (area,n,data) in self.areas {
            bytes += data.len()*2;
            if n == data.len() { send(area,&data) }
            else {
                unpack(&data,n,&mut self.scratch);
                send(area,&self.scratch);
            }
        }
        (self.pixels,bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_rgb565_draft() {
        let mut draft = Draft::new(&Brush::default());
        let mut samples = Vec::new();
        for n in [1,7,8,9,15,127,128,129,257,15360,30720] {
            for step in [0,1,2] {
                let pixels = (0..n).map(|i| match step {
                    0 => 65535, 1 => i as u16,
                    _ => if (i/8)%3 == 0 { i as u16 } else { 0x7bef }
                }).collect::<Vec<_>>();
                assert!(draft.push([n,step,0,0], &pixels));
                samples.push(([n,step,0,0],pixels));
            }
        }
        let mut iter = samples.iter();
        let (n,used) = draft.commit(|area,data| {
            let (expected,src) = iter.next().unwrap();
            assert_eq!(area,*expected);
            assert_eq!(src,data);
        });
        assert!(iter.next().is_none());
        assert!(used < 2*n);
    }
}
