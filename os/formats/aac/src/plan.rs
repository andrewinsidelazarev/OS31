//! Верхние частоты HE-AAC: какие полосы дорисовывать, откуда копировать и как они объединены в группы.
//!
//! В файле — всего несколько маленьких чисел: «начать отсюда, кончить там, групп на октаву столько-то». Сами границы и кодер, и разборщик
//! считают по одному правилу стандарта. Группы тем шире, чем выше частота: так же слышит и ухо.
use crate::tables::{BEGIN, END, RATES};
use os::{Error, Result, alloc::vec::Vec, float::log2};

/// Что сказано о частотах в заголовке.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub struct Range {
    pub start: u8,
    pub stop: u8,
    /// Сколько первых групп оставить нижним частотам.
    pub over: u8,
    pub scale: u8,
    pub wide: bool,
    pub noise: u8,
}
#[derive(Default)]
pub struct Plan {
    /// Первая полоса, которую рисуем, и сколько их.
    pub first: usize,
    pub count: usize,
    /// Нижняя граница самой верхней половины: выше неё в файле частот нет.
    pub base: usize,
    /// Границы групп: мелких и крупных, шума, и тех, внутри которых усиление ограничено.
    pub fine: Vec<usize>,
    pub rough: Vec<usize>,
    pub noise: Vec<usize>,
    pub limits: Vec<usize>,
    /// Откуда копируются полосы: с какой и сколько.
    pub patches: Vec<(usize, usize)>,
}
fn round(x: f32) -> usize {
    (x + 0.5) as usize
}
/// Разделить полосы от `from` до `to` на `count` групп так, чтобы каждая была шире прежней в одно и то же число раз. Ответ — ширины, по порядку.
fn widths(from: usize, to: usize, count: usize) -> Vec<usize> {
    let step = log2(to as f32 / from as f32) / count as f32;
    let edge = |at: usize| if at == count { to } else { round(from as f32 * os::float::exp2(step * at as f32)) };
    let mut widths: Vec<usize> = (0..count).map(|at| edge(at + 1) - edge(at)).collect();
    widths.sort_unstable();
    widths
}
/// Границы по ширинам.
fn edges(from: usize, widths: impl IntoIterator<Item = usize>) -> Vec<usize> {
    let mut edges = os::alloc::vec![from];
    let mut at = from;
    for width in widths {
        at += width;
        edges.push(at);
    }
    edges
}

impl Plan {
    /// `rate` — номер частоты готового звука, `limits` — групп ограничения на октаву: 0 — одна на всё.
    pub fn new(rate: usize, range: Range, limits: u8) -> Result<Plan> {
        const BAD: Error = Error::BAD_VALUE;
        let base = usize::from(BEGIN[rate][usize::from(range.start)]);
        let top = match range.stop {
            14 => 2 * base,
            15 => 3 * base,
            stop => usize::from(END[rate][usize::from(stop)]),
        }
        .min(64);
        let most = if RATES[rate] <= 32000 {
            48
        } else if RATES[rate] == 44100 {
            35
        } else {
            32
        };
        if top <= base || top - base > most {
            return Err(BAD);
        }
        let all = Self::all(base, top, range)?;
        let fine = all.get(usize::from(range.over)..).filter(|fine| fine.len() > 1).ok_or(BAD)?.to_vec();
        let (first, last, groups) = (fine[0], fine[fine.len() - 1], fine.len() - 1);
        if first > 32 || last > 64 {
            return Err(BAD);
        }
        // Крупная группа — две мелкие; лишняя мелкая остаётся одна, в самом низу.
        let rough: Vec<usize> = core::iter::once(first).chain((1..=groups.div_ceil(2)).map(|at| fine[2 * at - groups % 2])).collect();
        let count = round(f32::from(range.noise) * log2(top as f32 / first as f32)).max(1);
        if count > 5 {
            return Err(BAD);
        }
        let mut noise = os::alloc::vec![first];
        let mut at = 0;
        for left in (1..=count).rev() {
            at += (rough.len() - 1 - at) / left;
            noise.push(rough[at]);
        }
        let mut plan = Plan { first, count: last - first, base, fine, rough, noise, limits: Vec::new(), patches: Vec::new() };
        plan.patches(rate, &all)?;
        plan.limit(limits);
        Ok(plan)
    }
    /// Все границы от начала до конца верхних частот.
    fn all(base: usize, top: usize, range: Range) -> Result<Vec<usize>> {
        if range.scale == 0 {
            // Группы одной ширины. Не делится нацело — первые уже или последняя шире.
            let step = 1 + usize::from(range.wide);
            let count = if range.wide { (top - base + 2) >> 2 << 1 } else { (top - base) >> 1 << 1 };
            let mut widths = os::alloc::vec![step; count];
            let sum = count * step;
            for at in 0..sum.saturating_sub(top - base) {
                *widths.get_mut(at).ok_or(Error::BAD_VALUE)? -= 1;
            }
            for at in 0..(top - base).saturating_sub(sum) {
                *widths.get_mut(count.wrapping_sub(1 + at)).ok_or(Error::BAD_VALUE)? += 1;
            }
            return Ok(edges(base, widths));
        }
        let half = (7 - range.scale) as f32; // пар групп на октаву
        // Диапазон шире октавы с небольшим делится на две части, и верхняя может быть размечена крупнее.
        let two = 49 * top > 110 * base;
        let middle = if two { 2 * base } else { top };
        let count = 2 * round(half * log2(middle as f32 / base as f32));
        if count == 0 {
            return Err(Error::BAD_VALUE);
        }
        let low = widths(base, middle, count);
        let widest = low[count - 1];
        let mut all = edges(base, low);
        if two {
            let warp = if range.wide { 1.0 / 1.3 } else { 1.0 };
            let count = 2 * round(half * warp * log2(top as f32 / middle as f32));
            if count == 0 {
                return Err(Error::BAD_VALUE);
            }
            let mut high = widths(middle, top, count);
            // Группы не должны вдруг стать уже, чем внизу: отбираем у самой широкой.
            if high[0] < widest {
                let more = (widest - high[0]).min((high[count - 1] - high[0]) / 2);
                high[0] += more;
                high[count - 1] -= more;
                high.sort_unstable();
            }
            all.extend_from_slice(&edges(middle, high)[1..]);
        }
        if all.windows(2).any(|pair| pair[0] >= pair[1]) { Err(Error::BAD_VALUE) } else { Ok(all) }
    }
    /// Откуда копировать: верхние полосы складываются из кусков нижних, один над другим.
    fn patches(&mut self, rate: usize, all: &[usize]) -> Result {
        let end = self.first + self.count;
        let goal = (2_048_000 + RATES[rate] / 2) / RATES[rate];
        let last = all.len() - 1;
        let mut at = all.iter().position(|edge| *edge >= goal as usize).filter(|_| (goal as usize) < end).unwrap_or(last);
        let (mut high, mut done) = (self.base, self.first);
        for _ in 0..16 {
            // Самая высокая граница, до которой дотянется кусок. Чётность сдвига сохраняем: иначе волны полос не сойдутся.
            let mut edge = at;
            let (top, odd) = loop {
                let top = all[edge];
                let odd = (top + self.base) & 1;
                if top <= self.base - 1 + high - odd {
                    break (top, odd);
                }
                edge = edge.checked_sub(1).ok_or(Error::BAD_VALUE)?;
            };
            let count = top.saturating_sub(done);
            if count > 0 {
                self.patches.push(((self.base - odd).checked_sub(count).ok_or(Error::BAD_VALUE)?, count));
                (done, high) = (top, top);
            } else {
                high = self.first;
            }
            if all[at] < top + 3 {
                at = last;
            }
            if top == end {
                // Кусок уже трёх полос не стоит того.
                if self.patches.len() > 1 && self.patches[self.patches.len() - 1].1 < 3 {
                    self.patches.pop();
                }
                return if self.patches.is_empty() || self.patches.len() > 5 { Err(Error::BAD_VALUE) } else { Ok(()) };
            }
        }
        Err(Error::BAD_VALUE)
    }
    /// Группы ограничения: крупные группы и стыки кусков, но не чаще, чем просили.
    pub fn limit(&mut self, limits: u8) {
        if limits == 0 {
            self.limits = os::alloc::vec![self.first, self.first + self.count];
            return;
        }
        let mut joints = edges(self.first, self.patches.iter().map(|(_, count)| *count));
        // Самый верх — всегда граница, даже если копий на него не хватило.
        joints.pop();
        let mut all = self.rough.clone();
        all.extend_from_slice(&joints[1..]);
        joints.push(self.first + self.count);
        all.sort_unstable();
        // Соседние границы ближе этого — лишние: 0,49 октавы, делённые на число групп.
        let near = [1.327_151_7, 1.185_092_8, 1.119_871_6][usize::from(limits) - 1];
        let mut kept = os::alloc::vec![all[0]];
        for &edge in &all[1..] {
            let last = kept[kept.len() - 1];
            if edge as f32 >= last as f32 * near || (edge != last && joints.contains(&edge) && joints.contains(&last)) {
                kept.push(edge);
            } else if edge != last && joints.contains(&edge) {
                let at = kept.len() - 1;
                kept[at] = edge;
            }
        }
        self.limits = kept;
    }
}
