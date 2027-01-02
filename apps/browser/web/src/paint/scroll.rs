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

fn stripes(list: &List, (width, height): (i32,i32), cols: i32, phase: i32, held:i32) -> Vec<u32> {
    let rows = (height + phase + LINE - 1) / LINE;
    let mut keys = alloc::vec![mix(23, list.ground).max(1); (cols * rows) as usize];
    let mut at = 0;
    let mut sources=list.sources.iter().peekable();
    // В ленте только документ. Бегунок уже перенесён командой PAN.
    while at < list.rail_start.unwrap_or(list.items.len()) {
        // Пока картинка видна, не заменяем её по частям только потому,
        // что после GC получен новый растр того же файла. Номер файла,
        // версия, размещение, отсечение и все наложения по-прежнему важны.
        while sources.peek().is_some_and(|s|s.0<at) { sources.next(); }
        let source=sources.next_if(|s|s.0==at);
        let index=at;
        let item = &list.items[at];
        at = if let What::Layer { end, .. } = item.what { end as usize } else { at + 1 };
        // Если граница шапки проходит посреди восьмёрки, сравниваются
        // восемь строк документа. Саму шапку сверяет неподвижный слой.
        if list.tang && held>0 && item.area[3]<=held
            && list.fixed.iter().chain(&list.sticky).any(|&(a,b)|a<=index && index<b) {
            continue
        }
        let limit=if list.tang && held>0 { rows*LINE-phase } else { height };
        let a = cross(item.area, [0,0,width,limit]);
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
                if let Some(&(_,number,revision,[l,t,r,b]))=source {
                    [number,revision,flags,l as u32,r as u32,b.wrapping_sub(t) as u32].into_iter().fold(5,mix)
                } else {
                    [list.pictures[n as usize].serial, flags, m[0].to_bits(), m[3].to_bits(), m[4].to_bits()].into_iter().fold(2,mix)
                }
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
                    if let Some(&(_,_,_,[_,t,_,_]))=source {
                        key=mix(key,t.wrapping_sub(y) as u32);
                    } else {
                        for line in top..bottom {
                            key = mix(key, source_row(&shown,line));
                        }
                    }
                }
                What::Shadow { body, .. } => {
                    // Те же вычитания f32, что при рисовании. Простое body[1]-y
                    // не гарантирует совпадения результата около границ округления.
                    key = mix(key,((y + list.shadow_phase(index)) & 3) as u32);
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
pub(super) struct Uploaded(Vec<(i32,[u8;32],[u32;32])>);
impl Uploaded {
    pub(super) fn note(&mut self, top: i32, keys: &[u32], y: i32, rows: i32) {
        const N: usize = 1440/8+1;
        if self.0.is_empty() {
            if self.0.try_reserve_exact(N).is_err() { return }
            self.0.resize(N,(-1,[0;32],[0;32]));
        }
        for doc in y/LINE..=(y+rows-1)/LINE {
            let k = ((doc-top/LINE)*32) as usize;
            let Some(slice) = keys.get(k..k+32) else { continue };
            let slot = &mut self.0[doc as usize%N];
            let a = (y-doc*LINE).max(0);
            let b = (y+rows-doc*LINE).min(LINE);
            let mask=((1u16<<b)-(1u16<<a)) as u8;
            // Обновление одной миниатюры у края окна не отменяет
            // подтверждённые строки остальных 31 ячейки этой полосы.
            if mask==255 || doc!=slot.0 {
                slot.0=doc;
                slot.1.fill(mask);
                slot.2.copy_from_slice(slice);
            } else {
                for (i,&key) in slice.iter().enumerate() {
                    if slot.2[i]!=key { slot.1[i]=0; slot.2[i]=key; }
                    slot.1[i]|=mask;
                }
            }
        }
    }
    pub(super) fn invalidate(&mut self, y:i32, rows:i32) {
        if self.0.is_empty() || y<0 || rows<=0 { return }
        let n=self.0.len();
        for doc in y/LINE..=(y+rows-1)/LINE {
            self.0[doc as usize%n] = (doc,[0;32],[0;32]);
        }
    }
    fn get(&self, doc: i32, col: i32) -> Option<u32> {
        self.covered(doc,col,255)
    }
    fn covered(&self, doc:i32, col:i32, need:u8) -> Option<u32> {
        if self.0.is_empty() || doc < 0 { return None }
        let (at,mask,row) = &self.0[doc as usize%self.0.len()];
        (*at == doc).then(|| if mask[col as usize] & need == need { row[col as usize] } else { 0 })
    }
    // Проверяем только строки, физически оставшиеся в Tang. Ключи
    // ячеек у края описи могут быть неполными, им не доверяем.
    pub(super) fn same(&self, p:&super::Preview, y:i32, rows:i32) -> bool {
        if self.0.is_empty() || p.keys.is_empty() || y<0 || rows<=0 { return false }
        (y/LINE..=(y+rows-1)/LINE).all(|doc| {
            if doc*LINE < p.span.0 || (doc+1)*LINE > p.span.1 { return false }
            let k=((doc-p.top/LINE)*32) as usize;
            let (at,mask,row)=&self.0[doc as usize%self.0.len()];
            *at==doc && *mask==[255;32] && !row.contains(&0) && p.keys.get(k..k+32)==Some(&row[..])
        })
    }
}
pub(super) fn preview_keys(list: &List, top:i32) -> Vec<u32> {
    stripes(list,(1280,720),32,top.rem_euclid(LINE),0)
}

// Второй фильтр только для ленты 1280×1440. Опись меняется от
// отсечения, масок и повторной раскладки, даже когда результат RGB565
// тот же. Храним по одному отпечатку на 40×8 точек без копии экрана.
// Последний столбец можно сверять, когда дорожка обновляется отдельно.
#[derive(Default)]
pub(super) struct Pixels {
    rows:Vec<(i32,[u32;32])>,
    pub(super) separate_rail:bool,
    top:i32,
}
impl Pixels {
    const N:usize=1440/8+1;
    pub(super) fn matches_top(&self,top:i32)->bool { self.top==top }
    // Ввод мог прийти после вычисления отпечатков, до записи в Tang.
    // Не подтверждаем прерванный прямоугольник. Остальной экран достоверен.
    pub(super) fn cancel(&mut self,[l,t,r,b]:super::Area,y:i32) {
        if self.rows.is_empty() {return}
        let mut at=t;
        while at<b {
            let header=at<self.top;
            let line=if header {at} else {y+at};
            let doc=line/LINE;
            let idx=if header {Self::N+doc as usize} else {doc as usize%Self::N};
            let slot=&mut self.rows[idx];
            if slot.0==doc {
                slot.1[(l/40).min(32) as usize..(r/40).min(32) as usize].fill(0);
            }
            let step=LINE-line.rem_euclid(LINE);
            at+=if header {step.min(self.top-at)} else {step};
        }
    }
    pub(super) fn open(&mut self, top:i32) {
        if self.top==top && !self.rows.is_empty() {return}
        self.rows.clear();
        if !(48..=360).contains(&top) {return}
        let n=Self::N+((top+LINE-1)/LINE) as usize;
        if self.rows.try_reserve_exact(n).is_ok() {
            self.rows.resize(n,(-1,[0;32]));
            self.top=top;
        }
    }
    fn stamp(dots:&[u16], stride:usize, first:i32, rows:i32) -> u32 {
        // Пара смещение/длина входит в ключ. Совпадение двух строк
        // под шапкой ничего не подтверждает для остальных шести.
        let mut h=mix(0x811c_9dc5u32,(first*16+rows) as u32);
        for r in 0..rows as usize {
            for pair in dots[r*stride..r*stride+40].chunks_exact(2) {
                h=mix(h,pair[0] as u32 | ((pair[1] as u32)<<16));
            }
        }
        h.max(1)
    }
    // У каждого прямоугольника собственная маска реально изменённых
    // строк. Пустая середина между верхом и низом не уходит на SPI.
    fn scan(&mut self, [l,t,r,b]:super::Area, y:i32, dots:&[u16], mut change:impl FnMut(super::Area))->super::Area {
        let stride=(r-l) as usize;
        if self.rows.is_empty() || l%40!=0 || r%40!=0 || dots.len()!=stride*(b-t) as usize {
            self.rows.clear();
            change([l,t,r,b]);
            return [l,t,r,b]
        }
        let mut rect=[r,b,l,t];
        let mut at=t;
        while at<b {
            let header=at<self.top;
            let line=if header {at} else {y+at};
            let doc=line/LINE;
            let n=(LINE-line.rem_euclid(LINE)).min(b-at);
            let n=if header { n.min(self.top-at) } else { n };
            let idx=if header {Self::N+doc as usize} else {doc as usize%Self::N};
            let slot=&mut self.rows[idx];
            if slot.0!=doc { *slot=(doc,[0;32]); }
            for x in (l..r).step_by(40) {
                let c=(x/40) as usize;
                let h=if self.separate_rail || n==LINE && c<31 {
                    Self::stamp(&dots[(at-t) as usize*stride+(x-l) as usize..],stride,line.rem_euclid(LINE),n)
                } else {0};
                if h==0 || slot.1[c]!=h {
                    change([x,at,x+40,at+n]);
                    rect=[rect[0].min(x),rect[1].min(at),rect[2].max(x+40),rect[3].max(at+n)];
                }
                slot.1[c]=h;
            }
            at+=n
        }
        rect
    }
    pub(super) fn sent(&mut self,y:i32,rows:i32,dots:&[u16]) {
        if self.rows.is_empty() {return}
        // Запись вне окна использует только координаты документа.
        self.scan([0,self.top,1280,self.top+rows],y-self.top,dots,|_|{});
    }
    pub(super) fn forward(&mut self, area:super::Area, y:i32, dots:&mut Vec<u16>, out:&mut dyn FnMut(super::Area,&[u16])->bool) -> bool {
        if self.rows.is_empty() { return out(area,dots) }
        if !self.separate_rail {
            let rect=self.trim(area,y,dots);
            if is_empty(rect) || out(rect,dots) { return true }
            self.cancel(rect,y);
            return false
        }
        let [l,t,r,b]=area;
        if l%40!=0 || r%40!=0 || b>720 || t<0 || r>1280 || l<0 {
            self.rows.clear();
            return out(area,dots)
        }
        // Не выделяем второй холст. Внутри полосы выбираем минимальную
        // ширину, затем плотно сдвигаем строки к началу того же буфера.
        let mut dirty=[0u32;92];
        let phase=if t<self.top {0} else {y.rem_euclid(LINE)};
        if t<self.top && b>self.top {
            self.cancel(area,y);
            return out(area,dots)
        }
        self.scan(area,y,dots,|[x,a,right,z]| {
            let mask=((1u64<<(right/40))-(1u64<<(x/40))) as u32;
            for i in (a+phase)/LINE..=(z-1+phase)/LINE { dirty[i as usize]|=mask; }
        });
        let mut i=(t+phase)/LINE;
        let end=(b+phase+LINE-1)/LINE;
        while i<end {
            let mask=dirty[i as usize];
            let top=t.max(i*LINE-phase);
            i+=1;
            if mask==0 { continue }
            while i<end && dirty[i as usize]==mask { i+=1 }
            let bottom=b.min(i*LINE-phase);
            let left=40*mask.trailing_zeros() as i32;
            let right=40*(32-mask.leading_zeros() as i32);
            let width=(right-left) as usize;
            for row in top..bottom {
                let from=((row-t)*(r-l)+left-l) as usize;
                let to=(row-top) as usize*width;
                if from!=to { dots.copy_within(from..from+width,to); }
            }
            if !out([left,top,right,bottom], &dots[..width*(bottom-top) as usize]) {
                self.cancel([l,top,r,b],y);
                return false
            }
        }
        true
    }
    pub(super) fn trim(&mut self, area:super::Area, y:i32, dots:&mut Vec<u16>) -> super::Area {
        let [l,t,r,_]=area;
        let rect=self.scan(area,y,dots,|_|{});
        let [left,top,right,bottom]=rect;
        if rect!=area && left<right && top<bottom {
            let width=(right-left) as usize;
            for row in top..bottom {
                let from=((row-t)*(r-l)+left-l) as usize;
                dots.copy_within(from..from+width,(row-top) as usize*width);
            }
            dots.truncate(width*(bottom-top) as usize);
        }
        rect
    }
}

#[cfg(test)]
mod tests_pixels {
    use super::*;
    #[test]
    fn partial_edges_are_idempotent_and_never_resend_the_middle() {
        let mut p=Pixels::default();
        p.open(96);
        p.separate_rail=true;
        let mut data:Vec<u16>=(0..240*42).map(|v|v as u16).collect();
        let a=[0,96,240,138];
        assert!(p.forward(a,390,&mut data.clone(),&mut |r,d|r==a && d==data));
        assert!(p.forward(a,390,&mut data.clone(),&mut |_,_|panic!("same scroll")));
        data[4]^=1;
        data[40*240+203]^=1;
        let mut calls=Vec::new();
        assert!(!p.forward(a,390,&mut data.clone(), &mut |r,d| {
            calls.push(r);
            for (i,row) in d.chunks_exact(40).enumerate() {
                let at=((r[1]-96) as usize+i)*240+r[0] as usize;
                assert_eq!(row,&data[at..at+40]);
            }
            calls.len()==1
        }));
        assert_eq!(calls,[[0,96,40,98],[200,130,240,138]]);
        assert!(p.forward(a,390,&mut data.clone(),&mut |r,_|r[1]==130 && r[3]==138));
        assert!(p.forward(a,390,&mut data.clone(),&mut |_,_|panic!("retry complete")));
    }
    #[test]
    fn one_changed_cell_preserves_its_neighbours() {
        let mut a=Uploaded::default();
        let mut row=[123;32];
        a.note(800,&row,800,8);
        row[5]=998;
        a.note(800,&row,800,2);
        assert_eq!(a.get(100,4),Some(123));
        assert_eq!(a.get(100,5),Some(0));
        assert_eq!(a.covered(100,5,3),Some(998));
        a.note(800,&row,802,6);
        assert_eq!(a.get(100,5),Some(998));
    }
    #[test]
    fn interrupted_patch_retries_only_its_cells() {
        let mut p=Pixels::default();
        p.open(120);
        let a=[0,116,120,140];
        let data=alloc::vec![0xace;120*24];
        p.trim(a,4,&mut data.clone());
        p.cancel([40,124,80,132],4);
        let b=[0,124,120,140];
        assert_eq!(p.trim(b,4,&mut data[..120*16].to_vec()),[40,124,80,132]);
        assert!(is_empty(p.trim(b,4,&mut data[..120*16].to_vec())));
    }
    #[test]
    fn skips_only_confirmed_whole_cells_and_preserves_stride() {
        let mut p=Pixels::default();
        p.open(120);
        let a=[0,120,240,144];
        let src:Vec<u16>=(0..240*24).map(|i|i as u16).collect();
        assert_eq!(p.trim(a,48,&mut src.clone()),a);
        assert!(is_empty(p.trim([0,160,240,184],8,&mut src.clone())));
        let mut changed=src.clone();
        changed[240*9+83]^=1;
        let expected:Vec<_>=changed.chunks_exact(240).skip(8).take(8).flat_map(|r|r[80..120].iter().copied()).collect();
        assert_eq!(p.trim(a,48,&mut changed),[80,128,120,136]);
        assert_eq!(changed,expected);
        assert_eq!(p.trim([0,120,240,122],48,&mut src[..480].to_vec()),[0,120,240,122]);
        assert_eq!(p.trim(a,48,&mut src.clone()),[0,120,240,136]);
        assert_eq!(p.trim(a,48+1448,&mut src.clone()),a);
    }
    #[test]
    fn offscreen_and_header_are_separate_and_rail_is_never_skipped() {
        let mut p=Pixels::default();
        p.open(120);
        let mut buf=alloc::vec![0xace;1280*8];
        p.sent(896,8,&buf);
        assert_eq!(p.trim([0,136,1280,144],760,&mut buf),[1240,136,1280,144]);
        assert_eq!(buf.len(),40*8);
        let a=[0,48,40,56];
        assert_eq!(p.trim(a,848,&mut buf),a);
        assert!(is_empty(p.trim(a,888,&mut buf)));
    }
}

#[derive(Default, Clone)]
pub(super) struct Scroll {
    y: i32,
    keys: Vec<u32>,
    pinned: Vec<(i32,i32)>,
    // У COPY учитывается вся тень, у PAN закреплено только тело.
    // Иначе в неподвижной полупрозрачной тени застревает документ.
    body_bottom: i32,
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
        for &(t,b) in &self.pinned {
            if b > 360 || t > 180 { return None }
        }
        let bottom=self.body_bottom;
        // Верхняя граница PAN задаётся в строках. Округление вверх до
        // плитки оставляло до 23 строк документа неподвижными под меню.
        Some(if bottom==0 {0} else {bottom.max(48)})
    }
    pub(super) fn prepare(&mut self, list: &List, size: (i32,i32), y: i32, before: &mut [u32], after: &[u32], target: Option<MoveRows>, uploaded: &Uploaded, damage: &mut super::Bands) {
        let shifted = core::mem::take(&mut self.shifted);
        // Лента уже на экране. Нельзя повторно сдвигать окно и нельзя
        // оставлять плитку только потому, что она не менялась до прокрутки.
        let held = core::mem::take(&mut self.held);
        if shifted {
            let count = ((held+TILE.1-1) / TILE.1 * ((size.0+TILE.0-1)/TILE.0)) as usize;
            for (a,b) in before.iter_mut().zip(after).skip(count) { *a = !*b; }
        }
        let Some(target) = target else { self.clear(); return };
        let cols = (size.0 + TILE.0 - 1) / TILE.0;
        let delta = y - self.y;
        // Полосы привязаны к документу даже после шага не кратного 8.
        let phase = y.rem_euclid(LINE);
        let offset = (delta + self.y.rem_euclid(LINE) - phase) / LINE;
        let old = core::mem::replace(&mut self.keys, stripes(list,size,cols,phase,held));
        self.y = y;
        // COPY переносит целые строки. Отдельно защищаем источник
        // прошлого кадра и приёмник этого, включая тени sticky и fixed.
        let mut pinned = Vec::new();
        self.body_bottom = 0;
        for &(from,to) in list.fixed.iter().chain(&list.sticky) {
            let (mut t,mut b) = (size.1,0);
            for item in &list.items[from..to] {
                let area = cross(item.area,[0,0,size.0,size.1]);
                if !is_empty(area) {
                    t = t.min(area[1]);
                    b = b.max(area[3]);
                    let edge=match item.what {
                        What::Shadow { inner:false, hole, .. } =>
                            list.rounds[hole as usize].area[3].min(area[3]),
                        _ => area[3],
                    };
                    self.body_bottom=self.body_bottom.max(edge);
                }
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
            let t=r*LINE-phase;
            let need=if list.tang && held>0 {
                let lo=(first-t).clamp(0,LINE);
                let hi=(last-t).clamp(lo,LINE);
                ((1u16<<hi)-(1u16<<lo)) as u8
            } else {255};
            if shifted && size == (1280,720) && let Some(sent) = uploaded.covered(y.div_euclid(LINE)+r,c,need) {
                return sent == key
            }
            original && old.get(((r+offset)*cols+c) as usize) == Some(&key)
        };
        // Лента уже на экране. Не раздувать одну изменившуюся полоску
        // до высоты плитки, тем более двух плиток при некратном сдвиге.
        if shifted && size == (1280,720) && (48..=360).contains(&held) && last == 720 {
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
