//! Песня в файле M4A, разложенная КУСКАМИ: так её отдают сайты, чтобы играть, не дожидаясь конца. Общего оглавления у такого файла
//! нет: перед каждыми несколькими секундами звука стоит ящик `moof` со своим — размеры кадров и где лежит первый.
//!
//! При открытии запоминаем только, где эти ящики и сколько в них кадров, а сами размеры читаем, когда дело дойдёт до куска.
use crate::boxes::{number, some, walk};
use os::{
    Error, Result,
    alloc::vec::Vec,
    codec::{Source, add},
};

struct Piece {
    /// Внутренность ящика `moof` — от и до.
    from: u64,
    to: u64,
    /// Который кадр песни здесь первый и сколько их.
    first: u64,
    count: u64,
}
#[derive(Default)]
pub struct Pieces {
    list: Vec<Piece>,
    /// Номер нашей дорожки и размер кадра, если кусок своего не назвал.
    pub track: u32,
    pub usual: u32,
    /// Какой кусок прочитан и его кадры: где лежит каждый и сколько в нём байтов.
    open: Option<usize>,
    frames: Vec<(u64, u32)>,
}

/// Пачка кадров, лежащих подряд.
struct Run {
    count: u64,
    /// Где первый. `None` — сразу за прошлой пачкой.
    start: Option<u64>,
    /// Список размеров: где он, через сколько байтов следующий и на каком месте внутри записи сам размер. Его может и не быть: тогда
    /// все кадры — по `usual` байтов.
    list: u64,
    step: u64,
    skip: Option<usize>,
    usual: u32,
}
/// Поля ящика подряд: числа из четырёх или восьми байтов.
struct Fields<'a>(&'a [u8]);
impl Fields<'_> {
    fn take(&mut self, size: usize) -> u64 {
        let (now, rest) = self.0.split_at(size.min(self.0.len()));
        self.0 = rest;
        number(now)
    }
    /// Поле, которое есть, только если в отметках ящика стоит этот бит.
    fn maybe(&mut self, flags: u64, bit: u64, size: usize) -> Option<u64> {
        (flags & bit != 0).then(|| self.take(size))
    }
}

impl Pieces {
    /// Обойти пачки нашей дорожки в ящике `moof`.
    fn runs(&self, source: &mut Source, (from, to): (u64, u64), look: &mut dyn FnMut(&mut Source, Run) -> Result) -> Result {
        walk(source, from, to, &mut |source, kind, inside, end| {
            if &kind != b"traf" {
                return Ok(());
            }
            // Место кадров считают от начала ящика `moof` вместе с его заголовком, если не сказано иначе.
            let (mut ours, mut base, mut usual) = (false, from - 8, self.usual);
            walk(source, inside, end, &mut |source, kind, from, to| {
                let head = some(source, from, to, 32)?;
                let mut fields = Fields(&head);
                let flags = fields.take(4);
                match &kind {
                    b"tfhd" => {
                        ours = fields.take(4) == u64::from(self.track);
                        base = fields.maybe(flags, 1, 8).unwrap_or(base);
                        fields.maybe(flags, 2, 4); // номер описания звука
                        fields.maybe(flags, 8, 4); // сколько звучит кадр
                        usual = fields.maybe(flags, 16, 4).map_or(usual, |size| size as u32);
                    }
                    b"trun" if ours => {
                        let count = fields.take(4);
                        let start = fields.maybe(flags, 1, 4).map(|shift| base.wrapping_add_signed((shift as u32 as i32).into()));
                        fields.maybe(flags, 4, 4); // отметки первого кадра
                        let list = from + (head.len() - fields.0.len()) as u64;
                        // О каждом кадре записано до четырёх чисел: сколько звучит, размер, отметки и сдвиг.
                        let step = 4 * (flags >> 8 & 15).count_ones() as u64;
                        let skip = (flags & 0x200 != 0).then_some(if flags & 0x100 != 0 { 4 } else { 0 });
                        if count > 1 << 24 || count * step > to - list {
                            return Err(Error::BAD_VALUE);
                        }
                        look(source, Run { count, start, list, step, skip, usual })?;
                    }
                    _ => {}
                }
                Ok(())
            })
        })
    }
    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }
    pub fn frames(&self) -> u64 {
        self.list.last().map_or(0, |piece| piece.first + piece.count)
    }
    /// Встретился ящик `moof`: запомнить, сколько в нём кадров нашей дорожки.
    pub fn add(&mut self, source: &mut Source, from: u64, to: u64) -> Result {
        let mut count = 0;
        self.runs(source, (from, to), &mut |_, run| {
            count += run.count;
            Ok(())
        })?;
        let first = self.frames();
        if count > 0 { add(&mut self.list, Piece { from, to, first, count }) } else { Ok(()) }
    }
    /// Где лежит кадр и сколько в нём байтов.
    pub fn find(&mut self, source: &mut Source, frame: u64) -> Result<(u64, u64)> {
        let at = self.list.partition_point(|piece| piece.first + piece.count <= frame);
        let &Piece { from, to, first, .. } = self.list.get(at).ok_or(Error::BAD_VALUE)?;
        if self.open != Some(at) {
            self.open = None;
            let mut frames = core::mem::take(&mut self.frames);
            frames.clear();
            let mut next = to + 8; // сразу за `moof` — заголовок ящика со звуком и сам звук
            self.runs(source, (from, to), &mut |source, run| {
                next = run.start.unwrap_or(next);
                let list = some(source, run.list, run.list + run.step * run.count, u64::MAX)?;
                for one in 0..run.count as usize {
                    let own = run.skip.and_then(|skip| list.get(one * run.step as usize + skip..)?.get(..4));
                    let size = own.map_or(run.usual, |four| number(four) as u32);
                    add(&mut frames, (next, size))?;
                    next = next.saturating_add(size.into());
                }
                Ok(())
            })?;
            (self.open, self.frames) = (Some(at), frames);
        }
        let (place, size) = *self.frames.get((frame - first) as usize).ok_or(Error::BAD_VALUE)?;
        Ok((place, size.into()))
    }
}
