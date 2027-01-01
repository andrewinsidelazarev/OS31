//! Картинки документа: разобранные и готовые лечь на лист.
//!
//! В документе лежит сам файл картинки — PNG, JPEG, — а разбирает его служба ОС `picture`. Большая фотография — это секунды,
//! поэтому просит её рабочий поток, а на листе тем временем стоит рамка. Разбираем только то, что сейчас на экране, и ровно в том
//! размере, в каком картинка видна: у снимка в двенадцать миллионов точек на лист попадёт едва полмиллиона.
use engine::{
    doc::{Doc, Object},
    paint::{Dots, Pictures},
    rich::{self, Kind},
};
use os::{
    alloc::{sync::Arc, vec::Vec},
    picture::Picture,
    screen::Rect,
    worker::Worker,
};
use core::cell::{Cell, RefCell};

/// Столько точек готовой картинки держим самое большее: на полном экране их меньше. Крупнее — растянется при рисовании.
const DOTS: i64 = 900_000;
/// Столько памяти занимают все готовые картинки вместе; потом уходят те, которых давно не видно.
const ROOM: usize = 4 << 20;

struct Job {
    round: u32,
    object: usize,
    data: Arc<Vec<u8>>,
    size: (i32, i32),
    under: u32,
}
struct Done {
    round: u32,
    object: usize,
    size: (i32, i32),
    /// `None` — такую показать нельзя.
    picture: Option<Picture>,
}
static WORK: Worker<Job, Done> = Worker::new();

fn work(job: Job, tell: &dyn Fn(Done)) {
    let (wide, high) = job.size;
    // Картинку, которую в Word растянули по одной стороне, берём целиком: растянет её лист. Остальные — точно по месту.
    let even = rich::dots(&job.data).is_some_and(|(w, h)| (i64::from(w) * i64::from(high) - i64::from(h) * i64::from(wide)).abs() * 100 <= i64::from(w) * i64::from(high) * 2);
    let picture = Picture::from_data(&job.data, wide, high, even, job.under);
    if let Err(why) = &picture {
        os::warn!("texts: a picture of {} bytes is not shown: {:?}", job.data.len(), why);
    }
    tell(Done { round: job.round, object: job.object, size: job.size, picture: picture.ok() });
}

struct Ready {
    object: usize,
    size: (i32, i32),
    picture: Option<Picture>,
    /// В каком по счёту рисовании она была видна.
    seen: Cell<u32>,
}
#[derive(Default)]
pub struct Photos {
    ready: Vec<Ready>,
    /// Что было на листе в последний раз: какая картинка и где она стоит на экране.
    shown: RefCell<Vec<(usize, Rect)>>,
    /// Картинка, которую сейчас разбирают.
    asked: Option<usize>,
    started: bool,
    /// Который это документ и которая тема: ответ на вопрос о прежнем уже не нужен.
    round: u32,
    count: u32,
}
impl Photos {
    /// Другой документ или другая бумага под прозрачными местами: всё сначала.
    pub fn forget(&mut self) {
        (self.ready, self.asked, self.round) = (Vec::new(), None, self.round.wrapping_add(1));
        self.shown.borrow_mut().clear();
    }
    /// Сейчас перерисуют эти куски листа: картинки, которые в них стояли, могли сдвинуться или уйти, — их места запомним заново.
    pub fn begin(&mut self, dirt: &[Rect]) {
        self.count = self.count.wrapping_add(1);
        self.shown.borrow_mut().retain(|(_, place)| !dirt.iter().any(|one| one.touches(place)));
    }
    /// Сколько точек брать для места такого размера.
    fn size(place: &Rect) -> (i32, i32) {
        let (mut wide, mut high) = (place.w.max(1), place.h.max(1));
        while i64::from(wide) * i64::from(high) > DOTS {
            (wide, high) = ((wide * 7 / 8).max(1), (high * 7 / 8).max(1));
        }
        (wide, high)
    }
    /// Попросить следующую картинку из тех, что видны, а не готовы. По одной: иначе прокрутка длинного документа с фотографиями
    /// оставила бы за собой очередь из ненужных.
    pub fn next(&mut self, doc: &Doc, under: u32) {
        if self.asked.is_some() {
            return;
        }
        let shown = self.shown.borrow().clone();
        for (object, place) in shown {
            let size = Self::size(&place);
            if self.ready.iter().any(|one| one.object == object && (one.size == size || one.picture.is_none())) {
                continue;
            }
            let Some(Object::Picture { data, .. }) = doc.objects.get(object) else { continue };
            if matches!(Kind::of(data), Kind::Wmf | Kind::Emf) || !self.started && WORK.start(work).is_err() {
                self.ready.push(Ready { object, size, picture: None, seen: Cell::new(self.count) });
                continue;
            }
            (self.started, self.asked) = (true, Some(object));
            WORK.give(Job { round: self.round, object, data: data.clone(), size, under });
            return;
        }
    }
    /// Забрать готовые. Ответ — места на экране, которые надо перерисовать.
    pub fn take(&mut self) -> Vec<Rect> {
        let mut out = Vec::new();
        for done in if self.started { WORK.take() } else { Vec::new() } {
            if done.round != self.round {
                continue;
            }
            self.asked = None;
            self.ready.retain(|one| one.object != done.object);
            self.ready.push(Ready { object: done.object, size: done.size, picture: done.picture, seen: Cell::new(self.count) });
            out.extend(self.shown.borrow().iter().filter(|(object, _)| *object == done.object).map(|(_, place)| *place));
            // Память кончается: убираем те, что на экране были раньше всех, но не те, что видны сейчас.
            let taken = |ready: &[Ready]| ready.iter().filter_map(|one| one.picture.as_ref()).map(|one| one.pixels.len()).sum::<usize>();
            while taken(&self.ready) > ROOM {
                let shown = self.shown.borrow();
                let old = (0..self.ready.len()).filter(|&at| !shown.iter().any(|(object, _)| *object == self.ready[at].object)).min_by_key(|&at| self.ready[at].seen.get());
                let Some(old) = old else { break };
                self.ready.swap_remove(old);
            }
        }
        out
    }
    pub fn waits(&self) -> bool {
        self.asked.is_some()
    }
    /// Картинки на экране, которые показать нельзя, — и их места.
    pub fn lost(&self) -> Vec<Rect> {
        let bad = |object: usize| self.ready.iter().any(|one| one.object == object && one.picture.is_none());
        self.shown.borrow().iter().filter(|(object, _)| bad(*object)).map(|(_, place)| *place).collect()
    }
}
impl Pictures for Photos {
    fn dots(&self, object: usize, [x, y, w, h]: [i32; 4]) -> Option<Dots<'_>> {
        let place = Rect::new(x, y, w, h);
        let mut shown = self.shown.borrow_mut();
        if !shown.contains(&(object, place)) {
            shown.push((object, place));
        }
        let one = self.ready.iter().find(|one| one.object == object)?;
        one.seen.set(self.count);
        let picture = one.picture.as_ref()?;
        Some(Dots { width: picture.width as usize, height: picture.height as usize, stride: picture.stride(), pixels: &picture.pixels })
    }
}
