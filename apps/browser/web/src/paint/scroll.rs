//! Повторно используем только те строки, для которых та же опись даёт те же пиксели.
//! Отпечаток в координатах полоски: годится и для движущегося текста, и для
//! неподвижной шапки. Незнакомый эффект помечаем нулём и рисуем заново.
use super::{List, Paint, What, TILE, cross, is_empty};
use alloc::vec::Vec;

pub(super) const LINE: i32 = 8; // делит высоту плитки (24) и шаг строки колеса (40)
#[inline]
fn mix(hash: u32, word: u32) -> u32 {
    (hash ^ word).wrapping_mul(0x0100_0193).rotate_left(7)
}

/// Отпечаток скругления в координатах полоски. Записываем высоту и
/// радиусы один раз на примитив, а положение верхнего края — на полоску.
fn round_key(round: &super::ink::Round, mut key: u32) -> u32 {
    let a = round.area;
    key = [a[0], a[2], a[3].wrapping_sub(a[1])].into_iter().fold(key, |h,v| mix(h,v as u32));
    round.corners.iter().fold(key, |h,c| mix(h,c.as_ref().map_or(0, |corner| corner.mark)))
}

// Вертикальный адрес именно той выборки, которую делает ink::picture.
// При смещении на целое число строк младшие биты f32 могут отличаться.
// Для ближайшего соседа важен только номер строки, для фильтра — ещё
// восемь бит веса. Горизонтальные коэффициенты проверяются отдельно.
fn source_row(shown: &super::ink::Shown, line: i32) -> u32 {
    let m = &shown.back;
    let v = m[3] * (line as f32 + 0.5) + m[5];
    if !shown.smooth || (m[0]-1.0).abs()<1e-4 && (m[3]-1.0).abs()<1e-4 {
        return (((v*65536.0) as i64)>>16) as u32
    }
    let y = v-0.5;
    let row = crate::float::floor(y);
    mix(row.to_bits(),((y-row)*256.0) as u32)
}

fn stripes(list: &List, (width, height): (i32,i32), cols: i32, phase: i32) -> Vec<u32> {
    let rows = (height + phase + LINE - 1) / LINE;
    let mut keys = alloc::vec![mix(23, list.ground).max(1); (cols * rows) as usize];
    let mut at = 0;
    while at < list.items.len() {
        let item = &list.items[at];
        at = if let What::Layer { end, .. } = item.what { end as usize } else { at + 1 };
        let a = cross(item.area, [0,0,width,height]);
        if is_empty(a) { continue }
        let clip = &list.clips[item.clip as usize];
        let by_id = |id: u32| &list.rounds[id as usize];
        let (outer, hole) = match item.what {
            What::Round { outer, hole, .. } => (Some(by_id(outer)), hole.map(by_id)),
            What::Shadow { hole, .. } => (None, Some(by_id(hole))),
            _ => (None,None),
        };
        let kind = match item.what {
            What::Round { paint, .. } => What::Rect(paint),
            v => v,
        };
        let mut stamp = match kind {
            _ if !clip.shapes.is_empty() => 0,
            What::Rect(Paint::Plain(color)) => mix(1, color),
            What::Rect(Paint::Picture(n, shown)) if shown.back[1] == 0.0 && shown.back[2] == 0.0 => {
                let flags = (shown.part as u32) << 2 | (shown.again as u32) << 1 | shown.smooth as u32;
                let m = shown.back;
                [list.pictures[n as usize].serial, flags, m[0].to_bits(), m[3].to_bits(), m[4].to_bits()].into_iter().fold(2,mix)
            }
            What::Text { from, to, size, look, paint: Paint::Plain(color), .. } => {
                let start = [size.to_bits(), color, look.slant as u32 * 2 + look.thick as u32].into_iter().fold(3,mix);
                list.glyphs[from as usize..to as usize].iter().fold(start, |h,g| mix(mix(h,g.x.to_bits()),(g.face as u32)<<16 | g.glyph as u32))
            }
            What::Shadow { body, radius, sigma, inner, color, .. } => {
                // ink::shadow. GRAIN повторяется через четыре строки, LINE кратен четырём.
                [body[0].to_bits(), body[2].to_bits(), (body[3]-body[1]).to_bits(),
                 radius.to_bits(), sigma.to_bits(), inner as u32, color].into_iter().fold(4,mix)
            }
            _ => 0,
        };
        let curved = outer.is_some() || hole.is_some() || !clip.rounds.is_empty();
        if stamp != 0 && curved {
            stamp = mix(stamp, 4 * clip.rounds.len() as u32 + 2 * outer.is_some() as u32 + hole.is_some() as u32);
            for shape in outer.into_iter().chain(hole).chain(&clip.rounds) {
                stamp = round_key(shape, stamp);
            }
        }
        let opaque = match kind {
            What::Rect(Paint::Plain(color)) => color >> 24 == 255,
            What::Rect(Paint::Picture(n, shown)) => {
                let dots = &list.pictures[n as usize];
                shown.part == 255 && dots.width != 0 && dots.height != 0 && dots.mask().is_none()
            }
            _ => false,
        };
        for r in (a[1]+phase)/LINE..=(a[3]+phase-1)/LINE {
            let y = r * LINE - phase;
            let top = a[1].max(y);
            let bottom = a[3].min(y + LINE);
            let mut key = [a[0], a[2], top-y, bottom-y].into_iter().fold(stamp, |h,v| mix(h,v as u32));
            if stamp != 0 && curved {
                for shape in outer.into_iter().chain(hole).chain(&clip.rounds) {
                    key = mix(key, shape.area[1].wrapping_sub(y) as u32);
                }
            }
            match kind {
                What::Text { base, .. } => {
                    for v in [base-y, clip.area[0], clip.area[2], clip.area[1].max(y)-y, clip.area[3].min(y+LINE)-y] {
                        key = mix(key,v as u32);
                    }
                }
                What::Rect(Paint::Picture(_, shown)) => {
                    for line in top..bottom {
                        key = mix(key, source_row(&shown,line));
                    }
                }
                What::Shadow { body, .. } => {
                    // Те же вычитания f32, что при рисовании. Простое body[1]-y
                    // не гарантирует совпадения результата около границ округления.
                    key = mix(key,(y & 3) as u32);
                    let middle = (body[1] + body[3]) / 2.0;
                    for line in top..bottom {
                        key = mix(key,(line as f32 + 0.5 - middle).abs().to_bits());
                    }
                }
                _ => {}
            }
            for c in a[0]/TILE.0..=(a[2]-1)/TILE.0 {
                let (x0,x1) = (c*TILE.0, ((c+1)*TILE.0).min(width));
                let full = |shape: &super::ink::Round| (top..bottom).all(|line| shape.is_full(line, x0.max(a[0]), x1.min(a[2])));
                if let Some(h) = hole && !matches!(kind, What::Shadow { inner: true, .. }) && full(h) {
                    continue;
                }
                let v = &mut keys[(r * cols + c) as usize];
                // Стираем даже неизвестные нижние слои только при доказанном
                // непрозрачном покрытии всей ячейки, включая все отсечения.
                if stamp != 0 && opaque && top == y && bottom == y+LINE && a[0] <= x0 && a[2] >= x1
                    && hole.is_none() && outer.is_none_or(full) && clip.rounds.iter().all(full)
                {
                    *v = mix(13,key);
                } else if *v != 0 {
                    *v = if stamp == 0 { 0 } else { mix(*v,key) };
                }
            }
        }
    }
    keys
}

// Отпечатки полос, которые Tang получил ПОСЛЕ исходного кадра. Ячейки
// индексируются строками документа, поэтому перенос ленты не трогает их.
// Неполные восьмёрки принимаем только после заполнения из той же описи.
#[derive(Default)]
pub(super) struct Uploaded(Vec<(i32,u8,[u32;32])>);
impl Uploaded {
    pub(super) fn note(&mut self, top: i32, keys: &[u32], y: i32, rows: i32) {
        const N: usize = 1440/8+1;
        if self.0.is_empty() {
            if self.0.try_reserve_exact(N).is_err() { return }
            self.0.resize(N,(-1,0,[0;32]));
        }
        for doc in y/LINE..=(y+rows-1)/LINE {
            let k = ((doc-top/LINE)*32) as usize;
            let Some(slice) = keys.get(k..k+32) else { continue };
            let slot = &mut self.0[doc as usize%N];
            if doc != slot.0 || slot.2 != slice {
                slot.0 = doc;
                slot.1 = 0;
                slot.2.copy_from_slice(slice);
            }
            let a = (y-doc*LINE).max(0);
            let b = (y+rows-doc*LINE).min(LINE);
            slot.1 |= ((1u16<<b)-(1u16<<a)) as u8;
        }
    }
    pub(super) fn invalidate(&mut self, y:i32, rows:i32) {
        if self.0.is_empty() || y<0 || rows<=0 { return }
        let n=self.0.len();
        for doc in y/LINE..=(y+rows-1)/LINE {
            self.0[doc as usize%n] = (doc,0,[0;32]);
        }
    }
    fn get(&self, doc: i32, col: i32) -> Option<u32> {
        if self.0.is_empty() || doc < 0 { return None }
        let (at,mask,row) = &self.0[doc as usize%self.0.len()];
        (*at == doc).then(|| if *mask == 255 { row[col as usize] } else { 0 })
    }
}
pub(super) fn preview_keys(list: &List, top:i32) -> Vec<u32> {
    stripes(list,(1280,720),32,top.rem_euclid(LINE))
}

#[derive(Default, Clone)]
pub(super) struct Scroll {
    y: i32,
    keys: Vec<u32>,
    pinned: Vec<(i32,i32)>,
    pub(super) shifted: bool,
    pub(super) held: i32,
}
/// Вызов только для части окна без панелей браузера. Интервал [top,bottom).
pub struct MoveRows<'a> {
    pub top: i32,
    pub bottom: i32,
    pub copy: &'a mut dyn FnMut(i32,i32,i32) -> bool,
}
impl Scroll {
    // В Tang после обновления остаются и строки вне видимой области.
    // Записать новые отпечатки по координате документа, не выбрасывая
    // прежние на обратном пути. При отмене не подтверждать пропуски.
    pub(super) fn record(&self, uploaded: &mut Uploaded, top: i32, bottom: i32) {
        if self.y >= 0 && top >= self.y && top < bottom && bottom <= self.y+720 && !self.keys.is_empty() {
            uploaded.note(self.y,&self.keys,top,bottom-top);
        }
    }
    // Если подготовку прервали, в непереданных ячейках всё ещё
    // находятся старые пиксели ленты. Чужой ключ не подставляем.
    pub(super) fn pending(&mut self, uploaded:&Uploaded, [l,t,r,b]:super::Area, cols:i32) {
        let phase=self.y.rem_euclid(LINE);
        for row in (t+phase)/LINE..=(b+phase-1)/LINE {
            for col in l/TILE.0..=(r-1)/TILE.0 {
                if let Some(key)=self.keys.get_mut((row*cols+col) as usize) {
                    let whole = row*LINE >= t+phase && (row+1)*LINE <= b+phase;
                    *key = if cols==32 && whole {
                        uploaded.get(self.y.div_euclid(LINE)+row,col).unwrap_or(0)
                    } else { 0 };
                }
            }
        }
    }
    pub(super) fn clear(&mut self) { self.keys.clear(); self.pinned.clear(); self.shifted = false; self.held = 0 }
    pub(super) fn shifted(&mut self) { self.shifted = true; self.held = 0 }
    // Для частичной ленты пригодны только верхние закреплённые слои.
    pub(super) fn header(&self) -> Option<i32> {
        if self.keys.is_empty() { return None }
        let mut bottom = 0;
        for &(t,b) in &self.pinned {
            if b > 360 || t > 180 { return None }
            bottom = bottom.max(b);
        }
        Some((bottom+TILE.1-1)/TILE.1*TILE.1)
    }
    pub(super) fn prepare(&mut self, list: &List, size: (i32,i32), y: i32, before: &mut [u32], after: &[u32], target: Option<MoveRows>, uploaded: &Uploaded, damage: &mut super::Bands) {
        let shifted = core::mem::take(&mut self.shifted);
        // Лента уже на экране. Нельзя повторно сдвигать окно и нельзя
        // оставлять плитку только потому, что она не менялась до прокрутки.
        let held = core::mem::take(&mut self.held);
        if shifted {
            let count = (held / TILE.1 * ((size.0+TILE.0-1)/TILE.0)) as usize;
            for (a,b) in before.iter_mut().zip(after).skip(count) { *a = !*b; }
        }
        let Some(target) = target else { self.clear(); return };
        let cols = (size.0 + TILE.0 - 1) / TILE.0;
        let delta = y - self.y;
        // Полосы привязаны к документу даже после шага не кратного 8.
        let phase = y.rem_euclid(LINE);
        let offset = (delta + self.y.rem_euclid(LINE) - phase) / LINE;
        let old = core::mem::replace(&mut self.keys, stripes(list,size,cols,phase));
        self.y = y;
        // COPY переносит целые строки. Отдельно защищаем источник
        // прошлого кадра и приёмник этого, включая тени sticky и fixed.
        let mut pinned = Vec::new();
        for &(from,to) in list.fixed.iter().chain(&list.sticky) {
            let (mut t,mut b) = (size.1,0);
            for item in &list.items[from..to] {
                let area = cross(item.area,[0,0,size.0,size.1]);
                if !is_empty(area) { t = t.min(area[1]); b = b.max(area[3]); }
            }
            if t < b { pinned.push((t,b)) }
        }
        let previous = core::mem::replace(&mut self.pinned,pinned);
        if !shifted && delta == 0 || old.is_empty() || before.len() != after.len() { return }
        let first = if shifted && held>0 { held } else { target.top.max(0) };
        let last = target.bottom.min(size.1);
        let n = last - first - delta.abs();
        if !shifted && n <= 0 { return }
        let dst = first + (-delta).max(0);
        let matches = |r:i32,c:i32,original:bool| {
            let key = self.keys[(r*cols+c) as usize];
            if key == 0 { return false }
            if shifted && size == (1280,720) && let Some(sent) = uploaded.get(y.div_euclid(LINE)+r,c) {
                return sent == key
            }
            original && old.get(((r+offset)*cols+c) as usize) == Some(&key)
        };
        // Лента уже на экране. Не раздувать одну изменившуюся полоску
        // до высоты плитки, тем более двух плиток при некратном сдвиге.
        if shifted && size == (1280,720) && held >= 48 && held % TILE.1 == 0 && last == 720 {
            damage.top = first;
            damage.phase = phase;
            for r in (first+phase)/LINE..=(last+phase-1)/LINE {
                let t = r*LINE-phase;
                let original = t >= dst && t+LINE <= dst+n;
                for c in 0..cols {
                    if !matches(r,c,original) { damage.rows[r as usize] |= 1<<c }
                }
            }
            return
        }
        let same = |i: usize| {
            let (row,c) = (i as i32 / cols, i as i32 % cols);
            let top = row * TILE.1;
            let original = top >= dst && top+TILE.1 <= dst+n;
            (original || shifted && size == (1280,720)) &&
                ((top+phase)/LINE..=(top+TILE.1-1+phase)/LINE).all(|r| matches(r,c,original))
        };
        let (mut lo,mut hi) = if shifted { (first,last) } else { (dst,dst+n) };
        if !shifted {
            // Один непрерывный интервал с наибольшей экономией плиток.
            // До подтверждения COPY метки экрана остаются действительными.
            let (mut best, mut gain, mut begin) = (0,0,0);
            let touches = |ranges:&[(i32,i32)], line| {
                ranges.iter().any(|&(t,b)| t < line+TILE.1 && b > line)
            };
            for row in (dst+TILE.1-1)/TILE.1..(dst+n)/TILE.1 {
                let top = row*TILE.1;
                if touches(&previous,top+delta) || touches(&self.pinned,top) {
                    gain = 0;
                    continue
                }
                if gain == 0 { begin = top }
                for i in (row*cols) as usize..((row+1)*cols) as usize {
                    gain += i32::from(before[i]!=after[i]) - i32::from(!same(i));
                }
                if gain > best {
                    best = gain;
                    lo = begin;
                    hi = top+TILE.1;
                }
                gain = gain.max(0);
            }
            if best < 3 || !(target.copy)(lo+delta,lo,hi-lo) { return }
        }
        for (i,key) in before.iter_mut().enumerate() {
            let top = (i as i32 / cols)*TILE.1;
            if top < hi && top+TILE.1 > lo {
                *key = if same(i) { after[i] } else { !after[i] }
            }
        }
        if shifted && held == 0 {
            for &(from,to) in &list.fixed {
                for item in &list.items[from..to] {
                    let r = cross(item.area,[0,0,size.0,size.1]);
                    if is_empty(r) { continue }
                    for row in r[1]/TILE.1..=(r[3]-1)/TILE.1 {
                        for col in r[0]/TILE.0..=(r[2]-1)/TILE.0 {
                            let at = (row*cols+col) as usize;
                            before[at] = !after[at];
                        }
                    }
                }
            }
        }
    }
}
